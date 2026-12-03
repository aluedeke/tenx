// The row height a tabbed window's layout is drawn with (`--cell-h`, Terminal
// `setCellHeight`). It moves the terminal's top, so it decides how many rows
// fit — and the screen's height over its rows differs a little with the row
// count, since xterm rounds the screen's height to whole CSS pixels (45 rows
// of 17.5 → 788 px, 17.51 a row; 44 → 770 px, 17.5). Taken as is, a terminal
// whose room sat on a row's edge fitted 45 rows, got a row height that left
// room for 44, then 45 again: a resize loop about ten times a second, tmux
// and the agent redrawing the bottom rows each time.
//
// xterm's rows are whole device pixels each, and only the total is rounded,
// by at most half a CSS pixel: back in device pixels that is less than half
// of one row's pixel once there are more rows than the pixel ratio, so
// rounding recovers the row exactly — the same height for every row count.

/** One row's exact height in CSS pixels, from the screen's measured `height`
 * (unrounded), its `rows` and the device pixel ratio; null before layout, and
 * with no more rows than the ratio, where it can't be recovered (keep the
 * height from before). */
export function cellHeight(height: number, rows: number, dpr: number): number | null {
  if (!rows || !height || !(dpr > 0) || rows <= dpr) return null;
  return Math.round((height * dpr) / rows) / dpr;
}
