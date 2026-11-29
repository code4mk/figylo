/**
 * What the spinner says while there is nothing useful to say.
 *
 * The running line used to read `Grep…`, then `Read…`, then `Edit…` —
 * the name of whichever tool had most recently started. It was honest
 * and it was redundant twice over: the row for that exact call is on
 * screen a few pixels above with a spinner of its own, and a label
 * that changes six times in four seconds reads as flicker rather than
 * as information.
 *
 * So the line says something with no information in it at all, which
 * is the point. A spinner's job is to say *the thing is alive*, and a
 * word that changes every few seconds does that better than a ring
 * that cannot tell a working session from a wedged one. The detail
 * lives where detail belongs: in the rows, which now say what each
 * call is doing and why.
 *
 * **The verbs never replace something worth reading.** A retry, a
 * compaction, anything the session actually needs to tell you keeps
 * the line — see `figycode-session.ts`, where those are the only
 * statuses that are still a string.
 *
 * ## The list
 *
 * Ours, not borrowed. Every one is a single capitalised gerund, which
 * is a rule a test enforces: they sit in a fixed-width line next to a
 * clock, and a two-word verb makes the elapsed time jump sideways
 * every time it comes round.
 *
 * Half of them are what a machine does and half are what a person
 * does when they are thinking, because that mix is the joke and the
 * joke is the reason anybody tolerates a spinner for two minutes.
 * Nothing here claims progress — no `Almost there`, no `Finishing up`.
 * A spinner that lies about how far along it is the one kind nobody
 * forgives.
 */
export const WORKING_VERBS: string[] = [
  "Thinking",
  "Pondering",
  "Mulling",
  "Chewing",
  "Rummaging",
  "Spelunking",
  "Noodling",
  "Tinkering",
  "Whittling",
  "Untangling",
  "Deliberating",
  "Puzzling",
  "Scheming",
  "Plotting",
  "Reckoning",
  "Divining",
  "Percolating",
  "Simmering",
  "Brewing",
  "Marinating",
  "Fermenting",
  "Compiling",
  "Computing",
  "Churning",
  "Grinding",
  "Crunching",
  "Chugging",
  "Whirring",
  "Buzzing",
  "Humming",
  "Cogitating",
  "Ruminating",
  "Contemplating",
  "Wondering",
  "Squinting",
  "Rooting",
  "Digging",
  "Foraging",
  "Assembling",
  "Fabricating",
  "Forging",
  "Conjuring",
  "Summoning",
  "Wrangling",
  "Herding",
  "Shuffling",
  "Juggling",
  "Finagling",
  "Bodging",
  "Yak-shaving",
];

/**
 * A verb that is not the one on screen.
 *
 * Random rather than in order, because a cycle somebody can predict
 * stops being a sign of life about four turns in — once you know
 * `Pondering` is followed by `Mulling`, a frozen window and a working
 * one look the same again.
 *
 * Never repeats immediately, which is the whole of the state it
 * keeps. Two `Churning`s in a row reads as a stuck label, which is
 * exactly the impression this exists to avoid.
 */
export function nextVerb(current?: string): string {
  const pool = current ? WORKING_VERBS.filter((verb) => verb !== current) : WORKING_VERBS;
  return pool[Math.floor(Math.random() * pool.length)];
}

/**
 * How long a verb stays up.
 *
 * Long enough to read and not so long that it reads as stuck. Under
 * two seconds is a strobe over a transcript that is already moving;
 * much over four and the thing stops looking alive, which is the one
 * job it has.
 */
export const VERB_MS = 3200;
