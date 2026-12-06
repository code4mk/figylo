/**
 * Opening a URL that came from somewhere else, somewhere else.
 *
 * A search result, a fetched page, a line of terminal output: all three
 * put a URL in front of a person, and all three got it from outside the
 * app — from a search provider, from a page's own markup, from whatever
 * a command printed. Clicking one should open the browser.
 *
 * ## Why not an `<a href>` and nothing else
 *
 * This is a webview. A plain link whose target the webview honours
 * navigates *the app* to that page — the window stops being FigyCode
 * and becomes a web page, with no address bar and no way back. Every
 * terminal in this project already knew that and called the shell
 * opener instead; the transcript's own page view did not, and shipped
 * a bare `target="_blank"` that depended on the webview's goodwill.
 * So: one helper, and the anchor keeps its `href` only so that "copy
 * link address" still works.
 *
 * ## Why the scheme is checked here and not in `api/url.ts`
 *
 * That one is the API client's address bar, and is *deliberately*
 * permissive: it refuses an empty bar and leaves every other judgement
 * to the server, because a client that argues with its user about what
 * a URL is, is worse than one that shows the error. The opposite is
 * wanted here. Nothing in this path was typed by the person — it was
 * fetched — and the thing on the end of it is the operating system's
 * "open this", which will happily be given a `file:` path or a
 * `javascript:` string by a page that would like one opened.
 */

import { invoke } from "@tauri-apps/api/core";

/**
 * The web, and nothing else.
 *
 * `mailto:` and `tel:` are real and reasonable and not here, because
 * nothing in a transcript currently produces one; the list grows when
 * something does, rather than in advance.
 */
const WEB = new Set(["http:", "https:"]);

/**
 * A URL worth handing to the browser, or `null`.
 *
 * `null` for anything not plainly the web: no scheme at all (a bare
 * `example.com` is a guess, and guessing where to send somebody is
 * worse than not sending them), a scheme that reaches off the web, or
 * a string that is not a URL. The caller draws text rather than a link
 * for `null` — the same rule a path with no root gets in
 * `figycode-open.ts`: a control that cannot work should not look like
 * one that can.
 *
 * What comes back is normalised, which matters because it is about to
 * be handed to an opener as one argument: a non-Latin path arrives
 * percent-encoded, and the displayed text stays whatever the view was
 * already showing.
 */
export function externalUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed === "") return null;

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }

  // `protocol` is already lower-cased by the parser, so `HTTPS://` is
  // the same scheme — which a title-cased URL in a search result is.
  return WEB.has(parsed.protocol) ? parsed.href : null;
}

/**
 * Open it in the browser, or do nothing.
 *
 * `window.open` is the fallback for a build with no shell permission,
 * which is how all three terminals have always written this; silence
 * is the fallback for a URL that should not be opened at all.
 */
export function openExternal(raw: string): void {
  const url = externalUrl(raw);
  if (!url) return;
  invoke("plugin:shell|open", { path: url }).catch(() => {
    window.open(url, "_blank", "noopener,noreferrer");
  });
}
