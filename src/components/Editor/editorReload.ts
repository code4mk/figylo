/**
 * What changed between the text on screen and the text now on disk.
 *
 * A file the editor has open is rewritten under it all the time — an agent
 * editing the project, a formatter, a `git checkout` — and the buffer has to
 * follow. Replacing the whole document is the obvious way to do that and the
 * wrong one: every position in the document moves, so the view has nothing
 * left to hold on to and the reader is thrown to another part of the file for
 * a change of two lines they may not even have been looking at.
 *
 * So the reload is expressed as the one replacement that actually differs —
 * the common beginning and the common end are left alone, which is what lets
 * the scroll anchor, the selection and the undo history survive it.
 *
 * One range rather than a real diff. Two edits far apart produce a range
 * spanning both, which is still bounded by the part of the file that changed,
 * and the common case — an agent rewriting one function — is exact. A proper
 * diff would buy very little here and costs an algorithm to be wrong in.
 */

export interface TextEdit {
  /** Offsets into the *current* text, in UTF-16 code units, as CodeMirror counts. */
  from: number;
  to: number;
  insert: string;
}

/** Whether `code` is the trailing half of a surrogate pair. */
function isLowSurrogate(code: number): boolean {
  return code >= 0xdc00 && code <= 0xdfff;
}

/** Null when the two are already the same text, and nothing has to be done. */
export function reloadEdit(current: string, next: string): TextEdit | null {
  if (current === next) return null;

  const shortest = Math.min(current.length, next.length);

  let prefix = 0;
  while (prefix < shortest && current.charCodeAt(prefix) === next.charCodeAt(prefix)) {
    prefix++;
  }
  // Never between the halves of a surrogate pair: an edit that starts there
  // replaces half a character, and both texts are measured in code units.
  if (prefix > 0 && isLowSurrogate(next.charCodeAt(prefix))) prefix--;

  let suffix = 0;
  while (
    suffix < shortest - prefix &&
    current.charCodeAt(current.length - 1 - suffix) ===
      next.charCodeAt(next.length - 1 - suffix)
  ) {
    suffix++;
  }
  if (suffix > 0 && isLowSurrogate(next.charCodeAt(next.length - suffix))) suffix--;

  return {
    from: prefix,
    to: current.length - suffix,
    insert: next.slice(prefix, next.length - suffix),
  };
}
