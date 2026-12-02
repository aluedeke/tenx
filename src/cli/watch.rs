//! The attention watcher: a detached background process that resolves every
//! task on a timer, and is the session's single source of "what is happening
//! right now" for anything that needs telling rather than asking.
//!
//! Everything else in tenx only knows a task's state while you're looking at a
//! list. This is the piece that watches when you aren't — the gap that let eight
//! tasks sit 18-23 hours waiting on an answer nobody knew they wanted.
//!
//! **Several consumers, one resolve pass** ([`resolve_all`]):
//!
//! - a desktop notification on the edge into a needs-you state (`Blocked`, or
//!   a bell → `Signaled`), debounced, so you hear about a prompt while you're
//!   in another app;
//! - the tmux status line, via per-window `@tenx_status` and the global
//!   `@tenx_right` user options ([`push_status`]), which is how every window
//!   learns that a task you *aren't* looking at changed state;
//! - a transcript pane for each background agent ([`pane_new_agents`]);
//! - the per-task `.tenx-live.json` cache of ports and PRs ([`refresh_live`]);
//! - the development-channels warning, for tasks that opted in
//!   ([`confirm_dev_channels`]).
//!
//! Notification and status line deliberately differ on `Done`: a finished
//! turn fires after every single turn, which is noise as a desktop popup and
//! exactly the right thing to show quietly in a status line.
//!
//! **Lifecycle.** `tenx` is the only way into the session, and `main::open()`
//! is the single funnel for every entry path, so [`ensure_running`] hangs off
//! it: start the session, get a watcher. It exits on its own once the tmux
//! server is gone, so it can't outlive what it's watching.
//!
//! **Why polling rather than a filesystem watch.** `~/.claude/sessions` is
//! push-updated by Claude Code, so watching it looks right — but a full
//! resolve costs ~5 ms (measured on 6 workspaces / 43 tasks), which at this
//! interval is a rounding error, and tmux's bell flags have to be polled
//! anyway. If this ever gets expensive, the answer is to watch the directory,
//! not to poll less often.

use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::workspace::{self, TaskStatus, Workspace};

/// How often to resolve every task. Cheap enough (~5 ms) that the interval is
/// set by how fast you want to hear, not by cost.
const POLL: Duration = Duration::from_secs(2);
/// Scheduled tasks are looked at every this many polls (about a minute): a
/// slot is a minute, and a tick reads every schedule and run on disk.
const SCHEDULE_POLLS: u32 = 30;

/// A task must still be waiting on the *next* poll before it earns a
/// notification. Approving a permission prompt within a couple of seconds is
/// normal working rhythm, not something to interrupt yourself over.
const DEBOUNCE_POLLS: u32 = 1;

/// Check whether the session is still alive every this many polls.
const SESSION_CHECK_POLLS: u32 = 15;

/// Consecutive failed session checks before exiting. The watcher is started
/// *before* `create_and_attach_session` returns, so the session legitimately
/// doesn't exist yet for the first moments of its life.
const SESSION_MISSES_BEFORE_EXIT: u32 = 3;

/// Run the watch loop until the tenx zellij session goes away. Blocks; this is
/// the body of the detached process, not something to call inline.
pub fn run() -> Result<()> {
    // The guard belongs here, not only in `ensure_running`: `tenx watch` is a
    // real command someone can run twice, and two watchers means two
    // notifications for one prompt.
    if running() {
        eprintln!("tenx watch: already running");
        return Ok(());
    }
    write_pidfile()?;

    // Prime from the current state: anything already waiting when the watcher
    // starts has been waiting since before we existed, and firing a burst of
    // notifications for a backlog is not "attention", it's noise. Same
    // reasoning for secrets-pending, tracked in parallel — an independent
    // condition from `blocked` (a task can be idle and still have a pending
    // secrets request left over from an agent that already finished).
    let primed = resolve_all();
    let mut attention = Attention::primed(&primed);
    let mut tick: u32 = 0;
    let mut session_misses: u32 = 0;
    // Agents already given a pane. Primed from the current state: agents
    // running before the watcher started were either paned by a previous
    // watcher or predate this feature; either way a pane now would be a
    // surprise, not news.
    let mut paned: HashSet<(PathBuf, u32)> = primed.agents.iter().map(|a| (a.cwd.clone(), a.pid)).collect();
    let mut lookups = Lookups::new();
    // Deliberately not seeded from `primed`: the session is still being created
    // at this point (see SESSION_MISSES_BEFORE_EXIT), so no status bar exists to
    // receive a push yet. Starting empty means the first tick always publishes,
    // which is what gives a freshly opened session its initial state.
    let mut published = String::new();
    // What tmux holds already, per option (`push_status`): only real changes
    // are set, since every `set-option` redraws every client.
    let mut pushed = Pushed::new();
    // Tasks whose window was open on the last pass. A window that disappears
    // without tenx closing it — its last pane exited, `tmux kill-window`, the
    // server stopped — still ends the session its secrets were released to.
    let mut open_tasks = primed.open_tasks.clone().unwrap_or_default();
    let mut scheduler = crate::cli::schedule::Ticker::default();
    let mut awake = crate::cli::schedule::Awake::default();

    loop {
        std::thread::sleep(POLL);
        tick = tick.wrapping_add(1);

        // Registry housekeeping: tenx owns the session records now, so a crashed
        // agent's file is ours to reap. The reader pid-checks too, so this only
        // stops dead files from piling up — it is not what keeps state honest.
        workspace::sessions::prune_dead();

        let snapshot = resolve_all();
        for (note, title) in attention.step(&snapshot) {
            notify(note, title);
        }
        crate::cli::agentnotify::fire_armed(&snapshot.turns);

        for dir in tenx_core::secrets::closed_windows(&open_tasks, snapshot.open_tasks.as_ref()) {
            let _ = crate::cli::secrets::forget_released(&dir);
            crate::cli::service::stop_in(&dir);
        }
        if let Some(now) = &snapshot.open_tasks {
            open_tasks.clone_from(now);
        }

        pane_new_agents(&snapshot.agents, &snapshot.windows, &mut paned);
        crate::tmux::close_orphans();
        confirm_dev_channels(&snapshot.windows);
        let live_changed = refresh_live(&snapshot.live_targets, &mut lookups);

        // Publish last. Only on a real change, so a quiet session sends
        // nothing at all: `digest` covers state, `live_changed` the cached
        // ports/PRs (which `push_status` reads back after the refresh).
        let current = digest(&snapshot.tasks);
        if current != published || live_changed {
            published = current;
            push_status(&snapshot.tasks, &snapshot.windows, &mut pushed);
        }

        // The first pass soon after start, so a slot missed while the server
        // was down is caught up at once, then about once a minute.
        if tick % SCHEDULE_POLLS == 1 {
            awake.set(scheduler.tick() > 0);
        }

        if tick.is_multiple_of(SESSION_CHECK_POLLS) {
            let alive = crate::tmux::server_running();
            session_misses = if alive { 0 } else { session_misses + 1 };
            if session_misses >= SESSION_MISSES_BEFORE_EXIT {
                // The server is gone, so every window it had is closed.
                for dir in &open_tasks {
                    let _ = crate::cli::secrets::forget_released(dir);
                    crate::cli::service::stop_in(dir);
                }
                let _ = std::fs::remove_file(pid_path()?);
                return Ok(());
            }
        }
    }
}

/// The three "needs you" edges a notification is for, tracked the same way
/// (`tenx_core::edge`) — shared with `tenx web`'s push notifications, so a
/// phone buzzes on exactly the prompts the desktop does.
pub(crate) struct Attention {
    /// Blocked or signaled: a prompt, or a bell from anything in the window.
    blocked: tenx_core::edge::Edges,
    /// A secrets *release* request. Independent of `blocked`: the marker
    /// outlives the session that wrote it, so this fires and clears out of
    /// step with it for the same task.
    secrets: tenx_core::edge::Edges,
    /// A secrets *value* request (`set`'s queue): a human needs to type in a
    /// value for something that doesn't exist yet — a different action from
    /// releasing something already sealed.
    secrets_set: tenx_core::edge::Edges,
    /// A schedule an agent added or asked to turn on, waiting for a person's
    /// approval (`cli::schedule::pending_approvals`).
    approvals: tenx_core::edge::Edges,
}

impl Attention {
    /// Anything already waiting when tracking starts has been waiting since
    /// before we existed: a burst of notifications for a backlog is noise.
    pub(crate) fn primed(snapshot: &Snapshot) -> Attention {
        let keys = |v: &[(String, Note)]| v.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        Attention {
            blocked: tenx_core::edge::Edges::primed(keys(&snapshot.blocked), DEBOUNCE_POLLS),
            secrets: tenx_core::edge::Edges::primed(keys(&snapshot.secrets_pending), DEBOUNCE_POLLS),
            secrets_set: tenx_core::edge::Edges::primed(keys(&snapshot.secrets_pending_set), DEBOUNCE_POLLS),
            approvals: tenx_core::edge::Edges::primed(keys(&snapshot.approvals), DEBOUNCE_POLLS),
        }
    }

    /// One poll: every note to send now, with its notification title.
    pub(crate) fn step<'s>(&mut self, snapshot: &'s Snapshot) -> Vec<(&'s Note, &'static str)> {
        let mut out = Vec::new();
        for (edges, list, title) in [
            (&mut self.blocked, &snapshot.blocked, "tenx — needs input"),
            (&mut self.secrets, &snapshot.secrets_pending, "tenx — secrets pending"),
            (&mut self.secrets_set, &snapshot.secrets_pending_set, "tenx — secret value needed"),
            (&mut self.approvals, &snapshot.approvals, "tenx — schedule waits for approval"),
        ] {
            let keys: Vec<&str> = list.iter().map(|(k, _)| k.as_str()).collect();
            for key in edges.step(&keys) {
                if let Some((_, note)) = list.iter().find(|(k, _)| k == key) {
                    out.push((note, title));
                }
            }
        }
        out
    }
}

/// What to say about a task that started waiting — for a `blocked` edge,
/// `reason` is Claude Code's own waiting-for label; for a secrets-pending
/// edge, it's the joined names of what's pending (`cli::secrets::enqueue_pending`,
/// `decrypt`'s non-interactive fallback).
pub(crate) struct Note {
    pub(crate) task: String,
    pub(crate) workspace: String,
    pub(crate) reason: Option<String>,
    /// The task's id as front ends name it: `<workspace name>/<slug>`
    /// (`column::view::row_id`).
    pub(crate) id: String,
    /// The task's slug.
    pub(crate) slug: String,
    /// What the edge is into: `blocked` or `signaled` (`TaskStatus::token`),
    /// or `secrets`.
    pub(crate) status: &'static str,
    /// A secrets request (release or value), which a front end answers with
    /// the unlock prompt rather than by switching to the task.
    pub(crate) secrets: bool,
    /// A schedule waiting for approval, as `<workspace name>/<schedule>`:
    /// then `task` is the schedule's title and `id`/`slug` name the task
    /// that asked, if any. A front end answers it with the approval form.
    pub(crate) approve: Option<String>,
}

/// A task with a live session as one resolve pass saw it — what tells a
/// finished turn (`tenx_core::mcppush::Turns`).
pub(crate) struct TurnState {
    /// `<workspace name>/<slug>`, as `Note::id`.
    pub(crate) id: String,
    pub(crate) workspace: String,
    pub(crate) slug: String,
    pub(crate) title: String,
    /// The task directory.
    pub(crate) dir: PathBuf,
    pub(crate) status: TaskStatus,
    pub(crate) changed: Option<std::time::SystemTime>,
}

/// A secrets notification's text: the names, then the distinct reasons the
/// agent gave for them (`tenx secrets need --why`) — what you need to decide
/// before switching to the task at all.
fn secrets_reason(names: &[String], why: &[(String, String)]) -> String {
    let mut reasons: Vec<&str> = Vec::new();
    for (_, w) in why.iter().filter(|(n, w)| names.contains(n) && !w.is_empty()) {
        if !reasons.contains(&w.as_str()) {
            reasons.push(w);
        }
    }
    if reasons.is_empty() { names.join(", ") } else { format!("{} — {}", names.join(", "), reasons.join("; ")) }
}

/// One resolve pass over every task, serving both consumers.
///
/// The desktop notification needs the blocked *edge*; the status bar needs every
/// task's current state. Deriving both from a single pass is what keeps them
/// from ever disagreeing about what a task is doing — and the loop already
/// walked every task to find the blocked ones, it just threw the rest away.
pub(crate) struct Snapshot {
    /// Tasks currently blocked, keyed by workspace dir + slug.
    blocked: Vec<(String, Note)>,
    /// Tasks with a pending secrets *release* request, keyed the same way.
    /// Independent of `blocked` — this is `cli::secrets::enqueue_pending`'s
    /// marker (`decrypt`'s non-interactive fallback), which outlives the
    /// session that wrote it.
    secrets_pending: Vec<(String, Note)>,
    /// Tasks with a pending secrets *value* request — `set`'s non-interactive
    /// fallback (`cli::secrets::enqueue_pending_set`), meaning a human needs
    /// to type in a value for something that doesn't exist yet. Tracked
    /// separately from `secrets_pending` above: different marker file,
    /// different fulfillment action.
    secrets_pending_set: Vec<(String, Note)>,
    /// Schedules waiting for a person's approval, keyed by workspace dir +
    /// schedule name.
    approvals: Vec<(String, Note)>,
    /// Background agents (`--bg`, any non-interactive kind) running under a
    /// task. The watcher gives each a pane in its task's window the first
    /// time it sees it.
    agents: Vec<Agent>,
    /// Every task, for the live-facts refresh (`refresh_live`): where it is,
    /// which repos it has, and whether it's active (open window or a live
    /// session), which sets how eagerly its PR is re-checked.
    live_targets: Vec<LiveTarget>,
    /// The session's windows as listed for this pass — one `list-windows`
    /// serves signals, agent panes and the status push.
    windows: Vec<crate::tmux::Window>,
    /// Task directories with an open window, matched by the window's
    /// `@tenx_task_dir` tag (`tmux::window_owned_by`, no pane fallback: a
    /// window too old to carry the tag is never counted, so it is never
    /// counted as closed either). `None` when the listing is empty, which a
    /// running session never is — see `tenx_core::secrets::closed_windows`.
    open_tasks: Option<HashSet<PathBuf>>,
    /// Tasks with a live Claude Code session, in the shared wire shape
    /// (`workspace::task_json`).
    ///
    /// `Idle` tasks are omitted rather than sent as idle: `Idle` *is* "no live
    /// session", so absence carries the same information, and a reader that
    /// knows its own slug reads "not in this list" as idle. It matters because
    /// pipe latency scales with payload size — measured on this workspace set,
    /// 41 tasks is 10.3 KB and ~0.5 s to deliver, the 11 live ones are 2.8 KB
    /// and ~0.17 s. Sending everything would make the cost grow with how many
    /// tasks you have ever created; sending the live ones makes it grow with how
    /// many agents are actually running.
    tasks: Vec<serde_json::Value>,
    /// Every task that isn't idle, for `tenx web`'s turn events.
    pub(crate) turns: Vec<TurnState>,
}

struct LiveTarget {
    slug: String,
    path: PathBuf,
    repos: Vec<String>,
    active: bool,
    /// The agent whose transcript holds the task's links, and its live
    /// session's id when one runs in the task directory.
    agent: String,
    session: Option<String>,
}

struct Agent {
    slug: String,
    cwd: PathBuf,
    pid: u32,
    session_id: Option<String>,
    agent: String,
}

pub(crate) fn resolve_all() -> Snapshot {
    let sessions = workspace::sessions::sessions();
    let windows = crate::tmux::list_windows().unwrap_or_default();
    let signals = crate::tmux::signals_from(&windows);
    let mut blocked = Vec::new();
    let mut secrets_pending = Vec::new();
    let mut secrets_pending_set = Vec::new();
    let mut agents = Vec::new();
    let mut live_targets = Vec::new();
    let mut tasks: Vec<(Option<std::time::SystemTime>, serde_json::Value)> = Vec::new();
    let mut open_tasks = HashSet::new();
    let mut turns = Vec::new();
    let no_pane_paths = HashMap::new();
    let workspaces = workspace::registered_workspaces();
    let approvals = approval_notes(&workspaces);
    for ws in workspaces {
        for task in ws.tasks().unwrap_or_default() {
            if windows.iter().any(|w| w.name == task.name && crate::tmux::window_owned_by(w, &no_pane_paths, &task.path)) {
                open_tasks.insert(task.path.clone());
            }
            let state = workspace::resolve_task_state(&task.path, &sessions, &signals);
            let key = format!("{}/{}", ws.dir.display(), task.name);
            // The task's interactive session, matched as its status is: an
            // agent that has `cd`-ed into a repo is still the task's. Not a
            // background agent, whose transcript is its own.
            let mine = tenx_core::status::sessions_for(&sessions, &task.path);
            let main = mine.iter().find(|s| s.kind == "interactive").or_else(|| mine.iter().find(|s| s.kind != "bg")).copied();
            live_targets.push(LiveTarget {
                slug: task.name.clone(),
                path: task.path.clone(),
                repos: task.repos.clone(),
                active: state.status != TaskStatus::Idle || signals.contains_key(&task.name),
                agent: match main {
                    Some(s) if !s.agent.is_empty() => s.agent.clone(),
                    _ => crate::agent::agent_for(&ws, &task.path).as_str().to_string(),
                },
                session: main.and_then(|s| s.session_id.clone()),
            });
            for s in tenx_core::status::sessions_for(&sessions, &task.path) {
                if s.kind != "interactive" && s.cwd != task.path {
                    agents.push(Agent {
                        slug: task.name.clone(),
                        cwd: s.cwd.clone(),
                        pid: s.pid,
                        session_id: s.session_id.clone(),
                        agent: s.agent.clone(),
                    });
                }
            }
            // `Blocked` and `Signaled` are both "waiting on you" edges — a
            // prompt, or a bell from anything in the window. One list, one
            // debounce, one notification shape.
            if state.status.needs_you() {
                blocked.push((
                    key.clone(),
                    Note {
                        task: task.display_name.clone(),
                        workspace: ws.config.name.clone(),
                        id: format!("{}/{}", ws.config.name, task.name),
                        reason: state.waiting_for.clone(),
                        slug: task.name.clone(),
                        status: state.status.token(),
                        secrets: false,
                        approve: None,
                    },
                ));
            }
            let pending_names = workspace::secrets_pending(&task.path);
            let why = workspace::secrets_why(&task.path);
            if !pending_names.is_empty() {
                secrets_pending.push((
                    key.clone(),
                    Note {
                        task: task.display_name.clone(),
                        workspace: ws.config.name.clone(),
                        id: format!("{}/{}", ws.config.name, task.name),
                        reason: Some(secrets_reason(&pending_names, &why)),
                        slug: task.name.clone(),
                        status: "secrets",
                        secrets: true,
                        approve: None,
                    },
                ));
            }
            let pending_set_names = workspace::secrets_pending_set(&task.path);
            if !pending_set_names.is_empty() {
                secrets_pending_set.push((
                    key,
                    Note {
                        task: task.display_name.clone(),
                        workspace: ws.config.name.clone(),
                        id: format!("{}/{}", ws.config.name, task.name),
                        reason: Some(format!(
                            "{} ({})",
                            secrets_reason(&pending_set_names, &why),
                            // Said in the notification, so the value can be copied before opening it.
                            if workspace::secrets_clipboard(&task.path).iter().any(|n| pending_set_names.contains(n)) {
                                "needs value — copy it"
                            } else {
                                "needs value"
                            }
                        )),
                        slug: task.name.clone(),
                        status: "secrets",
                        secrets: true,
                        approve: None,
                    },
                ));
            }
            // Idle tasks are normally omitted (see `Snapshot::tasks` docs), but
            // a task with a pending secrets request still needs to reach the
            // status bar even with no live session — that's exactly the case
            // of an agent that requested a secret and then finished or was
            // closed before you unlocked it.
            if state.status != TaskStatus::Idle {
                turns.push(TurnState {
                    id: format!("{}/{}", ws.config.name, task.name),
                    workspace: ws.config.name.clone(),
                    slug: task.name.clone(),
                    title: task.display_name.clone(),
                    dir: task.path.clone(),
                    status: state.status,
                    changed: state.changed,
                });
            }
            if state.status != TaskStatus::Idle || !pending_names.is_empty() || !pending_set_names.is_empty() {
                tasks.push((state.changed, workspace::task_json(&ws, &task, &state)));
            }
        }
    }
    // Newest activity first, matching what `tenx task list --json` promises for
    // the same shape. Same bytes in a different order is still a different wire
    // format to anyone who reads position; cheap to guarantee here, awkward to
    // rediscover in a consumer that assumed it.
    tasks.sort_by_key(|t| std::cmp::Reverse(t.0));
    Snapshot {
        blocked,
        secrets_pending,
        secrets_pending_set,
        approvals,
        agents,
        live_targets,
        open_tasks: (!windows.is_empty()).then_some(open_tasks),
        windows,
        tasks: tasks.into_iter().map(|(_, v)| v).collect(),
        turns,
    }
}

/// Every schedule waiting for approval, as the notes its edge sends.
fn approval_notes(workspaces: &[Workspace]) -> Vec<(String, Note)> {
    crate::cli::schedule::pending_approvals(workspaces)
        .into_iter()
        .map(|p| {
            let title = p.title.clone();
            let id = p.request.task.clone().unwrap_or_default();
            let slug = id.split_once('/').map(|(_, s)| s.to_string()).unwrap_or_default();
            let when = tenx_core::schedule::when_label(&p.file);
            let reason = match (&p.request.why, p.changed) {
                (Some(why), _) => format!("schedule {when} · {why}"),
                (None, true) => format!("schedule {when} · on in its file, but not as you approved it — off until you do"),
                (None, false) => format!("schedule {when} · approve it to turn it on"),
            };
            (
                // What it says too: changed again while it waits (not just a
                // comment), it is a new edge and notifies again.
                format!("{}/schedules/{}#{}", p.ws.dir.display(), p.name, tenx_core::schedule::content_hash(&p.file)),
                Note {
                    task: title,
                    workspace: p.ws.config.name.clone(),
                    reason: Some(reason),
                    id,
                    slug,
                    status: "schedule",
                    secrets: false,
                    approve: Some(p.id.clone()),
                },
            )
        })
        .collect()
}

/// A task's own PRs and the other PRs it links to.
type PrFound = (Vec<crate::live::PrInfo>, Vec<crate::live::PrInfo>);

/// One kind of lookup that runs on a helper thread, one batch at a time.
/// The thread only *fetches*; every write to `.tenx-live.json` happens on
/// the watch thread, so the lookups can't race each other's
/// read-modify-write. An empty path is a batch's last message.
struct Helper<T> {
    busy: bool,
    tx: std::sync::mpsc::Sender<(PathBuf, Option<T>)>,
    rx: std::sync::mpsc::Receiver<(PathBuf, Option<T>)>,
}

impl<T: Send + 'static> Helper<T> {
    fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Helper { busy: false, tx, rx }
    }

    /// The finished lookups: `None` is a failed one.
    fn landed(&mut self) -> Vec<(PathBuf, Option<T>)> {
        let mut out = Vec::new();
        while let Ok((path, found)) = self.rx.try_recv() {
            if path.as_os_str().is_empty() {
                self.busy = false;
            } else {
                out.push((path, found));
            }
        }
        out
    }

    /// Run `fetch` for each of `batch` on a thread of its own.
    fn start<A: Send + 'static>(&mut self, batch: Vec<(PathBuf, A)>, fetch: impl Fn(A) -> Option<T> + Send + 'static) {
        if batch.is_empty() {
            return;
        }
        self.busy = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for (path, arg) in batch {
                let _ = tx.send((path, fetch(arg)));
            }
            let _ = tx.send((PathBuf::new(), None));
        });
    }
}

/// The watcher's lookups that leave the watch thread: PRs and Linear issues
/// (network), git state (local, but a slow repo must not hold up the
/// notifications).
struct Lookups {
    prs: Helper<PrFound>,
    linear: Helper<Vec<tenx_core::sidebar::LinearIssue>>,
    git: Helper<Vec<tenx_core::sidebar::RepoGit>>,
    /// Ticks so far: where this tick's round of transcript lookups starts.
    turn: usize,
}

impl Lookups {
    fn new() -> Self {
        Lookups { prs: Helper::new(), linear: Helper::new(), git: Helper::new(), turn: 0 }
    }
}

/// Refresh every task's `.tenx-live.json`: ports, links and todos every tick
/// (cheap, local); PRs, Linear issues and git state on a staggered schedule
/// (`tenx_core::live::due`), off-thread so a slow `gh` or `git` can't hold up
/// the notification path. Returns whether any cache changed in a way the
/// status line shows, so the caller can republish.
fn refresh_live(targets: &[LiveTarget], lookups: &mut Lookups) -> bool {
    let mut changed = false;
    let now = crate::live::now_secs();

    // Land finished lookups first. A failed one keeps what was known, and
    // waits like a success.
    for (path, found) in lookups.prs.landed() {
        let mut live = crate::live::read(&path);
        if let Some((own, linked)) = found {
            changed |= live.prs != own;
            live.prs = own;
            live.linked_prs = linked;
        }
        live.pr_checked = now;
        let _ = crate::live::write(&path, &live);
    }
    for (path, found) in lookups.linear.landed() {
        let mut live = crate::live::read(&path);
        if let Some(found) = found {
            live.linear = found;
        }
        live.linear_checked = now;
        let _ = crate::live::write(&path, &live);
    }
    for (path, found) in lookups.git.landed() {
        let mut live = crate::live::read(&path);
        if let Some(found) = found {
            live.git = found;
        }
        live.git_checked = now;
        let _ = crate::live::write(&path, &live);
    }

    // A task with no window (closed, swept, server gone) has no ports — clear
    // them, don't keep showing the last observed set.
    // Same for the PRs a `tenx pr wait` in the task is waiting on, and its
    // services (`cli::service`).
    // Links: TASK.md's every tick (a small file), the transcript from where
    // the last tick stopped (`live::scan_links`).
    let scan = crate::live::port_scan();
    let ports = &scan.by_window;
    let waits = crate::cli::prwatch::waits();
    let services = crate::cli::service::services();
    // Transcript lookups are budgeted per tick, so the task that goes first
    // turns round: one whose transcript can't be found yet (a session that
    // hasn't written it) must not keep the others from ever being read.
    let mut backfills = crate::live::TRANSCRIPT_LOOKUPS_PER_TICK;
    lookups.turn = lookups.turn.wrapping_add(1);
    let first = if targets.is_empty() { 0 } else { lookups.turn % targets.len() };
    // The workspace bundle's names, read once per workspace this tick.
    let mut workspace_keys: std::collections::HashMap<PathBuf, Vec<String>> = std::collections::HashMap::new();
    // Each cache is read once per tick; the schedules below work on these.
    let mut lives: Vec<(usize, crate::live::Live)> = Vec::with_capacity(targets.len());
    for (i, t) in targets.iter().enumerate().skip(first).chain(targets.iter().enumerate().take(first)) {
        let mut live = crate::live::read(&t.path);
        let before = live.clone();
        live.ports = ports.get(&t.slug).cloned().unwrap_or_default();
        live.watching = crate::cli::prwatch::watched_in(&waits, &t.path);
        live.services = crate::cli::service::shown_in(&services, &t.path, &scan.listeners, &scan.tree);
        (live.task_links, live.todos) = crate::live::task_md(&t.path);
        // Secret names: stats every tick, a read only when a seal or a
        // release moved something (or now and then, for a pulled sops file).
        let bundle = crate::cli::secrets::workspace_bundle_for(&t.path);
        let stamp = crate::cli::secrets::known_stamp(&t.path, &bundle);
        if tenx_core::secrets::known_due(stamp, live.secrets_stamp, live.secrets_checked, now) {
            let ws_keys = workspace_keys.entry(bundle).or_insert_with_key(|b| crate::cli::secrets::workspace_keys_at(b));
            live.secrets = crate::cli::secrets::known_in(&t.path, &t.repos, ws_keys);
            (live.secrets_stamp, live.secrets_checked) = (stamp, now);
        }
        crate::live::scan_links(&t.path, &t.agent, t.session.as_deref(), &mut live, &mut backfills);
        if t.repos.is_empty() {
            live.git.clear();
        }
        if live != before {
            let links_moved = live.links != before.links || live.task_links != before.task_links;
            let shown_moved = live.ports != before.ports || live.watching != before.watching || live.services != before.services || links_moved;
            // How far the transcript was read is bookkeeping: saved, but no
            // reason to republish the status line.
            let written = crate::live::write(&t.path, &live).is_ok();
            changed |= written && shown_moved;
        }
        lives.push((i, live));
    }
    lives.sort_by_key(|(i, _)| *i);
    let lives: Vec<crate::live::Live> = lives.into_iter().map(|(_, l)| l).collect();
    let ttl = |active: (std::time::Duration, std::time::Duration)| (active.0.as_secs(), active.1.as_secs());

    if !lookups.git.busy {
        let tasks: Vec<_> = targets.iter().zip(&lives).map(|(t, l)| tenx_core::live::Due { checked: l.git_checked, active: t.active, cost: t.repos.len() }).collect();
        let batch = tenx_core::live::due(&tasks, now, ttl((crate::live::GIT_TTL_ACTIVE, crate::live::GIT_TTL_PARKED)), crate::live::GIT_REPOS_PER_TICK)
            .into_iter()
            .map(|i| (targets[i].path.clone(), (targets[i].path.clone(), targets[i].repos.clone())))
            .collect();
        lookups.git.start(batch, |(path, repos): (PathBuf, Vec<String>)| Some(repos.iter().filter_map(|r| crate::live::fetch_git(r, &path.join(r))).collect()));
    }

    let pr_ttl = ttl((crate::live::PR_TTL_ACTIVE, crate::live::PR_TTL_PARKED));
    if !lookups.linear.busy && crate::cli::linear::token().is_some() {
        let keys: Vec<Vec<String>> = lives
            .iter()
            .map(|l| {
                let mut keys: Vec<String> = Vec::new();
                for k in l.all_links().iter().filter(|l| l.kind == tenx_core::links::LinkKind::Linear).filter_map(|l| tenx_core::sidebar::linear_key(&l.url)) {
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
                keys
            })
            .collect();
        let tasks: Vec<_> = targets.iter().zip(&lives).zip(&keys).map(|((t, l), k)| tenx_core::live::Due { checked: l.linear_checked, active: t.active, cost: usize::from(!k.is_empty()) }).collect();
        let batch = tenx_core::live::due(&tasks, now, pr_ttl, crate::live::PR_LOOKUPS_PER_TICK).into_iter().map(|i| (targets[i].path.clone(), keys[i].clone())).collect();
        lookups.linear.start(batch, |keys: Vec<String>| crate::cli::linear::issues(&keys));
    }

    if lookups.prs.busy || !crate::live::gh_available() {
        return changed;
    }
    // One GraphQL request per task: its branches' PRs and the PRs it links to.
    let linked: Vec<Vec<tenx_core::prstate::PrRef>> = lives
        .iter()
        .map(|l| {
            let mut linked = Vec::new();
            let refs = l.task_links.iter().chain(&l.links).filter(|l| l.kind == tenx_core::links::LinkKind::Pr);
            for r in refs.filter_map(|l| tenx_core::prstate::pr_ref(&l.url)) {
                if !linked.contains(&r) {
                    linked.push(r);
                }
            }
            linked
        })
        .collect();
    let tasks: Vec<_> = targets
        .iter()
        .zip(&lives)
        .zip(&linked)
        .map(|((t, l), linked)| tenx_core::live::Due { checked: l.pr_checked, active: t.active, cost: usize::from(!t.repos.is_empty() || !linked.is_empty()) })
        .collect();
    let batch = tenx_core::live::due(&tasks, now, pr_ttl, crate::live::PR_LOOKUPS_PER_TICK)
        .into_iter()
        .map(|i| (targets[i].path.clone(), (targets[i].path.clone(), targets[i].repos.clone(), linked[i].clone())))
        .collect();
    lookups.prs.start(batch, |(path, repos, linked): (PathBuf, Vec<String>, Vec<tenx_core::prstate::PrRef>)| crate::live::fetch_prs(&path, &repos, &linked));
    changed
}

/// Give every background agent a pane in its task's window, once. An agent
/// is another process with no terminal of its own, so the pane follows its
/// transcript (`cli::agentlog`) and closes when the agent exits. `paned` is
/// keyed by (cwd, pid) so a restarted agent in the same directory gets a
/// fresh pane; entries for dead agents are pruned so the set can't grow
/// forever. No window open for the task → nothing to do, and the agent is
/// tried again next tick in case the window opens later.
fn pane_new_agents(agents: &[Agent], windows: &[crate::tmux::Window], paned: &mut HashSet<(PathBuf, u32)>) {
    paned.retain(|(cwd, pid)| agents.iter().any(|a| a.cwd == *cwd && a.pid == *pid));
    if agents.is_empty() {
        return;
    }
    let Ok(bin) = crate::tmux::self_bin() else { return };
    for a in agents {
        let key = (a.cwd.clone(), a.pid);
        if paned.contains(&key) {
            continue;
        }
        let Some(w) = windows.iter().find(|w| w.name == a.slug) else { continue };
        let opened = crate::tmux::open_agent_pane(
            &w.id,
            &bin.to_string_lossy(),
            &a.cwd.to_string_lossy(),
            a.pid,
            a.session_id.as_deref(),
            &a.agent,
        );
        if opened.is_ok() {
            paned.insert(key);
        }
    }
}

/// Accept Claude Code's "Loading development channels" warning in the window
/// of every task that opted in (`agent::CONFIRM_DEV_CHANNELS_FILE`). The
/// warning comes at every start with `--dangerously-load-development-channels`,
/// and the session registers only after it is answered — so this is also what
/// lets `tenx agent restart`/`tenx tmux restart` reach such a task's agent
/// with their follow-up. Costs nothing unless an open window's task opted in:
/// only then are panes listed and captured.
fn confirm_dev_channels(windows: &[crate::tmux::Window]) {
    if !windows.iter().filter_map(|w| w.task_dir.as_deref()).any(crate::agent::confirms_dev_channels) {
        return;
    }
    let Ok(panes) = crate::tmux::pane_task_dirs() else { return };
    for (pane, dir) in panes {
        if !crate::agent::confirms_dev_channels(&dir) {
            continue;
        }
        let Ok(screen) = crate::tmux::capture_pane(&pane) else { continue };
        if let Some(key) = tenx_core::dialog::dev_channels_key(&screen) {
            let _ = crate::tmux::send_keys(&pane, &key);
        }
    }
}

/// A `Done` task counts as "waiting on you" in the corner only once it has
/// sat unanswered this long, and never when it is pinned. Every turn ends `Done`; without a gate the
/// count flips on and off with each prompt you type — the flicker the old
/// status bar measured and designed out.
const RIGHT_WAIT_GATE_SECS: u64 = 60;

/// Push the snapshot into tmux: one `@tenx_status` user option per open task
/// window (what `status-left` shows in that window) and a global `@tenx_right`
/// (what *else* is waiting on you). Called only on a real change, so a quiet
/// session costs nothing. Rows are `workspace::task_json`, which already
/// carries the live chips — this doesn't re-read anything.
/// The values last set in tmux: `Some(window id)` → `@tenx_status`, `None`
/// → `@tenx_right`.
type Pushed = HashMap<Option<String>, String>;

fn push_status(tasks: &[serde_json::Value], windows: &[crate::tmux::Window], pushed: &mut Pushed) {
    if windows.is_empty() {
        return;
    }
    let mut want: Vec<(Option<String>, String)> = Vec::new();
    let current = windows.iter().find(|w| w.active).map(|w| w.name.as_str());
    for w in windows.iter().filter(|w| w.name != crate::tmux::HOME_WINDOW) {
        let task = tasks.iter().find(|t| t["slug"].as_str() == Some(w.name.as_str()));
        let text = match task {
            Some(t) => status_line(t, &w.name),
            None => String::new(), // idle: the format falls back to the window name
        };
        want.push((Some(w.id.clone()), text));
    }

    // The corner is about the tasks you are *not* looking at.
    let (mut locked, mut need, mut waiting) = (0usize, 0usize, 0usize);
    for t in tasks.iter().filter(|t| t["slug"].as_str() != current) {
        // A finished scheduled run waits on nobody: it's on the Runs tab.
        // One that needs you counts like any task.
        let run = !t["schedule"].is_null();
        if has_secrets_pending(t) {
            locked += 1;
            continue;
        }
        match TaskStatus::from_token(t["status"].as_str().unwrap_or("")) {
            s if s.needs_you() => need += 1,
            // A pinned task is kept open on purpose (a channel bot, say): its
            // finished turn is it idling, not waiting on you.
            TaskStatus::Done if t["pinned"].as_bool() == Some(true) || run => {}
            TaskStatus::Done if t["age_secs"].as_u64().unwrap_or(0) >= RIGHT_WAIT_GATE_SECS => waiting += 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if locked > 0 {
        parts.push(format!("#[fg={}]🔒 {locked} secret{}", crate::palette::ACCENT.hex(), if locked == 1 { "" } else { "s" }));
    }
    if need > 0 {
        parts.push(format!("#[fg={}]● {need} need input", crate::palette::WARN.hex()));
    }
    if waiting > 0 {
        parts.push(format!("#[fg={}]✔ {waiting} waiting", crate::palette::SUCCESS.hex()));
    }
    let sep = format!("#[fg={}] · ", crate::palette::MUTED.hex());
    let mut right = parts.join(&sep);
    if !right.is_empty() {
        right.push_str("#[default]");
    }
    want.push((None, right));

    // Closed windows' entries go; then only what differs from tmux is set,
    // in one call — each `set-option` redraws every client, which makes a
    // picture on screen (Sixel) flicker.
    pushed.retain(|k, _| k.as_ref().is_none_or(|id| windows.iter().any(|w| &w.id == id)));
    let changed: Vec<&(Option<String>, String)> = want.iter().filter(|(k, v)| pushed.get(k) != Some(v)).collect();
    let sets: Vec<(Option<&str>, &str, &str)> = changed
        .iter()
        .map(|(k, v)| (k.as_deref(), if k.is_some() { "@tenx_status" } else { "@tenx_right" }, v.as_str()))
        .collect();
    if crate::tmux::set_options(&sets).is_ok() {
        for (k, v) in changed {
            pushed.insert(k.clone(), v.clone());
        }
    }
}

fn has_secrets_pending(t: &serde_json::Value) -> bool {
    let non_empty = |k: &str| t[k].as_array().is_some_and(|a| !a.is_empty());
    non_empty("secrets_pending") || non_empty("secrets_pending_set")
}

/// One window's `status-left` text from its snapshot row: glyph, title,
/// workspace (in its own colour, like the column's row), Claude's waiting reason, then
/// the PR and port chips the row carries.
fn status_line(t: &serde_json::Value, slug: &str) -> String {
    let status = TaskStatus::from_token(t["status"].as_str().unwrap_or(""));
    let title = t["title"].as_str().unwrap_or(slug);
    // The workspace name, so two same-named tasks in different workspaces
    // (and any task you land on cold) read unambiguously.
    let ws = match t["ws"].as_str().filter(|w| !w.is_empty()) {
        Some(w) => format!("#[fg={},nobold] {w}", crate::palette::workspace_color(w).hex()),
        None => String::new(),
    };
    // Which agent, when it isn't the default — so a Codex or pi task reads as
    // such at a glance. Claude tasks stay unadorned.
    let ws = match t["agent"].as_str().filter(|a| !a.is_empty() && *a != "claude") {
        Some(a) => format!("{ws}#[fg={},nobold] {a}", crate::palette::INFO.hex()),
        None => ws,
    };
    // tmux style directives (`#[fg=…]`): the option is expanded with `E:` in
    // the generated config, so the glyph gets its status colour and the
    // title its own, same table as the column (`palette::status_color`).
    let text_fg = crate::palette::TEXT.hex();
    let mut text = if has_secrets_pending(t) {
        format!("#[fg={}]🔒#[fg={text_fg},bold] {title}{ws}", crate::palette::ACCENT.hex())
    } else {
        let background = t["background"].as_bool().unwrap_or(false);
        let glyph = format!(
            "#[fg={}]{}",
            crate::palette::status_color(status).hex(),
            tenx_core::status::task_glyph(status, background)
        );
        match (status, t["waiting_for"].as_str()) {
            (TaskStatus::Blocked, Some(reason)) => {
                format!("{glyph}#[fg={text_fg},bold] {title}{ws}#[fg={},nobold] · {reason}", crate::palette::WARN.hex())
            }
            _ => format!("{glyph}#[fg={text_fg},bold] {title}{ws}"),
        }
    };
    text.push_str("#[nobold]");
    if let Some(prs) = t["prs"].as_array() {
        for p in prs {
            let color = match p["checks"].as_str() {
                Some("failure") => crate::palette::DANGER.hex(),
                Some("success") => crate::palette::SUCCESS.hex(),
                _ => crate::palette::INFO.hex(),
            };
            if let Some(chip) = p["chip"].as_str() {
                text.push_str(&format!("  #[fg={color}]{chip}"));
            }
        }
    }
    if let Some(ports) = t["ports"].as_array().filter(|p| !p.is_empty()) {
        let ports: Vec<String> = ports.iter().filter_map(|p| p.as_u64()).map(|p| format!(":{p}")).collect();
        text.push_str(&format!("  #[fg={}]{}", crate::palette::MUTED.hex(), ports.join(" ")));
    }
    text.push_str("#[default]");
    text
}

/// A change key over everything the status bar renders *except* age.
///
/// Age advances on its own every tick, so digesting it would make "push only on
/// change" mean "push every 2 s forever" — and the bar can carry age forward
/// itself between pushes. Everything else here is a real state change worth a
/// repaint.
fn digest(tasks: &[serde_json::Value]) -> String {
    let mut out = String::new();
    for t in tasks {
        out.push_str(&format!(
            "{}/{} {} {} {} {}\n",
            t["ws_dir"], t["slug"], t["status"], t["waiting_for"], t["sessions"], t["agents"],
        ));
    }
    out
}

/// Deliver one notification through the platform backend (`cli::notify`).
fn notify(note: &Note, title: &str) {
    let subtitle = format!("{} · {}", note.task, note.workspace);
    let body = note.reason.clone().unwrap_or_else(|| "waiting for you".into());
    crate::cli::notify::platform().notify(title, &subtitle, &body);
}

// ── Single-instance bookkeeping ───────────────────────────────────────────────

/// One watcher per tmux server: a non-default `TENX_TMUX_SOCKET` (a build
/// being tried alongside an installed one) gets its own pidfile, so the two
/// never mistake each other for "already running".
fn pid_path() -> Result<PathBuf> {
    let home = std::env::var("HOME").context("$HOME not set")?;
    let sock = crate::tmux::socket();
    let name = if sock == crate::tmux::SOCKET { "watch.pid".to_string() } else { format!("watch-{sock}.pid") };
    Ok(PathBuf::from(home).join(".config/tenx").join(name))
}

fn write_pidfile() -> Result<()> {
    let path = pid_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, std::process::id().to_string())?;
    Ok(())
}

/// Whether a watcher is already running, by the same pid-liveness test the
/// session registry gets read with — a stale pidfile after a crash is expected,
/// not exceptional.
fn running() -> bool {
    let Ok(path) = pid_path() else { return false };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        return false;
    };
    pid != std::process::id() && workspace::sessions::pid_alive(pid)
}

/// Replace the running watcher with one started from `bin` — after an
/// upgrade the old one keeps running the old binary until the server goes
/// away, which `tenx tmux reload` no longer makes it do.
pub fn restart(bin: &Path) {
    stop();
    ensure_running(bin);
}

/// Stop the running watcher, if any, and wait (briefly) for it to go. Before
/// `tenx tmux restart` kills the server: a watcher that saw every window
/// vanish would take them for closed and delete their released secrets.
pub fn stop() {
    if let Some(pid) = pid_path().ok().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| t.trim().parse::<u32>().ok())
        && pid != std::process::id()
        && workspace::sessions::pid_alive(pid)
    {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        for _ in 0..30 {
            if !workspace::sessions::pid_alive(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// Start a watcher unless one is already running. Called from `main::open()`,
/// so every route into the session gets one. Best-effort throughout: a watcher
/// that fails to start must never stop you opening your tasks.
pub fn ensure_running(bin: &Path) {
    if running() {
        return;
    }
    let mut cmd = Command::new(bin);
    cmd.arg("watch")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Double-fork: the child we spawn forks once more and exits at once, so
    // the watcher proper is the grandchild — reparented to init (launchd),
    // which reaps it when it dies. Without this its parent is whatever
    // `tenx` process happened to start it (typically the client that then
    // runs for the whole session), and a killed or crashed watcher stays a
    // zombie until that process exits — a pid `kill(0)` still finds, which
    // once kept "already running" true and no watcher running for an hour.
    // The intermediate is waited on right here, so it leaves no zombie of
    // its own. Own session + process group, so closing the terminal that
    // started it doesn't take the watcher down with a SIGHUP.
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            // Only async-signal-safe calls between fork and exec.
            if libc::fork() > 0 {
                libc::_exit(0);
            }
            libc::setsid();
            Ok(())
        });
    }
    if let Ok(mut child) = cmd.spawn() {
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plain(line: &str) -> String {
        // Strip tmux style directives so the assertions read the visible text.
        let mut out = String::new();
        let mut rest = line;
        while let Some(i) = rest.find("#[") {
            out.push_str(&rest[..i]);
            match rest[i..].find(']') {
                Some(j) => rest = &rest[i + j + 1..],
                None => break,
            }
        }
        out.push_str(rest);
        out
    }

    #[test]
    fn status_line_shows_workspace_after_title() {
        let t = json!({"status": "working", "title": "Fix login", "ws": "acme"});
        let line = status_line(&t, "fix-login");
        assert_eq!(plain(&line), format!("{} Fix login acme", TaskStatus::Working.glyph()));
        // The workspace is in its colour and not bold, the title bold.
        let ws_style = format!("#[fg={},nobold] acme", crate::palette::workspace_color("acme").hex());
        assert!(line.contains(&ws_style), "{line}");
        assert!(line.find(",bold] Fix login").unwrap() < line.find(&ws_style).unwrap());
    }

    #[test]
    fn status_line_keeps_reason_and_chips_after_workspace() {
        let t = json!({
            "status": "blocked",
            "title": "Deploy",
            "ws": "acme",
            "waiting_for": "permission",
            "prs": [{"chip": "PR #12 ✔", "checks": "success"}],
            "ports": [3000],
        });
        let text = plain(&status_line(&t, "deploy"));
        assert_eq!(text, format!("{} Deploy acme · permission  PR #12 ✔  :3000", TaskStatus::Blocked.glyph()));
    }

    #[test]
    fn status_line_without_workspace_or_title_falls_back_to_slug() {
        let t = json!({"status": "idle"});
        let text = plain(&status_line(&t, "my-task"));
        assert_eq!(text, format!("{} my-task", TaskStatus::Idle.glyph()));
    }

    #[test]
    fn secrets_reason_appends_distinct_reasons() {
        let names = vec!["A".to_string(), "B".to_string()];
        let why = vec![("A".into(), "run tests".into()), ("B".into(), "run tests".into()), ("C".into(), "other".into())];
        assert_eq!(secrets_reason(&names, &why), "A, B — run tests");
        assert_eq!(secrets_reason(&names, &[]), "A, B");
    }

    #[test]
    fn status_line_secrets_pending_shows_workspace() {
        let t = json!({"status": "idle", "title": "Rotate keys", "ws": "acme", "secrets_pending": ["API_KEY"]});
        let text = plain(&status_line(&t, "rotate-keys"));
        assert_eq!(text, "🔒 Rotate keys acme");
    }
}
