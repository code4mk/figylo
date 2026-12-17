/**
 * The parts of the wallpaper library that are only arithmetic on strings:
 * which address a pasted one is fetched from, what an unnamed wallpaper is
 * called, and which entry an id names.
 *
 * The first is worth testing because the address people have in hand is almost
 * always the GitHub page they were looking at the file on, and fetching that
 * gets a page of HTML — a failure that reads as "the wallpaper is broken"
 * rather than "that was the wrong address". The last because an id that finds
 * nothing is a welcome screen that quietly shows no wallpaper at all.
 */

import assert from "node:assert/strict";
import {
  DEFAULT_BACKGROUNDS,
  findBackground,
  labelFromUrl,
  newBackgroundId,
  rawFileUrl,
} from "./background";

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

console.log("background");

test("a blob page becomes the file behind it", () => {
  assert.equal(
    rawFileUrl(
      "https://github.com/justinhhorner/omarchy-hero-theme/blob/master/hero.webp"
    ),
    "https://raw.githubusercontent.com/justinhhorner/omarchy-hero-theme/master/hero.webp"
  );
});

test("a path with directories keeps them", () => {
  assert.equal(
    rawFileUrl(
      "https://github.com/rafalyovson/omarchy-jade-crane-dark-theme/blob/main/backgrounds/01-jade-crane-dark.webp"
    ),
    "https://raw.githubusercontent.com/rafalyovson/omarchy-jade-crane-dark-theme/main/backgrounds/01-jade-crane-dark.webp"
  );
});

test("a raw address is already the file", () => {
  const raw = "https://raw.githubusercontent.com/fuchsblau/omarchy-fuchsblau-theme/master/backgrounds/0-fuchslicht-kueste.jpg";
  assert.equal(rawFileUrl(raw), raw);
});

test("anywhere else is left alone", () => {
  assert.equal(rawFileUrl("https://example.com/a/blob/b.png"), "https://example.com/a/blob/b.png");
});

test("whitespace around a pasted address is dropped", () => {
  assert.equal(
    rawFileUrl("  https://github.com/o/r/blob/main/a.png\n"),
    "https://raw.githubusercontent.com/o/r/main/a.png"
  );
});

test("a wallpaper nobody named is called after its file", () => {
  assert.equal(labelFromUrl("https://example.com/art/night-sky.webp"), "Night sky");
});

test("the number a theme orders its files by is not part of the name", () => {
  assert.equal(
    labelFromUrl(
      "https://raw.githubusercontent.com/fuchsblau/omarchy-fuchsblau-theme/master/backgrounds/0-fuchslicht-kueste.jpg"
    ),
    "Fuchslicht kueste"
  );
});

test("a query string is not part of the name either", () => {
  assert.equal(labelFromUrl("https://example.com/loop.mp4?raw=1"), "Loop");
});

test("an address with no file at the end names nothing", () => {
  assert.equal(labelFromUrl("https://example.com/"), "");
});

test("an id finds the wallpaper that ships under it", () => {
  assert.equal(findBackground("hero", [])?.url, DEFAULT_BACKGROUNDS[2].url);
});

test("an id finds one that was added", () => {
  const mine = { id: "w-1", label: "Mine", url: "https://example.com/a.png" };
  assert.equal(findBackground("w-1", [mine]), mine);
});

test("an id for nothing, and no id at all, are both nothing", () => {
  assert.equal(findBackground("gone", []), null);
  assert.equal(findBackground(null, []), null);
});

test("a new id is a legal file name and not the last one", () => {
  const id = newBackgroundId();
  assert.match(id, /^[A-Za-z0-9_-]+$/);
  assert.notEqual(id, newBackgroundId());
});

process.exit(failures > 0 ? 1 : 0);
