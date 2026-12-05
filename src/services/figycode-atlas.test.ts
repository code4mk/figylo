/**
 * The Atlas settings form, at the one seam that can lose a value.
 *
 * The panel edits an `AtlasView` and has to send `atlas_save` the settings
 * half of it. That half was listed by hand in the component, which is a
 * field dropped the day somebody adds one: the box accepts a value, Save
 * reports success, and the value is gone on the next read, with nothing
 * anywhere saying so.
 *
 * `ATLAS_SETTING_KEYS` makes the omission a type error — `tsc` names the
 * missing field — and these tests cover what a type cannot: that the
 * keychain facts stay out of the payload, and that a falsy value is sent
 * rather than quietly skipped.
 */

import assert from "node:assert/strict";
import { ATLAS_SETTING_KEYS, atlasDraft, type AtlasView } from "./figycode-agent";

let failures = 0;
function test(name: string, body: () => void) {
  try {
    body();
    console.log(`  ok  ${name}`);
  } catch (error) {
    failures += 1;
    console.log(`  not ok  ${name}`);
    console.log(`    ${error instanceof Error ? error.message : String(error)}`);
  }
}

console.log("atlas settings");

function view(over: Partial<AtlasView> = {}): AtlasView {
  return {
    enabled: true,
    milvusUri: "https://in03-abc.serverless.aws-eu-central-1.cloud.zilliz.com",
    milvusCollection: "figy_atlas",
    milvusDatabase: "db_d0209902631e849",
    milvusUsername: "",
    embedBaseUrl: "https://api.openai.com/v1",
    embedModel: "text-embedding-3-small",
    embedDimensions: 1536,
    embedPricePerMillion: 0.02,
    embedConcurrency: 4,
    hasMilvusToken: true,
    hasEmbeddingKey: true,
    keychainError: null,
    ...over,
  };
}

test("every settable field reaches the payload", () => {
  const draft = atlasDraft(view()) as unknown as Record<string, unknown>;
  for (const key of ATLAS_SETTING_KEYS) {
    assert.ok(key in draft, `${key} was not sent`);
  }
  assert.equal(draft.milvusUri, view().milvusUri);
});

test("the keychain facts are not settings and do not go back", () => {
  const draft = atlasDraft(view()) as unknown as Record<string, unknown>;
  for (const key of ["hasMilvusToken", "hasEmbeddingKey", "keychainError"]) {
    assert.ok(!(key in draft), `${key} is read-only and must not be sent back`);
  }
  assert.equal(Object.keys(draft).length, ATLAS_SETTING_KEYS.length);
});

test("a field that is empty, false, zero or null is still sent", () => {
  // The bug this guards is a picker that skips falsy values: clearing the
  // URI would then leave the old one stored, and the form would show an
  // empty box over a configuration that still points somewhere.
  const draft = atlasDraft(
    view({
      enabled: false,
      milvusUri: "",
      embedDimensions: null,
      embedPricePerMillion: null,
      embedConcurrency: 0,
    }),
  ) as unknown as Record<string, unknown>;
  assert.equal(draft.enabled, false);
  assert.equal(draft.milvusUri, "");
  assert.equal(draft.embedDimensions, null);
  assert.equal(draft.embedPricePerMillion, null);
  assert.equal(draft.embedConcurrency, 0);
  assert.equal(Object.keys(draft).length, ATLAS_SETTING_KEYS.length);
});

test("the draft is a copy, so editing the form after it does not change what was sent", () => {
  const live = view();
  const draft = atlasDraft(live);
  live.milvusUri = "https://somewhere-else";
  assert.notEqual(draft.milvusUri, live.milvusUri);
});

process.exit(failures ? 1 : 0);
