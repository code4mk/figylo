import { useEffect, useMemo, useRef, useState } from "react";
import { AtSign, GitBranch, History, Search, X } from "lucide-react";
import { ClaudeDialog, KeyHint } from "./ClaudeDialog";
import { Choice, Select } from "../FigyCode/FigyFields";
import {
  ConversationHit,
  PastConversation,
  currentAccount,
  pastConversations,
  searchConversations,
} from "../../services/claude";
import { scrollIntoViewWithin } from "../../services/scroll";

/**
 * The shortest query worth reading a folder of transcripts for.
 *
 * One letter matches everything and answers nothing, and it would do it while
 * somebody is still typing the second one. Under this, the dialog filters the
 * rows it already has and nothing is read. The backend keeps the same floor.
 */
const SEARCH_CHARS = 2;

/**
 * Conversations this folder already has, that Figylo never started.
 *
 * The CLI writes every conversation to disk under the folder it ran in, so a
 * project has a history the moment it is created — work done in a plain shell,
 * in another editor, or before the project existed here. All of it resumes by
 * id, which Figylo has because the id *is* the transcript's filename.
 *
 * Two ways in, sharing one reader. In the navigator, under the project it
 * belongs to, where it is one line a row in a column a fifth the width. And as
 * a dialog, which is the one that gets the filter and the arrow keys — a folder
 * worked in for a year has a hundred of these, and a list that long with no way
 * through it but the scrollbar is the shape the other two pickers in this
 * window were redesigned out of.
 */

export function useFolderHistory(root: string | null, known: string[]) {
  const [rows, setRows] = useState<PastConversation[] | null>(null);

  // `known` is rebuilt on every render by the caller, so it is deliberately not
  // a dependency: depending on it would re-read the directory continuously. The
  // list is a snapshot of the folder either way.
  const knownKey = known.join(",");

  useEffect(() => {
    if (!root) {
      setRows([]);
      return;
    }
    let cancelled = false;
    setRows(null);
    void pastConversations(root, knownKey ? knownKey.split(",") : []).then((found) => {
      if (!cancelled) setRows(found);
    });
    return () => {
      cancelled = true;
    };
  }, [root, knownKey]);

  return rows;
}

function when(epochMillis: number): string {
  if (!epochMillis) return "";
  const days = Math.floor((Date.now() - epochMillis) / 86_400_000);
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  if (days < 30) return `${days} days ago`;
  return new Date(epochMillis).toLocaleDateString();
}

function conversationLabel(row: PastConversation): string {
  return row.title || "Untitled conversation";
}

/**
 * Where a row matched, for the rows that came from a search.
 *
 * The list and the search answer with the same conversations and differ by
 * three fields, so the rows are drawn by one piece of markup and this is what
 * tells them apart — rather than a `searching` flag read six lines further
 * down, which would be the same question asked of the wrong object.
 */
function hitOf(row: PastConversation | ConversationHit): ConversationHit | null {
  return "snippet" in row ? row : null;
}

/**
 * The navigator's list: one line a row, in 236 pixels.
 *
 * What the column gives up is the second line — at that width a branch name and
 * a date cannot both be read, and the date is the one that sorts the list in
 * your head.
 */
export function HistoryList({
  rows,
  onPick,
  emptyLabel,
}: {
  rows: PastConversation[] | null;
  onPick: (sessionId: string, title: string | null) => void;
  /** Shown when the folder has no history at all. */
  emptyLabel?: string;
}) {
  if (rows === null) return <div className="claude-nav-note">Reading this folder’s history…</div>;

  if (rows.length === 0) {
    return (
      <div className="claude-nav-note">
        {emptyLabel ?? "Nothing else on disk for this folder."}
      </div>
    );
  }

  return (
    <>
      {rows.map((row) => (
        <button
          key={row.sessionId}
          className="claude-nav-hist flex items-center gap-2 w-full text-left"
          onClick={() => onPick(row.sessionId, row.title)}
          title={`${conversationLabel(row)}${row.branch ? ` — ${row.branch}` : ""} · ${when(
            row.updatedAt
          )}\nResume with its full history`}
        >
          <span className="claude-dot shrink-0" />
          <span className="claude-nav-hist-title truncate flex-1 min-w-0">
            {conversationLabel(row)}
          </span>
          <span className="claude-nav-hist-when shrink-0">{when(row.updatedAt)}</span>
        </button>
      ))}
    </>
  );
}

interface HistoryPickerProps {
  root: string;
  /** Session ids the project already tracks, so they aren't offered twice. */
  known: string[];
  onResume: (sessionId: string, title: string | null) => void;
  onClose: () => void;
}

export function HistoryPicker({ root, known, onResume, onClose }: HistoryPickerProps) {
  const found = useFolderHistory(root, known);
  const [filter, setFilter] = useState("");
  /** The account whose conversations are on screen; null is everybody's. */
  const [account, setAccount] = useState<string | null>(null);
  /**
   * The account the CLI is signed in as, underlined wherever it appears.
   *
   * Asked once, when the dialog opens: it is one line out of a file, and the
   * answer cannot change while somebody is reading a list of conversations
   * they have already had.
   */
  const [signedIn, setSignedIn] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    void currentAccount().then((email) => {
      if (live) setSignedIn(email);
    });
    return () => {
      live = false;
    };
  }, []);
  const [selected, setSelected] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);

  const query = filter.trim();
  const searchable = query.length >= SEARCH_CHARS;

  /**
   * What the folder answered, and to which query.
   *
   * Kept with its query rather than as bare rows, because the answer arrives
   * after two more letters have been typed as often as not — and a list that
   * is the reply to a question nobody is asking any more is worse than the
   * one it replaced.
   */
  const [hits, setHits] = useState<{ query: string; rows: ConversationHit[] } | null>(null);
  const knownKey = known.join(",");

  /**
   * The accounts this folder's history was had under, most recent first.
   *
   * Counted off the whole listing rather than off the rows on screen, so the
   * menu keeps saying how much is behind each of them while one is chosen — a
   * filter whose own figures change as you use it is one you cannot read, and
   * the other accounts would vanish from the list that is meant to get you
   * back to them.
   */
  const accounts = useMemo(() => {
    const seen = new Map<string, number>();
    for (const row of found ?? []) {
      if (row.account) seen.set(row.account, (seen.get(row.account) ?? 0) + 1);
    }
    return [...seen.entries()];
  }, [found]);

  /** Empty is everybody's, as it is in the other menus this window draws. */
  const accountOptions = useMemo<Choice<string>[]>(
    () => [
      { value: "", label: "All accounts", hint: `${found?.length ?? 0}` },
      ...accounts.map(([email, count]) => ({
        value: email,
        label: email,
        hint: `${count}`,
        current: email === signedIn,
      })),
    ],
    [accounts, found, signedIn]
  );

  useEffect(() => {
    if (!searchable) {
      setHits(null);
      return;
    }
    /*
      Debounced, because every keystroke is a walk over a folder of
      transcripts. 200ms is the pause between words rather than between
      letters, which is where the typing actually stops.
    */
    let live = true;
    const timer = window.setTimeout(() => {
      // The account goes to the backend rather than being filtered out of the
      // answer here: the search stops at the first twenty it finds, and twenty
      // rows of somebody else's conversations would come back as "nothing".
      void searchConversations(
        root,
        query,
        knownKey ? knownKey.split(",") : [],
        account
      ).then((rows) => {
        if (live) setHits({ query, rows });
      });
    }, 200);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [root, query, searchable, knownKey, account]);

  /** A query is out and what came back is not its answer. */
  const searching = searchable && hits?.query !== query;

  /**
   * The rows on screen: what the folder said, or what is already in hand.
   *
   * A search crosses to Rust and reads files, so there is a moment where the
   * answer is not back yet. The list filters itself on titles and branches in
   * the meantime — instantly, out of rows it already has — and the fuller
   * answer replaces it when it arrives. Nothing goes blank while a search is
   * in flight, which is the whole difference between this feeling instant and
   * feeling slow.
   */
  const rows = useMemo(() => {
    // The answer first, before anything that depends on the directory
    // listing: a search can come back while the listing is still in flight,
    // and rows that have arrived are not worth hiding behind rows that have
    // not. It is narrowed already — the backend was told whose to look at.
    if (query && hits?.query === query) return hits.rows;
    if (!found) return [];
    const mine = account ? found.filter((row) => row.account === account) : found;
    if (!query) return mine;
    // The branch counts as part of the row: "the one on the release branch" is
    // how these are remembered at least as often as by their opening line.
    const needle = query.toLowerCase();
    return mine.filter((row) =>
      `${row.title ?? ""} ${row.branch ?? ""}`.toLowerCase().includes(needle)
    );
  }, [found, query, hits, account]);

  useEffect(() => setSelected(0), [filter, hits, account]);

  useEffect(() => {
    const row = listRef.current?.querySelector<HTMLElement>(`[data-row="${selected}"]`);
    scrollIntoViewWithin(listRef.current, row);
  }, [selected]);

  const choose = (row: PastConversation) => {
    onResume(row.sessionId, row.title);
    onClose();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    switch (e.key) {
      case "ArrowDown":
        e.preventDefault();
        setSelected((i) => Math.min(i + 1, rows.length - 1));
        break;
      case "ArrowUp":
        e.preventDefault();
        setSelected((i) => Math.max(i - 1, 0));
        break;
      case "Enter":
        e.preventDefault();
        if (rows[selected]) choose(rows[selected]);
        break;
    }
  };

  return (
    <ClaudeDialog
      title="Earlier conversations"
      mark={<History size={12} className="editor-palette-icon" />}
      shape="list"
      onClose={onClose}
      onKeyDown={onKeyDown}
      footer={
        <>
          <span className="editor-workspace-hint text-[10px]">
            Opening one resumes it with its full history
          </span>
          <div className="flex-1 min-w-[8px]" />
          <KeyHint keys={["↑", "↓"]}>choose</KeyHint>
          <KeyHint keys={["↵"]}>resume</KeyHint>
        </>
      }
    >
      <div className="editor-workspace-bar flex items-center gap-1.5 px-3.5 py-2.5 shrink-0">
        {/*
          Whose conversations to look at.

          Only when more than one account has worked in this folder: with one,
          every option would say the same thing and the control could not
          change the list. A menu rather than the chips the other two pickers
          use, because those ask a question with two fixed answers and this one
          has as many answers as the folder has accounts — and each is a long
          address, which is a line of them across a 520px dialog.
        */}
        {accounts.length > 1 && (
          <div className="claude-account-pick shrink-0 min-w-0">
            <Select
              value={account ?? ""}
              options={accountOptions}
              onChange={(chosen) => setAccount(chosen || null)}
              ariaLabel="Filter by the account a conversation was had under"
              title={account ? `Showing ${account}` : "Every account that has worked here"}
            />
          </div>
        )}
        <div className="editor-workspace-find flex items-center gap-1.5 flex-1 min-w-0">
          <Search size={11} className="shrink-0" />
          <input
            autoFocus
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onPaste={(e) => e.stopPropagation()}
            placeholder="Search what was said, a title, or a branch…"
            spellCheck={false}
            role="combobox"
            aria-expanded
            aria-controls="claude-history-list"
            aria-activedescendant={rows[selected] ? `claude-history-row-${selected}` : undefined}
            aria-label="Search this folder’s conversations"
            className="editor-workspace-find-input flex-1 min-w-0"
          />
          {/* The folder is being read. Said rather than spun: the rows under
              it are the title matches, which are already right — what is
              still coming is the ones that match on what was said. */}
          {searching && <span className="claude-searching shrink-0">searching…</span>}
          {filter && (
            <button
              className="editor-workspace-find-clear shrink-0"
              onClick={() => setFilter("")}
              title="Clear the filter"
              aria-label="Clear the filter"
            >
              <X size={10} />
            </button>
          )}
        </div>
      </div>

      <div
        ref={listRef}
        id="claude-history-list"
        role="listbox"
        aria-label="Earlier conversations"
        className="flex-1 min-h-0 overflow-y-auto py-1"
      >
        {rows.map((row, index) => {
          const match = hitOf(row);
          return (
            <div
              key={row.sessionId}
              id={`claude-history-row-${index}`}
              data-row={index}
              role="option"
              aria-selected={index === selected}
              className={`editor-workspace-item flex items-start gap-2.5 px-3.5 py-2 ${
                index === selected ? "selected" : ""
              }`}
              onMouseEnter={() => setSelected(index)}
            >
            <button
              className="flex items-start gap-2.5 flex-1 min-w-0 text-left"
              onClick={() => choose(row)}
              title={`${row.sessionId}\nResume with its full history`}
            >
              <span className="w-3.5 shrink-0 flex items-center justify-center h-[17px]">
                <span className="claude-dot" />
              </span>
              <span className="flex flex-col min-w-0 flex-1">
                <span className="text-[12px] truncate">{conversationLabel(row)}</span>
                <span className="flex items-center gap-2 min-w-0">
                  {/*
                    The branch it was on, where there was one. Two conversations
                    about the same repository are told apart by this more often
                    than by their opening line.
                  */}
                  {row.branch && (
                    <span
                      className="claude-branch flex items-center gap-1 text-[10px] min-w-0"
                      title={`Started on ${row.branch}`}
                    >
                      <GitBranch size={9} className="shrink-0" />
                      <span className="truncate">{row.branch}</span>
                    </span>
                  )}
                  {/*
                    Whose conversation it was.

                    On every row, not only where it changes: a folder's history
                    runs across however many accounts have been signed in here,
                    and a mark that appears on some rows is one that has to be
                    worked out before it can be read.

                    This line used to print the session id when there was no
                    branch, which was already written up here as telling nobody
                    anything — so the id gives up the place it was holding. It
                    is still in the row's tooltip, where a thing you occasionally
                    need to copy belongs.
                  */}
                  {row.account && (
                    <span
                      className={`claude-account flex items-center gap-1 min-w-0 ${
                        row.account === signedIn ? "current" : ""
                      }`}
                      title={
                        row.account === signedIn
                          ? `Had under ${row.account}, the account you are signed in as`
                          : `Had under ${row.account}`
                      }
                    >
                      <AtSign size={9} className="shrink-0" />
                      {/* Underlined when it is the account signed in now: in a
                          column of addresses that are all somebody's, the one
                          worth finding first is the one you are. */}
                      <span className="truncate">{row.account}</span>
                    </span>
                  )}
                  {/* How often it came up, which is the difference between the
                      conversation that mentioned a thing and the one that was
                      about it. Absent at one, where the snippet says it all. */}
                  {(match?.matches ?? 0) > 1 && (
                    <span className="claude-mentions shrink-0">
                      {match?.matches} mentions
                    </span>
                  )}
                </span>
                {/*
                  Where it came up, in the words it came up in — and who said
                  it, because "you asked about this" and "Claude mentioned
                  this" are different answers to the same search.
                */}
                {match?.snippet && (
                  <span className="claude-snippet truncate">
                    <span className="claude-snippet-who">
                      {match.speaker === "claude" ? "Claude" : "you"}
                    </span>
                    {match.snippet}
                  </span>
                )}
              </span>
            </button>
              <span className="editor-workspace-path text-[10px] shrink-0">
                {when(row.updatedAt)}
              </span>
            </div>
          );
        })}

        {rows.length === 0 && (
          <div className="editor-workspace-empty px-3.5 py-6 text-center text-[11px]">
            {/*
              Each of these says which of the things in hand came up empty, so
              the next move is obvious: wait, widen the query, or drop the
              account — the one filter whose chip is easy to forget is on.
            */}
            {found === null
              ? "Reading this folder’s history…"
              : searching
                ? "Searching this folder…"
                : query && account
                  ? `Nothing of ${account}’s mentions “${query}”.`
                  : query
                    ? `Nothing here mentions “${query}”.`
                    : account
                      ? `Nothing else on disk under ${account}.`
                      : "Nothing else on disk for this folder."}
          </div>
        )}
      </div>
    </ClaudeDialog>
  );
}
