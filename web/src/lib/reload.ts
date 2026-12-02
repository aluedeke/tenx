// When the page reloads itself for a new build of tenx web. Pure.
//
// Every socket's `hello` carries `build`, the id of the page the server
// embeds (`tenx_core::web::build_id`); the server also writes it into the
// HTML it serves (`<meta name="tenx-build">`), which is how the page knows
// its own. (From a server before that, the first `hello`'s stands in.) When a later `hello` — after `tenx web` restarted with a new
// build: a Homebrew upgrade, `make install` — names another, this page is old
// code and should load the new one. Not in the middle of something the reload
// would lose: an open form, a text field with text in it, a recording, a
// reading that plays, or keys typed a moment ago. It waits until none of that
// is true.

/** No key, tap or input for this long before a reload. */
export const QUIET_MS = 3000;

/** The events that count as the user doing something: keys, taps, typing,
 * and scrolling — a reload under a reader's scroll loses their place. */
export const INPUT_EVENTS = ['keydown', 'pointerdown', 'input', 'paste', 'wheel', 'touchmove'] as const;

/** The build the page was served as: its `<meta name="tenx-build">`. */
export function pageBuild(doc: Pick<Document, 'querySelector'>): string | null {
  return doc.querySelector<HTMLMetaElement>('meta[name="tenx-build"]')?.content || null;
}

/** The column modes a reload keeps nothing from: the list, its help, the
 * links box. Every other one is a form or a prompt being typed into. */
const SAFE_MODES = new Set(['list', 'help', 'links']);
// `loading`: no view yet, so nothing is known to be safe.

/** What the page is doing, as far as a reload is concerned. */
export interface PageState {
  /** The socket is open: a reload while the server is out of reach would
   * end on an error page, with no page left to connect again. */
  connected: boolean;
  /** The column's mode (`view.mode.kind`), `loading` before the first view. */
  mode: string;
  /** The secrets form is open. */
  secrets: boolean;
  /** The paste box is open. */
  pasteBox: boolean;
  /** The iOS app shows one of the task's pages over the terminal: what the
   * user does there reaches no event of this page. */
  pageOpen: boolean;
  /** The microphone's state (`idle` when not recording). */
  mic: string;
  /** The speaker's state: a paused reading doesn't hold a reload back, or
   * a pause forgotten would keep the old page for good. */
  speaker: string;
  /** The text of the field that has the focus, when it is one the user
   * types into (not the terminal's own input); `null` otherwise. */
  field: string | null;
}

/** Why a reload has to wait now, or `null` when it may go ahead. */
export function busy(s: PageState): string | null {
  if (!s.connected) return 'not connected';
  if (!SAFE_MODES.has(s.mode)) return `column ${s.mode}`;
  if (s.secrets) return 'secrets form';
  if (s.pasteBox) return 'paste box';
  if (s.pageOpen) return 'page shown';
  if (s.mic !== 'idle') return 'recording';
  if (s.speaker === 'loading' || s.speaker === 'playing') return 'reading aloud';
  if (s.field) return 'typing in a field';
  return null;
}

export type Step = 'stay' | 'wait' | 'reload';

/** The server named a build other than the page's own. A server without a
 * build id (an older one), or a page that doesn't know its own, never does. */
export function differs(loaded: string | null, heard: string | null | undefined): boolean {
  return !!loaded && !!heard && heard !== loaded;
}

/** What to do about the build a `hello` named (`heard`), given the one the
 * page loaded with (`loaded`), why it is busy, and how long since the last
 * input. */
export function step(loaded: string | null, heard: string | null | undefined, why: string | null, sinceInput: number): Step {
  if (!differs(loaded, heard)) return 'stay';
  if (why || sinceInput < QUIET_MS) return 'wait';
  return 'reload';
}

/** The address to reload: the page's own, without `task`, which asked for a
 * task once (a notification's tap) and would jump back to it. */
export function reloadUrl(href: string): string {
  const url = new URL(href);
  url.searchParams.delete('task');
  url.hash = '';
  return url.toString();
}
