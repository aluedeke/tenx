//! `tenx task cleanup`: delete the tasks whose work is saved elsewhere, across
//! every registered workspace — the oldest first, down to a target count when
//! one is given.
//!
//! The rule is `tenx_core::cleanup::verdict`; this module reads its facts live:
//! git status of every worktree (never the watcher's cache — `task rm` removes
//! worktrees with `--force`), the session registry and tmux for whether a task
//! is in use, the task directory for files of its own. PR states come from the
//! watcher's `.tenx-live.json`, looked up again with `gh` for a task whose
//! verdict rests on them. Every task is checked once more right before it is
//! deleted, since an agent may have started in it meanwhile.
//!
//! An `Archive` task first has what it would lose copied to
//! `~/.local/share/tenx/archive/<workspace>/<slug>-<date>/` ([`archive`]):
//! `TASK.md`, its own files, each repo's uncommitted changes as a patch plus
//! its untracked files, and the commits no remote has as a git bundle. Only
//! when all of that worked is the task deleted. The tasks that need a look are
//! asked about one at a time (after the plan's y/N, or alone with `--review`);
//! the picked ones are archived and deleted. Deleting runs in the background,
//! several tasks at once, while the questions go on.

use crate::workspace::{Task, Workspace};
use anyhow::Result;
use std::collections::HashMap;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use anyhow::{Context as _, bail};
use tenx_core::cleanup::{self, CleanupInput, Pr, RepoFacts, Verdict};

pub use tenx_core::cleanup::{DEFAULT_ARCHIVE_AFTER, DEFAULT_MIN_IDLE};

/// One task and what cleanup decided about it.
pub struct Entry {
    pub ws: Workspace,
    pub task: Task,
    pub verdict: Verdict,
    pub last_active: Option<SystemTime>,
}

impl Entry {
    fn label(&self) -> String {
        format!("{}/{}", self.ws.config.name, self.task.name)
    }
}

/// What the live sources say about every task at once: one registry read, one
/// `list-windows`, one look at the running `tenx pr wait`s.
struct Context {
    sessions: Vec<crate::workspace::sessions::Session>,
    signals: crate::workspace::Signals,
    windows: Vec<crate::tmux::Window>,
    pane_paths: HashMap<String, Vec<PathBuf>>,
    waits: Vec<tenx_core::prwatch::WaitRecord>,
    /// Bare repos whose `fetch --prune` failed: their remote-tracking refs may
    /// be stale, so nothing is judged pushed there.
    unfetched: std::collections::HashSet<PathBuf>,
}

impl Context {
    /// Fails when tmux is running but its windows can't be read: no window
    /// would look open, and a task with an agent in one would look free.
    fn read(unfetched: std::collections::HashSet<PathBuf>) -> Result<Self> {
        let (windows, pane_paths) = if crate::tmux::server_running() {
            let windows = crate::tmux::list_windows()?;
            if windows.is_empty() {
                bail!("tmux is running but listed no windows: try again in a moment");
            }
            (windows, crate::tmux::pane_paths_by_window()?)
        } else {
            (Vec::new(), HashMap::new())
        };
        Ok(Context {
            sessions: crate::workspace::sessions::sessions(),
            signals: crate::tmux::signals_from(&windows),
            windows,
            pane_paths,
            waits: crate::cli::prwatch::waits(),
            unfetched,
        })
    }

    /// Whether the task's window is open. Errs towards open: a window by the
    /// task's name that predates the task-dir mark is taken as the task's,
    /// even if its panes have moved away. Nothing acts on that window; it
    /// only keeps the task.
    fn window_open(&self, task: &Task) -> bool {
        // By the task-dir mark first: a window renamed by hand is still the
        // task's.
        self.windows
            .iter()
            .any(|w| crate::tmux::window_owned_by(w, &self.pane_paths, &task.path) || (w.name == task.name && w.task_dir.is_none()))
    }

    /// The facts about one task, with the watcher's PR states.
    fn input(&self, ws: &Workspace, global: &crate::workspace::GlobalConfig, task: &Task) -> CleanupInput {
        let dir = &task.path;
        let state = crate::workspace::resolve_task_state(dir, &self.sessions, &self.signals);
        let mut input = CleanupInput {
            status: state.status,
            pinned: crate::cli::task::is_pinned(dir),
            window_open: self.window_open(task),
            watching: !crate::cli::prwatch::watched_in(&self.waits, dir).is_empty(),
            secrets_pending: !crate::workspace::secrets_pending(dir).is_empty() || !crate::workspace::secrets_pending_set(dir).is_empty(),
            last_active: None,
            repos: Vec::new(),
            own_files: Vec::new(),
        };
        // Kept whatever its repos say: spare it the git work.
        if matches!(cleanup::verdict(&input, Duration::ZERO, None, SystemTime::now()), Verdict::Keep(_)) {
            return input;
        }
        let prs = crate::live::read(dir).prs;
        let mut changed_paths = Vec::new();
        let bare_dir = ws.bare_dir(global);
        let repos = task
            .repos
            .iter()
            .map(|r| {
                let wt = dir.join(r);
                let fetched = !self.unfetched.contains(&crate::git::bare_repo_path(&bare_dir, r));
                let status = repo_git(r, &wt);
                let submodule_changes = status.as_ref().is_some_and(|s| s.2);
                let state = status.map(|(g, paths, _)| {
                    changed_paths.extend(paths);
                    g
                });
                let mut f = RepoFacts {
                    name: r.clone(),
                    git: state,
                    submodule_changes,
                    local_only: if fetched { git(&wt, &["rev-list", "--count", "HEAD", "--not", "--remotes"]).and_then(|o| o.trim().parse().ok()) } else { None },
                    merged_covers: false,
                    ignored: ignored_work(&wt).unwrap_or_else(|| vec!["(git could not list them)".into()]),
                    prs: Vec::new(),
                };
                set_prs(&mut f, &wt, &prs);
                f
            })
            .collect();
        input.repos = repos;
        input.last_active = last_active(ws, task, &changed_paths);
        input.own_files = own_files(dir, &task.repos);
        input
    }

    fn verdict(&self, ws: &Workspace, global: &crate::workspace::GlobalConfig, task: &Task, rules: Rules) -> (Verdict, Option<SystemTime>) {
        let mut input = self.input(ws, global, task);
        let judge = |i: &CleanupInput| cleanup::verdict(i, rules.min_idle, rules.archive_after, SystemTime::now());
        let mut v = judge(&input);
        // Never call a task safe on the watcher's cached PR states: a PR may
        // have been opened since, from anywhere. No answer, no removal.
        if v.removes() && !task.repos.is_empty() {
            let fresh = if crate::live::gh_available() { crate::live::fetch_prs(&task.path, &task.repos, &[]) } else { None };
            match fresh {
                Some((fresh, _)) => {
                    for r in &mut input.repos {
                        let wt = task.path.join(&r.name);
                        set_prs(r, &wt, &fresh);
                    }
                    v = judge(&input);
                }
                None => v = Verdict::Review("could not ask GitHub about its PRs (`gh`)".into()),
            }
        }
        (v, input.last_active)
    }
}

/// The repo's PRs, and whether a merged one took in `HEAD`.
fn set_prs(f: &mut RepoFacts, wt: &Path, prs: &[tenx_core::live::PrInfo]) {
    let mine: Vec<_> = prs.iter().filter(|p| p.repo == f.name).collect();
    f.prs = mine.iter().map(|p| Pr { state: p.state.clone(), url: p.url.clone() }).collect();
    f.merged_covers = mine
        .iter()
        .filter(|p| p.state == "MERGED" && !p.head.is_empty())
        .any(|p| git(wt, &["merge-base", "--is-ancestor", "HEAD", &p.head]).is_some());
}

/// `git -C <wt> <args>`'s stdout when it succeeds. `--no-optional-locks`, so
/// it never holds `index.lock` against an agent's commit.
fn git(wt: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(wt)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The worktree's state, the paths of its changed and untracked files, and
/// whether a submodule has changes. Unlike the sidebar's `live::fetch_git`,
/// every untracked file is listed whatever `status.showUntrackedFiles` says,
/// and submodules are looked into.
fn repo_git(name: &str, wt: &Path) -> Option<(tenx_core::sidebar::RepoGit, Vec<PathBuf>, bool)> {
    let status = git(wt, &["status", "--porcelain=v2", "--branch", "--untracked-files=all", "--ignore-submodules=none"])?;
    let mut g = tenx_core::sidebar::parse_status(name, &status);
    let base = base_ref(wt);
    if let Some((behind, ahead)) = git(wt, &["rev-list", "--left-right", "--count", &format!("{base}...HEAD")]).and_then(|o| tenx_core::sidebar::parse_counts(&o)) {
        g.behind = behind;
        g.ahead = ahead;
    } else {
        // Unknown is not "no commits": let the remote check decide.
        g.ahead = u32::MAX;
    }
    let paths = cleanup::porcelain_paths(&status).into_iter().map(|p| wt.join(p)).collect();
    Some((g, paths, cleanup::porcelain_submodule_changes(&status)))
}

/// The branch the task started from (`origin/<default>`).
fn base_ref(wt: &Path) -> String {
    git(wt, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .and_then(|c| crate::git::base_ref(Path::new(c.trim())).ok())
        .unwrap_or_else(|| "origin/main".into())
}

/// Ignored files and directories that are not build output or caches.
fn ignored_work(wt: &Path) -> Option<Vec<String>> {
    let out = git(wt, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "--no-empty-directory"])?;
    Some(out.lines().filter(|p| !cleanup::is_regenerable(p)).map(String::from).collect())
}

/// The newest sign of work in a task: the agent's transcript (whichever agent
/// the task runs), `TASK.md`, the worktrees' last commits and their changed
/// files (edited by hand, outside any agent); the task's creation when there
/// is nothing else.
fn last_active(ws: &Workspace, task: &Task, changed: &[PathBuf]) -> Option<SystemTime> {
    let mut times = vec![task.created_at];
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    times.extend(mtime(&task.path.join("TASK.md")));
    let agent = crate::agent::agent_for(ws, &task.path);
    let mut dirs = vec![task.path.clone()];
    // Codex's lookup reads every rollout: once is enough.
    if agent != crate::agent::AgentKind::Codex
        && let Ok(c) = task.path.canonicalize()
        && c != task.path
    {
        dirs.push(c);
    }
    for d in &dirs {
        if let Some(t) = crate::cli::agentlog::locate_transcript(agent.as_str(), &d.to_string_lossy(), None) {
            times.extend(mtime(&t));
        }
    }
    for r in &task.repos {
        let wt = task.path.join(r);
        if let Some(secs) = git(&wt, &["log", "-1", "--format=%ct"]).and_then(|o| o.trim().parse::<u64>().ok()) {
            times.push(SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        }
    }
    times.extend(changed.iter().take(500).filter_map(|p| mtime(p)));
    times.into_iter().max()
}

fn own_files(dir: &Path, repos: &[String]) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .map(|it| it.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| cleanup::is_own_file(n, repos)).collect())
        .unwrap_or_default();
    out.sort();
    out
}

/// The two ages the verdict needs.
#[derive(Clone, Copy)]
pub struct Rules {
    pub min_idle: Duration,
    /// `None`: never archive.
    pub archive_after: Option<Duration>,
}

/// Every non-run task of every registered workspace.
fn all_tasks() -> Vec<(Workspace, Task)> {
    let mut tasks = Vec::new();
    for ws in crate::workspace::registered_workspaces() {
        for task in ws.tasks().unwrap_or_default() {
            if crate::tmux::is_reserved_slug(&task.name) || crate::cli::schedule::is_run(&task.path) {
                continue;
            }
            tasks.push((ws.clone(), task));
        }
    }
    tasks
}

/// `fetch --prune` every bare repo the tasks use, so "pushed" is judged
/// against what the remote has now. Returns the ones that failed.
fn fetch_all(tasks: &[(Workspace, Task)]) -> std::collections::HashSet<PathBuf> {
    let global = crate::workspace::load_global().unwrap_or_default();
    let mut bares: Vec<PathBuf> = tasks
        .iter()
        .flat_map(|(ws, t)| {
            let bare_dir = ws.bare_dir(&global);
            t.repos.iter().map(move |r| crate::git::bare_repo_path(&bare_dir, r)).collect::<Vec<_>>()
        })
        .collect();
    bares.sort();
    bares.dedup();
    // A repo whose bare clone isn't where the config says can't be fetched:
    // nothing in it is judged pushed.
    let (bares, missing): (Vec<PathBuf>, Vec<PathBuf>) = bares.into_iter().partition(|p| p.exists());
    eprintln!("fetching {} repos…", bares.len());
    let failed = std::sync::Mutex::new(missing.into_iter().collect::<std::collections::HashSet<_>>());
    parallel(&bares, |bare| {
        let name = bare.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let lock = bare.parent().and_then(|d| crate::git::lock_repo(d, &name).ok());
        if let Err(e) = crate::git::fetch(bare, &mut |_| {}) {
            eprintln!("! {e:#}");
            failed.lock().unwrap().insert(bare.clone());
        }
        drop(lock);
    });
    failed.into_inner().unwrap()
}

/// `f` over `items`, eight at a time; results in `items`' order.
fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = f(item);
                    results.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, r)| r).collect()
}

/// Every task in every registered workspace with its verdict, after fetching
/// every repo. Scheduled runs are left out: the schedule prunes its own.
pub fn gather(rules: Rules) -> Result<(Vec<Entry>, std::collections::HashSet<PathBuf>)> {
    let tasks = all_tasks();
    let unfetched = fetch_all(&tasks);
    let ctx = Context::read(unfetched.clone())?;
    let global = crate::workspace::load_global().unwrap_or_default();
    let verdicts = parallel(&tasks, |(ws, task)| ctx.verdict(ws, &global, task, rules));
    let entries = tasks.into_iter().zip(verdicts).map(|((ws, task), (verdict, last_active))| Entry { ws, task, verdict, last_active }).collect();
    Ok((entries, unfetched))
}

/// One task's verdict again, right before it is deleted.
fn recheck(e: &Entry, rules: Rules, unfetched: &std::collections::HashSet<PathBuf>) -> Result<Verdict> {
    let ctx = Context::read(unfetched.clone())?;
    let global = crate::workspace::load_global().unwrap_or_default();
    Ok(ctx.verdict(&e.ws, &global, &e.task, rules).0)
}

pub struct Options {
    /// Delete only as many as it takes to get down to this many tasks.
    pub keep: Option<usize>,
    pub rules: Rules,
    /// Walk through the tasks that need a look instead.
    pub review: bool,
    /// Delete without asking.
    pub yes: bool,
    /// Only print the plan.
    pub dry_run: bool,
    /// Also list the tasks kept because they are in use.
    pub verbose: bool,
}

pub fn run(opts: Options) -> Result<()> {
    let (entries, unfetched) = gather(opts.rules)?;
    let mut review_list: Vec<&Entry> = entries.iter().filter(|e| matches!(e.verdict, Verdict::Review(_))).collect();
    review_list.sort_by_key(|e| e.last_active);
    let terminal = std::io::stdin().is_terminal();
    if opts.review {
        if !terminal {
            bail!("--review asks a person about each task: run it in a terminal");
        }
        if review_list.is_empty() {
            println!("No task needs a look.");
            return Ok(());
        }
        return clean(&entries, &[], Some(&review_list), opts.rules, &unfetched);
    }
    let facts: Vec<_> = entries.iter().map(|e| (e.verdict.clone(), e.last_active)).collect();
    let chosen = cleanup::plan(&facts, opts.keep);
    let total = entries.len();
    let workspaces = entries.iter().map(|e| e.ws.dir.clone()).collect::<std::collections::HashSet<_>>().len();
    let count = |f: fn(&Verdict) -> bool| entries.iter().filter(|e| f(&e.verdict)).count();
    let (deletable, archivable, review, kept) = (
        count(|v| matches!(v, Verdict::Delete(_))),
        count(|v| matches!(v, Verdict::Archive(_))),
        count(|v| matches!(v, Verdict::Review(_))),
        count(|v| matches!(v, Verdict::Keep(_))),
    );

    println!(
        "{total} tasks in {workspaces} workspaces: {deletable} safe to delete, {archivable} to archive and delete, {review} need a look, {kept} in use."
    );
    let age = |e: &Entry| e.last_active.map(tenx_core::time::format_age).unwrap_or_else(|| "?".into());

    if !review_list.is_empty() {
        println!("\nNeed a look (not deleted unless you pick them; `tenx task cleanup --review` asks about each):");
        for e in &review_list {
            println!("  {:<50} {:>4}  {}", e.label(), age(e), e.verdict.reason());
        }
    }
    if opts.verbose {
        println!("\nIn use (kept):");
        for e in entries.iter().filter(|e| matches!(e.verdict, Verdict::Keep(_))) {
            println!("  {:<50} {:>4}  {}", e.label(), age(e), e.verdict.reason());
        }
    }
    if chosen.is_empty() {
        match opts.keep {
            Some(k) if total <= k => println!("\n{total} tasks, at most {k} wanted: nothing to delete."),
            _ => println!("\nNothing is safe to delete."),
        }
    } else {
        println!("\nTo delete ({}), longest idle first; [archive] = saved to {} first:", chosen.len(), archive_root().map(|p| p.display().to_string()).unwrap_or_default());
        for &i in &chosen {
            let e = &entries[i];
            let mark = if matches!(e.verdict, Verdict::Archive(_)) { "[archive] " } else { "" };
            println!("  {:<50} {:>4}  {mark}{}", e.label(), age(e), e.verdict.reason());
        }
        let left = total - chosen.len();
        match opts.keep {
            Some(k) if left > k => println!("\nThat leaves {left} tasks, {} more than {k}: the rest need a look or are in use.", left - k),
            _ => println!("\nThat leaves {left} tasks."),
        }
    }

    if opts.dry_run {
        return Ok(());
    }
    if opts.yes {
        return clean(&entries, &chosen, None, opts.rules, &unfetched);
    }
    if !terminal {
        println!("Nothing deleted: run with --yes to delete without a terminal.");
        return Ok(());
    }
    let go = !chosen.is_empty() && ask(&format!("delete {} tasks (worktrees, branches, task directories)? [y/N] ", chosen.len()))?;
    let review_now = !review_list.is_empty()
        && ask(&format!(
            "go through the {} tasks that need a look now{}? [y/N] ",
            review_list.len(),
            if go { " (the deleting runs meanwhile)" } else { "" }
        ))?;
    if !go && !review_now {
        eprintln!("nothing deleted");
        return Ok(());
    }
    clean(&entries, if go { &chosen } else { &[] }, review_now.then_some(&review_list[..]), opts.rules, &unfetched)
}

/// A y/N question on the terminal.
fn ask(question: &str) -> Result<bool> {
    eprint!("{question}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().eq_ignore_ascii_case("y"))
}

/// Delete a task, archiving it first when asked. Returns the archive.
fn remove(e: &Entry, archive_first: bool) -> Result<Option<PathBuf>> {
    let dir = if archive_first { Some(archive(e).context("archive failed, task kept")?) } else { None };
    crate::cli::task::rm_in(&e.ws, &e.task.name, true)?;
    Ok(dir)
}

/// Why a task is on the delete queue.
#[derive(Clone, Copy)]
enum Pick {
    /// In the plan: deleted if it still `removes()`.
    Planned,
    /// Picked in the review: archived and deleted unless it is in use now.
    Reviewed,
}

/// How many tasks are deleted at once. Each archives, asks GitHub and runs
/// git; `rm_in` locks a repo for its own few git calls.
const WORKERS: usize = 6;

/// Check one queued task again and delete it. The line to print, and whether
/// it was deleted.
fn clean_one(e: &Entry, pick: Pick, rules: Rules, unfetched: &std::collections::HashSet<PathBuf>) -> (bool, String) {
    // Read again: an agent may have started, or a file changed, since.
    let now = recheck(e, rules, unfetched).unwrap_or_else(|err| Verdict::Keep(format!("could not check again: {err:#}")));
    let go = match pick {
        Pick::Planned => now.removes(),
        Pick::Reviewed => !matches!(now, Verdict::Keep(_)),
    };
    if !go {
        return (false, format!("kept {}: {}", e.label(), now.reason()));
    }
    let archive_first = matches!(pick, Pick::Reviewed) || matches!(now, Verdict::Archive(_));
    match remove(e, archive_first) {
        Ok(Some(dir)) => (true, format!("deleted {} (archived in {})", e.label(), dir.display())),
        Ok(None) => (true, format!("deleted {}", e.label())),
        Err(err) => (false, format!("! {}: {err:#}", e.label())),
    }
}

/// What the workers did. While the review asks questions their lines are
/// held, so they don't land in the middle of a question.
struct Report {
    live: bool,
    held: Vec<String>,
    deleted: usize,
    kept: usize,
}

impl Report {
    fn say(&mut self, line: String) {
        if self.live {
            println!("{line}");
        } else {
            self.held.push(line);
        }
    }
}

/// Delete the `planned` tasks, [`WORKERS`] at a time, in the background. With
/// a `review` list, ask about each of its tasks meanwhile — longest idle
/// first — and queue the picked ones too; then wait for the rest.
fn clean<'a>(
    entries: &'a [Entry],
    planned: &[usize],
    review: Option<&[&'a Entry]>,
    rules: Rules,
    unfetched: &std::collections::HashSet<PathBuf>,
) -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (tx, rx) = std::sync::mpsc::channel::<(&'a Entry, Pick)>();
    let rx = std::sync::Mutex::new(rx);
    let (queued, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let report = std::sync::Mutex::new(Report { live: review.is_none(), held: Vec::new(), deleted: 0, kept: 0 });
    let asked = std::thread::scope(|s| -> Result<()> {
        for _ in 0..WORKERS {
            s.spawn(|| {
                loop {
                    let job = rx.lock().unwrap().recv();
                    let Ok((e, pick)) = job else { break };
                    let (deleted, line) = clean_one(e, pick, rules, unfetched);
                    let mut r = report.lock().unwrap();
                    if deleted {
                        r.deleted += 1;
                    } else {
                        r.kept += 1;
                    }
                    r.say(line);
                    done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        let send = |e: &'a Entry, pick: Pick| {
            queued.fetch_add(1, Ordering::Relaxed);
            // The workers outlive this loop: a send fails only if they all died.
            let _ = tx.send((e, pick));
        };
        for &i in planned {
            send(&entries[i], Pick::Planned);
        }
        let asked = match review {
            Some(list) => ask_each(list, |e| send(e, Pick::Reviewed), || {
                let (d, q) = (done.load(Ordering::Relaxed), queued.load(Ordering::Relaxed));
                (q > 0).then(|| format!(" (deleting: {d}/{q} done)"))
            }),
            None => Ok(()),
        };
        drop(tx);
        let mut r = report.lock().unwrap();
        let waiting = queued.load(Ordering::Relaxed) - done.load(Ordering::Relaxed);
        if !r.live {
            println!();
            for line in r.held.drain(..) {
                println!("{line}");
            }
            r.live = true;
        }
        if waiting > 0 {
            println!("… {waiting} more to go");
        }
        asked
    });
    let r = report.into_inner().unwrap();
    let left = entries.len() - r.deleted;
    println!("\nDeleted {} tasks{}; {left} left.", r.deleted, if r.kept > 0 { format!(", kept {}", r.kept) } else { String::new() });
    asked
}

/// The review's questions: each task's reasons and todos, then archive and
/// delete (`pick`), skip, or stop asking. `status` is appended to the prompt.
fn ask_each<'a>(list: &[&'a Entry], mut pick: impl FnMut(&'a Entry), status: impl Fn() -> Option<String>) -> Result<()> {
    for (n, e) in list.iter().enumerate() {
        let age = e.last_active.map(tenx_core::time::format_age).unwrap_or_else(|| "?".into());
        println!("\n[{}/{}] {}  —  {}", n + 1, list.len(), e.task.display_name, e.label());
        println!("  idle {age}, repos: {}", if e.task.repos.is_empty() { "none".into() } else { e.task.repos.join(", ") });
        for part in e.verdict.reason().split("; ") {
            println!("  • {part}");
        }
        if let Ok(md) = std::fs::read_to_string(e.task.path.join("TASK.md"))
            && let Some(t) = tenx_core::sidebar::todos(&md)
        {
            println!("  todos {}/{} done{}", t.done, t.total, t.open.first().map(|o| format!(", next: {o}")).unwrap_or_default());
        }
        loop {
            eprint!("  [a]rchive and delete, [s]kip, [q]uit asking{}? ", status().unwrap_or_default());
            std::io::stderr().flush()?;
            let mut line = String::new();
            if std::io::stdin().lock().read_line(&mut line)? == 0 {
                return Ok(());
            }
            match line.trim() {
                "a" => {
                    pick(e);
                    break;
                }
                "s" | "" => break,
                "q" => return Ok(()),
                _ => {}
            }
        }
    }
    Ok(())
}

/// `~/.local/share/tenx/archive`.
pub fn archive_root() -> Result<PathBuf> {
    Ok(crate::workspace::home_dir()?.join(".local/share/tenx/archive"))
}

/// Save what deleting the task would lose, in a new directory under
/// [`archive_root`]; see the module doc. Any step that fails fails the whole
/// archive, and the caller then keeps the task.
pub fn archive(e: &Entry) -> Result<PathBuf> {
    archive_in(e, &archive_root()?)
}

fn archive_in(e: &Entry, root: &Path) -> Result<PathBuf> {
    let (dest, result) = archive_into(e, root)?;
    if let Err(err) = result {
        // No half archive left looking like a real one.
        let _ = std::fs::remove_dir_all(&dest);
        return Err(err);
    }
    Ok(dest)
}

/// The archive's directory, and whether filling it worked.
fn archive_into(e: &Entry, root: &Path) -> Result<(PathBuf, Result<()>)> {
    let today = jiff::Zoned::now().strftime("%Y-%m-%d").to_string();
    let parent = root.join(&e.ws.config.name);
    let mut dest = parent.join(format!("{}-{today}", e.task.name));
    let mut n = 2;
    while dest.exists() {
        dest = parent.join(format!("{}-{today}-{n}", e.task.name));
        n += 1;
    }
    std::fs::create_dir_all(&dest).with_context(|| format!("create {}", dest.display()))?;
    let result = fill_archive(e, &dest, &today);
    Ok((dest, result))
}

fn fill_archive(e: &Entry, dest: &Path, today: &str) -> Result<()> {
    let src = &e.task.path;
    let mut readme = format!(
        "# {}\n\nArchived by `tenx task cleanup` on {today} from `{}`. Plain-text secrets (`.env*`, `secrets.*`, keys), build output and caches were left out.\n\n",
        e.task.display_name,
        src.display()
    );
    if src.join("TASK.md").is_file() {
        std::fs::copy(src.join("TASK.md"), dest.join("TASK.md"))?;
    }
    for repo in &e.task.repos {
        readme.push_str(&archive_repo(&src.join(repo), repo, dest)?);
    }
    // Copied, not moved: if anything fails, the task keeps all it had. Under
    // `files/`, so no name of the task's can meet one of the archive's.
    for name in own_files(src, &e.task.repos) {
        copy_filtered(&src.join(&name), &dest.join("files").join(&name))?;
        readme.push_str(&format!("- `files/{name}`: the task's own file\n"));
    }
    std::fs::write(dest.join("ARCHIVE.md"), readme)?;
    Ok(())
}

/// One worktree's uncommitted changes, untracked and ignored files (build
/// output and caches left out), and its branch's commits; returns the README
/// lines for what it saved.
fn archive_repo(wt: &Path, repo: &str, dest: &Path) -> Result<String> {
    let git = |args: &[&str]| -> Result<Vec<u8>> {
        let out = std::process::Command::new("git").arg("-C").arg(wt).args(args).stdin(std::process::Stdio::null()).output()?;
        if !out.status.success() {
            bail!("git {} in {}: {}", args.join(" "), wt.display(), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(out.stdout)
    };
    let mut lines = String::new();
    let branch = String::from_utf8_lossy(&git(&["branch", "--show-current"])?).trim().to_string();
    // A detached HEAD has no branch to name.
    let (branch, target) = if branch.is_empty() { ("(detached HEAD)".to_string(), "restored".to_string()) } else { (branch.clone(), branch) };
    // Plumbing: `git diff` follows the user's config (external diff tools,
    // colour, no prefixes, textconv) and may write a patch `git apply` refuses.
    let diff = git(&["diff-index", "-p", "--binary", "HEAD"])?;
    if !diff.is_empty() {
        let f = format!("{repo}.uncommitted.patch");
        std::fs::write(dest.join(&f), diff)?;
        lines.push_str(&format!("- `{f}`: uncommitted changes in `{repo}` (`git apply {f}` on `{branch}`)\n"));
    }
    let untracked = git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
    use std::os::unix::ffi::OsStrExt;
    // By bytes: a name that isn't UTF-8 is still a file to keep.
    let files: Vec<&Path> = untracked.split(|b| *b == 0).filter(|f| !f.is_empty()).map(|f| Path::new(std::ffi::OsStr::from_bytes(f))).collect();
    if !files.is_empty() {
        let dir = dest.join(format!("{repo}.untracked"));
        for f in &files {
            let to = dir.join(f);
            std::fs::create_dir_all(to.parent().unwrap_or(&dir))?;
            copy_filtered(&wt.join(f), &to).with_context(|| format!("copy {}", f.display()))?;
        }
        lines.push_str(&format!("- `{repo}.untracked/`: {} untracked file(s) of `{repo}`\n", files.len()));
    }
    let ignored = ignored_work(wt).context("list ignored files")?;
    if !ignored.is_empty() {
        let dir = dest.join(format!("{repo}.ignored"));
        for f in &ignored {
            let rel = Path::new(f.trim_end_matches('/'));
            let to = dir.join(rel);
            std::fs::create_dir_all(to.parent().unwrap_or(&dir))?;
            copy_filtered(&wt.join(rel), &to).with_context(|| format!("copy {f}"))?;
        }
        lines.push_str(&format!("- `{repo}.ignored/`: {} file(s) or folder(s) of `{repo}` that git ignores\n", ignored.len()));
    }
    // The whole branch since it left the default branch, not only what no
    // remote has today: a remote branch deleted after a squash merge would
    // otherwise be a prerequisite the bundle can't be restored without.
    let base = base_ref(wt);
    let since_base = String::from_utf8_lossy(&git(&["rev-list", "--count", "HEAD", "--not", &base])?).trim().parse::<u32>().unwrap_or(0);
    if since_base > 0 {
        let f = format!("{repo}.bundle");
        git(&["bundle", "create", &dest.join(&f).to_string_lossy(), "HEAD", "--not", &base])?;
        lines.push_str(&format!(
            "- `{f}`: the {since_base} commit(s) of `{branch}` on top of `{base}` (`git fetch {f} HEAD:{target}` in a clone of `{repo}`)\n"
        ));
    }
    Ok(lines)
}

/// Copy a file or a directory tree, leaving out plain-text secrets, build
/// output and caches at any depth (`cleanup::is_regenerable`). Links are
/// copied as links, modes kept.
fn copy_filtered(from: &Path, to: &Path) -> Result<()> {
    let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if cleanup::is_regenerable(&name) {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(from).with_context(|| format!("read {}", from.display()))?;
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if meta.file_type().is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)?;
    } else if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_filtered(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(from, to).with_context(|| format!("copy {}", from.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(dir: &Path, cmd: &str) {
        let ok = Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        assert!(ok.status.success(), "{cmd}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    #[test]
    fn archive_saves_what_deleting_would_lose() {
        let root = std::env::temp_dir().join(format!("tenx-cleanup-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let task_dir = root.join("ws/tasks/old-task");
        std::fs::create_dir_all(&task_dir).unwrap();
        // A remote with one commit, and the task's clone of it.
        sh(&root, "git init -q -b main remote && cd remote && git -c user.name=t -c user.email=t@t commit -q --allow-empty -m base");
        // Laid out as tenx does it: a bare clone, the task's worktree of it.
        sh(&root, "git clone -q --bare remote bare.git && git -C bare.git config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*' && git -C bare.git fetch -q");
        sh(&root, "git -C bare.git worktree add -q -b old-task ../ws/tasks/old-task/app origin/main");
        let app = task_dir.join("app");
        // One commit pushed, its remote branch deleted after (a squash merge),
        // then one more only here: the bundle must hold both.
        sh(&app, "echo p > pushed.txt && git add pushed.txt && git -c user.name=t -c user.email=t@t commit -q -m pushed && git push -q origin old-task && git push -q origin :old-task && git fetch -q --prune");
        sh(&app, "echo a > kept.txt && git add kept.txt && git -c user.name=t -c user.email=t@t commit -q -m local");
        sh(&app, "x=\"$(git rev-parse --git-path info/exclude)\" && mkdir -p \"$(dirname \"$x\")\" && printf '.env\\nnode_modules/\\nscratch/\\n' >> \"$x\" && echo SECRET=1 > .env && mkdir scratch && echo s > scratch/s.md && echo K=1 > scratch/.env.prod && mkdir -p node_modules/x && echo y > node_modules/x/i.js");
        sh(&app, "echo b > kept.txt && echo new > untracked.txt && mkdir -p d && echo x > d/deep.txt");
        // A name that isn't UTF-8 (Linux allows it; APFS refuses to make one).
        use std::os::unix::ffi::OsStrExt;
        let latin1 = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
        let has_latin1 = std::fs::write(app.join(latin1), "y").is_ok();
        // A config that would spoil a porcelain `git diff`.
        sh(&app, "git config color.diff always && git config diff.noprefix true");
        std::fs::write(task_dir.join("TASK.md"), "# Old task\n").unwrap();
        std::fs::write(task_dir.join("notes.md"), "mine\n").unwrap();
        std::fs::write(task_dir.join("README.md"), "the task's own readme\n").unwrap();
        std::fs::write(task_dir.join("secrets.yaml"), "k: v\n").unwrap();
        std::fs::create_dir(task_dir.join(".playwright-mcp")).unwrap();

        let entry = Entry {
            ws: Workspace { dir: root.join("ws"), config: crate::workspace::WorkspaceConfig { name: "ws".into(), ..Default::default() } },
            task: Task {
                name: "old-task".into(),
                display_name: "Old task".into(),
                path: task_dir.clone(),
                repos: vec!["app".into()],
                branch: "old-task".into(),
                created_at: SystemTime::now(),
            },
            verdict: Verdict::Archive(String::new()),
            last_active: None,
        };
        let dest = archive_in(&entry, &root.join("archive")).unwrap();
        assert!(dest.starts_with(root.join("archive/ws")));
        assert_eq!(std::fs::read_to_string(dest.join("TASK.md")).unwrap(), "# Old task\n");
        assert_eq!(std::fs::read_to_string(dest.join("files/notes.md")).unwrap(), "mine\n");
        assert!(task_dir.join("notes.md").exists(), "own files are copied: the task keeps them until it is deleted");
        assert!(!dest.join(".playwright-mcp").exists(), "hidden tool state is not archived");
        assert!(!dest.join("app.ignored/.env").exists(), "plain-text secrets are not archived");
        assert!(!dest.join("app.ignored/node_modules").exists(), "build output is not archived");
        assert_eq!(std::fs::read_to_string(dest.join("app.ignored/scratch/s.md")).unwrap(), "s\n");
        assert!(!dest.join("app.ignored/scratch/.env.prod").exists(), "no secret inside a copied folder");
        assert!(!dest.join("files/secrets.yaml").exists(), "no secret among the task's own files");
        let patch = std::fs::read_to_string(dest.join("app.uncommitted.patch")).unwrap();
        assert!(patch.contains("+b"), "{patch}");
        assert_eq!(std::fs::read_to_string(dest.join("app.untracked/untracked.txt")).unwrap(), "new\n");
        assert_eq!(std::fs::read_to_string(dest.join("app.untracked/d/deep.txt")).unwrap(), "x\n");
        if has_latin1 {
            assert_eq!(std::fs::read_to_string(dest.join("app.untracked").join(latin1)).unwrap(), "y");
        }
        assert!(!patch.contains('\x1b') && patch.contains("a/kept.txt"), "{patch}");
        // The patch applies to the branch as committed.
        sh(&root, "git clone -q remote check && cd check && git fetch -q ../archive/ws/*/app.bundle HEAD:t && git checkout -q t && git apply ../archive/ws/old-task-*/app.uncommitted.patch && grep -qx b kept.txt");
        // The local commit comes back out of the bundle, in a clone of the repo.
        sh(&dest, "git clone -q ../../../remote restore && cd restore && git bundle verify -q ../app.bundle && git fetch -q ../app.bundle HEAD:old-task && test \"$(git log --format=%s old-task -2 | tr '\\n' ,)\" = local,pushed,");
        let readme = std::fs::read_to_string(dest.join("ARCHIVE.md")).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("files/README.md")).unwrap(), "the task's own readme\n");
        assert!(readme.contains("app.bundle") && readme.contains("notes.md"), "{readme}");

        // A second archive the same day gets a directory of its own.
        let again = archive_in(&entry, &root.join("archive")).unwrap();
        assert_ne!(again, dest);

        // A failed archive leaves nothing behind.
        std::fs::remove_file(app.join(".git")).unwrap();
        std::fs::write(app.join(".git"), "gitdir: /nonexistent\n").unwrap();
        let before = std::fs::read_dir(root.join("archive/ws")).unwrap().count();
        assert!(archive_in(&entry, &root.join("archive")).is_err());
        assert_eq!(std::fs::read_dir(root.join("archive/ws")).unwrap().count(), before);
        let _ = std::fs::remove_dir_all(&root);
    }
}
