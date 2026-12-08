/**
 * The bottom of the window: what is running, what could be completed, and the
 * box you type in.
 *
 * The box is a card with two rows rather than a line with a glyph in front of
 * it. The second row is why: `@`, `/` and `!` are the three things this window
 * can do that a chat box cannot, and they were discoverable only by being
 * told about them in a hint that disappeared the moment anyone typed. They are
 * buttons now, beside the two settings most likely to be changed mid-task —
 * the permission mode and the model — and the send key, which is a control and
 * not a piece of folklore.
 *
 * None of it holds state. The composer's state *is* the conversation's state,
 * and splitting them produced two versions of "is a run in progress".
 */

import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { ArrowUp, AtSign, Slash, Square, Terminal, X } from "lucide-react";
import { formatBytes, type Attachment } from "../../services/figycode-attach";
import { nextVerb, VERB_MS } from "../../services/figycode-verbs";
import { Spinner } from "../Shared/Spinner";

/* ─── The running line ────────────────────────────────────────────────────── */

export function RunningLine({
  label,
  elapsed,
  tokens,
}: {
  /**
   * What the session has to say, or empty — which is almost always,
   * and means a verb takes the line instead.
   */
  label: string;
  /**
   * Both absent while a summary is being written.
   *
   * That is not a turn: nothing streams, so the meter would read
   * zero, and Escape does not reach it, so the hint would be an offer
   * the window cannot keep. A spinner and a sentence are the whole of
   * what is true there.
   */
  elapsed?: string;
  tokens?: string;
}) {
  const verb = useWorkingVerb(!label);

  return (
    <div className="figy-running">
      <Spinner />
      {/*
        A word with nothing in it, which is the point.

        This used to be the name of whichever tool started last —
        `Grep…`, then `Read…`, then `Edit…` — a few pixels under the
        row for that exact call, which says the same word beside a
        spinner of its own. Six of them in four seconds reads as
        flicker, not as information.

        `aria-live` is deliberately absent: a label that changes
        every three seconds is noise to a screen reader, and the
        meaningful states — a retry, a compaction — arrive as `label`
        and are what a reader needs.
      */}
      <span className="figy-running-label">{label || `${verb}…`}</span>
      {elapsed !== undefined && (
        <span className="figy-running-meta">
          {elapsed} · ↓ {tokens} tokens · esc to interrupt
        </span>
      )}

      <div className="figy-running-spacer" />
    </div>
  );
}

/**
 * A verb, changed every few seconds for as long as it is wanted.
 *
 * The interval is torn down when the session has something real to
 * say, so a line reading "rate limited — trying again in 5s" is not
 * also running a timer to swap a word nobody can see.
 *
 * Starts on a fresh verb each time it is wanted again, rather than
 * resuming the last one: a new turn should not open on the word the
 * previous one ended on, which reads as a line that never moved.
 */
function useWorkingVerb(wanted: boolean): string {
  const [verb, setVerb] = useState(() => nextVerb());

  useEffect(() => {
    if (!wanted) return;
    setVerb((current) => nextVerb(current));
    const tick = window.setInterval(() => setVerb((current) => nextVerb(current)), VERB_MS);
    return () => window.clearInterval(tick);
  }, [wanted]);

  return verb;
}

/*
  `BackgroundBar` was here, and `JobLog` under it.

  A row per job above the composer, each with a command, a clock and a
  Stop button, opening its log inline. It answered the right questions
  and charged for them in the one currency the bottom of the window has
  none of: two builds and a dev server took three rows off the
  transcript, permanently, whether or not anybody was watching them.

  `FigyBackground.tsx` has the same facts behind a beat and a number in
  the bar below — see its header for why that is the trade. The log
  there is polled only while a job is open, which the bar could not do
  because it was always open.
*/

/* ─── The completion popup ────────────────────────────────────────────────── */

export interface PopupItem {
  /** What goes into the box when this row is taken. */
  value: string;
  label: string;
  meta?: string;
}

export function CompletionPopup({
  items,
  selected,
  hint,
  empty,
  onSelect,
  onChoose,
}: {
  items: PopupItem[];
  selected: number;
  /** The keyboard line, which belongs to the popup and not to the status bar. */
  hint: string;
  /**
   * Shown in place of the rows when there are none, and the reason the popup
   * opens at all with nothing in it: no folder, a folder that would not
   * read, an index still building and a query that matches nothing are four
   * different situations that look identical as an absence.
   */
  empty?: string | null;
  onSelect: (index: number) => void;
  onChoose: (index: number) => void;
}) {
  if (items.length === 0 && !empty) return null;

  if (items.length === 0) {
    return (
      <div className="figy-popup">
        <div className="figy-popup-empty">{empty}</div>
      </div>
    );
  }

  return (
    <div className="figy-popup" role="listbox">
      <div className="figy-popup-list">
        {items.map((item, i) => (
          <button
            key={item.value}
            type="button"
            role="option"
            aria-selected={i === selected}
            className={`figy-popup-row ${i === selected ? "on" : ""}`}
            onMouseEnter={() => onSelect(i)}
            /* Mouse-down rather than click: the box must not lose focus
               between pressing and releasing, or the caret jumps and the
               completion lands somewhere nobody pointed at. */
            onMouseDown={(e) => {
              e.preventDefault();
              onChoose(i);
            }}
          >
            <span className="figy-popup-label">{item.label}</span>
            {item.meta && <span className="figy-popup-meta">{item.meta}</span>}
          </button>
        ))}
      </div>
      <div className="figy-popup-hint">{hint}</div>
    </div>
  );
}

/* ─── The box ─────────────────────────────────────────────────────────────── */

export interface ComposerHandle {
  focus: () => void;
  caret: () => number;
  setCaret: (at: number) => void;
}

interface ComposerProps {
  value: string;
  shell: boolean;
  placeholder: string;
  /** Live, so the Stop button can take the send button's place. */
  running: boolean;
  modeLabel: string;
  modeTone: "ask" | "accept" | "plan";
  /**
   * What Escape does from where the window is right now, in two or
   * three words — `escapeMeans()` in `figycode-session.ts` decides
   * it, walking the same ladder the key itself walks.
   *
   * Passed in rather than worked out here because the composer does
   * not know whether a card is up or a turn is running, and should
   * not have to be told four more things to find out.
   *
   * `null` when Escape is not this surface's key from where it is —
   * the editor column hands it up to the editor — and then there is
   * no hint, because a hint for a key somebody else handles is
   * worse than none.
   */
  escapeHint: string | null;
  /**
   * The model picker, which lives beside the send button rather than in
   * the status bar.
   *
   * Passed in rather than built here: it needs the model list and the
   * command that saves a choice, and threading four more props through
   * the composer to assemble it internally would make this component
   * know about settings. It is a control the composer places, not one
   * it owns.
   */
  modelPicker: ReactNode;
  /**
   * The background-task chip, for the same reason and in the same
   * way: it needs the job list, the open job's log and the two
   * commands that drive them, and it is a control the composer
   * places rather than one it owns.
   *
   * On the line under the box, at the far end of it, because it is a
   * fact about *the machine* rather than about the message being
   * written — and because a thing that changes on its own, and
   * beats while it does, must not sit where the pointer is going for
   * the send button.
   */
  background?: ReactNode;
  /** Pictures attached to the message being written. */
  attachments: Attachment[];
  /** Files pasted or dropped on the composer. */
  onFiles: (files: File[]) => void;
  onRemoveFile: (id: string) => void;
  onChange: (value: string) => void;
  onCaret: () => void;
  onInsert: (token: "@" | "/" | "!") => void;
  onCycleMode: () => void;
  onSend: () => void;
  onStop: () => void;
}

/** Seven lines, then it scrolls. Past that the box is eating the transcript. */
const MAX_HEIGHT = 150;

export const Composer = forwardRef<ComposerHandle, ComposerProps>(function Composer(
  {
    value,
    shell,
    placeholder,
    running,
    modeLabel,
    modeTone,
    escapeHint,
    modelPicker,
    background,
    attachments,
    onFiles,
    onRemoveFile,
    onChange,
    onCaret,
    onInsert,
    onCycleMode,
    onSend,
    onStop,
  },
  ref
) {
  const area = useRef<HTMLTextAreaElement>(null);

  useImperativeHandle(ref, () => ({
    focus: () => area.current?.focus(),
    caret: () => area.current?.selectionStart ?? 0,
    setCaret: (at: number) => area.current?.setSelectionRange(at, at),
  }));

  /*
    Grow with the text, to a limit.

    `rows` cannot do this — a prompt of two sentences is one line or six
    depending on how wide the window has been dragged, and only the layout
    knows which. Reset to `auto` first or the box can only ever get taller.
  */
  const fit = useCallback(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
  }, []);

  useEffect(fit, [fit, value]);

  /*
    And again when the box changes width, which is the half that was
    missing.

    The same sentence is one line in a wide window and three in a
    narrow one, and the only thing that knows is the layout. Measuring
    on every keystroke and never on a resize meant dragging the window
    in left the text wrapped inside a box still one line tall —
    scrolling under its own placeholder while you typed.

    A `ResizeObserver` rather than a window listener: this window is
    dragged and resized by its own corner, and the viewport never
    changes at all.

    **Width only.** `fit` sets the height of the element being
    observed, so reacting to every change is a loop that feeds itself
    — the browser calls it "ResizeObserver loop completed with
    undelivered notifications" and it runs until the layout happens to
    settle. The width is the only thing that can make the text wrap
    differently, and it is the only thing this reacts to.
  */
  const lastWidth = useRef(0);
  useEffect(() => {
    const el = area.current;
    if (!el || typeof ResizeObserver === "undefined") return;

    const observer = new ResizeObserver(([entry]) => {
      const width = entry?.contentRect.width ?? 0;
      if (Math.abs(width - lastWidth.current) < 1) return;
      lastWidth.current = width;
      fit();
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [fit]);

  const empty = !value.trim() && attachments.length === 0;
  const [over, setOver] = useState(false);

  /** Whatever a drop or a paste is actually carrying. */
  const filesIn = (data: DataTransfer | null): File[] =>
    data ? Array.from(data.files) : [];

  return (
    <div className="figy-dock">
      <div
        className={`figy-composer ${shell ? "shell" : ""} ${over ? "over" : ""}`}
        /*
          A drop anywhere on the box, not only on the text.

          `dragover` has to be prevented for a drop to fire at all,
          which is the web's oldest trap: without it the browser
          navigates to the file and the window is gone.
        */
        onDragOver={(e) => {
          if (!e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={(e) => {
          if (e.currentTarget.contains(e.relatedTarget as Node)) return;
          setOver(false);
        }}
        onDrop={(e) => {
          const files = filesIn(e.dataTransfer);
          if (files.length === 0) return;
          e.preventDefault();
          setOver(false);
          onFiles(files);
        }}
      >
        {/*
          What is attached, above the text rather than below it: it was
          attached before the sentence was written, and it is the thing
          the sentence is about.
        */}
        {attachments.length > 0 && (
          <div className="figy-attachments">
            {attachments.map((one) => (
              <div className="figy-attachment" key={one.id}>
                <img className="figy-attachment-thumb" src={one.url} alt="" />
                <span className="figy-attachment-name truncate" title={one.name}>
                  {one.name}
                </span>
                <span className="figy-attachment-size">{formatBytes(one.bytes)}</span>
                <button
                  type="button"
                  className="figy-iconbtn"
                  onClick={() => onRemoveFile(one.id)}
                  title="Remove"
                  aria-label={`Remove ${one.name}`}
                >
                  <X size={10} />
                </button>
              </div>
            ))}
          </div>
        )}
        <div className="figy-composer-top">
          <span className={`figy-composer-glyph ${shell ? "shell" : ""}`}>{shell ? "!" : "›"}</span>
          <textarea
            ref={area}
            className="figy-composer-input"
            rows={1}
            value={value}
            placeholder={placeholder}
            spellCheck={false}
            onChange={(e) => onChange(e.target.value)}
            /* Keys are handled by the window, which the event reaches by
               bubbling — one handler, so Escape cannot mean two things
               depending on where the focus happens to be. */
            onKeyUp={onCaret}
            onClick={onCaret}
            /*
              A pasted screenshot has no text to insert, so the default
              paste does nothing at all and it looks like the window
              ignored you. Text pastes are left alone.
            */
            onPaste={(e) => {
              const files = filesIn(e.clipboardData);
              if (files.length === 0) return;
              e.preventDefault();
              onFiles(files);
            }}
            aria-label="Message FigyCode"
          />
        </div>

        <div className="figy-composer-bar">
          <button
            type="button"
            className="figy-tool-btn"
            onClick={() => onInsert("@")}
            title="Mention a file or folder (@)"
            aria-label="Mention a file"
          >
            <AtSign size={12} />
          </button>
          <button
            type="button"
            className="figy-tool-btn"
            onClick={() => onInsert("/")}
            title="Commands (/)"
            aria-label="Commands"
          >
            <Slash size={12} />
          </button>
          <button
            type="button"
            className={`figy-tool-btn ${shell ? "on" : ""}`}
            onClick={() => onInsert("!")}
            title="Run a shell command (!)"
            aria-label="Shell mode"
            aria-pressed={shell}
          >
            <Terminal size={12} />
          </button>

          <div className="figy-composer-spacer" />

          {/*
            One control on this side, and it is the model.

            The mode pill and the background chip stood here too, and
            three things in a row 24px tall, all of them small, all of
            them grey, read as a strip of chrome rather than as three
            separate answers to three separate questions. The one that
            belongs on the bar is the model: it is part of composing a
            message — which model is about to read this — and it is the
            only one of the three that is a choice rather than a report.

            The other two moved below the box, to the line that is for
            facts about the window rather than about the message.
          */}
          {modelPicker}

          {running ? (
            <button type="button" className="figy-send stop" onClick={onStop} title="Interrupt (esc)">
              <Square size={10} fill="currentColor" />
            </button>
          ) : (
            <button
              type="button"
              className="figy-send"
              onClick={onSend}
              disabled={empty}
              title={empty ? "Type something first" : "Send (↵)"}
              aria-label="Send"
            >
              <ArrowUp size={13} />
            </button>
          )}
        </div>
      </div>

      {/*
        Under the box, outside it.

        Everything on this line is about the window rather than about
        the message: which permissions are in force, what the one key
        people press in a hurry will do, and what the machine is doing
        on its own. None of that belongs inside the frame you are
        typing a sentence into, and all of it was competing for the
        same 24px as the send button.

        It is quiet on purpose — 10.5px, muted, no fill — because it
        is read twice in the first week and then only when something
        has changed. The exception is the mode, which carries its own
        colour: it is the one fact here that decides what happens to
        somebody's files.
      */}
      <div className="figy-keys">
        <button
          type="button"
          className={`figy-keys-mode ${modeTone}`}
          onClick={onCycleMode}
          title="Permission mode — shift+tab cycles"
          aria-label={`Permission mode: ${modeLabel}. Shift+Tab to change.`}
        >
          <span className={`figy-mode-dot ${modeTone}`} />
          <span className="figy-keys-mode-label">{modeLabel}</span>
          <span className="figy-key">⇧⇥</span>
        </button>

        {/*
          What Escape does *now*, not what it does most of the time.
          While a turn is running this says `interrupt`, which is the
          only moment anybody needs to be told.
        */}
        {escapeHint && (
          <span className="figy-keys-hint">
            <span className="figy-key">esc</span>
            {escapeHint}
          </span>
        )}

        <span className="figy-keys-spacer" />

        {background}
      </div>
    </div>
  );
});
