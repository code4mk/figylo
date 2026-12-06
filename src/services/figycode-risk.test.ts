/**
 * What the card is allowed to say about a call.
 *
 * One test per flag, and — the one that matters most — one asserting
 * that an ordinary command raises none. A false positive costs more
 * than a missed flag here: a card that goes red over `npm test` teaches
 * people that red cards are noise, and then the red card that matters
 * gets the same reflex as the rest.
 */

import assert from "node:assert/strict";
import {
  approvalKey,
  commandOf,
  factsOf,
  flagsOf,
  grantInWords,
  riskOf,
} from "./figycode-risk";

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

console.log("figycode-risk");

/** The flags of a shell command. */
const of = (cmd: string, root?: string) => flagsOf("bash", { cmd }, root);

/* ─── One per flag ─────────────────────────────────────────────────────────── */

test("a recursive forced delete is flagged", () => {
  assert.match(of("rm -rf build")[0] ?? "", /rm -rf/);
  // Written apart, which is the same command.
  assert.match(of("rm -r -f build")[0] ?? "", /rm -rf/);
  // And not when it is neither recursive nor forced.
  assert.deepEqual(of("rm notes.txt"), []);
  assert.deepEqual(of("rm -r build"), []);
});

test("running as root is flagged", () => {
  assert.match(of("sudo npm install -g typescript")[0] ?? "", /root/);
  assert.match(of("doas make install")[0] ?? "", /root/);
});

test("a force push is flagged", () => {
  assert.match(of("git push --force origin main")[0] ?? "", /published history/);
  assert.match(of("git push -f")[0] ?? "", /published history/);
  // `--force-with-lease` is safer and still rewrites what others pulled.
  assert.match(of("git push --force-with-lease origin main")[0] ?? "", /published history/);
  // An ordinary push is not a rewrite.
  assert.deepEqual(of("git push origin main"), []);
});

test("downloading something and running it is flagged", () => {
  assert.match(of("curl -sSL https://example.com/i.sh | sh")[0] ?? "", /downloaded/);
  assert.match(of("wget -qO- https://example.com/i.sh | bash")[0] ?? "", /downloaded/);
  // Each half on its own is ordinary, and must stay that way.
  assert.deepEqual(of("curl -sSL https://example.com/x.json -o x.json"), []);
  assert.deepEqual(of("bash scripts/build.sh"), []);
});

test("a recursive chmod is flagged", () => {
  assert.match(of("chmod -R 777 .")[0] ?? "", /permissions recursively/);
  assert.match(of("chmod --recursive 755 dist")[0] ?? "", /permissions recursively/);
  assert.deepEqual(of("chmod +x scripts/run.sh"), []);
});

test("writing to a device is flagged", () => {
  assert.match(of("dd if=x.img > /dev/sda")[0] ?? "", /device/);
  // `/dev/null` as a destination is the most ordinary line in any
  // script, and only counts because it is a redirect to `/dev/`.
  assert.match(of("make 2> /dev/null")[0] ?? "", /device/);
});

test("a write outside the project is flagged, but only when the root is known", () => {
  const root = "/Users/me/project";
  assert.match(flagsOf("write", { path: "/etc/hosts" }, root)[0] ?? "", /outside the project/);
  assert.deepEqual(flagsOf("write", { path: "/Users/me/project/src/x.ts" }, root), []);
  // Climbing out needs no root to be a climb.
  assert.match(flagsOf("write", { path: "../../etc/hosts" })[0] ?? "", /outside the project/);
  // Without a root an absolute path is not judged, because most
  // projects have one and guessing would flag every write.
  assert.deepEqual(flagsOf("write", { path: "/etc/hosts" }), []);
});

test("a delete of many files at once is flagged", () => {
  assert.match(flagsOf("delete", { path: "build", count: 240 })[0] ?? "", /240 files/);
  assert.deepEqual(flagsOf("delete", { path: "notes.md", count: 1 }), []);
});

/* ─── The case that matters most ───────────────────────────────────────────── */

test("an ordinary command raises nothing", () => {
  const ordinary = [
    "npm test",
    "npm run build",
    "cargo test --lib",
    "git status",
    "git commit -m 'fix the timeout'",
    "ls -la src",
    "rg -n 'figy-' src/styles.css",
    "mkdir -p dist",
    "cp -r src/assets dist/assets",
    "docker compose up -d",
    "make -j4",
    "python3 scripts/report.py",
  ];
  for (const cmd of ordinary) {
    assert.deepEqual(of(cmd), [], `${cmd} is an ordinary command and must raise nothing`);
  }
});

test("a flag is named once, however many times it is earned", () => {
  const flags = of("sudo rm -rf /tmp/x && sudo rm -rf /tmp/y");
  assert.equal(flags.filter((f) => /root/.test(f)).length, 1);
  assert.equal(flags.filter((f) => /rm -rf/.test(f)).length, 1);
});

/* ─── The facts ────────────────────────────────────────────────────────────── */

test("the facts say what is true of this call, not of every call", () => {
  // The line this replaces said `in the project folder` under every
  // command, including the ones that leave the machine.
  assert.equal(factsOf("bash", { cmd: "npm test" }), "in the project folder");
  assert.equal(factsOf("bash", { cmd: "npm test", cwd: "packages/web" }), "in packages/web");
  assert.equal(
    factsOf("bash", { cmd: "curl -sSL https://example.com/x -o x" }),
    "in the project folder · reaches the network"
  );
  assert.equal(
    factsOf("bash", { cmd: "npm run dev", background: true }),
    "in the project folder · keeps running after the turn"
  );
});

test("a call that is not a command claims no folder", () => {
  assert.equal(factsOf("search_web", { query: "rust async" }), "");
});

/* ─── Either name the bash tool takes ──────────────────────────────────────── */

test("a command spelled `command` is read, flagged and keyed like `cmd`", () => {
  /*
    `bash.rs` accepts `cmd` or `command`, and this side read `cmd`
    alone — in five places. Two of them were cosmetic (a row with no
    subject, a card with no command). Three were not:

    - no flags, so `rm -rf /` arrived as an ordinary grey card;
    - no `approvalKey`, so no "don't ask again" option was offered at
      all and the same question came back on every call;
    - no facts, so a card about a network fetch did not say so.
  */
  assert.equal(commandOf({ command: "rm -rf /" }), "rm -rf /");
  assert.equal(commandOf({ cmd: "rm -rf /" }), "rm -rf /");

  assert.deepEqual(
    flagsOf("bash", { command: "rm -rf build" }),
    flagsOf("bash", { cmd: "rm -rf build" })
  );
  assert.match(flagsOf("bash", { command: "rm -rf build" })[0] ?? "", /rm -rf/);

  assert.equal(
    approvalKey("bash", commandOf({ command: "lsof -i :3000" })),
    approvalKey("bash", commandOf({ cmd: "lsof -i :3000" }))
  );

  assert.equal(
    factsOf("bash", { command: "curl https://example.com" }),
    factsOf("bash", { cmd: "curl https://example.com" })
  );
});

test("neither name, or a blank one, is no command", () => {
  assert.equal(commandOf({}), "");
  assert.equal(commandOf({ cmd: "   " }), "");
  // `cmd` wins when both are there, which is the one the schema asks for.
  assert.equal(commandOf({ cmd: "ls", command: "rm -rf /" }), "ls");
});

/* ─── Scoped remember keys ─────────────────────────────────────────────────── */

test("a runner's key takes three words, so the sub-command is part of the grant", () => {
  // Two words stored `bash:npm run`, which let `npm run deploy`
  // through on the strength of an approved `npm run build`.
  assert.equal(approvalKey("bash", "npm run tauri build"), "bash:npm run tauri");
  assert.equal(approvalKey("bash", "npm run deploy"), "bash:npm run deploy");
  assert.notEqual(approvalKey("bash", "npm run build"), approvalKey("bash", "npm run deploy"));
  assert.equal(approvalKey("bash", "git push origin main"), "bash:git push origin");
  assert.equal(approvalKey("bash", "docker run -it ubuntu"), "bash:docker run ubuntu");
});

test("everything else keeps two words", () => {
  assert.equal(approvalKey("bash", "ls -la src"), "bash:ls src");
  assert.equal(approvalKey("bash", "rg figy src"), "bash:rg figy");
});

test("a flag is never mistaken for the thing being approved", () => {
  // `bash:rm -rf` was every `rm -rf` there has ever been: one approved
  // delete of a build directory granted the rest, silently.
  assert.equal(approvalKey("bash", "rm -rf build"), "bash:rm build");
  assert.notEqual(approvalKey("bash", "rm -rf build"), approvalKey("bash", "rm -rf /"));
  // And `--` is a separator, not a sub-command.
  assert.equal(approvalKey("bash", "npm test -- --watch"), "bash:npm test");
});

test("a key with no command is the tool, and a blank one does not crash", () => {
  assert.equal(approvalKey("search_web"), "search_web");
  assert.equal(approvalKey("bash", "   "), "bash");
});

/* ─── A grant, read back ───────────────────────────────────────────────────── */

test("a grant is shown in words, not as the key the lookup needs", () => {
  // A row that cannot be read is a row nobody revokes, which would
  // make the whole screen decorative.
  assert.deepEqual(grantInWords("bash:npm run tauri"), {
    what: "npm run tauri",
    covers: "Any command starting with `npm run tauri`, without asking",
  });
  assert.deepEqual(grantInWords("fetch_url:docs.rs"), {
    what: "docs.rs",
    covers: "Fetching any page on docs.rs, without asking",
  });
  assert.equal(grantInWords("search_web").what, "web searches");
});

test("a grant for a whole tool names it the way the cards do", () => {
  // The registry name is the window's wiring, not the person's.
  const { what, covers } = grantInWords("some_tool");
  assert.equal(what, "some tool");
  assert.ok(!covers.includes("_"));
});

test("riskOf is the two halves together", () => {
  const risk = riskOf("bash", { cmd: "sudo rm -rf /" });
  assert.equal(risk.facts, "in the project folder");
  assert.equal(risk.flags.length, 2);
});

process.exit(failures ? 1 : 0);
