'use client';

// The page: the column beside the terminal, and the focus model the TUI
// client (src/tui/client.rs) has — ^w cycles terminal → column → hidden →
// column; every other key goes to whichever side has the keyboard. The
// column's own keys are the server's business: they go over as `key`
// messages and come back as a new view.

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Column } from './Column';
import { ResizeEdge } from './ResizeEdge';
import { Header, MoreMenu, type MicState, type SpeakerState } from './Header';
import { LinksMenu } from './LinksMenu';
import { ATTACH_INPUT, KeyBar } from './KeyBar';
import { PasteBox } from './PasteBox';
import { SecretsForm } from './SecretsForm';
import { ScheduleApproval } from './ScheduleApproval';
import { Sidebar } from './Sidebar';
import { TaskTabs } from './TaskTabs';
import { PagePane } from './PagePane';
import { Terminal, type TerminalHandle } from './Terminal';
import { Connection, type Status } from '@/lib/connection';
import { TERMINAL_BYTES, ctrlChar, tapTakesKeys, isFocusCycle, isIPad, isMac, isMicToggle, isModifierOnly, isSpeakerToggle, isNewTaskAlias, isNewTask, keyMessage, takesImagePaste, enterWhileDictating } from '@/lib/keys';
import { inIosApp, keepsShortcutRoom, keyBarShown, layout } from '@/lib/viewport';
import { bell } from '@/lib/bell';
import { asTyped, upload } from '@/lib/paste';
import { choose, htmlText, images, pasteOf } from '@/lib/clipboard';
import { ClipSync } from '@/lib/clipsync';
import { EmptyClipboard, OtherKind, copyFromMac, copyImageFromMac, fetchMacImage, peekMac, sendImageToMac, sendToMac, toPng, type MacKind } from '@/lib/macclip';
import { HARDWARE_KEYBOARD_EVENT, OPEN_TASK_EVENT, nativeApp, nativeLinkMenu, nativeOpenApp, nativePageClose, nativePagesSupported, nativeTakeTap, nativeClipboard, nativeHardwareKeyboard, nativePeek, nativeWrite } from '@/lib/native';
import { applyEdit, keptEdit, textEdit } from '@/lib/textdiff';
import * as push from '@/lib/push';
import { Dictation, type LiveText, sttUnsupported } from '@/lib/stt';
import { Reading, type ReadingState } from '@/lib/speak';
import { predict, unacked, type Pending } from '@/lib/predict';
import { applyPatch } from '@/lib/viewpatch';
import { describe, failure as failed, pageState, trackShown } from '@/lib/clipdiag';
import { OBSIDIAN_URL, copyText, linkHref, linkKey, openExternal, routeLinks } from '@/lib/links';
import { isPage, pageKey } from '@/lib/pages';
import * as reload from '@/lib/reload';
import { palette } from '@/palette';
import {
  DRAWER_MARGIN,
  SIDEBAR_PX,
  columnDrag,
  columnMaxCols,
  columnPx as columnWidthPx,
  dragTo,
  parseColumnCols,
  parseWidth,
  sidebarFits,
  type Drag,
} from '@/lib/sidebarfit';
import type { Action, ClientMessage, Click, ColumnView, FormOp, Item, KeyMessage, LinkView, ServerMessage } from '@/protocol';

type Focus = 'column' | 'terminal';

/** Under this many cells the column is an overlay (tmux SMALL_CLIENT_COLS),
 * until the server says otherwise in `layout`. */
const NARROW_COLS = 100;

const FONT_KEY = 'tenx-terminal-font';
/** The task this device last had in front of it, to come back to. */
const LAST_TASK_KEY = 'tenx-last-task';
/** Whether the sidebar is wanted beside the terminal on a wide page. */
const SIDEBAR_KEY = 'tenx-sidebar';
/** The sidebar's dragged width in px; none: the default. */
const SIDEBAR_WIDTH_KEY = 'tenx-sidebar-width';
/** The task list's dragged width in columns; none: the server's. */
const COLUMN_COLS_KEY = 'tenx-column-cols';
/** Narrower than this, the task list is a sheet over the terminal; the
 * sidebar's own rule is lib/sidebarfit. */
const COLUMN_ROOM = '(min-width: 1000px)';

function lastTask(): string | null {
  try {
    return localStorage.getItem(LAST_TASK_KEY);
  } catch {
    return null;
  }
}

function measureCell(fontSize: number): number {
  const probe = document.createElement('span');
  probe.style.cssText = `position:absolute;visibility:hidden;white-space:pre;font:${fontSize}px "JetBrains Mono", ui-monospace, Menlo, monospace`;
  probe.textContent = 'M'.repeat(100);
  document.body.appendChild(probe);
  const w = probe.getBoundingClientRect().width / 100;
  probe.remove();
  return w || fontSize * 0.6;
}

/** A link held in the terminal as the links menu lists one: the address
 * without its scheme as the name, icon and colour as tenx_core::links gives
 * its kind. */
function heldLinkView(url: string): LinkView {
  const obsidian = OBSIDIAN_URL.test(url);
  return {
    url,
    label: url.replace(/^[a-z]+:\/\//i, ''),
    kind: obsidian ? 'obsidian' : 'web',
    icon: obsidian ? '✎' : '↗',
    color: obsidian ? palette.ACCENT : palette.MUTED,
  };
}

export function App() {
  const [view, setView] = useState<ColumnView | null>(null);
  const [status, setStatus] = useState<Status>('connecting');
  const [failures, setFailures] = useState(0);
  const [host, setHost] = useState('');
  // The server's width for the task list (`layout`), and the one dragged in
  // this browser, which wins while it fits in half the page.
  const [serverCols, setColumnCols] = useState(36);
  const [ownCols, setOwnCols] = useState<number | null>(null);
  const [columnLive, setColumnLive] = useState<Drag | null>(null);
  const [narrow, setNarrow] = useState(false);
  const [visible, setVisible] = useState(true);
  // The sidebar: wanted beside the terminal on a wide page (remembered), or
  // opened over it as a sheet where there is no room.
  const [sidebarWide, setSidebarWide] = useState(true);
  const [sidebarSheet, setSidebarSheet] = useState(false);
  const [sidebarPx, setSidebarPx] = useState<number | null>(null);
  const [roomy, setRoomy] = useState(true);
  const [pageWidth, setPageWidth] = useState(1280);
  const [focus, setFocus] = useState<Focus>('column');
  const [touch, setTouch] = useState(false);
  const [ctrlSticky, setCtrlSticky] = useState(false);
  const [cell, setCell] = useState(7.8);
  const columnCols = ownCols === null ? serverCols : Math.min(ownCols, columnMaxCols(pageWidth, cell));
  /** The on-screen keyboard is up: the key bar sits on it, not above the
   * home indicator's inset. */
  const [kbOpen, setKbOpen] = useState(false);
  /** An iPad: room for the key bar all the time, and often a hardware
   * keyboard (or the floating one), which never shows as a keyboard here. */
  const [ipad, setIpad] = useState(false);
  /** The iOS app says a hardware keyboard is attached (a page can't tell). */
  const [hardwareKeyboard, setHardwareKeyboard] = useState(false);
  /** A paste on its way up, or why it failed. */
  const [pasting, setPasting] = useState<string | null>(null);
  /** The paste key's text field, open when the clipboard couldn't be read:
   * why it opened. */
  const [pasteBox, setPasteBox] = useState<string | null>(null);
  /** The task whose secrets form owns the column (the column's `u`). */
  const [secretsTask, setSecretsTask] = useState<string | null>(null);
  /** The schedule whose approval form owns the column: from a notification
   * (`?approve=`) or the header's clock button. */
  const [approveId, setApproveId] = useState<string | null>(null);
  /** What a copied link says, for a moment. */
  const [linkNote, setLinkNote] = useState<string | null>(null);
  /** A link a finger is held on in the terminal, and where: copy or open it. */
  const [heldLink, setHeldLink] = useState<{ link: LinkView; x: number; y: number } | null>(null);
  /** The notice is a button that brings the keyboard back (after 📎). */
  const [pastingTap, setPastingTap] = useState(false);
  const [pushState, setPushState] = useState<push.PushState>('unsupported');
  const [mic, setMic] = useState<MicState>('idle');
  const [micSeconds, setMicSeconds] = useState(0);
  const [speaker, setSpeaker] = useState<SpeakerState>('idle');
  const reading = useRef<Reading | null>(null);
  const recording = useRef<Dictation | null>(null);
  /** What live dictation has typed into the terminal so far, and how much
   * of it is the user's now (they typed after it): never erased. */
  const liveTyped = useRef('');
  const liveKeep = useRef(0);
  /** Enter was pressed while dictating: sent once the final text is typed. */
  const enterAfterDictation = useRef(false);
  /** Dictation into a form's prompt field instead of the terminal (a new
   * task or quick task was open when it started), and the field's text as
   * dictation last left it: an unfocused field may still show an older
   * echo from the server. */
  const liveField = useRef<HTMLTextAreaElement | null>(null);
  const liveValue = useRef('');
  /** A task to open once the column has rows: from `?task=` (a notification
   * opened the page) or the service worker (it focused this page). */
  const wantTask = useRef<string | null>(null);
  /** The wanted task came from a secrets notification: answer it (unlock)
   * rather than just switch to it. */
  const wantUnlock = useRef(false);
  /** The approval form's schedule, for `openWanted` (a ref: it runs from the
   * connection's handler). Set at once on opening, before React renders. */
  const approveOpen = useRef<string | null>(null);
  /** The last task to go back to once a new session sends its first view. */
  const restoreTask = useRef<string | null>(null);
  const lastView = useRef<ColumnView | null>(null);
  /** The view as drawn, with the selection a click predicts before the
   * server's view confirms it: what a key acts on. */
  const shownView = useRef<ColumnView | null>(null);

  const conn = useRef<Connection | null>(null);
  /** Off-screen: focusing it is what raises a phone's keyboard for the column. */
  const kbd = useRef<HTMLInputElement>(null);
  /** Where the keys go on a touch device when nothing else has the focus:
   * not a text field, so focusing it never raises the on-screen keyboard. */
  const keySink = useRef<HTMLDivElement>(null);
  const term = useRef<TerminalHandle>(null);
  const mac = useRef(false);
  const [fontPref, setFontPref] = useState<{ size?: number; weight?: number }>({});
  // 12 px everywhere; Light on a desktop screen, where it comes closest to a
  // native terminal's thin strokes, regular on touch screens, where the DOM
  // renderer draws it and Light gets too faint to read.
  const fontSize = fontPref.size ?? 12;
  const fontWeight = fontPref.weight ?? (touch ? 400 : 300);
  /** The size for code that runs outside a render (layout messages). */
  const fontRef = useRef(fontSize);
  fontRef.current = fontSize;

  // When the page last came back to the screen, for the clipboard keys' log.
  useEffect(trackShown, []);

  // The column is drawn in the terminal's font, as in the TUI, where both
  // share one grid: same size, same weight for plain text (bold stays bold).
  useEffect(() => {
    const root = document.documentElement.style;
    root.setProperty('--ui-size', `${fontSize}px`);
    root.setProperty('--ui-weight', String(fontWeight));
  }, [fontSize, fontWeight]);

  // The terminal's font, overridable per device from the address bar —
  // `?font=12&weight=300` — and remembered (`?font=&weight=` forgets it).
  useEffect(() => {
    const q = new URLSearchParams(location.search);
    let pref: { size?: number; weight?: number } = {};
    try {
      pref = JSON.parse(localStorage.getItem(FONT_KEY) ?? '{}');
    } catch {
      // None stored, or storage blocked.
    }
    const num = (v: string | null, lo: number, hi: number) => {
      const n = Number(v);
      return v && Number.isFinite(n) && n >= lo && n <= hi ? n : undefined;
    };
    if (q.has('font')) pref.size = num(q.get('font'), 8, 32);
    if (q.has('weight')) pref.weight = num(q.get('weight'), 300, 600);
    if (q.has('font') || q.has('weight')) {
      try {
        localStorage.setItem(FONT_KEY, JSON.stringify(pref));
      } catch {
        // Applies to this visit only.
      }
    }
    setFontPref(pref);
  }, []);

  // Latest state for the listeners registered once.
  // The task list covers the terminal (a sheet from the left) where there is
  // no room beside it: a phone (the server's `narrow`), or narrower than
  // COLUMN_ROOM. Picking a task then puts it away.
  const overlay = narrow || !roomy;
  // `mode`, `secrets`, `pasteBox` and `status`: what a reload waits for (lib/reload).
  const latest = {
    focus,
    visible,
    narrow,
    overlay,
    ctrlSticky,
    touch,
    kbOpen,
    mic,
    speaker,
    current: view?.current ?? '',
    mode: view?.mode.kind ?? 'list',
    secrets: secretsTask !== null,
    pasteBox: pasteBox !== null,
    status,
  };
  const state = useRef(latest);
  state.current = latest;

  // A new build of tenx web (lib/reload): the page's own build is the one
  // its HTML names (else, from an older server, the first `hello`'s); a
  // `hello` naming another waits until the page is quiet, then reloads it.
  const loadedBuild = useRef<string | null>(null);
  const [heardBuild, setHeardBuild] = useState<string | null>(null);
  const lastInput = useRef(0);
  // A view from this socket has come: until then the one shown is the old
  // server's, and what the new one will show is not known.
  const viewSinceHello = useRef(false);
  // Set further down, where the shown page is known.
  const pageOpen = useRef(false);
  useEffect(() => {
    const touched = () => {
      lastInput.current = Date.now();
    };
    const opts = { capture: true, passive: true };
    for (const ev of reload.INPUT_EVENTS) window.addEventListener(ev, touched, opts);
    return () => {
      for (const ev of reload.INPUT_EVENTS) window.removeEventListener(ev, touched, opts);
    };
  }, []);
  useEffect(() => {
    if (!reload.differs(loadedBuild.current, heardBuild)) return;
    const check = () => {
      const { mode, secrets, pasteBox, mic, speaker, status } = state.current;
      const why = reload.busy({
        connected: status === 'open',
        secrets,
        pasteBox,
        mic,
        speaker,
        mode: viewSinceHello.current ? mode : 'loading',
        pageOpen: pageOpen.current,
        field: typedField(),
      });
      const since = Date.now() - Math.max(lastInput.current, conn.current?.lastUserInput ?? 0);
      if (reload.step(loadedBuild.current, heardBuild, why, since) !== 'reload') return;
      conn.current?.send({ type: 'log', message: `reload: build ${loadedBuild.current} → ${heardBuild}` });
      window.location.replace(reload.reloadUrl(window.location.href));
    };
    check();
    const timer = setInterval(check, 1000);
    return () => clearInterval(timer);
  }, [heardBuild]);

  // Inputs that change the column are numbered and kept until a view
  // acknowledges them, so the column can be drawn with their effect before
  // the round trip ends (lib/predict).
  const seq = useRef(0);
  const [pending, setPending] = useState<Pending[]>([]);
  const [ack, setAck] = useState(0);
  const send = useCallback((msg: ClientMessage) => {
    if (msg.type === 'key' || msg.type === 'click' || msg.type === 'action' || msg.type === 'form') {
      const numbered = { ...msg, seq: ++seq.current } as ClientMessage;
      // Dropped while disconnected: nothing to predict.
      if (!conn.current?.send(numbered)) return;
      setPending((p) => [...p, { seq: seq.current, msg: numbered }]);
      return;
    }
    conn.current?.send(msg);
  }, []);
  /** A schedule's approval form, in the column's place. */
  const openApprovalForm = useCallback((id: string) => {
    approveOpen.current = id;
    setSecretsTask(null);
    setApproveId(id);
    setVisible(true);
    setFocus('column');
  }, []);
  const sendKey = useCallback(
    (k: Omit<KeyMessage, 'type'>) => {
      // `u` reviews what a row asks for: its secrets (the column's unlock),
      // else a schedule its agent asked to turn on — the form, so the
      // schedule is read before it is turned on.
      const v = shownView.current ?? lastView.current;
      if (!k.ctrl && !k.alt && k.key === 'u' && v?.mode.kind === 'list') {
        const row = v.items.find((i): i is Extract<Item, { kind: 'task' }> => i.kind === 'task' && i.selected);
        if (row?.asks?.length && !row.locked) {
          openApprovalForm(row.asks[0]);
          return;
        }
      }
      send({ type: 'key', ...k });
    },
    [send, openApprovalForm],
  );

  const columnHasKeys = focus === 'column' && visible;

  const sendViewport = useCallback(() => {
    const cellW = measureCell(fontRef.current);
    setCell(cellW);
    const cols = Math.floor(window.innerWidth / cellW);
    send({ type: 'viewport', cols });
    return cols;
  }, [send]);

  // ── The connection ──────────────────────────────────────────────────────
  useEffect(() => {
    mac.current = isMac();
    const coarse = window.matchMedia('(pointer: coarse)');
    setTouch(coarse.matches);
    setIpad(isIPad(navigator.platform, navigator.maxTouchPoints));
    const onCoarse = () => setTouch(coarse.matches);
    coarse.addEventListener('change', onCoarse);

    // Before the server's first `layout`: guess from the width, and start a
    // narrow page on the terminal, as the TUI does.
    const cols = Math.floor(window.innerWidth / measureCell(fontRef.current));
    if (cols < NARROW_COLS) setNarrow(true);
    if (cols < NARROW_COLS || !window.matchMedia(COLUMN_ROOM).matches) {
      setVisible(false);
      setFocus('terminal');
    }

    const c = new Connection({
      status(s, n) {
        setStatus(s);
        setFailures(n);
      },
      output(bytes) {
        term.current?.write(bytes);
      },
      message(msg: ServerMessage) {
        switch (msg.type) {
          case 'hello': {
            setHost(msg.host);
            loadedBuild.current ??= reload.pageBuild(document) ?? msg.build ?? null;
            setHeardBuild(msg.build ?? null);
            viewSinceHello.current = false;
            // A new socket numbers its inputs from 1, and what was waiting
            // for the old one's acknowledgement is gone with it.
            seq.current = 0;
            opened.current = 0;
            setPending([]);
            setAck(0);
            // A new attach redraws the whole screen.
            term.current?.reset();
            const size = term.current?.size();
            if (size) c.send({ type: 'resize', ...size });
            c.send({ type: 'viewport', cols: Math.floor(window.innerWidth / measureCell(fontRef.current)) });
            const { focus, visible } = state.current;
            c.send({ type: 'focus', column: focus === 'column' && visible });
            // A new session starts on the Mac's current window; this device
            // goes back to the task it last had (unless a notification or a
            // link asked for another).
            if (!c.resumed && !wantTask.current) restoreTask.current = lastTask();
            break;
          }
          case 'view':
          case 'patch': {
            viewSinceHello.current = true;
            // A patch applies to the last view this socket sent, which came
            // before it on the same socket (the first one is always whole).
            const next = msg.type === 'view' ? msg.view : lastView.current && applyPatch(lastView.current, msg);
            if (!next) break;
            // A server without `ack` predicts nothing: every input counts as
            // acknowledged.
            const acked = msg.ack ?? Number.MAX_SAFE_INTEGER;
            setAck(acked);
            setPending((p) => unacked(p, acked));
            if (next !== lastView.current) {
              setView(next);
              lastView.current = next;
              openWanted(next);
              restoreLast(next);
            }
            break;
          }
          case 'layout':
            setColumnCols(msg.column_cols);
            setNarrow((was) => {
              if (msg.narrow && !was) {
                setVisible(false);
                setFocus('terminal');
              }
              return msg.narrow;
            });
            break;
          case 'request':
            if (msg.request === 'focus_terminal') {
              setFocus('terminal');
              if (state.current.overlay) setVisible(false);
            } else if (msg.request === 'sidebar') {
              toggleSidebarRef.current();
            } else if (msg.request === 'focus_column') {
              // The server's way to hand the keyboard back to the column.
              setVisible(true);
              setFocus('column');
            } else {
              // `hide`, and `quit` — the tab stays; closing it is how you quit.
              setVisible(false);
              setFocus('terminal');
            }
            break;
          case 'review':
            openApprovalForm(msg.id);
            break;
          case 'unlock':
            // The column's `u`: the page's own form, in the column's place.
            setApproveId(null);
            approveOpen.current = null;
            setSecretsTask(msg.task);
            setVisible(true);
            setFocus('column');
            break;
          case 'show_task':
            // The voice assistant's `tenx_focus_task`: open it as a
            // notification's tap does, once the rows have it.
            wantTask.current = msg.task;
            wantUnlock.current = false;
            restoreTask.current = null;
            if (lastView.current) openWanted(lastView.current);
            break;
          case 'link':
            // A link the column picked that the key handler didn't take
            // (`linkKey`): the browser may well block a window this late.
            if (msg.action === 'open') openExternal(msg.url);
            else void copyText(msg.url).then((ok) => setLinkNote(ok ? `copied ${msg.label}` : 'the browser refused the clipboard'));
            break;
          case 'error':
            console.warn('tenx web:', msg.message);
            break;
        }
      },
    });
    conn.current = c;
    c.start();
    return () => {
      c.stop();
      coarse.removeEventListener('change', onCoarse);
    };
  }, []);

  // ── Tell the server where the keyboard is; put xterm's focus with it ────
  useEffect(() => {
    send({ type: 'focus', column: columnHasKeys });
    if (columnHasKeys) {
      term.current?.blur();
      // So the column's keys keep arriving (iPadOS ignores this outside a
      // tap; the tap handler below catches up then).
      if (tapTakesKeys(state.current.touch, document.activeElement, document.body)) keySink.current?.focus({ preventScroll: true });
    } else {
      kbd.current?.blur();
      term.current?.focus();
    }
  }, [columnHasKeys, send]);

  // ── A hardware keyboard on iPadOS ───────────────────────────────────────
  // Its keys reach the page only once a tap focused something. The page
  // opens with nothing focused (a focus() from code is ignored), so until
  // the terminal was tapped no shortcut worked. Any tap now gives the page
  // the keyboard: the terminal or a form field takes it as before (they
  // run after this, and win); otherwise the sink, which raises no keyboard.
  // ^w and the column's keys then work; typing to the agent still wants a
  // tap on the terminal.
  useEffect(() => {
    const onTap = () => {
      if (tapTakesKeys(state.current.touch, document.activeElement, document.body)) keySink.current?.focus({ preventScroll: true });
    };
    // `touchend`, not `pointerup`: moving the focus inside a row's pointerup
    // re-renders it mid-swipe. `click` too: the tap's mousedown, which comes
    // after its touchend, takes the focus back off an element that can't
    // hold it. iPadOS lets either focus.
    window.addEventListener('touchend', onTap, true);
    window.addEventListener('click', onTap, true);
    return () => {
      window.removeEventListener('touchend', onTap, true);
      window.removeEventListener('click', onTap, true);
    };
  }, []);

  // ── Notifications, the badge, and opening a task from one ─────────────
  // `openWanted` runs from the connection's handler, registered once: it
  // reads only refs and the connection.
  const openWanted = (v: ColumnView) => {
    const id = wantTask.current;
    if (!id || !v.items.some((i) => i.kind === 'task' && i.id === id)) return;
    wantTask.current = null;
    const unlock = wantUnlock.current;
    wantUnlock.current = false;
    conn.current?.send({ type: 'click', kind: 'task', id });
    // A schedule's approval form is open (the notification named the task
    // that asked): the task is selected beside it, never opened over it.
    if (approveOpen.current) return;
    conn.current?.send({ type: 'action', name: unlock ? 'unlock' : 'open' });
    // An unlock answers with the secrets form, which owns the column.
    if (unlock) return;
    setFocus('terminal');
    if (state.current.overlay) setVisible(false);
  };

  // Coming back to the last task: only one whose window is open — switching
  // to it is harmless, while opening a closed one would start its agent.
  const restoreLast = (v: ColumnView) => {
    const id = restoreTask.current;
    if (!id) return;
    restoreTask.current = null;
    const task = v.items.find((i) => i.kind === 'task' && i.id === id);
    if (!task || task.kind !== 'task' || task.closed || v.current === id) return;
    conn.current?.send({ type: 'click', kind: 'task', id });
    conn.current?.send({ type: 'action', name: 'open' });
    setFocus('terminal');
    if (state.current.overlay) setVisible(false);
  };

  // Remember the task in front of this device.
  const currentTask = view?.current ?? null;
  useEffect(() => {
    if (!currentTask) return;
    try {
      localStorage.setItem(LAST_TASK_KEY, currentTask);
    } catch {
      // Storage blocked: nothing to come back to.
    }
  }, [currentTask]);

  useEffect(() => {
    const url = new URL(location.href);
    const task = url.searchParams.get('task');
    // A schedule's approval: its form, in the column's place.
    const openApproval = openApprovalForm;
    const approve = url.searchParams.get('approve');
    if (approve) {
      openApproval(approve);
      url.searchParams.delete('approve');
      history.replaceState(null, '', url.pathname + (url.search || '') + url.hash);
    }
    if (task) {
      wantTask.current = task;
      wantUnlock.current = url.searchParams.get('unlock') === '1';
      url.searchParams.delete('task');
      url.searchParams.delete('unlock');
      history.replaceState(null, '', url.pathname + (url.search || '') + url.hash);
    }
    push.register().then(() => push.state()).then(setPushState);
    const onMessage = (ev: MessageEvent) => {
      if (ev.data?.type === 'open-approval' && typeof ev.data.approve === 'string') openApproval(ev.data.approve);
      if (ev.data?.type === 'open-task' && typeof ev.data.task === 'string') {
        wantTask.current = ev.data.task;
        wantUnlock.current = ev.data.unlock === true;
        if (lastView.current) openWanted(lastView.current);
      }
    };
    // The iOS app's notifications: the app fires the tapped one's address,
    // or keeps it for the page when the tap launched the app.
    const openAddress = (address: string | null) => {
      if (!address) return;
      const url = new URL(address, window.location.origin);
      const task = url.searchParams.get('task');
      const approve = url.searchParams.get('approve');
      if (approve) openApproval(approve);
      if (task) onMessage(new MessageEvent('message', { data: { type: 'open-task', task, unlock: url.searchParams.get('unlock') === '1' } }));
    };
    const onAppTap = (e: Event) => openAddress(String((e as CustomEvent<string>).detail ?? '/'));
    nativeTakeTap().then(openAddress, () => {});
    navigator.serviceWorker?.addEventListener('message', onMessage);
    window.addEventListener(OPEN_TASK_EVENT, onAppTap);
    return () => {
      navigator.serviceWorker?.removeEventListener('message', onMessage);
      window.removeEventListener(OPEN_TASK_EVENT, onAppTap);
    };
  }, []);

  const needsYou = view?.items.filter((i) => i.kind === 'task' && (i.status === 'blocked' || i.status === 'signaled')).length ?? 0;
  useEffect(() => push.badge(needsYou), [needsYou]);

  // ── The sidebar ─────────────────────────────────────────────────────────
  const setWide = useCallback((on: boolean) => {
    setSidebarWide(on);
    try {
      localStorage.setItem(SIDEBAR_KEY, on ? '1' : '0');
    } catch {
      // Storage blocked: it is shown again next time.
    }
  }, []);
  useEffect(() => {
    try {
      if (localStorage.getItem(SIDEBAR_KEY) === '0') setSidebarWide(false);
      setSidebarPx(parseWidth(localStorage.getItem(SIDEBAR_WIDTH_KEY)));
      setOwnCols(parseColumnCols(localStorage.getItem(COLUMN_COLS_KEY)));
    } catch {
      // Storage blocked: shown.
    }
    const room = window.matchMedia(COLUMN_ROOM);
    const onRoom = () => {
      setRoomy(room.matches);
      setPageWidth(window.innerWidth);
    };
    onRoom();
    room.addEventListener('change', onRoom);
    window.addEventListener('resize', onRoom);
    return () => {
      room.removeEventListener('change', onRoom);
      window.removeEventListener('resize', onRoom);
    };
  }, []);
  // A drag of its edge: the width, remembered in this browser; null is the
  // default again.
  const setWidth = useCallback((px: number | null) => {
    setSidebarPx(px);
    try {
      if (px === null) localStorage.removeItem(SIDEBAR_WIDTH_KEY);
      else localStorage.setItem(SIDEBAR_WIDTH_KEY, String(px));
    } catch {
      // Storage blocked: the default again next time.
    }
  }, []);
  const setColumnWidth = useCallback((cols: number | null) => {
    setOwnCols(cols);
    try {
      if (cols === null) localStorage.removeItem(COLUMN_COLS_KEY);
      else localStorage.setItem(COLUMN_COLS_KEY, String(cols));
    } catch {
      // Storage blocked: the server's width again next time.
    }
  }, []);
  // `s` in the column (the server's `sidebar` request) and the header's
  // button: show or hide it, as a panel or as a sheet.
  const toggleSidebar = () => {
    if (sidebarOverlayRef.current) setSidebarSheet((v) => !v);
    else setWide(!sidebarWideRef.current);
  };
  const sidebarWideRef = useRef(sidebarWide);
  sidebarWideRef.current = sidebarWide;
  // The sidebar is a panel while the task keeps its columns beside it and
  // the task list (when that is beside the terminal too), else a sheet.
  const columnPx = overlay || !visible ? 0 : columnWidthPx(columnCols, cell);
  const sidebarOverlay = overlay || !sidebarFits(pageWidth, cell, columnPx, sidebarPx ?? SIDEBAR_PX);
  const sidebarOverlayRef = useRef(sidebarOverlay);
  sidebarOverlayRef.current = sidebarOverlay;
  const toggleSidebarRef = useRef(toggleSidebar);
  toggleSidebarRef.current = toggleSidebar;

  // ── The visible area ────────────────────────────────────────────────────
  // A phone's keyboard covers the page rather than shrinking it (iOS ignores
  // `interactive-widget`), and Safari scrolls the page to keep the focused
  // input in view. Pin the page to the visual viewport instead, so the
  // terminal ends — and the key bar sits — right on top of the keyboard.
  useEffect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    // The tallest the viewport has been at this width: the height with no
    // keyboard. Measured rather than taken from innerHeight, which Android
    // shrinks along with the viewport (`interactive-widget`) and iOS doesn't.
    let full = { width: vv.width, height: Math.max(vv.height, window.innerHeight) };
    // The room iPadOS's shortcut bar took at this width, kept while it's gone.
    let reserve = 0;
    const coarse = window.matchMedia('(pointer: coarse)');
    // An on-screen keyboard needs a text field with the focus, and never
    // covers most of the screen. Anything else the viewport reports — iPadOS
    // hands out a sliver while switching apps, for the switcher's snapshot,
    // and doesn't always report the real size on return — is not a keyboard,
    // and the page takes the whole window.
    const editing = () => {
      const a = document.activeElement as HTMLElement | null;
      return !!a && (a.tagName === 'TEXTAREA' || a.tagName === 'INPUT' || a.isContentEditable);
    };
    const apply = () => {
      if (Math.abs(vv.width - full.width) > 1) {
        full = { width: vv.width, height: Math.max(vv.height, window.innerHeight) };
        reserve = 0;
      } else full.height = Math.max(full.height, vv.height, window.innerHeight);
      const keep = keepsShortcutRoom({ touch: coarse.matches, ipad: isIPad(navigator.platform, navigator.maxTouchPoints), app: push.standalone() || inIosApp(window as Parameters<typeof inIosApp>[0]) });
      const page = layout({ editing: editing(), height: vv.height, top: vv.offsetTop, innerHeight: window.innerHeight, fullHeight: full.height, keep, reserve });
      reserve = page.reserve;
      const root = document.documentElement.style;
      root.setProperty('--vv-h', `${page.height}px`);
      root.setProperty('--vv-top', `${page.top}px`);
      root.setProperty('--kb-gap', `${page.gap}px`);
      setKbOpen(page.keyboard);
    };
    // Back in front (or rotated, or resized in Split View): measure again,
    // and again shortly after — iOS settles the viewport over a few frames
    // and may not send a resize for the last step.
    const timers: ReturnType<typeof setTimeout>[] = [];
    const settle = () => {
      apply();
      for (const ms of [100, 400, 1000]) timers.push(setTimeout(apply, ms));
    };
    const onVisible = () => {
      if (document.visibilityState === 'visible') settle();
    };
    apply();
    vv.addEventListener('resize', apply);
    vv.addEventListener('scroll', apply);
    window.addEventListener('resize', settle);
    window.addEventListener('orientationchange', settle);
    window.addEventListener('pageshow', settle);
    window.addEventListener('focus', settle);
    document.addEventListener('visibilitychange', onVisible);
    // Focus moving in or out of a text field is when a keyboard comes or goes.
    document.addEventListener('focusin', settle);
    document.addEventListener('focusout', settle);
    return () => {
      timers.forEach(clearTimeout);
      vv.removeEventListener('resize', apply);
      vv.removeEventListener('scroll', apply);
      window.removeEventListener('resize', settle);
      window.removeEventListener('orientationchange', settle);
      window.removeEventListener('pageshow', settle);
      window.removeEventListener('focus', settle);
      document.removeEventListener('visibilitychange', onVisible);
      document.removeEventListener('focusin', settle);
      document.removeEventListener('focusout', settle);
    };
  }, []);

  // ── Width, visibility ───────────────────────────────────────────────────
  useEffect(() => {
    const onResize = () => sendViewport();
    const onVisible = () => {
      if (document.visibilityState === 'visible') send({ type: 'visible' });
    };
    const onFocus = () => send({ type: 'visible' });
    window.addEventListener('resize', onResize);
    document.addEventListener('visibilitychange', onVisible);
    window.addEventListener('focus', onFocus);
    return () => {
      window.removeEventListener('resize', onResize);
      document.removeEventListener('visibilitychange', onVisible);
      window.removeEventListener('focus', onFocus);
    };
  }, [send, sendViewport]);

  // A new font size changes how many cells fit: the server re-decides the
  // column's width (and narrow or not) from the new count.
  useEffect(() => {
    sendViewport();
  }, [fontSize, sendViewport]);

  // The terminal's size follows the column's.
  useEffect(() => {
    requestAnimationFrame(() => term.current?.fit());
  }, [visible, overlay, columnCols, fontSize]);

  const cycle = useCallback(() => {
    const { focus, visible } = state.current;
    if (!visible) {
      setVisible(true);
      setFocus('column');
    } else if (focus === 'terminal') {
      setFocus('column');
    } else {
      setVisible(false);
      setFocus('terminal');
    }
  }, []);

  // ── Keys ────────────────────────────────────────────────────────────────
  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const { touch, kbOpen } = state.current;
      if (isModifierOnly(ev)) return;
      // A row's menu or sheet is open: it takes Escape itself, and nothing
      // else should reach the column or the terminal behind it.
      if (document.querySelector('[data-popup]')) return;
      // A field that takes every key itself (the tab bar's address field).
      if ((ev.target as Element | null)?.closest?.('[data-own-keys]')) return;
      if (isFocusCycle(ev, mac.current)) {
        ev.preventDefault();
        ev.stopPropagation();
        cycle();
        return;
      }
      if (isMicToggle(ev)) {
        ev.preventDefault();
        ev.stopPropagation();
        if (!ev.repeat && state.current.mic !== 'transcribing') void toggleMicRef.current();
        return;
      }
      if (isSpeakerToggle(ev)) {
        ev.preventDefault();
        ev.stopPropagation();
        if (!ev.repeat && (reading.current || state.current.mic === 'idle')) toggleSpeakerRef.current(state.current.current);
        return;
      }
      // Dictating into a form's prompt: Enter stops and submits once the
      // final text is in, as it sends in the terminal; other typing there
      // stays as typed.
      if (liveField.current && (ev.target as Element | null)?.closest?.('.webform')) {
        const enter = ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing ? enterWhileDictating('\r', recording.current ? 'recording' : state.current.mic) : null;
        if (enter) {
          ev.preventDefault();
          ev.stopPropagation();
          enterAfterDictation.current = true;
          if (enter === 'stop') void toggleMicRef.current();
          return;
        }
        if (recording.current && ev.target === liveField.current) liveKeep.current = Array.from(liveTyped.current).length;
      }
      // A web form's own inputs type natively; the form handles Enter
      // (submit) and Escape (cancel) itself.
      if ((ev.target as Element | null)?.closest?.('.webform')) return;
      const { focus, visible, ctrlSticky } = state.current;
      // ^V in the terminal from another Apple device: the image is on this
      // device's clipboard, so it goes up from here (imagePaste). Elsewhere
      // ^V is the browser's own paste, which catchImages already takes.
      if (takesImagePaste(ev, { terminal: focus !== 'column' || !visible, mac: mac.current, hostname: location.hostname })) {
        ev.preventDefault();
        ev.stopPropagation();
        imagePasteRef.current();
        return;
      }
      // ^n is the new-task form wherever the keyboard is; the form shows the
      // column while it is open.
      if (focus !== 'column' && isNewTask(ev)) {
        ev.preventDefault();
        ev.stopPropagation();
        sendKey({ key: 'n', ctrl: true, alt: false, shift: ev.shiftKey });
        return;
      }
      if (focus !== 'column' || !visible) return; // xterm has it
      if (ev.metaKey) return; // the browser's own: Cmd+R, Cmd+C, …
      // A soft keyboard that doesn't name its keys (Android: 229 /
      // "Unidentified", or mid-composition): let the text reach the hidden
      // input, whose `input` event sends it.
      if (ev.isComposing || ev.key === 'Unidentified' || ev.keyCode === 229) return;
      ev.preventDefault();
      ev.stopPropagation();
      if (isNewTaskAlias(ev, mac.current)) {
        sendKey({ key: 'n', ctrl: true, alt: false, shift: ev.shiftKey });
        return;
      }
      // `L` and `f`: a key that names a link opens it here and now — a
      // browser opens a window only inside the key press — and the column
      // goes back to its list.
      const picked = lastView.current && linkKey(lastView.current, ev.key, ev.ctrlKey || ev.altKey);
      if (picked) {
        const href = linkHref(picked.link, location.hostname);
        if (picked.do === 'open') openExternal(href);
        else void copyText(href).then((ok) => setLinkNote(ok ? `copied ${picked.link.label}` : 'the browser refused the clipboard'));
        sendKey({ key: 'Escape', ctrl: false, alt: false, shift: false });
        return;
      }
      const msg = keyMessage(ev);
      if (ctrlSticky) {
        msg.ctrl = true;
        setCtrlSticky(false);
      }
      sendKey(msg);
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [cycle, send, sendKey]);

  useEffect(() => {
    if (!linkNote) return;
    const t = setTimeout(() => setLinkNote(null), 2500);
    return () => clearTimeout(t);
  }, [linkNote]);

  const onTerminalData = useCallback((data: string) => {
    if (state.current.ctrlSticky && data.length === 1) {
      setCtrlSticky(false);
      conn.current?.input(ctrlChar(data));
      return;
    }
    // Enter while dictating: stop, type the final text, then send it.
    const enter = enterWhileDictating(data, recording.current ? 'recording' : state.current.mic);
    if (enter) {
      enterAfterDictation.current = true;
      if (enter === 'stop') void toggleMicRef.current();
      return;
    }
    // Typing during dictation: what it typed so far stays as it is.
    if (recording.current) liveKeep.current = Array.from(liveTyped.current).length;
    conn.current?.input(data);
  }, []);

  const onClick = useCallback(
    (click: Click) => {
      setFocus('column');
      send({ type: 'click', ...click });
    },
    [send],
  );

  const onAction = useCallback(
    (name: Action) => {
      // An unlock comes back as the secrets form, in the column's place.
      setFocus('column');
      send({ type: 'action', name });
    },
    [send],
  );

  const onForm = useCallback(
    (op: FormOp) => {
      setFocus('column');
      send({ type: 'form', ...op });
    },
    [send],
  );

  const onColumnKey = useCallback(
    (key: string, shift = false) => {
      setFocus('column');
      sendKey({ key, ctrl: false, alt: false, shift });
    },
    [sendKey],
  );

  /** Images for the agent: uploaded, then their paths pasted where the
   * cursor is. */
  const pasteImages = useCallback(async (files: File[]) => {
    setFocus('terminal');
    setPasting(files.length > 1 ? `uploading ${files.length} images…` : 'uploading image…');
    const diag = (message: string) => conn.current?.send({ type: 'log', message: `paste: ${message}` });
    diag(`uploading ${files.map((f) => `${f.type || '?'} ${f.size}B`).join(', ')}`);
    try {
      const paths: string[] = [];
      for (const f of files) paths.push(asTyped(await upload(f)));
      diag(`uploaded ${paths.length}`);
      term.current?.paste(paths.join(' ') + ' ');
      term.current?.focus();
      setPasting(null);
      // The photo picker took the keyboard away, and iOS only brings it back
      // for a focus inside a tap — so offer the tap.
      setTimeout(() => {
        if (state.current.touch && !state.current.kbOpen) {
          setPastingTap(true);
          setPasting('pasted · tap here to keep typing');
          setTimeout(() => {
            setPasting(null);
            setPastingTap(false);
          }, 6000);
        }
      }, 400);
    } catch (e) {
      diag(`upload failed: ${e instanceof Error ? e.message : String(e)}`);
      setPasting(`paste failed: ${e instanceof Error ? e.message : String(e)}`);
      setTimeout(() => setPasting(null), 4000);
    }
  }, []);

  const notice = useCallback((text: string) => {
    setPasting(text);
    setTimeout(() => setPasting(null), 4000);
  }, []);

  // ── The iOS app: hardware keyboard and clipboard sync ───────────────────
  useEffect(() => {
    if (!nativeApp()) return;
    const onChange = (e: Event) => setHardwareKeyboard((e as CustomEvent<boolean>).detail === true);
    window.addEventListener(HARDWARE_KEYBOARD_EVENT, onChange);
    nativeHardwareKeyboard().then(setHardwareKeyboard, () => {});
    return () => window.removeEventListener(HARDWARE_KEYBOARD_EVENT, onChange);
  }, []);

  // A copy on the device lands on the Mac and back, about once a second
  // while the page is on screen (lib/clipsync). Outcomes go to the server's
  // log, never the text or the image.
  useEffect(() => {
    if (!nativeApp()) return;
    const diag = (message: string) => send({ type: 'log', message: `clipboard sync: ${message}` });
    const sync = new ClipSync({
      peek: nativePeek,
      write: nativeWrite,
      getMac: peekMac,
      getMacImage: fetchMacImage,
      setMac: sendToMac,
      setMacImage: sendImageToMac,
    });
    let busy = false;
    let toldBlocked = false;
    let lastError = '';
    const tick = async () => {
      if (busy || document.hidden) return;
      busy = true;
      try {
        const step = await sync.tick();
        lastError = '';
        if (step === 'to-mac' || step === 'from-mac') diag(step);
        if (step === 'blocked' && !toldBlocked) {
          toldBlocked = true;
          notice('iOS keeps the clipboard from the app: Settings → Apps → tenx → Paste from Other Apps → Allow');
        }
      } catch (e) {
        // Once per kind of failure: the Mac away for a minute isn't news every second.
        const message = e instanceof Error ? e.message : String(e);
        if (message !== lastError) diag(`failed: ${message}`);
        lastError = message;
      } finally {
        busy = false;
      }
    };
    const timer = setInterval(tick, 1000);
    // Back from another app: what was copied there goes over at once.
    const onVisible = () => void tick();
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [notice, send]);

  /** The paste key: whatever is on the phone's clipboard — an image goes up
   * like a picked one, text is pasted as typed. The Clipboard API only
   * exists on HTTPS (or localhost), so over plain http this can only say so. */
  const pasteClipboard = useCallback(async () => {
    // What happened, for the server's log: only the device can see it, and
    // iOS differs from every desktop browser here. Types and errors, never
    // the clipboard's content.
    const diag = (message: string) => send({ type: 'log', message: `paste: ${message}` });
    const typeText = (text: string) => {
      diag(`typed ${text.length} chars`);
      setFocus('terminal');
      term.current?.paste(text);
    };
    const started = performance.now();
    const native = nativeApp();
    diag(
      `tapped; native=${native} read=${!!navigator.clipboard?.read} readText=${!!navigator.clipboard?.readText} secure=${window.isSecureContext} ${describe(pageState())}`,
    );
    setPasting('reading the clipboard…');
    if (!native && !navigator.clipboard?.read && !navigator.clipboard?.readText) {
      // Plain http: no Clipboard API at all, but a field still takes a paste.
      diag('no clipboard API; opened the paste box');
      setPasting(null);
      setPasteBox('this page can\'t read the clipboard over plain http — paste here instead');
      return;
    }
    // The full read first (text, HTML or an image — lib/clipboard), then the
    // plain-text read some browsers allow when the full one isn't — only
    // then: Safari allows one read per tap, so a second read after a full
    // one that worked is refused and would hide what the first one found.
    let failure: unknown = null;
    try {
      // The iOS app reads the clipboard itself: no Paste bubble.
      if (native || navigator.clipboard.read) {
        const items = native ? await nativeClipboard() : await navigator.clipboard.read();
        diag(`read ${items.length} item(s): ${items.map((i) => `[${i.types.join(',')}]`).join(' ')}`);
        setPasting(null);
        const clip = await choose(items, htmlText);
        if (clip?.kind === 'text') return typeText(clip.text);
        if (clip?.kind === 'images') return void (await pasteImages(clip.files));
        diag('read: no text or image in it');
        return notice('nothing to paste: the clipboard has no text or image');
      }
    } catch (e) {
      failure = e;
      diag(`read failed: ${failed(e, started)}`);
    }
    if (native) {
      setPasting(null);
      if (failure) notice(`couldn't read the clipboard: ${failure instanceof Error ? failure.message : String(failure)}`);
      else notice('nothing to paste: the clipboard has no text or image');
      return;
    }
    try {
      const text = navigator.clipboard.readText ? await navigator.clipboard.readText() : '';
      diag(`readText gave ${text.length} chars`);
      if (text) return typeText(text);
    } catch (e) {
      failure ??= e;
      diag(`readText failed: ${failed(e, started)}`);
    }
    setPasting(null);
    // Refused (iOS does, for text copied in another app): a field to paste
    // into instead, which iOS's own Paste always reaches.
    if (failure) setPasteBox('the browser wouldn\'t hand over the clipboard — paste here instead');
    else notice('nothing to paste: the clipboard has no text or image');
  }, [notice, pasteImages, send]);

  /** The key bar's `→⌘`: this device's clipboard onto the Mac's, so ⌘V
   * there pastes it — text, or an image when the copy has no text of its
   * own (lib/clipboard `choose`). Called inside the tap: the read needs it. */
  const clipboardToMac = useCallback(async () => {
    const diag = (message: string) => send({ type: 'log', message: `clipboard: to mac: ${message}` });
    const started = performance.now();
    const native = nativeApp();
    diag(`tapped; native=${native} ${describe(pageState())}`);
    if (!native && !navigator.clipboard?.readText) {
      notice('reading the clipboard needs HTTPS — open tenx web through `tailscale serve`');
      return;
    }
    const sendText = async (text: string) => {
      if (!text) return notice('nothing to send: the clipboard has no text or image');
      await sendToMac(text);
      diag(`sent ${text.length} chars`);
      notice('copied to the Mac');
    };
    try {
      // The full read where there is one (an image needs it); a browser
      // without it, or one that refuses it, still hands over text.
      let items = null;
      if (native || navigator.clipboard.read) {
        items = await (native ? nativeClipboard() : navigator.clipboard.read()).catch((e) => {
          if (native) throw e;
          diag(`read failed: ${failed(e, started)}`);
          return null;
        });
      }
      if (!items) return await sendText(await navigator.clipboard.readText());
      const clip = await choose(items, htmlText);
      if (clip?.kind !== 'images') return await sendText(clip?.text ?? '');
      // What the Mac's clipboard takes as it is; anything else as PNG.
      const file = clip.files[0];
      const image = /^image\/(png|jpeg|gif|webp)$/.test(file.type) ? file : await toPng(file);
      await sendImageToMac({ type: image.type, bytes: new Uint8Array(await image.arrayBuffer()) });
      diag(`sent an image: ${image.type}, ${image.size} bytes`);
      notice('image copied to the Mac');
    } catch (e) {
      diag(`failed: ${failed(e, started)}`);
      notice(`couldn't copy to the Mac: ${e instanceof Error ? e.message : String(e)}`);
    }
  }, [notice, send]);

  /** What the Mac's clipboard held when last asked. A browser must be told
   * inside the tap whether text or an image is on its way, before the Mac
   * has answered — so `←⌘` goes by this, and is corrected by the answer. */
  const macKind = useRef<MacKind>('text');
  /** A finger on `←⌘`: ask now, so the tap that follows likely knows. */
  const askMacKind = useCallback(() => {
    peekMac().then(
      (mac) => (macKind.current = mac.image ? 'image' : 'text'),
      () => {},
    );
  }, []);

  /** The key bar's `←⌘`: the Mac's clipboard onto this device's, text or an
   * image. Called inside the tap: the write needs it (lib/macclip). */
  const clipboardFromMac = useCallback(async () => {
    const diag = (message: string) => send({ type: 'log', message: `clipboard: from mac: ${message}` });
    const started = performance.now();
    diag(`tapped; ${describe(pageState())}`);
    if (!navigator.clipboard?.writeText) {
      notice('writing the clipboard needs HTTPS — open tenx web through `tailscale serve`');
      return;
    }
    const copy = async (kind: MacKind) => {
      if (kind === 'image') {
        diag(`copied an image: ${await copyImageFromMac()} bytes`);
        notice('image copied from the Mac');
      } else {
        diag(`copied ${await copyFromMac()} chars`);
        notice('copied from the Mac');
      }
    };
    try {
      try {
        await copy(macKind.current);
      } catch (e) {
        if (!(e instanceof OtherKind)) throw e;
        // The other kind after all: once more, which a browser allows while
        // the tap still counts (Safari doesn't: there it takes a second tap).
        macKind.current = e.kind;
        diag(`the Mac holds ${e.kind}; again`);
        await copy(e.kind).catch((again) => {
          if (again instanceof DOMException && again.name === 'NotAllowedError') throw new OtherKind(e.kind);
          throw again;
        });
      }
    } catch (e) {
      if (e instanceof EmptyClipboard) return notice(e.message);
      if (e instanceof OtherKind) return notice(`${e.message}: tap again`);
      diag(`failed: ${failed(e, started)}`);
      notice(`couldn't copy from the Mac: ${e instanceof Error ? e.message : String(e)}`);
    }
  }, [notice, send]);

  /** ^V in the terminal, from a browser on another device: Claude Code would
   * look for an image on its own machine's clipboard and find none. An image
   * on this device's clipboard goes up like the paste key's; with none, ^V
   * goes on to the program as typed (a shell's quoted insert, nvim's block
   * selection). Called inside the key press: reading the clipboard needs it. */
  const imagePaste = useCallback(() => {
    const diag = (message: string) => send({ type: 'log', message: `paste: ^V ${message}` });
    const started = performance.now();
    const native = nativeApp();
    if (!native && !navigator.clipboard?.read) {
      diag('no clipboard read; typed as is');
      onTerminalData('\x16');
      return;
    }
    (native ? nativeClipboard() : navigator.clipboard.read())
      .then(async (items) => {
        diag(`read ${items.length} item(s): ${items.map((i) => `[${i.types.join(',')}]`).join(' ')}`);
        const files = await images(items);
        if (files.length) await pasteImages(files);
        else onTerminalData('\x16');
      })
      .catch((e) => {
        diag(`read failed: ${failed(e, started)}`);
        notice(`couldn't read the clipboard: ${e instanceof Error ? e.message : String(e)}`);
      });
  }, [notice, onTerminalData, pasteImages, send]);
  const imagePasteRef = useRef(imagePaste);
  imagePasteRef.current = imagePaste;

  const togglePush = useCallback(() => {
    // Straight from the click: the permission prompt needs the gesture.
    const next = pushState === 'on' ? push.disable() : push.enable();
    next.then(setPushState).catch((e) => notice(`notifications: ${e instanceof Error ? e.message : String(e)}`));
  }, [pushState, notice]);

  const testPush = useCallback(() => {
    push
      .test()
      .then(({ sent, subscriptions }) => notice(`test sent to ${sent} of ${subscriptions} device${subscriptions === 1 ? '' : 's'}`))
      .catch((e) => notice(`test failed: ${e instanceof Error ? e.message : String(e)}`));
  }, [notice]);

  /** The header's microphone: a tap starts recording, the next one stops it,
   * and what was said is typed into the terminal (not sent: no Enter —
   * unless Enter is what stopped it, onTerminalData). With a new task or
   * quick task open, it goes into the form's prompt field instead, and
   * Enter submits the form.
   * `tenx web` transcribes it on its machine while the user talks; the text
   * so far shows above the terminal (lib/stt). */
  const toggleMic = useCallback(async () => {
    const diag = (message: string) => send({ type: 'log', message: `stt: ${message}` });
    // The text so far, typed at the cursor as iOS dictation types: the edit
    // since what was typed last (backspaces, then the new characters).
    const typeLive = (target: string) => {
      const edit = keptEdit(liveTyped.current, target, liveKeep.current);
      if (!edit.erase && !edit.insert) return;
      const field = liveField.current;
      if (field) {
        // The form closed meanwhile: nowhere to type.
        if (!field.isConnected) return;
        const value = applyEdit(document.activeElement === field ? field.value : liveValue.current, edit);
        field.value = value;
        liveValue.current = value;
        send({ type: 'form', op: 'set', field: 'prompt', value });
      } else {
        conn.current?.input('\x7f'.repeat(edit.erase) + edit.insert);
      }
      const kept = Array.from(liveTyped.current);
      liveTyped.current = kept.slice(0, kept.length - edit.erase).join('') + edit.insert;
    };
    const joined = (t: LiveText) => [t.done, t.committed, t.tentative].filter(Boolean).join(' ');
    if (recording.current) {
      const rec = recording.current;
      recording.current = null;
      setMic('transcribing');
      // Enter that ends the dictation sends what it typed; a failed one
      // sends nothing (the text may be half there).
      let submit = false;
      try {
        const started = performance.now();
        const text = await rec.stop();
        diag(`final ${text.length} chars ${Math.round(performance.now() - started)} ms after stop`);
        submit = enterAfterDictation.current;
        const field = liveField.current;
        if (field) {
          typeLive(text);
          if (!field.isConnected) return;
          if (!text && !submit) return notice('heard no speech');
          if (submit) {
            submit = false;
            field.form?.requestSubmit();
          } else if (!state.current.touch) {
            field.focus({ preventScroll: true });
          }
          return;
        }
        // Sent with Enter: no trailing space before it.
        typeLive(text ? (submit ? text : text + ' ') : '');
        if (!text && !submit) return notice('heard no speech');
        setFocus('terminal');
        term.current?.focus();
      } catch (e) {
        diag(`failed: ${e instanceof Error ? e.message : String(e)}`);
        notice(`speech: ${e instanceof Error ? e.message : String(e)}`);
      } finally {
        enterAfterDictation.current = false;
        liveField.current = null;
        setMic('idle');
        if (submit) conn.current?.input('\r');
      }
      return;
    }
    const why = sttUnsupported();
    if (why) return notice(why);
    // The microphone would hear the voice.
    reading.current?.stop();
    try {
      // Straight from the tap: iOS asks for the microphone only inside one.
      liveTyped.current = '';
      liveKeep.current = 0;
      const field = document.querySelector<HTMLTextAreaElement>('.webform textarea[data-field="prompt"]');
      liveField.current = field;
      if (field) {
        // Said after what is there: a space between them.
        liveValue.current = field.value && !/\s$/.test(field.value) ? field.value + ' ' : field.value;
        field.value = liveValue.current;
      }
      const rec = await Dictation.start((t) => typeLive(joined(t)), (message) => {
        // tenx web gave up mid-recording: the microphone off, the reason shown.
        if (recording.current !== rec) return;
        recording.current = null;
        enterAfterDictation.current = false;
        liveField.current = null;
        rec.cancel();
        diag(`failed: ${message}`);
        notice(`speech: ${message}`);
        setMic('idle');
      }, diag);
      recording.current = rec;
    } catch (e) {
      liveField.current = null;
      diag(`no microphone: ${e instanceof Error ? `${e.name}: ${e.message}` : String(e)}`);
      return notice(`no microphone: ${e instanceof Error ? e.message : String(e)}`);
    }
    setMicSeconds(0);
    setMic('recording');
  }, [send, notice]);

  const toggleMicRef = useRef(toggleMic);
  toggleMicRef.current = toggleMic;

  useEffect(() => {
    if (mic !== 'recording') return;
    const started = Date.now();
    const t = setInterval(() => setMicSeconds(Math.floor((Date.now() - started) / 1000)), 250);
    return () => clearInterval(t);
  }, [mic]);

  /** The header's speaker (and ⌃.): the current task's agent's last reply,
   * read aloud — the audio made by `tenx web` (lib/speak). A tap while it
   * reads pauses, the next goes on; one while it loads cancels. Its ■
   * stops it. */
  const toggleSpeaker = useCallback(
    (taskId: string) => {
      const r = reading.current;
      if (r) {
        const now = state.current.speaker;
        if (now === 'playing') r.pause();
        else if (now === 'paused') r.resume();
        else r.stop();
        return;
      }
      if (!taskId) return;
      // Straight from the tap: iOS starts audio only inside one.
      const next = new Reading(
        taskId,
        (s: ReadingState) => {
          if (reading.current === next) setSpeaker(s);
        },
        (error) => {
          if (reading.current === next) reading.current = null;
          setSpeaker('idle');
          if (error) notice(`read aloud: ${error}`);
        },
      );
      reading.current = next;
      setSpeaker('loading');
    },
    [notice],
  );

  const stopSpeaker = useCallback(() => reading.current?.stop(), []);

  const toggleSpeakerRef = useRef(toggleSpeaker);
  toggleSpeakerRef.current = toggleSpeaker;

  /** The header's ☰ / ⟨: show the column with the keyboard in it, or hide
   * it and give the keyboard back to the terminal. */
  const toggleColumn = useCallback(() => {
    if (state.current.visible) {
      setVisible(false);
      setFocus('terminal');
    } else {
      setVisible(true);
      setFocus('column');
    }
  }, []);

  // Called from the tap itself: a phone only raises its keyboard for a
  // focus() made inside a user gesture.
  const wantKeyboard = useCallback(() => {
    if (state.current.touch) kbd.current?.focus({ preventScroll: true });
  }, []);

  /** What the soft keyboard (or dictation, or a suggestion) put in the
   * hidden input, as column keys: the edit since the field's last state
   * (lib/textdiff), so dictation rewriting its guess per word doesn't repeat
   * it. Real keys never reach the field (the keydown handler takes them). */
  const kbdBefore = useRef('');
  const onKbdInput = useCallback(
    (ev: React.FormEvent<HTMLInputElement>) => {
      const el = ev.currentTarget;
      const edit = textEdit(kbdBefore.current, el.value);
      kbdBefore.current = el.value;
      const key = (k: string) => sendKey({ key: k, ctrl: false, alt: false, shift: false });
      for (let i = 0; i < edit.erase; i++) key('Backspace');
      for (const ch of edit.insert) key(ch === '\n' ? 'Enter' : ch);
      if (edit.insert.includes('\n')) {
        el.value = '';
        kbdBefore.current = '';
      }
    },
    [sendKey],
  );

  /** A paste while the column has the keyboard: for the agent, not the
   * column. Typed into the column it would be one command key per character
   * (`D` rejects pending secrets, `x` closes a window, `:` a command). */
  const onKbdPaste = useCallback(
    (ev: React.ClipboardEvent<HTMLInputElement>) => {
      ev.preventDefault();
      const clip = pasteOf(ev.clipboardData);
      if (!clip) return;
      setFocus('terminal');
      if (clip.kind === 'images') return void pasteImages(clip.files);
      term.current?.paste(clip.text);
      term.current?.focus();
    },
    [pasteImages],
  );

  const sidebarShown = sidebarOverlay ? sidebarSheet : sidebarWide;
  // The column as drawn: the last view with the inputs it doesn't reflect
  // yet replayed on it.
  // The last unfiltered Tasks list, for a filter typed shorter again.
  const fullTasks = useRef<Item[] | null>(null);
  if (view && view.filter === '' && view.mode.kind === 'list' && view.tabs.find((t) => t.active)?.label === 'Tasks') {
    fullTasks.current = view.items;
  }
  const predicted = useMemo(
    () => (view ? predict(view, unacked(pending, ack), fullTasks.current) : null),
    [view, pending, ack],
  );
  const shown = predicted?.view ?? view;
  shownView.current = shown;
  // A tabbed task window: the page draws its tabs (TaskTabs, `view.window_tab`).
  const windowTab = shown?.window_tab ?? null;
  // The task's pages (lib/pages), and the one this device shows over the
  // terminal: only the app shows one; a browser opens it in a tab of its own.
  const barTask = windowTab && !shown?.shown_closed ? (shown?.current ?? null) : null;
  const pages = barTask ? (shown?.pages ?? null) : null;
  const [pageShown, setPageShown] = useState<{ task: string; id: string } | null>(null);
  // The app shows pages (an older one doesn't: pages open in Safari there).
  const [appPages, setAppPages] = useState(false);
  useEffect(() => {
    void nativePagesSupported().then(setAppPages);
  }, []);
  const shownPage =
    pages && pageShown && pageShown.task === barTask ? (pages.list.find((p) => p.id === pageShown.id) ?? null) : null;
  pageOpen.current = appPages && shownPage !== null;
  // A page just asked for: shown once the view lists it.
  // Given up on another task, or when no view lists it soon (a refusal).
  const wantPage = useRef<{ task: string; url: string; at: number } | null>(null);
  useEffect(() => {
    const want = wantPage.current;
    if (!want || !pages) return;
    if (want.task !== barTask || Date.now() - want.at > 5000) {
      wantPage.current = null;
      return;
    }
    const page = pages.list.find((p) => isPage(p, want.url));
    if (!page) return;
    wantPage.current = null;
    setPageShown({ task: want.task, id: page.id });
  }, [pages, barTask]);
  const openPage = useCallback(
    (url: string) => {
      if (!barTask) return;
      // Already one of the task's pages: that page, no new one.
      const known = appPages ? pages?.list.find((p) => isPage(p, url)) : undefined;
      if (known) {
        setPageShown({ task: barTask, id: known.id });
        return;
      }
      wantPage.current = appPages ? { task: barTask, url, at: Date.now() } : null;
      send({ type: 'page', task: barTask, op: 'open', url });
      if (!appPages) window.open(url, '_blank', 'noopener,noreferrer');
    },
    [barTask, pages, send, appPages],
  );
  // Links waiting on the app's answer: a second tap meanwhile opens no copy.
  const askingApp = useRef(new Set<string>());
  // A page closed (on any device) is dropped from the app, not just hidden:
  // its sound and scripts stop with it.
  const listed = useRef(new Set<string>());
  useEffect(() => {
    if (!barTask || !pages || !appPages) return;
    const now = new Set(pages.list.map((p) => pageKey(barTask, p.id)));
    for (const key of [...listed.current]) {
      if (key.startsWith(`${barTask}#`) && !now.has(key)) {
        nativePageClose(key);
        listed.current.delete(key);
      }
    }
    for (const key of now) listed.current.add(key);
  }, [barTask, pages, appPages]);
  // In the app, a web link (the terminal's, the sidebar's, the links box)
  // opens in its installed app (`nativeOpenApp`), else as one of the shown
  // task's pages; holding it still offers Safari.
  // Not once the task has as many pages as it keeps: Safari then.
  useEffect(() => {
    if (!barTask || !appPages) return;
    return routeLinks((url) => {
      const list = pages?.list ?? [];
      // Already one of the task's pages: that page.
      if (list.some((p) => isPage(p, url))) {
        openPage(url);
        return true;
      }
      if (list.length >= (pages?.max ?? 0)) return false;
      // The app it belongs to first (Slack, Linear, GitHub…), else a page.
      if (askingApp.current.has(url)) return true;
      askingApp.current.add(url);
      void nativeOpenApp(url).then((opened) => {
        askingApp.current.delete(url);
        // As a page of the task the link was tapped in.
        if (!opened) openPage(url);
      });
      return true;
    });
  }, [barTask, openPage, appPages, pages]);
  // The app's link menu: "Open as page", also for a site whose app is
  // installed. The app calls `tenxOpenPage(url)` and opens the link itself
  // when it answers false: no task bar, or as many pages as the task keeps.
  useEffect(() => {
    const w = window as Window & { tenxOpenPage?: (url: string) => boolean };
    w.tenxOpenPage = (url: string) => {
      if (!barTask || !appPages || !url) return false;
      const list = pages?.list ?? [];
      if (list.length >= (pages?.max ?? 0) && !list.some((p) => isPage(p, url))) return false;
      openPage(url);
      return true;
    };
    return () => {
      delete w.tenxOpenPage;
    };
  }, [barTask, appPages, openPage, pages]);
  // A predicted open hands the keyboard to the terminal now, as the server's
  // `focus_terminal` will once it has switched.
  const opened = useRef(0);
  useEffect(() => {
    const seqOpened = predicted?.opened ?? 0;
    if (seqOpened <= opened.current) return;
    opened.current = seqOpened;
    setFocus('terminal');
    if (state.current.overlay) setVisible(false);
  }, [predicted?.opened]);
  // A form (or the help) opened from the header — `+`, `⋯` — lives in the
  // column, which a phone keeps hidden behind the terminal (and ^w may have
  // hidden anywhere): show it while the form is open, and hide it again
  // after. The links mode draws its own menu.
  const modeKind = view?.mode.kind ?? 'list';
  const shownForForm = useRef(false);
  useEffect(() => {
    if (modeKind === 'list' || modeKind === 'links') {
      if (shownForForm.current) {
        shownForForm.current = false;
        if (state.current.visible) {
          setVisible(false);
          setFocus('terminal');
        }
      }
      return;
    }
    if (!state.current.visible) {
      shownForForm.current = true;
      setVisible(true);
    }
    setFocus('column');
  }, [modeKind]);
  const opening = predicted?.opening
    ? (shown?.items.find((i) => i.kind === 'task' && i.id === predicted.opening) as { title: string } | undefined)?.title
    : undefined;

  // A drawer keeps its own width until one is dragged, and then leaves the
  // page's edge in view.
  const columnStyle = overlay
    ? columnLive || ownCols !== null
      ? { width: `min(${columnLive?.width ?? columnWidthPx(columnCols, cell)}px, calc(100vw - ${DRAWER_MARGIN}px))` }
      : undefined
    : { width: `${columnWidthPx(columnCols, cell)}px` };
  const columnWrap = useRef<HTMLDivElement>(null);

  return (
    <div className={`app${narrow ? ' narrow' : ''}${touch ? ' touch' : ''}${kbOpen ? ' kb-open' : ''}`}>
      <Header
        view={shown}
        status={status}
        failures={failures}
        host={host}
        columnShown={visible}
        onToggle={toggleColumn}
        onAction={onAction}
        push={pushState}
        mic={mic}
        micSeconds={micSeconds}
        onMic={toggleMic}
        speaker={speaker}
        onSpeak={toggleSpeaker}
        onSpeakStop={stopSpeaker}
        sidebarShown={sidebarShown}
        onSidebar={() => toggleSidebarRef.current()}
        onApprovals={openApprovalForm}
      />
      {heldLink && (
        <LinksMenu
          own
          title="in the terminal"
          links={[heldLink.link]}
          near={heldLink}
          touch={touch}
          onClose={() => setHeldLink(null)}
          onDone={setLinkNote}
        />
      )}
      {shown?.mode.kind === 'links' ? (
        <LinksMenu
          own={false}
          title={shown.mode.title}
          links={shown.mode.links}
          selected={shown.mode.selected}
          touch={touch}
          onClose={() => sendKey({ key: 'Escape', ctrl: false, alt: false, shift: false })}
          onDone={setLinkNote}
        />
      ) : null}
      <div className="main">
        {((sidebarShown && sidebarOverlay) || (visible && overlay)) && (
          <div
            className="sb-dim"
            onPointerDown={() => {
              setSidebarSheet(false);
              if (state.current.overlay && state.current.visible) {
                setVisible(false);
                setFocus('terminal');
              }
            }}
          />
        )}
        {visible && (
          <div ref={columnWrap} className={overlay ? 'column-wrap drawer' : 'column-wrap'} style={columnStyle}>
            {!narrow && (
              <ResizeEdge
                edge="right"
                panel={columnWrap}
                drawer={overlay}
                touch={touch}
                title="drag to resize · double-click: automatic"
                testid="column"
                dragTo={(want) => columnDrag(want, pageWidth, cell)}
                label={(d) => (
                  <>
                    <b>{d.cols} columns</b>
                    {d.stop && <span className="tone-warn">the task keeps half the page</span>}
                  </>
                )}
                onLive={setColumnLive}
                onDone={(d) => setColumnWidth(d && d.cols)}
              />
            )}
            <Column
              view={predicted?.view ?? null}
              loading={predicted?.loading ?? false}
              busy={predicted?.busy?.id ?? null}
              focused={columnHasKeys}
              onClick={onClick}
              onFocus={() => setFocus('column')}
              onAction={onAction}
              onKey={onColumnKey}
              onWantKeyboard={wantKeyboard}
              touch={touch}
              onForm={onForm}
              onApproval={openApprovalForm}
              menu={
                <MoreMenu
                  status={status}
                  failures={failures}
                  host={host}
                  push={pushState}
                  onPushToggle={togglePush}
                  onPushTest={testPush}
                  onAction={onAction}
                />
              }
              onClose={overlay ? toggleColumn : undefined}
              pageForm={
                approveId ? (
                  <ScheduleApproval
                    key={approveId}
                    id={approveId}
                    approval={shown?.approvals?.find((a) => a.id === approveId)}
                    loaded={!!shown}
                    touch={touch}
                    onClose={(outcome) => {
                      setApproveId(null);
                      approveOpen.current = null;
                      if (outcome) notice(outcome);
                    }}
                  />
                ) : secretsTask && (
                  <SecretsForm
                    key={secretsTask}
                    task={secretsTask}
                    touch={touch}
                    onClose={(outcome) => {
                      setSecretsTask(null);
                      if (outcome) notice(outcome);
                    }}
                  />
                )
              }
            />
          </div>
        )}
        <div className="terminal-wrap" onMouseDown={() => setFocus('terminal')}>
          {windowTab && !shown?.shown_closed && (
            // One per task: a click still waiting for its view belongs to
            // the window it was made in, not to the next one shown.
            <TaskTabs
              key={shown?.current ?? ''}
              shown={windowTab}
              onSelect={(tab) => {
                setPageShown(null);
                if (tab !== windowTab || !shownPage) send({ type: 'tab', tab });
              }}
              pages={pages?.list ?? []}
              pageShown={shownPage?.id ?? null}
              onPage={(page) => {
                if (!barTask) return;
                if (appPages) setPageShown({ task: barTask, id: page.id });
                else window.open(page.url, '_blank', 'noopener,noreferrer');
              }}
              onClosePage={(page) => {
                if (!barTask) return;
                if (shownPage?.id === page.id) setPageShown(null);
                nativePageClose(pageKey(barTask, page.id));
                send({ type: 'page', task: barTask, op: 'close', id: page.id });
              }}
              onOpenPage={openPage}
            />
          )}
          {barTask && pages && shownPage && (
            <PagePane
              key={pageKey(barTask, shownPage.id)}
              task={barTask}
              pageKey={pageKey(barTask, shownPage.id)}
              page={shownPage}
              store={pages.store}
              onRefused={() => {
                setPageShown(null);
                window.open(shownPage.url, '_blank', 'noopener,noreferrer');
              }}
              onMoved={(url, title) => {
                if (url === shownPage.url && (!title || title === shownPage.title)) return;
                send({ type: 'page', task: barTask, op: 'navigated', id: shownPage.id, url, title });
              }}
              onSafari={(url) => window.open(url, '_blank', 'noopener,noreferrer')}
            />
          )}
          <Terminal
            stripHidden={!!windowTab}
            ref={term}
            fontSize={fontSize}
            fontWeight={fontWeight}
            onData={onTerminalData}
            onResize={(size) => send({ type: 'resize', ...size })}
            onBell={bell}
            intercept={(ev) => isFocusCycle(ev, mac.current) || isMicToggle(ev) || isSpeakerToggle(ev)}
            onFocus={() => {
              if (!state.current.overlay || !state.current.visible) setFocus('terminal');
            }}
            onImages={pasteImages}
            onPasteStart={() => send({ type: 'paste' })}
            onLinkHold={(url, x, y) => {
              const page = () => setHeldLink({ link: heldLinkView(url), x, y });
              // In the app, iOS's own menu; the page's in Safari or an older app.
              if (nativeApp()) nativeLinkMenu(url, x, y).catch(page);
              else page();
            }}
          />
          {opening && (
            <div className="toast" role="status" data-testid="opening">
              opening {opening}…
            </div>
          )}
          {shown?.shown_closed && columnHasKeys && (
            // The cursor rests on a task with no window: its empty screen in
            // place of the session, as the TUI draws it (`render_closed`); the
            // session keeps running behind it. A press here must not move the
            // keyboard to the terminal first — that would take the screen away.
            <div
              className="closed-screen"
              data-testid="closed-screen"
              onMouseDown={(e) => e.stopPropagation()}
              onClick={() => onAction('open')}
            >
              <div className="closed-title">{shown.shown_closed.title}</div>
              <div className="muted">no window open</div>
              <button type="button" className="closed-open">
                <span className="accent bold">⏎</span> open it here
              </button>
            </div>
          )}
          {linkNote && (
            <div className="toast" role="status" data-testid="link-note">
              {linkNote}
            </div>
          )}
          {mic === 'transcribing' && (
            <div className="toast" role="status" data-testid="mic-status">
              turning speech into text…
            </div>
          )}
          {pasting && (
            <div
              className={pastingTap ? 'toast tap' : 'toast'}
              role="status"
              onClick={() => {
                if (!pastingTap) return;
                term.current?.focus();
                setPasting(null);
                setPastingTap(false);
              }}
            >
              {pasting}
            </div>
          )}
        </div>
        {sidebarShown && (
          <Sidebar
            view={shown?.sidebar ?? null}
            overlay={sidebarOverlay}
            onClose={() => (sidebarOverlay ? setSidebarSheet(false) : setWide(false))}
            width={sidebarPx}
            resizable={!narrow}
            touch={touch}
            dragTo={(want) => dragTo(want, sidebarOverlay, pageWidth, cell, columnPx)}
            onWidth={setWidth}
          />
        )}
      </div>
      {pasteBox && (
        <PasteBox
          why={pasteBox}
          onClose={() => setPasteBox(null)}
          onText={(text) => {
            send({ type: 'log', message: `paste: box typed ${text.length} chars` });
            setFocus('terminal');
            term.current?.paste(text);
          }}
          onImages={(files) => void pasteImages(files)}
        />
      )}
      <div ref={keySink} className="key-sink" aria-hidden="true" tabIndex={-1} data-testid="key-sink" />
      <input
        ref={kbd}
        className="kbd-sink"
        aria-hidden="true"
        tabIndex={-1}
        autoCapitalize="off"
        autoCorrect="off"
        autoComplete="off"
        {...{ writingsuggestions: 'false' }}
        spellCheck={false}
        onInput={onKbdInput}
        onPaste={onKbdPaste}
        onBlur={(e) => {
          e.currentTarget.value = '';
          kbdBefore.current = '';
        }}
      />
      {/* The key bar's 📎 opens this. Outside the bar: picking takes the
          focus from the terminal, which can take the bar away, and the pick
          must still arrive. */}
      <input
        id={ATTACH_INPUT}
        type="file"
        accept="image/*"
        multiple
        hidden
        onChange={(e) => {
          const files = Array.from(e.currentTarget.files ?? []);
          e.currentTarget.value = '';
          if (files.length) void pasteImages(files);
        }}
      />
      {/* The special keys only while the on-screen keyboard is up: they're for
          typing, and a phone has no room for them otherwise. Always on an
          iPad: it has the room, and with a hardware keyboard there is no
          on-screen one to wait for — yet the 📎, the paste key and Esc
          (missing on some iPad keyboards) are only here. Not only while
          the terminal has the focus: the bar coming and going with every
          tap resized the terminal each time. Not on an iPad the iOS app
          knows has a hardware keyboard: that has the keys, and the app
          syncs the clipboard with the Mac by itself.
          And while the microphone is on: its stop button is here, even if
          iOS took the keyboard down (asking for the microphone does). */}
      {keyBarShown({ touch, ipad, keyboard: kbOpen, recording: mic !== 'idle', hardwareKeyboard }) && (
        <KeyBar
          column={columnHasKeys}
          ctrlSticky={ctrlSticky}
          onCtrl={() => setCtrlSticky((s) => !s)}
          attachInput={ATTACH_INPUT}
          onPaste={pasteClipboard}
          onToMac={clipboardToMac}
          onFromMac={clipboardFromMac}
          onFromMacDown={askMacKind}
          onDiag={(message) => send({ type: 'log', message })}
          mic={mic}
          micSeconds={micSeconds}
          onMic={toggleMic}
          onRefocus={() => {
            // A web form's field keeps the keyboard it has.
            if (document.activeElement?.closest('.webform')) return;
            if (state.current.focus === 'column' && state.current.visible) kbd.current?.focus({ preventScroll: true });
            else term.current?.focus();
          }}
          onKey={(key, shift) => {
            if (columnHasKeys) {
              sendKey({ key, ctrl: state.current.ctrlSticky, alt: false, shift });
              setCtrlSticky(false);
            } else {
              onTerminalData(TERMINAL_BYTES[key] ?? key);
            }
          }}
        />
      )}
    </div>
  );
}

/** The text of the focused field, when the user types into it — not the
 * terminal's own inputs (xterm's, the key sinks), which keep nothing. */
function typedField(): string | null {
  const el = document.activeElement;
  if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) return null;
  if (el.classList.contains('kbd-sink') || el.classList.contains('xterm-helper-textarea')) return null;
  if (el instanceof HTMLInputElement && !['text', 'search', 'url', 'password', 'email', ''].includes(el.type)) return null;
  return el.value;
}
