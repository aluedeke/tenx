// The wire contract with `tenx web` (docs/web-protocol.md). The view types
// mirror src/tui/column/view.rs field for field; change both together.

import type { ViewPatch } from './lib/viewpatch.ts';

export interface ColumnView {
  tabs: TabView[];
  /** Where the cursor is: the search field (Insert) or the list (Normal). */
  focus: 'search' | 'list';
  filter: string;
  /** The task the terminal area shows (`Column::is_shown`): the session's
   * current window, or a closed task the cursor rests on. */
  current: string | null;
  /** The cursor rests on a task with no open window: show its empty "⏎ open
   * it here" screen in place of the terminal. */
  shown_closed: { id: string; title: string; ws: string; ws_color: string } | null;
  /** The tab the terminal's window shows when it is a tabbed task window:
   * the page draws the tab bar (TaskTabs) and hides tmux's strip, the
   * window's top line. `null` for any other window. Set under
   * `shown_closed` too: the strip stays hidden, the bar goes. */
  window_tab: WindowTab | null;
  /** The task's pages, set exactly when `window_tab` is (lib/pages). */
  pages: PagesView | null;
  items: Item[];
  mode: ModeView;
  footer: Footer;
  /** The column's last message (an error or an outcome), also while a
   * form's footer hides it — a form shows it inside itself. */
  status: string | null;
  /** The running jobs this column started, on any tab: a form's submit
   * follows the one it started (a new `id`). */
  jobs: JobProgress[];
  help: HelpSection[];
  /** The sidebar of the task the terminal area shows (tenx_core::sidebar). */
  sidebar: SidebarView | null;
  /** Schedules an agent added or asked to turn on, waiting for a person's
   * approval (`POST /schedules/answer`), oldest request first. */
  approvals: ApprovalView[];
}

/** A schedule waiting for approval (`ApprovalView` in view.rs). */
export interface ApprovalView {
  /** `<workspace>/<schedule name>`. */
  id: string;
  name: string;
  title: string;
  ws: string;
  ws_color: string;
  /** `cron <spec>` or `every <interval>`. */
  when: string;
  /** Its first run once turned on, local time. */
  next: string | null;
  prompt: string;
  /** The existing task each run goes to; `null`: a new task per run. */
  target: string | null;
  /** A new run's repos; `null`: all of them. */
  repos: string[] | null;
  agent: string;
  /** What each run may do without asking. */
  agent_args: string;
  timeout: string;
  secrets: string[];
  /** The task whose agent asked (a row id and its title). */
  asked_by: { id: string; title: string } | null;
  why: string | null;
  /** On in the file but not what a person approved: an agent turned it on
   * or changed it, or someone edited it by hand. It doesn't run meanwhile;
   * deny pauses it. */
  changed: boolean;
  /** An agent asked; `false`: someone wrote the file on, nobody asked. */
  asked: boolean;
  /** How long ago it asked (or the file changed), e.g. `5m`. */
  age: string;
  /** The schedule file as written: what approving turns on. */
  text: string;
  /** Sent back with the answer: a file changed since is refused. */
  hash: string;
}

/** One of a task's pages (`tenx_core::pages::Page`). */
export interface PageView {
  /** `p1`, `p2`, …: unique within the task. */
  id: string;
  url: string;
  /** Empty until the page loaded once. */
  title: string;
  /** The address it was opened with (`url` follows the page). */
  opened: string;
}

export interface PagesView {
  /** The workspace's cookie store, a UUID. */
  store: string;
  list: PageView[];
  /** How many pages a task keeps. */
  max: number;
}

/** A tabbed task window's tabs, in key order (Alt+1/2/3): `tenx_core::tabs::Tab`. */
export const WINDOW_TABS = ['agent', 'shell', 'nvim'] as const;
export type WindowTab = (typeof WINDOW_TABS)[number];

/** A task's sidebar: its links grouped with their state, its repos' git
 * state, its todos. */
export interface SidebarView {
  id: string;
  title: string;
  ws: string;
  ws_color: string;
  sections: SidebarSection[];
}

export interface SidebarSection {
  title: string;
  /** Beside the title: the todos' `3/5`. */
  count?: string;
  /** How far the todos are, 0–1: a bar under the title. */
  progress?: number;
  entries: SidebarEntry[];
}

export type SidebarTone = 'plain' | 'good' | 'warn' | 'bad' | 'merged' | 'muted';

export interface SidebarEntry {
  icon: string;
  /** The icon's colour; absent: its link kind's. */
  icon_tone?: SidebarTone;
  label: string;
  /** A PR's checks, one per check: drawn as small squares. */
  checks?: SidebarTone[];
  /** The state under the label, each part in its colour. */
  parts?: { text: string; tone: SidebarTone; pill?: boolean }[];
  /** What a click opens. */
  url?: string;
  kind?: LinkView['kind'];
}

export interface JobProgress {
  id: number;
  title: string;
  /** The step running now, e.g. `2/3 api`. */
  counter: string;
  /** 0–1 while the running step reports a percentage. */
  fraction: number | null;
}

export interface TabView {
  label: string;
  active: boolean;
  /** The tab's `[n]`: running jobs on Work, runs that ended unread on Runs; 0 means none. */
  running: number;
}

export interface Chip {
  label: string;
  fg: string;
  bg?: string;
}

export type Item =
  | { kind: 'header'; label: string; count: number | null; color: string }
  | ({ kind: 'task' } & TaskItem)
  | ({ kind: 'sub' } & SubItem)
  | ({ kind: 'repo' } & RepoItem)
  | ({ kind: 'job' } & JobItem)
  | { kind: 'empty'; lines: string[] };

export type TaskStatus = 'working' | 'blocked' | 'signaled' | 'done' | 'idle';

export interface TaskItem {
  /** `<workspace>/<slug>`. */
  id: string;
  ws: string;
  ws_color: string;
  slug: string;
  title: string;
  title_color: string;
  glyph: string;
  glyph_color: string;
  status: TaskStatus;
  selected: boolean;
  current: boolean;
  closed: boolean;
  pending: boolean;
  reason: Chip | null;
  /** Waiting on a permission prompt A/D can answer. */
  answerable: boolean;
  /** Has secrets waiting to be unlocked (u). */
  locked: boolean;
  /** The pending secrets requests, each with the agent's reason. */
  wants: Wanted[];
  /** Schedules its agent asked a person to turn on (`<workspace>/<name>`,
   * oldest first): the row's "review", its menu and `u` open the approval
   * form for the first (`u` unlocks secrets first). `A`/`D` stay the
   * permission prompt's. */
  asks?: string[];
  /** Its agent when it isn't plain Claude: `codex`, `pi`, or `→ <name>` for
   * a Claude session run as a Claude Code agent. */
  agent: string | null;
  age: string | null;
  /** A scheduled run's chip: ◷ and how it ended (the page draws ◷ as its clock icon). */
  run: Chip | null;
  /** Everything it links to, in display order: what `L` lists. */
  links: LinkView[];
  /** Pinned: sweep never closes its window (p toggles). */
  pinned: boolean;
}

/** One link (tenx_core::links): what it opens, its name, its kind. */
export interface LinkView {
  url: string;
  label: string;
  kind: 'PR' | 'artifact' | 'design' | 'linear' | 'slack' | 'obsidian' | 'port' | 'web';
  icon: string;
  color: string;
}

export interface SubItem {
  task: string;
  id: string;
  glyph: string;
  glyph_color: string;
  label: string;
  extras: string[];
  finished: boolean;
  selected: boolean;
}

export interface RepoItem {
  pos: number;
  ws: string;
  name: string;
  cloned: boolean;
  detail: string;
  selected: boolean;
}

export interface JobItem {
  pos: number;
  title: string;
  state: 'running' | 'done' | 'failed';
  counter: string | null;
  steps: StepItem[];
  fraction: number | null;
  transfer: string | null;
  outcome: string | null;
  selected: boolean;
}

export interface StepItem {
  label: string;
  state: 'pending' | 'running' | 'done' | 'failed';
  note: string;
}

export interface Check {
  name: string;
  checked: boolean;
}

export interface Pick {
  name: string;
  checked: boolean;
  present: boolean;
}

export type ModeView =
  | { kind: 'list' }
  | { kind: 'command'; buffer: string }
  | {
      kind: 'create';
      workspace: string;
      workspace_index: number;
      workspaces: number;
      /** Every workspace, in picker order (`pick` `workspace` indexes it). */
      workspace_options: { name: string; color: string }[];
      /** `default` first, then each agent (`pick` `agent` indexes it). */
      agent_options: string[];
      agent_index: number;
      name: string;
      /** The agent's first message; with no `name`, Claude titles the task. */
      prompt: string;
      /** The quick task (^⇧n): only `prompt` is shown. */
      quick: boolean;
      repos: Check[];
      agent: string;
      agent_inherits: boolean;
      /** What `default` resolves to for the chosen workspace. */
      agent_default: string;
      /** The Claude Code agents the session can run as (`claude --agent`):
       * the workspace's `.claude/agents/` and `~/.claude/agents/`. `pick`
       * `claude_agent` takes 0 for none, else 1 + an index into this. */
      claude_agent_options: { name: string; description: string; scope: 'workspace' | 'user' }[];
      /** 0 = none, else 1 + the index into `claude_agent_options`. */
      claude_agent_index: number;
      /** Whether the chosen agent is Claude; the Claude agent is unused otherwise. */
      claude_agent_applies: boolean;
      /** The task's directory and branch name, from `name` (server-side
       * slugify); empty until the name makes one, and while Claude is to
       * name it. */
      slug: string;
      focus: 'workspace' | 'name' | 'prompt' | 'repo' | 'agent' | 'claude_agent';
      focus_repo: number | null;
    }
  | { kind: 'add_repo'; workspace: string; url: string; name: string; focus: 'url' | 'name' }
  | {
      kind: 'new_workspace';
      path: string;
      name: string;
      repo_url: string;
      skills: boolean;
      focus: 'path' | 'name' | 'repo_url' | 'skills';
    }
  | { kind: 'edit_repos'; task: string; picks: Pick[]; focus: number; confirm: boolean }
  | { kind: 'confirm'; title: string }
  | { kind: 'rename'; buffer: string }
  /** Rejecting every pending secrets request of a task (`D`, `:reject`). */
  | { kind: 'reject'; task: string; id: string; names: Wanted[]; note: string }
  | { kind: 'help'; scroll: number }
  /** `L`: a task's links, `selected` under the cursor. */
  | { kind: 'links'; task: string; title: string; links: LinkView[]; selected: number };

export interface HelpSection {
  section: string;
  /** (keys, action) pairs. */
  keys: [string, string][];
}

export interface Footer {
  kind: 'hint' | 'command' | 'confirm' | 'message' | 'error';
  tag: 'INSERT' | 'NORMAL' | null;
  text: string;
  hint: string | null;
  warn: string | null;
}

// ── Messages ────────────────────────────────────────────────────────────────

export type ServerMessage =
  /** `build`: the id of the page the server embeds (lib/reload); missing
   * from servers before it. */
  | { type: 'hello'; session: string; host: string; version: string; build?: string }
  /** `ack`: the highest input `seq` this view reflects (0: none). */
  | { type: 'view'; ack?: number; view: ColumnView }
  /** What changed since the last view or patch (lib/viewpatch); only to a
   * socket opened with `?patch=1`. */
  | ({ type: 'patch'; ack: number } & ViewPatch)
  | { type: 'layout'; column_cols: number; narrow: boolean }
  | { type: 'request'; request: 'focus_terminal' | 'focus_column' | 'hide' | 'quit' | 'sidebar' }
  /** A link the column picked that the page didn't handle itself. */
  | { type: 'link'; action: 'open' | 'copy'; url: string; label: string }
  /** The column asked to unlock a task's secrets (`u`): the page opens its form. */
  | { type: 'unlock'; task: string }
  /** The column asked to review a schedule an agent asked for (`u` on its
   * task's row): the page opens its approval form. */
  | { type: 'review'; id: string }
  /** Show this task (a row id), as a notification's tap does: the voice
   * assistant switched to the task it talks about (`tenx_focus_task`). */
  | { type: 'show_task'; task: string }
  | { type: 'error'; message: string };

export interface KeyMessage {
  type: 'key';
  key: string;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
}

export type Click =
  | { kind: 'tab'; index: number }
  | { kind: 'search' }
  | { kind: 'task'; id: string; sub?: string }
  | { kind: 'item'; pos: number }
  /** A form's field, by its place in ⇥ order. */
  | { kind: 'field'; index: number };

/** An action-bar button: a list key, pressed with the list in focus
 * (view.rs `Action`). */
export type Action =
  | 'open'
  | 'approve'
  | 'deny'
  | 'rename'
  | 'edit_repos'
  | 'close'
  /** Pin or unpin the row: sweep never closes a pinned task's window. */
  | 'pin'
  | 'delete'
  | 'unlock'
  | 'transcript'
  | 'next'
  | 'new'
  | 'links'
  /** The quick task: a prompt, then a session in adhoc (^⇧n). */
  | 'quick'
  | 'add_repo'
  | 'new_workspace'
  | 'help'
  /** Reject every pending secrets request of the row. */
  | 'reject';

/** Inputs that change the column carry an increasing `seq`, which views
 * acknowledge (`ack`) — what lets the page predict their effect
 * (lib/predict). */
export type ClientMessage =
  | (KeyMessage & { seq?: number })
  | ({ type: 'click'; seq?: number } & Click)
  | { type: 'action'; name: Action; seq?: number }
  | ({ type: 'form'; seq?: number } & FormOp)
  | { type: 'resize'; cols: number; rows: number; width?: number; height?: number }
  | { type: 'viewport'; cols: number }
  | { type: 'focus'; column: boolean }
  | { type: 'visible' }
  | { type: 'paste' }
  /** Show this tab of the tabbed task window in front (TaskTabs). */
  | { type: 'tab'; tab: WindowTab }
  | { type: 'page'; task: string; op: 'open'; url: string }
  | { type: 'page'; task: string; op: 'close'; id: string }
  | { type: 'page'; task: string; op: 'navigated'; id: string; url: string; title: string }
  /** A diagnostic line for the server's log (never content). */
  | { type: 'log'; message: string };

/** An edit from a web form (view.rs `FormOp`), applied to the open form. */
export type FormOp =
  /** A text field's whole value: `name`, `url`, `path`, `repo_url`, `title`. */
  | { op: 'set'; field: string; value: string }
  /** A checkbox, set (not toggled): `repo` by index, or `skills`. */
  | { op: 'check'; field: string; index?: number; on: boolean }
  /** A picker on the create form: `workspace` or `agent`, by index. */
  | { op: 'pick'; field: 'workspace' | 'agent' | 'claude_agent'; index: number }
  | { op: 'submit' }
  | { op: 'cancel' };

/** A pending secrets request: the name, and why the agent asked (`need
 * --why`; empty when it gave no reason). */
export interface Wanted {
  name: string;
  why: string;
}
