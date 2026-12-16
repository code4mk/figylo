/**
 * The QR viewfinder: a frame that floats over everything else.
 *
 * Its own window, transparent, always on top, with nothing inside the glass —
 * so you drag it over the QR code on a site's setup page the way you would
 * move a magnifier over print, and press Scan. What is read is what the frame
 * is around.
 *
 * # Why a window rather than a box in the dialog
 *
 * The alternative is to photograph the whole screen, show that picture inside
 * Figy Auth and let somebody draw a box on it. That works, and it means the
 * screen's pixels — including the QR, which *is* the secret — cross into the
 * webview to be drawn. A frame over the live screen never does that: the only
 * capture is the one inside the rectangle, it happens in Rust, and what comes
 * back is text. In the one window whose job is holding secrets, that is worth
 * a second window.
 *
 * # The window hides itself to look
 *
 * A window is in the picture taken of the screen it is on, so the frame would
 * otherwise photograph its own border and the dimmed glass inside it. Rust
 * hides it, waits for the compositor, captures, and shows it again.
 */

import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { emit, listen } from "@tauri-apps/api/event";
import { Loader2, ScanLine, X } from "lucide-react";
import * as vault from "../../services/auth/client";
import type { AuthScanned } from "../../types/auth";

/** Sent to Figy Auth when a scan finds something. */
export const SCAN_FOUND = "auth://scan-found";
/** Sent by Figy Auth to tell the frame which collection it is filling. */
export const SCAN_AIM = "auth://scan-aim";
/** Sent when the frame is dismissed without scanning. */
export const SCAN_GONE = "auth://scan-gone";

export function ScanViewfinder() {
  const [collectionId, setCollectionId] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const stop = listen<string>(SCAN_AIM, (event) => setCollectionId(event.payload));
    /*
      The frame opens before the dialog has said what it is aiming at, so it
      asks. Without this a scan pressed in the first moment would compare
      against no collection and call everything new.
    */
    void emit("auth://scan-ready");
    return () => {
      void stop.then((off) => off());
    };
  }, []);

  async function look() {
    if (busy || collectionId === "") return;
    setBusy(true);
    setError(null);
    try {
      const found: AuthScanned = await vault.scanRegion(collectionId);
      await emit(SCAN_FOUND, found);
      await getCurrentWindow().close();
    } catch (failure) {
      setError(vault.message(failure));
    } finally {
      setBusy(false);
    }
  }

  function close() {
    void vault.scanForget();
    // Said out loud, because the dialog that opened the frame has no other
    // way to know it is gone and would go on claiming it is up.
    void emit(SCAN_GONE);
    void getCurrentWindow().close();
  }

  return (
    <div
      className="scan-frame"
      onKeyDown={(e) => {
        if (e.key === "Escape") close();
        if (e.key === "Enter") void look();
      }}
      tabIndex={-1}
      ref={(node) => node?.focus()}
    >
      {/* The only opaque parts: a bar to drag by and a bar to press. The
          middle is left clear, because the middle is the point. */}
      <div className="scan-frame-bar" data-tauri-drag-region>
        <ScanLine size={13} />
        <span className="scan-frame-title" data-tauri-drag-region>
          Put the QR code in the frame
        </span>
        <button className="scan-frame-x" onClick={close} aria-label="Cancel">
          <X size={13} />
        </button>
      </div>

      <div className="scan-frame-glass">
        <span className="scan-corner tl" />
        <span className="scan-corner tr" />
        <span className="scan-corner bl" />
        <span className="scan-corner br" />
        {error && (
          <p className="scan-frame-error" role="alert">
            {error}
          </p>
        )}
      </div>

      <div className="scan-frame-foot">
        <span className="scan-frame-hint">Drag to move · drag an edge to resize</span>
        <button
          className="scan-frame-go"
          onClick={() => void look()}
          disabled={busy || collectionId === ""}
        >
          {busy ? <Loader2 size={13} className="animate-spin" /> : <ScanLine size={13} />}
          {busy ? "Reading…" : "Scan"}
        </button>
      </div>
    </div>
  );
}
