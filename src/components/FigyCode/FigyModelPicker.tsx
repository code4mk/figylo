/**
 * Which model answers, as a one-click choice in the footer.
 *
 * It was two clicks and a dialog, which is the right place to *set a
 * model up* and the wrong place to switch between ones already set up.
 * Those are different actions at different frequencies: adding a
 * provider happens twice, picking between a cheap model and an
 * expensive one happens in the middle of a task.
 *
 * Built here rather than taken from a library. A select that has to
 * match this window's type, open upwards from a 28px bar, and show a
 * price under each row is most of a component whatever it is built on,
 * and `react-select` is 30KB plus an emotion runtime for the parts that
 * would then need overriding.
 *
 * ## What a row says
 *
 * The name, and under it the host and what it costs. The price belongs
 * here because it is the reason to switch: an agent that is about to
 * read forty files has a right answer and it is not the expensive
 * model, and nobody makes that choice from a list of names.
 *
 * ## Finding one
 *
 * Past a certain number of models the list stops being something you
 * read and becomes something you search. There is a box for that, and
 * it appears only once the list is long enough to need it — a search
 * field above four rows is furniture, one more thing between the
 * pointer and the model.
 *
 * The search is pinned and the rows scroll under it, rather than the
 * whole list scrolling together: a search box that scrolls away the
 * moment you use it is a search box you have to find again.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Search, Settings2 } from "lucide-react";
import { formatCost } from "../../services/figycode-blocks";
import type { ProviderModel } from "../../services/figycode-agent";

/**
 * How many models it takes before the list gets a search box.
 *
 * Seven is roughly where a glance stops finding the right row — one
 * provider's worth of models is four or five, and two providers is
 * the point at which people start scrolling to recognise a name
 * rather than reading one.
 */
const SEARCH_FROM = 7;

/** `api.openai.com`, from whatever was typed. */
function host(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url.replace(/^https?:\/\//, "").split("/")[0];
  }
}

export function modelName(model: ProviderModel): string {
  return model.label.trim() || model.model || "Untitled model";
}

/** `$3 in · $15 out`, or nothing when no prices are set. */
function price(model: ProviderModel): string | null {
  if (!model.inputPrice && !model.outputPrice) return null;
  return `${formatCost(model.inputPrice ?? 0)} in · ${formatCost(model.outputPrice ?? 0)} out`;
}

/**
 * Whether a model answers to what was typed.
 *
 * The label, the model id and the host, all three — because two rows
 * both called "gpt-4o" are told apart by where they live, and because
 * the id is what somebody who got it from a provider's docs will type
 * even when they labelled the row something else. Substring rather
 * than prefix: "sonnet" should find `claude-sonnet-4-5`.
 */
function matches(model: ProviderModel, query: string): boolean {
  const hay = `${model.label} ${model.model} ${host(model.baseUrl)}`.toLowerCase();
  // Every word, in any order: "openai 4o" finds it, and so does "4o
  // openai". A single blob would mean typing the name in the one
  // order the list happens to use.
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((word) => hay.includes(word));
}

export function ModelPicker({
  models,
  active,
  onPick,
  onManage,
}: {
  models: ProviderModel[];
  active: string | null;
  /** Called with the id to switch to. Persisting it is the caller's. */
  onPick: (id: string) => void;
  /** The way to the place models are added and edited. */
  onManage: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [at, setAt] = useState(0);
  const [query, setQuery] = useState("");
  const root = useRef<HTMLDivElement | null>(null);
  const scroll = useRef<HTMLDivElement | null>(null);

  const usable = models.filter((m) => m.baseUrl.trim() && m.model.trim());
  const chosen = usable.find((m) => m.id === active) ?? usable[0] ?? null;

  const searchable = usable.length >= SEARCH_FROM;
  const shown = useMemo(
    () => (query.trim() ? usable.filter((m) => matches(m, query.trim())) : usable),
    // `usable` is rebuilt every render; its identity is not the thing
    // that matters here, what is in it is.
    [models, query] // eslint-disable-line react-hooks/exhaustive-deps
  );

  // A click anywhere else closes it, on the way down so nothing
  // underneath is half-pressed first.
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    const timer = window.setTimeout(() => document.addEventListener("mousedown", away), 0);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("mousedown", away);
    };
  }, [open]);

  /*
    Where the cursor lands, in one place.

    Two effects — one for opening, one for typing — fight: clearing a
    leftover filter on open *is* a change of query, so the typing one
    then ran and put the cursor back on row zero, which is the thing
    the opening one exists to prevent. One effect over both, and the
    question "which row" has one answer per state.

    - Opening with no filter: the model in use, not the top of the
      list.
    - Typing: the top of what is left. Without that the cursor stays
      on row nine of a list that now has two rows, and Enter chooses
      nothing.
    - Closing: the filter goes, so the next open is the whole list
      rather than whatever was being looked for last time.
  */
  useEffect(() => {
    if (!open) {
      setQuery("");
      return;
    }
    setAt(query ? 0 : Math.max(0, usable.findIndex((m) => m.id === chosen?.id)));
  }, [open, query]); // eslint-disable-line react-hooks/exhaustive-deps

  /*
    Keep the cursor on screen.

    The arrows move `at`, and with a scrolling list that is a
    selection moving quietly past the bottom edge — the keys appear
    to stop working. `nearest` rather than `center` so a row already
    in view does not drag the list around under a reader.
  */
  useEffect(() => {
    if (!open) return;
    const row = scroll.current?.children[at];
    row?.scrollIntoView({ block: "nearest" });
  }, [at, open]);

  const choose = (id: string) => {
    setOpen(false);
    if (id !== chosen?.id) onPick(id);
  };

  /*
    The keys this list claims, and only these.

    The window's own handler takes Escape, the arrows and digits for the
    composer and the permission card, so every one of them is stopped
    here while the list is open — and nothing else is, because a list
    that swallowed typing would be a list you cannot escape by typing.
  */
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!open) return;
    const claim = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (e.key === "Escape") {
      claim();
      // A filter first, the list second. Escape on a list you have
      // narrowed means "show me all of them again" far more often
      // than it means "I did not want a model after all", and the
      // second press is still there for the second meaning.
      if (query) setQuery("");
      else setOpen(false);
    } else if (e.key === "ArrowDown") {
      claim();
      setAt((i) => Math.min(shown.length - 1, i + 1));
    } else if (e.key === "ArrowUp") {
      claim();
      setAt((i) => Math.max(0, i - 1));
    } else if (e.key === "Enter" && shown[at]) {
      claim();
      choose(shown[at].id);
    }
  };

  return (
    <div className="figy-picker" ref={root} onKeyDown={onKeyDown}>
      <button
        type="button"
        className={`figy-picker-button ${open ? "on" : ""} ${chosen ? "" : "warn"}`}
        onClick={() => (usable.length > 0 ? setOpen((o) => !o) : onManage())}
        title={chosen ? `${modelName(chosen)} · ${host(chosen.baseUrl)}` : "No model is set up"}
        aria-haspopup="listbox"
        aria-expanded={open}
      >
        <span className="truncate">{chosen ? modelName(chosen) : "set up a model"}</span>
        <ChevronDown size={10} className="figy-picker-caret shrink-0" />
      </button>

      {open && (
        <div className="figy-picker-list">
          {searchable && (
            <div className="figy-picker-search">
              <Search size={11} className="figy-picker-search-glyph" />
              <input
                className="figy-picker-search-input"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={`Search ${usable.length} models`}
                aria-label="Search models"
                /* The list was opened to pick a model; the box is where
                   the next keystroke should go. Arrows and Enter are
                   claimed above the input, so the keyboard still drives
                   the list from inside it. */
                autoFocus
                spellCheck={false}
              />
            </div>
          )}

          <div className="figy-picker-scroll" role="listbox" aria-label="Model" ref={scroll}>
            {shown.map((model, i) => (
              <button
                type="button"
                key={model.id}
                role="option"
                aria-selected={model.id === chosen?.id}
                className={`figy-picker-row ${i === at ? "at" : ""}`}
                onMouseEnter={() => setAt(i)}
                onClick={() => choose(model.id)}
              >
                <span className="figy-picker-tick">
                  {model.id === chosen?.id ? <Check size={11} /> : null}
                </span>
                <span className="figy-picker-text">
                  <span className="figy-picker-name">{modelName(model)}</span>
                  <span className="figy-picker-meta">
                    {[host(model.baseUrl), price(model)].filter(Boolean).join(" · ")}
                  </span>
                </span>
                {!model.hasKey && <span className="figy-picker-flag">no key</span>}
              </button>
            ))}
          </div>

          {/* Said rather than shown as an empty box, and it names what
              was searched for — the usual reason nothing matched is a
              typo somebody cannot see while looking at the list. */}
          {shown.length === 0 && (
            <p className="figy-picker-none">No model matches “{query.trim()}”.</p>
          )}

          {/* Pinned under the scroller rather than at the end of it.
              The way to add a model should not be something you have
              to scroll past forty rows to reach. */}
          <button type="button" className="figy-picker-manage" onClick={() => (setOpen(false), onManage())}>
            <Settings2 size={11} />
            Manage models…
          </button>
        </div>
      )}
    </div>
  );
}
