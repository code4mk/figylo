import { X } from "lucide-react";
import type { KeyboardEvent, ReactNode } from "react";

/**
 * The shell every dialog in the Claude Code window shares.
 *
 * There are four — new project, projects, earlier conversations, and the
 * question asked before a project with live work is closed — and they were four
 * copies of one card: the same backdrop, the same header, the same footer, each
 * with its own padding, its own offset from the top and its own idea of how
 * Escape should reach it. The harness learned this the expensive way and wrote
 * `FigyDialog`; this is the same lesson in the window next door, drawn with the
 * `editor-workspace-` figures that every picker in this app shares.
 *
 * **Over the app, not inside the window.** It was `absolute` within the Claude
 * window while being measured in `vh`, so a list was sized against the display
 * and then clipped by whatever the window happened to be — a long one ran out
 * through the bottom of it. `fixed` is what takes it out: the window sets
 * `position: fixed` with `left`/`top` and no transform, so nothing above here
 * is a containing block, and the window's `overflow: hidden` cannot clip it.
 * The whole thing already renders inside `OverlayPortal`, so the z-index stays
 * in the layer this window paints in and other windows keep their order over
 * it. `FigyProjects` has the same note, for the same bug.
 */

interface ClaudeDialogProps {
  title: string;
  /** Beside the title: an icon for a screen, the mark for a question. */
  mark?: ReactNode;
  /**
   * What kind of dialog this is, which is the one thing the frame branches on.
   *
   * `list` scrolls inside itself, capped where every picker in this app is
   * capped. `form` is as tall as what is in it. `question` is narrower, sits
   * lower, announces itself as an alert and has no ✕ — a question with a
   * dismiss button in the corner has two ways to say no, and only one of them
   * is labelled.
   */
  shape: "list" | "form" | "question";
  /**
   * What a screen reader is told this dialog is, where the title is not it.
   *
   * A question's title is always the window's name — the alert says who is
   * asking — so the thing being asked has to be the label, or the dialog
   * announces itself as "Claude Code" and leaves the question to be found.
   */
  ariaLabel?: string;
  footer?: ReactNode;
  onClose: () => void;
  /** Keys the contents want: arrows in a list, ⌘↵ in a form. */
  onKeyDown?: (e: KeyboardEvent) => void;
  children: ReactNode;
}

export function ClaudeDialog({
  title,
  mark,
  shape,
  ariaLabel,
  footer,
  onClose,
  onKeyDown,
  children,
}: ClaudeDialogProps) {
  const question = shape === "question";

  return (
    <div
      /* A question outranks a screen: it is asked *about* something, and the
         thing it is about may well be on screen behind it. */
      className={`editor-dialog-backdrop fixed inset-0 flex items-start justify-center px-5 pb-5 ${
        question ? "z-[310] pt-[14vh]" : "z-[300] pt-[10vh]"
      }`}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
      /*
        Every key stops here. The terminal underneath is still listening, and a
        dialog that lets its keystrokes through types them into a conversation.
      */
      onKeyDown={(e) => {
        e.stopPropagation();
        /*
          A menu inside the dialog is a listbox of its own, and while it is open
          it consumes the arrows, Enter and Escape. It says so by preventing the
          default, so the key goes no further here: otherwise Escape would shut
          the whole dialog rather than the menu that was open on top of it, and
          Enter would both choose an option and act on the row underneath.
        */
        if (e.defaultPrevented) return;
        if (e.key === "Escape") {
          e.preventDefault();
          onClose();
          return;
        }
        onKeyDown?.(e);
      }}
      onKeyUp={(e) => e.stopPropagation()}
    >
      <div
        className={`editor-workspace-modal max-w-full rounded-xl flex flex-col overflow-hidden ${
          question ? "w-[420px]" : "w-[520px]"
        } ${shape === "list" ? "max-h-[70vh]" : ""}`}
        role={question ? "alertdialog" : "dialog"}
        aria-modal="true"
        aria-label={ariaLabel ?? title}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="editor-workspace-header flex items-center gap-2 px-3.5 py-2.5 shrink-0">
          {mark}
          <span className="editor-dialog-title text-[13px] font-semibold flex-1">{title}</span>
          {!question && (
            <button
              className="editor-icon-btn p-1 rounded"
              onClick={onClose}
              title="Close"
              aria-label={`Close ${title.toLowerCase()}`}
            >
              <X size={13} />
            </button>
          )}
        </div>

        {children}

        {footer && (
          <div className="editor-workspace-footer flex flex-wrap items-center gap-2 px-3.5 py-2.5 shrink-0">
            {footer}
          </div>
        )}
      </div>
    </div>
  );
}

/**
 * A chord, drawn as keys and a verb — `↑ ↓ choose`.
 *
 * One cap per key, which is the rule the editor's picker arrived at: `⌘⌫` in a
 * single cap puts two symbols of near-identical weight against each other and
 * reads as one unfamiliar glyph rather than as a chord.
 */
export function KeyHint({ keys, children }: { keys: string[]; children: ReactNode }) {
  return (
    <span className="editor-workspace-hint flex items-center gap-1.5 text-[10px] shrink-0">
      <span className="flex items-center gap-1">
        {keys.map((key) => (
          <kbd key={key} className="editor-workspace-kbd">
            {key}
          </kbd>
        ))}
      </span>
      {children}
    </span>
  );
}
