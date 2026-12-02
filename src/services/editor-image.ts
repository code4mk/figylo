/**
 * The arithmetic behind the editor's image preview.
 *
 * Everything here is pure — which extension is a picture, how big to draw it,
 * what the next zoom step is — so the viewer in `EditorModal` is left with
 * nothing but markup and two event handlers, and the parts that are easy to get
 * wrong can be tested without a DOM.
 */

/**
 * Extension to MIME type.
 *
 * The same table as `image_mime` in `filesystem/operations.rs`, and the
 * duplication is deliberate: the backend's copy decides what it will *read*
 * (a command is reachable without this window), while this one decides whether
 * the editor bothers asking. Adding a format means both.
 *
 * Only formats every webview this ships on can draw. TIFF and `.icns` render
 * in WKWebView and nowhere else, so previewing them would mean a picture on
 * macOS and a broken-image glyph on Linux. SVG is missing for a different
 * reason: it is text, so it opens in the editor like any other source file —
 * which is what you want when the thing you are looking at is an icon you are
 * about to edit.
 */
const MIME_BY_EXTENSION: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  avif: "image/avif",
  bmp: "image/bmp",
  ico: "image/x-icon",
};

/**
 * The MIME type this path's extension claims, or null if it isn't a picture.
 *
 * The extension is taken from the last segment, not the whole path: a file
 * called `README` inside `~/photos.png/` is not a PNG, and splitting the
 * undivided string on `.` says it is.
 */
export function imageMimeFor(path: string): string | null {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  // `> 0`, so a dotfile is a dotfile: `.png` is a config file nobody named,
  // not a picture with an empty name.
  if (dot <= 0) return null;
  return MIME_BY_EXTENSION[name.slice(dot + 1).toLowerCase()] ?? null;
}

export function isImagePath(path: string): boolean {
  return imageMimeFor(path) !== null;
}

/** What an `<img>` can be pointed at, from what the backend sent. */
export function imageDataUrl(mime: string, base64: string): string {
  return `data:${mime};base64,${base64}`;
}

export interface Size {
  width: number;
  height: number;
}

/**
 * The scale at which `natural` fits inside `container`.
 *
 * Never above 1: a 16×16 favicon blown up to fill the pane is a wall of fuzzy
 * squares, and "fit" meaning "enlarge" surprises everyone. Smaller images sit
 * at their own size and the user zooms in deliberately.
 *
 * Zero or negative dimensions give 1 rather than a division by zero — that's
 * the first frame, before the layout has run and the container has a size.
 */
export function fitScale(natural: Size, container: Size): number {
  if (natural.width <= 0 || natural.height <= 0) return 1;
  if (container.width <= 0 || container.height <= 0) return 1;
  return Math.min(1, container.width / natural.width, container.height / natural.height);
}

/**
 * The zoom ladder.
 *
 * Steps rather than a multiplier so the percentages are ones people recognise
 * and so repeated clicks land back on 100% exactly — `1.2^n` never does, and
 * an image "at 100%" that is really at 99.6% is a blurred screenshot.
 */
export const ZOOM_STEPS = [0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8];

export const MIN_ZOOM = ZOOM_STEPS[0];
export const MAX_ZOOM = ZOOM_STEPS[ZOOM_STEPS.length - 1];

/**
 * The next step up or down from wherever the zoom currently is.
 *
 * "Wherever" matters: the zoom usually starts at a fit scale like 0.37, which
 * is not on the ladder at all. Stepping up from there goes to 0.5, the first
 * rung above it — not to the rung after whichever one is nearest, which would
 * jump past half the range on the first click.
 */
export function nextZoom(zoom: number, direction: 1 | -1): number {
  if (direction > 0) {
    const up = ZOOM_STEPS.find((step) => step > zoom + 0.0001);
    return up ?? MAX_ZOOM;
  }
  const down = [...ZOOM_STEPS].reverse().find((step) => step < zoom - 0.0001);
  return down ?? MIN_ZOOM;
}

/** Keeps a zoom the user dragged or scrolled to inside the ladder's range. */
export function clampZoom(zoom: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom));
}

/**
 * The zoom as a percentage label.
 *
 * Rounded to whole percent, except below 10% where rounding makes every small
 * step read as the same number.
 */
export function formatZoom(zoom: number): string {
  const percent = zoom * 100;
  return `${percent < 10 ? percent.toFixed(1) : Math.round(percent)}%`;
}

/** `1920 × 1080`, with the multiplication sign rather than an `x`. */
export function formatSize(size: Size): string {
  return `${size.width} × ${size.height}`;
}
