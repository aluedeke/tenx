// Unit tests for src/lib/reload.ts: `node --test tests/reload.test.ts`.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { QUIET_MS, busy, differs, pageBuild, reloadUrl, step, type PageState } from '../src/lib/reload.ts';

const idle: PageState = { connected: true, mode: 'list', secrets: false, pasteBox: false, pageOpen: false, mic: 'idle', speaker: 'idle', field: null };

test('the same build, or no build id at all, never reloads', () => {
  assert.equal(step('a', 'a', null, 60_000), 'stay');
  assert.equal(step('a', undefined, null, 60_000), 'stay', 'an older server');
  assert.equal(step(null, 'b', null, 60_000), 'stay', 'no build known yet');
});

test('only another build, both known, differs', () => {
  assert.equal(differs('a', 'b'), true);
  assert.equal(differs('a', 'a'), false);
  assert.equal(differs(null, 'b'), false);
  assert.equal(differs('a', undefined), false);
});

test('a new build reloads once the page is quiet', () => {
  assert.equal(step('a', 'b', null, QUIET_MS), 'reload');
  assert.equal(step('a', 'b', null, QUIET_MS - 1), 'wait', 'a key was just typed');
  assert.equal(step('a', 'b', 'column create', 60_000), 'wait');
});

test('a page is busy in a form, a field with text, a recording or a reading', () => {
  assert.equal(busy(idle), null);
  assert.equal(busy({ ...idle, connected: false }), 'not connected');
  assert.equal(busy({ ...idle, mode: 'help' }), null);
  assert.equal(busy({ ...idle, mode: 'links' }), null);
  for (const mode of ['create', 'rename', 'command', 'add_repo', 'new_workspace', 'edit_repos', 'confirm', 'reject', 'loading']) {
    assert.equal(busy({ ...idle, mode }), `column ${mode}`);
  }
  assert.equal(busy({ ...idle, secrets: true }), 'secrets form');
  assert.equal(busy({ ...idle, pasteBox: true }), 'paste box');
  assert.equal(busy({ ...idle, pageOpen: true }), 'page shown');
  assert.equal(busy({ ...idle, mic: 'recording' }), 'recording');
  assert.equal(busy({ ...idle, speaker: 'playing' }), 'reading aloud');
  assert.equal(busy({ ...idle, speaker: 'paused' }), null, 'a pause left alone must not hold the reload for good');
  assert.equal(busy({ ...idle, field: 'https://exa' }), 'typing in a field');
  assert.equal(busy({ ...idle, field: '' }), null, 'an empty field loses nothing');
});

test('the reload drops a task the address asked for once, and keeps the rest', () => {
  assert.equal(reloadUrl('http://mac:7070/?task=acme%2Ffix#x'), 'http://mac:7070/');
  assert.equal(reloadUrl('http://localhost:3000/?token=t&task=a%2Fb'), 'http://localhost:3000/?token=t');
  assert.equal(reloadUrl('http://mac:7070/'), 'http://mac:7070/');
});

test('the page’s own build is the one its HTML names', () => {
  const doc = (content: string | null) => ({
    querySelector: (sel: string) => (sel === 'meta[name="tenx-build"]' && content !== null ? { content } : null),
  }) as unknown as Pick<Document, 'querySelector'>;
  assert.equal(pageBuild(doc('ab12')), 'ab12');
  assert.equal(pageBuild(doc('')), null);
  assert.equal(pageBuild(doc(null)), null, 'served by an older server, or by next dev');
});
