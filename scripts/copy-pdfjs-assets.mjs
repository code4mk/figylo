/**
 * Vendors pdf.js's font and character-map data into `public/`.
 *
 * A PDF may name one of the fourteen standard fonts — Helvetica, Times,
 * Courier — without embedding it, and CJK documents name a character map the
 * same way. pdf.js carries both as data files and fetches them from whatever
 * URL it is given; given none, it draws the text in a fallback or not at all,
 * which on a scanned-looking invoice is indistinguishable from a broken file.
 *
 * So they are copied next to the app and `PdfViewer` points pdf.js at them.
 * Plain Node with no dependency, in the spirit of `copy-excalidraw-assets.mjs`,
 * which this is modelled on down to the mtime check.
 *
 * Run from `postinstall` and `prebuild`. Idempotent, and quiet when there is
 * nothing to do.
 */

import { cpSync, existsSync, mkdirSync, rmSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const parts = [
  { from: join("node_modules", "pdfjs-dist", "cmaps"), to: "cmaps" },
  { from: join("node_modules", "pdfjs-dist", "standard_fonts"), to: "standard_fonts" },
];

let copied = false;
for (const part of parts) {
  const source = join(root, part.from);
  const target = join(root, "public", "pdfjs", part.to);

  if (!existsSync(source)) {
    // A `postinstall` that runs before the package is present. Not an error:
    // nothing but the typography of a few PDFs depends on this.
    console.log(`pdfjs assets: no ${part.to} to copy (package not installed)`);
    continue;
  }

  // Copy whenever the source is newer, so a version bump is picked up but an
  // unchanged tree is not re-copied on every `npm run build`.
  if (existsSync(target) && statSync(target).mtimeMs >= statSync(source).mtimeMs) continue;

  rmSync(target, { recursive: true, force: true });
  mkdirSync(target, { recursive: true });
  cpSync(source, target, { recursive: true });
  copied = true;
}

if (copied) console.log("pdfjs assets: copied to public/pdfjs");
