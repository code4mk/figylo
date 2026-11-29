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
 * Seven views, each one small. The rule they share is that the *shape*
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
 * ## What is deliberately not here
 *
 * **`read` has no view.** The tool already numbers its own lines, and
 * `TOOL-PRESENTATION.md` §F rules out syntax highlighting — a parser
 * per language per row, for a file the model is reading rather than
 * the person. Numbered monospace *is* the right rendering, and it is
 * what the fallback already draws.
 *
 * **Nothing here is clickable.** A `path:line` that opened the editor
 * at that line is the obvious next thing and it is a bigger change
 * than it looks: the editor's `openFile` wants a loaded buffer rather
 * than a path, and the FigyCode *window* may have no editor open at
 * all. That is `open_file` in `TOOLS.md` §G — a tool and a
 * cross-surface request — not a span with an `onClick`.
 */

import { AlertCircle, AlertTriangle, ExternalLink, Folder, Info } from "lucide-react";

import type {
  ChangedFile,
  Commit,
  Entry,
  Hit,
  Problem,
  Severity,
  ToolView,
  WebResult,
} from "../../services/figycode-blocks";

/* ─── Matches ─────────────────────────────────────────────────────────────── */

/**
 * `grep` and `references`: where something is.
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
function Matches({ hits, more }: { hits: Hit[]; more: number }) {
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
          <div className="figy-view-path">{file.path}</div>
          {file.lines.map((hit, i) => (
            <div className="figy-view-hit" key={`${hit.line}-${i}`}>
              <span className="figy-view-no">{hit.line}</span>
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
function Problems({ items }: { items: Problem[] }) {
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
          <span className="figy-view-no">{problem.line}</span>
          <span className="figy-view-severity">{problem.severity}</span>
          <span className="figy-view-message">{problem.message}</span>
        </div>
      ))}
    </div>
  );
}

/* ─── Terminal ────────────────────────────────────────────────────────────── */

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
  return (
    <div className="figy-view figy-view-terminal">
      <div className="figy-view-prompt">
        <span className="figy-dollar">$</span>
        <span className="figy-view-cmd">{cmd}</span>
        {status !== null && (
          <span className={`figy-view-exit ${status === 0 ? "ok" : "bad"}`}>exit {status}</span>
        )}
      </div>
      {lines.length > 0 && <pre className="figy-view-output">{lines.join("\n")}</pre>}
      {more > 0 && <div className="figy-view-more">{more} more lines not shown</div>}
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
function Files({ items }: { items: ChangedFile[] }) {
  return (
    <div className="figy-view">
      {items.map((file, i) => (
        <div className="figy-view-file" key={`${file.path}-${i}`}>
          <span className="figy-view-status">{file.status ?? ""}</span>
          <span className="figy-view-filepath">{file.path}</span>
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
          <div className="figy-view-result-url">
            <ExternalLink size={10} strokeWidth={1.75} aria-hidden />
            {host(result.url)}
          </div>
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

/* ─── The dispatcher ──────────────────────────────────────────────────────── */

/** The union, drawn. Keeps the switch out of the row. */
export function ToolViewBody({ view }: { view: ToolView }) {
  switch (view.kind) {
    case "matches":
      return <Matches hits={view.hits} more={view.more} />;
    case "problems":
      return <Problems items={view.items} />;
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
      return <Files items={view.items} />;
    case "commits":
      return <Commits items={view.items} />;
    case "tree":
      return <Tree entries={view.entries} />;
    case "results":
      return <Results items={view.items} />;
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
  }
}
