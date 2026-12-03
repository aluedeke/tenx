// Unit tests for src/lib/cellheight.ts: `node --test tests/cellheight.test.ts`.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cellHeight } from '../src/lib/cellheight.ts';

/** The screen's height as xterm draws it: whole device pixels a row, the
 * total rounded to CSS pixels. */
const screen = (devicePx: number, rows: number, dpr: number) => Math.round((devicePx * rows) / dpr);

test('every row count gives the same height (the 44/45 loop)', () => {
  // 35 device px at 2×: 17.5 px a row; 45 rows are 787.5, drawn as 788.
  for (const rows of [4, 20, 24, 44, 45, 80]) assert.equal(cellHeight(screen(35, rows, 2), rows, 2), 17.5);
});

test('at 3× too, where a row is not a whole CSS pixel', () => {
  for (const rows of [4, 19, 20, 24, 44, 45]) assert.equal(cellHeight(screen(52, rows, 3), rows, 3), 52 / 3);
});

test('one device pixel more is a new height', () => {
  assert.equal(cellHeight(screen(53, 44, 3), 44, 3), 53 / 3);
  assert.notEqual(cellHeight(screen(53, 5, 3), 5, 3), cellHeight(screen(52, 5, 3), 5, 3));
});

test('nothing laid out yet gives nothing', () => {
  assert.equal(cellHeight(0, 44, 2), null);
  assert.equal(cellHeight(770, 0, 2), null);
  assert.equal(cellHeight(770, 44, 0), null);
});

test('no more rows than the pixel ratio gives nothing (kept from before)', () => {
  assert.equal(cellHeight(screen(52, 2, 3), 2, 3), null);
  assert.equal(cellHeight(screen(52, 3, 3), 3, 3), null);
});
