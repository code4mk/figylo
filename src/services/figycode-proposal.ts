/**
 * How much of a proposal fits on the card, and what stands in for the rest.
 *
 * The card asks one question — *this is about to happen, do you want it
 * to* — and it was answering a different one. A 200-line diff went onto
 * it in full, capped at `34vh` and scrolled, which meant the thing you
 * had to read to decide was a scrolling pane inside a card inside a
 * window, and the options moved every time the question changed. The
 * card is the decision; the detail is the evidence, and evidence that
 * long belongs somewhere you can actually read it.
 *
 * So the card is fixed-height: a headline, at most three lines, the
 * options, the keyboard line. Anything longer collapses to one line
 * saying how much there is, and ⌘D opens the whole of it.
 *
 * Pure, and separate from the component, because "does this fit" is the
 * kind of thing that is obvious until a heredoc arrives: the question is
 * how many *rendered lines* a proposal is, which is not the length of
 * any one of its fields.
 */

import { diffSize, type Prompt } from "./figycode-blocks";

/**
 * The lines of proposal a card shows before it stops showing any.
 *
 * It was three, and the three was doing real work: the card hung off
 * the top of the composer without moving it, which capped the card,
 * and once the options and the keyboard line had their fixed share
 * three was what was left. Past that it collapsed to one line and ⌘D.
 *
 * Both halves of that have since stopped being true. The card is in
 * the bottom bar now, in the flow, so it is free to be taller — and
 * the proposal is a pane with a `max-height` of its own, so a long
 * one scrolls inside a card whose height does not change. There is
 * nothing left for a three-line cap to protect.
 *
 * What it costs to be wrong about this is the thing that matters: a
 * new file collapsed to `+84 over 84 lines`, which is being asked to
 * approve writing a file whose contents are not on the screen. ⌘D
 * showed them, and a key you have to know about is not consent.
 *
 * So the number is about rendering cost rather than reading: 400 is
 * `figycode-diff`'s own `MAX_LINES`, the point past which it stops
 * diffing line by line because nobody reads a change that size one
 * line at a time. Past it, one line and ⌘D, as before.
 */
export const CARD_LINES = 400;

/**
 * What a proposal costs in rendered lines.
 *
 * Counted across the fields rather than per field, because the card
 * draws them stacked: a two-line command with one line of facts is
 * three lines, and the cap is about the card's height, not any field's.
 *
 * `command` is split because a heredoc is one string and many lines —
 * the case that made the old card tall without anything looking long.
 */
export function proposalLines(prompt: Prompt): number {
  const command = prompt.command ? prompt.command.split("\n").length : 0;
  const facts = prompt.facts ? 1 : 0;
  const steps = prompt.steps?.length ?? 0;
  const diff = prompt.diff?.length ?? 0;
  return command + facts + steps + diff;
}

/**
 * One line standing in for a proposal too long to show.
 *
 * Says how much there is, in the terms of whatever it is made of, so
 * the choice to open it is an informed one: `40 lines of shell` and
 * `+12 −3 over 200 lines` are different decisions, and a count of
 * "lines" alone would have flattened them into the same one.
 *
 * Never empty. Everything that reaches here is long enough to have been
 * cut, so there is always something to count.
 */
export function proposalSummary(prompt: Prompt): string {
  const parts: string[] = [];

  if (prompt.diff?.length) {
    parts.push(`${diffSize(prompt.diff)} over ${lines(prompt.diff.length)}`);
  }
  if (prompt.command) {
    const count = prompt.command.split("\n").length;
    parts.push(count > 1 ? `${lines(count)} of shell` : "one command");
  }
  if (prompt.steps?.length) {
    parts.push(prompt.steps.length === 1 ? "1 step" : `${prompt.steps.length} steps`);
  }
  /*
    `facts` is one line and never the reason something was cut, so it
    is not counted — but it is the only part naming what gets touched,
    and a summary of an edit that does not say where is not a summary.
  */
  if (prompt.facts && parts.length === 0) parts.push(prompt.facts);

  return parts.join(" · ");
}

function lines(n: number): string {
  return n === 1 ? "1 line" : `${n} lines`;
}

/**
 * The proposal, as the card should draw it.
 *
 * Two shapes, and deliberately not three. A proposal either fits, in
 * which case it is shown whole, or it does not, in which case it
 * collapses to one line — there is no "first three lines of the diff",
 * because three lines of a 200-line diff is not a smaller version of
 * it, it is a misleading one. The first three lines of a diff that
 * deletes a file are three lines of context.
 */
export type Fitted =
  | { kind: "whole" }
  | { kind: "collapsed"; summary: string; lines: number };

export function fitProposal(prompt: Prompt): Fitted {
  const count = proposalLines(prompt);
  if (count <= CARD_LINES) return { kind: "whole" };
  return { kind: "collapsed", summary: proposalSummary(prompt), lines: count };
}

/**
 * Whether there is anything for ⌘D to open.
 *
 * A collapsed proposal always has something; a whole one does not,
 * and offering the key there would open a dialog showing exactly what
 * is already on screen.
 */
export function hasDetails(prompt: Prompt): boolean {
  return fitProposal(prompt).kind === "collapsed";
}

/**
 * The keyboard line under the options.
 *
 * Built rather than stored so the ⌘D half appears exactly when the key
 * does. A footer that mentions a key which does nothing is the way a
 * shortcut earns a reputation for being unreliable — the same argument
 * `commandRunning` makes for ctrl+b.
 */
export function footerFor(prompt: Prompt): string {
  return hasDetails(prompt) ? `${prompt.footer} · ⌘D details` : prompt.footer;
}
