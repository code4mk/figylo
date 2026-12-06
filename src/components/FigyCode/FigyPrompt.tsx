/**
 * The card the run stops on.
 *
 * Four things ask: a file edit, a command, a question of the agent's own, and
 * the end of plan mode. They are drawn by one component because they are one
 * interaction — here is what is about to happen, here are the few ways to
 * answer, here is the keyboard — and the alternative was four cards that
 * drifted apart on padding and numbering within a month.
 *
 * The numbered list is the one the settings dialog uses too, for the same
 * reason: one way to choose between a few things.
 */

import { TriangleAlert } from "lucide-react";

import type { Prompt, PromptOption } from "../../services/figycode-blocks";
import { fitProposal, footerFor } from "../../services/figycode-proposal";
import { Diff } from "./FigyBlocks";
import { Dialog } from "./FigyDialog";

/* ─── The numbered list ───────────────────────────────────────────────────── */

export function ChoiceList({
  options,
  selected,
  onSelect,
  onChoose,
  /** Numbering starts at 1 in a prompt and is absent in a settings panel. */
  numbered = true,
}: {
  options: PromptOption[];
  selected: number;
  onSelect: (index: number) => void;
  onChoose: (index: number) => void;
  numbered?: boolean;
}) {
  return (
    <ul className="figy-choices" role="listbox" aria-activedescendant={`figy-choice-${selected}`}>
      {options.map((option, i) => (
        <li key={option.label}>
          <button
            type="button"
            id={`figy-choice-${i}`}
            role="option"
            aria-selected={i === selected}
            className={`figy-choice ${i === selected ? "on" : ""}`}
            /* Hover moves the cursor, so the pointer and the arrow keys share
               one notion of "the current row" rather than lighting two. */
            onMouseEnter={() => onSelect(i)}
            onClick={() => onChoose(i)}
          >
            <span className="figy-choice-caret">{i === selected ? "›" : ""}</span>
            {numbered && <span className="figy-choice-no">{i + 1}.</span>}
            <span className="figy-choice-label">{option.label}</span>
            {option.hint && <span className="figy-choice-hint">{option.hint}</span>}
            {option.chord && <span className="figy-choice-chord">{option.chord}</span>}
          </button>
        </li>
      ))}
    </ul>
  );
}

/* ─── The card ────────────────────────────────────────────────────────────── */

/*
  The card's own icon vocabulary used to be here.

  `VARIANT_ICON` and `iconFor` gave the proposal the same mark the
  transcript row would wear, which replaced an older `◆ ▲ ?` — a
  fourth set of glyphs after the transcript's, the notices' and the
  to-do list's. Both are gone with `ProposalHead`: the row itself is
  now directly above the card, wearing that mark, so the card drawing
  a second one was the duplication the icons were chosen to avoid.
*/


/**
 * The proposal's own content, at whatever length it happens to be.
 *
 * One copy, drawn on the card when it fits and in the details dialog
 * when it does not. They were never going to be two renderers: a diff
 * that looks like the row it will become is the whole argument for the
 * card's shape, and it holds just as much inside the dialog.
 */
function ProposalBody({ prompt }: { prompt: Prompt }) {
  return (
    <>
      {/*
        The command, always.

        It was briefly dropped on the card, on the argument that the
        tool row directly above already said `Bash pnpm build` and a
        `$ pnpm build` two lines below was the same words twice. That
        held only while the card sat under the row. It sits by the
        composer now, a transcript's length away from it, and a card
        that asks "Run this command?" without naming the command is
        asking you to agree to something you cannot see.
      */}
      {prompt.command && (
        <div className="figy-prompt-command">
          <span className="figy-dollar">$</span>
          <span>{prompt.command}</span>
        </div>
      )}
      {prompt.facts && <div className="figy-prompt-facts">{prompt.facts}</div>}

      {/*
        The plan, numbered.

        Numbered rather than bulleted because the order is the
        content: a plan is a sequence, and what gets checked before
        approving it is whether step three can happen after step
        two.
      */}
      {prompt.steps && prompt.steps.length > 0 && (
        <ol className="figy-prompt-steps">
          {prompt.steps.map((step, i) => (
            <li className="figy-prompt-step" key={`${i}-${step}`}>
              <span className="figy-prompt-step-no">{i + 1}</span>
              <span>{step}</span>
            </li>
          ))}
        </ol>
      )}
      {prompt.diff && (
        <div className="figy-proposal-diff">
          <Diff lines={prompt.diff} counts path={prompt.path} />
        </div>
      )}
    </>
  );
}

/*
  `ProposalHead` used to be here.

  It drew the card's own headline — the glyph, the verb bold and the
  path not — deliberately in the weight the transcript row would use
  once the call had run, so that what you approved and what happened
  were visibly the same object.

  That argument was right and it outgrew the component. The card sits
  in the transcript now, directly under the row it is about, so the
  row *is* the headline: drawing a copy of it three lines above the
  question announced the same call twice. The details dialog, which is
  the other place this was used, has its own title and never needed it.
*/


/**
 * The whole proposal, and the same decision at its foot.
 *
 * The options are here and not only on the card because reading the
 * diff is what forms the opinion — sending somebody back to the card to
 * act on what they just read is a step that exists only because the
 * dialog was built as a viewer. Escape closes this and returns to the
 * card; it is not an answer. The one way to leave this without deciding
 * must not be a decision.
 */
export function PromptDetails({
  prompt,
  selected,
  onSelect,
  onChoose,
  onClose,
}: {
  prompt: Prompt;
  selected: number;
  onSelect: (index: number) => void;
  onChoose: (index: number) => void;
  onClose: () => void;
}) {
  return (
    <Dialog
      title={prompt.title}
      onClose={onClose}
      footer={
        <div className="figy-details-foot">
          <div className="figy-ask-question">{prompt.question}</div>
          <ChoiceList
            options={prompt.options}
            selected={selected}
            onSelect={onSelect}
            onChoose={onChoose}
          />
          <div className="figy-prompt-footer">{prompt.footer} · esc back to the card</div>
        </div>
      }
    >
      <div className="figy-details-body">
        <ProposalBody prompt={prompt} />
      </div>
    </Dialog>
  );
}

export function PromptCard({
  prompt,
  selected,
  onSelect,
  onChoose,
  onDetails,
}: {
  prompt: Prompt;
  selected: number;
  onSelect: (index: number) => void;
  onChoose: (index: number) => void;
  /** Opening the whole proposal. Absent where there is nothing to open. */
  onDetails?: () => void;
}) {
  const hasProposal = !!(prompt.command || prompt.diff || prompt.facts || prompt.steps?.length);
  const fitted = fitProposal(prompt);

  /*
    One card, with a line through it.

    These were two — a proposal and a decision, stacked — and the
    reason was sound: welding them together had made the diff part of
    the dialog, so a four-line edit produced something nobody could
    take in at a glance. The fix went one step too far. Two bordered
    boxes, two background tints and a gap between them read as two
    things happening, and they are one: *this is about to run, do you
    want it to*.

    So the separation stays and the border does not. One card, the
    proposal above a hairline, the question below it. The diff is
    still outside the dialog in the sense that mattered — it is
    scrollable, it is not squeezed into the option list, and the
    question stays on screen under it.
  */
  return (
    <div
      className={`figy-card figy-prompt ${prompt.variant}${prompt.flags?.length ? " flagged" : ""}`}
      role="group"
      aria-label={prompt.question}
    >
      {/*
        What was noticed about this particular call.

        Above the proposal rather than below the options, because it is
        the reason to read the proposal at all. Named rather than
        scored: `rm -rf` means something to the person reading, and
        `risk: high` does not.
      */}
      {prompt.flags && prompt.flags.length > 0 && (
        <ul className="figy-prompt-flags">
          {prompt.flags.map((flag) => (
            <li className="figy-prompt-flag" key={flag}>
              <TriangleAlert size={12} strokeWidth={2} aria-hidden />
              <span>{flag}</span>
            </li>
          ))}
        </ul>
      )}

      {hasProposal && (
        <div className="figy-proposal">
          {/*
            No `ProposalHead` here any more.

            It drew the glyph, the verb and the path — deliberately in
            the row's own weight, so that what you approved and what
            happened were visibly the same object. That was the right
            idea and it is now literally true: the row *is* above the
            card, and the head was a drawing of it. Two of them, three
            lines apart, read as the call having been announced twice.

            It is still in the details dialog, which has no row.
          */}

          {/*
            Whole, or one line standing in for it.

            Not "the first three lines of it", which is the version
            that looks reasonable and is worse than either: three
            lines of a 200-line diff is not a smaller diff, it is a
            misleading one — the first three lines of a change that
            deletes a file are three lines of context.
          */}
          {fitted.kind === "whole" ? (
            <ProposalBody prompt={prompt} />
          ) : (
            <button type="button" className="figy-proposal-more" onClick={onDetails}>
              <span className="figy-proposal-more-text">{fitted.summary}</span>
              <span className="figy-proposal-more-key">⌘D details</span>
            </button>
          )}
        </div>
      )}

      {/* The decision. Short, and the same shape whatever is above it. */}
      <div className={`figy-ask ${hasProposal ? "under" : ""}`}>
        <div className="figy-ask-question">{prompt.question}</div>
        <ChoiceList
          options={prompt.options}
          selected={selected}
          onSelect={onSelect}
          onChoose={onChoose}
        />
        <div className="figy-prompt-footer">{footerFor(prompt)}</div>
      </div>
    </div>
  );
}
