/**
 * The pieces a settings screen in this app is built from.
 *
 * Two windows have settings — the agent's harness and the code editor —
 * and they were two designs for the same thing. One had a searchable
 * rail, a breadcrumb over each page and a label column down the form;
 * the other had a strip of tabs and label-above-box rows. Nothing about
 * an editor makes "font size" a different kind of setting from "context
 * window", so the only thing the difference recorded was which file
 * somebody happened to have open.
 *
 * So the controls are written once, here, and both screens draw from
 * them. The figures — the label rail, the flash a search result leaves,
 * the switch drawn as a box — are in the stylesheet under `figy-`, which
 * is what keeps the two looking alike long after this file stops being
 * touched.
 */

import {
  Fragment,
  useMemo,
  useState,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { Listbox, ListboxButton, ListboxOption, ListboxOptions } from "@headlessui/react";
import { Check, ChevronDown, ChevronRight, Search, X, type LucideIcon } from "lucide-react";
import { Hint } from "./FigyDialog";
import { typedNumber } from "../../services/figycode-blocks";

/* ─── Headings and prose ──────────────────────────────────────────────────── */

/** A line the page states rather than whispers. Used for money and for
    anything that is a prerequisite rather than an explanation. */
export function Callout({ children, tone }: { children: ReactNode; tone?: "warn" }) {
  return <div className={`figy-callout ${tone ?? ""}`}>{children}</div>;
}

/** A section heading, with its explanation behind an ⓘ. */
export function SectionHead({ title, hint }: { title: string; hint?: ReactNode }) {
  return (
    <div className="figy-dialog-section-head">
      {title}
      {hint && <Hint>{hint}</Hint>}
    </div>
  );
}

/** Where you are, at the top of where you are. A rail selection is a few
    per cent of tint seen out of the corner of the eye; it is not a
    heading, and a screenshot of a pane used to be unidentifiable. */
export function PageHead({ page }: { page: SettingsPage<string> }) {
  return (
    <header className="figy-page-head">
      <div className="figy-page-crumb">
        {page.group}
        <ChevronRight size={10} />
        {page.label}
      </div>
      <h2 className="figy-page-title">{page.label}</h2>
      <p className="figy-page-blurb">{page.blurb}</p>
    </header>
  );
}

/* ─── Fields ──────────────────────────────────────────────────────────────── */

/**
 * A label in its own column, the controls in the next one.
 *
 * Label-above-box reads fine as one field and badly as nine: every label
 * starts at a different left edge, so there is no column for the eye to
 * run down and no way to see which boxes are still empty. `Row` is the
 * general case — anything at all in the right-hand column — and `Field`
 * below is the one that is a text box.
 */
export function Row({
  label,
  /** The explanation, behind an ⓘ. */
  hint,
  /** The rare line that has to be on screen — an error, mostly. */
  note,
  anchor,
  flash,
  children,
}: {
  label: string;
  hint?: ReactNode;
  note?: ReactNode;
  anchor?: string;
  flash?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={`figy-field-row${flash ? " hit" : ""}`} data-setting={anchor}>
      <span className="figy-field-label">
        <span className="truncate">{label}</span>
        {hint && <Hint>{hint}</Hint>}
      </span>
      <span className="figy-field-main">
        {children}
        {note && <span className="figy-field-hint">{note}</span>}
      </span>
    </div>
  );
}

/** A row whose control is a text box. A `<label>`, so the words focus it. */
export function Field({
  label,
  value,
  onChange,
  placeholder,
  hint,
  note,
  anchor,
  flash,
  onSubmit,
  secret = false,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder: string;
  hint?: ReactNode;
  note?: ReactNode;
  anchor?: string;
  flash?: boolean;
  onSubmit?: () => void;
  /** Dots instead of characters, and no autofill. For passphrases. */
  secret?: boolean;
}) {
  return (
    <label className={`figy-field${flash ? " hit" : ""}`} data-setting={anchor}>
      <span className="figy-field-label">
        <span className="truncate">{label}</span>
        {hint && <Hint>{hint}</Hint>}
      </span>
      <span className="figy-field-main">
        <input
          className="figy-input"
          type={secret ? "password" : "text"}
          autoComplete={secret ? "new-password" : undefined}
          value={value}
          placeholder={placeholder}
          spellCheck={false}
          onChange={(e) => onChange(e.target.value)}
          onPaste={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            if (e.key === "Enter" && onSubmit) {
              e.preventDefault();
              onSubmit();
            }
          }}
        />
        {note && <span className="figy-field-hint">{note}</span>}
      </span>
    </label>
  );
}

/**
 * A number field that holds what was typed, not what it parses to.
 *
 * The arithmetic is in `typedNumber`; what needs a component is that the
 * text is state while the field is mounted and the parsed value is
 * pushed up on every keystroke. Stacked, because these only appear
 * inside a group whose own label is the one that matters.
 */
export function NumberField({
  label,
  value,
  placeholder,
  onChange,
}: {
  label: string;
  value: number | undefined;
  placeholder: string;
  onChange: (n: number | undefined) => void;
}) {
  const [text, setText] = useState(value == null ? "" : String(value));

  return (
    <label className="figy-field narrow">
      <span className="figy-field-label">{label}</span>
      <input
        className="figy-input"
        value={text}
        placeholder={placeholder}
        inputMode="decimal"
        spellCheck={false}
        onChange={(e) => {
          const next = typedNumber(e.target.value);
          // A keystroke that cannot be part of a number changes
          // nothing — what was there stays there.
          if (!next) return;
          setText(next.text);
          onChange(next.value);
        }}
        onPaste={(e) => e.stopPropagation()}
      />
    </label>
  );
}

/** A switch drawn as the box it is, rather than a tick floating in space.
    The ⓘ sits outside the button: a thing to hover inside a thing to
    press is a click that does the wrong one of the two. */
export function Toggle({
  on,
  label,
  note,
  hint,
  onClick,
}: {
  on: boolean;
  label: string;
  note?: string;
  hint?: ReactNode;
  onClick: () => void;
}) {
  const row = (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      className={`figy-settings-row ${on ? "on" : ""}`}
      onClick={onClick}
    >
      <span className="figy-settings-icon">{on ? <Check size={11} strokeWidth={3} /> : null}</span>
      <span className="figy-settings-label">{label}</span>
      {note && <span className="figy-settings-value dim">{note}</span>}
    </button>
  );

  if (!hint) return row;
  return (
    <span className="figy-toggle-row">
      {row}
      <Hint>{hint}</Hint>
    </span>
  );
}

/* ─── Choosing one of a few ───────────────────────────────────────────────── */

export interface Choice<T extends string> {
  value: T;
  label: string;
  /** A few words on what it means, beside the label. The pairs people
      pick the wrong one of are what a bare list cannot help with. */
  hint?: string;
  /** The one already in force elsewhere — the account signed in, the
      model a new conversation would use. Underlined, so a list of
      equals still says which one you are standing on. */
  current?: boolean;
}

/**
 * A list to choose from, drawn by us rather than by the operating system.
 *
 * A native `<select>` paints the system's own menu: the system font at
 * the system size, its own colours and corner radius, and no room for a
 * word of explanation beside an option. It is the one control in a
 * window that cannot be made to match the rest of it.
 *
 * Headless UI's `Listbox` rather than a dropdown of our own, because the
 * part worth not writing twice is not the markup — it is roving focus,
 * type-ahead, the outside click, the aria wiring and the flip when there
 * is no room below. `anchor` puts the menu in a portal and positions it
 * from the button, which is what gets it out of the scrolling pane that
 * would otherwise clip it; `modal={false}` leaves the dialog underneath
 * alive, since this is a menu inside a window rather than over one.
 */
export function Select<T extends string>({
  value,
  options,
  onChange,
  ariaLabel,
  title,
  size,
}: {
  value: T;
  options: Choice<T>[];
  onChange: (value: T) => void;
  ariaLabel?: string;
  title?: string;
  /** `small` is for a toolbar, where the control is beside 10px text
      rather than beside a form's own text boxes. */
  size?: "small";
}) {
  const chosen = options.find((option) => option.value === value);

  return (
    <Listbox value={value} onChange={onChange}>
      <ListboxButton
        className={`figy-select ${size ?? ""}`}
        aria-label={ariaLabel}
        title={title}
      >
        <span className="figy-select-label">{chosen?.label ?? value}</span>
        <ChevronDown size={11} className="figy-select-caret" />
      </ListboxButton>
      <ListboxOptions
        modal={false}
        anchor={{ to: "bottom start", gap: 5 }}
        className="figy-select-menu"
      >
        {options.map((option) => (
          <ListboxOption
            key={option.value}
            value={option.value}
            className="figy-select-option"
          >
            <span className={`figy-select-option-label ${option.current ? "current" : ""}`}>
              {option.label}
            </span>
            {option.hint && <span className="figy-select-option-hint">{option.hint}</span>}
            <Check size={11} className="figy-select-tick" />
          </ListboxOption>
        ))}
      </ListboxOptions>
    </Listbox>
  );
}

/* ─── The rail ────────────────────────────────────────────────────────────── */

export interface SettingsPage<Id extends string> {
  id: Id;
  /** The heading it sits under. Pages are shown in the order given, and
      a group's position is the position of its first page. */
  group: string;
  label: string;
  icon: LucideIcon;
  /** One line under the page's heading. Any longer and it is a Hint. */
  blurb: string;
}

/**
 * One searchable setting.
 *
 * `words` is an index rather than a copy of the screen, for the reason
 * every settings search is an index: half of what somebody types is a
 * word the page does not contain. Nobody searches for "Price per Mtok" —
 * they search for *cost*, or *billing*, or the provider's name.
 * `anchor` matches a `data-setting` attribute on the page.
 */
export interface SettingsEntry<Id extends string> {
  tab: Id;
  label: string;
  anchor: string;
  words: string;
}

/**
 * A search box, then the pages under their group names.
 *
 * A column rather than a strip across the top: a strip works for four
 * tabs and stops working at six, and the labels read better
 * left-aligned than centred in equal thirds. The headings cost two
 * lines each and the box costs one row, and between them they answer
 * both "what kind of thing is this page" and "where does the setting I
 * know the name of live".
 *
 * The query is the caller's state, because Escape over a dialog with
 * unsaved work has to clear this before it offers to discard anything.
 */
export function SettingsRail<Id extends string>({
  label,
  pages,
  index,
  tab,
  onTab,
  onPick,
  query,
  onQuery,
  searchRef,
  mark,
}: {
  /** What the rail is for, read out: "Harness settings". */
  label: string;
  pages: SettingsPage<Id>[];
  index: SettingsEntry<Id>[];
  tab: Id;
  onTab: (id: Id) => void;
  onPick: (entry: SettingsEntry<Id>) => void;
  query: string;
  onQuery: (query: string) => void;
  searchRef?: RefObject<HTMLInputElement>;
  /** Anything the page wants beside its name — a count, or a dot for an
      edit that has not been written yet. */
  mark?: (id: Id) => ReactNode;
}) {
  /** Every page, with whichever of its settings match. A page whose own
      name matches is kept whole: somebody who types "atlas" wants the
      page, not a list of the four things on it. */
  const rail = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return pages
      .map((page) => {
        if (!needle) return { page, hits: [] as SettingsEntry<Id>[], shown: true };
        const byName = `${page.group} ${page.label} ${page.blurb}`
          .toLowerCase()
          .includes(needle);
        const hits = index.filter(
          (entry) =>
            entry.tab === page.id &&
            `${entry.label} ${entry.words}`.toLowerCase().includes(needle)
        );
        return { page, hits: byName ? [] : hits, shown: byName || hits.length > 0 };
      })
      .filter((row) => row.shown);
  }, [index, pages, query]);

  const groups = [...new Set(rail.map((row) => row.page.group))];

  /**
   * Arrows move between pages, wrapping at both ends.
   *
   * A tablist that only answers to the pointer is one keyboard users
   * have to Tab through item by item — and only the selected tab is in
   * the tab order, which is what makes Tab leave the rail for the
   * controls rather than walk five buttons first.
   */
  const onKeyDown = (event: KeyboardEvent) => {
    const order = rail.map((row) => row.page.id);
    if (order.length < 2) return;

    const at = order.indexOf(tab);
    const next =
      event.key === "ArrowDown" || event.key === "ArrowRight"
        ? (at + 1) % order.length
        : event.key === "ArrowUp" || event.key === "ArrowLeft"
          ? (at - 1 + order.length) % order.length
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? order.length - 1
              : -1;
    if (next === -1 || next === at) return;

    event.preventDefault();
    event.stopPropagation();
    onTab(order[next]);
    // Focus follows selection, which is what makes the arrows feel like
    // one list rather than a set of separate buttons.
    requestAnimationFrame(() => {
      document.getElementById(`figy-settings-tab-${order[next]}`)?.focus();
    });
  };

  return (
    <nav className="figy-tabs" aria-label={label}>
      <div className="figy-tab-search">
        <Search size={12} className="figy-tab-search-icon" />
        <input
          ref={searchRef}
          className="figy-tab-search-input"
          value={query}
          placeholder="Search settings"
          spellCheck={false}
          aria-label="Search settings"
          onChange={(e) => onQuery(e.target.value)}
          onPaste={(e) => e.stopPropagation()}
        />
        {query && (
          <button
            type="button"
            className="figy-tab-search-clear"
            onClick={() => {
              onQuery("");
              searchRef?.current?.focus();
            }}
            aria-label="Clear the search"
          >
            <X size={11} />
          </button>
        )}
      </div>

      <div className="figy-tab-list" role="tablist" aria-label={label} onKeyDown={onKeyDown}>
        {groups.map((group) => (
          <div className="figy-nav-group" key={group}>
            <div className="figy-nav-group-head">{group}</div>
            {rail
              .filter((row) => row.page.group === group)
              .map(({ page, hits }) => (
                <Fragment key={page.id}>
                  <button
                    type="button"
                    role="tab"
                    id={`figy-settings-tab-${page.id}`}
                    aria-selected={tab === page.id}
                    tabIndex={tab === page.id ? 0 : -1}
                    className={`figy-tab ${tab === page.id ? "on" : ""}`}
                    onClick={() => onTab(page.id)}
                  >
                    <page.icon size={12} className="figy-tab-icon" />
                    <span className="truncate">{page.label}</span>
                    {mark?.(page.id)}
                  </button>
                  {hits.map((entry) => (
                    <button
                      type="button"
                      key={entry.anchor}
                      className="figy-nav-hit"
                      onClick={() => onPick(entry)}
                    >
                      {entry.label}
                    </button>
                  ))}
                </Fragment>
              ))}
          </div>
        ))}

        {rail.length === 0 && (
          <div className="figy-nav-empty">Nothing matches &ldquo;{query.trim()}&rdquo;.</div>
        )}
      </div>
    </nav>
  );
}
