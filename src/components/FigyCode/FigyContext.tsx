/**
 * `/context` — where the window is going.
 *
 * The status bar has said `ctx 34%` for a while, which answers how full
 * and not *what with*, and those have completely different consequences.
 * A session at 34% because the tool definitions are large is a session
 * that will be at 34% for ever. One at 34% because a single `read`
 * returned eight thousand tokens is one where deleting that habit buys
 * the whole window back — and `TOOLS.md`'s rule says why: a tool result
 * is a permanent subscription, re-sent on every later turn until the
 * session ends.
 *
 * So the dialog is built around the thing you can act on. A bar for the
 * shape of it, a row per part, and then the five heaviest tool results
 * by name, which is the list that actually changes what somebody does
 * next.
 *
 * ## Two kinds of number, said plainly
 *
 * `measured` is the provider's own count for the last turn and is
 * exact. Every other figure is characters over four. They will not add
 * up. Scaling the parts until they did would make the sum honest and
 * every part a lie, so the dialog shows both and says which is which.
 */

import { formatTokens } from "../../services/figycode-blocks";
import type { ContextBreakdown } from "../../services/figycode-agent";
import { Dialog, Hint } from "./FigyDialog";
import { CONTEXT_EMPTY, CONTEXT_TITLE, contextView } from "../../services/figycode-views";

export function ContextDialog({
  context,
  onClose,
}: {
  context: ContextBreakdown | null;
  onClose: () => void;
}) {
  if (!context) {
    return (
      <Dialog title={CONTEXT_TITLE} size="list" onClose={onClose}>
        <div className="figy-dialog-body">
          <div className="figy-empty">{CONTEXT_EMPTY}</div>
        </div>
      </Dialog>
    );
  }

  /*
    Every label, order, number and footnote on this screen comes out of
    `contextView`, which the editor panel's version renders too. They
    used to compute their own and disagree — this one led with the
    estimate and that one with the provider's measured count, about the
    same conversation.
  */
  const view = contextView(context);
  const { estimated, free, percent, parts } = view;
  const window = view.window;

  /*
    Over three quarters is the point at which this stops being a
    readout and starts being a warning: what is left has to hold the
    next question *and* the answer to it, and a tool result landing in
    the last of it is what compaction happens in the middle of.
  */
  const tight = percent != null && percent >= 75;

  return (
    <Dialog
      title={CONTEXT_TITLE}
      size="list"
      onClose={onClose}
      footer={
        <>
          {/*
            The caveat, where a caveat belongs: the parts are an
            estimate and the measured figure is exact, and the two will
            not add up. It was the last of three run-together sentences
            in a footer nobody was reading.
          */}
          <span className="figy-foot-note">{view.caveat}</span>
          <div className="figy-foot-actions">
            <button type="button" className="figy-button" onClick={onClose}>
              Close
            </button>
          </div>
        </>
      }
    >
      <div className="figy-dialog-body">
        {/*
          The same headline the usage screen has, for the same reason:
          one number at the size of the question, with the scale beside
          it rather than under it.
        */}
        <div className="figy-usage-hero">
          <span className={`figy-usage-total ${tight ? "warn" : ""}`}>
            {formatTokens(estimated)}
          </span>
          <span className="figy-usage-unit">
            tokens in the window
            <Hint>
              Everything the next message will carry: the tool definitions, the system
              prompt, and the whole conversation so far. It is sent again in full on every
              turn, which is why a single large tool result is a cost for the rest of the
              session rather than for the turn that fetched it.
            </Hint>
          </span>
          <span className="figy-usage-split">
            {window > 0 ? (
              <>
                of {formatTokens(window)}
                {percent != null && (
                  <strong className={tight ? "warn" : ""}> · {percent}% full</strong>
                )}
              </>
            ) : (
              /* No window configured, so there is no percentage to give
                 and saying "0% full" would be a lie. The settings page
                 is where that is fixed, and the line says so. */
              "no context window set for this model"
            )}
          </span>
        </div>

        {/*
          The two groups, because they behave differently and only one
          of them is anybody's to change.

          The headline alone cannot tell a compaction that freed most
          of the history from one that did nothing: both leave a number
          a few hundred tokens apart when the fixed part is most of it.
          This line is the one that moves.
        */}
        <div className="figy-context-groups">
          <span>
            <strong>{formatTokens(view.fixed)}</strong> fixed
            <Hint>
              Tool definitions and the system prompt, rebuilt in full in front of every
              request. Only offering fewer tools or shortening FIGY.md changes this.
            </Hint>
          </span>
          <span>
            <strong>{formatTokens(view.conversation)}</strong> this conversation
            <Hint>
              What has been said and what the tools returned — the only part compacting
              can reach, and the figure to watch after one.
            </Hint>
          </span>
        </div>

        {/*
          Said above the bar, because it changes how the bar reads.

          A window whose first two slices are most of it is not a
          window compaction can help with, and the number on its own
          leads somebody to summarise again and get the same screen.
        */}
        {view.floor && <p className="figy-dialog-note">{view.floor}</p>}

        {/*
          One bar, in wire order. Not a pie: these are parts of a
          sequence — tools, then the prompt, then the conversation —
          and the order is the thing that decides what a cache keeps.
        */}
        <div className="figy-context-bar" role="img" aria-label={`${percent ?? 0}% of the window`}>
          {parts
            .filter((part) => part.tokens > 0)
            .map((part) => (
              <span
                key={part.key}
                className={`figy-context-slice ${part.key}`}
                style={{ flexGrow: part.share }}
                title={`${part.label}: ${formatTokens(part.tokens)} tokens`}
              />
            ))}
          {free > 0 && (
            <span
              className="figy-context-slice free"
              style={{ flexGrow: view.freeShare }}
            />
          )}
        </div>

        {/*
          One line a part, with the explanation behind an ⓘ.

          Each row used to carry its note as a second line — "Sent
          before anything else, on every turn, for the whole session"
          and five more like it — so six rows took twelve lines and the
          numbers, which are the reason the screen exists, were spaced
          too far apart to compare. The share column is new and does
          the comparing.
        */}
        <div className="figy-context-parts">
          {parts.map((part) => (
            <div className="figy-context-row" key={part.key}>
              <span className={`figy-context-key ${part.key}`} />
              <span className="figy-context-label">
                {part.label}
                <Hint>{part.note}</Hint>
              </span>
              <span className="figy-context-tokens">{formatTokens(part.tokens)}</span>
              <span className="figy-context-share">
                {estimated > 0 ? `${Math.round((part.tokens / estimated) * 100)}%` : "—"}
              </span>
            </div>
          ))}
          {window > 0 && (
            <div className="figy-context-row free">
              <span className="figy-context-key free" />
              <span className="figy-context-label">Free</span>
              <span className="figy-context-tokens">{formatTokens(free)}</span>
              <span className="figy-context-share">
                {percent != null ? `${100 - percent}%` : "—"}
              </span>
            </div>
          )}
        </div>

        {/*
          The actionable half. A result that was expensive once is
          expensive on every turn after it, so the name beside the
          number is what changes what somebody does next — and the bar
          behind the name is what makes one of five stand out.
        */}
        {view.heaviest.length > 0 && (
          <div className="figy-dialog-section">
            <div className="figy-dialog-section-head">
              Heaviest results
              <Hint>{view.heaviestNote}</Hint>
            </div>
            {view.heaviest.map((one, i) => (
              <div className="figy-context-heavy" key={`${i}-${one.name}`}>
                <span className="figy-context-heavy-name truncate" title={one.name}>
                  {one.name}
                </span>
                <span className="figy-context-heavy-track">
                  <span
                    className="figy-context-heavy-fill"
                    style={{ width: `${Math.max(2, one.share * 100)}%` }}
                  />
                </span>
                <span className="figy-context-tokens">{formatTokens(one.tokens)}</span>
              </div>
            ))}
          </div>
        )}

        {/*
          The four facts as figures rather than as a sentence. They were
          strung together with middle dots — "24 messages · 8 from you ·
          2 pictures · gpt-5.6" — which is a paragraph pretending to be
          a readout: nothing lined up, and finding one of them meant
          reading the other three.
        */}
        <div className="figy-dialog-section">
          <div className="figy-context-facts">
            {view.facts.map((fact) => (
              <div className="figy-context-fact" key={fact.label}>
                <span className="figy-context-fact-label">{fact.label}</span>
                <span className="figy-context-fact-value truncate" title={fact.value}>
                  {fact.value}
                </span>
              </div>
            ))}
          </div>
        </div>
      </div>
    </Dialog>
  );
}
