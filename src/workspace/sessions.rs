//! tenx's own session registry — where every task's state comes from, for every
//! agent.
//!
//! tenx keeps one record per live agent process at
//! `~/.config/tenx/sessions/<pid>.json`. Each agent writes it through the same
//! path: its hook (Claude Code, Codex) or extension (pi) fires on a lifecycle
//! event, calls `tenx internal session-event`, and that command applies
//! `tenx_core::session_event` and rewrites this file. The record's shape mirrors
//! what Claude Code's internal registry used, so the reader and the status
//! model below are unchanged from when tenx read that file directly — only the
//! source moved, from one vendor's private file to a file tenx owns and every
//! agent feeds.
//!
//! Two liveness filters apply to every read, exactly as before. A pid check
//! drops crashed sessions (their file stays behind until the watcher prunes it).
//! A *scope* check drops live sessions that aren't in tenx's tmux server
//! (`tenx_core::status::in_panes`), because the registry is per user, not per
//! server: an agent left running in an abandoned multiplexer, or started in a
//! plain terminal in the same task directory, would otherwise report for a pane
//! nobody can see.
//!
//! A session's *subagents* (Claude Code's `Agent` tool) are not processes and
//! get no record of their own there: each has a small file under
//! `~/.config/tenx/subagents/<pid>/<agent_id>.json`, written by the same hook
//! sink, and is attached to its session when the registry is read. One file per
//! subagent, not a list inside the session's record, because parallel
//! subagents fire their hooks concurrently and a shared file would lose writes.
//!
//! This module is the impure half (filesystem + pid checks); the types and the
//! meaning of a session list live in `tenx_core::status`, what an event means
//! for a record lives in `tenx_core::session_event`, and for a subagent in
//! `tenx_core::subagent`.

pub use tenx_core::status::{Session, SessionStatus, fold_parked, in_panes};
pub use tenx_core::subagent::{Subagent, SubagentStatus};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The default agent when a workspace/task names none, and the value the reader
/// substitutes for a record whose `agent` field predates the field.
pub const DEFAULT_AGENT: &str = "claude";

/// The on-disk record. Field names match Claude Code's original registry so the
/// format is familiar; `agent` and `transcriptPath` are tenx's additions.
/// Everything optional: a record may be written by an older tenx or a partially
/// updated agent integration.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Record {
    pub pid: Option<u32>,
    pub cwd: Option<String>,
    pub status: Option<String>,
    #[serde(rename = "waitingFor", skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    #[serde(rename = "statusUpdatedAt", skip_serializing_if = "Option::is_none")]
    pub status_updated_at: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(rename = "transcriptPath", skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<String>,
    /// The pane the session runs in, a bare pane id (`"%40"`) from the hook's
    /// `TMUX_PANE` — never when its `$TMUX` names another tmux server
    /// (`tenx_core::session_event::reported_pane`). Read through
    /// `tenx_core::dialog::pane_id` — the overlay's approve-in-place preview
    /// sends keys to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tmux: Option<String>,
    /// Parked-turn linkage, when an agent hands a turn to a daemon worker
    /// (Claude Code's `claude bg-spare`). Absent for hook-written records; then
    /// `fold_parked` is a no-op and the interactive session reports directly.
    #[serde(rename = "parkedJobId", skip_serializing_if = "Option::is_none")]
    pub parked_job_id: Option<String>,
    #[serde(rename = "jobId", skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// Claude Code's `permission_mode` from the last hook payload.
    #[serde(rename = "permissionMode", skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// The session's first prompt, shortened, when the agent reports it (pi's
    /// extension does) — its label if it is another session's subagent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Set while `busy` only because the turn is over and background work
    /// will wake the session (`tenx_core::status::Background`'s token).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
}

/// Directory holding tenx's session records.
pub fn registry_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/tenx/sessions"))
}

fn record_path(pid: u32) -> Option<PathBuf> {
    Some(registry_dir()?.join(format!("{pid}.json")))
}

/// Read one session record, or `None` if it's absent or unreadable.
pub fn read_record(pid: u32) -> Option<Record> {
    let path = record_path(pid)?;
    let text = fs::read_to_string(&path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write (atomically) a session record for `pid`.
pub fn write_record(pid: u32, record: &Record) -> Result<()> {
    let dir = registry_dir().context("no $HOME for session registry")?;
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let path = dir.join(format!("{pid}.json"));
    let tmp = dir.join(format!("{pid}.json.tmp.{}", std::process::id()));
    let text = serde_json::to_string(record).context("serialize session record")?;
    fs::write(&tmp, &text).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("rename to {}", path.display()))?;
    Ok(())
}

/// Remove a session record (a session that ended). Missing file is not an error.
pub fn delete_record(pid: u32) {
    if let Some(path) = record_path(pid) {
        let _ = fs::remove_file(path);
    }
}

/// The live record of the agent running in `pane` (`%40`) other than
/// `not_pid` — the session a respawned pane started, once its hooks have
/// reported in.
pub fn record_for_pane(pane: &str, not_pid: u32) -> Option<(u32, Record)> {
    let entries = fs::read_dir(registry_dir()?).ok()?;
    entries.flatten().find_map(|entry| {
        let path = entry.path();
        let pid = read_stem_pid(&path)?;
        if pid == not_pid || !pid_alive(pid) {
            return None;
        }
        let record: Record = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
        let here = record.tmux.as_deref().and_then(tenx_core::dialog::pane_id).is_some_and(|p| p == pane);
        here.then_some((pid, record))
    })
}

/// The panes (`%40`) a live agent session reports from.
pub fn agent_panes() -> std::collections::HashSet<String> {
    let Some(entries) = registry_dir().and_then(|d| fs::read_dir(d).ok()) else {
        return Default::default();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let pid = read_stem_pid(&path)?;
            if !pid_alive(pid) {
                return None;
            }
            let record: Record = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
            record.tmux.as_deref().and_then(tenx_core::dialog::pane_id)
        })
        .collect()
}

/// Milliseconds since the Unix epoch, for `statusUpdatedAt`.
pub fn now_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Every live agent session *in tenx's tmux server*. Dead entries are dropped (a
/// crashed session leaves its file behind, pruned by the watcher); live sessions
/// outside our panes are dropped too (see the module doc and [`in_panes`]).
///
/// Returns empty on any failure — no registry dir, no permission, no server.
pub fn sessions() -> Vec<Session> {
    let Some(dir) = registry_dir() else {
        return vec![];
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return vec![];
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(raw) = serde_json::from_str::<Record>(&text) else {
            continue;
        };
        let (Some(pid), Some(cwd)) = (raw.pid, raw.cwd) else {
            continue;
        };
        if !pid_alive(pid) {
            continue;
        }
        let mut status = raw.status.as_deref().map(SessionStatus::from_token).unwrap_or(SessionStatus::Idle);
        // A turn stopped with Esc fires no hook: the transcript says so
        // (`tenx_core::transcript::claude_interrupted_since`).
        if status == SessionStatus::Busy
            && raw.background.is_none()
            && raw.agent.as_deref().unwrap_or(DEFAULT_AGENT) == "claude"
            && let (Some(path), Some(since)) = (raw.transcript_path.as_deref(), raw.status_updated_at)
            && tenx_core::transcript::claude_interrupted_since(&transcript_tail(Path::new(path)), since)
        {
            status = SessionStatus::Idle;
        }
        out.push(Session {
            pid,
            session_id: raw.session_id,
            cwd: PathBuf::from(cwd),
            status,
            waiting_for: raw.waiting_for,
            status_updated_at: raw.status_updated_at.map(|ms| UNIX_EPOCH + Duration::from_millis(ms)),
            kind: if raw.kind.is_empty() { "interactive".to_string() } else { raw.kind },
            agent: raw.agent.unwrap_or_else(|| DEFAULT_AGENT.to_string()),
            pane: raw.tmux.as_deref().and_then(tenx_core::dialog::pane_id),
            task_dir: None,
            parked_job_id: raw.parked_job_id,
            job_id: raw.job_id,
            permission_mode: raw.permission_mode,
            subagents: tenx_core::subagent::visible(&read_subagents(pid), SystemTime::now()),
            label: raw.prompt,
            background: raw.background.as_deref().map(tenx_core::status::Background::from_token),
        });
    }
    if out.is_empty() {
        return out;
    }
    let scope = pane_scope();
    let mut out = fold_parked(in_panes(out, &scope.pane_pids, &scope.tree));
    // A pause on background commands with none of them left running ends
    // here (`tenx_core::status::settle_background`), only while an agent
    // with child processes is paused. One fresh listing of every process for
    // all of them — never a `ps -p <pids>`: macOS's `ps` takes up to a second
    // for a list of pids, and this runs on every tick of every `tenx web`
    // tab, ahead of the keys typed into it. A failed listing ends no pause.
    let has_children = |pid: u32| scope.tree.iter().any(|(_, ppid)| *ppid == pid);
    if out.iter().any(|s| tenx_core::status::waits_on_processes(s) && has_children(s.pid)) {
        let listing = std::process::Command::new("ps")
            .args(["-axww", "-o", "pid=,ppid=,command="])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| tenx_core::live::parse_ps_commands(&String::from_utf8_lossy(&o.stdout)));
        tenx_core::status::settle_background(&mut out, &|pid| match &listing {
            Some((tree, commands)) => tenx_core::status::runs_awaited_shell(pid, tree, commands),
            None => true,
        });
    }
    // The window a session runs in names its task; its cwd wanders.
    for s in &mut out {
        s.task_dir = s.pane.as_ref().and_then(|p| scope.task_dirs.get(p).cloned());
    }
    // A pi subagent is a child `pi` process reporting as a session of its
    // own: list it under the session it runs beneath.
    out = tenx_core::status::nest_child_sessions(out, &scope.tree, &|s| s.agent == "pi");
    // A permission wait may be stale — allowed by auto mode's classifier and
    // running, or denied in the pane with no hook to say so
    // (`tenx_core::status::confirm_permission_waits`): look at the pane. One
    // capture per such session, only while one is waiting; a failed capture
    // keeps the wait (never hide a real prompt).
    tenx_core::status::confirm_permission_waits(&mut out, &|pane| {
        crate::tmux::capture_pane(pane).ok().map(|c| tenx_core::dialog::pane_activity(&c))
    });
    out
}

/// Prune records whose pid is no longer alive — the watcher's housekeeping so a
/// crashed agent's file can't pin a task forever. Returns how many were removed.
/// Subagent records go with their session, and finished ones once they are
/// long past being listed (`tenx_core::subagent::prunable`).
pub fn prune_dead() -> usize {
    prune_subagents();
    let Some(dir) = registry_dir() else { return 0 };
    let Ok(entries) = fs::read_dir(&dir) else { return 0 };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let alive = read_stem_pid(&path).is_some_and(pid_alive);
        if !alive {
            let _ = fs::remove_file(&path);
            removed += 1;
        }
    }
    removed
}

// ── Subagent records ──────────────────────────────────────────────────────────

/// Directory holding every session's subagent records, one subdirectory per
/// session pid.
pub fn subagents_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/tenx/subagents"))
}

fn subagent_dir(pid: u32) -> Option<PathBuf> {
    Some(subagents_root()?.join(pid.to_string()))
}

/// The on-disk subagent record (`tenx_core::subagent::Subagent`, minus the
/// session pid, which is the directory it sits in).
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct SubagentRecord {
    pub id: String,
    /// The harness (`claude`, `codex`); absent in records from before it was
    /// kept, which were all Claude Code's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(rename = "agentType", default)]
    pub agent_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(rename = "waitingFor", skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    #[serde(rename = "startedAt", skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(rename = "statusUpdatedAt", skip_serializing_if = "Option::is_none")]
    pub status_updated_at: Option<u64>,
    #[serde(rename = "transcriptPath", skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
}

impl SubagentRecord {
    pub fn to_subagent(&self, session_pid: u32) -> Subagent {
        let at = |ms: u64| UNIX_EPOCH + Duration::from_millis(ms);
        Subagent {
            id: self.id.clone(),
            session_pid,
            agent: self.agent.clone().unwrap_or_else(|| DEFAULT_AGENT.to_string()),
            agent_type: self.agent_type.clone(),
            description: self.description.clone(),
            status: SubagentStatus::from_token(&self.status),
            waiting_for: self.waiting_for.clone(),
            started_at: self.started_at.map(at),
            updated_at: self.status_updated_at.map(at),
            transcript_path: self.transcript_path.as_ref().map(PathBuf::from),
            background: self.background,
        }
    }

    pub fn from_subagent(s: &Subagent) -> SubagentRecord {
        let ms = |t: SystemTime| t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        SubagentRecord {
            id: s.id.clone(),
            agent: Some(s.agent.clone()),
            agent_type: s.agent_type.clone(),
            description: s.description.clone(),
            status: s.status.token().to_string(),
            waiting_for: s.waiting_for.clone(),
            started_at: s.started_at.map(ms),
            status_updated_at: s.updated_at.map(ms),
            transcript_path: s.transcript_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            background: s.background,
        }
    }
}

/// An agent id as a file name — ids are hex today; anything else is refused
/// rather than trusted into a path.
fn subagent_file(pid: u32, id: &str) -> Option<PathBuf> {
    let safe = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    safe.then(|| subagent_dir(pid).map(|d| d.join(format!("{id}.json"))))?
}

/// One subagent's record, if present.
pub fn read_subagent(pid: u32, id: &str) -> Option<SubagentRecord> {
    serde_json::from_str(&fs::read_to_string(subagent_file(pid, id)?).ok()?).ok()
}

/// Write (atomically) one subagent's record.
pub fn write_subagent(pid: u32, record: &SubagentRecord) -> Result<()> {
    let path = subagent_file(pid, &record.id).context("unusable agent id")?;
    let dir = path.parent().context("no parent")?;
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let tmp = dir.join(format!("{}.json.tmp.{}", record.id, std::process::id()));
    fs::write(&tmp, serde_json::to_string(record).context("serialize subagent record")?)
        .with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("rename to {}", path.display()))?;
    Ok(())
}

/// Every subagent record of session `pid`, unordered.
pub fn read_subagents(pid: u32) -> Vec<Subagent> {
    let Some(dir) = subagent_dir(pid) else { return vec![] };
    let Ok(entries) = fs::read_dir(&dir) else { return vec![] };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| serde_json::from_str::<SubagentRecord>(&fs::read_to_string(&p).ok()?).ok())
        .map(|r| r.to_subagent(pid))
        .collect()
}

/// Forget every subagent of session `pid` (the session ended or started over).
pub fn delete_subagents(pid: u32) {
    if let Some(dir) = subagent_dir(pid) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Drop the subagent directories of dead sessions, and finished records long
/// past their listing.
fn prune_subagents() {
    let Some(root) = subagents_root() else { return };
    let Ok(entries) = fs::read_dir(&root) else { return };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(pid) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.parse::<u32>().ok()) else { continue };
        if !pid_alive(pid) {
            let _ = fs::remove_dir_all(&path);
            continue;
        }
        for s in read_subagents(pid) {
            if tenx_core::subagent::prunable(&s, now)
                && let Some(file) = subagent_file(pid, &s.id)
            {
                let _ = fs::remove_file(file);
            }
        }
    }
}

/// Snapshot of what `in_panes` needs: the server's pane pids and the process
/// tree. Cached for [`SCOPE_TTL`] because the overlay calls `sessions()` on
/// every tick and this costs two `tmux` calls and a `ps`.
fn pane_scope() -> PaneScope {
    static CACHE: Mutex<Option<(Instant, PaneScope)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, scope)) = cache.as_ref()
        && at.elapsed() < SCOPE_TTL
    {
        return scope.clone();
    }
    let pane_pids: Vec<u32> = crate::tmux::list_pane_pids().unwrap_or_default().into_iter().map(|(_, pid)| pid).collect();
    let tree = if pane_pids.is_empty() {
        vec![]
    } else {
        tenx_core::live::parse_ps(&crate::live::run_capture("ps", &["-axo", "pid=,ppid="]))
    };
    let task_dirs = crate::tmux::pane_task_dirs().unwrap_or_default();
    let scope = PaneScope { pane_pids, tree, task_dirs };
    *cache = Some((Instant::now(), scope.clone()));
    scope
}

/// The last [`TRANSCRIPT_TAIL`] bytes of a transcript, whole lines only; empty
/// when it can't be read.
fn transcript_tail(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if f.seek(SeekFrom::Start(len.saturating_sub(TRANSCRIPT_TAIL))).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Enough for the lines after an interrupt: a few small bookkeeping entries.
const TRANSCRIPT_TAIL: u64 = 64 * 1024;

const SCOPE_TTL: Duration = Duration::from_secs(2);

#[derive(Clone)]
struct PaneScope {
    pane_pids: Vec<u32>,
    tree: Vec<(u32, u32)>,
    /// Pane id → the task its window was opened for.
    task_dirs: HashMap<String, PathBuf>,
}

/// Where Claude Code keeps a directory's transcripts: `~/.claude/projects/`
/// plus the absolute path with every `/` turned into `-`. Still read for the
/// resume decision and the agent-log/standup transcript views — content, not
/// state.
pub fn project_dir(cwd: &std::path::Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let encoded = tenx_core::transcript::claude_project_dirname(&cwd.to_string_lossy());
    Some(PathBuf::from(home).join(".claude/projects").join(encoded))
}

/// True if the process exists. `kill(pid, 0)` performs the permission and
/// existence checks without sending anything. POSIX, so identical on Linux.
pub fn pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Claude Code's global config file (`~/.claude.json`), where its
/// per-directory trust grants live.
pub fn global_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".claude.json"))
}

/// Pre-approve Claude Code's directory-trust dialog for `dir`, so a task's first
/// Claude session there doesn't stop on it. Grants trust for both the given and
/// the canonical path. Returns whether the config was changed; best-effort and
/// never fatal (see `tenx_core::trust::grant_trust`).
pub fn trust_dir(dir: &std::path::Path) -> Result<bool> {
    trust_dirs(&[dir.to_path_buf()])
}

/// [`trust_dir`] for several directories, in one read and at most one write.
pub fn trust_dirs(dirs: &[PathBuf]) -> Result<bool> {
    let Some(path) = global_config_path() else {
        return Ok(false);
    };
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
    };
    let mut config: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;

    let mut keys: Vec<String> = Vec::new();
    for dir in dirs {
        let given = dir.to_string_lossy().into_owned();
        let real = fs::canonicalize(dir).ok().map(|r| r.to_string_lossy().into_owned());
        for key in std::iter::once(given).chain(real) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    if !tenx_core::trust::grant_trust(&mut config, &keys) {
        return Ok(false);
    }

    let tmp = path.with_extension("json.tenx-tmp");
    let out = serde_json::to_string_pretty(&config)?;
    fs::write(&tmp, &out).with_context(|| format!("write {}", tmp.display()))?;
    if let Ok(meta) = fs::metadata(&path) {
        let _ = fs::set_permissions(&tmp, meta.permissions());
    }
    fs::rename(&tmp, &path).with_context(|| format!("rename to {}", path.display()))?;
    Ok(true)
}

/// Climb the parent-process chain from `start` (exclusive of nothing — `start`
/// itself is checked first) up to `max_hops` levels, returning the first pid
/// whose process command contains any of `names`. This is how a hook — a short
/// child process of the agent — finds the agent's own pid to key its record by.
///
/// `comm_of` and `ppid_of` are injected so the walk is unit-testable; the binary
/// passes `ps`-backed closures.
pub fn find_agent_pid(
    start: u32,
    names: &[&str],
    max_hops: u32,
    comm_of: &dyn Fn(u32) -> Option<String>,
    ppid_of: &dyn Fn(u32) -> Option<u32>,
) -> Option<u32> {
    let mut pid = start;
    for _ in 0..=max_hops {
        if let Some(comm) = comm_of(pid)
            && names.iter().any(|n| comm.contains(n))
        {
            return Some(pid);
        }
        match ppid_of(pid) {
            Some(pp) if pp != pid && pp > 1 => pid = pp,
            _ => break,
        }
    }
    None
}

fn read_stem_pid(path: &Path) -> Option<u32> {
    path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn climbs_ppid_chain_to_the_agent() {
        // hook(500) → shell(400) → claude(300) → tmux(200)
        let comm = |pid: u32| -> Option<String> {
            Some(match pid {
                500 => "session-event",
                400 => "sh",
                300 => "claude",
                200 => "tmux",
                _ => return None,
            }
            .to_string())
        };
        let ppid = |pid: u32| -> Option<u32> {
            Some(match pid {
                500 => 400,
                400 => 300,
                300 => 200,
                _ => return None,
            })
        };
        assert_eq!(find_agent_pid(500, &["claude"], 6, &comm, &ppid), Some(300));
        // Codex execs the hook directly: parent is already the agent.
        let comm2 = |pid: u32| (pid == 300).then(|| "codex".to_string());
        let ppid2 = |pid: u32| (pid == 500).then_some(300);
        assert_eq!(find_agent_pid(300, &["codex"], 6, &comm2, &ppid2), Some(300));
        // No match within the hop budget → None (caller falls back to getppid).
        assert_eq!(find_agent_pid(500, &["nope"], 6, &comm, &ppid), None);
    }

    #[test]
    fn subagent_record_round_trips() {
        let s = Subagent {
            id: "a67".into(),
            session_pid: 42,
            agent: "codex".into(),
            agent_type: "Explore".into(),
            description: Some("Map hooks".into()),
            status: SubagentStatus::Waiting,
            waiting_for: Some("permission: Bash".into()),
            started_at: Some(UNIX_EPOCH + Duration::from_millis(1_000)),
            updated_at: Some(UNIX_EPOCH + Duration::from_millis(2_000)),
            transcript_path: Some(PathBuf::from("/t/agent-a67.jsonl")),
            background: true,
        };
        let text = serde_json::to_string(&SubagentRecord::from_subagent(&s)).unwrap();
        let back: SubagentRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back.to_subagent(42), s);
    }

    #[test]
    fn subagent_ids_never_escape_their_directory() {
        assert!(subagent_file(1, "../x").is_none());
        assert!(subagent_file(1, "").is_none());
        assert!(subagent_file(1, "a/b").is_none());
        assert!(subagent_file(1, "a6712ef7a0900f96f").is_some_and(|p| p.ends_with("1/a6712ef7a0900f96f.json")));
    }

    #[test]
    fn stem_pid_parses_record_filenames() {
        assert_eq!(read_stem_pid(Path::new("/x/1234.json")), Some(1234));
        assert_eq!(read_stem_pid(Path::new("/x/notapid.json")), None);
    }
}
