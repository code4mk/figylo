/**
 * Whether a burst of filesystem changes could have moved a file's diff.
 *
 * Its own module because of what getting it wrong does, in both directions.
 * Too narrow and the diff on screen quietly stops following the file — the
 * failure nobody reports, because a diff that has not changed looks exactly
 * like a file that has not changed. Too wide and every burst anywhere in the
 * repository spawns a `git diff` for a panel whose answer cannot have moved,
 * which is what this replaced: an agent editing one corner of a project had
 * the editor re-reading an unrelated diff several times a second.
 *
 * It is the same shape as `fs_watch.rs`'s `is_interesting`, at the far end of
 * the same wire, and it is here rather than inline for the same reason that
 * one has tests.
 */

import { isLinux } from "../../services/platform";

/** What the watcher reports: a burst's paths, or the news that it overflowed. */
export interface Burst {
  paths: string[];
  overflow: boolean;
}

/**
 * Matched the way the editor matches its open buffers against a burst: folded
 * off Linux, because macOS and Windows do, and the watcher's spelling of a
 * path and git's do not have to agree.
 */
function fold(path: string): string {
  return isLinux ? path : path.toLowerCase();
}

/** Anything the watcher lets through from inside `.git` means the repo moved. */
const REPO_SIGNAL = /[/\\]\.git[/\\]/;

/**
 * Two ways a burst can move the diff of `path` against HEAD.
 *
 * The file was written, which is the obvious one. Or the repository moved
 * under it — a commit, a checkout, a pull in the pane behind — which changes
 * what the file is being compared against while leaving the file alone. The
 * watcher forwards exactly four things from inside `.git` and they are
 * exactly those signals, so anything it reports from there counts.
 *
 * An overflowing burst arrived with no list at all, having dropped thousands
 * of paths, so it counts as having moved anything: calling a diff current on
 * the strength of a list known to be incomplete is how one goes stale.
 */
export function diffMovedBy(burst: Burst, path: string): boolean {
  if (burst.overflow) return true;
  const key = fold(path);
  return burst.paths.some((written) => {
    const seen = fold(written);
    return seen === key || REPO_SIGNAL.test(seen);
  });
}
