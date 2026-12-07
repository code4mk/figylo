/**
 * `/compact` — the trade, before it is made.
 *
 * Compaction is the one thing in this window that destroys something.
 * Everything else a dialog here can do is reversible or additive: a
 * setting goes back, a conversation can be resumed, a tool result can
 * be fetched again. The middle of a conversation, once it is a summary
 * of itself, is gone — so this screen exists to make the trade legible
 * *before* somebody agrees to it, rather than to confirm an action
 * they have already chosen.
 *
 * ## The window leads, not the money
 *
 * The figures underneath are real and are shown: one request at the
 * fresh rate, a prefix that has to be written again, and a saving per
 * later message that pays the two back over about sixteen turns in an
 * ordinary case. But sixteen is not why anybody is here. At the moment
 * somebody reaches for `/compact`, the next message is about to not
 * fit, and a screen headed by a payback period invites them to decline
 * a compaction they need in order to carry on working.
 *
 * So the headline is what the window gets back. The money is a
 * section, under it, where somebody who wants it can read it.
 *
 * ## A refusal has to be a sentence
 *
 * A conversation whose weight is in the last two exchanges cannot be
 * helped by summarising the middle, and the backend declines it rather
 * than paying for a model call to find out. A disabled button with
 * nothing beside it would be the worst version of that — somebody
 * typed `/compact` because the window was full, and "no" with no
 * reason sends them hunting for a setting that does not exist. The
 * sentence comes from `compactView`, so both surfaces give the same
 * one.
 */

import { useState } from "react";

import type { CompactPreview } from "../../services/figycode-agent";
import { COMPACT_TITLE, compactView } from "../../services/figycode-views";
import { Dialog, Hint } from "./FigyDialog";

export function CompactDialog({
  preview,
  busy,
  onCompact,
  onClose,
}: {
  preview: CompactPreview | null;
  /** A compaction already in flight, from this dialog or the composer. */
  busy: boolean;
  onCompact: (focus: string) => void;
  onClose: () => void;
}) {
  const [focus, setFocus] = useState("");

  if (!preview) {
    return (
      <Dialog title={COMPACT_TITLE} size="list" onClose={onClose}>
        <div className="figy-dialog-body">
          <div className="figy-empty">
            Nothing has been asked in this folder yet. There is no conversation to summarise.
          </div>
        </div>
      </Dialog>
    );
  }

  const view = compactView(preview);
  const share = view.reclaim.share;

  return (
    <Dialog
      title={view.title}
      size="list"
      onClose={onClose}
      footer={
        <>
          <span className="figy-foot-note">{view.caveat}</span>
          <div className="figy-foot-actions">
            <button type="button" className="figy-button" onClick={onClose}>
              Cancel
            </button>
            {/*
              Only where there is something to press. A button that is
              present and dead is a worse answer than no button beside
              a sentence saying why.
            */}
            {view.runnable && (
              <button
                type="button"
                className="figy-button primary"
                disabled={busy}
                onClick={() => onCompact(focus)}
              >
                {busy ? "Summarising…" : "Compact"}
              </button>
            )}
          </div>
        </>
      }
    >
      <div className="figy-dialog-body">
        <div className="figy-dialog-note muted">{view.lead}</div>

        {/*
          What the window gets back, at the size of the question.
          Same shape as `/context` and `/usage`, because it is the
          same number in the same units and a third layout for it
          would be a third thing to learn.
        */}
        <div className="figy-usage-hero">
          <span className="figy-usage-total">{view.reclaim.tokens}</span>
          <span className="figy-usage-unit">
            tokens freed
            <Hint>
              Every message carries the whole conversation, so this is not a saving once —
              it is what every later message stops having to carry.
            </Hint>
          </span>
          <span className="figy-usage-split">
            {view.reclaim.before} → {view.reclaim.after}
            {share !== null && <strong> · {Math.round(share * 100)}% of the window</strong>}
          </span>
        </div>

        {view.blocked && <div className="figy-dialog-note">{view.blocked}</div>}

        <div className="figy-context-parts">
          {view.shape.map((line) => (
            <div className="figy-context-row" key={line.key}>
              <span className="figy-context-label">
                {line.label}
                {line.note && <Hint>{line.note}</Hint>}
              </span>
              <span className="figy-context-tokens">{line.value}</span>
            </div>
          ))}
        </div>

        <div className="figy-context-parts">
          {view.price.map((line) => (
            <div className="figy-context-row" key={line.key}>
              <span className="figy-context-label">
                {line.label}
                {line.note && <Hint>{line.note}</Hint>}
              </span>
              <span className="figy-context-tokens">{line.value}</span>
            </div>
          ))}
        </div>

        {/*
          The one field, and it is optional on purpose.

          The failure mode of a summary is not that it is too short —
          it is that the one decision the next twenty turns depend on
          was the thing left out. Empty leaves the prompt exactly as
          it was, so the default stays a known quantity.
        */}
        {view.runnable && (
          <div className="figy-field-row">
            <span className="figy-field-label">
              <span className="truncate">{view.focusLabel}</span>
              <Hint>{view.focusHint}</Hint>
            </span>
            <span className="figy-field-main">
              <input
                className="figy-input"
                value={focus}
                placeholder="the Milvus schema decisions"
                onChange={(event) => setFocus(event.target.value)}
                disabled={busy}
              />
            </span>
          </div>
        )}
      </div>
    </Dialog>
  );
}
