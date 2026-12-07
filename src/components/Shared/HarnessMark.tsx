import { HARNESS_MARK } from "../../services/catalog";

/**
 * The Figy Harness mark, for the surfaces that draw it outside a service row.
 *
 * `ServiceTitle` already covers the headers, the dock and the welcome grid:
 * those draw a mark *and* a name, from the catalogue, in one fixed shape. The
 * two welcome screens are not that shape — the window's card sets the mark
 * above the name in a column at 36px, and the editor's column puts it beside a
 * name at its own weight and size — so they take the mark on its own.
 *
 * The path comes from the catalogue rather than being written out here, which
 * is the same rule `ServiceTitle` follows: there is one place that knows what
 * this service looks like, and a file move is one edit.
 *
 * No border radius, unlike `FigyMark`. That one is clipping a PNG's own corners
 * to keep its last row of dark pixels off the edge; this is an SVG that draws
 * its own squircle, and a second radius over it could only ever disagree.
 */
export function HarnessMark({
  size = 16,
  className = "",
}: {
  size?: number;
  className?: string;
}) {
  return (
    <img
      src={HARNESS_MARK}
      alt=""
      width={size}
      height={size}
      draggable={false}
      style={{ width: size, height: size }}
      className={`shrink-0 select-none ${className}`}
    />
  );
}
