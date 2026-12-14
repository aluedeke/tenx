//! What one agent session needs to drive another's: a title for a session
//! started from a bare question (`tenx ask`), when a `task wait` is over, when
//! a `task send` must not type into a pane, and which part of a transcript is
//! the answer to the last prompt (`task output`).
//!
//! The binary does the polling, the pasting and the file reading; the rules
//! are here.

use crate::status::TaskStatus;
use crate::transcript::{Entry, Role};

/// Longest title `ask_title` produces, in characters (before the ellipsis).
pub const ASK_TITLE_MAX: usize = 60;

/// A task title for a session started from `prompt`: its first non-blank
/// line, whitespace collapsed, cut at a word boundary to [`ASK_TITLE_MAX`]
/// characters with an ellipsis when anything was cut. Empty for a prompt with
/// no visible text — the caller then needs a title from somewhere else.
pub fn ask_title(prompt: &str) -> String {
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        let extra = if out.is_empty() { 0 } else { 1 } + w.chars().count();
        if out.chars().count() + extra > ASK_TITLE_MAX {
            if out.is_empty() {
                // A single word longer than the limit: cut inside it.
                out = w.chars().take(ASK_TITLE_MAX).collect();
            }
            out.push('…');
            return out;
        }
        if i > 0 {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// How a `task wait` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitOutcome {
    /// The turn is over (or nothing is running): read the output.
    Settled,
    /// The task stopped on something only a human (or its orchestrator, with
    /// `task send`) can answer: a dialog, a question, a bell.
    NeedsYou,
    /// The timeout passed with the turn still running.
    TimedOut,
}

impl WaitOutcome {
    /// The process exit code `task wait` reports it with. 1 is left for
    /// ordinary errors (no such task), as everywhere else in tenx.
    pub fn exit_code(self) -> i32 {
        match self {
            WaitOutcome::Settled => 0,
            WaitOutcome::NeedsYou => 2,
            WaitOutcome::TimedOut => 3,
        }
    }
}

/// Whether a task in `status` is still worth waiting on, and if not, how the
/// wait ends. `None` = keep polling.
pub fn wait_outcome(status: TaskStatus) -> Option<WaitOutcome> {
    match status {
        TaskStatus::Working => None,
        TaskStatus::Blocked | TaskStatus::Signaled => Some(WaitOutcome::NeedsYou),
        TaskStatus::Done | TaskStatus::Idle => Some(WaitOutcome::Settled),
    }
}

/// Why `task send` must not paste into a task's agent right now, if it must
/// not. A blocked session has a dialog on screen — a permission prompt, a
/// multiple-choice question — and typed text lands *in the dialog*: a stray
/// `y` or Enter answers it. Those are answered deliberately (`A`/`D` in the
/// column), never as a side effect of a message.
pub fn send_refusal(status: TaskStatus, waiting_for: Option<&str>) -> Option<String> {
    match status {
        TaskStatus::Blocked => Some(match waiting_for {
            Some(r) if !r.is_empty() => format!("the task is waiting on a dialog ({r}) — answer it first, or pass --force"),
            _ => "the task is waiting on a dialog — answer it first, or pass --force".to_string(),
        }),
        _ => None,
    }
}

/// The last exchange in a transcript: the most recent prompt and everything
/// the assistant said after it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Turn {
    pub prompt: Option<String>,
    /// The assistant's prose after the prompt, one item per message, empty
    /// ones (pure tool calls) left out.
    pub replies: Vec<String>,
}

/// Split the last turn out of a parsed transcript. Only a prompt
/// ([`prompt_text`]) starts a turn: not a tool result (Claude records those
/// as `user` lines with no text), not a line the harness injected.
pub fn last_turn(entries: &[Entry]) -> Turn {
    // An interrupt ends the turn it stopped: what was said before it is no
    // answer, so it starts an empty turn here (not in `turns`, which shows it
    // as part of the conversation).
    let interrupt = |e: &Entry| e.role == Role::User && e.text.starts_with("[Request interrupted");
    let start = entries.iter().rposition(|e| prompt_text(e).is_some() || interrupt(e));
    let prompt = start.and_then(|i| prompt_text(&entries[i]).or_else(|| Some(entries[i].text.clone())));
    let from = start.map_or(0, |i| i + 1);
    let replies = entries[from..]
        .iter()
        .filter(|e| e.role == Role::Assistant && !e.text.is_empty())
        .map(|e| e.text.clone())
        .collect();
    Turn { prompt, replies }
}

/// One exchange of a transcript: a prompt, when it was sent (ISO-8601 UTC,
/// when the format records it), and what the assistant said after it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TimedTurn {
    pub at: Option<String>,
    pub prompt: String,
    pub replies: Vec<String>,
}

/// Most exchanges `turns` returns.
pub const TURNS_MAX: usize = 100;
pub const TURNS_DEFAULT: usize = 20;
/// Longest prompt or reply in a `tenx_get_transcript` result, in characters.
pub const TURN_TEXT_MAX: usize = 4000;
/// Most bytes of the turns in one result, measured as the tool result carries
/// them: serialized as JSON and that JSON embedded once more as a string. A
/// client such as Claude on the web refuses a tool result much larger.
pub const TURNS_TOTAL_MAX: usize = 60_000;

/// What Claude Code writes as a `user` line that no one typed, when the line
/// isn't marked as such (`isMeta` lines are `Role::Other` already, see
/// `transcript`): system reminders, notifications and command output (in
/// these tags), a skill's body, the marker of an interrupted turn, a
/// compaction summary.
const INJECTED_PREFIXES: &[&str] = &[
    "<system-reminder>",
    "<task-notification>",
    "<local-command-",
    "<bash-stdout>",
    "<bash-stderr>",
    "Base directory for this skill",
    "[Request interrupted",
    "This session is being continued from a previous conversation",
    "Caveat: The messages below were generated",
];

/// The text between `<tag>` and `</tag>`, trimmed.
fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{name}>"))? + start;
    Some(text[start..end].trim())
}

/// The prompt an entry is, as a person would read it — `None` for anything
/// else: an assistant line, a tool result, a line the harness injected. A
/// typed slash command (`<command-name>/review</command-name>`) reads as
/// `/review` with its arguments, a `!` command as `!ls`.
pub fn prompt_text(e: &Entry) -> Option<String> {
    if e.role != Role::User || e.text.is_empty() {
        return None;
    }
    let t = e.text.as_str();
    // Only as Claude Code writes them: at the start, not quoted in a prompt.
    if (t.starts_with("<command-message>") || t.starts_with("<command-name>"))
        && let Some(name) = tag(t, "command-name")
    {
        let args = tag(t, "command-args").unwrap_or("");
        return Some(format!("{name} {args}").trim_end().to_string());
    }
    if t.starts_with("<bash-input>")
        && let Some(cmd) = tag(t, "bash-input")
    {
        return Some(format!("!{cmd}"));
    }
    if INJECTED_PREFIXES.iter().any(|p| t.starts_with(p)) {
        return None;
    }
    Some(t.to_string())
}

/// Where the last `prompts` exchanges of `entries` start: the index of the
/// `prompts`-th prompt from the end, `None` when there are fewer — the caller
/// then reads further back, or takes all it has.
pub fn tail_start(entries: &[Entry], prompts: usize) -> Option<usize> {
    let mut seen = 0;
    for (i, e) in entries.iter().enumerate().rev() {
        if prompt_text(e).is_some() {
            seen += 1;
            if seen == prompts {
                return Some(i);
            }
        }
    }
    None
}

/// Whether to read the transcript again for a reply that isn't there yet:
/// the turn is over (done, or ended with a bell, or the session ended) but
/// its reply hasn't reached the file. A working agent or one waiting on a
/// dialog has no reply on the way.
pub fn awaits_reply(has_reply: bool, status: TaskStatus) -> bool {
    !has_reply && !matches!(status, TaskStatus::Working | TaskStatus::Blocked)
}

/// The last `max` exchanges of a transcript, oldest first — the conversation
/// as a chat shows it (`tenx_get_transcript`). A prompt ([`prompt_text`])
/// starts an exchange; a tool result or a line the harness injected doesn't,
/// and only the assistant's prose counts as a reply. Anything said before the
/// first prompt is left out. A message typed while the agent works is a
/// prompt of its own (Claude records it as a queued command).
pub fn turns(entries: &[Entry], max: usize) -> Vec<TimedTurn> {
    let mut out: Vec<TimedTurn> = Vec::new();
    for e in entries {
        if let Some(prompt) = prompt_text(e) {
            out.push(TimedTurn { at: e.iso.clone(), prompt, replies: vec![] });
        } else if e.role == Role::Assistant && !e.text.is_empty()
            && let Some(t) = out.last_mut()
        {
            t.replies.push(e.text.clone());
        }
    }
    let skip = out.len().saturating_sub(max);
    out.split_off(skip)
}

fn cut(text: &mut String, max: usize) {
    if text.chars().count() > max {
        *text = text.chars().take(max - 1).collect();
        text.push('…');
    }
}

/// Fits turns into one tool result: each prompt and reply cut to
/// [`TURN_TEXT_MAX`] characters (an ellipsis marks a cut), then the oldest
/// turns dropped until their JSON fits [`TURNS_TOTAL_MAX`] bytes. Returns how
/// many were dropped. The newest turn is always kept; when it alone is too
/// long, its oldest replies go (a `[…]` reply first marks it).
pub fn cap_turns(mut turns: Vec<TimedTurn>) -> (Vec<TimedTurn>, usize) {
    for t in &mut turns {
        cut(&mut t.prompt, TURN_TEXT_MAX);
        for r in &mut t.replies {
            cut(r, TURN_TEXT_MAX);
        }
    }
    let size = |t: &TimedTurn| serde_json::to_string(t).and_then(|j| serde_json::to_string(&j)).map_or(0, |j| j.len() + 1);
    let mut total: usize = turns.iter().map(size).sum();
    let mut dropped = 0;
    while total > TURNS_TOTAL_MAX && turns.len() - dropped > 1 {
        total -= size(&turns[dropped]);
        dropped += 1;
    }
    let mut kept = turns.split_off(dropped);
    if let Some(last) = kept.last_mut()
        && size(last) > TURNS_TOTAL_MAX
    {
        let mut cut_replies = false;
        while last.replies.len() > 1 && size(last) > TURNS_TOTAL_MAX {
            if cut_replies {
                last.replies.remove(1);
            } else {
                last.replies[0] = "[…]".into();
                cut_replies = true;
            }
        }
    }
    (kept, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(role: Role, text: &str) -> Entry {
        Entry { hm: String::new(), iso: None, role, text: text.into(), tools: vec![], title: None }
    }

    #[test]
    fn ask_title_takes_the_first_line_and_cuts_on_a_word() {
        assert_eq!(ask_title("  \n how do  I rebase?\nmore"), "how do I rebase?");
        let long = "why does the watcher keep a pidfile instead of a lock and what happens when it dies";
        let t = ask_title(long);
        assert!(t.ends_with('…'));
        assert!(t.chars().count() <= ASK_TITLE_MAX + 1);
        assert!(long.starts_with(t.trim_end_matches('…')));
        assert_eq!(ask_title(&"x".repeat(80)).chars().count(), ASK_TITLE_MAX + 1);
        assert_eq!(ask_title("   "), "");
    }

    #[test]
    fn wait_ends_on_anything_but_working() {
        assert_eq!(wait_outcome(TaskStatus::Working), None);
        assert_eq!(wait_outcome(TaskStatus::Done), Some(WaitOutcome::Settled));
        assert_eq!(wait_outcome(TaskStatus::Idle), Some(WaitOutcome::Settled));
        assert_eq!(wait_outcome(TaskStatus::Blocked), Some(WaitOutcome::NeedsYou));
        assert_eq!(wait_outcome(TaskStatus::Signaled), Some(WaitOutcome::NeedsYou));
        assert_eq!(WaitOutcome::TimedOut.exit_code(), 3);
    }

    #[test]
    fn send_refuses_only_a_blocked_task() {
        assert!(send_refusal(TaskStatus::Blocked, Some("permission")).unwrap().contains("permission"));
        assert!(send_refusal(TaskStatus::Blocked, None).is_some());
        for s in [TaskStatus::Working, TaskStatus::Done, TaskStatus::Idle, TaskStatus::Signaled] {
            assert_eq!(send_refusal(s, None), None);
        }
    }

    #[test]
    fn last_turn_skips_tool_results_and_silent_messages() {
        let entries = vec![
            entry(Role::User, "first"),
            entry(Role::Assistant, "old answer"),
            entry(Role::User, "second"),
            entry(Role::Assistant, ""),
            entry(Role::User, ""), // a tool result
            entry(Role::Assistant, "looking"),
            entry(Role::Other, "x"),
            entry(Role::Assistant, "done"),
        ];
        let t = last_turn(&entries);
        assert_eq!(t.prompt.as_deref(), Some("second"));
        assert_eq!(t.replies, vec!["looking", "done"]);
        assert_eq!(last_turn(&[]), Turn::default());
    }

    #[test]
    fn turns_split_the_conversation_and_keep_the_last() {
        let mut first = entry(Role::User, "first");
        first.iso = Some("2026-12-14T10:00:00Z".into());
        let entries = vec![
            entry(Role::Assistant, "before any prompt"),
            first,
            entry(Role::Assistant, "old answer"),
            entry(Role::User, "second"),
            entry(Role::Assistant, ""),
            entry(Role::User, ""), // a tool result
            entry(Role::Assistant, "looking"),
            entry(Role::Other, "x"),
            entry(Role::Assistant, "done"),
            entry(Role::User, "third, no reply yet"),
        ];
        let all = turns(&entries, TURNS_MAX);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0], TimedTurn { at: Some("2026-12-14T10:00:00Z".into()), prompt: "first".into(), replies: vec!["old answer".into()] });
        assert_eq!(all[1].replies, vec!["looking", "done"]);
        assert!(all[2].replies.is_empty());
        let last = turns(&entries, 2);
        assert_eq!(last.iter().map(|t| t.prompt.as_str()).collect::<Vec<_>>(), vec!["second", "third, no reply yet"]);
        assert!(turns(&[], 5).is_empty());
        // The last of them is the turn `last_turn` reports.
        assert_eq!(last_turn(&entries).prompt.as_deref(), Some(all[2].prompt.as_str()));
    }

    #[test]
    fn turns_skip_what_the_harness_wrote_as_the_user() {
        let entries = vec![
            entry(Role::User, "real question"),
            entry(Role::Assistant, "first part"),
            entry(Role::User, "<system-reminder>\nnote\n</system-reminder>"),
            entry(Role::User, "<task-notification>\n<task-id>x</task-id>"),
            entry(Role::User, "Base directory for this skill: /x"),
            entry(Role::User, "[Request interrupted by user]"),
            entry(Role::User, "This session is being continued from a previous conversation that ran out of context."),
            entry(Role::Assistant, "second part"),
        ];
        let t = turns(&entries, TURNS_MAX);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].replies, vec!["first part", "second part"]);
        // `last_turn` (tenx_get_output) splits the same way, but for an
        // interrupt, which ends its turn there.
        let entries: Vec<_> = entries.into_iter().filter(|e| !e.text.starts_with("[Request")).collect();
        assert_eq!(last_turn(&entries), Turn { prompt: Some("real question".into()), replies: vec!["first part".into(), "second part".into()] });
        let p = |t: &str| prompt_text(&entry(Role::User, t));
        assert_eq!(p("<div> is misaligned").as_deref(), Some("<div> is misaligned"));
        assert_eq!(
            p("<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>42</command-args>").as_deref(),
            Some("/review 42")
        );
        assert_eq!(p("<command-name>/clear</command-name>\n<command-args></command-args>").as_deref(), Some("/clear"));
        assert_eq!(p("<bash-input>ls</bash-input>").as_deref(), Some("!ls"));
        assert_eq!(p("<bash-stdout>x</bash-stdout><bash-stderr></bash-stderr>"), None);
        assert_eq!(prompt_text(&entry(Role::Assistant, "hi")), None);
    }

    #[test]
    fn tail_start_finds_the_nth_prompt_from_the_end() {
        let entries = vec![
            entry(Role::User, "one"),
            entry(Role::Assistant, "a"),
            entry(Role::User, "two"),
            entry(Role::User, "<system-reminder>x</system-reminder>"),
            entry(Role::User, "three"),
            entry(Role::Assistant, "c"),
        ];
        assert_eq!(tail_start(&entries, 1), Some(4));
        assert_eq!(tail_start(&entries, 2), Some(2));
        assert_eq!(tail_start(&entries, 3), Some(0));
        assert_eq!(tail_start(&entries, 4), None);
    }

    #[test]
    fn a_reply_is_awaited_only_after_a_finished_turn() {
        for s in [TaskStatus::Done, TaskStatus::Signaled, TaskStatus::Idle] {
            assert!(awaits_reply(false, s));
            assert!(!awaits_reply(true, s));
        }
        for s in [TaskStatus::Working, TaskStatus::Blocked] {
            assert!(!awaits_reply(false, s));
        }
    }

    #[test]
    fn an_interrupt_ends_the_last_turn_but_not_the_conversation() {
        let entries = vec![
            entry(Role::User, "write it"),
            entry(Role::Assistant, "half of it"),
            entry(Role::User, "[Request interrupted by user]"),
        ];
        let t = last_turn(&entries);
        assert_eq!(t.prompt.as_deref(), Some("[Request interrupted by user]"));
        assert!(t.replies.is_empty());
        assert_eq!(turns(&entries, 5).len(), 1);
        assert_eq!(prompt_text(&entry(Role::User, "why does <bash-input>ls</bash-input> show?")).as_deref(), Some("why does <bash-input>ls</bash-input> show?"));
    }

    #[test]
    fn cap_turns_cuts_long_texts_and_drops_the_oldest() {
        let turn = |p: &str, n: usize| TimedTurn { at: None, prompt: p.into(), replies: vec!["x".repeat(n)] };
        let (t, dropped) = cap_turns(vec![turn("a", 10)]);
        assert_eq!((t[0].replies[0].len(), dropped), (10, 0));
        let (t, _) = cap_turns(vec![turn("a", TURN_TEXT_MAX + 50)]);
        assert_eq!(t[0].replies[0].chars().count(), TURN_TEXT_MAX);
        assert!(t[0].replies[0].ends_with('…'));
        let many: Vec<_> = (0..40).map(|i| turn(&i.to_string(), TURN_TEXT_MAX)).collect();
        let (t, dropped) = cap_turns(many);
        assert_eq!(dropped, 40 - t.len());
        assert!(t.len() < 40 && !t.is_empty());
        assert_eq!(t.last().unwrap().prompt, "39");
        let json = serde_json::to_string(&serde_json::to_string(&t).unwrap()).unwrap();
        assert!(json.len() <= TURNS_TOTAL_MAX + 100);
        // One turn longer than the limit keeps its newest replies.
        let long = TimedTurn { at: None, prompt: "p".into(), replies: (0..40).map(|i| format!("{i} {}", "y".repeat(3000))).collect() };
        let (t, dropped) = cap_turns(vec![long]);
        assert_eq!(dropped, 0);
        assert_eq!(t[0].replies[0], "[…]");
        assert!(t[0].replies.last().unwrap().starts_with("39 "));
        assert!(serde_json::to_string(&serde_json::to_string(&t[0]).unwrap()).unwrap().len() <= TURNS_TOTAL_MAX);
    }
}
