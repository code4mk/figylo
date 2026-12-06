/**
 * A tool's result, drawn as the thing it is.
 *
 * Every tool fills `detail` — the structured half of its answer, which
 * never enters the conversation and exists only so the window can draw
 * something better than the sentence the model is reading. The window
 * read six keys of it and printed the rest as a monospace blob, so a
 * grep's matches, a build's exit code, a commit list and a folder
 * listing all arrived looking identical: grey text in a box.
 *
 * Eleven views, each one small. The rule they share is that the *shape*
 * of a result should be visible before any of it is read — how many
 * files a search touched, whether a build exited zero, which of a
 * commit's files are the big ones — because that is the question
 * somebody has when they open a row, and counting grey lines is a poor
 * way to answer it.
 *
 * **Anything without a view keeps the blob.** `ToolRow.view` is only
 * set when a tool said what its result is and the reducer could read
 * it, so this file is additive: a tool nobody has got to yet, a
 * backend newer than this window, a `detail` that arrived malformed —
 * all three render exactly as they did before.
 *
 * ## The four that came later
 *
 * **`read` has one after all**, and the earlier note here was half
 * right. Syntax highlighting is still out — `TOOL-PRESENTATION.md`
 * §F rules it out and is right, a parser per language per row for a
 * file the model is reading rather than the person. What the blob got
 * wrong was simpler: the tool numbers its lines *inside the text*, as
 * `12 │ const x`, so a line's indentation began at a different column
 * on every row and selecting the code selected the numbers with it. A
 * gutter is a column. That is the whole view.
 *
 * **`fetch_url`, `definition`, `references` and `task`** each had a
 * result whose shape the blob actively hid: a title and a URL drawn
 * as the first two lines of grey prose; positions drawn in the gutter
 * of a code block with no code in it; and Markdown, with its
 * backticks, drawn as monospace.
 *
 * ## Places are clickable, and that is why `at` is a prop
 *
 * A grep hit, a diagnostic, a definition and a changed file all name
 * somewhere, and for a long time every one of them was a string you
 * read and then typed into quick open. They open the editor now — but
 * not with an `onClick` on a span, because the two surfaces reach an
 * editor by routes that have nothing in common. The panel is *inside*
 * one and calls `openPath`. The window may have no editor open at
 * all, so it emits `editor://open-path` and the shell opens one. Both
 * hand this file one callback, and `GoTo` draws plain text when there
 * is none — a line number that looks like a control and does nothing
 * is worse than a line number.
 *
 * A URL is the same idea with a different destination and no prop,
 * because every surface opens the browser the same way. `WebLink`
 * keeps the `href` for "copy link address" and takes the click, since
 * a navigation honoured in a webview replaces the app with the page.
 *
 * ## What is deliberately not here
 *
 * **`read`'s gutter does not link.** Two hundred numbered lines is
 * two hundred controls, for a file that is already open in front of
 * whoever is reading it — the row above names the file, and that is
 * where a click belongs. The views that link are the ones whose
 * numbers point *somewhere else*.
 */

import { useState } from "react";
import { AlertCircle, AlertTriangle, Code2, ExternalLink, Folder, Info } from "lucide-react";

import { Markdown } from "../Updates/Markdown";
import { externalUrl, openExternal } from "../../services/external-url";
import { formatCost } from "../../services/figycode-blocks";
import type {
  ChangedFile,
  Commit,
  Entry,
  Hit,
  Location,
  Problem,
  Severity,
  ToolView,
  WebResult,
} from "../../services/figycode-blocks";

/* ─── Somewhere to go ───────────────────────────────────────────── */

/**
 * What every surface hands the views so a place can be opened.
 *
 * The path is as the tool printed it — relative to the project — and
 * resolving it is the surface's job, because the surface is what knows
 * the root. `undefined` is a transcript with nowhere to send anybody:
 * no folder chosen, or a surface that has no editor to reach.
 */
export type OpenAt = ((path: string, line?: number, column?: number) => void) | undefined;

/**
 * A path or a line number, as a control when there is anywhere to go.
 *
 * A span otherwise, and that is the whole reason this is a component:
 * a transcript with no project open would otherwise be full of things
 * that look clickable and are not, which is worse than a transcript
 * with none. Nothing about the text changes either way — only whether
 * it answers.
 */
function GoTo({
  at,
  path,
  line,
  column,
  className,
  children,
}: {
  at: OpenAt;
  path: string;
  line?: number;
  column?: number;
  className: string;
  children: React.ReactNode;
}) {
  if (!at || !path) return <span className={className}>{children}</span>;
  return (
    <button
      type="button"
      className={`${className} figy-goto`}
      title={line ? `Open ${path}:${line}` : `Open ${path}`}
      onClick={(e) => {
        // The row behind it is a toggle. Clicking a line number to go
        // there should not also fold the result away.
        e.stopPropagation();
        at(path, line, column);
      }}
    >
      {children}
    </button>
  );
}

/**
 * A URL, as a link out of the app.
 *
 * Still an `<a href>`, for the one thing a button cannot do: the
 * context menu's "copy link address", which is what somebody wants
 * from a search result about half the time. But the click is taken,
 * because this is a webview — honouring the navigation would replace
 * FigyCode with the page, in a window that has no address bar and no
 * way back. `openExternal` refuses anything that is not plainly the
 * web, so a page that declared a `javascript:` URL gets drawn and
 * ignored rather than drawn and run.
 */
function WebLink({
  url,
  className,
  children,
}: {
  url: string;
  className: string;
  children: React.ReactNode;
}) {
  const safe = externalUrl(url);
  if (!safe) return <span className={className}>{children}</span>;
  return (
    <a
      className={className}
      href={safe}
      title={url}
      onClick={(e) => {
        e.preventDefault();
        // As in `GoTo`: the row behind this is a toggle.
        e.stopPropagation();
        openExternal(safe);
      }}
    >
      {children}
    </a>
  );
}

/* ─── Matches ─────────────────────────────────────────────────────────────── */

/**
 * `grep`: where something is.
 *
 * Grouped by file with the path written once, because forty hits in
 * one file is forty copies of the longest string on the row — and
 * because it reads the way somebody skims it, which files and then
 * where in them.
 *
 * The line numbers are right-aligned in a column of their own. That is
 * the whole trick: a column of numbers can be scanned for distance
 * between hits, and `src/a.ts:12: const x` repeated cannot.
 */
function Matches({ hits, more, at }: { hits: Hit[]; more: number; at: OpenAt }) {
  const byFile: { path: string; lines: Hit[] }[] = [];
  for (const hit of hits) {
    const last = byFile[byFile.length - 1];
    if (last && last.path === hit.path) last.lines.push(hit);
    else byFile.push({ path: hit.path, lines: [hit] });
  }

  return (
    <div className="figy-view">
      {byFile.map((file) => (
        <div className="figy-view-group" key={file.path}>
          <GoTo at={at} path={file.path} line={file.lines[0]?.line} className="figy-view-path">
            {file.path}
          </GoTo>
          {file.lines.map((hit, i) => (
            <div className="figy-view-hit" key={`${hit.line}-${i}`}>
              <GoTo at={at} path={hit.path} line={hit.line} className="figy-view-no">
                {hit.line}
              </GoTo>
              <span className="figy-view-code">{hit.text}</span>
            </div>
          ))}
        </div>
      ))}
      {more > 0 && (
        <div className="figy-view-more">
          {more} more {more === 1 ? "match" : "matches"} not shown
        </div>
      )}
    </div>
  );
}

/* ─── Problems ────────────────────────────────────────────────────────────── */

const SEVERITY_ORDER: Record<Severity, number> = {
  error: 0,
  warning: 1,
  note: 2,
  hint: 3,
};

/**
 * `diagnostics`, errors first.
 *
 * The language server returns them in file order, which is the order
 * they happen to appear in and not the order anybody wants to read
 * them: one error among nine hints is the whole answer, and it was
 * sixth down a grey list.
 *
 * Severity is a word as well as a colour. A dot alone would put the
 * only distinction that matters here in a channel that not everyone
 * can read.
 */
function Problems({ path, items, at }: { path: string; items: Problem[]; at: OpenAt }) {
  const sorted = [...items].sort(
    (a, b) => SEVERITY_ORDER[a.severity] - SEVERITY_ORDER[b.severity] || a.line - b.line
  );

  return (
    <div className="figy-view">
      {sorted.map((problem, i) => (
        <div className={`figy-view-problem ${problem.severity}`} key={`${problem.line}-${i}`}>
          <span className="figy-view-severity-icon" aria-hidden>
            {problem.severity === "error" ? (
              <AlertCircle size={12} strokeWidth={1.75} />
            ) : problem.severity === "warning" ? (
              <AlertTriangle size={12} strokeWidth={1.75} />
            ) : (
              <Info size={12} strokeWidth={1.75} />
            )}
          </span>
          <GoTo at={at} path={path} line={problem.line} className="figy-view-no">
            {problem.line}
          </GoTo>
          <span className="figy-view-severity">{problem.severity}</span>
          <span className="figy-view-message">{problem.message}</span>
        </div>
      ))}
    </div>
  );
}

/* ─── Terminal ────────────────────────────────────────────────────────────── */

/**
 * How much of a command the prompt line can show before it clips.
 *
 * Not measured — it is a flex row and the real answer depends on the
 * width somebody dragged the panel to. This is the width below which
 * the one-line prompt is certainly enough, which is the only thing the
 * decision needs: above it, offering the whole command costs one quiet
 * row and is sometimes the only way to read it.
 */
const LINE_FITS = 120;

/**
 * The `bash` family, as a shell block.
 *
 * The command on a prompt line and the exit code as a badge, because
 * those are the two things anybody checks and they were a sentence
 * apart in a wall of output. Zero is quiet and anything else is not:
 * a build that exited 1 should not have to be read for.
 */
function TerminalView({
  cmd,
  status,
  lines,
  more,
}: {
  cmd: string;
  status: number | null;
  lines: string[];
  more: number;
}) {
  /*
    A command that does not fit on the prompt line.

    The one-line prompt is right for the overwhelming majority — `npm
    test`, `git status` — and wrong for the ones worth opening a row
    to read. A heredoc, a `for` loop, anything pasted in: those
    arrived as forty characters and an ellipsis, with the rest of the
    command unreachable from anywhere in the window. Opening the row
    showed the output of a command nobody could see.

    So a command that does not fit gets a block of its own, wrapped
    rather than clipped, under the prompt line. The prompt line keeps
    the first line, which is what identifies the command, and the exit
    code stays where the eye already looks for it.
  */
  const firstLine = cmd.split("\n", 1)[0];
  // A newline is the obvious case. A single line of three hundred
  // characters is the same complaint without the newline: the prompt
  // line clips it and nothing else in the window holds it.
  const hidden = cmd.includes("\n") || cmd.length > LINE_FITS;

  return (
    <div className="figy-view figy-view-terminal">
      <div className="figy-view-prompt">
        <span className="figy-dollar">$</span>
        <span className="figy-view-cmd">{firstLine}</span>
        {status !== null && (
          <span className={`figy-view-exit ${status === 0 ? "ok" : "bad"}`}>exit {status}</span>
        )}
      </div>
      {hidden && <ShowCommand cmd={cmd} />}
      {lines.length > 0 && <pre className="figy-view-output">{lines.join("\n")}</pre>}
      {more > 0 && <div className="figy-view-more">{more} more lines not shown</div>}
    </div>
  );
}

/**
 * The whole command, for the ones that do not fit on a line.
 *
 * Shut, because the row above it is already the answer to "what ran",
 * and because a thirty-line script between the prompt and its output
 * pushes the output off the screen — which is what somebody opened
 * the row for.
 *
 * The line count is on the button. "Show command" alone does not say
 * whether pressing it costs two lines or forty, and that is the whole
 * of what somebody is deciding.
 */
function ShowCommand({ cmd }: { cmd: string }) {
  const [open, setOpen] = useState(false);
  const count = cmd.split("\n").length;
  // "1 lines" is worse than saying nothing about the count.
  const what = count > 1 ? `Show command · ${count} lines` : "Show the whole command";

  return (
    <div className="figy-view-command">
      <button
        type="button"
        className="figy-view-command-head"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
      >
        <Code2 size={11} strokeWidth={1.75} aria-hidden />
        <span>{open ? "Hide command" : what}</span>
        <span className="figy-caret">{open ? "▾" : "▸"}</span>
      </button>
      {open && <pre className="figy-view-command-text code">{cmd}</pre>}
    </div>
  );
}

/* ─── Changed files ───────────────────────────────────────────────────────── */

/**
 * `git_status`, `git_show` and `git_commit`.
 *
 * Three columns: what git says about the file, its path, and what it
 * weighs. `git status --short`'s two letters are kept as two letters
 * rather than spelled out — they are the notation anybody who uses git
 * already reads, and expanding them would make a twenty-file list
 * three times as tall for no new fact.
 */
function Files({ items, at }: { items: ChangedFile[]; at: OpenAt }) {
  return (
    <div className="figy-view">
      {items.map((file, i) => (
        <div className="figy-view-file" key={`${file.path}-${i}`}>
          <span className="figy-view-status">{file.status ?? ""}</span>
          <GoTo at={at} path={file.path} className="figy-view-filepath">
            {file.path}
          </GoTo>
          <span className="figy-view-weight">
            {file.added !== undefined && <span className="figy-add">+{file.added}</span>}
            {file.removed !== undefined && <span className="figy-del">-{file.removed}</span>}
          </span>
        </div>
      ))}
    </div>
  );
}

/* ─── Commits ─────────────────────────────────────────────────────────────── */

/**
 * `git_log`.
 *
 * The sha in the accent colour because it is the one part of a commit
 * line that gets copied, the subject in the reading colour because it
 * is the part that gets read, and the author and date muted because
 * they are context. An unpushed commit says so: it is the difference
 * between work that exists for other people and work that does not.
 */
function Commits({ items }: { items: Commit[] }) {
  return (
    <div className="figy-view">
      {items.map((commit, i) => (
        <div className="figy-view-commit" key={`${commit.sha}-${i}`}>
          <span className="figy-view-sha">{commit.sha}</span>
          <span className="figy-view-subject">
            {commit.subject}
            {commit.unpushed && <span className="figy-view-unpushed">unpushed</span>}
          </span>
          <span className="figy-view-who">
            {commit.author && <span>{commit.author}</span>}
            {commit.date && <span className="figy-view-date">{commit.date}</span>}
          </span>
        </div>
      ))}
    </div>
  );
}

/* ─── A folder ────────────────────────────────────────────────────────────── */

/**
 * `ls`, with the folders first and the sizes in a column.
 *
 * The sizes were trailing each name at whatever column the name
 * happened to end on, which is the one layout that makes a list of
 * sizes impossible to compare.
 */
function Tree({ entries }: { entries: Entry[] }) {
  return (
    <div className="figy-view">
      {entries.map((entry, i) => (
        <div className={`figy-view-entry ${entry.dir ? "dir" : ""}`} key={`${entry.name}-${i}`}>
          <span className="figy-view-entry-icon" aria-hidden>
            {entry.dir && <Folder size={11} strokeWidth={1.75} />}
          </span>
          <span className="figy-view-entry-name">
            {entry.name}
            {entry.dir ? "/" : ""}
          </span>
          <span className="figy-view-entry-size">{entry.size}</span>
        </div>
      ))}
    </div>
  );
}

/* ─── Web results ─────────────────────────────────────────────────────────── */

/**
 * `search_web`.
 *
 * The host rather than the full URL, because a column of
 * `https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html` is
 * a column of `https://docs.rs/tokio/latest/tokio/…`. The date is kept
 * where there is one: an agent reading about a library wants to know
 * whether it is reading about last year.
 */
function Results({ items }: { items: WebResult[] }) {
  return (
    <div className="figy-view">
      {items.map((result, i) => (
        <div className="figy-view-result" key={`${result.url}-${i}`}>
          <div className="figy-view-result-head">
            <span className="figy-view-result-title">{result.title}</span>
            {result.published && <span className="figy-view-date">{result.published}</span>}
          </div>
          <WebLink url={result.url} className="figy-view-result-url">
            <ExternalLink size={10} strokeWidth={1.75} aria-hidden />
            {host(result.url)}
          </WebLink>
          {result.snippet && <div className="figy-view-snippet">{result.snippet}</div>}
        </div>
      ))}
    </div>
  );
}

/** `https://docs.rs/tokio/latest` → `docs.rs/tokio/latest`, shortened. */
function host(url: string): string {
  const bare = url.replace(/^https?:\/\//, "").replace(/\/$/, "");
  return bare.length > 64 ? `${bare.slice(0, 63)}…` : bare;
}

/* ─── A file ───────────────────────────────────────────────────────── */

/**
 * `read`: the lines, in a gutter of their own.
 *
 * The tool numbers its lines for the model, as `12 │ const x`, and the
 * blob drew exactly that — which puts the numbers inside the text, so
 * a line's indentation starts at a different column on every row and
 * selecting the code selects the numbers with it. Here the gutter is a
 * column and the code is a column, which is what every editor in the
 * world does and what makes a `+ 4` of indentation visible.
 *
 * **No header.** The row directly above says `src/main.rs — lines
 * 100–102 of 500`; repeating it four pixels lower is the mistake
 * `.figy-diff-head` already learnt not to make. The range is in the
 * gutter, which is where it can be read against the code.
 *
 * **No highlighting.** `TOOL-PRESENTATION.md` §F rules it out and is
 * right: a parser per language per row, for a file the model is
 * reading rather than the person.
 */
/*
  The container is `figy-view-read`, and the name matters.

  It was `figy-view-file`, which is also the class on *a row* of the
  changed-files view — and that one is a three-column grid. So this
  container became a grid too and laid its lines out three to a row,
  overlapping where they were long: a file drawn as three columns of
  interleaved source. Two views, one class, and the one declared
  second only added `overflow-x`, so nothing looked wrong in the CSS.
*/
function FileView({ from, lines }: { from: number; lines: string[] }) {
  // One width for the column, from the last number in it — per-row
  // widths would make the code start in a different place on line 99
  // and line 100.
  const width = String(from + lines.length - 1).length;
  return (
    <div className="figy-view figy-view-read">
      {lines.map((line, i) => (
        <div className="figy-view-line" key={from + i}>
          <span className="figy-view-no" style={{ minWidth: `${width}ch` }}>
            {from + i}
          </span>
          <span className="figy-view-code">{line}</span>
        </div>
      ))}
    </div>
  );
}

/* ─── A page ───────────────────────────────────────────────────── */

/**
 * `fetch_url`: the page's own head, and then the page.
 *
 * The tool puts the title and the URL on the first two lines of the
 * body because the model reads them there. Drawn as a blob that is a
 * title indistinguishable from the prose under it and an address that
 * is not a link — the two things somebody opening this row wants
 * first, rendered as the two least distinguishable lines in it.
 *
 * The prose keeps its line breaks and wraps. It is a web page, not a
 * column of paths: monospace at 11px is the wrong face for three
 * paragraphs of English, and it is the face the blob used.
 */
function PageView({
  url,
  title,
  body,
  more,
}: {
  url: string;
  title: string;
  body: string[];
  more: number;
}) {
  return (
    <div className="figy-view">
      <div className="figy-view-page-head">
        {title && <div className="figy-view-page-title">{title}</div>}
        <WebLink url={url} className="figy-view-page-url">
          <ExternalLink size={10} strokeWidth={1.75} aria-hidden />
          {host(url)}
        </WebLink>
      </div>
      {body.length > 0 && <div className="figy-view-page-body">{body.join("\n")}</div>}
      {more > 0 && (
        <div className="figy-view-more">
          {more} more {more === 1 ? "line" : "lines"} not fetched
        </div>
      )}
    </div>
  );
}

/* ─── Places ───────────────────────────────────────────────────── */

/**
 * `definition` and `references`: one place per line.
 *
 * Both used to send `matches`, which is the view for a line of code
 * with a number beside it. A language server answers with positions
 * and no text, so every row came out as a line number next to the
 * words "column 8" — a code gutter with nothing in it.
 *
 * The path is written once per file, as in `Matches`, because forty
 * uses in one file is forty copies of the longest string on the row.
 * The column is kept and kept quiet: it is what tells two uses on one
 * line apart, and it is not what anybody is reading for.
 */
function Locations({ items, more, at }: { items: Location[]; more: number; at: OpenAt }) {
  const byFile: { path: string; places: Location[] }[] = [];
  for (const place of items) {
    const last = byFile[byFile.length - 1];
    if (last && last.path === place.path) last.places.push(place);
    else byFile.push({ path: place.path, places: [place] });
  }

  return (
    <div className="figy-view">
      {byFile.map((file) => (
        <div className="figy-view-group" key={file.path}>
          <GoTo
            at={at}
            path={file.path}
            line={file.places[0]?.line}
            column={file.places[0]?.column}
            className="figy-view-path"
          >
            {file.path}
          </GoTo>
          {file.places.map((place, i) => (
            <div className="figy-view-place" key={`${place.line}-${place.column}-${i}`}>
              <GoTo
                at={at}
                path={place.path}
                line={place.line}
                column={place.column}
                className="figy-view-no"
              >
                {place.line}
              </GoTo>
              {place.column > 0 && <span className="figy-view-col">col {place.column}</span>}
            </div>
          ))}
        </div>
      ))}
      {more > 0 && (
        <div className="figy-view-more">
          {more} more {more === 1 ? "use" : "uses"} not shown
        </div>
      )}
    </div>
  );
}

/* ─── The sub-agent ─────────────────────────────────────────────── */

/**
 * `task`: what was asked, what came back, and what it cost.
 *
 * The one result in this file that is *prose*. A sub-agent writes
 * Markdown — paths in backticks, a short list, sometimes a fenced
 * block — and the blob drew it as a grey monospace column with the
 * backticks still in it, next to half a dozen views that genuinely
 * are grey columns.
 *
 * The brief is above the answer because the row can only hold forty
 * characters of it, and an answer to a question you cannot see is
 * most of a sub-agent's unreadability. The price is on it because
 * this is the one tool that spends money of its own, and it is
 * spending it inside somebody else's turn.
 */
function TaskAnswer({
  prompt,
  answer,
  costUsd,
}: {
  prompt: string;
  answer: string;
  costUsd: number;
}) {
  return (
    <div className="figy-view">
      {(prompt || costUsd > 0) && (
        <div className="figy-view-task-head">
          {prompt && <span className="figy-view-task-prompt">{prompt}</span>}
          {costUsd > 0 && <span className="figy-view-task-cost">{formatCost(costUsd)}</span>}
        </div>
      )}
      <div className="figy-view-task-answer">
        <Markdown source={answer} variant="compact" />
      </div>
    </div>
  );
}

/* ─── The dispatcher ──────────────────────────────────────────────────────── */

/** The union, drawn. Keeps the switch out of the row. */
export function ToolViewBody({ view, at }: { view: ToolView; at?: OpenAt }) {
  switch (view.kind) {
    case "matches":
      return <Matches hits={view.hits} more={view.more} at={at} />;
    case "problems":
      return <Problems path={view.path} items={view.items} at={at} />;
    case "terminal":
      return (
        <TerminalView
          cmd={view.cmd}
          status={view.status}
          lines={view.lines}
          more={view.more}
        />
      );
    case "files":
      return <Files items={view.items} at={at} />;
    case "commits":
      return <Commits items={view.items} />;
    case "tree":
      return <Tree entries={view.entries} />;
    case "results":
      return <Results items={view.items} />;
    case "file":
      return <FileView from={view.from} lines={view.lines} />;
    case "page":
      return (
        <PageView url={view.url} title={view.title} body={view.body} more={view.more} />
      );
    case "locations":
      return <Locations items={view.items} more={view.more} at={at} />;
    case "task":
      return (
        <TaskAnswer prompt={view.prompt} answer={view.answer} costUsd={view.costUsd} />
      );
  }
}

/** What to copy when somebody wants this result as text. */
export function viewAsText(view: ToolView): string {
  switch (view.kind) {
    case "matches":
      return view.hits.map((hit) => `${hit.path}:${hit.line}: ${hit.text}`).join("\n");
    case "problems":
      return view.items
        .map((one) => `${one.line}: ${one.severity}: ${one.message}`)
        .join("\n");
    case "terminal":
      return [`$ ${view.cmd}`, ...view.lines].join("\n");
    case "files":
      return view.items.map((one) => `${one.status ?? ""} ${one.path}`.trim()).join("\n");
    case "commits":
      return view.items
        .map((one) => `${one.sha} ${one.date} ${one.author} ${one.subject}`)
        .join("\n");
    case "tree":
      return view.entries
        .map((one) => `${one.name}${one.dir ? "/" : ""}  ${one.size}`.trimEnd())
        .join("\n");
    case "results":
      return view.items.map((one) => `${one.title}\n${one.url}`).join("\n\n");
    /*
      Numbered, because the numbers are why anybody copies a range of
      a file out of here: it goes into a message that says "line 142".
    */
    case "file":
      return view.lines.map((line, i) => `${view.from + i}\t${line}`).join("\n");
    case "page":
      return [view.title, view.url, "", ...view.body].join("\n");
    case "locations":
      return view.items.map((one) => `${one.path}:${one.line}:${one.column}`).join("\n");
    case "task":
      return view.answer;
  }
}
