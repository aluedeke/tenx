//! `tenx task cleanup`: which tasks can be deleted without losing work.
//!
//! `sweep` only closes windows; tasks themselves pile up — a directory, a
//! worktree per repo and a branch each — until the column is a long scroll of
//! finished work. Deleting one is `task rm`, which removes the worktrees with
//! `--force`, so whatever decides *which* tasks go must be sure nothing in them
//! is only there. This module is that decision, over facts the caller reads
//! live (git, the session registry, tmux, the task directory) plus the PR
//! states the watcher cached.
//!
//! Four verdicts:
//! - [`Verdict::Keep`]: in use — pinned, an agent at work or waiting, a window
//!   open, a `tenx pr wait`, secrets asked for, or touched recently.
//! - [`Verdict::Review`]: not in use, but deleting it could lose something —
//!   uncommitted files, commits that are nowhere else, an open PR, files of
//!   its own beside the repos. A person decides.
//! - [`Verdict::Delete`]: nothing in it that isn't also somewhere else (the
//!   remote, a merged PR, the default branch).
//! - [`Verdict::Archive`]: untouched for longer than `archive_after`, and all
//!   it would lose can be saved to the archive first — its own files,
//!   uncommitted changes, commits that are nowhere else. An open PR, merge
//!   conflicts or a broken worktree still need a person.
//!
//! [`plan`] then picks which `Delete` and `Archive` tasks to remove: all of
//! them, or — with a target — the oldest first until the task count is down
//! to it.

use crate::sidebar::RepoGit;
use crate::status::TaskStatus;
use crate::time::format_duration;
use std::time::{Duration, SystemTime};

/// How long a task must have been untouched before cleanup offers it. A task
/// from yesterday is likely still on someone's mind even when its PR merged.
pub const DEFAULT_MIN_IDLE: Duration = Duration::from_secs(7 * 24 * 3600);

/// How long a task must have been untouched before cleanup archives what it
/// would lose and deletes it anyway.
pub const DEFAULT_ARCHIVE_AFTER: Duration = Duration::from_secs(30 * 24 * 3600);

/// A PR of a task's branch: `state` is `OPEN`, `MERGED` or `CLOSED`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pr {
    pub state: String,
    pub url: String,
}

/// One repo worktree of a task.
#[derive(Debug, Clone, Default)]
pub struct RepoFacts {
    /// The worktree directory's name.
    pub name: String,
    /// Its git state, read live. `None`: git could not read it (a broken
    /// worktree) — never taken as clean.
    pub git: Option<RepoGit>,
    /// Commits of `HEAD` that no remote-tracking branch has
    /// (`git rev-list --count HEAD --not --remotes`), after a fresh
    /// `fetch --prune`. `None`: the fetch or the count failed — never taken as
    /// zero. This, not the branch's upstream numbers, says whether commits are
    /// saved: they are blind once the remote branch is gone.
    pub local_only: Option<u32>,
    /// `HEAD` is contained in the last commit of one of the branch's merged
    /// PRs: the commits no remote has are the ones the PR took in (a squash
    /// merge, and the branch deleted after).
    pub merged_covers: bool,
    /// Files git ignores that can't be made again ([`is_regenerable`] is
    /// false): a hand-written `.env`, notes, a local database.
    pub ignored: Vec<String>,
    /// A submodule has changes of its own: the archive can't keep those.
    pub submodule_changes: bool,
    /// The PRs of this worktree's branch.
    pub prs: Vec<Pr>,
}

/// Everything the decision needs about one task.
#[derive(Debug, Clone)]
pub struct CleanupInput {
    pub status: TaskStatus,
    pub pinned: bool,
    /// The task's window is open in the tenx session.
    pub window_open: bool,
    /// A `tenx pr wait` runs in the task.
    pub watching: bool,
    /// Secrets the agent asked for and nobody answered yet.
    pub secrets_pending: bool,
    /// The newest sign of work: the agent's transcript, `TASK.md`, the last
    /// commit. `None` when there is none, which counts as old.
    pub last_active: Option<SystemTime>,
    pub repos: Vec<RepoFacts>,
    /// Files and directories in the task directory beside the repos that a
    /// person or the agent made (reports, notes, data) — not tenx's own files,
    /// not hidden tool caches.
    pub own_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Keep(String),
    Review(String),
    Delete(String),
    /// Save what it would lose to the archive, then delete it.
    Archive(String),
}

impl Verdict {
    pub fn reason(&self) -> &str {
        match self {
            Verdict::Keep(r) | Verdict::Review(r) | Verdict::Delete(r) | Verdict::Archive(r) => r,
        }
    }

    /// `Delete` or `Archive`: cleanup removes it.
    pub fn removes(&self) -> bool {
        matches!(self, Verdict::Delete(_) | Verdict::Archive(_))
    }
}

/// The verdict for one task. See the module doc for the four outcomes.
/// `archive_after`: `None` never archives.
pub fn verdict(input: &CleanupInput, min_idle: Duration, archive_after: Option<Duration>, now: SystemTime) -> Verdict {
    if input.pinned {
        return Verdict::Keep("pinned".into());
    }
    match input.status {
        TaskStatus::Working => return Verdict::Keep("agent working".into()),
        TaskStatus::Blocked | TaskStatus::Signaled => return Verdict::Keep("waiting for you".into()),
        // A live agent session, wherever its pane is.
        TaskStatus::Done => return Verdict::Keep("agent session open".into()),
        TaskStatus::Idle => {}
    }
    if input.window_open {
        return Verdict::Keep("window open".into());
    }
    if input.watching {
        return Verdict::Keep("waiting for PR feedback".into());
    }
    if input.secrets_pending {
        return Verdict::Keep("secrets requested".into());
    }
    // A time ahead of now (clock skew, a commit dated in the future) is now:
    // never older than it is.
    let idle = input.last_active.map(|t| now.duration_since(t).unwrap_or_default());
    if let Some(idle) = idle
        && idle < min_idle
    {
        return Verdict::Keep(format!("active {} ago", format_duration(idle)));
    }

    let mut problems = Vec::new();
    let mut saved = Vec::new();
    let mut all_saveable = true;
    for r in &input.repos {
        match repo_state(r) {
            Ok(why) => saved.push(why),
            Err(p) => {
                all_saveable &= p.saveable;
                problems.push(format!("{}: {}", r.name, p.text));
            }
        }
    }
    if !input.own_files.is_empty() {
        problems.push(format!("own files: {}", short_list(&input.own_files, 3)));
    }
    let age = idle.map(|d| format!("idle {}", format_duration(d))).unwrap_or_else(|| "never used".into());
    if !problems.is_empty() {
        // `None` idle (no sign of work at all) is as old as it gets.
        let old = archive_after.is_some_and(|after| idle.is_none_or(|d| d >= after));
        if all_saveable && old {
            return Verdict::Archive(format!("{}, {age}", problems.join("; ")));
        }
        return Verdict::Review(problems.join("; "));
    }
    let why = if input.repos.is_empty() {
        "no repos".to_string()
    } else {
        summarize(&saved)
    };
    Verdict::Delete(format!("{why}, {age}"))
}

/// What deleting a worktree would lose, and whether the archive can keep it.
struct Problem {
    text: String,
    saveable: bool,
}

fn saveable(text: String) -> Problem {
    Problem { text, saveable: true }
}

fn blocking(text: String) -> Problem {
    Problem { text, saveable: false }
}

/// `Ok(how the work is saved)` or `Err(what would be lost)`.
fn repo_state(r: &RepoFacts) -> Result<&'static str, Problem> {
    let Some(g) = &r.git else {
        return Err(blocking("git cannot read the worktree".into()));
    };
    if g.conflicts > 0 {
        return Err(blocking("merge conflicts".into()));
    }
    if r.submodule_changes {
        return Err(blocking("a submodule has changes".into()));
    }
    let has = |state: &str| r.prs.iter().any(|p| p.state == state);
    if let Some(open) = r.prs.iter().find(|p| p.state == "OPEN") {
        return Err(blocking(format!("PR open {}", open.url)));
    }
    if g.changed > 0 {
        return Err(saveable(format!("{} uncommitted file{}", g.changed, plural(g.changed))));
    }
    if !r.ignored.is_empty() {
        return Err(saveable(format!("ignored files: {}", short_list(&r.ignored, 3))));
    }
    match r.local_only {
        None => Err(blocking("could not check the remote".into())),
        Some(0) if has("MERGED") => Ok("PR merged"),
        Some(0) if g.ahead == 0 => Ok("no commits"),
        Some(0) if has("CLOSED") => Ok("PR closed, pushed"),
        Some(0) => Ok("pushed"),
        Some(_) if r.merged_covers => Ok("PR merged"),
        Some(n) => Err(saveable(format!("{n} commit{} not on any remote", plural(n)))),
    }
}

/// Directory names whose contents a build or an install makes again:
/// ignored files under them are not work.
const REGENERABLE: &[&str] = &[
    "node_modules", "target", "dist", "build", "out", ".next", ".nuxt", ".turbo", ".cache", ".parcel-cache", ".svelte-kit",
    ".venv", "venv", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", ".tox", ".gradle", ".dart_tool",
    "Pods", "DerivedData", ".build", "coverage", ".expo", ".wrangler", ".vercel", ".terraform",
    "test-results", "playwright-report", "blackbox-results", ".devenv", ".bundle", ".bundle-reports", ".astro", ".eslintcache",
    ".flutter-plugins", ".flutter-plugins-dependencies", "next-env.d.ts", "local.properties",
];

/// Whether an ignored path (as `git ls-files --others --ignored --directory`
/// prints it, a directory with a trailing `/`) is build output or a cache —
/// or lies inside one — rather than something a person wrote. Secrets
/// ([`is_secret`]) count too: they are copies, and a plain-text copy is not
/// something to keep in an archive.
pub fn is_regenerable(path: &str) -> bool {
    let p = path.trim_end_matches('/');
    let generated = |c: &str| REGENERABLE.contains(&c) || c.starts_with("dist-");
    p.split('/').any(generated)
        || is_secret(p)
        || p.ends_with(".pyc")
        || p.rsplit('/').next().is_some_and(|f| f == ".DS_Store" || f.ends_with(".tsbuildinfo") || f.ends_with(".log"))
}

/// The repos' reasons, each once, in order.
fn summarize(saved: &[&str]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for s in saved {
        if !out.contains(s) {
            out.push(s);
        }
    }
    out.join(", ")
}

fn short_list(items: &[String], max: usize) -> String {
    let mut s = items.iter().take(max).cloned().collect::<Vec<_>>().join(", ");
    if items.len() > max {
        s.push_str(&format!(" +{}", items.len() - max));
    }
    s
}

fn plural(n: u32) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// A task directory entry that is the task's own content: not a repo
/// worktree, not a file tenx writes (`TASK.md`, the `AGENTS.md`/`CLAUDE.md`
/// links), and not hidden — hidden entries are tool state (`.tenx-*`,
/// `.secrets*`, `.claude`, `.playwright-mcp`) that nobody reads after the task.
pub fn is_own_file(entry: &str, repos: &[String]) -> bool {
    !entry.starts_with('.') && !repos.iter().any(|r| r == entry) && !matches!(entry, "TASK.md" | "AGENTS.md" | "CLAUDE.md")
}

/// Which of the `Delete` and `Archive` tasks to remove. `tasks` is every task: its verdict
/// and last activity. With `keep`, only as many as it takes to get the total
/// down to `keep`, the longest idle first; without, every one. Returns
/// indexes into `tasks`, longest idle first.
pub fn plan(tasks: &[(Verdict, Option<SystemTime>)], keep: Option<usize>) -> Vec<usize> {
    let mut deletable: Vec<usize> = (0..tasks.len()).filter(|&i| tasks[i].0.removes()).collect();
    // `None` (no sign of activity at all) sorts first: oldest.
    deletable.sort_by_key(|&i| tasks[i].1);
    if let Some(keep) = keep {
        let excess = tasks.len().saturating_sub(keep);
        deletable.truncate(excess);
    }
    deletable
}

/// A file that holds secrets in plain text: `.env`, `.env.local`,
/// `secrets.prod.env`, `secrets.yaml`, a key. tenx deletes released secrets
/// when a task's window closes (`forget_released`); cleanup does the same
/// and never copies one into the archive.
pub fn is_secret(path: &str) -> bool {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    let stem = name.split('.').find(|p| !p.is_empty()).unwrap_or("");
    name.starts_with(".env")
        || stem == "secrets"
        || stem == "secret"
        || name.contains(".secrets.")
        || name.ends_with(".pem")
        || name.ends_with(".p8")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
}

/// The paths `git status --porcelain=v2` names (changed, renamed, unmerged,
/// untracked): the last of a fixed number of fields, a rename's original
/// after a tab.
pub fn porcelain_paths(status: &str) -> Vec<&str> {
    status
        .lines()
        .filter_map(|l| match l.as_bytes().first() {
            Some(b'1') => l.splitn(9, ' ').nth(8),
            Some(b'2') => l.splitn(10, ' ').nth(9).and_then(|p| p.split('\t').next()),
            Some(b'u') => l.splitn(11, ' ').nth(10),
            Some(b'?') => l.strip_prefix("? "),
            _ => None,
        })
        .collect()
}

/// Whether `git status --porcelain=v2` reports a submodule with changes of
/// its own: the `<sub>` field is `S` followed by any of `C`, `M`, `U`.
pub fn porcelain_submodule_changes(status: &str) -> bool {
    status.lines().any(|l| {
        let sub = match l.as_bytes().first() {
            Some(b'1' | b'2' | b'u') => l.split(' ').nth(2),
            _ => None,
        };
        sub.is_some_and(|s| s.starts_with('S') && s != "S...")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(days: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(days * 86400)
    }
    const NOW: u64 = 100;

    fn clean(name: &str) -> RepoFacts {
        RepoFacts {
            name: name.into(),
            git: Some(RepoGit { name: name.into(), branch: "t".into(), base: "main".into(), ..Default::default() }),
            local_only: Some(0),
            merged_covers: false,
            ignored: vec![],
            submodule_changes: false,
            prs: vec![],
        }
    }

    fn input(repos: Vec<RepoFacts>) -> CleanupInput {
        CleanupInput {
            status: TaskStatus::Idle,
            pinned: false,
            window_open: false,
            watching: false,
            secrets_pending: false,
            last_active: Some(at(NOW - 30)),
            repos,
            own_files: vec![],
        }
    }

    fn v(i: &CleanupInput) -> Verdict {
        verdict(i, DEFAULT_MIN_IDLE, None, at(NOW))
    }

    fn archiving(i: &CleanupInput) -> Verdict {
        verdict(i, DEFAULT_MIN_IDLE, Some(DEFAULT_ARCHIVE_AFTER), at(NOW))
    }

    fn pr(state: &str) -> Pr {
        Pr { state: state.into(), url: format!("https://x/pull/{}", state.len()) }
    }

    fn with_git(mut r: RepoFacts, f: impl FnOnce(&mut RepoGit)) -> RepoFacts {
        f(r.git.as_mut().unwrap());
        r
    }

    #[test]
    fn a_clean_old_task_is_deleted() {
        assert_eq!(v(&input(vec![clean("app")])), Verdict::Delete("no commits, idle 1mo".into()));
        assert_eq!(v(&input(vec![])), Verdict::Delete("no repos, idle 1mo".into()));
        let mut i = input(vec![]);
        i.last_active = None;
        assert_eq!(v(&i), Verdict::Delete("no repos, never used".into()));
    }

    #[test]
    fn tasks_in_use_are_kept() {
        let base = input(vec![clean("app")]);
        type Change = fn(&mut CleanupInput);
        let cases: [(Change, &str); 8] = [
            (|i| i.pinned = true, "pinned"),
            (|i| i.status = TaskStatus::Working, "agent working"),
            (|i| i.status = TaskStatus::Blocked, "waiting for you"),
            (|i| i.status = TaskStatus::Signaled, "waiting for you"),
            (|i| i.window_open = true, "window open"),
            (|i| i.watching = true, "waiting for PR feedback"),
            (|i| i.secrets_pending = true, "secrets requested"),
            (|i| i.last_active = Some(at(NOW - 2)), "active 2d ago"),
        ];
        for (f, want) in cases {
            let mut i = base.clone();
            f(&mut i);
            assert_eq!(v(&i), Verdict::Keep(want.into()));
        }
    }

    #[test]
    fn a_live_agent_session_keeps_the_task_even_without_its_window() {
        let mut i = input(vec![clean("app")]);
        i.status = TaskStatus::Done;
        assert_eq!(v(&i), Verdict::Keep("agent session open".into()));
    }

    #[test]
    fn ignored_files_that_are_work_are_saved() {
        let r = RepoFacts { ignored: vec!["notes.local.md".into(), "scratch/".into()], ..clean("app") };
        assert_eq!(v(&input(vec![r.clone()])), Verdict::Review("app: ignored files: notes.local.md, scratch/".into()));
        assert_eq!(archiving(&input(vec![r])), Verdict::Archive("app: ignored files: notes.local.md, scratch/, idle 1mo".into()));
    }

    #[test]
    fn build_output_and_caches_are_regenerable() {
        for p in ["node_modules/", "web/node_modules/", "target/", "a/__pycache__/x.pyc", "x.pyc", ".DS_Store", "app/.next/", "tsconfig.tsbuildinfo", "npm-debug.log"] {
            assert!(is_regenerable(p), "{p}");
        }
        for p in ["web/test-results/", "apps/backend/.devenv/bin/", "packages/x/dist-obfuscated/", "api/blackbox-results/", "web/next-env.d.ts"] {
            assert!(is_regenerable(p), "{p}");
        }
        for p in ["notes.md", "scratch/", "data.sqlite", "CLAUDE.local.md", "nuc/open-notebook/backups/", "Gemfile.lock", "district-notes/", "distribution.md", "q3-report/", "bin/", "vendor/"] {
            assert!(!is_regenerable(p), "{p}");
        }
    }

    #[test]
    fn secrets_are_never_archived() {
        for p in [".env", "app/.env.local", "secrets.prod.env", "r4s/secrets.yaml", "nuc/mcp-gateway/secrets.env", "app.secrets.json", "AuthKey_X.p8", "tls.pem", "id_ed25519"] {
            assert!(is_secret(p) && is_regenerable(p), "{p}");
        }
        for p in ["notes.md", "environment.md", "keys/", "pitch.key", "secret-santa.md", "secrets-rotation-plan.md"] {
            assert!(!is_secret(p), "{p}");
        }
    }

    #[test]
    fn uncommitted_files_and_conflicts_need_review() {
        let i = input(vec![with_git(clean("app"), |g| g.changed = 2)]);
        assert_eq!(v(&i), Verdict::Review("app: 2 uncommitted files".into()));
        let i = input(vec![with_git(clean("app"), |g| {
            g.changed = 1;
            g.conflicts = 1
        })]);
        assert_eq!(v(&i), Verdict::Review("app: merge conflicts".into()));
    }

    #[test]
    fn a_broken_worktree_needs_review() {
        let mut r = clean("app");
        r.git = None;
        assert_eq!(v(&input(vec![r])), Verdict::Review("app: git cannot read the worktree".into()));
    }

    #[test]
    fn commits_no_remote_has_need_review() {
        let r = RepoFacts { local_only: Some(3), ..with_git(clean("app"), |g| g.ahead = 3) };
        assert_eq!(v(&input(vec![r])), Verdict::Review("app: 3 commits not on any remote".into()));
    }

    #[test]
    fn an_unknown_remote_state_needs_review() {
        let r = RepoFacts { local_only: None, ..clean("app") };
        assert_eq!(archiving(&input(vec![r])), Verdict::Review("app: could not check the remote".into()));
    }

    #[test]
    fn pushed_commits_are_safe() {
        let pushed = with_git(clean("app"), |g| g.ahead = 3);
        assert_eq!(v(&input(vec![pushed.clone()])), Verdict::Delete("pushed, idle 1mo".into()));
        let mut closed = pushed;
        closed.prs = vec![pr("CLOSED")];
        assert_eq!(v(&input(vec![closed])), Verdict::Delete("PR closed, pushed, idle 1mo".into()));
    }

    #[test]
    fn a_merged_pr_covers_only_the_commits_it_took_in() {
        let mut r = RepoFacts { local_only: Some(5), ..with_git(clean("app"), |g| g.ahead = 5) };
        r.prs = vec![pr("MERGED")];
        // Commits made after the merge: HEAD is not in the PR.
        assert_eq!(v(&input(vec![r.clone()])), Verdict::Review("app: 5 commits not on any remote".into()));
        r.merged_covers = true;
        assert_eq!(v(&input(vec![r])), Verdict::Delete("PR merged, idle 1mo".into()));
    }

    #[test]
    fn an_open_pr_needs_review() {
        let mut r = with_git(clean("app"), |g| g.ahead = 1);
        r.prs = vec![pr("MERGED"), pr("OPEN")];
        assert_eq!(v(&input(vec![r])), Verdict::Review("app: PR open https://x/pull/4".into()));
    }

    #[test]
    fn a_time_in_the_future_counts_as_now() {
        let mut i = input(vec![]);
        i.last_active = Some(at(NOW + 3));
        assert_eq!(archiving(&i), Verdict::Keep("active 0m ago".into()));
    }

    #[test]
    fn every_repo_must_be_safe_and_reasons_are_listed_once() {
        let mut merged = clean("api");
        merged.prs = vec![pr("MERGED")];
        let i = input(vec![merged.clone(), clean("web"), merged]);
        assert_eq!(v(&i), Verdict::Delete("PR merged, no commits, idle 1mo".into()));
        let i = input(vec![clean("api"), with_git(clean("web"), |g| g.changed = 1), RepoFacts { local_only: Some(1), ..clean("ops") }]);
        assert_eq!(v(&i), Verdict::Review("web: 1 uncommitted file; ops: 1 commit not on any remote".into()));
    }

    #[test]
    fn old_tasks_with_saveable_problems_are_archived() {
        // 30 days idle in the fixtures: exactly the default.
        let i = input(vec![with_git(clean("app"), |g| g.changed = 2), RepoFacts { local_only: Some(1), ..clean("api") }]);
        assert_eq!(archiving(&i), Verdict::Archive("app: 2 uncommitted files; api: 1 commit not on any remote, idle 1mo".into()));
        let mut i = input(vec![]);
        i.own_files = vec!["notes.md".into()];
        assert_eq!(archiving(&i), Verdict::Archive("own files: notes.md, idle 1mo".into()));
        i.last_active = None;
        assert_eq!(archiving(&i), Verdict::Archive("own files: notes.md, never used".into()));
        // Younger: still a person's call.
        i.last_active = Some(at(NOW - 29));
        assert_eq!(archiving(&i), Verdict::Review("own files: notes.md".into()));
        // A clean old task is just deleted.
        assert_eq!(archiving(&input(vec![clean("app")])), Verdict::Delete("no commits, idle 1mo".into()));
    }

    #[test]
    fn open_prs_conflicts_and_broken_worktrees_are_never_archived() {
        let mut open = with_git(clean("app"), |g| g.changed = 1);
        open.prs = vec![pr("OPEN")];
        let mut broken = clean("api");
        broken.git = None;
        let conflict = with_git(clean("web"), |g| {
            g.changed = 1;
            g.conflicts = 1
        });
        for r in [open, broken, conflict] {
            let mut i = input(vec![r]);
            i.own_files = vec!["notes.md".into()];
            i.last_active = Some(at(0));
            assert!(matches!(archiving(&i), Verdict::Review(_)), "{:?}", archiving(&i));
        }
    }

    #[test]
    fn porcelain_paths_and_submodules_are_read() {
        let st = "# branch.head t\n1 .M N... 100644 100644 100644 a b src/a file.rs\n2 R. N... 100644 100644 100644 a b R100 new name.rs\told.rs\nu UU N... 1 2 3 4 a b c c.rs\n? new dir/x.txt\n1 .M S.M. 160000 160000 160000 a b sub\n";
        assert_eq!(porcelain_paths(st), vec!["src/a file.rs", "new name.rs", "c.rs", "new dir/x.txt", "sub"]);
        assert!(porcelain_submodule_changes(st));
        assert!(!porcelain_submodule_changes("1 M. S... 160000 160000 160000 a b sub\n1 .M N... 100644 100644 100644 a b x\n"));
    }

    #[test]
    fn a_changed_submodule_needs_a_person() {
        let mut r = with_git(clean("app"), |g| g.changed = 1);
        r.submodule_changes = true;
        let mut i = input(vec![r]);
        i.last_active = Some(at(0));
        assert_eq!(archiving(&i), Verdict::Review("app: a submodule has changes".into()));
    }

    #[test]
    fn own_files_need_review() {
        let mut i = input(vec![]);
        i.own_files = vec!["a.md".into(), "b.md".into(), "data".into(), "e".into()];
        assert_eq!(v(&i), Verdict::Review("own files: a.md, b.md, data +1".into()));
    }

    #[test]
    fn hidden_entries_repos_and_tenx_files_are_not_own_files() {
        let repos = vec!["app".to_string()];
        for e in ["app", "TASK.md", "AGENTS.md", "CLAUDE.md", ".tenx-live.json", ".claude", ".playwright-mcp", ".secrets.env"] {
            assert!(!is_own_file(e, &repos), "{e}");
        }
        assert!(is_own_file("REPORT.md", &repos));
        assert!(is_own_file("data", &repos));
    }

    #[test]
    fn plan_deletes_the_oldest_until_the_target() {
        let d = |s: &str| Verdict::Delete(s.into());
        let tasks = vec![
            (d("a"), Some(at(50))),
            (Verdict::Keep("k".into()), Some(at(1))),
            (d("b"), Some(at(10))),
            (Verdict::Review("r".into()), Some(at(2))),
            (d("c"), None),
            (Verdict::Archive("e".into()), Some(at(30))),
        ];
        assert_eq!(plan(&tasks, None), vec![4, 2, 5, 0]);
        assert_eq!(plan(&tasks, Some(4)), vec![4, 2]);
        assert_eq!(plan(&tasks, Some(6)), Vec::<usize>::new());
        // A target below what can go removes every deletable task, no more.
        assert_eq!(plan(&tasks, Some(0)), vec![4, 2, 5, 0]);
    }
}
