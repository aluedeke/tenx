pub mod agentlog;
pub mod agentnotify;
pub mod agentview;
pub mod cleanup;
pub mod doctor;
pub mod hooks;
pub mod adhoc;
pub mod drive;
pub mod init;
pub mod linear;
pub mod notify;
pub mod prwatch;
pub mod repo;
pub mod restart;
pub mod schedule;
pub mod secrets;
pub mod service;
pub mod session_event;
pub mod standup;
pub mod watch;
pub mod task;
pub mod tmuxrestart;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "tenx", about = "Workspace & task manager", version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Initialize a workspace: the current directory, or a new one inside it
    Init {
        /// Create the workspace in a new subdirectory with this name (default:
        /// the current directory, named after it)
        name: Option<String>,
    },
    /// Manage repos in the active workspace
    Repo {
        #[command(subcommand)]
        command: RepoCommands,
    },
    /// Manage tasks in the active workspace
    Task {
        #[command(subcommand)]
        command: TaskCommands,
    },
    /// Ask an agent a question in a session of its own
    ///
    /// Creates a session in the adhoc workspace (no repos; it can read
    /// every registered workspace) titled after the question, with the
    /// question as its first message, and prints its slug. `--ws-dir` asks in
    /// a workspace instead, as a task without worktrees.
    Ask {
        /// The question; several words are joined with spaces
        #[arg(required = true, num_args = 1..)]
        prompt: Vec<String>,
        /// Coding agent (`claude`, `codex`, `pi`); default as for any task
        #[arg(long)]
        agent: Option<String>,
        /// Ask in this workspace (directory or registered name)
        #[arg(long)]
        ws_dir: Option<String>,
        /// Open the window without switching to it
        #[arg(long)]
        no_focus: bool,
    },
    /// Notify you on your devices: the Mac, every browser that turned
    /// notifications on in tenx web, and the tenx iOS app
    ///
    /// For an agent, when you asked it to tell you something. Run inside a
    /// task, the notification names the task and a tap opens it. When you
    /// are at the Mac looking at that task, only the Mac shows it.
    Notify {
        /// What to say (with --when-done: default the agent's last reply)
        message: Option<String>,
        /// The title (default: the task's title)
        #[arg(long)]
        title: Option<String>,
        /// Send it when the agent's turn is over, not now
        #[arg(long)]
        when_done: bool,
        /// Take back a --when-done
        #[arg(long, conflicts_with_all = ["message", "title", "when_done"])]
        cancel: bool,
    },
    /// Watch tasks and notify when one starts waiting on you
    ///
    /// Started automatically when tenx opens the session and runs until the
    /// tmux server exits. Also pushes each task's status into the tmux status
    /// bar and opens a log pane for background agents.
    Watch,
    /// Serve the task column and the session to a browser
    ///
    /// The column as a web page beside a terminal attached to the tenx
    /// session — each browser tab switches tasks on its own, with the same
    /// keys as the terminal client. Prints the address to open, with the
    /// token that logs the browser in. Runs in the foreground.
    Web {
        #[command(subcommand)]
        command: Option<WebCommand>,
        /// Address to listen on. Anything but loopback serves a shell on this
        /// machine over plain HTTP — prefer `tailscale serve` in front
        #[arg(long, default_value = "127.0.0.1")]
        listen: String,
        #[arg(long, default_value_t = 7070)]
        port: u16,
        /// Open the page in the default browser
        #[arg(long)]
        open: bool,
        /// Replace the login token, logging out every browser
        #[arg(long)]
        rotate_token: bool,
        /// Also accept the page from this origin (`next dev`), e.g.
        /// http://localhost:3000 — repeatable
        #[arg(long = "dev-origin", value_name = "URL")]
        dev_origin: Vec<String>,
        /// Gone (the page proxy of 0.46/0.47): accepted and ignored, so a
        /// service installed with it still starts.
        #[arg(long, hide = true)]
        proxy_port: Option<u16>,
    },
    /// Generate a daily standup from recent activity and task files
    Standup {
        /// Collect activity since this ISO timestamp (default: last standup, or start of yesterday)
        #[arg(long)]
        since: Option<String>,
    },
    /// Wait for news on a pull request: reviews, comments, failed checks
    Pr {
        #[command(subcommand)]
        command: PrCommands,
    },
    /// Run a long-lived process for this task: a dev server, `tilt up`, a
    /// watch build
    ///
    /// `tenx service -- <command>` runs the command until it exits or is
    /// stopped. Start it with the agent's background shell: the turn still
    /// ends (a service is not work the agent waits for), the task's sidebar
    /// lists it with its ports, and closing the task's window or deleting the
    /// task stops it. Exits with the command's status.
    #[command(args_conflicts_with_subcommands = true)]
    Service {
        #[command(subcommand)]
        command: Option<ServiceCommands>,
        /// The name the sidebar shows (default: the program's name)
        #[arg(long)]
        name: Option<String>,
        /// The command: one shell command line, or a program and its arguments
        #[arg(last = true)]
        run: Vec<String>,
    },
    /// The Linear API key that shows each issue's status in the sidebar
    Linear {
        #[command(subcommand)]
        command: LinearCommands,
    },
    /// Manage Claude Code hooks for the active workspace
    Hooks {
        #[command(subcommand)]
        command: HooksCommands,
    },
    /// Set up and inspect coding-agent integrations (Claude Code, Codex, pi)
    Agent {
        #[command(subcommand)]
        command: AgentCommands,
    },
    /// Manage tenx's own tmux server
    Tmux {
        #[command(subcommand)]
        command: TmuxCommands,
    },
    /// Report agent integration health: binaries, versions, hooks, tmux
    /// options, and whether each workspace's installed skills are current
    Doctor {
        /// Replace installed skill files you edited with tenx's current
        /// version, keeping your copy beside each as <file>.orig
        #[arg(long)]
        reset_skills: bool,
    },
    /// Scheduled tasks: run a prompt in a workspace on a timetable
    ///
    /// A schedule is `<workspace>/schedules/<name>.toml`. When it is due, the
    /// watcher starts a run — a fresh task of its own (kept off the Tasks
    /// list, shown on the column's Runs tab) or a message to an existing
    /// task. Runs stop after their timeout (default 1h). The timer runs while
    /// the tenx tmux server does.
    Schedule {
        #[command(subcommand)]
        command: ScheduleCommands,
    },
    /// Manage per-task encrypted secrets (age + sops)
    ///
    /// Commands are named and behave like their `sops` equivalents:
    /// `encrypt`, `set`, `decrypt`, plus `fulfill` (do whatever is pending),
    /// `cancel` (withdraw a request) and `status`. `decrypt` and `set` are
    /// agent-safe: without a real terminal each can only enqueue its own
    /// kind of request (release a bundle, or supply a value) and then wait
    /// for a human to act on it — never touching key material or a secret
    /// value. Decrypted values are written to files, never to stdout.
    Secrets {
        #[command(subcommand)]
        command: SecretsCommands,
    },
    /// Plumbing for tmux hooks and debugging — not part of the user-facing CLI.
    #[command(hide = true)]
    Internal {
        #[command(subcommand)]
        command: InternalCommands,
    },
}

#[derive(Subcommand)]
pub enum InternalCommands {
    /// One pass of the watcher's scheduler (`cli::schedule::Ticker`), then
    /// wait for the runs it started to be set up — for debugging and tests.
    ScheduleTick,
    /// Print the tmux config tenx generates for its server (what
    /// `~/.config/tenx/tmux.conf` will contain on the next session creation).
    TmuxConf,
    /// Print listening ports per open task window as JSON — what `tenx watch`
    /// caches into each task's `.tenx-live.json`.
    Ports,
    /// Apply a coding agent's hook/extension event to tenx's session registry.
    /// Reads the hook JSON payload on stdin; prints nothing; always exits 0.
    /// Invoked by the agents' own hooks, not by users.
    SessionEvent {
        /// Which agent's payload this is (`claude`, `codex`, `pi`).
        #[arg(long)]
        agent: String,
        /// The agent's pid, when the caller knows it (the pi extension does).
        /// Omitted by hooks, which climb from their parent instead.
        #[arg(long)]
        pid: Option<u32>,
    },
    /// Follow a background agent's transcript in a pane; exits when the agent
    /// does. Opened by `tenx watch` when a `--bg` session appears under a task.
    AgentLog {
        /// The agent's working directory (its `cwd` in Claude Code's registry).
        cwd: String,
        /// The agent's pid — the pane closes when it's gone.
        pid: u32,
        /// The agent's session id: follow exactly that session's transcript
        /// rather than whichever in the directory was written last.
        #[arg(long)]
        session: Option<String>,
        /// Which agent's transcript format to follow (`claude`, `codex`, `pi`).
        #[arg(long, default_value = "claude")]
        agent: String,
        /// Follow exactly this transcript file (a subagent's), instead of
        /// finding the session's under `cwd`.
        #[arg(long)]
        transcript: Option<String>,
        /// Header line to show instead of the directory name.
        #[arg(long)]
        title: Option<String>,
        /// Run as an interactive viewer: close on q/Esc, stay open when the
        /// process exits.
        #[arg(long)]
        viewer: bool,
    },
    /// Respawn one agent's pane from a `tenx agent restart` plan (JSON) and
    /// follow it up. Run through `tmux run-shell` for the agent that asked
    /// for the restart, whose own pane the respawn ends.
    RespawnAgent {
        plan: String,
    },
    /// Show a tab of a tabbed task window (`tenx_core::tabs`) — what
    /// Alt+1/2/3 and a click on the tab strip run.
    Tab {
        /// `agent`, `shell`, `nvim`, or its number.
        tab: String,
        /// The task window (`@12`).
        #[arg(long)]
        window: String,
    },
    /// A shell or nvim tab's program ended: show the agent again. The tab's
    /// own command runs it last.
    TabEnded {
        pane: String,
    },
    /// Stop the tmux server and rebuild it from a `tenx tmux restart`
    /// snapshot (a JSON file). Runs detached, since it kills the server the
    /// restart was asked from.
    TmuxRebuild {
        snapshot: String,
    },
    /// Open a Claude Code subagent in Claude's own agent view, in its
    /// session's pane (what ⏎ on a subagent line in the column does).
    OpenAgent {
        /// The pid of the Claude Code session that spawned it.
        pid: u32,
        /// What its row in Claude's agent panel shows (its description);
        /// omitted, the session's main view.
        label: Option<String>,
        /// Its type, to find its row once Claude shows a live summary there.
        #[arg(long = "type")]
        agent_type: Option<String>,
        /// Its place (0-based) among the session's running subagents of that
        /// type, in launch order...
        #[arg(long)]
        nth: Option<usize>,
        /// ...and how many there are.
        #[arg(long)]
        peers: Option<usize>,
    },
}

#[derive(Subcommand)]
pub enum SecretsCommands {
    /// Resolve an existing age identity ($SOPS_AGE_KEY_FILE, ~/.config/sops/age,
    /// ~/.config/age) or generate a new passphrase-protected one
    Init,
    /// Encrypt a file as the sealed secrets bundle for a task
    ///
    /// Equivalent to `sops --encrypt`, and named after it.
    Encrypt {
        /// Exact task slug
        task: String,
        /// File to encrypt (typically a .env)
        file: String,
    },
    /// Ask for secrets for the current task (task resolved from cwd)
    ///
    /// The one command an agent needs. Each name is routed by looking at
    /// what's sealed (key names are readable without the passphrase):
    /// already released → nothing to do; sealed in the task's bundle, the
    /// workspace bundle or an adopted sops file (looked for in that order)
    /// → a release request; nowhere → a request for a human to type a
    /// value. A workspace value is released into this task only once a
    /// human grants it here. From an agent's shell tool (no terminal) it
    /// then waits for a human to answer; from a real terminal it answers
    /// straight away. Exit codes: 0 granted, 3 still pending (re-run to keep
    /// waiting), 4 denied, 5 withdrawn.
    Need {
        /// Names to ask for — dotenv keys (STRIPE_KEY), or a fragment of an
        /// adopted sops file's name (staging)
        #[arg(required = true)]
        names: Vec<String>,
        /// Why you need them — shown to the human who answers
        #[arg(long)]
        why: Option<String>,
        /// Ask for new values the human copies: whoever answers is told to
        /// copy each one and takes it from the clipboard (Ctrl-V, or the
        /// web form's button) instead of typing. Asks for a new value even
        /// for a name sealed in the task's bundle; refused for one in a
        /// repo's own sops file.
        #[arg(long)]
        clipboard: bool,
        /// Enqueue and return immediately instead of waiting (no-terminal path only)
        #[arg(long)]
        no_wait: bool,
        /// How long to wait for a human before giving up — "<N><unit>", e.g.
        /// "90s", "30m". The request stays queued on timeout; re-running
        /// resumes waiting. Default: 100s, under a shell tool's usual kill
        /// limit.
        #[arg(long, conflicts_with = "no_wait")]
        timeout: Option<String>,
    },
    /// Set one secret in the current task's sealed bundle, or the workspace's (task resolved from cwd)
    ///
    /// Literally `sops set`: edits the existing document in place. From a
    /// real terminal it prompts for the value (masked), then the
    /// passphrase, and seals it — releasing it too if someone had asked for
    /// it. From an agent's shell tool it can only ask a human to supply a
    /// value (use `need` unless you mean to replace one that exists). The
    /// value is never a CLI argument or read from stdin. At the value
    /// prompt, Ctrl-V takes the clipboard's text.
    Set {
        /// Secret name (becomes its key in the decrypted .secrets.env)
        name: String,
        /// Where to keep the value: `task` (this task's bundle, gone with
        /// the task) or `workspace` (the workspace bundle, which every task
        /// of the workspace can ask for with `need`; each still needs a
        /// human to grant it). A name the task's bundle already holds stays
        /// there.
        #[arg(long, default_value = "task", value_parser = ["task", "workspace"])]
        scope: String,
        /// Take the value from the clipboard instead of a prompt; from an
        /// agent, ask for it as `need --clipboard` does
        #[arg(long)]
        clipboard: bool,
        /// Enqueue and return immediately instead of waiting (no-terminal path only)
        #[arg(long)]
        no_wait: bool,
        /// How long to wait for a human before giving up — "<N><unit>", e.g.
        /// "90s", "9m". The request stays queued on timeout; re-running
        /// resumes waiting. Default: 100s, under a shell tool's usual kill
        /// limit.
        #[arg(long, conflicts_with = "no_wait")]
        timeout: Option<String>,
    },
    /// Release the current task's secrets (task resolved from cwd)
    ///
    /// From a real terminal: prompts for the passphrase and releases NAME,
    /// else whatever is pending release, else everything sealed — the
    /// task's bundle into tasks/<slug>/.secrets.env, adopted sops files to
    /// their plaintext sibling (stored outside the worktree, symlinked in).
    /// From an agent's shell tool it's the older spelling of `need NAME`.
    /// Never prints a decrypted value to stdout.
    Decrypt {
        /// Secret name — a key of the bundle, or a fragment of an adopted
        /// sops file's name ("staging"). Required when no real terminal is
        /// reachable.
        name: Option<String>,
        /// Enqueue and return immediately instead of waiting (no-terminal path only)
        #[arg(long)]
        no_wait: bool,
        /// How long to wait for a human before giving up — "<N><unit>", e.g.
        /// "90s", "9m". The request stays queued on timeout; re-running
        /// resumes waiting. Default: 100s, under a shell tool's usual kill
        /// limit.
        #[arg(long, conflicts_with = "no_wait")]
        timeout: Option<String>,
    },
    /// Answer everything pending for the current task in one sitting (task resolved from cwd)
    ///
    /// Lists each request with the agent's reason, asks once whether to
    /// grant all, deny all or pick, reads a value for each granted value
    /// request and asks where to keep it (this task, or the workspace bundle
    /// later tasks can ask for), then takes the passphrase once to seal the
    /// new values and release every granted name. What `u` in the column
    /// runs. Needs a real terminal.
    Fulfill {
        /// Wait for Enter before exiting, so the outcome can be read — for
        /// the column's unlock popup, which closes when this exits
        #[arg(long, hide = true)]
        hold: bool,
    },
    /// Refuse pending requests for the current task (task resolved from cwd)
    ///
    /// The waiting agent is told, with your note. `fulfill` asks the same
    /// question interactively.
    Deny {
        /// Names to refuse
        #[arg(required = true)]
        names: Vec<String>,
        /// Why — shown to the agent that asked
        #[arg(long)]
        note: Option<String>,
    },
    /// Withdraw a pending request for the current task (task resolved from cwd)
    ///
    /// Removes the name from whichever queue holds it (release or value)
    /// and nothing else — never touches the identity, a bundle or a
    /// plaintext, so it is safe from an agent's Bash tool too. A `decrypt`
    /// or `set` still waiting on that name exits reporting the withdrawal.
    Cancel {
        /// Name to withdraw (required unless --all)
        #[arg(required_unless_present = "all")]
        name: Option<String>,
        /// Withdraw every pending request for the task, both queues
        #[arg(long, conflicts_with = "name")]
        all: bool,
    },
    /// Show sealed/unlocked/pending state across all tasks (metadata only —
    /// never secret values)
    Status,
}

#[derive(Subcommand)]
pub enum LinearCommands {
    /// Save a Linear personal API key (read without echo, or from stdin)
    Login,
    /// Remove the saved key
    Logout,
    /// Show whether a key is saved and whom it signs in as
    Status,
}

#[derive(Subcommand)]
pub enum PrCommands {
    /// Block until the PR has news, print it and exit
    ///
    /// News is any review or comment, from a person or a bot, and any check
    /// that finished failing — newer than `--since`, or than the last
    /// `--since` given for this PR, or everything already there. Comments containing `<!-- tenx:agent -->` (an
    /// agent's own replies) are skipped. The output ends with the `next:`
    /// command that continues from here. Exits 0 with news, 10 when the PR
    /// was merged, 11 when it was closed, 3 on timeout.
    Wait {
        /// PR URL or number (default: the PR of the current branch, or of
        /// the one repo in the current task that has one)
        pr: Option<String>,
        /// Only news after this GitHub timestamp, as the last wait printed it.
        /// Saved per PR: a wait without it resumes from the last one given
        #[arg(long)]
        since: Option<String>,
        /// Time between checks: "30s", "2m"
        #[arg(long, default_value = "60s")]
        interval: String,
        /// Give up after this long: "10m", "2h". The default fits a 30-minute
        /// limit on background commands (Claude Code's)
        #[arg(long, default_value = "25m")]
        timeout: String,
    },
    /// List the PR waits running now, and the task each runs in
    List {
        /// One JSON array, for scripts
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum ServiceCommands {
    /// List the services running now, and the task each runs in
    List {
        /// One JSON array, for scripts
        #[arg(long)]
        json: bool,
    },
    /// Stop a service of the current task (by name or pid; the only one when
    /// none is named)
    Stop {
        which: Option<String>,
        /// Every service of the current task — outside a task, every service
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
pub enum HooksCommands {
    /// Remove tenx's Claude Code hooks (tenx no longer installs any — task
    /// state is read live from Claude Code's session registry)
    Install,
}

#[derive(Subcommand)]
pub enum TmuxCommands {
    /// Load this tenx's tmux config into the running server, without a
    /// restart: every window, pane and program keeps running
    ///
    /// Also restarts the background watcher, so it runs this tenx. A few
    /// settings apply only to what starts afterwards: the terminal type and
    /// scrollback size to new panes, terminal features to the next attach.
    Reload,
    /// Stop tenx's tmux server and build it again as it was, for what a
    /// reload can't reach (a new tmux, a setting read only at server start)
    ///
    /// Waits until no task is working or waiting on a prompt (`--now` skips
    /// that). Every window comes back in order with its layout; agents resume
    /// their conversation; programs the layout started (nvim on TASK.md) run
    /// again; shells start fresh in the same folder. Programs you started in
    /// a shell are stopped and listed — start them again yourself. A running
    /// `tenx` reattaches by itself. Exits 3 if `--timeout` passes first.
    Restart {
        /// Don't wait for busy tasks; tell interrupted agents to continue
        #[arg(long)]
        now: bool,
        /// Give up waiting for busy tasks after this long: "10m", "1h"
        #[arg(long, default_value = restart::DEFAULT_TIMEOUT)]
        timeout: String,
        /// Print what would be rebuilt without restarting
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum AgentCommands {
    /// Install (or, with --check, report) the integration that feeds tenx's
    /// session registry for an agent. Claude Code: merges hooks into
    /// `~/.claude/settings.json` (no trust step). Codex/pi: coming in later phases.
    Setup {
        /// Agent to set up: `claude`, `codex`, or `pi`.
        kind: String,
        /// Only report whether the integration is installed; change nothing.
        #[arg(long)]
        check: bool,
    },
    /// Restart the agent in every open task window (after an agent update or a
    /// config change), keeping each window, its panes and its conversation
    ///
    /// Each agent is restarted as soon as its task is quiet: a running turn or
    /// an open permission prompt is waited out. The conversation is resumed
    /// by its session id. A task that was done keeps its age; an agent cut
    /// off mid-turn is told to continue. Closed tasks are left alone — they
    /// start the new version when opened. Exits 3 if `--timeout` passes with
    /// tasks still busy.
    Restart {
        /// Only these tasks (slug or title); default: every open task
        tasks: Vec<String>,
        /// Don't wait: restart busy agents too and tell them to continue
        #[arg(long)]
        now: bool,
        /// Give up waiting for busy tasks after this long: "10m", "1h"
        #[arg(long, default_value = restart::DEFAULT_TIMEOUT)]
        timeout: String,
        /// Print what would be restarted, and when, without restarting
        #[arg(long)]
        dry_run: bool,
    },
    /// List the Claude Code agents a task can run as (`--claude-agent`):
    /// the workspace's `.claude/agents/` and `~/.claude/agents/`
    List {
        /// Print JSON: `[{name, description, scope}]`
        #[arg(long)]
        json: bool,
        /// The workspace (directory or registered name) instead of cwd's
        #[arg(long)]
        ws_dir: Option<String>,
    },
}

#[derive(clap::Args)]
pub struct ScheduleAdd {
    /// Its name: lowercase letters, digits and dashes (the file's name)
    pub name: String,
    /// When, as cron: minute hour day-of-month month weekday, local
    /// time — e.g. "0 6 * * 1-5" — or @hourly/@daily/@weekly/@monthly
    #[arg(long, conflicts_with = "every", required_unless_present = "every")]
    pub cron: Option<String>,
    /// When, as an interval from now: "30m", "4h", "1d"
    #[arg(long)]
    pub every: Option<String>,
    /// What the agent is asked. {date}, {last_run} and {last_run_pr} are
    /// filled in
    #[arg(long)]
    pub prompt: String,
    /// Shown on the Runs tab and in each run's title (default: the name)
    #[arg(long)]
    pub title: Option<String>,
    /// Send the prompt to this existing task instead of starting a new one
    #[arg(long)]
    pub task: Option<String>,
    /// Comma-separated repos for each new run (default: all)
    #[arg(long, value_delimiter = ',', conflicts_with = "task")]
    pub repos: Option<Vec<String>>,
    /// Coding agent (`claude`, `codex`, `pi`); default as for any task
    #[arg(long)]
    pub agent: Option<String>,
    /// Extra agent arguments, as shell words — what an unattended run may
    /// do without asking, e.g. "--permission-mode acceptEdits"
    #[arg(long, allow_hyphen_values = true, value_name = "ARGS")]
    pub agent_args: Option<String>,
    /// Stop a run after this long, waiting on you included ("45m"; "0" = never; default 1h)
    #[arg(long)]
    pub timeout: Option<String>,
    /// How old a missed slot may be and still run once (default 12h)
    #[arg(long)]
    pub catch_up: Option<String>,
    /// A secret the run needs (repeatable); with --task only. The run is
    /// skipped when it isn't released in that task
    #[arg(long = "secret", requires = "task")]
    pub secrets: Vec<String>,
    /// Finished runs to keep (default 3); older ones with nothing to lose are deleted
    #[arg(long)]
    pub keep: Option<usize>,
    /// Failed or timed-out runs to keep (default 5)
    #[arg(long)]
    pub keep_failed: Option<usize>,
    /// Overwrite a schedule of the same name
    #[arg(long)]
    pub replace: bool,
    /// From an agent: what the schedule is for, shown to the person asked
    /// to approve it
    #[arg(long)]
    pub why: Option<String>,
    /// Add it to this workspace (directory or registered name)
    #[arg(long)]
    pub ws_dir: Option<String>,
}

#[derive(Subcommand)]
pub enum ScheduleCommands {
    /// Add a schedule to the workspace (paused when an agent adds it)
    Add(Box<ScheduleAdd>),
    /// List every schedule: when, next run, last outcome
    List {
        #[arg(long)]
        json: bool,
    },
    /// List runs, newest first; with a name, its history too
    Runs {
        /// `name` or `workspace/name`
        name: Option<String>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Start a run now, whatever the timetable says (from an agent: only a
    /// schedule a person turned on)
    Run {
        name: String,
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Stop starting runs of a schedule (or all of them)
    Pause {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        name: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Start running a paused schedule again. From an agent it asks a person
    /// to approve it instead (in tenx web and the tenx app)
    Resume {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        name: Option<String>,
        #[arg(long)]
        all: bool,
        /// From an agent: why it should run, shown to the person asked
        #[arg(long)]
        why: Option<String>,
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Delete a schedule (its runs and history stay)
    Rm {
        name: String,
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Inside a run: there is nothing for a person to look at
    Quiet,
    /// Make a run a normal task: listed under Tasks, no longer the schedule's
    Promote {
        /// The run's task (default: the one around the current directory)
        task: Option<String>,
        #[arg(long)]
        ws_dir: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum RepoCommands {
    /// Add a repo to the workspace (bare clone)
    Add {
        /// Git URL to clone
        url: String,
        /// Override the repo name (default: inferred from URL)
        #[arg(long)]
        name: Option<String>,
        /// Resolve the workspace from this directory instead of cwd (for
        /// scripts and front ends that don't run inside the workspace).
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// List repos in the workspace
    List,
    /// Fetch latest from origin for one or all repos
    Fetch {
        /// Repo name to fetch (default: all)
        name: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum TaskCommands {
    /// Create a new task
    New {
        /// Task name — the display title; its slug is the directory and
        /// window name, and the branch name (or its `{slug}`, with a
        /// `branch` pattern in config.toml)
        name: String,
        /// Comma-separated repo names to include (default: all workspace repos)
        #[arg(long, value_delimiter = ',')]
        repos: Option<Vec<String>>,
        /// Fill a `## Links` row, as "Label: value" — e.g. `--link "Linear:
        /// https://linear.app/…"`. Repeatable. Default rows (Linear Project,
        /// Linear Milestone, Linear, PR) are filled in place; other labels
        /// are appended.
        #[arg(long = "link")]
        links: Vec<String>,
        /// Create worktrees but don't open a window in the tenx session
        #[arg(long)]
        no_open: bool,
        /// Open the window without switching to it — what an agent creating
        /// tasks for others should pass, so your screen stays put
        #[arg(long)]
        no_focus: bool,
        /// A task without worktrees: the agent runs in the task directory and
        /// may read the whole workspace
        #[arg(long, conflicts_with = "repos")]
        no_repos: bool,
        /// Create it in the adhoc workspace (no repos; for questions and
        /// for orchestrating other workspaces' tasks)
        #[arg(long, alias = "detached", conflicts_with_all = ["repos", "ws_dir"])]
        adhoc: bool,
        /// What the task's agent should do: its first message, which it
        /// starts working on when the window opens, and TASK.md's
        /// `## Description`. `--description` is the same option.
        #[arg(long, alias = "description")]
        prompt: Option<String>,
        /// Coding agent for this task (`claude`, `codex`, `pi`); default is the
        /// workspace's `agent`. Writes the task's `.tenx-agent`.
        #[arg(long)]
        agent: Option<String>,
        /// Extra arguments for the agent, as shell words, added at every
        /// start (open, restart). Writes the task's `.tenx-agent-args`.
        /// E.g. --agent-args "--dangerously-load-development-channels server:mattermost"
        #[arg(long, allow_hyphen_values = true, value_name = "ARGS")]
        agent_args: Option<String>,
        /// Run the Claude session as this Claude Code agent
        /// (`claude --agent <name>`): you talk to it directly. A file in
        /// `~/.claude/agents/` or the workspace's `.claude/agents/`;
        /// `tenx agent list` shows them. Writes `.tenx-claude-agent`.
        #[arg(long, value_name = "NAME")]
        claude_agent: Option<String>,
        /// Let tenx confirm Claude Code's "Loading development channels"
        /// warning at every start of this task's agent.
        #[arg(long)]
        confirm_dev_channels: bool,
        /// Create the task in this workspace directory instead of cwd.
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Rename a task's display title (the `# ` heading in TASK.md)
    Rename {
        /// Exact task slug
        name: String,
        /// New display title
        title: String,
        /// Resolve the task in this workspace directory instead of cwd.
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Open a task's window in the tenx session (or switch to it if already open)
    Open {
        name: String,
        /// Resolve the task in this workspace directory instead of cwd. `name`
        /// is treated as an exact slug (not slugified).
        #[arg(long)]
        ws_dir: Option<String>,
        /// Open (or reopen) the window without switching to it — no attached
        /// terminal or tenx web tab moves; for scripts and agents
        #[arg(long)]
        no_focus: bool,
    },
    /// List the workspace's tasks
    List {
        /// Every task across every registered workspace, with the workspaces
        /// and their repos, as JSON sorted by activity — for scripts and
        /// other front ends.
        #[arg(long)]
        json: bool,
    },
    /// Send a message to a task's agent, as if typed into its pane
    ///
    /// Opens the task's window first if it's closed. Refuses while the agent
    /// sits on a dialog (a permission prompt, a question) unless `--force`.
    /// Returns once the agent has started the turn — follow with `task wait`.
    Send {
        /// Exact task slug
        name: String,
        /// The message; several words are joined with spaces; `-` reads stdin
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// Paste even though the agent is waiting on a dialog
        #[arg(long)]
        force: bool,
        /// The task's workspace (directory or registered name) instead of cwd's
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Wait until a task's agent has finished its turn
    ///
    /// Exits 0 when the turn is over, 2 when the agent stopped on something
    /// that needs an answer (the reason is printed), 3 on timeout.
    Wait {
        /// Exact task slug
        name: String,
        /// Give up after this long: "90s", "10m", "2h"
        #[arg(long, default_value = "10m")]
        timeout: String,
        /// The task's workspace (directory or registered name) instead of cwd's
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Print what a task's agent said since the last prompt
    Output {
        /// Exact task slug
        name: String,
        /// The prompt, the replies and the task's status as JSON
        #[arg(long)]
        json: bool,
        /// The task's workspace (directory or registered name) instead of cwd's
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Add repos (worktrees on the task's branch) to an existing task
    AddRepo {
        /// Exact task slug
        name: String,
        /// Repo names to add (must already be in the workspace)
        #[arg(required = true)]
        repos: Vec<String>,
        /// Resolve the task in this workspace directory instead of cwd.
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Detach repos from a task, removing their worktree and task branch
    RmRepo {
        /// Exact task slug
        name: String,
        /// Repo names to detach
        #[arg(required = true)]
        repos: Vec<String>,
        /// Discard uncommitted changes in the worktree (git refuses otherwise)
        #[arg(long)]
        force: bool,
        /// Resolve the task in this workspace directory instead of cwd.
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Reconcile a task's repos to exactly this set (adds and detaches).
    /// The column's repo checklist applies its changes through this.
    SetRepos {
        /// Exact task slug
        name: String,
        /// The complete set of repos the task should end up with
        #[arg(required = true)]
        repos: Vec<String>,
        /// Discard uncommitted changes in worktrees being detached
        #[arg(long)]
        force: bool,
        /// Resolve the task in this workspace directory instead of cwd.
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Delete a task and its worktrees
    Rm {
        name: String,
        /// Skip confirmation prompt
        #[arg(long)]
        force: bool,
        /// Resolve the task in this workspace directory instead of cwd. `name`
        /// is treated as an exact slug.
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Show or set a task's coding agent and how it starts (`.tenx-agent`,
    /// `.tenx-agent-args`, `.tenx-confirm-dev-channels`). Changes apply at the
    /// agent's next start: reopen the task or run `tenx agent restart`.
    Agent {
        /// Exact task slug
        name: String,
        /// New agent (`claude`, `codex`, `pi`); omit to show the current one,
        /// or pass `default` to clear the override and use the workspace default.
        kind: Option<String>,
        /// Extra arguments for the agent, as shell words, added at every start.
        /// E.g. --args "--dangerously-load-development-channels server:mattermost"
        #[arg(long, allow_hyphen_values = true, value_name = "ARGS", conflicts_with = "clear_args")]
        args: Option<String>,
        /// Remove the task's extra arguments.
        #[arg(long)]
        clear_args: bool,
        /// Run the Claude session as this Claude Code agent (`--agent`).
        #[arg(long, value_name = "NAME", conflicts_with = "clear_claude_agent")]
        claude_agent: Option<String>,
        /// Run the Claude session as plain Claude again.
        #[arg(long)]
        clear_claude_agent: bool,
        /// Let tenx confirm Claude Code's "Loading development channels"
        /// warning at every start of this task's agent.
        #[arg(long, conflicts_with = "no_confirm_dev_channels")]
        confirm_dev_channels: bool,
        /// Stop confirming that warning for this task.
        #[arg(long)]
        no_confirm_dev_channels: bool,
        /// Resolve the task in this workspace directory instead of cwd.
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Exempt a task from `sweep` — its window is never auto-closed for being idle.
    Pin {
        name: String,
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Undo `pin`.
    Unpin {
        name: String,
        #[arg(long)]
        ws_dir: Option<String>,
    },
    /// Delete finished tasks across every workspace — only those whose work is
    /// saved elsewhere
    ///
    /// A task is deleted only when nothing in it would be lost: every repo's
    /// worktree is clean and its commits are merged (a merged PR), pushed, or
    /// none; no open PR; no files of its own beside the repos; not pinned, not
    /// open in a window, no agent at work, and untouched for `--min-idle`.
    /// Tasks that are not in use but fail one of these are listed as "need a
    /// look" with the reason — unless untouched for `--archive-after`: then
    /// what it would lose is archived first. Asks before deleting; scheduled
    /// runs are left to their schedule.
    Cleanup {
        /// Delete only as many tasks as it takes to get down to N in total,
        /// the longest idle first.
        #[arg(long, value_name = "N")]
        keep: Option<usize>,
        /// How long a task must have been untouched (agent transcript,
        /// TASK.md, last commit). "<N><unit>", e.g. "3d", "14d". Default: 7d.
        #[arg(long)]
        min_idle: Option<String>,
        /// Tasks untouched this long are deleted even when they hold
        /// uncommitted changes, local-only commits or files of their own —
        /// after those are saved to ~/.local/share/tenx/archive. An open PR,
        /// merge conflicts or a broken worktree still need a person.
        /// Default: 30d.
        #[arg(long, conflicts_with = "no_archive")]
        archive_after: Option<String>,
        /// Never archive: such tasks are listed as needing a look.
        #[arg(long)]
        no_archive: bool,
        /// Only go through the tasks that need a look, one at a time: archive
        /// and delete, or skip. The picked ones are deleted in the background
        /// while the questions go on.
        #[arg(long, conflicts_with_all = ["dry_run", "yes", "keep"])]
        review: bool,
        /// Print what would be deleted, delete nothing.
        #[arg(long)]
        dry_run: bool,
        /// Delete without asking.
        #[arg(long, short)]
        yes: bool,
        /// Also list the tasks kept because they are in use.
        #[arg(long, short)]
        verbose: bool,
    },
    /// Close idle task windows across every workspace, freeing the claude process each holds
    ///
    /// Never touches a task waiting on a
    /// prompt or mid-turn, the current window, or a pinned task, and never
    /// deletes anything: `task open` (or the column) picks a swept task's
    /// conversation back up exactly where it left off.
    Sweep {
        /// How long a finished ("done, waiting on you") task sits unanswered
        /// before its window is swept. "<N><unit>", e.g. "30m", "4h", "2d".
        /// Default: 8h.
        #[arg(long)]
        after: Option<String>,
        /// How long a genuinely idle task (no live agent session at all) must
        /// have been quiet before its window is swept. The grace exists
        /// because "idle" is also what a misread looks like. Same format as
        /// `--after`. Default: 15m.
        #[arg(long)]
        idle_after: Option<String>,
        /// Report what would be closed without closing anything.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum WebCommand {
    /// Run `tenx web` at login and keep it running (a LaunchAgent on macOS,
    /// a systemd user unit on Linux)
    Service {
        #[command(subcommand)]
        action: WebServiceAction,
    },
    /// Put Apple's push key (`AuthKey_<id>.p8`) in place, so the tenx iOS
    /// app gets notifications
    ///
    /// Made once in the Apple Developer account (Keys → Apple Push
    /// Notifications service). tenx keeps a copy (600) in ~/.config/tenx.
    ApnsKey {
        /// The `.p8` file Apple's download gave you
        file: std::path::PathBuf,
        /// The key's id (default: from the file name, AuthKey_<id>.p8)
        #[arg(long)]
        key_id: Option<String>,
        /// The Apple Developer team that made the key
        #[arg(long, default_value = tenx_core::apns::DEFAULT_TEAM)]
        team_id: String,
        /// The app's bundle id
        #[arg(long, default_value = tenx_core::apns::DEFAULT_TOPIC)]
        topic: String,
    },
    /// Print the bearer token for `/mcp`, the MCP endpoint (tenx's tasks as
    /// tools, for an agent on another machine behind a gateway)
    McpToken {
        /// Replace it; a running `tenx web` needs a restart to use the new one
        #[arg(long)]
        rotate: bool,
    },
}

#[derive(Subcommand)]
pub enum WebServiceAction {
    /// Install (or replace) the service and start it now
    Install {
        /// Address to listen on (see `tenx web --listen`)
        #[arg(long, default_value = "127.0.0.1")]
        listen: String,
        #[arg(long, default_value_t = 7070)]
        port: u16,
        /// Also accept the page from this origin — repeatable
        #[arg(long = "dev-origin", value_name = "URL")]
        dev_origin: Vec<String>,
        /// Gone, as on `tenx web`: accepted and ignored.
        #[arg(long, hide = true)]
        proxy_port: Option<u16>,
    },
    /// Restart it, e.g. onto a new binary after an upgrade (no-op when not installed)
    Restart,
    /// Stop the service and remove it
    Uninstall,
    /// Whether it is installed and running
    Status,
}
