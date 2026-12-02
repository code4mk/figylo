/**
 * The image preview's arithmetic.
 *
 * Three things here have a wrong answer that still looks like a picture, which
 * is why they are worth pinning: an extension read off the wrong part of the
 * path (so a folder called `shots.png` previews the text file inside it), a fit
 * scale that enlarges (so a 16px favicon fills the pane as a blur), and a zoom
 * ladder stepped from a fit scale that isn't on it (so the first click on a
 * 37%-fitted photograph jumps to 300%).
 */

import assert from "node:assert/strict";
import {
  clampZoom,
  fitScale,
  formatSize,
  formatZoom,
  imageDataUrl,
  imageMimeFor,
  isImagePath,
  MAX_ZOOM,
  MIN_ZOOM,
  nextZoom,
} from "./editor-image";

let failures = 0;
function test(name: string, run: () => void) {
  try {
    run();
    console.log(`  ok  ${name}`);
  } catch (error) {
    failures++;
    console.error(`  FAIL  ${name}`);
    console.error(`        ${(error as Error).message.split("\n").join("\n        ")}`);
  }
}

console.log("editor-image");

test("the known extensions map to what an img tag wants", () => {
  assert.equal(imageMimeFor("/work/app/public/logo.png"), "image/png");
  assert.equal(imageMimeFor("shot.JPG"), "image/jpeg");
  assert.equal(imageMimeFor("shot.jpeg"), "image/jpeg");
  assert.equal(imageMimeFor("spin.gif"), "image/gif");
  assert.equal(imageMimeFor("hero.webp"), "image/webp");
  assert.equal(imageMimeFor("hero.avif"), "image/avif");
  assert.equal(imageMimeFor("old.bmp"), "image/bmp");
  assert.equal(imageMimeFor("favicon.ico"), "image/x-icon");
});

test("anything else is not a picture", () => {
  assert.equal(imageMimeFor("src/main.rs"), null);
  assert.equal(imageMimeFor("archive.zip"), null);
  assert.equal(imageMimeFor("README"), null);
  // Text, and so an editable file rather than a preview.
  assert.equal(imageMimeFor("icon.svg"), null);
  // Only WebKit draws these, so they stay binaries on every platform.
  assert.equal(imageMimeFor("scan.tiff"), null);
  assert.equal(imageMimeFor("App.icns"), null);
});

test("the extension comes off the last segment, not the whole path", () => {
  // The bug a naive `split(".").pop()` has: the folder is named, not the file.
  assert.equal(imageMimeFor("/work/shots.png/notes.txt"), null);
  assert.equal(imageMimeFor("C:\\work\\shots.png\\notes.txt"), null);
  assert.equal(imageMimeFor("/work/shots.png/cover.png"), "image/png");
});

test("a dotfile is a dotfile", () => {
  assert.equal(imageMimeFor(".png"), null);
  assert.equal(imageMimeFor("/work/.gitignore"), null);
});

test("isImagePath agrees with the table", () => {
  assert.equal(isImagePath("a/b/c.png"), true);
  assert.equal(isImagePath("a/b/c.ts"), false);
});

test("the data URL is what the backend sent, prefixed", () => {
  assert.equal(imageDataUrl("image/png", "AAAA"), "data:image/png;base64,AAAA");
});

test("fit scales down to the tighter of the two axes", () => {
  // Wide image in a square pane: width decides.
  assert.equal(fitScale({ width: 2000, height: 1000 }, { width: 500, height: 500 }), 0.25);
  // Tall image in the same pane: height decides.
  assert.equal(fitScale({ width: 1000, height: 2000 }, { width: 500, height: 500 }), 0.25);
});

test("fit never enlarges", () => {
  assert.equal(fitScale({ width: 16, height: 16 }, { width: 800, height: 600 }), 1);
});

test("fit survives the frame before layout has run", () => {
  assert.equal(fitScale({ width: 0, height: 0 }, { width: 800, height: 600 }), 1);
  assert.equal(fitScale({ width: 800, height: 600 }, { width: 0, height: 0 }), 1);
});

test("zooming steps to the next rung above or below, from anywhere", () => {
  // From a fit scale that is on no rung at all.
  assert.equal(nextZoom(0.37, 1), 0.5);
  assert.equal(nextZoom(0.37, -1), 0.25);
  // From a rung, to the neighbouring one rather than past it.
  assert.equal(nextZoom(1, 1), 1.5);
  assert.equal(nextZoom(1, -1), 0.75);
});

test("the ladder has ends and stays on them", () => {
  assert.equal(nextZoom(MAX_ZOOM, 1), MAX_ZOOM);
  assert.equal(nextZoom(MIN_ZOOM, -1), MIN_ZOOM);
  assert.equal(nextZoom(1000, 1), MAX_ZOOM);
  assert.equal(nextZoom(0.0001, -1), MIN_ZOOM);
});

test("a repeated step lands on 100% exactly", () => {
  // The reason for a ladder: `zoom * 1.2` passes 1 without ever being 1, and
  // an image drawn at 99.6% is a screenshot with soft text.
  let zoom = 0.1;
  for (let i = 0; i < 4; i++) zoom = nextZoom(zoom, 1);
  assert.equal(zoom, 1);
});

test("clamping keeps a scrolled zoom on the ladder's range", () => {
  assert.equal(clampZoom(0.0001), MIN_ZOOM);
  assert.equal(clampZoom(50), MAX_ZOOM);
  assert.equal(clampZoom(0.6), 0.6);
});

test("labels read the way the status bar needs them", () => {
  assert.equal(formatZoom(1), "100%");
  assert.equal(formatZoom(0.3712), "37%");
  // Below ten percent whole numbers collapse every step into the same label.
  assert.equal(formatZoom(0.055), "5.5%");
  assert.equal(formatSize({ width: 1920, height: 1080 }), "1920 × 1080");
});

process.exit(failures === 0 ? 0 : 1);
