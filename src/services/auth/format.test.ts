/**
 * What the window decides without asking Rust: which entries are on screen,
 * in what order, and how each one reads.
 */

import assert from "node:assert/strict";
import { groupCode, lastUsed, matches, subtitle, title, visible } from "./format";
import type { AuthEntry } from "../../types/auth";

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

function entry(overrides: Partial<AuthEntry> = {}): AuthEntry {
  return {
    id: "a",
    collectionId: "acme",
    issuer: "GitHub",
    label: "ops@acme.test",
    kind: "totp",
    algorithm: "SHA1",
    digits: 6,
    period: 30,
    counter: 0,
    notes: "",
    icon: null,
    pinned: false,
    rank: "V",
    tags: [],
    lastUsedAt: null,
    useCount: 0,
    createdAt: 0,
    updatedAt: 0,
    deletedAt: null,
    ...overrides,
  };
}

console.log("auth/format");

test("a code is grouped the way it is read", () => {
  assert.equal(groupCode("123456"), "123 456");
  assert.equal(groupCode("12345678"), "1234 5678");
  assert.equal(groupCode("1234567"), "1234 567");
});

test("an unusual length is left alone rather than guessed at", () => {
  assert.equal(groupCode("12345"), "12345");
  assert.equal(groupCode("1234567890"), "1234567890");
});

test("the heading leads with the issuer, which is what people look for", () => {
  assert.equal(title(entry()), "GitHub");
  assert.equal(subtitle(entry()), "ops@acme.test");
});

/* Plenty of live URIs carry no issuer at all. */
test("an entry with no issuer falls back to its label", () => {
  const anonymous = entry({ issuer: "" });
  assert.equal(title(anonymous), "ops@acme.test");
  assert.equal(subtitle(anonymous), "");
});

test("a card never draws an empty heading", () => {
  assert.equal(title(entry({ issuer: "", label: "" })), "Untitled");
});

test("last used is coarse, because the question is coarse", () => {
  const now = 1_700_000_000_000;
  assert.equal(lastUsed(null, now), "Never used");
  assert.equal(lastUsed(now - 10_000, now), "Just now");
  assert.equal(lastUsed(now - 5 * 60_000, now), "5 minutes ago");
  assert.equal(lastUsed(now - 60 * 60_000, now), "1 hour ago");
  assert.equal(lastUsed(now - 3 * 24 * 3_600_000, now), "3 days ago");
});

/* A machine whose clock is behind the one that wrote the row. */
test("a timestamp from the future does not read as a negative age", () => {
  const now = 1_700_000_000_000;
  assert.equal(lastUsed(now + 60_000, now), "Just now");
});

test("every word must match, in any order, across every field", () => {
  const aws = entry({ issuer: "AWS", label: "root@acme.test", tags: ["prod"] });
  assert.equal(matches(aws, "aws root"), true);
  assert.equal(matches(aws, "root aws"), true);
  assert.equal(matches(aws, "prod"), true);
  assert.equal(matches(aws, "aws staging"), false);
  assert.equal(matches(entry(), "GITHUB"), true);
  assert.equal(matches(entry(), "   "), true);
});

const github = entry({ id: "1", collectionId: "acme", issuer: "GitHub" });
const aws = entry({ id: "2", collectionId: "acme", issuer: "AWS", rank: "W" });
const bank = entry({ id: "3", collectionId: "northwind", issuer: "Bank" });
const pinned = entry({
  id: "4",
  collectionId: "northwind",
  issuer: "Pin",
  pinned: true,
});
const binned = entry({ id: "5", collectionId: "acme", issuer: "Old", deletedAt: 1 });
const all = [github, aws, bank, pinned, binned];

test("a collection shows its own entries, and never the trash", () => {
  assert.deepEqual(visible(all, "acme", "").map((e) => e.id), ["1", "2"]);
});

test("pinned gathers from every client", () => {
  assert.deepEqual(visible(all, "pinned", "").map((e) => e.id), ["4"]);
});

test("the trash is shown only when it is asked for", () => {
  assert.deepEqual(visible(all, "trash", "").map((e) => e.id), ["5"]);
});

/*
  Choosing a client is a decision, and a search that reached past it would
  undo that decision on the first keystroke — leaving no way to ask the
  narrower question at all.
*/
test("a search stays inside the collection it was typed in", () => {
  // "bank" is in another client; asking for it from inside Acme finds
  // nothing, because that is what was asked.
  assert.deepEqual(visible(all, "acme", "bank"), []);
  assert.deepEqual(visible(all, "acme", "aws").map((e) => e.id), ["2"]);
});

test("All is the view that means everything, so a search there crosses clients", () => {
  assert.deepEqual(visible(all, "all", "bank").map((e) => e.id), ["3"]);
});

test("a search inside Pinned stays inside Pinned", () => {
  assert.deepEqual(visible(all, "pinned", "aws"), [], "aws is not pinned");
});

test("a search still does not reach into the trash", () => {
  assert.deepEqual(visible(all, "acme", "old"), []);
});

test("pinned entries come first, then whatever dragging decided", () => {
  const ordered = visible(all, "all", "");
  assert.equal(ordered[0]?.id, "4");
  assert.deepEqual(ordered.slice(1).map((e) => e.id), ["1", "3", "2"]);
});

if (failures > 0) {
  console.error(`${failures} failed`);
  process.exit(1);
}
