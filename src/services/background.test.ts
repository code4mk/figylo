/**
 * Which address a pasted one is fetched from.
 *
 * Worth testing because the address people have in hand is almost always the
 * GitHub page they were looking at the picture on, and fetching that gets a
 * page of HTML — a failure that reads as "the image is broken" rather than
 * "that was the wrong address".
 */

import assert from "node:assert/strict";
import { rawImageUrl } from "./background";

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
    rawImageUrl(
      "https://github.com/justinhhorner/omarchy-hero-theme/blob/master/hero.webp"
    ),
    "https://raw.githubusercontent.com/justinhhorner/omarchy-hero-theme/master/hero.webp"
  );
});

test("a path with directories keeps them", () => {
  assert.equal(
    rawImageUrl(
      "https://github.com/rafalyovson/omarchy-jade-crane-dark-theme/blob/main/backgrounds/01-jade-crane-dark.webp"
    ),
    "https://raw.githubusercontent.com/rafalyovson/omarchy-jade-crane-dark-theme/main/backgrounds/01-jade-crane-dark.webp"
  );
});

test("a raw address is already the file", () => {
  const raw = "https://raw.githubusercontent.com/fuchsblau/omarchy-fuchsblau-theme/master/backgrounds/0-fuchslicht-kueste.jpg";
  assert.equal(rawImageUrl(raw), raw);
});

test("anywhere else is left alone", () => {
  assert.equal(rawImageUrl("https://example.com/a/blob/b.png"), "https://example.com/a/blob/b.png");
});

test("whitespace around a pasted address is dropped", () => {
  assert.equal(
    rawImageUrl("  https://github.com/o/r/blob/main/a.png\n"),
    "https://raw.githubusercontent.com/o/r/main/a.png"
  );
});

process.exit(failures > 0 ? 1 : 0);
