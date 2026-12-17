/**
 * One account, and the code it is showing.
 *
 * The code is the biggest thing on it, because it is the only thing anybody
 * opened this window for. Everything else — the issuer, the account, how long
 * is left, which client it belongs to — is there to tell one card from
 * another.
 *
 * Clicking anywhere on the card copies. There is no copy button: the card *is*
 * the button, and a small target beside a large inert one is a worse version
 * of the same gesture.
 */

import { Check, Copy, Eye, Pin, RefreshCw } from "lucide-react";
import { groupCode, subtitle, title } from "../../services/auth/format";
import { fraction, urgent } from "../../services/auth/ticker";
import type { AuthCode, AuthEntry } from "../../types/auth";
import { ENTRY_MIME } from "./AuthRail";

export interface AuthCardProps {
  entry: AuthEntry;
  code: AuthCode | undefined;
  now: number;
  /** Whether the digits are on screen, or waiting to be asked for. */
  shown: boolean;
  /** Set when this card was the last one copied, for the tick. */
  copied: boolean;
  /** How long the copy will stay in the clipboard; 0 if it is not cleared. */
  clipboardSeconds: number;
  /** The client's name, drawn only when the list is not already one client. */
  collectionName: string;
  onCopy: () => void;
  onShow: () => void;
  onOpen: () => void;
  onAdvance: () => void;
}

/** The ring, as one circle with a dashed stroke animated by its offset. */
function Ring({ left }: { left: number }) {
  const radius = 9;
  const circumference = 2 * Math.PI * radius;
  return (
    <svg className="auth-ring" width="24" height="24" viewBox="0 0 24 24" aria-hidden>
      <circle className="auth-ring-track" cx="12" cy="12" r={radius} />
      <circle
        className="auth-ring-run"
        cx="12"
        cy="12"
        r={radius}
        strokeDasharray={circumference}
        strokeDashoffset={circumference * (1 - left)}
      />
    </svg>
  );
}

export function AuthCard({
  entry,
  code,
  now,
  shown,
  copied,
  clipboardSeconds,
  collectionName,
  onCopy,
  onShow,
  onOpen,
  onAdvance,
}: AuthCardProps) {
  const counterBased = entry.kind === "hotp";
  const left = fraction(code, entry.period, now);
  const nearlyGone = urgent(code, entry.period, now);
  const digits = code ? groupCode(code.code) : "—";
  const seconds = code?.expiresAt
    ? Math.max(0, Math.ceil((code.expiresAt - now) / 1000))
    : null;

  return (
    <article
      className={`auth-card ${nearlyGone ? "urgent" : ""} ${entry.deletedAt ? "gone" : ""}`}
      draggable={!entry.deletedAt}
      onDragStart={(e) => {
        e.dataTransfer.setData(ENTRY_MIME, entry.id);
        e.dataTransfer.effectAllowed = "move";
      }}
    >
      <header className="auth-card-head">
        <div className="auth-card-names">
          <h3 className="auth-card-title">
            {title(entry)}
            {entry.pinned && <Pin size={10} className="auth-card-pin" aria-label="Pinned" />}
          </h3>
          {subtitle(entry) && <p className="auth-card-sub">{subtitle(entry)}</p>}
        </div>
        <button
          className="auth-iconbtn"
          onClick={onOpen}
          title="Details"
          aria-label={`Details for ${title(entry)}`}
        >
          <svg width="13" height="13" viewBox="0 0 16 16" aria-hidden>
            <circle cx="8" cy="3" r="1.4" fill="currentColor" />
            <circle cx="8" cy="8" r="1.4" fill="currentColor" />
            <circle cx="8" cy="13" r="1.4" fill="currentColor" />
          </svg>
        </button>
      </header>

      {/*
        The code is a button. Hidden, it asks to be shown; shown, it copies —
        two jobs on one target, because they are the same gesture a moment
        apart and a person reaching for the digits means one or the other.
      */}
      <button
        className={`auth-code ${shown ? "" : "covered"}`}
        onClick={shown ? onCopy : onShow}
        disabled={!code || !!entry.deletedAt}
        title={shown ? "Copy" : "Show this code"}
        aria-label={shown ? `Copy the code for ${title(entry)}` : `Show the code for ${title(entry)}`}
      >
        <span className="auth-code-digits">{shown ? digits : "••• •••"}</span>
        <span className="auth-code-mark" aria-hidden>
          {copied ? <Check size={14} /> : shown ? <Copy size={13} /> : <Eye size={13} />}
        </span>
      </button>

      <footer className="auth-card-foot">
        {counterBased ? (
          <button className="auth-advance" onClick={onAdvance} title="Next code">
            <RefreshCw size={11} />
            <span>Next · {entry.counter}</span>
          </button>
        ) : (
          <span className="auth-countdown">
            <Ring left={left} />
            <span className="auth-countdown-text">{seconds === null ? "—" : `${seconds}s`}</span>
          </span>
        )}

        <span className="auth-card-spacer" />

        {/*
          Said on the card that was just copied, and only there.

          A clipboard that empties itself is surprising if nobody mentions it
          — somebody pastes into the wrong window, comes back a minute later
          and finds nothing. One line at the moment it matters is cheaper than
          a preference they have to go and find to explain it.
        */}
        {copied && clipboardSeconds > 0 && (
          <span className="auth-card-clip">clears in {clipboardSeconds}s</span>
        )}

        {/*
          Which client this belongs to, drawn only when the list is not
          already one client's — in a search, which crosses every collection,
          it is the difference between the staging account and the live one.
        */}
        {!copied && collectionName && (
          <span className="auth-card-where">{collectionName}</span>
        )}
        {shown && code && !counterBased && nearlyGone && (
          <span className="auth-card-next" title="The code after this one">
            next {groupCode(code.next)}
          </span>
        )}
      </footer>
    </article>
  );
}
