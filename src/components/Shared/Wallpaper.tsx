import { useEffect, useState, type ReactNode } from "react";
import { findBackground, loadBackground, type Background } from "../../services/background";
import { useWallpaperStore } from "../../stores/wallpaperStore";

/**
 * The picture that is up, and the layer that draws it.
 *
 * Two surfaces show it now — the services screen, which is the window's own
 * page, and the terminal while it is the primary and has been told to let it
 * through — and the picture is the same picture: the library names which of
 * the wallpapers it is and holds the address it came from, for the machine
 * whose copy of the file is not there. See `services/background`.
 */

/** The chosen wallpaper, off disk, or null when there is none to show. */
export function useWallpaper(enabled = true): Background | null {
  const chosen = useWallpaperStore((state) => findBackground(state.selected, state.added));
  const [wallpaper, setWallpaper] = useState<Background | null>(null);

  useEffect(() => {
    if (!enabled || !chosen) {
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
  }, [chosen?.id, chosen?.url, enabled]);

  return wallpaper;
}

export function Wallpaper({
  background,
  /** A backdrop under something else, rather than a frame around it. */
  behind = false,
  children,
}: {
  background: Background;
  behind?: boolean;
  children?: ReactNode;
}) {
  /**
   * Whether a video wallpaper holds still.
   *
   * A loop playing behind a page is motion nobody asked for, and the system
   * has already been told. Read once, on mount: a listener for the setting
   * changing would outlive the reason to have one.
   */
  const [stillness] = useState(
    () => window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false
  );

  return (
    <div
      className={`wallpaper${behind ? " behind" : ""}`}
      style={
        background.kind === "image" ? { backgroundImage: `url("${background.src}")` } : undefined
      }
      aria-hidden={behind || undefined}
    >
      {background.kind === "video" && (
        /*
          Decoration, and treated as such: no controls, no sound, no place in
          the tab order, and nothing announced. `muted` is set on the element
          as well as declared, because a video that reaches the webview
          unmuted is a video the webview refuses to start.
        */
        <video
          className="wallpaper-video"
          src={background.src}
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
      {children}
    </div>
  );
}
