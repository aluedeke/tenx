'use client';

// The column, drawn from the ColumnView the server sends: nothing here
// decides what to show — which rows, which chips, which hint — only how it
// looks. Clicks go back by id; keys go through the page (App).
//
// Everything a key does can also be done with a pointer, where the thing it
// acts on is: a click selects a row and a double click opens it; a blocked
// row's chip answers it (allow / deny); ⋯, a right-click or a long-press opens
// the row's menu (a sheet on touch); a swipe reveals allow / deny or delete;
// the header (Header.tsx) holds what doesn't depend on a row; forms carry
// their own submit / cancel, and a delete confirms on the row it deletes.
// All of it sends the same keys and clicks the keyboard would.

import { Fragment, useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { PopupLayer, Slide, jobEntries, subEntries, taskEntries, useRowGestures, type Popup, type Reveal } from './RowActions';
import type { Action, Click, ColumnView, Footer, FormOp, Item, JobItem, ModeView, SubItem, TaskItem } from '@/protocol';
import { RenameForm, WebForms } from './WebForms';
import { withClock } from './Clock';

interface Props {
  view: ColumnView | null;
  /** A tab switch is on its way: the rows are the old tab's (lib/predict). */
  loading?: boolean;
  /** The task an unanswered action acts on (lib/predict): drawn busy. */
  busy?: string | null;
  /** The column has the keyboard: show the selection and the caret. */
  focused: boolean;
  onClick(click: Click): void;
  onFocus(): void;
  /** An action-bar button (view.rs `Action`). */
  onAction(action: Action): void;
  /** A key, as if typed with the column focused (form and prompt buttons). */
  onKey(key: string, shift?: boolean): void;
  /** Something that takes typing was tapped: raise the on-screen keyboard. */
  onWantKeyboard(): void;
  /** A touch screen: long-press opens a sheet, rows swipe. */
  touch: boolean;
  /** An edit in one of the column's web forms (`FormOp`). */
  onForm(op: FormOp): void;
  /** Open the approval form of a schedule a task's agent asked for. */
  onApproval?(id: string): void;
  /** A form of the page's own (the secrets form) that owns the column. */
  pageForm?: ReactNode;
  /** ⋯ at the tab bar's right end (Header.tsx `MoreMenu`). */
  menu?: ReactNode;
  /** Drawn over the terminal: a × that puts it away. */
  onClose?(): void;
}

/** Keys and clicks, for the pieces below. */
interface Ctl {
  onClick(click: Click): void;
  onKey(key: string, shift?: boolean): void;
  onWantKeyboard(): void;
}

/** The modes a web form (WebForms) draws. Rename sits in the search box's place. */
const FORM_KINDS = ['create', 'add_repo', 'new_workspace', 'edit_repos', 'reject'] as const;
type FormMode = Extract<ModeView, { kind: (typeof FORM_KINDS)[number] }>;
const isForm = (m: ModeView): m is FormMode => (FORM_KINDS as readonly string[]).includes(m.kind);

/** A submitted form, followed until its job lands (3g): the jobs running
 * when it was submitted, the form as it was, and the job it started. A
 * create form is never followed: the new task's own row shows it. */
interface Tracking {
  known: Set<number>;
  snapshot: FormMode;
  jobId: number | null;
}

export function Column(props: Props) {
  const { view, focused, onClick, onFocus, onAction, onKey, onWantKeyboard } = props;
  const listRef = useRef<HTMLDivElement>(null);
  const [tracking, setTracking] = useState<Tracking | null>(null);

  // A submit closes the form on the server and starts a job: keep showing the
  // form, frozen, with that job's progress until it lands (or esc leaves it).
  // Not a new task's: its row is in the list at once, setting up, and the
  // list is free to move on to other tasks while it does.
  const sendForm = useCallback(
    (op: FormOp) => {
      if (op.op === 'submit' && view && isForm(view.mode) && view.mode.kind !== 'create') {
        setTracking({ known: new Set(view.jobs.map((j) => j.id)), snapshot: view.mode, jobId: null });
      }
      props.onForm(op);
    },
    [view, props],
  );
  useEffect(() => {
    if (!tracking || !view || isForm(view.mode)) return; // still open: refused, or not yet answered
    if (tracking.jobId == null) {
      const started = view.jobs.find((j) => !tracking.known.has(j.id));
      setTracking(started ? { ...tracking, jobId: started.id } : null);
    } else if (!view.jobs.some((j) => j.id === tracking.jobId)) {
      setTracking(null); // landed: the list (and its new row) again
    }
  }, [view, tracking]);
  const tracked = tracking?.jobId != null ? view?.jobs.find((j) => j.id === tracking.jobId) : undefined;

  // Keep the selected row in view as the cursor moves.
  useEffect(() => {
    const list = listRef.current;
    const sel = list?.querySelector<HTMLElement>('.sel');
    if (!list || !sel) return;
    // Measured on screen, not with offsetTop: a row sits inside its swipe
    // wrapper, which is what offsetTop would be relative to.
    const box = list.getBoundingClientRect();
    const row = sel.getBoundingClientRect();
    if (row.top < box.top) list.scrollTop -= box.top - row.top;
    else if (row.bottom > box.bottom) list.scrollTop += row.bottom - box.bottom;
  }, [view]);

  const mode = view?.mode ?? { kind: 'list' };
  const ctl: Ctl = { onClick, onKey, onWantKeyboard };
  // Keyed by the form's kind, so a new form starts with fresh inputs.
  const form = props.pageForm ? (
    props.pageForm
  ) : view && isForm(mode) ? (
      <WebForms key={mode.kind} mode={mode} status={view.status} send={sendForm} onKey={onKey} touch={props.touch} />
    ) : tracking && tracked ? (
      <WebForms
        key={`frozen-${tracking.snapshot.kind}`}
        mode={tracking.snapshot}
        status={null}
        send={() => {}}
        onKey={() => {}}
        touch={props.touch}
        progress={{ job: tracked, onLeave: () => setTracking(null) }}
      />
    ) : null;
  const [popup, setPopup] = useState<Popup | null>(null);
  const [reveal, setReveal] = useState<{ id: string; side: Reveal } | null>(null);
  const closePopup = useCallback(() => setPopup(null), []);

  // Leaving list mode (a form, a confirm) or a new list: nothing stays open.
  useEffect(() => {
    if (mode.kind !== 'list') {
      setPopup(null);
      setReveal(null);
    }
  }, [mode.kind]);

  const rows: RowCtl = {
    focused,
    touch: props.touch,
    confirming: mode.kind === 'confirm',
    busy: props.busy ?? null,
    onClick,
    onKey,
    onOpen: () => onAction('open'),
    act: (click, action) => {
      onClick(click);
      onAction(action);
    },
    openPopup: setPopup,
    onApproval: (id) => props.onApproval?.(id),
    reveal,
    setReveal: (id, side) => setReveal(side ? { id, side } : null),
  };

  return (
    <aside className="column" data-testid="column" onMouseDown={onFocus}>
      {view && (
        <>
          <div className="tabs">
            {view.tabs.map((t, i) => (
              <button
                key={t.label}
                type="button"
                className={t.active ? 'tab on' : 'tab'}
                onClick={() => onClick({ kind: 'tab', index: i })}
              >
                {t.label}
                {t.running > 0 && <span className="jobs"> [{t.running}]</span>}
              </button>
            ))}
            <span className="tabs-end">
              {props.menu}
              {props.onClose && (
                <button type="button" className="hbtn tclose" data-testid="column-close" title="hide the tasks (^w)" aria-label="hide the tasks" onClick={props.onClose}>
                  ×
                </button>
              )}
            </span>
          </div>
          {view.mode.kind === 'rename' ? (
            <RenameForm value={view.mode.buffer} status={view.status} send={props.onForm} touch={props.touch} />
          ) : (
            // A form owns the column (3c): no search box above it.
            !form && <SearchBox view={view} focused={focused} ctl={ctl} />
          )}
          {form ?? (
            <div className={props.loading ? 'list loading' : 'list'} ref={listRef} data-testid="list">
              {view.items.map((item, i) => (
                <ListItem key={itemKey(item, i)} item={item} first={i === 0} ctl={rows} />
              ))}
            </div>
          )}
          {/* A web form's buttons carry its keys; the terminal's hint line
              (space toggles, ←→ cycle) isn't how it works. */}
          {!form && view.mode.kind !== 'rename' && <FooterLine footer={view.footer} focused={focused} onKey={onKey} />}
          {mode.kind === 'help' && <Help view={view} scroll={mode.scroll} onKey={onKey} />}
        </>
      )}
      {!view && <div className="list" />}
      <PopupLayer popup={popup} onClose={closePopup} />
    </aside>
  );
}

/** What a row needs to act: select-then-press, the popup, the swipe state. */
interface RowCtl {
  focused: boolean;
  touch: boolean;
  /** A delete is waiting for y / n: the selected task row asks. */
  confirming: boolean;
  /** The task an unanswered action acts on. */
  busy: string | null;
  onClick(c: Click): void;
  onKey(key: string, shift?: boolean): void;
  onOpen(): void;
  /** Select with `click`, then press `action`'s key. */
  act(click: Click, action: Action): void;
  openPopup(p: Popup): void;
  /** The approval form of a schedule a task's agent asked for. */
  onApproval(id: string): void;
  reveal: { id: string; side: Reveal } | null;
  setReveal(id: string, side: Reveal): void;
}

/** The ⋯ button: a menu under it, right-aligned to it. */
function More({ on, onOpen }: { on: boolean; onOpen(at: { left: number; top: number }): void }) {
  return (
    <button
      type="button"
      className={on ? 'more on' : 'more'}
      aria-label="more actions"
      data-testid="more"
      onClick={(e) => {
        e.stopPropagation();
        const r = e.currentTarget.getBoundingClientRect();
        onOpen({ left: r.right - 218, top: r.bottom + 4 });
      }}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      ⋯
    </button>
  );
}

function SearchBox({ view, focused, ctl }: { view: ColumnView; focused: boolean; ctl: Ctl }) {
  const typing = focused && view.focus === 'search' && view.mode.kind === 'list';
  return (
    <div
      className={typing ? 'search typing' : 'search'}
      onClick={() => {
        ctl.onClick({ kind: 'search' });
        ctl.onWantKeyboard();
      }}
    >
      <span className="slash">/ </span>
      {view.filter ? <span>{view.filter}</span> : !typing && <span className="muted">filter</span>}
      {typing && <span className="caret" />}
    </div>
  );
}

function itemKey(item: Item, i: number): string {
  switch (item.kind) {
    case 'task':
      return `t:${item.id}`;
    case 'sub':
      return `s:${item.task}:${item.id}`;
    case 'header':
      return `h:${item.label}:${i}`;
    default:
      return `${item.kind}:${i}`;
  }
}

function ListItem({ item, first, ctl }: { item: Item; first: boolean; ctl: RowCtl }) {
  const { focused, onClick } = ctl;
  switch (item.kind) {
    case 'header':
      return (
        <div className={first ? 'group' : 'group gap'} style={{ color: item.color }}>
          <span>{withClock(item.label)}</span>
          {item.count != null && <span className="count">{item.count}</span>}
        </div>
      );
    case 'task':
      return <TaskRow task={item} ctl={ctl} />;
    case 'sub':
      return <SubRow sub={item} ctl={ctl} />;
    case 'repo':
      return (
        <div
          className={item.selected && focused ? 'row repo sel' : 'row repo'}
          onClick={() => onClick({ kind: 'item', pos: item.pos })}
        >
          <div className="line1">
            <span className="glyph" style={{ color: item.cloned ? 'var(--success)' : 'var(--idle)' }}>
              {item.cloned ? '✔' : '·'}
            </span>
            <span className="title">{item.name}</span>
          </div>
          <div className="line2 muted">{item.detail}</div>
        </div>
      );
    case 'job':
      return <JobRow job={item} ctl={ctl} />;
    case 'empty':
      return (
        <div className="empty">
          {item.lines.map((l, i) => (
            <div key={i} className="ln">
              {l}
            </div>
          ))}
        </div>
      );
  }
}

function TaskRow({ task, ctl }: { task: TaskItem; ctl: RowCtl }) {
  const select: Click = { kind: 'task', id: task.id };
  const act = (a: Action) => ctl.act(select, a);
  const reveal = ctl.reveal?.id === task.id ? ctl.reveal.side : null;
  const gesture = useRowGestures({
    left: ctl.touch && task.answerable,
    right: ctl.touch && !task.pending,
    reveal,
    setReveal: (side) => ctl.setReveal(task.id, side),
    onFullSwipe: () => act('approve'),
    onLongPress: (at) => sheet(at),
  });

  // Touch: the sheet, answers first; its header says what the task wants.
  function sheet(at?: { left: number; top: number }) {
    ctl.onClick(select);
    const waiting = task.status === 'blocked' || task.status === 'signaled';
    ctl.openPopup({
      at,
      entries: taskEntries(task, act, true, ctl.onApproval),
      head: {
        glyph: task.glyph,
        color: task.glyph_color,
        title: task.title,
        detail: [task.ws, task.age && (waiting ? `waiting ${task.age}` : task.age), task.reason?.label].filter(Boolean).join(' · '),
      },
    });
  }

  // Second line, in the TUI's priority order: what it wants from you, the
  // workspace, a non-default agent, the age, a run's chip. A permission it can
  // answer is a split chip: the answer sits on what it answers.
  const pieces: ReactNode[] = [];
  if (task.reason && task.answerable) {
    pieces.push(
      <span key="reason" className="split" data-testid="answer">
        <span className="s0" style={{ color: task.reason.fg, background: task.reason.bg }}>
          {withClock(task.reason.label)}
        </span>
        <button
          type="button"
          className="s1"
          title="approve (A)"
          onClick={(e) => {
            e.stopPropagation();
            act('approve');
          }}
          onDoubleClick={(e) => e.stopPropagation()}
        >
          ✓ allow
        </button>
        <button
          type="button"
          className="s2"
          title="deny (D)"
          onClick={(e) => {
            e.stopPropagation();
            act('deny');
          }}
          onDoubleClick={(e) => e.stopPropagation()}
        >
          ✕ deny
        </button>
      </span>,
    );
  } else if (task.reason && task.asks?.length) {
    // A schedule its agent asked to turn on: the answer is the form, which
    // shows what it would run before anything is turned on.
    const ask = task.asks[0];
    pieces.push(
      <span key="reason" className="split" data-testid="ask">
        <span className="s0" style={{ color: task.reason.fg, background: task.reason.bg }}>
          {withClock(task.reason.label)}
        </span>
        <button
          type="button"
          className="s1"
          title="read it, then approve or deny (A)"
          onClick={(e) => {
            e.stopPropagation();
            ctl.onApproval(ask);
          }}
          onDoubleClick={(e) => e.stopPropagation()}
        >
          review
        </button>
      </span>,
    );
  } else if (task.reason) {
    pieces.push(
      <span key="reason" className="chip" style={{ color: task.reason.fg, background: task.reason.bg }}>
        {withClock(task.reason.label)}
      </span>,
    );
  }
  pieces.push(
    <span key="ws" style={{ color: task.ws_color }}>
      {task.ws}
    </span>,
  );
  if (task.agent) pieces.push(<span key="agent" style={{ color: 'var(--info)' }}>{task.agent}</span>);
  if (task.pinned)
    pieces.push(
      <span key="pin" title="pinned: never swept">
        📌
      </span>,
    );
  if (task.age) pieces.push(<span key="age">{task.age}</span>);
  // A scheduled run's chip. No link chips: the sidebar lists the links.
  if (task.run) pieces.push(<span key="run" style={{ color: task.run.fg }}>{withClock(task.run.label)}</span>);

  const sel = task.selected && ctl.focused;
  // The delete prompt sits on the row it deletes (the selection).
  const confirming = ctl.confirming && task.selected;
  const menu = (at: { left: number; top: number }) =>
    ctl.touch ? sheet(at) : ctl.openPopup({ at, entries: taskEntries(task, act, false, ctl.onApproval) });
  const busy = ctl.busy === task.id;
  const cls = ['row', 'task', task.current && 'cur', (sel || confirming) && 'sel', confirming && 'conf', busy && 'busy']
    .filter(Boolean)
    .join(' ');

  return (
    <Slide
      offset={gesture.offset}
      dragging={gesture.dragging}
      left={
        <>
          <button type="button" className="ua ok" onClick={() => (ctl.setReveal(task.id, null), act('approve'))}>
            ✓ allow<span className="k">A</span>
          </button>
          <button type="button" className="ua no" onClick={() => (ctl.setReveal(task.id, null), act('deny'))}>
            ✕ deny<span className="k">D</span>
          </button>
        </>
      }
      right={
        <button type="button" className="ua del" onClick={() => (ctl.setReveal(task.id, null), act('delete'))}>
          delete…<span className="k">dd</span>
        </button>
      }
    >
      <div
        className={cls}
        data-testid="task"
        data-id={task.id}
        onClick={() => ctl.onClick(select)}
        onDoubleClick={ctl.onOpen}
        onContextMenu={(e) => {
          if (ctl.touch || task.pending) return; // touch: the long-press sheet
          e.preventDefault();
          ctl.onClick(select);
          menu({ left: e.clientX, top: e.clientY });
        }}
        {...gesture.handlers}
      >
        <div className="line1">
          <span className={task.pending || busy ? 'glyph spin' : 'glyph'} style={{ color: confirming ? 'var(--danger)' : task.glyph_color }}>
            {task.glyph}
          </span>
          <span className="title" style={{ color: sel || confirming ? 'var(--sel-text)' : task.title_color }}>
            {task.title}
          </span>
          {sel && !task.pending && !ctl.confirming && <More on={false} onOpen={menu} />}
        </div>
        <div className="line2">
          {pieces.map((p, i) => (
            <Fragment key={i}>
              {i > 0 && <span className="sep"> · </span>}
              {p}
            </Fragment>
          ))}
        </div>
        {confirming && (
          <>
            <div className="ctext">delete it and its worktrees? uncommitted work in them is lost.</div>
            <div className="inl" data-testid="confirm">
              <KeyPill label="delete" k="y" keyName="y" onKey={ctl.onKey} tone="no" big />
              <KeyPill label="keep" k="n / esc" keyName="n" onKey={ctl.onKey} tone="ghost" />
            </div>
          </>
        )}
      </div>
    </Slide>
  );
}

/** A button that presses a key, showing it: `delete y`, `save ⏎`. */
function KeyPill({
  label,
  k,
  keyName,
  onKey,
  tone,
  big,
}: {
  label: string;
  k: string;
  keyName: string;
  onKey(key: string): void;
  tone?: 'pri' | 'ok' | 'no' | 'ghost';
  big?: boolean;
}) {
  return (
    <button
      type="button"
      className={['pill', tone, big && 'big'].filter(Boolean).join(' ')}
      onClick={(e) => {
        e.stopPropagation();
        onKey(keyName);
      }}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      {label} <span className="k">{k}</span>
    </button>
  );
}

function SubRow({ sub, ctl }: { sub: SubItem; ctl: RowCtl }) {
  const select: Click = { kind: 'task', id: sub.task, sub: sub.id };
  const act = (a: Action) => ctl.act(select, a);
  const sel = sub.selected && ctl.focused;
  const menu = (at: { left: number; top: number }) => ctl.openPopup({ at, entries: subEntries(sub, act) });
  const gesture = useRowGestures({
    left: false,
    right: false,
    reveal: null,
    setReveal: () => {},
    onFullSwipe: () => {},
    onLongPress: (at) => {
      ctl.onClick(select);
      ctl.openPopup({ at, entries: subEntries(sub, act), head: { glyph: sub.glyph, color: sub.glyph_color, title: sub.label, detail: sub.extras.join(' · ') } });
    },
  });
  return (
    <div
      className={sel ? 'row sub sel' : 'row sub'}
      onClick={(e) => {
        e.stopPropagation();
        ctl.onClick(select);
      }}
      onDoubleClick={(e) => {
        e.stopPropagation();
        ctl.onOpen();
      }}
      onContextMenu={(e) => {
        if (ctl.touch) return;
        e.preventDefault();
        ctl.onClick(select);
        menu({ left: e.clientX, top: e.clientY });
      }}
      {...gesture.handlers}
    >
      <span className="glyph" style={{ color: sub.glyph_color }}>
        {sub.glyph}
      </span>
      <span className="sub-label" style={{ color: sel ? 'var(--sel-text)' : sub.finished ? 'var(--muted)' : 'var(--text)' }}>
        {sub.label}
        {sub.extras.length > 0 && <span className="muted"> · {sub.extras.join(' · ')}</span>}
      </span>
      {sel && <More on={false} onOpen={menu} />}
    </div>
  );
}

const STEP_GLYPH = { pending: '·', running: '◐', done: '✔', failed: '✗' } as const;
const STEP_COLOR = { pending: 'var(--idle)', running: 'var(--info)', done: 'var(--success)', failed: 'var(--danger)' } as const;

function JobRow({ job, ctl }: { job: JobItem; ctl: RowCtl }) {
  const select: Click = { kind: 'item', pos: job.pos };
  const entries = jobEntries(job, (a) => ctl.act(select, a));
  const sel = job.selected && ctl.focused;
  return (
    <div
      className={sel ? 'row job sel' : 'row job'}
      onClick={() => ctl.onClick(select)}
      onContextMenu={(e) => {
        if (entries.length === 0) return;
        e.preventDefault();
        ctl.onClick(select);
        ctl.openPopup({ at: { left: e.clientX, top: e.clientY }, entries });
      }}
    >
      <div className="line1">
        <span className="glyph" style={{ color: STEP_COLOR[job.state] }}>
          {STEP_GLYPH[job.state]}
        </span>
        <span className="title">{job.title}</span>
        {job.counter && <span className="muted"> {job.counter}</span>}
        {sel && entries.length > 0 && <More on={false} onOpen={(at) => ctl.openPopup({ at, entries })} />}
      </div>
      {job.state === 'running' && (
        <div className="progress">
          <div
            className={job.fraction == null ? 'bar marquee' : 'bar'}
            style={job.fraction == null ? undefined : { width: `${Math.round(job.fraction * 100)}%` }}
          />
        </div>
      )}
      {job.steps.map((s, i) => (
        <div key={i} className="step">
          <span style={{ color: STEP_COLOR[s.state] }}>{STEP_GLYPH[s.state]} </span>
          <span className={s.state === 'pending' ? 'muted' : undefined}>{s.label}</span>
          {s.note && <span className="muted"> {s.note}</span>}
        </div>
      ))}
      {job.transfer && <div className="step muted">{job.transfer}</div>}
      {job.outcome && (
        <div className="step" style={{ color: job.state === 'failed' ? 'var(--danger)' : 'var(--success)' }}>
          {job.outcome}
        </div>
      )}
    </div>
  );
}

// ── Footer and help ───────────────────────────────────────────────────────

function FooterLine({ footer, focused, onKey }: { footer: Footer; focused: boolean; onKey(key: string): void }) {
  switch (footer.kind) {
    case 'command':
      return (
        <div className="footer" data-testid="footer">
          <span className="accent bold">:</span>
          <span>{footer.text}</span>
          <span className="caret thin" />
          {footer.hint && <span className="muted">{'  ' + footer.hint}</span>}
          {footer.warn && <span className="warn">{'  ' + footer.warn}</span>}
          <span className="grow" />
          <KeyPill label="cancel" k="esc" keyName="Escape" onKey={onKey} tone="ghost" />
          <KeyPill label="run" k="⏎" keyName="Enter" onKey={onKey} tone="pri" />
        </div>
      );
    case 'confirm':
      // The question and its buttons are on the row being deleted; the
      // footer only echoes the keys.
      return (
        <div className="footer" data-testid="footer">
          <span className="muted">y delete · n keep</span>
        </div>
      );
    case 'message':
      return (
        <div className="footer success" data-testid="footer">
          {footer.text}
        </div>
      );
    case 'error':
      return (
        <div className="footer wrap danger" data-testid="footer">
          {footer.text}
        </div>
      );
    case 'hint':
      return (
        <div className="footer" data-testid="footer">
          {footer.tag && focused && <span className={footer.tag === 'INSERT' ? 'tag insert' : 'tag'}>{footer.tag}</span>}
          <span className="muted">{(footer.tag && focused ? ' ' : '') + footer.text}</span>
        </div>
      );
  }
}

function Help({ view, scroll, onKey }: { view: ColumnView; scroll: number; onKey(key: string): void }) {
  // The server keeps the scroll (j/k); a wheel or a swipe presses them. A tap
  // closes, as any other key does.
  const touchY = useRef<number | null>(null);
  const moved = useRef(false);
  const lines = (dy: number) => {
    const n = Math.trunc(dy / 18);
    for (let i = 0; i < Math.abs(n); i++) onKey(n > 0 ? 'j' : 'k');
    return n;
  };
  return (
    <div
      className="help"
      data-testid="help"
      onClick={() => {
        if (!moved.current) onKey('Escape');
        moved.current = false;
      }}
      onWheel={(e) => lines(e.deltaY)}
      onTouchStart={(e) => {
        touchY.current = e.touches[0].clientY;
        moved.current = false;
      }}
      onTouchMove={(e) => {
        if (touchY.current == null) return;
        const dy = touchY.current - e.touches[0].clientY;
        if (lines(dy) !== 0) {
          touchY.current = e.touches[0].clientY;
          moved.current = true;
        }
      }}
    >
      <div className="help-head">
        <span className="bright bold">keys</span>
        <button type="button" className="icon-btn" aria-label="close">
          ✕
        </button>
      </div>
      <div className="help-body">
        <div className="keys" style={{ transform: `translateY(calc(${-scroll} * var(--line)))` }}>
          {view.help.map((s) => (
            <Fragment key={s.section}>
              <div className="ksec">{s.section}</div>
              {s.keys.map(([k, a]) => (
                <Fragment key={k}>
                  <span className="kk">{k}</span>
                  <span>{a}</span>
                </Fragment>
              ))}
            </Fragment>
          ))}
        </div>
      </div>
      <div className="muted">{view.footer.text}</div>
    </div>
  );
}
