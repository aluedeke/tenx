//! What a coding agent's hook/extension event *means* for a task's session
//! record — pure logic, no I/O.
//!
//! tenx keeps one session record per live agent process (`~/.config/tenx/
//! sessions/<pid>.json`) and every agent feeds it the same way: the agent's own
//! hook (Codex, Claude Code) or extension (pi) fires on a lifecycle event, and
//! tenx maps that event to an absolute session status here. The binary does the
//! reading, pid resolution and file writing (`cli::session_event`); this module
//! only decides Set / Delete / Ignore.
//!
//! Absolute, not a delta: each event names the status the session is now in, so
//! the mapping is stateless and a missed event self-corrects on the next one.
//! `Ignore` means "this event says nothing about the status" (an idle-timer
//! notification, a subagent's tool call) — leave the record as it was.

use crate::status::{Background, SessionStatus};

/// What to do to a session's record in response to one hook event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAction {
    /// Overwrite the record's status (and its waiting reason — `None` clears it).
    Set { status: SessionStatus, waiting_for: Option<String> },
    /// The session ended — remove the record.
    Delete,
    /// This event carries no status information — leave the record untouched.
    Ignore,
}

fn busy() -> SessionAction {
    SessionAction::Set { status: SessionStatus::Busy, waiting_for: None }
}
fn idle() -> SessionAction {
    SessionAction::Set { status: SessionStatus::Idle, waiting_for: None }
}
fn waiting(reason: impl Into<String>) -> SessionAction {
    SessionAction::Set { status: SessionStatus::Waiting, waiting_for: Some(reason.into()) }
}

/// Claude Code tools whose "use" is really a blocking dialog to you, so a
/// `PreToolUse` for them means waiting, not working. (A `PermissionRequest` is
/// the general permission dialog; these two are tools that *are* the question.)
const CLAUDE_DIALOG_TOOLS: &[&str] = &["AskUserQuestion", "ExitPlanMode"];

/// Whether a Claude Code tool is one of those dialogs — shared with the
/// subagent mapping (`crate::subagent::claude_subagent_action`).
pub fn is_claude_dialog_tool(tool: &str) -> bool {
    CLAUDE_DIALOG_TOOLS.contains(&tool)
}

/// Map a Claude Code hook event to a session action.
///
/// - `event` is `hook_event_name`.
/// - `tool_name` is set for the tool events.
/// - `notification_type` is the `Notification` event's type.
/// - `message` is the `Notification`/`Elicitation` human text, used as the
///   waiting reason when present.
/// - `is_subagent` is true when the payload carries an `agent_id` — a subagent's
///   events must never move the top-level session's record (they move the
///   subagent's own, `crate::subagent::claude_subagent_action`).
///
/// Most dialog outcomes are followed by an event that sets a non-waiting
/// status — approve → `PostToolUse`, an auto-mode denial → `PermissionDenied`,
/// "tell Claude what to do differently" → `UserPromptSubmit`, and the turn's
/// end → `Stop`. Two are not (measured on Claude Code 2.1.267): a
/// `PermissionRequest` that auto mode's classifier then allows (the tool just
/// runs), and a dialog you deny yourself (Escape or "No" fire nothing, not
/// even `Stop`). Those are settled by looking at the pane —
/// `crate::status::confirm_permission_waits`.
pub fn claude_action(
    event: &str,
    tool_name: Option<&str>,
    notification_type: Option<&str>,
    message: Option<&str>,
    is_subagent: bool,
) -> SessionAction {
    if is_subagent {
        return SessionAction::Ignore;
    }
    match event {
        "SessionStart" => idle(),
        "UserPromptSubmit" => busy(),
        "PreToolUse" => {
            if tool_name.is_some_and(is_claude_dialog_tool) {
                waiting("input needed")
            } else {
                busy()
            }
        }
        "PermissionRequest" => waiting(format!("permission: {}", tool_name.unwrap_or("tool"))),
        "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => busy(),
        "Notification" => match notification_type {
            Some("permission_prompt") => waiting("permission"),
            Some("agent_needs_input") => waiting("input needed"),
            Some("elicitation_dialog") | Some("elicitation_url_dialog") => {
                waiting(message.unwrap_or("input needed").to_string())
            }
            // idle_prompt (a 30 s idle timer), auth_success, the elicitation
            // completions, quota notices — none of these change the status.
            _ => SessionAction::Ignore,
        },
        "Elicitation" => waiting("input needed"),
        "ElicitationResult" => busy(),
        "Stop" | "StopFailure" => idle(),
        "SessionEnd" => SessionAction::Delete,
        _ => SessionAction::Ignore,
    }
}

/// Whether a Claude Code `Stop` only pauses the session: its
/// `background_tasks` still lists work running in the background (a
/// `run_in_background` shell, a monitor, a workflow) that will wake the
/// session when it ends — Claude Code then submits the task notification as a
/// prompt (`UserPromptSubmit`) and stops again with an empty list (measured on
/// Claude Code 2.1.308). Until then the session is working, not done.
///
/// Three kinds of background work don't count. A background subagent has a
/// record of its own that keeps its task working
/// (`crate::subagent::settle_on_stop`). A `tenx pr wait` runs in the
/// background so that the session stays free (the `/pr-watch` skill): its
/// task is done, and shows the wait as 👀 on the PR's chip. A `tenx service`
/// (`crate::taskservice`) is a server the agent started, not a result it
/// waits for: it runs until someone stops it, and is listed in the sidebar.
///
/// `None` when the `Stop` ends the turn. Otherwise what the pause waits on:
/// [`Background::Processes`] when every counted task is a command (a shell, a
/// command monitor), which runs as a process of the agent the reader can look
/// for — a long-lived Claude Code has been seen to list a task as running
/// after it had reported back, and nothing would ever end that pause
/// (`crate::status::settle_background`); else [`Background::Other`] (a
/// workflow, a WebSocket monitor), which only the next hook can end.
pub fn claude_stop_background(payload: &serde_json::Value) -> Option<Background> {
    let mut running = counted_background(payload).into_iter().peekable();
    running.peek()?;
    let process = |t: &serde_json::Value| {
        let field = |k: &str| t.get(k).and_then(|v| v.as_str());
        field("type") == Some("shell") || (field("type") == Some("monitor") && field("command").is_some())
    };
    Some(if running.all(process) { Background::Processes } else { Background::Other })
}

/// The running background tasks of a `Stop` that a pause can wait on: not a
/// subagent, a `tenx pr wait` or a `tenx service` ([`claude_stop_background`]).
fn counted_background(payload: &serde_json::Value) -> Vec<&serde_json::Value> {
    let Some(tasks) = payload.get("background_tasks").and_then(|v| v.as_array()) else { return Vec::new() };
    tasks
        .iter()
        .filter(|t| {
            let field = |k: &str| t.get(k).and_then(|v| v.as_str());
            field("status") == Some("running")
                && field("type") != Some("subagent")
                && !field("command").is_some_and(|c| c.contains("tenx pr wait") || crate::taskservice::is_service_command(c))
        })
        .collect()
}

/// Map a Codex CLI hook event to a session action.
///
/// - `event` is `hook_event_name`.
/// - `command` is `tool_input.command` (the shell an approval is gating), used
///   as the waiting reason so the overlay shows *what* is awaiting approval.
/// - `is_subagent` guards subagent lifecycle events.
///
/// Codex has no separate "dialog tool" like Claude's plan mode; the one waiting
/// state is `PermissionRequest` (its approval prompt). `PreToolUse`/`PostToolUse`
/// bracket a tool that Codex is running, so both read as busy — and `PostToolUse`
/// after an approved command is exactly what clears the waiting state.
pub fn codex_action(event: &str, command: Option<&str>, is_subagent: bool) -> SessionAction {
    if is_subagent {
        return SessionAction::Ignore;
    }
    match event {
        "SessionStart" => idle(),
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => busy(),
        "PermissionRequest" => match command {
            Some(cmd) if !cmd.is_empty() => waiting(format!("approval: {cmd}")),
            _ => waiting("approval"),
        },
        "Stop" | "Interrupt" => idle(),
        "SessionEnd" => SessionAction::Delete,
        _ => SessionAction::Ignore,
    }
}

/// Map a pi extension event to a session action.
///
/// pi reports in-process (`~/.pi/agent/extensions/tenx.ts`): `agent_start` when
/// a run begins, `agent_settled` when pi will not continue on its own, and
/// `ui_prompt_start`/`ui_prompt_end` around a blocking prompt to you — the only
/// signal pi gives for "waiting on the user". `message` is the prompt title.
pub fn pi_action(event: &str, message: Option<&str>) -> SessionAction {
    match event {
        "session_start" => idle(),
        "agent_start" => busy(),
        "ui_prompt_start" => waiting(message.filter(|m| !m.is_empty()).unwrap_or("input needed").to_string()),
        "ui_prompt_end" => busy(),
        "agent_settled" => idle(),
        "session_shutdown" => SessionAction::Delete,
        _ => SessionAction::Ignore,
    }
}

/// Merge tenx's command hook into a JSON hooks config in place, idempotently.
///
/// Works for both Claude Code's `~/.claude/settings.json` and Codex's
/// `~/.codex/hooks.json`: each keeps a top-level `hooks` object mapping an event
/// name to an array of `{ matcher?, hooks: [{ type, command, timeout }] }`
/// groups. For every event in `events` this ensures a group exists whose
/// `hooks[].command` equals `command`, without disturbing other events or the
/// user's own hooks. Returns whether anything changed (so the caller only
/// rewrites the file when needed).
pub fn ensure_command_hooks(root: &mut serde_json::Value, events: &[&str], command: &str, timeout: u64) -> bool {
    use serde_json::json;
    if !root.is_object() {
        *root = json!({});
    }
    let obj = root.as_object_mut().expect("just ensured object");
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    if !hooks.is_object() {
        *hooks = json!({});
    }
    let hooks = hooks.as_object_mut().expect("just ensured object");
    let mut changed = false;
    for event in events {
        let arr = hooks.entry((*event).to_string()).or_insert_with(|| json!([]));
        if !arr.is_array() {
            *arr = json!([]);
        }
        let arr = arr.as_array_mut().expect("just ensured array");
        let present = arr.iter().any(|g| group_has_command(g, command));
        if !present {
            arr.push(json!({ "hooks": [{ "type": "command", "command": command, "timeout": timeout }] }));
            changed = true;
        }
    }
    changed
}

/// Whether any event in `root`'s hooks already runs `command`.
pub fn has_command_hook(root: &serde_json::Value, command: &str) -> bool {
    root.get("hooks")
        .and_then(|h| h.as_object())
        .is_some_and(|events| events.values().any(|arr| arr.as_array().is_some_and(|groups| groups.iter().any(|g| group_has_command(g, command)))))
}

/// Whether *every* event in `events` already runs `command` — how an install
/// made before tenx subscribed to more events is recognised as incomplete.
pub fn has_command_hooks_for(root: &serde_json::Value, events: &[&str], command: &str) -> bool {
    let Some(hooks) = root.get("hooks").and_then(|h| h.as_object()) else { return events.is_empty() };
    events.iter().all(|e| {
        hooks
            .get(*e)
            .and_then(|arr| arr.as_array())
            .is_some_and(|groups| groups.iter().any(|g| group_has_command(g, command)))
    })
}

fn group_has_command(group: &serde_json::Value, command: &str) -> bool {
    group
        .get("hooks")
        .and_then(|h| h.as_array())
        .is_some_and(|hs| hs.iter().any(|h| h.get("command").and_then(|c| c.as_str()) == Some(command)))
}

/// Whether `$TMUX` (`<socket path>,<server pid>,<session index>`) names the
/// tmux server on the socket called `socket` (`tmux -L <socket>` names the
/// socket file so; the basename is the test). By name, not by whole path, on
/// purpose: it is what tenx means by its server everywhere (`tmux -L`), and a
/// second server under the same name in another `TMUX_TMPDIR` is a setup tenx
/// never makes.
pub fn on_socket(tmux: Option<&str>, socket: &str) -> bool {
    tmux.and_then(|v| v.split(',').next())
        .and_then(|path| std::path::Path::new(path).file_name())
        .is_some_and(|name| name == socket)
}

/// What a hook's `TMUX_PANE` does to the pane a session record keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneReport {
    /// The hook ran in a pane of tenx's server — or `$TMUX` is gone (a
    /// launch wrapper may unset it), and the pane id is taken as before:
    /// this is the agent's pane.
    Set(String),
    /// The hook ran in another tmux: its pane id names some other pane on
    /// tenx's server (`%3` is `%3` on every server), so drop any kept one.
    Clear,
    /// The hook says nothing about a pane: keep what the record has.
    Keep,
}

/// The pane a hook reports, given its `$TMUX`, its `$TMUX_PANE` and tenx's
/// socket name. A pane id means something only on its own server, and an
/// agent may run in a tmux of the user's own, outside tenx: a `$TMUX` that
/// names another server drops the pane.
pub fn reported_pane(tmux: Option<&str>, tmux_pane: Option<&str>, socket: &str) -> PaneReport {
    let tmux = tmux.filter(|t| !t.is_empty());
    match tmux_pane.filter(|p| !p.is_empty()) {
        None => PaneReport::Keep,
        Some(_) if tmux.is_some() && !on_socket(tmux, socket) => PaneReport::Clear,
        Some(pane) => PaneReport::Set(pane.to_string()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pane_counts_only_on_tenx_s_own_server() {
        use super::{reported_pane, PaneReport};
        let tenx = Some("/private/tmp/tmux-501/tenx,4242,0");
        assert_eq!(reported_pane(tenx, Some("%40"), "tenx"), PaneReport::Set("%40".into()));
        // The user's own tmux (default socket), and one whose name only
        // starts like tenx's.
        assert_eq!(reported_pane(Some("/private/tmp/tmux-501/default,99,0"), Some("%3"), "tenx"), PaneReport::Clear);
        assert_eq!(reported_pane(Some("/tmp/tmux-501/tenx-other,99,0"), Some("%3"), "tenx"), PaneReport::Clear);
        // A pane id without `$TMUX`: a launch wrapper may unset it inside a
        // tenx pane, so the pane is taken, as before.
        assert_eq!(reported_pane(None, Some("%3"), "tenx"), PaneReport::Set("%3".into()));
        assert_eq!(reported_pane(Some(""), Some("%3"), "tenx"), PaneReport::Set("%3".into()));
        // A test or `make try` server: the socket override decides.
        assert_eq!(reported_pane(Some("/tmp/tmux-501/try,7,0"), Some("%2"), "try"), PaneReport::Set("%2".into()));
        // No pane in the hook: nothing to say.
        assert_eq!(reported_pane(tenx, None, "tenx"), PaneReport::Keep);
        assert_eq!(reported_pane(tenx, Some(""), "tenx"), PaneReport::Keep);
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn ensure_command_hooks_is_idempotent_and_preserves_foreign() {
        let mut root = json!({
            "model": "x",
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "other" }] }] }
        });
        let cmd = "tenx internal session-event --agent claude";
        assert!(ensure_command_hooks(&mut root, &["SessionStart", "Stop"], cmd, 5));
        // Second run changes nothing.
        assert!(!ensure_command_hooks(&mut root, &["SessionStart", "Stop"], cmd, 5));
        assert!(has_command_hook(&root, cmd));
        assert!(has_command_hooks_for(&root, &["SessionStart", "Stop"], cmd));
        // An install from before a new event was subscribed is incomplete.
        assert!(!has_command_hooks_for(&root, &["SessionStart", "Stop", "SubagentStart"], cmd));
        // Foreign keys and the user's own Stop hook survive.
        assert_eq!(root["model"], json!("x"));
        let stop = root["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "kept the user's Stop hook, added ours");
        assert!(stop.iter().any(|g| group_has_command(g, "other")));
        assert!(stop.iter().any(|g| group_has_command(g, cmd)));
    }

    #[test]
    fn ensure_command_hooks_builds_from_empty() {
        let mut root = json!(null);
        assert!(ensure_command_hooks(&mut root, &["SessionStart"], "cmd", 5));
        assert!(has_command_hook(&root, "cmd"));
        assert!(!has_command_hook(&json!({}), "cmd"));
    }

    fn status(a: &SessionAction) -> Option<SessionStatus> {
        match a {
            SessionAction::Set { status, .. } => Some(*status),
            _ => None,
        }
    }

    #[test]
    fn lifecycle_maps_to_absolute_status() {
        assert_eq!(status(&claude_action("SessionStart", None, None, None, false)), Some(SessionStatus::Idle));
        assert_eq!(status(&claude_action("UserPromptSubmit", None, None, None, false)), Some(SessionStatus::Busy));
        assert_eq!(status(&claude_action("PreToolUse", Some("Bash"), None, None, false)), Some(SessionStatus::Busy));
        assert_eq!(status(&claude_action("Stop", None, None, None, false)), Some(SessionStatus::Idle));
        assert_eq!(claude_action("SessionEnd", None, None, None, false), SessionAction::Delete);
        assert_eq!(claude_action("MessageDisplay", None, None, None, false), SessionAction::Ignore);
    }

    #[test]
    fn dialog_tools_and_permission_are_waiting_with_reason() {
        let a = claude_action("PreToolUse", Some("ExitPlanMode"), None, None, false);
        assert_eq!(status(&a), Some(SessionStatus::Waiting));
        let a = claude_action("PermissionRequest", Some("Bash"), None, None, false);
        assert_eq!(a, SessionAction::Set { status: SessionStatus::Waiting, waiting_for: Some("permission: Bash".into()) });
    }

    #[test]
    fn notification_types_split_waiting_from_noise() {
        assert_eq!(status(&claude_action("Notification", None, Some("permission_prompt"), None, false)), Some(SessionStatus::Waiting));
        assert_eq!(status(&claude_action("Notification", None, Some("agent_needs_input"), None, false)), Some(SessionStatus::Waiting));
        assert_eq!(
            claude_action("Notification", None, Some("elicitation_dialog"), Some("Pick one"), false),
            SessionAction::Set { status: SessionStatus::Waiting, waiting_for: Some("Pick one".into()) }
        );
        // idle_prompt fires after 30 s of no input — it must not flip the status.
        assert_eq!(claude_action("Notification", None, Some("idle_prompt"), None, false), SessionAction::Ignore);
        assert_eq!(claude_action("Notification", None, Some("auth_success"), None, false), SessionAction::Ignore);
    }

    #[test]
    fn every_dialog_outcome_clears_waiting() {
        // The v0 latch: once "waiting", nothing moved it back. Each real outcome now does.
        assert_eq!(status(&claude_action("PostToolUse", Some("Bash"), None, None, false)), Some(SessionStatus::Busy)); // approve
        assert_eq!(status(&claude_action("PermissionDenied", Some("Bash"), None, None, false)), Some(SessionStatus::Busy)); // deny
        assert_eq!(status(&claude_action("UserPromptSubmit", None, None, None, false)), Some(SessionStatus::Busy)); // redirect
        assert_eq!(status(&claude_action("Stop", None, None, None, false)), Some(SessionStatus::Idle)); // end of turn
    }

    #[test]
    fn subagent_events_never_touch_the_session() {
        assert_eq!(claude_action("PreToolUse", Some("Bash"), None, None, true), SessionAction::Ignore);
        assert_eq!(claude_action("Stop", None, None, None, true), SessionAction::Ignore);
    }

    #[test]
    fn stop_with_a_background_script_running_is_a_pause() {
        // As Claude Code 2.1.308 sends it after `run_in_background: true`.
        let shell = json!({ "hook_event_name": "Stop", "background_tasks": [
            { "id": "b3g07y0mw", "type": "shell", "status": "running", "description": "Run the script", "command": "bash run.sh" }
        ], "session_crons": [] });
        assert_eq!(claude_stop_background(&shell), Some(Background::Processes));
        let monitor = json!({ "background_tasks": [{ "id": "m1", "type": "monitor", "status": "running", "description": "CI", "command": "tail -F ci.log" }] });
        assert_eq!(claude_stop_background(&monitor), Some(Background::Processes));
        // The script has reported back: the final Stop lists nothing.
        assert_eq!(claude_stop_background(&json!({ "background_tasks": [], "session_crons": [] })), None);
        assert_eq!(claude_stop_background(&json!({})), None);
        let finished = json!({ "background_tasks": [{ "id": "b1", "type": "shell", "status": "completed", "command": "make" }] });
        assert_eq!(claude_stop_background(&finished), None);
    }

    #[test]
    fn background_work_without_a_process_is_trusted_to_the_next_hook() {
        let workflow = json!({ "background_tasks": [{ "id": "w1", "type": "workflow", "status": "running" }] });
        assert_eq!(claude_stop_background(&workflow), Some(Background::Other));
        let socket = json!({ "background_tasks": [{ "id": "m2", "type": "monitor", "status": "running", "description": "deploys" }] });
        assert_eq!(claude_stop_background(&socket), Some(Background::Other));
        let mixed = json!({ "background_tasks": [
            { "id": "b1", "type": "shell", "status": "running", "command": "make" },
            { "id": "w1", "type": "workflow", "status": "running" }
        ]});
        assert_eq!(claude_stop_background(&mixed), Some(Background::Other));
    }

    #[test]
    fn background_subagents_and_pr_waits_dont_pause_a_stop() {
        let subagent = json!({ "background_tasks": [{ "id": "a1", "type": "subagent", "status": "running" }] });
        assert_eq!(claude_stop_background(&subagent), None);
        let pr_wait = json!({ "background_tasks": [
            { "id": "b2", "type": "shell", "status": "running", "command": "tenx pr wait https://github.com/o/r/pull/7 --since 2026-11-04T10:00:00Z" }
        ]});
        assert_eq!(claude_stop_background(&pr_wait), None);
        // Any other running script still does, next to a PR wait.
        let both = json!({ "background_tasks": [
            { "id": "b2", "type": "shell", "status": "running", "command": "tenx pr wait 7" },
            { "id": "b3", "type": "shell", "status": "running", "command": "cargo test" }
        ]});
        assert_eq!(claude_stop_background(&both), Some(Background::Processes));
    }

    #[test]
    fn a_service_doesnt_pause_a_stop_but_work_next_to_it_does() {
        let service = json!({ "background_tasks": [
            { "id": "b4", "type": "shell", "status": "running", "command": "tenx service -- tilt up backend > tilt.log 2>&1" }
        ]});
        assert_eq!(claude_stop_background(&service), None);
        let with_checks = json!({ "background_tasks": [
            { "id": "b4", "type": "shell", "status": "running", "command": "tenx service -- tilt up" },
            { "id": "m1", "type": "monitor", "status": "running", "command": "gh pr checks 12 --watch" }
        ]});
        assert_eq!(claude_stop_background(&with_checks), Some(Background::Processes));
    }

    #[test]
    fn codex_map_covers_the_lifecycle_and_approval() {
        assert_eq!(status(&codex_action("SessionStart", None, false)), Some(SessionStatus::Idle));
        assert_eq!(status(&codex_action("UserPromptSubmit", None, false)), Some(SessionStatus::Busy));
        assert_eq!(status(&codex_action("PreToolUse", None, false)), Some(SessionStatus::Busy));
        assert_eq!(
            codex_action("PermissionRequest", Some("touch x"), false),
            SessionAction::Set { status: SessionStatus::Waiting, waiting_for: Some("approval: touch x".into()) }
        );
        // Approving runs the command → PostToolUse → busy (clears waiting).
        assert_eq!(status(&codex_action("PostToolUse", None, false)), Some(SessionStatus::Busy));
        assert_eq!(status(&codex_action("Stop", None, false)), Some(SessionStatus::Idle));
        assert_eq!(status(&codex_action("Interrupt", None, false)), Some(SessionStatus::Idle));
        assert_eq!(codex_action("SessionEnd", None, false), SessionAction::Delete);
        assert_eq!(codex_action("PreToolUse", None, true), SessionAction::Ignore);
    }

    #[test]
    fn pi_map_covers_run_and_prompt_lifecycle() {
        assert_eq!(status(&pi_action("session_start", None)), Some(SessionStatus::Idle));
        assert_eq!(status(&pi_action("agent_start", None)), Some(SessionStatus::Busy));
        assert_eq!(
            pi_action("ui_prompt_start", Some("Overwrite file?")),
            SessionAction::Set { status: SessionStatus::Waiting, waiting_for: Some("Overwrite file?".into()) }
        );
        assert_eq!(status(&pi_action("ui_prompt_end", None)), Some(SessionStatus::Busy));
        assert_eq!(status(&pi_action("agent_settled", None)), Some(SessionStatus::Idle));
        assert_eq!(pi_action("session_shutdown", None), SessionAction::Delete);
        assert_eq!(pi_action("turn_start", None), SessionAction::Ignore);
    }
}
