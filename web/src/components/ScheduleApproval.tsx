'use client';

// A schedule an agent added (or asked to turn on), waiting for a person: the
// page's form in the column's place, as the secrets form is. An agent can
// write a schedule but never start one — `tenx schedule add` without a
// terminal saves it paused with a request beside it — so this is where a
// person reads what it would do, every time, unattended, and turns it on or
// leaves it off (`POST /schedules/answer`). The answer carries the hash of
// the text shown: a file that changed since is refused, so nothing is
// approved that wasn't read. The iOS app shows this page, so the form is
// the app's too.

import { useEffect, useRef, useState } from 'react';
import { apiUrl } from '@/lib/api';
import type { ApprovalView } from '@/protocol';

interface Props {
  /** The schedule, `<workspace>/<name>`. */
  id: string;
  /** What the view lists now: `undefined` while it is not there (answered
   * elsewhere, or no view yet). */
  approval: ApprovalView | undefined;
  /** A view has arrived, so a missing approval is an answered one. */
  loaded: boolean;
  /** A touch screen: the form takes no focus (a keyboard shows only in a tap). */
  touch?: boolean;
  /** Closed: with what happened, when something did. */
  onClose(outcome?: string): void;
}

type Answer = 'approve' | 'deny';

export async function answerApproval(id: string, answer: Answer, hash: string): Promise<void> {
  const res = await fetch(apiUrl('/schedules/answer'), {
    method: 'POST',
    credentials: 'include',
    body: JSON.stringify({ id, answer, hash }),
    headers: { 'content-type': 'application/json' },
  });
  if (!res.ok) throw new Error((await res.text()) || `failed: ${res.status}`);
}

export function ScheduleApproval({ id, approval: live, loaded, touch, onClose }: Props) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<Answer | null>(null);
  // The version the person reads: kept as first shown, so an agent's change
  // while the form is open never slips in under the reader's approval. A
  // newer one is offered, and Approve waits until it is shown.
  const [read, setRead] = useState<ApprovalView | undefined>(live);
  useEffect(() => {
    if (!read && live) setRead(live);
  }, [read, live]);
  const a = live && read;
  const changed = !!a && !!live && live.hash !== a.hash;
  // Keys go to the form, not the column behind it (⏎ approves, esc closes).
  const ref = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (!touch) ref.current?.focus();
  }, [touch]);
  // On in its file without any agent asking: someone wrote it so.
  const unasked = !!a && !a.asked;

  const send = async (answer: Answer) => {
    if (!a || busy || (answer === 'approve' && changed)) return;
    setBusy(answer);
    setError(null);
    try {
      await answerApproval(id, answer, a.hash);
      onClose(answer === 'approve' ? `schedule ${a.title} is on — next run ${a.next ?? 'never'}` : `schedule ${a.title} stays off`);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <form
      ref={ref}
      tabIndex={-1}
      className="wf webform"
      data-testid="approval-form"
      onSubmit={(e) => {
        e.preventDefault();
        void send('approve');
      }}
      onKeyDown={(e) => {
        // ⏎ on the form itself (it holds the focus, and has no field to
        // submit from); on a button it presses that button.
        if (e.key === 'Enter' && e.target === e.currentTarget) {
          e.preventDefault();
          void send('approve');
          return;
        }
        if (e.key === 'Escape') {
          e.preventDefault();
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <div className="wf-top">
        <span className="wf-title">schedule{a ? ` · ${a.title}` : ''}</span>
        <span className="grow" />
        <button type="button" className="wf-x" aria-label="cancel" onClick={() => onClose()}>
          ✕
        </button>
      </div>
      <fieldset className="wf-scroll" disabled={busy !== null}>
        {changed && (
          <div className="wf-sec wf-err" role="alert" data-testid="approval-changed">
            The schedule changed while this form was open.{' '}
            <button type="button" className="wf-btn ghost" onClick={() => setRead(live)}>
              show the new version
            </button>
          </div>
        )}
        {!a && <div className="wf-sec wf-hint">{loaded ? 'nothing waits for approval here any more' : 'loading…'}</div>}
        {a && (
          <>
            <section className="wf-sec">
              <div className="wf-ask">
                {unasked ? (
                  <>
                    This schedule&apos;s file says on, but not as you approved it: it is new, or changed since — an
                    agent may have written it. It stays off until you approve it; deny pauses it.
                  </>
                ) : (
                  <>
                    {a.asked_by ? (
                      <>
                        The agent in <span className="bright">{a.asked_by.title}</span> asks to run this on its own
                      </>
                    ) : (
                      'An agent asks to run this on its own'
                    )}
                    , with nobody watching. It stays off until you approve it.
                  </>
                )}
              </div>
              {a.why && <div className="wf-hint">why: {a.why}</div>}
              <div className="wf-hint">
                {unasked ? 'changed' : 'asked'} {a.age} ago ·{' '}
                <span style={{ color: a.ws_color }}>{a.ws}</span>
              </div>
            </section>
            <section className="wf-sec">
              <div className="wf-cap">
                <span>WHEN</span>
                <span className="wf-aside">{a.next ? `first run ${a.next}` : 'never'}</span>
              </div>
              <div className="bright" data-testid="approval-when">
                {a.when}
              </div>
            </section>
            <section className="wf-sec">
              <div className="wf-cap">
                <span>WHAT EACH RUN IS ASKED</span>
              </div>
              <pre className="wf-pre" data-testid="approval-prompt">
                {a.prompt}
              </pre>
            </section>
            <section className="wf-sec">
              <div className="wf-cap">
                <span>WHERE IT RUNS</span>
              </div>
              <div className="wf-hint">
                {a.target ? `sent to the task ${a.target}` : `a new task each time${a.repos ? `, repos: ${a.repos.join(', ') || 'none'}` : ', all repos'}`}
                {a.agent && ` · ${a.agent}`}
                {a.timeout && ` · stopped after ${a.timeout}`}
              </div>
              {a.secrets.length > 0 && <div className="wf-hint">secrets: {a.secrets.join(', ')}</div>}
            </section>
            <section className="wf-sec">
              <div className="wf-cap">
                <span>ALLOWED WITHOUT ASKING</span>
              </div>
              {a.agent_args ? (
                <pre className="wf-pre" data-testid="approval-args">
                  {a.agent_args}
                </pre>
              ) : (
                <div className="wf-hint">nothing extra: a run stops at its first permission prompt</div>
              )}
            </section>
            <details className="wf-sec">
              <summary className="wf-hint">the file, as written</summary>
              <pre className="wf-pre">{a.text}</pre>
            </details>
          </>
        )}
      </fieldset>
      {error && (
        <div className="wf-err wf-err-bar" role="alert" data-testid="form-error">
          {error}
        </div>
      )}
      <div className="wf-bar">
        <button type="button" className="wf-btn ghost" disabled={!a || busy !== null} onClick={() => void send('deny')}>
          {busy === 'deny' ? 'Denying…' : 'Deny'}
        </button>
        <button type="submit" className="wf-btn pri" disabled={!a || changed || busy !== null}>
          {busy === 'approve' ? 'Turning on…' : 'Approve'} <span className="k">⏎</span>
        </button>
      </div>
    </form>
  );
}
