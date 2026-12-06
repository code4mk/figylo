/**
 * Which URLs get handed to the operating system.
 *
 * Worth testing because the input is not typed by anyone here — it is
 * whatever a search provider returned or a page declared — and the
 * output goes to "open this", which does not ask twice.
 */

import assert from "node:assert/strict";
import { externalUrl } from "./external-url";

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

console.log("external-url");

/* ─── The web ─────────────────────────────────────────────────────────────── */

test("an http and an https URL are themselves", () => {
  assert.equal(externalUrl("https://docs.rs/tokio/latest"), "https://docs.rs/tokio/latest");
  assert.equal(externalUrl("http://localhost:3000/health"), "http://localhost:3000/health");
});

test("the scheme's case is not a different scheme", () => {
  // A search result's title case reaches the URL often enough. The
  // host comes back lower-cased too, which is the parser's doing and
  // is what a resolver wants; the path's case is left alone, because
  // on most of the web it is load-bearing.
  assert.equal(externalUrl("HTTPS://Example.com/Docs"), "https://example.com/Docs");
});

test("surrounding whitespace is not part of the address", () => {
  assert.equal(externalUrl("  https://example.com/a  "), "https://example.com/a");
});

/* ─── Not the web ─────────────────────────────────────────────────────────── */

test("a javascript: URL opens nothing", () => {
  // The whole reason the scheme is checked: this arrives from a page,
  // and the opener on the other end does not ask what it is.
  assert.equal(externalUrl("javascript:alert(1)"), null);
  assert.equal(externalUrl("JaVaScRiPt:alert(1)"), null);
});

test("a file: URL opens nothing", () => {
  assert.equal(externalUrl("file:///etc/passwd"), null);
});

test("a data: URL opens nothing", () => {
  assert.equal(externalUrl("data:text/html,<script>alert(1)</script>"), null);
});

test("a bare host is a guess, and guessing is not opening", () => {
  assert.equal(externalUrl("example.com/docs"), null);
  assert.equal(externalUrl("//example.com/docs"), null);
});

test("nothing is nothing, whitespace included", () => {
  assert.equal(externalUrl(""), null);
  assert.equal(externalUrl("   "), null);
  assert.equal(externalUrl("not a url at all"), null);
});

/* ─── Not Latin ───────────────────────────────────────────────────────────── */

test("a non-Latin path survives, encoded, with its host intact", () => {
  // It is about to be one argument to an opener, so it leaves here in
  // the form that survives being one.
  const url = externalUrl("https://bn.wikipedia.org/wiki/বাংলা");
  assert.equal(url, "https://bn.wikipedia.org/wiki/%E0%A6%AC%E0%A6%BE%E0%A6%82%E0%A6%B2%E0%A6%BE");
});

test("a non-Latin host survives as the punycode the resolver wants", () => {
  assert.equal(externalUrl("https://বাংলা.example/a"), "https://xn--54b7fta0cc.example/a");
});

process.exit(failures ? 1 : 0);
