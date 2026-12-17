import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import { FigyMark } from "../Shared/FigyMark";
import { ArrowLeft, Eye, EyeOff, Undo2 } from "lucide-react";
import { OverlayPortal } from "../Overlay/OverlayPortal";
import { OVERLAY_Z_MAX } from "../../services/overlay-stack";
import {
  selectableServices,
  service,
  serviceShortcut,
  type ServiceId,
} from "../../services/catalog";
import { keys } from "../../services/shortcuts";
import { AUTHOR, AUTHOR_URL, SITE_URL, currentYear } from "../../services/site";
import { findBackground, loadBackground, type Background } from "../../services/background";
import { useSettingsStore } from "../../stores/settingsStore";

/**
 * The screen every launch opens on: everything this app can be.
 *
 * Figylo is seven programs sharing a window, and for as long as the terminal
 * was simply the thing that came up, six of them were reachable only by
 * already knowing their chord. This is the answer to that — not an onboarding
 * page shown once, but the home screen.
 *
 * It does one thing. A click opens a service, and that is the whole of its
 * behaviour: no context menu, no second gesture, no decision to make before
 * anything happens. Choosing which service *fills* the window used to be
 * asked here, which is asking somebody to choose between seven names before
 * they have seen any of them; it is asked in a window's own title bar now,
 * once you have one open and know whether you want to live in it. See
 * `MakePrimary`.
 *
 * It appears two ways, and the difference is only whether there is anything
 * behind it. With nothing primary it is the slot's content, because the window
 * has nothing else to show. With a primary it is a modal over it — asking what
 * else exists is not a reason to put away the thing being used, and the
 * previous arrangement, which swapped the primary out for this list, made it
 * one.
 */

interface ServicesScreenProps {
  /** The primary, marked on the grid. Null before one has been chosen. */
  current: ServiceId | null;
  /** Open it as a popup. This screen stays, so several can be opened in a row. */
  onOpen: (id: ServiceId) => void;
  /** Which services are already open as popups over this screen. */
  openIds: ReadonlySet<ServiceId>;
  /**
   * Back to the primary, without changing anything.
   *
   * Absent on a first run, when there is no primary to go back to and this
   * screen is the only thing the window has to show.
   */
  onDismiss?: () => void;
  /**
   * Gives the window back to this list, with nothing primary.
   *
   * Present only when something is. The primary is a choice, and a choice you
   * cannot take back is a trap — before this the only way out of one was into
   * another.
   */
  onRemovePrimary?: () => void;
  /** Over a primary rather than instead of one. */
  asModal?: boolean;
}

/**
 * A link out of the app, to a browser.
 *
 * A real anchor, so it is announced as a link and its address can be copied,
 * but the default is prevented: following it in place would navigate the
 * webview off the app and leave no way back. `openExternal` hands it to the
 * system browser, which is where a website belongs.
 */
function SiteLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a
      href={href}
      onClick={(event) => {
        event.preventDefault();
        void openExternal(href).catch(() => {});
      }}
      className="rounded text-ft-text-secondary underline-offset-2 transition-colors hover:text-ft-text hover:underline focus:outline-none focus-visible:ring-2 focus-visible:ring-ft-accent"
    >
      {children}
    </a>
  );
}

export function ServicesScreen({
  current,
  onOpen,
  openIds,
  onDismiss,
  onRemovePrimary,
  asModal = false,
}: ServicesScreenProps) {
  const options = selectableServices();
  /**
   * The card the keyboard is on, or `null` for none yet.
   *
   * `null` on a first run, and that is the point of it being
   * nullable. It used to fall back to `options[0]`, so the very first
   * thing anybody saw of this app was the services list with Figy
   * Terminal ringed — the screen exists to say "seven programs, pick
   * one" and it was answering its own question before it had been
   * read.
   *
   * Reopened over a primary it starts on that primary, which is a
   * different case: there the question is "something else?" and
   * where you already are is the right place to be standing.
   */
  const [focused, setFocused] = useState<ServiceId | null>(
    current && options.some((o) => o.id === current) ? current : null
  );
  const gridRef = useRef<HTMLDivElement>(null);
  /**
   * The scroller, which is what holds focus when no card does.
   *
   * Focusable but not tabbable (`tabIndex={-1}`): it is a place for
   * focus to rest so the key handler on it hears Escape and the
   * arrows, not a stop on the way through the window.
   */
  const bodyRef = useRef<HTMLDivElement>(null);

  /**
   * Everything but the mark put away, so the picture can be looked at.
   *
   * A wallpaper is a thing somebody chose, and this screen covers most of it
   * with the list it exists to show. The eye is the way to see what is behind
   * — one click, nothing else moved, and the mark and the eye stay where they
   * were so there is no question of how to come back.
   */
  const [bare, setBare] = useState(false);

  /**
   * Whether a video wallpaper holds still.
   *
   * A loop playing behind a page is motion nobody asked for, and the system
   * has already been told. Read once, on open: this screen does not outlive
   * the setting changing under it, and a listener for that would.
   */
  const [stillness] = useState(
    () => window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false
  );

  const onKeyDown = useCallback(
    (event: React.KeyboardEvent) => {
      /*
        With the page bare, Escape is for the thing that was just done:
        putting the list away is the nearest change to undo, and leaving the
        screen entirely from a window showing nothing but a photograph would
        be a second surprise on top of the first.
      */
      if (bare) {
        if (event.key !== "Escape") return;
        event.preventDefault();
        event.stopPropagation();
        setBare(false);
        return;
      }

      /*
        Escape goes back to the primary, and only when there is one. On a
        first run there is nothing behind this screen, so a dismissal would
        empty the window.
      */
      if (event.key === "Escape" && onDismiss) {
        event.preventDefault();
        event.stopPropagation();
        onDismiss();
        return;
      }

      const step =
        event.key === "ArrowRight" || event.key === "ArrowDown"
          ? 1
          : event.key === "ArrowLeft" || event.key === "ArrowUp"
            ? -1
            : 0;
      if (step === 0) return;
      event.preventDefault();

      /*
        With nothing focused the first arrow enters the grid rather
        than moving within it: forwards lands on the first card and
        backwards on the last, which is what a list with no selection
        does everywhere else.
      */
      const index = focused === null ? (step === 1 ? -1 : 0) : options.findIndex((o) => o.id === focused);
      const next = options[(index + step + options.length) % options.length];
      setFocused(next.id);
      gridRef.current?.querySelector<HTMLElement>(`[data-service="${next.id}"]`)?.focus();
    },
    [bare, focused, options, onDismiss]
  );

  /*
    The keyboard starts *inside* this screen, not on one of its cards.

    `onKeyDown` is a React handler on the container, so it only sees
    keys from something within it — with focus left on the document,
    Escape and the arrows went nowhere and this list answered
    neither. It matters most as a modal, where Escape is how anybody
    expects to leave.

    So the container takes focus, and a card only takes it when there
    is a reason: reopening over a primary, where the card for the
    thing you are already in is where to be standing. On a first run
    there is no such reason, and ringing the first card would have
    this screen answering its own question before it had been read.
  */
  useEffect(() => {
    const card = focused
      ? gridRef.current?.querySelector<HTMLElement>(`[data-service="${focused}"]`)
      : null;
    (card ?? bodyRef.current)?.focus({ preventScroll: true });
    // Once, on open. The arrow handler moves focus itself afterwards, and
    // re-running this would take it back off whatever a pointer had reached.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /**
   * The wallpaper, and only here.
   *
   * This screen is the window's own page, so it is the one surface a picture
   * can sit behind without getting between anybody and their work — which is
   * also why the modal form goes without: raised over something being used, a
   * picker is in the way already.
   *
   * It comes off disk, a picture or a video. Settings name which of the
   * wallpapers it is, and hold the address it came from for the machine whose
   * copy of the file is not there. See `services/background`.
   */
  const chosen = useSettingsStore((state) =>
    findBackground(state.settings.background, state.settings.backgrounds)
  );
  const [wallpaper, setWallpaper] = useState<Background | null>(null);

  useEffect(() => {
    if (asModal || !chosen) {
      setWallpaper(null);
      return;
    }
    let live = true;
    loadBackground(chosen)
      .then((stored) => {
        if (live) setWallpaper(stored);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
    // The entry's identity is what matters here, not the object's.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chosen?.id, chosen?.url, asModal]);

  /* The eye goes with the picture, so the page cannot be left put away with
     nothing to put it back — another window clearing the wallpaper clears
     this too. */
  useEffect(() => {
    if (!wallpaper) setBare(false);
  }, [wallpaper]);

  const body = (
    <div
      ref={bodyRef}
      tabIndex={-1}
      className={
        /* `focus:outline-none` because this takes focus to hear the
           keyboard, not to be looked at — a ring around the whole
           screen is a worse answer than the ring this change removed. */
        asModal
          ? "w-full max-w-[940px] overflow-y-auto rounded-2xl border border-ft-border bg-ft-bg shadow-2xl focus:outline-none"
          : `h-full overflow-y-auto focus:outline-none ${
              /* With a picture behind it the page is the window's colour
                 thinned, so the picture reads as a background and the text on
                 it keeps its contrast — and with the page bare, not even
                 that: what is left is the picture, the mark and the eye. */
              wallpaper ? `services-wall-page${bare ? " services-bare" : ""}` : "bg-ft-bg"
            }`
      }
      style={asModal ? { maxHeight: "min(78vh, 760px)" } : undefined}
      role={asModal ? "dialog" : undefined}
      aria-modal={asModal || undefined}
      aria-label={asModal ? "Services" : undefined}
      onKeyDown={onKeyDown}
    >
      <div
        className={
          asModal
            ? "w-full px-8 py-8"
            : "mx-auto w-full max-w-[940px] px-10 py-14"
        }
      >
        <header className={`flex items-end justify-between gap-6 ${bare ? "" : "mb-10"}`}>
          <div className="min-w-0">
            <div className={`flex items-center gap-2 ${bare ? "" : "mb-4"}`}>
              <FigyMark size={18} />
              <span className="text-[12px] font-semibold tracking-tight text-ft-text-secondary">
                Figylo
              </span>
              {/*
                Only with a picture to look at. With none, putting the screen
                away leaves a window showing a colour, which is not something
                anybody wants a button for.
              */}
              {wallpaper && (
                <button
                  type="button"
                  onClick={() => setBare(!bare)}
                  aria-pressed={bare}
                  aria-label={bare ? "Show the services" : "Hide the services and show the picture"}
                  title={bare ? "Show the services" : "Hide the services and show the picture"}
                  className="services-chip ml-1 flex h-[22px] w-[22px] items-center justify-center rounded-md border border-ft-border-subtle text-ft-text-secondary transition-colors hover:border-ft-border hover:bg-ft-surface hover:text-ft-text focus:outline-none focus-visible:ring-2 focus-visible:ring-ft-accent"
                >
                  {bare ? <EyeOff size={12} /> : <Eye size={12} />}
                </button>
              )}
            </div>
            {!bare && (
              <>
                {/*
                  A heading, not a greeting. The screen's job is to make seven
                  programs visible, so it names what is being chosen rather than
                  saying hello — which also keeps it from reading like an
                  onboarding step on the four-hundredth launch.
                */}
                <h1 className="text-[27px] font-semibold leading-tight tracking-[-0.02em] text-ft-text">
                  Services
                </h1>
                <p className="mt-1.5 text-[13px] leading-relaxed text-ft-text-muted">
                  {current
                    ? "Open one in a window. Set a primary from its title bar to have it fill this one."
                    : "Open one in a window. Set a primary from its title bar to have it fill this one — until then, this is what the window shows."}
                </p>
              </>
            )}
          </div>

          {!bare && current && (
            <div className="flex shrink-0 items-center gap-2">
              {/*
                Undo the primary. It is a choice, and a choice with no way back
                is a trap — before this the only way out of one was into
                another.
              */}
              {onRemovePrimary && (
                <button
                  type="button"
                  onClick={onRemovePrimary}
                  title={`${service(current).name} stops filling the window`}
                  className="services-chip flex items-center gap-2 rounded-lg border border-ft-border-subtle px-3 py-2 text-[12px] text-ft-text-secondary transition-colors hover:border-ft-border hover:bg-ft-surface hover:text-ft-text"
                >
                  <Undo2 size={13} className="opacity-60" />
                  Remove primary
                </button>
              )}

              {onDismiss && (
                <button
                  type="button"
                  onClick={onDismiss}
                  className="services-chip flex items-center gap-2 rounded-lg border border-ft-border-subtle px-3 py-2 text-[12px] text-ft-text-secondary transition-colors hover:border-ft-border hover:bg-ft-surface hover:text-ft-text"
                >
                  <ArrowLeft size={13} className="opacity-60" />
                  <span className="max-w-[160px] truncate">{service(current).name}</span>
                  <kbd className="rounded border border-ft-border-subtle px-1.5 py-px font-sans text-[9.5px] text-ft-text-muted">
                    Esc
                  </kbd>
                </button>
              )}
            </div>
          )}
        </header>

        {/*
          One hairline between cards rather than a border around each. Seven
          separately outlined boxes read as seven unrelated things, and these
          are seven parts of one app; `gap-px` over the grid's own background
          is what draws the rule between them.
        */}
        {!bare && (
          <div
            ref={gridRef}
            className="services-grid grid grid-cols-1 gap-px overflow-hidden rounded-xl border border-ft-border-subtle bg-ft-border-subtle sm:grid-cols-2 lg:grid-cols-3"
          >
            {options.map((def) => {
              const isCurrent = def.id === current;
              const isOpen = openIds.has(def.id);
              const shortcut = serviceShortcut(def);
              const Icon = def.icon;
  
              return (
                <button
                  key={def.id}
                  type="button"
                  data-service={def.id}
                  /* With nothing focused the first card is the way in,
                     so Tab still reaches the grid in one press. */
                  tabIndex={def.id === (focused ?? options[0].id) ? 0 : -1}
                  onFocus={() => setFocused(def.id)}
                  onClick={() => onOpen(def.id)}
                  title={def.tagline}
                  style={{ "--svc": def.accent } as CSSProperties}
                  className="services-card group relative flex min-h-[172px] flex-col items-start bg-ft-bg p-5 text-left transition-colors duration-150 hover:bg-ft-surface focus:outline-none focus-visible:z-10 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ft-accent"
                >
                  {/*
                    The accent arrives on hover and nowhere else. Seven cards
                    each holding a saturated tile is a colour chart; one at a
                    time is a pointer.
                  */}
                  <span className="services-card-icon mb-4 flex h-10 w-10 items-center justify-center rounded-[10px] border border-ft-border-subtle text-ft-text-secondary transition-colors duration-150 group-hover:border-[var(--svc)] group-hover:text-[var(--svc)] group-focus-visible:border-[var(--svc)] group-focus-visible:text-[var(--svc)]">
                    {def.image ? (
                      <img src={def.image} alt="" className="h-[19px] w-[19px]" />
                    ) : (
                      <Icon size={18} />
                    )}
                  </span>
  
                  <span className="mb-1.5 flex w-full items-center gap-2">
                    <span className="truncate text-[13.5px] font-medium text-ft-text">
                      {def.name}
                    </span>
                    {def.badge && (
                      <span className="shrink-0 rounded-full border border-ft-border-subtle px-1.5 py-px text-[9px] font-medium uppercase tracking-wide text-ft-text-muted">
                        {def.badge}
                      </span>
                    )}
                  </span>
  
                  <p className="line-clamp-2 text-[12px] leading-[1.5] text-ft-text-muted">
                    {def.tagline}
                  </p>
  
                  {/*
                    The footer holds whichever single fact is worth saying, and
                    the chord otherwise — which is what this screen is quietly
                    teaching, so it is what shows when there is no news. It
                    fades in on hover, so seven rows of key caps are not the
                    first thing the page says.
                  */}
                  <span className="mt-auto flex h-[18px] w-full items-center gap-1.5 pt-4">
                    {isCurrent ? (
                      <span className="flex items-center gap-1.5 text-[10px] font-medium uppercase tracking-wide text-ft-text-secondary">
                        <span
                          className="h-1.5 w-1.5 rounded-full"
                          style={{ backgroundColor: def.accent }}
                        />
                        Primary
                      </span>
                    ) : isOpen ? (
                      <span className="flex items-center gap-1.5 text-[10px] font-medium uppercase tracking-wide text-ft-text-muted">
                        <span className="h-1.5 w-1.5 rounded-full bg-ft-text-muted" />
                        Open
                      </span>
                    ) : shortcut ? (
                      <span className="flex items-center gap-1 opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-visible:opacity-100">
                        {keys(shortcut).map((key) => (
                          <kbd
                            key={key}
                            className="rounded border border-ft-border-subtle px-1.5 py-px font-sans text-[9.5px] text-ft-text-muted"
                          >
                            {key}
                          </kbd>
                        ))}
                      </span>
                    ) : null}
                  </span>
                </button>
              );
            })}
          </div>
        )}

        {/*
          The footer belongs to the page, not to the modal.

          As a modal this list is a picker raised over work in progress, and a
          copyright line at the bottom of a picker is clutter. As the page the
          window opens on, with nothing behind it, it is the one surface this
          app has that can say whose it is.
        */}
        {!asModal && !bare && (
          <footer className="mt-10 flex flex-wrap items-center justify-between gap-x-6 gap-y-2 border-t border-ft-border-subtle pt-6 text-[11.5px] text-ft-text-muted">
            <span>
              © {currentYear()} <SiteLink href={AUTHOR_URL}>{AUTHOR}</SiteLink>
            </span>
            <SiteLink href={SITE_URL}>Figylo</SiteLink>
          </footer>
        )}
      </div>
    </div>
  );

  if (!asModal) {
    if (!wallpaper) return body;
    return (
      <div
        className="services-wall"
        style={
          wallpaper.kind === "image" ? { backgroundImage: `url("${wallpaper.src}")` } : undefined
        }
      >
        {wallpaper.kind === "video" && (
          /*
            Decoration, and treated as such: no controls, no sound, no place
            in the tab order, and nothing announced. `muted` is set on the
            element as well as declared, because a video that reaches the
            webview unmuted is a video the webview refuses to start.
          */
          <video
            className="services-wall-video"
            src={wallpaper.src}
            ref={(video) => {
              if (video) video.muted = true;
            }}
            autoPlay={!stillness}
            loop
            muted
            playsInline
            preload="auto"
            aria-hidden="true"
            tabIndex={-1}
          />
        )}
        {body}
      </div>
    );
  }

  return (
    <OverlayPortal>
      {/*
        Above every service window, so the list is never behind one of the
        things it lists. Below `APP_DIALOG_Z`, which Settings uses — that is a
        dialog raised *from* here and has to cover it.

        The backdrop dismisses, unlike a service window's. This holds nothing:
        it is a list, and clicking away from a list is how anybody closes one.
      */}
      <div
        className="fixed inset-0 flex items-start justify-center overflow-y-auto bg-black/50 px-6 py-[7vh] backdrop-blur-[2px]"
        style={{ zIndex: OVERLAY_Z_MAX + 1 }}
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) onDismiss?.();
        }}
      >
        {body}
      </div>
    </OverlayPortal>
  );
}
