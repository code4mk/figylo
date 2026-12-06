/**
 * The one spinner.
 *
 * There were four, each written where it was needed and none of them
 * agreeing: a 10px ring in the transcript at 0.7s, an 11px one above
 * the composer at 0.8s, an 18px one in the Claude window, a sky-blue
 * one on a browser tab. Four speeds and four weights is four different
 * answers to "is this thing still working", and a window that answers
 * that question differently in every corner is a window people stop
 * trusting about it.
 *
 * It takes its colour from `currentColor` and nothing else, so a caller
 * sets `color` on the thing it sits in and the ring matches the text it
 * is beside. That is deliberate: a spinner in the accent colour over a
 * row of muted text is the one element that changes colour the moment
 * the work *finishes*, which is the moment nothing should move.
 *
 * `aria-hidden` by default. Every place it is used has words next to it
 * saying what is happening; a ring announcing itself as well would read
 * the same fact twice.
 */

import type { CSSProperties } from "react";

/** The size the CSS already assumes, so the common case sets no style. */
const DEFAULT = 11;

export function Spinner({
  size = DEFAULT,
  className,
}: {
  /** Outer diameter in pixels. The stroke thickens with it. */
  size?: number;
  className?: string;
}) {
  const style =
    size === DEFAULT
      ? undefined
      : ({
          "--figy-spinner-size": `${size}px`,
          // A 1.5px ring at 18px reads as a hairline and at 9px as a
          // blob; one step at the halfway mark covers every size used.
          "--figy-spinner-stroke": size >= 16 ? "2px" : "1.5px",
        } as CSSProperties);

  return (
    <span
      className={className ? `figy-spinner ${className}` : "figy-spinner"}
      style={style}
      aria-hidden
    />
  );
}
