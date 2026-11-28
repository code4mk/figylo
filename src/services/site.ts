/**
 * The project's public addresses.
 *
 * Mirrored from `frontend/lib/site.ts`, which is the marketing site's own
 * config and the place these are decided. They are duplicated rather than
 * imported because that file belongs to a separate Next.js app with its own
 * `package.json` — the app cannot reach into it, and a build-time share for
 * two strings would cost more than it saves.
 *
 * `package.json`'s `homepage` still says `figyterm.code4mk.org`, from before
 * the rename. It is stale rather than authoritative; the site's own config
 * moved to `figylo.dev` and is what these follow.
 */

/** Figylo's own site. */
export const SITE_URL = "https://figylo.dev";

/** Who makes it. */
export const AUTHOR = "code4mk.org";
export const AUTHOR_URL = "https://code4mk.org";

/** The year a copyright line should name: this one. */
export function currentYear(): number {
  return new Date().getFullYear();
}
