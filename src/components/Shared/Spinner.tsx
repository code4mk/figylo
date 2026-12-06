/**
 * The ring on the running line, and the one place a ring is right.
 *
 * The transcript's tool rows breathe a dot instead, and the two are
 * deliberately different things rather than an inconsistency:
 *
 * - A tool row is something you **read past**. There can be a dozen on
 *   screen, and rotation is motion you cannot help tracking — a dozen
 *   rings turning beside the sentences you are trying to read is the
 *   worst version of this. They get the heartbeat, which says "still
 *   going" without anything moving across the screen.
 * - The running line is the one thing you are **waiting on**. There is
 *   exactly one of it, it sits above the composer where you are about
 *   to type, and it answers "has this hung?". A ring answers that
 *   better than a fade does: it has a position as well as a state, so
 *   it is visibly *turning* rather than merely still on screen.
 *
 * Built on `currentColor`, so a caller sets `color` on the thing it
 * sits in and the ring matches the text beside it. `aria-hidden`: the
 * line it sits on says what is happening in words.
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
