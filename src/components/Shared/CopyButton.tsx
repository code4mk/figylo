/**
 * The button every code block gets in the corner.
 *
 * A transcript is read, and then one piece of it is wanted somewhere else
 * — a command to run by hand, a diff to paste into a message. Selecting
 * monospaced text across a scrolling pane with the mouse is the worst way
 * to do that, and it is the only way without this.
 *
 * It lives here rather than in `FigyCode/FigyBlocks` because the other
 * half of the blocks a transcript is made of come from `Markdown`, and
 * `FigyBlocks` imports *that*. A fenced code block in an answer and a
 * `read` result are the same thing to the person looking at them, so
 * they get the same button in the same corner, and the only way to say
 * that once was to put it where both can reach it.
 */

import { Check, Copy } from "lucide-react";
import { useState } from "react";

export function CopyButton({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);

  return (
    <button
      type="button"
      className={`figy-copy ${copied ? "done" : ""}`}
      title={copied ? "Copied" : label}
      aria-label={label}
      onClick={(e) => {
        /*
          The block under this is often a click target of its own — a
          tool row that folds, a `read` result that opens a file. Taking
          a copy is not asking for any of that.
        */
        e.stopPropagation();
        void navigator.clipboard.writeText(text).then(() => {
          setCopied(true);
          // Long enough to be seen, short enough that the button is ready
          // again before anybody tries twice.
          window.setTimeout(() => setCopied(false), 1400);
        });
      }}
    >
      {copied ? <Check size={11} /> : <Copy size={11} />}
    </button>
  );
}

/**
 * The wrapper a floating copy button needs around it.
 *
 * Two things, and they have to agree: something for `position:
 * absolute` to measure from, and the hover that brings the button up
 * from nothing. Every block that has ever grown a copy button has
 * needed both, and before this they were spelled out per block — which
 * is how `.figy-output-wrap:hover` and `.figy-diff:hover` ended up as
 * two rules saying one thing, and how a code fence in an answer ended
 * up with no button at all.
 *
 * `className` is for blocks that also need their own: a diff is a
 * `figy-copy-host` *and* a `figy-diff`.
 */
export function CopyHost({
  text,
  label,
  className = "",
  children,
}: {
  text: string;
  label: string;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <div className={`figy-copy-host ${className}`.trim()}>
      <CopyButton text={text} label={label} />
      {children}
    </div>
  );
}
