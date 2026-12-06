/**
 * What is running in the background, in the corner of the composer.
 *
 * It used to be a bar: one row per job, stacked above the box you
 * type in, each with a command, a clock and a Stop button, and the
 * whole thing opened a log inline. It worked and it cost the wrong
 * thing — vertical space in the one place there is none. Two builds
 * and a dev server took three rows off the transcript permanently,
 * and a job nobody is watching is not worth a row.
 *
 * So: a beat and a number, beside the model picker, which is where the
 * window's other facts about itself already live. It is the smallest
 * thing that can still say *something is happening* from across the
 * room — and the whole of what a glance needs, because the answer to
 * "is my build still going" is a number, not a log.
 *
 * Everything past that number is one click away and nothing is in the
 * way until it is asked for:
 *
 * - **The list.** What is running, each one line: what it is, how
 *   long, how much it has written. Stop is on the row because stopping
 *   is the thing people come here to do.
 * - **The detail.** One job, whole: the full command — which the list
 *   truncates and which is the thing you want when you are deciding
 *   whether this is the dev server you meant — what state it is in,
 *   and its output, live and following its own tail.
 *
 * **Running only.** A job that has finished is off this list and the
 * chip is gone with the last of them. It wrote its own line in the
 * transcript when it ended — *npm run finished · 6s, exit 0, 44 lines
 * of output* — beside the turn that started it, which is where
 * somebody looking for it would look. Keeping it here as well made
 * the chip permanent furniture, counting things nobody was waiting
 * on.
 *
 * The log is only polled while a job's detail is open. The panel being
 * shut costs nothing, which is the other half of why this is not a
 * bar.
 */

import { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { CopyButton } from "../Shared/CopyButton";
import { jobRow, jobSummary } from "../../services/figycode-background";
import type { BackgroundJob } from "../../services/figycode-agent";

export function Background({
  jobs,
  detail,
  log,
  onDetail,
  onStop,
}: {
  /** All of them, finished included — the finished ones so that a job
      whose detail is open while it ends does not vanish out from
      under the reader. Only the running ones are ever listed. */
  jobs: BackgroundJob[];
  /** Which job's output is being polled, if any. */
  detail: string | null;
  /** That job's output, newest last. */
  log: string[];
  onDetail: (id: string | null) => void;
  onStop: (id: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);

  /*
    Shut by clicking away or pressing Escape, and shutting stops the
    polling: `onDetail(null)` is not tidiness, it is the IPC call per
    second that would otherwise go on being made for a panel nobody
    can see.
  */
  useEffect(() => {
    if (!open) return;

    const away = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) {
        setOpen(false);
        onDetail(null);
      }
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      /*
        Taken before the window sees it. Escape with this panel up
        means "close this" — without the stop it also interrupts the
        turn, which is a keystroke doing two things at once and one of
        them unasked for.
      */
      e.stopPropagation();
      if (detail) onDetail(null);
      else setOpen(false);
    };

    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", key, true);
    };
  }, [open, detail, onDetail]);

  /* A job that finishes while its detail is open stays open — the
     output is the reason somebody opened it, and it is at its most
     useful the moment the thing fails. Looked up across all of them,
     not just the running ones, for exactly that: the panel does not
     empty itself mid-read. */
  const shown = jobs.find((job) => job.id === detail) ?? null;

  const summary = jobSummary(jobs);

  /* Nothing running and nothing being read: the chip is not here at
     all. It is an indicator, and an indicator of nothing is clutter. */
  if (summary.count === 0 && !open) return null;

  return (
    <div className="figy-bgx" ref={box}>
      <button
        type="button"
        className={`figy-bgx-chip ${summary.beating ? "live" : ""} ${open ? "on" : ""}`}
        onClick={() => {
          setOpen(!open);
          if (open) onDetail(null);
        }}
        aria-expanded={open}
        aria-label={`Background tasks — ${summary.label}`}
        title={summary.label}
      >
        <span className="figy-bgx-beat" />
        <span className="figy-bgx-count">{summary.count}</span>
      </button>

      {open && (
        <div className="figy-bgx-panel" role="dialog" aria-label="Background tasks">
          {shown ? (
            <JobDetail
              job={shown}
              log={log}
              onBack={() => onDetail(null)}
              onStop={() => onStop(shown.id)}
            />
          ) : (
            <JobList jobs={jobs} summary={summary.label} onOpen={onDetail} onStop={onStop} />
          )}
        </div>
      )}
    </div>
  );
}

/* ─── The list ────────────────────────────────────────────────────────────── */

/**
 * What is running, one line each, oldest first.
 *
 * Only the running ones. The finished are in the transcript, each
 * beside the turn that started it, which is both where it was written
 * and where somebody would think to look; repeating them here made a
 * list that grew all session and buried the two lines that could still
 * be acted on.
 *
 * Oldest first because that is the order they were started in and the
 * order they are likely to end in — a list that reordered itself as
 * jobs finished would move the Stop button out from under a finger
 * already on its way.
 */
function JobList({
  jobs,
  summary,
  onOpen,
  onStop,
}: {
  jobs: BackgroundJob[];
  summary: string;
  onOpen: (id: string) => void;
  onStop: (id: string) => void;
}) {
  const rows = jobs.filter((job) => !job.finished);

  return (
    <>
      <header className="figy-bgx-head">
        <span className="figy-bgx-title">Background</span>
        <span className="figy-bgx-sum">{summary}</span>
      </header>

      {/* The last one finished while this was open. Saying so is
          better than an empty box, and better than shutting the panel
          under somebody who is still reading it. */}
      {rows.length === 0 && <p className="figy-bgx-quiet">Nothing running now.</p>}

      <div className="figy-bgx-list">
        {rows.map((job) => {
          const row = jobRow(job);
          return (
            <div className={`figy-bgx-row ${row.tone}`} key={row.id}>
              {/*
                The row opens it. Stop is the only other target,
                because a row 28px tall with three things to aim at is
                a row people miss.
              */}
              <button
                type="button"
                className="figy-bgx-row-open"
                onClick={() => onOpen(row.id)}
                title={row.command}
              >
                <span className="figy-bgx-dot" />
                <span className="figy-bgx-cmd">{row.command}</span>
                <span className="figy-bgx-meta">{row.meta}</span>
                <ChevronRight size={12} className="figy-bgx-chev" />
              </button>
              {/* Every row here is running, so every row has one. */}
              <button
                type="button"
                className="figy-bgx-stop"
                onClick={() => onStop(row.id)}
                title={`Stop ${row.short}`}
                aria-label={`Stop ${row.short}`}
              >
                Stop
              </button>
            </div>
          );
        })}
      </div>
    </>
  );
}

/* ─── One of them ─────────────────────────────────────────────────────────── */

/**
 * One job, whole.
 *
 * The full command at the top, wrapped rather than truncated and with
 * a copy button on it: a row showing `docker build` cannot answer
 * "which of the two dev servers is this", and the answer is always in
 * the part that was cut.
 *
 * Then the output, which is what anybody is really here for.
 */
function JobDetail({
  job,
  log,
  onBack,
  onStop,
}: {
  job: BackgroundJob;
  log: string[];
  onBack: () => void;
  onStop: () => void;
}) {
  const row = jobRow(job);

  return (
    <>
      <header className="figy-bgx-head">
        <button type="button" className="figy-bgx-back" onClick={onBack} aria-label="All tasks">
          <ChevronLeft size={13} />
        </button>
        <span className="figy-bgx-title">{row.short}</span>
        <span className={`figy-bgx-state ${row.tone}`}>{row.state}</span>
      </header>

      <div className="figy-bgx-cmdline">
        <code>{row.command}</code>
        <CopyButton text={row.command} label="Copy this command" />
      </div>

      <div className="figy-bgx-facts">
        <span>{row.id}</span>
        <span>{row.meta}</span>
      </div>

      {log.length > 0 ? (
        <JobLog lines={log} />
      ) : (
        <p className="figy-bgx-quiet">
          {job.lines > 0 ? "Reading the output…" : "Nothing written yet."}
        </p>
      )}

      <footer className="figy-bgx-foot">
        {!row.finished && (
          <button type="button" className="figy-bgx-stop wide" onClick={onStop}>
            Stop this task
          </button>
        )}
        {log.length > 0 && <CopyButton text={log.join("\n")} label="Copy this output" />}
      </footer>
    </>
  );
}

/**
 * A live log, following its own tail.
 *
 * Without the follow this is the first 240px of a build log — which is
 * `#1 [internal] load build definition` for as long as anybody cares
 * to watch it, while the line that matters scrolls past unseen below.
 *
 * It follows only while the reader is already at the bottom, which is
 * the same rule the transcript uses: scrolling up to read an error and
 * being dragged back down by the next line is the bug every streaming
 * log ships with.
 */
function JobLog({ lines }: { lines: string[] }) {
  const box = useRef<HTMLPreElement>(null);
  const following = useRef(true);

  useEffect(() => {
    const el = box.current;
    if (el && following.current) el.scrollTop = el.scrollHeight;
  }, [lines]);

  return (
    <pre
      ref={box}
      className="figy-output figy-bgx-out"
      onScroll={(e) => {
        const el = e.currentTarget;
        following.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
      }}
    >
      {lines.join("\n")}
    </pre>
  );
}
