/**
 * What a pending call actually does, read off the call itself.
 *
 * The card used to say `in the project folder` under every command,
 * which is a sentence rather than a fact: it said the same thing about
 * `npm test` and about `curl … | sh`, and a line that cannot be wrong
 * is a line nobody reads. What it should say is whatever is true of
 * *this* call — where it runs, whether it leaves the machine, whether
 * it outlives the turn.
 *
 * And a short list of named reasons to look twice. Not a score, not a
 * severity: a flag names the thing it saw, in the words of the command
 * it saw it in, because `rm -rf` means something to the person reading
 * and `risk: high` does not.
 *
 * Pure, and in its own module, because this is the half of consent that
 * can be tested exhaustively — one test per flag, and one asserting an
 * ordinary command raises none. A false positive here costs more than a
 * missing flag: a card that cries wolf over `npm test` teaches people to
 * approve red cards.
 */

/** The shells a download can be piped into. */
const SHELLS = new Set(["sh", "bash", "zsh", "fish", "dash", "ksh", "python", "python3"]);

/** Commands that fetch something from the network. */
const FETCHERS = new Set(["curl", "wget", "http", "httpie"]);

/** Running as somebody else. */
const ELEVATORS = new Set(["sudo", "doas", "su"]);

/**
 * Command heads whose *second* word is part of what was approved.
 *
 * `npm` alone is meaningless as a grant — `npm test` and `npm publish`
 * are not the same permission — and two words is enough for most of
 * them. These are the ones where two words is still a blanket: the
 * second word is the runner's own sub-command, so `npm run` covers
 * `npm run deploy` just as happily as the `npm run build` that was
 * approved.
 *
 * Mirrored exactly in `policy.rs`, which computes the key the grant is
 * looked up under. The two must agree: the label on the option promises
 * what will be stored, and a promise the backend does not keep is worse
 * than no promise.
 */
export const RUNNERS = new Set([
  "npm",
  "npx",
  "pnpm",
  "yarn",
  "bun",
  "make",
  "docker",
  "cargo",
  "git",
]);

/**
 * The key a "stop asking" is stored under, and shown on the option.
 *
 * Two words, or three for a runner. `policy.rs:approval_key` computes
 * the same string on the other side; the test here and the test there
 * assert the same examples, which is the only thing keeping them in
 * step.
 */
export function approvalKey(tool: string, command?: string): string {
  if (!command) return tool;
  /*
    Flags are skipped, and that is a fix rather than a tidy-up.

    Counting them, `rm -rf build` keyed on its first two words as
    `bash:rm -rf` — which is every `rm -rf` there has ever been.
    Approving one recursive delete of a build directory granted
    recursive deletes of anything, for the session, silently.
  */
  const words = command
    .trim()
    .split(/\s+/)
    .filter((word) => word && !word.startsWith("-"));
  if (words.length === 0) return tool;
  const take = RUNNERS.has(words[0]!) ? 3 : 2;
  return `${tool}:${words.slice(0, take).join(" ")}`;
}

/**
 * A stored grant, said in words rather than in its key.
 *
 * The list is read to answer "what did I agree to", and `bash:npm run
 * tauri` is not an answer to that — it is the shape the lookup needs.
 * A row that cannot be read is a row nobody revokes, which would make
 * the whole screen decorative.
 *
 * Takes the key apart rather than storing a sentence beside it: there
 * is one copy of a grant and it is the key, so a sentence stored
 * alongside would be a second thing to keep in step.
 */
export function grantInWords(grant: string): { what: string; covers: string } {
  const at = grant.indexOf(":");
  const tool = at < 0 ? grant : grant.slice(0, at);
  const scope = at < 0 ? "" : grant.slice(at + 1);

  if (tool === "bash" && scope) {
    return {
      what: scope,
      covers: `Any command starting with \`${scope}\`, without asking`,
    };
  }
  if (tool === "fetch_url" && scope) {
    return { what: scope, covers: `Fetching any page on ${scope}, without asking` };
  }
  if (tool === "search_web") {
    return { what: "web searches", covers: "Searching the web, without asking" };
  }
  /*
    Anything else is a tool granted whole. Named with its written name
    rather than its registry name, for the reason `questionFor` is:
    the registry name is the window's wiring, not the person's.
  */
  const written = tool.replace(/_/g, " ");
  return { what: written, covers: `Every ${written} call, without asking` };
}

/* ─── Reading a command ────────────────────────────────────────────────────── */

/**
 * A command line, split where the shell would split it.
 *
 * Pipes and `&&` matter because the dangerous shape is a pair: a
 * download is ordinary, a shell is ordinary, and `curl … | sh` is
 * neither. Crude on purpose — this is a reader for a warning line, not
 * a shell, and a quoted `|` costing a false positive is the right way
 * for it to be wrong.
 */
function segments(command: string): string[][] {
  return command
    .split(/\|\||&&|[;|\n]/)
    .map((part) => part.trim().split(/\s+/).filter(Boolean))
    .filter((words) => words.length > 0);
}

/** The flags of a segment, as single letters — `-rf` is `r` and `f`. */
function letters(words: string[]): Set<string> {
  const found = new Set<string>();
  for (const word of words) {
    if (!word.startsWith("-") || word.startsWith("--")) continue;
    for (const letter of word.slice(1)) found.add(letter);
  }
  return found;
}

/** Whether a segment runs `name`, looking past `sudo` and `env`. */
function runs(words: string[], name: string): boolean {
  const head = words.find((word) => !ELEVATORS.has(word) && word !== "env" && !word.includes("="));
  return head === name;
}

/* ─── Which argument is the command ───────────────────────────────────────── */

/**
 * The command a call is about, whichever way the model spelled it.
 *
 * `bash.rs` accepts `cmd` **or** `command` — `arg_str_any(args, &["cmd",
 * "command"], …)` — so every reader of that argument has to accept both
 * or it is asking a different question from the one the tool answers.
 *
 * Three places had already been caught reading `cmd` alone: the row's
 * subject (a row reading `Bash` with nothing beside it), the permission
 * card (no command shown, no "don't ask again" offered, so the same
 * question on every call) and the approval key. These two were the
 * fourth and fifth, and they are the ones that matter most — a model
 * that spelled it `command` got **no danger flags at all**, so an
 * `rm -rf /` would have arrived as an ordinary card with a quiet grey
 * edge and an offer to stop asking.
 *
 * One function, exported, so the next reader has somewhere to go
 * instead of typing the literal again.
 */
export function commandOf(args: Record<string, unknown>): string {
  for (const key of ["cmd", "command"]) {
    const value = args[key];
    if (typeof value === "string" && value.trim()) return value;
  }
  return "";
}

/* ─── The flags ────────────────────────────────────────────────────────────── */

/**
 * Named reasons to look twice, in the words of the thing that caused them.
 *
 * Each is a short clause, and each names what it saw. Order is by how
 * much it would cost to be wrong about, because the first one is the
 * one that gets read.
 */
export function flagsOf(
  tool: string,
  args: Record<string, unknown>,
  root?: string
): string[] {
  const flags: string[] = [];
  const command = commandOf(args);

  if (command) {
    const parts = segments(command);

    for (const words of parts) {
      const flagged = letters(words);

      /* A recursive, forced delete. The one that does not ask twice. */
      if (runs(words, "rm") && flagged.has("r") && flagged.has("f")) {
        flags.push("deletes a directory tree, without confirming (`rm -rf`)");
      }

      /* Root. Whatever else it does, it does it to the whole machine. */
      if (words.some((word) => ELEVATORS.has(word))) {
        flags.push("runs as root (`sudo`)");
      }

      /* A force push rewrites what other people have already pulled. */
      if (
        runs(words, "git") &&
        words.includes("push") &&
        words.some((w) => w === "--force" || w === "-f" || w.startsWith("--force-with-lease"))
      ) {
        flags.push("rewrites published history (`git push --force`)");
      }

      /* Permissions, recursively, over whatever it was pointed at. */
      if (runs(words, "chmod") && (flagged.has("R") || words.includes("--recursive"))) {
        flags.push("changes permissions recursively (`chmod -R`)");
      }

      /* Writing over a device. */
      if (words.some((word) => word.startsWith("/dev/") || word.endsWith("/dev/sda"))) {
        if (/>\s*\/dev\//.test(command)) flags.push("writes to a device (`> /dev/…`)");
      }
    }

    /*
      Downloaded, then run.

      Checked across segments rather than within one, because that is
      what the shape is: the fetch is in one and the shell is in the
      next, and neither half is remarkable on its own.
    */
    const fetches = parts.some((words) => FETCHERS.has(words[0] ?? ""));
    const intoShell = parts.slice(1).some((words) => SHELLS.has(words[0] ?? ""));
    if (fetches && intoShell) {
      flags.push("runs code downloaded from the network (`curl … | sh`)");
    }
  }

  /*
    A write outside the project.

    Needs the root to be sure, and says nothing without it rather than
    guessing — an absolute path is not by itself outside anything, and
    most projects have one.
  */
  for (const key of ["path", "to", "from"]) {
    const value = args[key];
    if (typeof value !== "string" || !value) continue;
    if (outside(value, root)) {
      flags.push(`writes outside the project (\`${value}\`)`);
      break;
    }
  }

  /* A delete that is not of one thing. */
  const count = typeof args.count === "number" ? args.count : null;
  if ((tool === "delete" || tool === "move") && count !== null && count > MANY) {
    flags.push(`${count} files at once`);
  }

  return [...new Set(flags)];
}

/** Where "a few files" stops and "a lot of files" starts. */
const MANY = 10;

/**
 * Whether a path leaves the project.
 *
 * `..` is enough on its own: inside a project root nothing needs it,
 * and a path that climbs is a path whose destination the card cannot
 * show you. An absolute path is judged against the root when there is
 * one, and left alone when there is not.
 */
function outside(path: string, root?: string): boolean {
  if (path.split("/").includes("..")) return true;
  if (!path.startsWith("/")) return false;
  if (!root) return false;
  const base = root.endsWith("/") ? root : `${root}/`;
  return path !== root && !path.startsWith(base);
}

/* ─── The facts ────────────────────────────────────────────────────────────── */

/**
 * What is true of this call, in one line.
 *
 * Only what can be read off the call. The old line claimed the project
 * folder for every command, including the ones that reach the network
 * and the ones that outlive the turn — so the facts people needed were
 * exactly the ones it did not carry.
 */
export function factsOf(tool: string, args: Record<string, unknown>): string {
  const parts: string[] = [];
  const command = commandOf(args);

  const cwd = typeof args.cwd === "string" && args.cwd ? args.cwd : null;
  if (tool === "bash") parts.push(cwd ? `in ${cwd}` : "in the project folder");

  if (command && segments(command).some((words) => FETCHERS.has(words[0] ?? ""))) {
    parts.push("reaches the network");
  }

  if (args.background) parts.push("keeps running after the turn");

  return parts.join(" · ");
}

export interface Risk {
  /** What is true of the call, in one line. */
  facts: string;
  /** Named reasons to look twice. Empty for an ordinary call. */
  flags: string[];
}

/**
 * Everything the card needs to say about what it is asking.
 *
 * `flags` being non-empty is what turns the card red and moves the
 * selection off `Yes` — the one place in this window where the default
 * answer should not be the agreeable one.
 */
export function riskOf(
  tool: string,
  args: Record<string, unknown>,
  root?: string
): Risk {
  return { facts: factsOf(tool, args), flags: flagsOf(tool, args, root) };
}
