// The clock: a schedule and its runs. The column's text marks them with ◷
// (`RUN_MARK` in src/tui/column.rs, one cell in any terminal); the page
// draws it as a line icon in the header's style instead.

import type { ReactNode } from 'react';

export const CLOCK = ['M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z', 'M12 7v5l3 2'];

export function ClockIcon({ size = 18 }: { size?: number }) {
  return (
    <svg
      className="clock"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {CLOCK.map((p) => (
        <path key={p} d={p} />
      ))}
    </svg>
  );
}

/** A label from the column, its leading ◷ drawn as the clock icon. */
export function withClock(label: string): ReactNode {
  if (!label.startsWith('◷ ')) return label;
  return (
    <>
      <ClockIcon size={12} /> {label.slice(2)}
    </>
  );
}
