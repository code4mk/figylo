/**
 * How each line of the open file differs from HEAD.
 *
 * Its own module because two things draw it. The gutter puts a bar beside the
 * line number; the minimap paints the same information over the whole file at
 * once, which is what makes a change you cannot currently see findable — you
 * look at the map, you see where the green is, you click there.
 *
 * Keeping it here is what lets the minimap read it without importing the
 * editor surface, which imports the minimap. It also leaves `changeMarks` —
 * the part that is actually easy to get wrong, since git counts lines its own
 * way — as a function of a document and a diff, with tests.
 */

import { Range, RangeSet, StateEffect, StateField, Text } from "@codemirror/state";
import { gutter, GutterMarker } from "@codemirror/view";
import { GitFileDiff } from "../../services/git";

/** Above this, an all-new file stops being marked line by line. */
const MAX_MARKED_LINES = 20_000;

export type ChangeKind = "added" | "modified" | "deleted";

/**
 * The bar beside the line number saying how a line differs from HEAD.
 *
 * A class rather than `toDOM`, so the gutter element itself carries the colour
 * and there is no node per line to build and destroy — on a file where every
 * line is new that is the difference between one stylesheet rule and twenty
 * thousand divs.
 */
export class ChangeMarker extends GutterMarker {
  elementClass: string;

  constructor(readonly kind: ChangeKind) {
    super();
    this.elementClass = `cm-git-change cm-git-${kind}`;
  }

  eq(other: GutterMarker): boolean {
    return other instanceof ChangeMarker && other.kind === this.kind;
  }
}

const ADDED = new ChangeMarker("added");
const MODIFIED = new ChangeMarker("modified");
const DELETED = new ChangeMarker("deleted");

export const setGitChanges = StateEffect.define<GitFileDiff | null>();

/**
 * Turns git's hunks into one marker per affected line.
 *
 * A hunk covering no lines of this file is a pure deletion: there is nothing of
 * it left to mark, so the marker goes on the line the gap is now above, which
 * is the only place a reader could look for it.
 */
export function changeMarks(doc: Text, diff: GitFileDiff | null): RangeSet<GutterMarker> {
  if (!diff) return RangeSet.empty;

  const ranges: Range<GutterMarker>[] = [];
  const mark = (line: number, marker: ChangeMarker) => {
    if (line < 1 || line > doc.lines || ranges.length >= MAX_MARKED_LINES) return;
    ranges.push(marker.range(doc.line(line).from));
  };

  if (diff.untracked) {
    for (let line = 1; line <= doc.lines; line++) mark(line, ADDED);
    return RangeSet.of(ranges, true);
  }

  for (const hunk of diff.hunks) {
    if (hunk.lines === 0) {
      mark(hunk.line, DELETED);
      continue;
    }
    const marker = hunk.removed > 0 ? MODIFIED : ADDED;
    for (let line = hunk.line; line < hunk.line + hunk.lines; line++) mark(line, marker);
  }

  return RangeSet.of(ranges, true);
}

export const gitChangeField = StateField.define<RangeSet<GutterMarker>>({
  create: () => RangeSet.empty,
  update(marks, tr) {
    for (const effect of tr.effects) {
      if (effect.is(setGitChanges)) return changeMarks(tr.state.doc, effect.value);
    }
    /*
      Mapped through the edit rather than dropped. The marks are stale the
      moment anything is typed — git has not seen the change — but a mark that
      slides down with the line it was on is far closer to the truth than one
      left anchored to a byte offset, and the next save refetches the lot.
    */
    return marks.map(tr.changes);
  },
});

/** Its own column, between the line numbers and the fold arrows. */
export const gitChangeGutter = gutter({
  class: "cm-git-gutter",
  markers: (view) => view.state.field(gitChangeField),
  // Reserves the width up front, so the text doesn't shift sideways the first
  // time a file turns out to have changes.
  initialSpacer: () => MODIFIED,
});
