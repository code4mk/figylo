/**
 * The shell every dialog in this window shares.
 *
 * There are three — settings, earlier conversations, tokens and spend —
 * and they were three different things: one dialog and two screens that
 * replaced the transcript. The screens were wrong for the same reason
 * the settings screen was. Looking at what a session has spent is not
 * leaving the conversation, it is looking at something *about* the
 * conversation, and coming back should not be an action.
 *
 * So they are all dialogs, and the frame is written once. A backdrop
 * that dims rather than hides, a card that scrolls inside itself, a
 * header with the one close button, and an optional footer. Three copies
 * of this would have drifted apart on padding within a month — the
 * window has the scars from exactly that, in the four permission cards
 * that became one.
 */

import { createContext, useContext, useRef, useState, type ReactNode } from "react";
import { Info, X } from "lucide-react";
import { OverlayPortal } from "../Overlay/OverlayPortal";

/**
 * Whether the dialogs under here are over the app or over a surface.
 *
 * The default — over the surface — is most of what makes these feel
 * like part of the FigyCode window: the layer is `position: absolute`
 * inside it, so it moves with it, resizes with it, and can never end
 * up covering a terminal somebody is watching.
 *
 * The editor's agent column breaks that, and not by a little: it is
 * 320px wide and Harness Settings wants 940. A dialog confined to the
 * column would *be* a column, which is the shape all of these screens
 * were redesigned to stop being — so there, they float.
 *
 * A context rather than a prop because the alternative is `float` on
 * seven dialog components that have nothing else in common and no
 * opinion about it. Where a dialog opens is a fact about the surface
 * that opened it, so the surface says it once.
 *
 * The exception is the dialog that fits nowhere. Harness Settings wants
 * 940px in a window that is 960 at its default and 700 at its smallest,
 * so it was a column in its own window too, not only in the editor's —
 * `Dialog` reads its own `size` for that.
 */
const Floating = createContext(false);

/**
 * Wrap a surface's dialogs in this and they open over the whole app.
 *
 * A `wide` dialog does this for itself, whatever surface it is in: see
 * `Dialog`.
 */
export function FloatingDialogs({ children }: { children: ReactNode }) {
  return <Floating.Provider value>{children}</Floating.Provider>;
}

/**
 * Room a bubble needs, in pixels, before it is worth opening that way.
 *
 * Taller than most of them and shorter than the longest, which is the
 * right trade for a number that only decides a direction: a bubble that
 * opens into 150px and needs 160 loses its last line, and one that
 * flips to the other side for want of a pixel loses the whole thing.
 */
const HINT_ROOM = 150;

/** Its widest, as the stylesheet caps it. Used to decide which edge to
    hang it from, so the last column's hints do not open off the page. */
const HINT_WIDTH = 280;

/**
 * The *why*, on hover, for the one time in fifty it is wanted.
 *
 * These dialogs used to say all of it out loud: a paragraph per section
 * about round trips, prefix caching and what a vector width decides.
 * All of it true, none of it what somebody opening Settings to paste a
 * key is reading, and together it pushed the fields off the bottom of
 * the page. The sentences were not wrong, they were in the wrong place —
 * the screen says *what* a thing is, and this says *why*.
 *
 * It lives here rather than beside the settings because the resume list
 * wanted one the day after, which is the usual sign.
 *
 * ## Which way it opens, and why that needs measuring
 *
 * The bubble opened upwards, always. That is right for most of them and
 * silently wrong for the first thing on a page: the pane it lives in
 * scrolls, so it has `overflow: hidden auto`, and a bubble above an
 * icon thirty pixels from the top of that pane is laid out at negative
 * coordinates and clipped away entirely. Nothing appears, nothing
 * errors, and the hint looks broken rather than hidden.
 *
 * CSS cannot ask how much room is left, so this does: on the way in, it
 * measures the icon against its scrolling pane and picks the side with
 * space. The same measurement decides which edge to hang it from, so a
 * hint in the last column does not open off the right of the page.
 *
 * `onClick` is stopped because these sit inside `<label>` as often as
 * not, and a click anywhere in a label is a click in its input.
 */
export function Hint({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLSpanElement | null>(null);
  const [side, setSide] = useState<"above" | "below">("above");
  const [flip, setFlip] = useState(false);

  /*
    Measured on the way in rather than on every render.

    Where a bubble can go depends on where the pane is scrolled to, and
    that changes under it — so the answer is only true at the moment it
    is asked, which is the moment it is about to be shown.
  */
  const place = () => {
    const icon = ref.current?.getBoundingClientRect();
    if (!icon) return;

    /* The scrolling pane is what clips it. Falling back to the window
       keeps this honest if one of these ever lands outside a dialog. */
    const pane = ref.current?.closest(".figy-dialog-body")?.getBoundingClientRect();
    const top = pane ? pane.top : 0;
    const bottom = pane ? pane.bottom : window.innerHeight;
    const right = pane ? pane.right : window.innerWidth;

    const above = icon.top - top;
    const below = bottom - icon.bottom;
    // Below only when above cannot take it, so the common case keeps
    // the bubble clear of the field it is explaining.
    setSide(above >= HINT_ROOM || above >= below ? "above" : "below");
    setFlip(icon.left + HINT_WIDTH > right);
  };

  return (
    <span
      ref={ref}
      className={`figy-hint ${side} ${flip ? "flip" : ""}`}
      tabIndex={0}
      role="note"
      onMouseEnter={place}
      onFocus={place}
      onClick={(e) => e.preventDefault()}
    >
      <Info size={11} />
      <span className="figy-hint-bubble">{children}</span>
    </span>
  );
}

export function Dialog({
  title,
  size,
  footer,
  onClose,
  children,
}: {
  title: string;
  /**
   * `wide` is the settings window — a rail, a page and a label column
   * inside the form, which is three measures that have to fit side by
   * side. `list` is a column of rows: wider than the default so a title
   * and its figures share a line, and a fixed height so the dialog does
   * not resize as a search narrows the list under it.
   */
  size?: "wide" | "list";
  footer?: ReactNode;
  onClose: () => void;
  children: ReactNode;
}) {
  /*
    Set by the surface — see `Floating` — or by the dialog's own size.

    `wide` is 940px. The window it usually opens from is 960 at its
    default and can be dragged down to 700, so that dialog does not fit
    the surface at any size somebody is likely to have: inside the
    window it is a settings screen with its rail, its labels and its
    fields squeezed into whatever is left, which is the column shape
    these screens were redesigned to stop being. A dialog that cannot
    fit any surface does not need a surface to tell it so.
  */
  const float = useContext(Floating) || size === "wide";

  const dialog = (
    /*
      Over the window, not over the app.

      A child of the FigyCode window, so it moves with it, resizes with
      it, and cannot end up covering a terminal somebody is watching.
      `mousedown` on the backdrop closes — on the way down rather than
      the way up, so nothing underneath is half-pressed first.

      `float` is the exception, and `float` above says when it applies.
    */
    <div className={`figy-dialog-layer ${float ? "float" : ""}`} onMouseDown={onClose}>
      <div
        className={`figy-dialog ${size ?? ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="figy-dialog-head">
          <span className="figy-dialog-title">{title}</span>
          <button
            type="button"
            className="figy-iconbtn"
            onClick={onClose}
            title="Close"
            aria-label={`Close ${title.toLowerCase()}`}
          >
            <X size={12} />
          </button>
        </header>

        {children}

        {footer && <footer className="figy-dialog-foot">{footer}</footer>}
      </div>
    </div>
  );

  /*
    Outside `#root`, not just outside the column.

    Headless UI marks `#root` inert while one of the app's own modals is
    open, and the editor is one. A fixed layer rendered inside it would
    draw perfectly and refuse every click. `OverlayPortal` exists for
    exactly that and its header has the whole story.
  */
  return float ? <OverlayPortal>{dialog}</OverlayPortal> : dialog;
}
