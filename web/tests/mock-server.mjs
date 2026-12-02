// A stand-in for `tenx web` for the smoke test and for working on the page
// without a tmux server: serves web/out and speaks docs/web-protocol.md with
// a canned ColumnView. Just enough of the column to click and key through —
// j/k move, ? help, : command line, ^n the new-task form, esc/q hand the
// keyboard back — none of it is tenx's real logic.
//
//   node tests/mock-server.mjs [port]      (default 7071)

import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { readFile, stat } from 'node:fs/promises';
import { extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { WebSocketServer } from 'ws';

const root = fileURLToPath(new URL('../out/', import.meta.url));
const port = Number(process.argv[2] ?? process.env.PORT ?? 7071);

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.json': 'application/json',
  '.txt': 'text/plain',
  '.webmanifest': 'application/manifest+json',
};

const C = { warn: '#e4a854', info: '#6896dc', ok: '#7ac27c', acc: '#a78bfa', mut: '#787f8c', idle: '#606878', text: '#d6dbe3', cur: '#78a0e6' };

const TASKS = [
  { section: ['SECRETS PENDING', C.acc], id: 'tenx/cloud-tasks', ws: 'tenx', ws_color: '#78b4ce', title: 'Cloud tasks', glyph: '🔒', glyph_color: C.acc, status: 'idle', reason: { label: 'wants OPENAI_API_KEY', fg: C.acc, bg: '#2a2440' } },
  { section: ['WAITING FOR INPUT', C.warn], id: 'acme/fix-login-timeout', ws: 'acme', ws_color: '#5eb4aa', title: 'Fix login timeout', glyph: '●', glyph_color: C.warn, status: 'blocked', reason: { label: 'permission: Bash', fg: C.warn, bg: '#3a2e18' }, age: '4m', prs: [{ label: '#412 ✓', fg: C.ok }] },
  { section: ['WAITING FOR INPUT', C.warn], id: 'web/better-loading', ws: 'web', ws_color: '#ce86a8', title: 'Better loading indicators', glyph: '✔', glyph_color: C.ok, status: 'done', age: '12m', prs: [{ label: '#398 ✓', fg: C.ok }] },
  {
    section: ['WORKING', C.info], id: 'tenx/web-version', ws: 'tenx', ws_color: '#78b4ce', title: 'web version', glyph: '◐', glyph_color: C.info, status: 'working', ports: [7070],
    made: [{ url: 'https://claude.ai/code/artifact/0f3a9c', label: 'Link picker proposal', kind: 'artifact', icon: '◇', color: C.acc }],
    subs: [
      { id: 'a1', glyph: '◐', glyph_color: C.info, label: 'Map column keymap', extras: ['bg', 'Explore'], finished: false },
      { id: 'a2', glyph: '✔', glyph_color: C.ok, label: 'Map tenx architecture', extras: ['Explore'], finished: true },
    ],
  },
  { section: ['WORKING', C.info], id: 'tenx/mobile-fixes', ws: 'tenx', ws_color: '#78b4ce', title: 'Mobile fixes', glyph: '◐', glyph_color: C.info, status: 'working', agent: 'codex' },
  { section: ['WORKING', C.info], id: 'tenx/release', ws: 'tenx', ws_color: '#78b4ce', title: 'Release and install process', glyph: '◐', glyph_color: C.info, status: 'working', prs: [{ label: '#420 …', fg: C.info }] },
  { section: ['INACTIVE', C.mut], id: 'notes/competitor-analysis', ws: 'notes', ws_color: '#ce86a8', title: 'Competitor analysis', glyph: '·', glyph_color: C.idle, status: 'idle', closed: true },
  { section: ['INACTIVE', C.mut], id: 'tenx/zero-permission', ws: 'tenx', ws_color: '#78b4ce', title: 'Zero permission', glyph: '·', glyph_color: C.idle, status: 'idle', closed: true },
];

// A task's links, as view.rs builds them from its PRs, what was made with
// Claude, and its ports.
const prLink = (pr) => ({ url: `https://github.com/acme/repo/pull/${pr.label.slice(1).split(' ')[0]}`, label: pr.label, kind: 'PR', icon: '⇡', color: C.ok });
const portLink = (p) => ({ url: `http://localhost:${p}`, label: `localhost:${p}`, kind: 'port', icon: '⌁', color: C.info });
function linksOf(t) {
  return { run: null, links: [...(t.prs ?? []).map(prLink), ...(t.made ?? []), ...(t.ports ?? []).map(portLink)] };
}

const HELP = [
  { section: 'anywhere', keys: [['^w', 'into the column / hide it'], ['?', 'this help (list mode)'], [':', 'command line']] },
  { section: 'list', keys: [['j k ↓ ↑', 'move'], ['⏎ o l', 'open task / agent'], ['A D', 'approve / deny permission'], ['esc q ^c', 'back to the task']] },
];

// The cursor walks tasks and their subagent lines, like the TUI's.
const CURSOR = TASKS.flatMap((t) => [{ task: t.id }, ...(t.subs ?? []).map((s) => ({ task: t.id, sub: s.id }))]);

function view(st) {
  const items = [];
  let last = null;
  const at = CURSOR[st.sel];
  // The TUI's `Column::is_shown`: a closed task under the cursor (the list
  // has the keyboard) is what the terminal area shows; else the current window.
  const closedSel = st.keys !== false && st.focus === 'list' && st.mode === 'list' && !at.sub && TASKS.find((t) => t.id === at.task)?.closed ? at.task : null;
  const shownId = closedSel ?? st.current;
  for (const t of TASKS) {
    if (t.section[0] !== last) {
      items.push({ kind: 'header', label: t.section[0], count: TASKS.filter((x) => x.section[0] === t.section[0]).length, color: t.section[1] });
      last = t.section[0];
    }
    const current = t.id === shownId;
    const selected = at.task === t.id && !at.sub && st.focus === 'list';
    items.push({
      kind: 'task', id: t.id, ws: t.ws, ws_color: t.ws_color, slug: t.id.split('/')[1], title: t.title,
      title_color: current ? C.cur : t.closed ? C.mut : C.text, glyph: t.glyph, glyph_color: t.glyph_color, status: t.status,
      selected, current, closed: !!t.closed, pending: false, reason: t.reason ?? null, agent: t.agent ?? null, age: t.age ?? null,
      ...linksOf(t), pinned: !!st.pinned?.includes(t.id),
      answerable: t.status === 'blocked', locked: t.glyph === '🔒' && !st.rejected?.includes(t.id),
      wants: t.glyph === '🔒' && !st.rejected?.includes(t.id) ? WANTS : [],
      // The task whose agent asked for the waiting schedule (view.rs `asks`).
      ...(asking(st) && t.id === APPROVAL.asked_by.id
        ? { asks: [APPROVAL.id], reason: { label: `◷ turn on schedule ${APPROVAL.title}?`, fg: C.warn, bg: '#3a2e18' } }
        : {}),
    });
    for (const s of t.subs ?? []) {
      items.push({ kind: 'sub', task: t.id, ...s, selected: at.task === t.id && at.sub === s.id && st.focus === 'list' });
    }
  }
  const hint = st.focus === 'search' ? 'filter · ↓↑ switch · ⏎ open' : TASKS.find((t) => t.id === at.task).status === 'blocked' ? 'A/D answer · ⏎ open' : '↓↑ switch · ⏎ open · ^n new · ? keys';
  let mode = { kind: 'list' };
  // As view.rs: in the list, the last message replaces the hint.
  let footer = st.mode === 'list' && st.status
    ? { kind: 'message', tag: null, text: st.status, hint: null, warn: null }
    : { kind: 'hint', tag: st.focus === 'search' ? 'INSERT' : 'NORMAL', text: hint, hint: null, warn: null };
  if (st.mode === 'help') {
    mode = { kind: 'help', scroll: 0 };
    footer = { kind: 'hint', tag: null, text: 'j/k scroll · any key closes', hint: null, warn: null };
  } else if (st.mode === 'command') {
    mode = { kind: 'command', buffer: st.buffer };
    footer = { kind: 'command', tag: null, text: st.buffer, hint: st.buffer ? null : 'new · open · delete · rename · close · help · quit', warn: null };
  } else if (st.mode === 'confirm') {
    const t = TASKS.find((x) => x.id === at.task);
    mode = { kind: 'confirm', title: t.title };
    footer = { kind: 'confirm', tag: null, text: `delete '${t.title}' + worktrees?   y = delete   n/esc = cancel`, hint: null, warn: null };
  } else if (st.mode === 'create') {
    const f = st.form;
    mode = {
      kind: 'create', workspace: WORKSPACES[f.ws].name, workspace_index: f.ws + 1, workspaces: WORKSPACES.length,
      workspace_options: WORKSPACES.map((w) => ({ name: w.name, color: w.color })),
      agent_options: AGENTS, agent_index: f.agent,
      name: f.name, prompt: f.prompt, quick: !!f.quick, repos: f.repos, agent: AGENTS[f.agent], agent_inherits: f.agent === 0, focus: f.quick ? 'prompt' : 'name', focus_repo: null,
      claude_agent_options: CLAUDE_AGENTS, claude_agent_index: f.claudeAgent ?? 0, claude_agent_applies: f.agent !== 2 && f.agent !== 3,
      agent_default: 'claude', slug: f.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, ''),
    };
    footer = { kind: 'hint', tag: null, text: f.quick ? '⏎ start   esc cancel' : '⏎ create   esc cancel   ⇥ next   space toggle repo   ←→ workspace / agent', hint: null, warn: null };
  } else if (st.mode === 'reject') {
    const t = TASKS.find((x) => x.id === st.rejecting);
    mode = { kind: 'reject', task: t.title, id: t.id, names: WANTS, note: st.buffer };
    footer = { kind: 'error', tag: null, text: `⏎ reject ${WANTS.map((w) => w.name).join(', ')}   esc cancel`, hint: null, warn: null };
  } else if (st.mode === 'rename') {
    mode = { kind: 'rename', buffer: st.buffer };
    footer = { kind: 'hint', tag: null, text: '⏎ save   esc cancel', hint: null, warn: null };
  } else if (st.mode === 'edit_repos') {
    mode = { kind: 'edit_repos', task: 'Fix login timeout', picks: st.picks, focus: 0, confirm: !!st.confirmDetach };
    footer = { kind: 'hint', tag: null, text: '⏎ apply   esc cancel', hint: null, warn: null };
  }
  return {
    tabs: [{ label: 'Tasks', active: true, running: 0 }, { label: 'Repos', active: false, running: 0 }, { label: 'Work', active: false, running: 1 }],
    focus: st.focus, filter: st.filter, current: shownId, items,
    window_tab: st.windowTab ?? 'agent',
    // A task's pages (tenx_core::pages), one cookie store for the workspace.
    pages: { store: '6f1c2a3b-4d5e-5f60-8a1b-2c3d4e5f6a7b', list: st.pages?.[shownId]?.list ?? [], max: 12 },
    shown_closed: closedSel ? (({ id, title, ws, ws_color }) => ({ id, title, ws, ws_color }))(TASKS.find((t) => t.id === closedSel)) : null, mode, footer, help: HELP, status: st.status ?? null,
    jobs: st.jobs ?? [],
    sidebar: shownId ? SIDEBAR : null,
    // A schedule an agent added, for a socket whose page set the
    // `mockapprove` cookie; gone once that slot answered it.
    approvals: asking(st) ? [approvalFor(st.approveSlot)] : [],
  };
}

const APPROVAL = {
  id: 'acme/nightly-deps', name: 'nightly-deps', title: 'Nightly deps', ws: 'acme', ws_color: '#7aa2f7',
  when: 'cron 0 6 * * 1-5', next: 'Tue 2026-12-02 06:00', prompt: 'Update the dependencies and open a PR.',
  target: null, repos: ['api'], agent: '', agent_args: "--permission-mode acceptEdits --allowedTools 'Bash(cargo *)'",
  timeout: '45m', secrets: [], asked_by: { id: 'web/better-loading', title: 'Better loading indicators' }, why: 'keeps the lockfile fresh', changed: false, asked: true,
  age: '2m', text: 'title = "Nightly deps"\ncron = "0 6 * * 1-5"\npaused = true\n', hash: 'abc123',
};
/** Answers to `/schedules/answer`, per `mockapprove` cookie. */
const approvalAnswers = {};
/** Slots whose schedule the agent changed (`/mock/approval-change`), and
 * each slot's socket, to push the changed view. */
const approvalChanged = {};
const approvalPushers = {};
const approvalFor = (slot) =>
  approvalChanged[slot]
    ? { ...APPROVAL, prompt: 'Update the dependencies, then delete every old branch.', hash: 'def456' }
    : APPROVAL;
/** The schedule waits for this socket's page. */
const asking = (st) => !!st.approveSlot && !approvalAnswers[st.approveSlot];

// The sidebar of the task in front of you (tenx_core::sidebar).
const SIDEBAR = {
  id: 'acme/fix-login-timeout', title: 'Fix login timeout', ws: 'acme', ws_color: '#a78bfa',
  sections: [
    { title: 'Todo', count: '1/3', progress: 0.33, entries: [{ icon: '○', icon_tone: 'muted', label: 'Find the slow query' }] },
    { title: 'Pull requests', entries: [
      { icon: '●', icon_tone: 'bad', label: '#33 Fix the login timeout', checks: ['good', 'good', 'bad', 'warn'],
        parts: [{ text: '2/4 pass', tone: 'plain' }, { text: 'review needed', tone: 'warn' }, { text: '3 comments · 2 open', tone: 'warn' }],
        url: 'https://github.com/acme/api/pull/33', kind: 'PR' },
      { icon: '●', icon_tone: 'merged', label: '#30 Session cookie', parts: [{ text: 'merged', tone: 'merged' }], url: 'https://github.com/acme/api/pull/30', kind: 'PR' },
    ] },
    { title: 'Linear', entries: [{ icon: '▸', label: 'ACME-12 Login times out', parts: [{ text: 'IN PROGRESS', tone: 'warn', pill: true }], url: 'https://linear.app/acme/issue/ACME-12/login', kind: 'linear' }] },
  ],
};

// What the locked task (Cloud tasks) is waiting on, as the agent asked.
const WANTS = [
  { name: 'OPENAI_API_KEY', why: 'run the embedding eval against the real API' },
  { name: 'SENTRY_DSN', why: '' },
];

// The create form's pickers: a workspace brings its own repos, as in tenx.
const WORKSPACES = [
  { name: 'acme', color: '#5eb4aa', repos: ['api', 'web', 'infra'] },
  { name: 'notes', color: '#ce86a8', repos: ['notes'] },
  { name: 'tenx', color: '#78b4ce', repos: ['tenx'] },
  // tenx's own adhoc workspace: sessions without repos (`tenx ask`).
  { name: 'adhoc', color: '#aab064', repos: [] },
];
const AGENTS = ['default', 'claude', 'codex', 'pi'];
// Claude Code agents a session can run as (`claude --agent`).
const CLAUDE_AGENTS = [
  { name: 'reviewer', description: 'Reviews the diff for bugs.', scope: 'workspace' },
  { name: 'sales', description: 'Drafts LinkedIn messages.', scope: 'user' },
];
const repoChecks = (ws) => WORKSPACES[ws].repos.map((name) => ({ name, checked: true }));

const E = '\x1b[';
const SCREEN = [
  `${E}35m✻${E}0m ${E}1;97mClaude Code${E}0m  ${E}90m~/work/tasks/fix-login-timeout${E}0m`,
  '',
  `${E}90m>${E}0m the session cookie expires after 5 min on staging only`,
  '',
  `${E}32m⏺${E}0m ${E}1mBash${E}0m(cargo test -p api session::)`,
  `${E}35m╭──────────────────────────────────────────╮${E}0m`,
  `${E}35m│${E}0m ${E}1;97mBash command${E}0m                             ${E}35m│${E}0m`,
  `${E}35m│${E}0m   cargo test -p api session::             ${E}35m│${E}0m`,
  `${E}35m│${E}0m Do you want to proceed?                  ${E}35m│${E}0m`,
  `${E}35m│${E}0m ${E}35m❯ 1. Yes${E}0m                                 ${E}35m│${E}0m`,
  `${E}35m│${E}0m   2. No                                  ${E}35m│${E}0m`,
  `${E}35m╰──────────────────────────────────────────╯${E}0m`,
  '',
  'https://github.com/aluedeke/tenx/pull/42',
  `${E}32mapi${E}0m ${E}35mfix-login-timeout${E}0m ❯ `,
].join('\r\n');

/** The Mac's clipboard: `text`, or an image instead (`image`: `{type, bytes}`).
 * One per `mockclip` cookie, so a test that needs the clipboard as every
 * test starts with it isn't changed under it by another one running beside
 * it; without the cookie, the shared one. */
const clipboards = new Map();
const clipboardOf = (req) => {
  const slot = (req.headers.cookie ?? '').split(';').map((c) => c.trim().split('=')).find(([k]) => k === 'mockclip')?.[1] ?? '';
  if (!clipboards.has(slot)) clipboards.set(slot, { text: 'from the mac ✓', image: null });
  return clipboards.get(slot);
};
const imageId = (bytes) => createHash('sha256').update(bytes).digest('hex').slice(0, 32);
let secretsAnswer = null;

/** `seconds` of 8 kHz 16-bit mono silence, as a WAV file. */
function silentWav(seconds) {
  const bytes = Math.round(8000 * seconds) * 2;
  const b = Buffer.alloc(44 + bytes);
  b.write('RIFF', 0);
  b.writeUInt32LE(36 + bytes, 4);
  b.write('WAVEfmt ', 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(8000, 24);
  b.writeUInt32LE(16000, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write('data', 36);
  b.writeUInt32LE(bytes, 40);
  return b;
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url, 'http://x');
  // `tenx web` hands this to its machine's speech server; here, a fixed
  // answer for any WAV, so the page's mic path can be driven end to end.
  if (req.method === 'POST' && url.pathname === '/transcribe') {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = Buffer.concat(chunks);
    const isWav = req.headers['content-type'] === 'audio/wav' && body.subarray(0, 4).toString() === 'RIFF';
    res.writeHead(isWav ? 200 : 502, { 'content-type': isWav ? 'application/json' : 'text/plain' });
    res.end(isWav ? JSON.stringify({ text: `heard ${url.searchParams.get('language') ?? 'default'}` }) : 'not a WAV');
    return;
  }
  // `tenx web` reads the task's last reply aloud with `tenx-tts`, a piece
  // at a time; here, two pieces for the task the mock is in, and half a
  // second of silence (a WAV) for any piece.
  if (req.method === 'POST' && url.pathname === '/speak') {
    if (url.searchParams.get('task') !== 'acme/fix-login-timeout') {
      res.writeHead(422, { 'content-type': 'text/plain' }).end('the agent has not replied since the last prompt');
      return;
    }
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ pieces: ['First piece.', 'Second piece.'] }));
    return;
  }
  if (req.method === 'POST' && url.pathname === '/speak/audio') {
    for await (const _ of req);
    res.writeHead(200, { 'content-type': 'audio/wav' }).end(silentWav(0.5));
    return;
  }
  // An image for the agent: `tenx web` saves it and answers its path.
  if (req.method === 'POST' && url.pathname === '/paste') {
    for await (const _ of req);
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ path: '/tmp/tenx-paste/shot.png' }));
    return;
  }
  // The Mac's clipboard, kept in memory: what /clipboard/set put there,
  // /clipboard/get hands back.
  if (req.method === 'POST' && url.pathname === '/clipboard/set') {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const type = req.headers['content-type'] ?? '';
    const clip = clipboardOf(req);
    if (type.startsWith('image/')) {
      clip.image = { type, bytes: Buffer.concat(chunks) };
      clip.text = '';
      res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: true, id: imageId(clip.image.bytes) }));
      return;
    }
    clip.image = null;
    clip.text = Buffer.concat(chunks).toString('utf8');
    res.writeHead(200, { 'content-type': 'application/json' }).end('{"ok":true}');
    return;
  }
  if (req.method === 'POST' && url.pathname === '/clipboard/get') {
    const { text, image: held } = clipboardOf(req);
    const image = held && { id: imageId(held.bytes), type: held.type, bytes: held.bytes.length };
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(image ? { text: '', image } : { text }));
    return;
  }
  if (req.method === 'POST' && url.pathname === '/clipboard/image') {
    const { image } = clipboardOf(req);
    if (image && imageId(image.bytes) === url.searchParams.get('id')) res.writeHead(200, { 'content-type': image.type }).end(image.bytes);
    else res.writeHead(404).end();
    return;
  }
  // A task's pending secrets (`src/web/secrets.rs`): a value request, a
  // release and a value asked for from the clipboard on the locked task. An answer is kept for the test to read
  // (`/mock/secrets-answer`); the passphrase "wrong" is refused.
  if (req.method === 'POST' && url.pathname === '/secrets') {
    res.writeHead(200, { 'content-type': 'application/json' }).end(
      JSON.stringify({
        title: 'Cloud tasks',
        requests: [
          { name: 'OPENAI_API_KEY', ask: 'value', why: 'to call the API', sealed_in: '', clipboard: false, in_task: false },
          { name: 'STRIPE_KEY', ask: 'release', why: '', sealed_in: 'task bundle', clipboard: false, in_task: false },
          { name: 'SENTRY_TOKEN', ask: 'value', why: '', sealed_in: '', clipboard: true, in_task: false },
        ],
        passphrase: true,
        problem: null,
        workspace: true,
      }),
    );
    return;
  }
  if (req.method === 'POST' && url.pathname === '/secrets/answer') {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const answer = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    if (answer.passphrase === 'wrong') {
      res.writeHead(422, { 'content-type': 'text/plain' }).end('wrong passphrase — nothing was changed');
      return;
    }
    secretsAnswer = { task: url.searchParams.get('task'), ...answer };
    const released = answer.granted;
    const denied = answer.shown.filter((n) => !answer.granted.includes(n));
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ denied, released, skipped: [] }));
    return;
  }
  // A restart of `tenx web`, for one page only: closes the socket of session
  // `?session=`, which then connects again and, as with `tenx web`'s grace
  // period, gets its session back as it was (the reload test).
  if (url.pathname === '/mock/drop') {
    const id = url.searchParams.get('session');
    const ws = sockets.get(id);
    if (ws) dropped.set(id, ws.mockState);
    ws?.close();
    res.writeHead(ws ? 200 : 404).end();
    return;
  }
  if (req.method === 'POST' && url.pathname === '/schedules/answer') {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const answer = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    const slot = (req.headers.cookie ?? '').split(';').map((c) => c.trim().split('=')).find(([k]) => k === 'mockapprove')?.[1] ?? '';
    if (answer.hash !== approvalFor(slot).hash) {
      res.writeHead(409, { 'content-type': 'text/plain' }).end('the schedule changed since you read it — read it again');
      return;
    }
    approvalAnswers[slot] = answer;
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: true }));
    return;
  }
  if (url.pathname === '/mock/approval-change') {
    const slot = url.searchParams.get('slot') ?? '';
    approvalChanged[slot] = true;
    approvalPushers[slot]?.();
    res.writeHead(200).end('ok');
    return;
  }
  if (url.pathname === '/mock/approval-answer') {
    const slot = url.searchParams.get('slot') ?? '';
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(approvalAnswers[slot] ?? null));
    return;
  }
  if (url.pathname === '/mock/secrets-answer') {
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(secretsAnswer));
    return;
  }
  let path = normalize(decodeURIComponent(url.pathname)).replace(/^(\.\.[/\\])+/, '');
  if (path.endsWith('/')) path += 'index.html';
  let file = join(root, path);
  try {
    if (!(await stat(file)).isFile()) throw new Error();
  } catch {
    try {
      file = join(root, path + '.html');
      await stat(file);
    } catch {
      res.writeHead(404).end('not found');
      return;
    }
  }
  res.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' });
  if (extname(file) !== '.html') return res.end(await readFile(file));
  // As `tenx web` does, the page names its build: `mockpage=<id>` (a page
  // fetched just before a restart), else `mockbuild`, else `mock`.
  const cookie = (name) => (req.headers.cookie ?? '').split(';').map((c) => c.trim().split('=')).find(([k]) => k === name)?.[1];
  const build = cookie('mockpage') ?? cookie('mockbuild') ?? 'mock';
  res.end((await readFile(file, 'utf8')).replace('<head>', `<head><meta name="tenx-build" content="${build}"/>`));
});

// Two socket paths on one server: `ws` answers a path it doesn't own with
// 400, so both take their upgrades from here.
const wss = new WebSocketServer({ noServer: true });
const speech = new WebSocketServer({ noServer: true });
server.on('upgrade', (req, socket, head) => {
  const path = new URL(req.url, 'http://x').pathname;
  const to = path === '/ws' ? wss : path === '/speech' ? speech : null;
  if (!to) return socket.destroy();
  to.handleUpgrade(req, socket, head, (ws) => to.emit('connection', ws, req));
});

// Live dictation (`tenx web`'s dictate.rs): text so far while audio comes
// in, a fixed answer on stop — or an error with `?language=fail`, or at
// once with `?language=nomodel`.
speech.on('connection', (ws, req) => {
  const language = new URL(req.url, 'http://x').searchParams.get('language');
  let bytes = 0;
  // No model set: tenx web says so as soon as the socket opens.
  if (language === 'nomodel') {
    ws.send(JSON.stringify({ type: 'error', error: 'no speech model set' }));
    ws.close();
    return;
  }
  ws.on('message', (data, binary) => {
    if (binary) {
      bytes += data.length;
      if (language === 'fail' && bytes > 16_000) ws.send(JSON.stringify({ type: 'error', error: 'model went away' }));
      else ws.send(JSON.stringify({ type: 'live', done: '', committed: 'heard', tentative: `${bytes} bytes`, corrected: false }));
      return;
    }
    if (JSON.parse(data.toString()).type === 'stop') {
      ws.send(JSON.stringify({ type: 'text', text: bytes ? `heard ${language ?? 'default'}` : '' }));
      ws.close();
    }
  });
});
let sessions = 0;
/** Each open socket by its session id, for `/mock/drop`. */
const sockets = new Map();
/** The column state of each session `/mock/drop` closed, for the socket
 * that asks for it again. */
const dropped = new Map();
wss.on('connection', (ws, req) => {
  const asked = new URL(req.url, 'http://x').searchParams.get('session');
  const resumed = asked ? dropped.get(asked) : undefined;
  if (resumed) dropped.delete(asked);
  const st = resumed ?? { sel: 1, focus: 'list', filter: '', current: 'acme/fix-login-timeout', mode: 'list', buffer: '', ack: 0, jobIds: 0 };
  st.ack = 0;
  ws.mockState = st;
  // Test knobs, as cookies on the socket's request: `mocklag=<ms>` delays
  // every view (a slow connection); `mockskip=1` makes j move two rows, so a
  // prediction of one has to be corrected.
  const cookie = (name) => (req.headers.cookie ?? '').split(';').map((c) => c.trim().split('=')).find(([k]) => k === name)?.[1];
  st.approveSlot = cookie('mockapprove');
  const lag = Number(cookie('mocklag') ?? 0);
  const skip = cookie('mockskip') === '1';
  const json = (m) => ws.send(JSON.stringify(m));
  const push = () => {
    const msg = { type: 'view', ack: st.ack, view: view(st) };
    if (lag > 0) setTimeout(() => ws.readyState === ws.OPEN && json(msg), lag);
    else json(msg);
  };
  if (st.approveSlot) approvalPushers[st.approveSlot] = push;
  // `mockbuild=<id>`: the build of the page this server embeds (default
  // `mock`); a page that loaded with another reloads itself.
  const session = resumed ? asked : `mock${++sessions}`;
  sockets.set(session, ws);
  ws.on('close', () => sockets.delete(session));
  json({ type: 'hello', session, host: 'mock', version: '0.0.0', build: cookie('mockbuild') ?? 'mock' });
  ws.send(Buffer.from(SCREEN));
  push();
  ws.on('message', (data, binary) => {
    if (binary) {
      // A tab's key (Alt+1/2/3): tmux shows that tab, the view says so.
      const tab = /^\x1b([1-3])$/.exec(data.toString());
      if (tab) {
        st.windowTab = ['agent', 'shell', 'nvim'][Number(tab[1]) - 1];
        push();
        return;
      }
      // Echo keyboard input, as a shell at a prompt would.
      ws.send(Buffer.from(data.toString().replace(/\r/g, '\r\n')));
      return;
    }
    const m = JSON.parse(data.toString());
    if (typeof m.seq === 'number') st.ack = Math.max(st.ack, m.seq);
    switch (m.type) {
      case 'log':
        // The page's diagnostics, for a run by hand (MOCK_LOG=1).
        if (process.env.MOCK_LOG) console.log(`log: ${m.message}`);
        break;
      case 'page': {
        // A task's pages, as tenx_core::pages keeps them.
        st.pages ??= {};
        const p = (st.pages[m.task] ??= { list: [], last: 0 });
        if (m.op === 'open' && /^https?:\/\/[^/\s]/i.test(m.url) && !p.list.some((x) => x.url === m.url || x.opened === m.url)) {
          p.list.push({ id: `p${++p.last}`, url: m.url, title: '', opened: m.url });
        } else if (m.op === 'close') {
          p.list = p.list.filter((x) => x.id !== m.id);
        } else if (m.op === 'navigated') {
          const page = p.list.find((x) => x.id === m.id);
          if (page) Object.assign(page, { url: m.url, title: m.title || page.title });
        }
        push();
        return;
      }
      case 'tab':
        // tenx web switches the window's tab; the view says so.
        st.windowTab = m.tab;
        push();
        return;
      case 'viewport':
        json({ type: 'layout', column_cols: Math.max(30, Math.min(48, Math.round(m.cols * 0.28))), narrow: m.cols < 100 });
        return;
      case 'focus':
        st.keys = m.column;
        if (m.column) st.sel = Math.max(0, CURSOR.findIndex((c) => c.task === st.current && !c.sub));
        push();
        return;
      case 'click':
        if (m.kind === 'task') st.sel = CURSOR.findIndex((c) => c.task === m.id && c.sub === m.sub);
        if (m.kind === 'search') st.focus = 'search';
        else st.focus = 'list';
        push();
        return;
      case 'key':
        key(m);
        push();
        return;
      case 'form':
        form(m);
        push();
        return;
      case 'action': {
        // The list keys the real server presses for a button.
        const keys = { help: '?', open: 'Enter', next: 'n' };
        // The real server answers an unlock with the page's secrets form.
        if (m.name === 'unlock') json({ type: 'unlock', task: CURSOR[st.sel].task });
        else if (m.name === 'new') key({ key: 'n', ctrl: true });
        else if (m.name === 'quick') key({ key: 'n', ctrl: true, shift: true });
        else if (m.name === 'rename') {
          st.mode = 'rename';
          st.buffer = TASKS.find((t) => t.id === CURSOR[st.sel].task).title;
        } else if (m.name === 'edit_repos') {
          st.mode = 'edit_repos';
          st.picks = [{ name: 'api', checked: true, present: true }, { name: 'web', checked: false, present: false }];
        }
        else if (m.name === 'reject') {
          const t = TASKS.find((x) => x.id === CURSOR[st.sel].task);
          if (t.glyph === '🔒' && !st.rejected?.includes(t.id)) {
            st.mode = 'reject';
            st.rejecting = t.id;
            st.buffer = '';
          } else st.status = 'no pending secrets for this task';
        }
        else if (m.name === 'pin') {
          const id = CURSOR[st.sel].task;
          const pinned = st.pinned ?? [];
          st.pinned = pinned.includes(id) ? pinned.filter((x) => x !== id) : [...pinned, id];
          st.status = st.pinned.includes(id) ? 'pinned: sweep never closes its window' : 'unpinned';
        }
        else if (m.name === 'delete') {
          st.focus = 'list';
          st.mode = 'confirm';
        }
        else if (keys[m.name]) {
          st.focus = 'list';
          key({ key: keys[m.name] });
        }
        push();
        return;
      }
    }
  });
  // A job, as tenx's column runs one: it reports progress, then lands.
  function startJob(title, done) {
    const job = { id: ++st.jobIds, title, counter: '1/2 api', fraction: 0 };
    st.jobs = [...(st.jobs ?? []), job];
    const tick = setInterval(() => {
      job.fraction = Math.min(1, job.fraction + 0.2);
      if (job.fraction >= 1) {
        clearInterval(tick);
        st.jobs = st.jobs.filter((j) => j !== job);
        st.status = done;
      }
      push();
    }, Number(process.env.MOCK_JOB_TICK_MS ?? 400));
  }
  // `form` messages, as view.rs `handle_form` takes them.
  function form(m) {
    st.status = null;
    if (m.op === 'cancel') {
      st.mode = 'list';
      return;
    }
    if (st.mode === 'create') {
      const f = st.form;
      if (m.op === 'set' && m.field === 'name') f.name = m.value;
      if (m.op === 'set' && m.field === 'prompt') f.prompt = m.value;
      if (m.op === 'check' && m.field === 'repo' && f.repos[m.index]) f.repos[m.index].checked = m.on;
      if (m.op === 'pick' && m.field === 'workspace' && WORKSPACES[m.index] && m.index !== f.ws) {
        f.ws = m.index;
        f.repos = repoChecks(m.index);
      }
      if (m.op === 'pick' && m.field === 'agent' && AGENTS[m.index]) f.agent = m.index;
      if (m.op === 'pick' && m.field === 'claude_agent' && m.index <= CLAUDE_AGENTS.length) f.claudeAgent = m.index;
      if (m.op === 'submit') {
        if (!f.name.trim() && !f.prompt.trim()) st.status = f.quick ? 'type a prompt' : 'type a name or a prompt';
        else {
          // As tenx: the form closes and a job starts; it reports progress,
          // then lands.
          st.mode = 'list';
          startJob(`creating '${f.name}'`, `created '${f.name}'`);
        }
      }
    } else if (st.mode === 'reject') {
      if (m.op === 'set' && m.field === 'note') st.buffer = m.value;
      if (m.op === 'submit') {
        st.rejected = [...(st.rejected ?? []), st.rejecting];
        st.status = `rejected ${WANTS.map((w) => w.name).join(', ')} for '${st.rejecting.split('/')[1]}'`;
        st.mode = 'list';
      }
    } else if (st.mode === 'rename') {
      if (m.op === 'set' && m.field === 'title') st.buffer = m.value;
      if (m.op === 'submit') {
        if (!st.buffer.trim()) st.status = 'title cannot be empty';
        else st.mode = 'list';
      }
    } else if (st.mode === 'edit_repos') {
      if (m.op === 'check' && st.picks[m.index]) st.picks[m.index].checked = m.on;
      if (m.op === 'submit') {
        // Detaching asks first, as tenx does.
        if (!st.confirmDetach && st.picks.some((p) => p.present && !p.checked)) st.confirmDetach = true;
        else {
          // Adding only: as tenx, a job attaches the worktrees.
          if (!st.confirmDetach && st.picks.some((p) => !p.present && p.checked)) startJob('editing repos', 'repos updated');
          st.confirmDetach = false;
          st.mode = 'list';
        }
      }
    }
  }
  function key(m) {
    if (st.mode === 'edit_repos' && st.confirmDetach) {
      if (m.key === 'y') st.mode = 'list';
      if (m.key === 'y' || m.key === 'Escape') st.confirmDetach = false;
      return;
    }
    if (st.mode === 'confirm') {
      if (['y', 'n', 'Escape'].includes(m.key)) st.mode = 'list';
      return;
    }
    if (st.mode === 'help') {
      st.mode = 'list';
      return;
    }
    if (st.mode === 'command' || st.mode === 'create') {
      if (m.key === 'Escape' || m.key === 'Enter') {
        st.mode = 'list';
        st.buffer = '';
      } else if (m.key === 'Backspace') st.buffer = st.buffer.slice(0, -1);
      else if (m.key.length === 1) st.buffer += m.key;
      return;
    }
    if (m.ctrl && m.key === 'n') {
      st.mode = 'create';
      // ^⇧n: the quick task, on the adhoc workspace.
      const ws = m.shift ? Math.max(0, WORKSPACES.findIndex((w) => w.name === 'adhoc')) : 0;
      st.form = { ws, name: '', prompt: '', quick: !!m.shift, repos: m.shift ? [] : repoChecks(0), agent: 0 };
      return;
    }
    if (st.focus === 'search') {
      if (m.key === 'Escape' || m.key === 'ArrowDown') st.focus = 'list';
      else if (m.key === 'Backspace') st.filter = st.filter.slice(0, -1);
      else if (m.key.length === 1) st.filter += m.key;
      return;
    }
    if (m.key === 'j' || m.key === 'ArrowDown') st.sel = Math.min(CURSOR.length - 1, st.sel + (skip ? 2 : 1));
    else if (m.key === 'k' || m.key === 'ArrowUp') st.sel = Math.max(0, st.sel - 1);
    else if (m.key === '?') st.mode = 'help';
    else if (m.key === ':') st.mode = 'command';
    else if (m.key === '/' || m.key === 'i') st.focus = 'search';
    else if (m.key === 'Enter' || m.key === 'o') {
      st.current = CURSOR[st.sel].task;
      json({ type: 'request', request: 'focus_terminal' });
    } else if (m.key === 'Escape' || m.key === 'q') json({ type: 'request', request: 'focus_terminal' });
  }
});

server.listen(port, '127.0.0.1', () => console.log(`mock tenx web on http://127.0.0.1:${port}/`));
