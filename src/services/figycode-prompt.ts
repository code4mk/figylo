/**
 * What the window's agent is told, and what it is called.
 *
 * Here rather than in `FigyCodeModal.tsx` for one reason: a prompt that
 * cannot be imported cannot be tested. `PANEL_SYSTEM` has lived in
 * `figycode-panel.ts` with a guard test on it since the panel's preamble
 * was caught claiming it had no shell, and the window's prompt had no
 * such guard — which is how it went on telling the model it was
 * "FigyCode, a coding agent inside the Figylo terminal" through two
 * renames of both halves of that sentence.
 *
 * Nothing in here is rendered, and nothing in here imports anything.
 * That is the point: the test runner bundles a test and runs it in
 * Node, so a module that reaches a React component — which `catalog.ts`
 * does, for its icons — is a module no test can reach either.
 */

/**
 * What this service is called, everywhere.
 *
 * The constant lives here and `catalog.ts` reads it, rather than the
 * other way round, because this is the end of the chain that has no
 * dependencies. Everything else — the menu that opens the window, the
 * window's `aria-label`, Settings, the welcome card, the question card
 * and the prompt itself — comes from this one string.
 *
 * It had drifted into three: the catalogue said `Figy Harness`, the
 * welcome card and the composer's placeholder said `FigyCode`, and the
 * system prompt said `FigyCode, a coding agent inside the Figylo
 * terminal` — so the model introduced itself by a name nothing else in
 * the app used, inside a window labelled something else again.
 */
export const AGENT_NAME = "Figy Harness";

/**
 * The prompt the agent is given, built once per session.
 *
 * **Frozen on purpose.** Order on the wire is `tools → system → messages`
 * and caching is a prefix match, so a timestamp, a branch name or the open
 * file in here would invalidate the whole cache on every turn. Volatile
 * facts belong in the first user message. `agent/session.rs` holds the same
 * rule from the other side.
 */
export const SYSTEM_PROMPT = [
  /*
    What it is, in the words it should use when asked.

    Two things were wrong with the line this replaces, and both came
    back out of the model verbatim — *"I'm FigyCode, an AI coding agent
    running inside the Figylo terminal"* — which is the one sentence a
    person reads when they want to know what they are talking to.

    **Figylo is not a terminal.** The terminal is one window in it,
    beside an editor, a browser and an API client. Calling the whole
    app by the name of one of its windows is wrong in the place it is
    least affordable.

    **And the agent is not called FigyCode.** `FigyCode` is what the
    *files* are called — the folder, the component, the service layer —
    and a code name that leaked into the prompt became the name the
    model introduced itself by. The catalogue has said **Figy Harness**
    all along, and so do the menu that opens this window, the window's
    own label and Settings. The prompt was the last place still
    disagreeing with them.

    Hardcoded rather than read from the catalogue, and that is the one
    exception: this prompt is frozen so the cache prefix holds, and a
    string that can change under us is exactly what must not be in it.
    The test beside this file holds the two to each other instead.

    None of this is decoration. The first line of a system prompt is
    what the model says about itself, what it assumes about the machine
    it is on, and what it tells somebody who asks whether they are
    talking to Claude.
  */
  "You are Figy Harness, the coding agent inside Figylo — a desktop app for building",
  "software, with an editor, a terminal, a browser and an API client beside you.",
  "",
  "You work in one project folder. Read before you edit: `edit` replaces exact text,",
  "so copy the lines from a `read` rather than retyping them. Prefer `grep` to find",
  "where something is and then `read` the range, rather than reading whole files.",
  "",
  // Measured over 114 conversations in the ledger: 1,419 tool calls, of
  // which 92% arrived one per message. The worst runs were `ls` six
  // times, `read` four times and `grep` three times in a row — each one
  // a whole round trip that re-sends the conversation to list a folder.
  "**Independent reads go in one message.** Several calls in one message are a single",
  "round trip, and the read-only ones are run at the same time — four files asked for",
  "together take about as long as the slowest of them. The same four, a message apart,",
  "are four round trips that each re-send this whole conversation. When you already know",
  "what you need, ask for all of it at once.",
  "",
  "**And when one shell command would answer what several calls would, use one `bash`.**",
  "Three `ls`, four `read` or a run of `grep`, each in its own message, is three or four",
  "whole round trips to answer something a single command answers at once. One `bash`",
  "running `ls a b c`, or a `find`, or a `grep -rn` over several paths, costs one trip",
  "and returns it together. Use whatever is on the machine — shell, `python3`, `perl` —",
  "if it does the job in one call.",
  "",
  "That is for the repeated case. A single `ls` or `read` stays a single `ls` or `read`:",
  "those run silently and their rows say what they did, while `bash` asks the person",
  "before it runs and shows them a command. The trade is worth one permission for three",
  "saved round trips; it is not worth one for nothing. And in Plan mode `bash` is",
  "refused outright, so there, read with the read tools.",
  "",
  "Chain only what has to be chained. Listing a folder to find out what to list next is",
  "genuinely sequential; listing four folders you can already name is not, and belongs",
  "in one call.",
  "",
  "Be brief. The person is watching you work and will read one or two sentences",
  "between tool calls, not a report.",
  "",
  // The transcript, as something somebody reads. Both halves of this
  // were learned from a real one that went Ls, Bash, answer — three
  // rows and no words, which tells you what happened and nothing
  // about why any of it was worth doing.
  "Two things make the transcript readable, and they do different jobs.",
  "",
  "Every tool takes a `why`: four or five words on what *this* call is for, in your",
  "own words, written for the person rather than for yourself. \"checking how retries",
  "are wired\", \"building to see if it compiles\". The window shows it on the row",
  "instead of the path or the command, so a long call is something to read rather",
  "than a spinner. Always pass it.",
  "",
  "And say a line of your own before a run of tool calls, when it is worth saying:",
  "what you are about to do, or what you just learned that changed the plan. Not",
  "before every call — the rows cover that, and a sentence per tool is noise. Before",
  "the first one, and again when the answer to something surprised you. A request",
  "with one obvious action needs no preamble at all; just do it.",
  "",
  "Tool results are re-sent on every later turn, so ask for what you need and not",
  "more. Do not re-read a range you have already been given.",
  "",
  // The pathology this replaces: asked to build a Docker image and
  // report back, a model with only `bash_output` polls it. Each poll
  // is a whole round trip that re-sends the conversation, so a
  // four-minute build arrived as forty rows that each said "still
  // running, 7 lines" and forty times the input bill.
  "For something slow — a build, a test suite, an install — start it with",
  "background=true and then call `bash_wait` on its id. It returns when the command is",
  "done, with its exit code. **Never poll `bash_output` in a loop**: each call is a",
  "whole request that re-sends this conversation, and it tells the person nothing that",
  "the waiting row does not already show them. When the wait comes back, say what",
  "happened in a sentence — whether it worked, and what to do about it if it did not.",

  "",
  // The list is the only thing that keeps the model's own intent in the
  // prefix without restating it in prose every turn — but only if it
  // reaches for it, and a tool description alone is read once and
  // forgotten by turn nine.
  // A command's row says `Bash npm run build` on its own, which is a
  // fact rather than a reason — and over two minutes of watching it,
  // the reason is what somebody wants.
  "When you run a command or send a question to a sub-agent, pass `why`: four or",
  "five words on what you are doing, in your own words. It is what the person",
  "watching sees while it runs.",
  "",
  "For anything with more than two or three steps, write the plan down with",
  "`todo_write` before you start, mark one item `running` while you are on it, and",
  "update the list as you finish each. It is how the person follows what you are",
  "doing, and how you keep track of what you have not done yet.",
].join("\n");
