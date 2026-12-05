/**
 * Settings, as a dialog over the window.
 *
 * It was a body screen that `/model` swapped the transcript for, and
 * before that it was nothing — you discovered the command or you did
 * not. Both were wrong in the same way: changing a setting is a thing
 * you do *to* the conversation, not instead of it. The transcript
 * staying visible underneath is the point, and so is closing this and
 * finding everything exactly as you left it.
 *
 * ## Why tabs, and these tabs
 *
 * One scrolling form was fine while there was one model. Models are a
 * list now — several providers, several models, a price plan each — and
 * a list plus three unrelated sections in one scroll is a form where the
 * thing you came to change is never on screen.
 *
 * So: **Models** is the list and its editor. **Web search** is the Exa
 * key, which is a different provider with a different bill and belongs
 * nowhere near the model that is answering. **Behaviour** is what the
 * agent may do and what it may spend — the two settings that are about
 * the session rather than about who is serving it. **Session** is the
 * views: tokens, tools, earlier conversations. Those are not settings at
 * all, and they open in the body where there is room to read them.
 *
 * ## One draft, one save
 *
 * Every tab edits one draft and the Save button writes all of it. The
 * alternative — a save per section — is four ways for the file and the
 * screen to disagree, and the backend takes the whole shape anyway so it
 * would have bought nothing.
 */

import { Fragment, useEffect, useState } from "react";
import {
  Check,
  ChevronRight,
  Cpu,
  Database,
  Globe,
  History,
  Plus,
  Sliders,
  Trash2,
} from "lucide-react";
import { Dialog } from "./FigyDialog";
import {
  MODE_LABEL,
  formatCost,
  formatTokens,
  typedNumber,
  type PermissionMode,
} from "../../services/figycode-blocks";
import {
  atlasEstimate,
  atlasCancelEmbedding,
  atlasEmbed,
  atlasForget,
  atlasIndex,
  atlasOffered,
  atlasCreateCollection,
  atlasDraft,
  atlasSave,
  atlasSettings,
  atlasSpend,
  atlasStatus,
  atlasTestEmbedder,
  atlasTestMilvus,
  type AgentSettings,
  type AgentStatus,
  type AtlasCheck,
  type AtlasEstimate,
  type AtlasSpend,
  type AtlasView,
  type ProviderModel,
  type RouterCheck,
  type Surface,
} from "../../services/figycode-agent";

/* ─── Tabs ────────────────────────────────────────────────────────────────── */

type Tab = "models" | "web" | "atlas" | "behaviour" | "session";

const TABS: { id: Tab; label: string; icon: typeof Cpu }[] = [
  { id: "models", label: "Models", icon: Cpu },
  { id: "web", label: "Web search", icon: Globe },
  // Beside Web search, because the two are the same kind of thing: another
  // provider, another bill, and nothing the agent needs to work at all.
  { id: "atlas", label: "Atlas", icon: Database },
  { id: "behaviour", label: "Behaviour", icon: Sliders },
  { id: "session", label: "Session", icon: History },
];

/** The three modes, in the order shift+tab cycles them. */
const MODES: PermissionMode[] = ["ask", "acceptEdits", "plan"];

const MODE_NOTE: Record<PermissionMode, string> = {
  ask: "Edits and commands are asked about",
  acceptEdits: "Edits land; commands and the network still ask",
  plan: "Reads and thinks, changes nothing",
};

/**
 * A new model's id.
 *
 * Minted here because the window is what creates the row, and it has to
 * be stable from that moment: the `active` pointer is an id, and a row
 * keyed by its position would change identity the first time somebody
 * deleted the one above it.
 */
function mintId(): string {
  return `m${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
}

/** `api.openai.com`, from whatever was typed. */
function host(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url.replace(/^https?:\/\//, "").split("/")[0];
  }
}

/* ─── A number you can actually type ──────────────────────────────────────── */

/**
 * A number field that holds what was typed, not what it parses to.
 *
 * The arithmetic is in `typedNumber`, which is where the explanation of
 * why this is not a one-liner lives. What is here is the half that
 * needs a component: the text is state for as long as the field is
 * mounted, and the parsed value is pushed up on every keystroke.
 */
function NumberField({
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

/* ─── The dialog ──────────────────────────────────────────────────────────── */

/**
 * Figy Atlas, which is the one tab that saves itself.
 *
 * Every other tab edits one draft and the dialog's Save writes all of it,
 * and the file's own docs say why that is right. This one departs from it,
 * for a reason that is not stylistic: **the two credentials live in the OS
 * keychain and never cross into the window.** They cannot be part of a draft
 * that was loaded from the backend, because nothing loads them — the window
 * is told whether a key exists, never what it is.
 *
 * So the key boxes start empty and mean *leave what is stored alone*. Typing
 * replaces; clearing a box that says "stored" does nothing, because empty is
 * already the resting state. Deleting is its own button, so that it is a
 * thing somebody decided rather than a thing that happened.
 *
 * **A Test button writes the form before it asks anything.** What it tests
 * is what is stored — the token it needs is in the keychain and never
 * comes back to the window, so there is no second configuration it could
 * test instead. That used to mean a Test on a form nobody had saved tested
 * the empty settings underneath it, and answered a freshly typed Zilliz
 * URI with *"No Milvus URI is set."* — a sentence that reads as a broken
 * account rather than as an unsaved form. Saving first keeps the rule and
 * removes the only way it could lie.
 */
function AtlasPanel({ surface }: { surface: Surface }) {
  const [view, setView] = useState<AtlasView | null>(null);
  const [milvusToken, setMilvusToken] = useState("");
  const [embeddingKey, setEmbeddingKey] = useState("");
  const [milvusCheck, setMilvusCheck] = useState<AtlasCheck | null>(null);
  const [embedCheck, setEmbedCheck] = useState<AtlasCheck | null>(null);
  const [busy, setBusy] = useState<
    "milvus" | "embed" | "save" | "run" | "collection" | null
  >(null);
  /** `undefined` while it is still being asked for; `null` means no folder. */
  const [estimate, setEstimate] = useState<AtlasEstimate | null | undefined>(undefined);
  const [failure, setFailure] = useState<string | null>(null);
  /** The backend's own sentence: `497 files · 5,293 symbols · indexed just now`. */
  const [progress, setProgress] = useState("");
  /** What has really been spent, as against what was quoted. */
  const [spend, setSpend] = useState<AtlasSpend | null>(null);
  /**
   * Whether the model is being offered the search tool at all.
   *
   * Four conditions gate it and every one of them is silent: the tool is
   * absent, the model greps instead and answers well, and an index
   * somebody just paid for looks used and is not.
   */
  const [offered, setOffered] = useState("");
  /** The last thing a run or a Forget said, verbatim. */
  const [said, setSaid] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    atlasSettings()
      .then((loaded) => alive && setView(loaded))
      .catch((error) => alive && setFailure(String(error)));
    const look = () => {
      if (!alive) return;
      void atlasEstimate(surface)
        .then((found) => alive && setEstimate(found))
        .catch(() => {});
      void atlasStatus(surface)
        .then((line) => alive && setProgress(line))
        .catch(() => {});
      void atlasSpend(surface)
        .then((found) => alive && setSpend(found))
        .catch(() => {});
      void atlasOffered()
        .then((line) => alive && setOffered(line))
        .catch(() => {});
    };
    look();
    /*
      Polled rather than pushed, and only while this tab is on screen.

      A scan emits no event of its own — it is a thread with a mutex, which
      is all `atlas_symbol` ever needed. Two seconds is slower than a
      progress bar and costs nothing when nobody is looking, because the
      interval dies with the tab.
    */
    const timer = window.setInterval(look, 2000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [surface]);

  if (failure) {
    return <div className="figy-dialog-note">Atlas settings could not be read: {failure}</div>;
  }
  if (!view) {
    return <div className="figy-dialog-note muted">Reading settings…</div>;
  }

  const patch = (change: Partial<AtlasView>) => setView({ ...view, ...change });

  /**
   * Writes the form, and the typed credentials with it.
   *
   * Shared by Save and by both Test buttons. The field list comes from
   * `atlasDraft` rather than being written out here, so a setting added
   * later cannot be left out of the one place that sends it.
   */
  const persist = async () => {
    const saved = await atlasSave(
      atlasDraft(view),
      // Left out entirely when untouched, which is what means "keep".
      milvusToken.trim() ? milvusToken : undefined,
      embeddingKey.trim() ? embeddingKey : undefined,
    );
    setView(saved);
    setMilvusToken("");
    setEmbeddingKey("");
  };

  const save = async () => {
    setBusy("save");
    try {
      await persist();
    } catch (error) {
      setFailure(String(error));
    } finally {
      setBusy(null);
    }
  };

  const test = async (which: "milvus" | "embed") => {
    setBusy(which);
    try {
      // Before asking, not after: the backend tests what is stored, and
      // what is on screen is what somebody means by "this".
      await persist();
      if (which === "milvus") setMilvusCheck(await atlasTestMilvus());
      else {
        const check = await atlasTestEmbedder();
        setEmbedCheck(check);
        // The backend kept the width; reflect it without a reload.
        if (check.dimensions) patch({ embedDimensions: check.dimensions });
      }
    } catch (error) {
      setFailure(String(error));
    } finally {
      setBusy(null);
    }
  };

  /**
   * Makes the collection early, which no run requires.
   *
   * It reports into the same place the Test button does, because it
   * answers the same question — *is this configuration real* — and two
   * answers to one question in two different places is how somebody comes
   * to read a stale one.
   */
  const createCollection = async () => {
    setBusy("collection");
    try {
      await persist();
      setMilvusCheck({ ok: true, message: await atlasCreateCollection(), dimensions: null });
    } catch (error) {
      setMilvusCheck({ ok: false, message: String(error), dimensions: null });
    } finally {
      setBusy(null);
    }
  };

  const forget = async () => {
    setSaid(await atlasForget(surface));
    setEstimate(await atlasEstimate(surface));
    setProgress(await atlasStatus(surface));
    setSpend(await atlasSpend(surface));
  };

  /**
   * The only button here that spends money.
   *
   * It waits for the run rather than firing and forgetting, because the
   * sentence above it carried a price: somebody who pressed it is owed a way
   * to tell a finished run from one that never started.
   */
  const embedAll = async () => {
    setBusy("run");
    setSaid(null);
    try {
      setSaid(await atlasEmbed(surface));
    } catch (error) {
      setSaid(String(error));
    } finally {
      setBusy(null);
      setSpend(await atlasSpend(surface).catch(() => null));
    }
  };

  const index = async () => {
    setProgress(await atlasIndex(surface));
  };

  const text = (
    label: string,
    value: string,
    onChange: (value: string) => void,
    placeholder: string,
    hint?: string,
  ) => (
    <label className="figy-field" key={label}>
      <span className="figy-field-label">{label}</span>
      <input
        className="figy-input"
        value={value}
        placeholder={placeholder}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        onPaste={(e) => e.stopPropagation()}
        /* Enter saves, as on every other tab — this one just saves itself. */
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            void save();
          }
        }}
      />
      {hint && <span className="figy-field-hint">{hint}</span>}
    </label>
  );

  const result = (check: AtlasCheck | null) =>
    check && (
      <div className={`figy-dialog-note ${check.ok ? "" : "muted"}`}>
        {check.ok ? "✓ " : "✗ "}
        {check.message}
      </div>
    );

  return (
    <>
      <div className="figy-dialog-note">
        Atlas indexes this project so the agent can search it by meaning rather than by
        text. <strong>It is off, and off means nothing leaves this machine.</strong> Symbol
        search works either way — it reads a local file and costs nothing. What this
        switch turns on is the half that embeds your code with a provider and stores the
        vectors in Milvus.
      </div>

      <button
        type="button"
        role="menuitemcheckbox"
        aria-checked={view.enabled}
        className={`figy-settings-row ${view.enabled ? "on" : ""}`}
        onClick={() => patch({ enabled: !view.enabled })}
      >
        <span className="figy-settings-icon">{view.enabled ? <Check size={12} /> : null}</span>
        <span className="figy-settings-label">Send code to an embedding provider</span>
      </button>

      <div className="figy-dialog-section">
        <div className="figy-dialog-section-head">Milvus</div>
        <div className="figy-form">
          {text(
            "URI",
            view.milvusUri,
            (milvusUri) => patch({ milvusUri }),
            "https://in01-….zillizcloud.com:19530",
            "Self-hosted or Zilliz Cloud — both speak the same API.",
          )}
          {text(
            "Database",
            view.milvusDatabase,
            (milvusDatabase) => patch({ milvusDatabase }),
            "the server's default",
            // Zilliz refuses `default` with a message naming a database
            // nobody typed, so Test lists what is actually there.
            "Zilliz Cloud needs the cluster's own database here — Test connection names them.",
          )}
          {text(
            "Username",
            view.milvusUsername,
            (milvusUsername) => patch({ milvusUsername }),
            "blank for an API key",
            "Only for a server that authenticates by user. The password goes in the box below.",
          )}
          {text(
            view.milvusUsername.trim() ? "Password" : "Token or API key",
            milvusToken,
            setMilvusToken,
            view.hasMilvusToken ? "•••••••• — stored. Type to replace it." : "optional on a local server",
            view.keychainError ?? "Kept in this machine's keychain, never in a settings file.",
          )}
          {text(
            "Collection",
            view.milvusCollection,
            (milvusCollection) => patch({ milvusCollection }),
            "figy_atlas",
            "Made by the button below, or by the first index if it is not there.",
          )}
        </div>
        <div className="figy-dialog-row">
          <button
            type="button"
            className="figy-button"
            disabled={busy !== null}
            onClick={() => test("milvus")}
          >
            {busy === "milvus" ? "Asking…" : "Test connection"}
          </button>
          <button
            type="button"
            className="figy-button"
            disabled={busy !== null}
            onClick={createCollection}
            title={
              view.embedDimensions === null
                ? "The vector width decides the schema — read it first, under Embeddings."
                : `Creates ${view.milvusCollection || "the collection"} now, with ${view.embedDimensions}-wide vectors.`
            }
          >
            {busy === "collection" ? "Creating…" : "Create collection"}
          </button>
        </div>
        {result(milvusCheck)}
      </div>

      <div className="figy-dialog-section">
        <div className="figy-dialog-section-head">Embeddings</div>
        <div className="figy-form">
          {text(
            "Base URL",
            view.embedBaseUrl,
            (embedBaseUrl) => patch({ embedBaseUrl }),
            "https://api.openai.com/v1",
            "Any OpenAI-compatible endpoint, including your own.",
          )}
          {text(
            "Model",
            view.embedModel,
            (embedModel) => patch({ embedModel }),
            "text-embedding-3-small",
            // A text box rather than a list, on purpose: a fixed list is
            // wrong the week after a release.
            "Typed, not chosen — a model released tomorrow works tomorrow.",
          )}
          {text(
            "API key",
            embeddingKey,
            setEmbeddingKey,
            view.hasEmbeddingKey ? "•••••••• — stored. Type to replace it." : "required",
            "Kept in this machine's keychain.",
          )}
          {text(
            "Price per million tokens",
            view.embedPricePerMillion === null ? "" : String(view.embedPricePerMillion),
            (raw) =>
              patch({
                embedPricePerMillion: raw.trim() === "" ? null : Number(raw) || null,
              }),
            "0.02",
            // Declared rather than discovered, and the hint says why so
            // nobody files it as a missing feature.
            "No embedding API reports its own price, so this one is yours to set.",
          )}
          {text(
            "Requests at once",
            String(view.embedConcurrency),
            (raw) => patch({ embedConcurrency: Number(raw) || 0 }),
            "4",
            // Indexing happens while somebody is working. Unbounded, it gets
            // them rate limited during their own session.
            "1 to 16. Higher finishes sooner and is likelier to be rate limited.",
          )}
        </div>
        <button
          type="button"
          className="figy-button"
          disabled={busy !== null}
          onClick={() => test("embed")}
        >
          {busy === "embed" ? "Asking…" : "Test and read dimensions"}
        </button>
        {result(embedCheck)}
        {view.embedDimensions !== null && (
          <div className="figy-dialog-note muted">
            Vectors are {view.embedDimensions} wide. This decides the Milvus schema, so it
            is read from the provider rather than typed.
          </div>
        )}
      </div>

      <div className="figy-dialog-section">
        <div className="figy-dialog-section-head">This project</div>
        {estimate === undefined ? (
          <div className="figy-dialog-note muted">Counting…</div>
        ) : estimate === null ? (
          <div className="figy-dialog-note muted">No folder is open.</div>
        ) : (
          <>
            <div className="figy-dialog-note">{progress || "Not indexed yet."}</div>

            {/*
              The question this answers was asked out loud: the harness is
              not calling any atlas tool, why? Four silent conditions gate
              the search tool, and a model that cannot see it greps instead
              and answers perfectly well — so a feature somebody has just
              paid to index with looks used and is not.
            */}
            {offered && (
              <div className={`figy-dialog-note ${offered.includes("not offered") ? "" : "muted"}`}>
                {offered}
              </div>
            )}

            {estimate.chunks > 0 && (
              /*
                The whole confirmation, before anything is sent. It names the
                volume, the money and both destinations, because this is the
                only moment anybody is asked and a price with no recipient is
                not consent.

                It is shown whether or not the feature is on, because the
                question it answers — what would this cost me — is the one
                somebody asks *before* turning it on.
              */
              <div className="figy-dialog-note">
                {formatTokens(estimate.chunks)} chunks over{" "}
                {formatTokens(estimate.files)} files, about{" "}
                {formatTokens(estimate.tokens)} tokens. Embedding them would send the
                code to <strong>{estimate.embedder}</strong> ({estimate.model}) and
                store the vectors in Milvus at <strong>{estimate.milvus}</strong>
                {estimate.dollars === null
                  ? ", for an unknown amount — no price is set."
                  : `, for about ${formatCost(estimate.dollars)}.`}
              </div>
            )}

            <div className="figy-dialog-row">
              <button type="button" className="figy-button" onClick={() => void index()}>
                {/* One button, two words, because a Merkle re-index *is* an
                    index — it just finds less to do. */}
                {estimate.chunks > 0 ? "Re-index" : "Index"}
              </button>
              {/*
                Only when the switch is on, and that is not a nicety. This is
                the button that sends code to a third party; offering it
                while the feature is off would make the switch a suggestion.
              */}
              {view.enabled && estimate.chunks > 0 && (
                <button
                  type="button"
                  className="figy-button primary"
                  disabled={busy !== null}
                  onClick={() => void embedAll()}
                >
                  {busy === "run" ? "Embedding…" : "Embed and store"}
                </button>
              )}
              {busy === "run" && (
                <button
                  type="button"
                  className="figy-button"
                  onClick={() => void atlasCancelEmbedding(surface)}
                >
                  Stop
                </button>
              )}
              {estimate.chunks > 0 && busy !== "run" && (
                <button type="button" className="figy-button" onClick={() => void forget()}>
                  Forget this project
                </button>
              )}
            </div>

            {said && <div className="figy-dialog-note">{said}</div>}

            {spend && spend.requests > 0 && (
              /*
                What it really cost, beside what it was quoted.

                Shown together on purpose: the estimate above is a guess made
                from byte counts, and this is what the provider said it
                billed. A guess that is badly wrong is then visible rather
                than believed for ever — and the measured bytes-per-token is
                what the next estimate uses.
              */
              <div className="figy-dialog-note muted">
                {spend.progress} Billed so far: {formatTokens(spend.tokens)} tokens over{" "}
                {spend.requests} request{spend.requests === 1 ? "" : "s"},{" "}
                {formatCost(spend.costUsd)}.
                {spend.bytesPerToken !== null &&
                  ` Measured at ${spend.bytesPerToken.toFixed(1)} bytes a token, which is what the estimate above now uses.`}
              </div>
            )}

            <div className="figy-dialog-note muted">
              The walk, the chunker and symbol search are local and cost nothing. Only
              the embedding half spends money, and only when the switch above is on.
            </div>
          </>
        )}
      </div>

      <div className="figy-dialog-section">
        <button type="button" className="figy-button primary" disabled={busy !== null} onClick={save}>
          {busy === "save" ? "Saving…" : "Save Atlas settings"}
        </button>
        <div className="figy-dialog-note muted">
          The two keys go to this machine's keychain. Everything else is written
          alongside the other settings.
        </div>
      </div>
    </>
  );
}

export function SettingsDialog({
  status,
  mode,
  earlier,
  rules,
  onMode,
  onSave,
  onTest,
  onCommand,
  onClose,
  surface,
}: {
  /** What the backend says is stored. The only source there is. */
  status: AgentStatus;
  /** Which window's project the Atlas tab reports on. */
  surface: Surface;
  mode: PermissionMode;
  /** How many conversations this folder has had. */
  earlier: number;
  /** The project's own rules file, when it has one. */
  rules: string | null;
  onMode: (mode: PermissionMode) => void;
  onSave: (settings: AgentSettings) => void;
  /** One real call to the tool picker, for the button that asks. */
  onTest: () => Promise<RouterCheck>;
  onCommand: (name: string) => void;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<Tab>("models");
  const [models, setModels] = useState<ProviderModel[]>(status.models);
  const [active, setActive] = useState<string | null>(status.active);
  const [budget, setBudget] = useState<number | undefined>(status.budgetUsd);
  const [exa, setExa] = useState("");
  const [router, setRouter] = useState(status.router);
  const [routerKey, setRouterKey] = useState("");
  const [routerModel, setRouterModel] = useState(status.routerModel ?? "");
  const [routerPrice, setRouterPrice] = useState<number | undefined>(
    status.routerPrice ?? undefined
  );
  /** The last real call to the picker, when somebody has asked for one. */
  const [check, setCheck] = useState<RouterCheck | null>(null);
  const [checking, setChecking] = useState(false);
  /**
   * Which row is open for editing. A new one opens itself.
   *
   * With exactly one model, that one: there is nothing to choose
   * between, so a collapsed row would be a click in the way of the only
   * thing anybody opened this to change.
   */
  const [editing, setEditing] = useState<string | null>(
    status.models.length === 1 ? status.models[0].id : null
  );

  const change = (id: string, patch: Partial<ProviderModel>) =>
    setModels((list) => list.map((m) => (m.id === id ? { ...m, ...patch } : m)));

  const add = () => {
    const one: ProviderModel = {
      id: mintId(),
      label: "",
      baseUrl: "https://api.openai.com/v1",
      model: "",
    };
    setModels((list) => [...list, one]);
    setEditing(one.id);
    // The first model anybody adds is the one they want to use.
    if (!active) setActive(one.id);
  };

  const remove = (id: string) => {
    setModels((list) => list.filter((m) => m.id !== id));
    if (active === id) setActive(null);
    if (editing === id) setEditing(null);
  };

  const save = () =>
    onSave({
      models,
      active,
      budgetUsd: budget,
      exaKey: exa.trim() || undefined,
      router,
      routerKey: routerKey.trim() || undefined,
      routerModel: routerModel.trim() || undefined,
      routerPrice,
    });

  /* ─── Small field helpers ──────────────────────────────────────────────── */

  const field = (
    label: string,
    value: string,
    onChange: (value: string) => void,
    placeholder: string,
    hint?: string
  ) => (
    <label className="figy-field" key={label}>
      <span className="figy-field-label">{label}</span>
      <input
        className="figy-input"
        value={value}
        placeholder={placeholder}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        onPaste={(e) => e.stopPropagation()}
        /* Enter saves: a form everybody submits from the keyboard. */
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            save();
          }
        }}
      />
      {hint && <span className="figy-field-hint">{hint}</span>}
    </label>
  );

  const number = (
    label: string,
    value: number | undefined,
    set: (n: number | undefined) => void,
    placeholder = "0"
  ) => (
    <NumberField key={label} label={label} value={value} placeholder={placeholder} onChange={set} />
  );

  const link = (label: string, command: string, value: string) => (
    <button
      type="button"
      className="figy-settings-link"
      key={command + label}
      onClick={() => {
        onClose();
        onCommand(command);
      }}
    >
      <span className="figy-settings-link-label">{label}</span>
      <span className="figy-settings-link-value">{value}</span>
    </button>
  );

  /* ─── Panels ───────────────────────────────────────────────────────────── */

  const modelsPanel = (
    <>
      <div className="figy-dialog-note">
        Anything that speaks the OpenAI chat API. The one with the dot answers; each
        carries its own prices, so the status bar is right whichever is in use.
      </div>

      {models.length === 0 ? (
        <div className="figy-empty">
          No models yet. Add one and FigyCode can answer — base URL, model name and a
          key is the whole of it.
        </div>
      ) : (
        /*
          A table, because these are rows of the same four facts and a
          column is how you compare them. The thing somebody comes here
          to do with two models is decide which to use, and that is a
          question about price and context window side by side — a
          stack of cards makes you hold one in your head while you
          read the next.
        */
        <table className="figy-table">
          {/*
            Fixed widths, declared once. `table-layout: auto` sizes to
            content, which in a dialog means the longest base URL
            anybody has pasted decides how wide the window is — and
            since the body is a flex child, it pushed the dialog past
            its own edge rather than truncating.
          */}
          <colgroup>
            <col style={{ width: "26px" }} />
            <col />
            <col style={{ width: "116px" }} />
            <col style={{ width: "74px" }} />
            <col style={{ width: "64px" }} />
            <col style={{ width: "30px" }} />
          </colgroup>
          <thead>
            <tr>
              <th className="pick" scope="col">
                <span className="sr-only">In use</span>
              </th>
              <th scope="col">Model</th>
              <th className="num" scope="col">
                In / Out
              </th>
              <th className="num" scope="col">
                Window
              </th>
              <th scope="col">Key</th>
              <th className="act" scope="col">
                <span className="sr-only">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {models.map((one) => {
              const open = editing === one.id;
              const chosen = active === one.id;
              return (
                <Fragment key={one.id}>
                  <tr className={`${chosen ? "on" : ""} ${open ? "open" : ""}`}>
                    {/*
                      The dot is the choice and the name is the editor,
                      kept apart: picking which model answers is the
                      thing done most often here, and it should not
                      mean opening a form and finding somewhere to
                      click out of it.
                    */}
                    <td className="pick">
                      <button
                        type="button"
                        className={`figy-model-pick ${chosen ? "on" : ""}`}
                        onClick={() => setActive(one.id)}
                        title={chosen ? "This model answers" : "Use this model"}
                        aria-pressed={chosen}
                      >
                        <span className="figy-model-dot" />
                      </button>
                    </td>

                    <td>
                      <button
                        type="button"
                        className="figy-table-name"
                        onClick={() => setEditing(open ? null : one.id)}
                        aria-expanded={open}
                      >
                        <ChevronRight size={11} className={`figy-table-caret ${open ? "on" : ""}`} />
                        <span className="truncate">
                          {one.label.trim() || one.model || "Untitled model"}
                        </span>
                      </button>
                      {/*
                        The model id and where it lives, under the
                        name. They were a column each, which is two
                        columns of mostly-truncated text to say one
                        thing: which model this row actually is.
                      */}
                      <span className="figy-table-sub truncate" title={one.baseUrl}>
                        {[one.label.trim() ? one.model : "", host(one.baseUrl)]
                          .filter(Boolean)
                          .join(" · ") || "not set up"}
                      </span>
                    </td>

                    <td className="num">
                      {one.inputPrice || one.outputPrice ? (
                        <>
                          {formatCost(one.inputPrice ?? 0)}
                          <span className="figy-table-dim"> / </span>
                          {formatCost(one.outputPrice ?? 0)}
                        </>
                      ) : (
                        <span className="figy-table-dim">not set</span>
                      )}
                    </td>

                    <td className="num">
                      {one.contextWindow ? (
                        formatTokens(one.contextWindow)
                      ) : (
                        <span className="figy-table-dim">—</span>
                      )}
                    </td>

                    <td>
                      {/*
                        Said on the row rather than inside the editor:
                        a model with no key is the commonest reason a
                        window will not send, and finding that out
                        should not mean opening each one in turn.
                      */}
                      <span className={`figy-pip ${one.hasKey || one.apiKey ? "ok" : "bad"}`}>
                        {one.hasKey || one.apiKey ? "stored" : "missing"}
                      </span>
                    </td>

                    <td className="act">
                      <button
                        type="button"
                        className="figy-iconbtn"
                        onClick={() => remove(one.id)}
                        title="Remove this model"
                        aria-label={`Remove ${one.label || one.model || "this model"}`}
                      >
                        <Trash2 size={11} />
                      </button>
                    </td>
                  </tr>

                  {open && (
                    <tr className="figy-table-editor">
                      <td colSpan={6}>
                        <div className="figy-form">
                          {field(
                            "Name",
                            one.label,
                            (label) => change(one.id, { label }),
                            one.model || "optional",
                            "What to call it here"
                          )}
                          {field(
                            "Base URL",
                            one.baseUrl,
                            (baseUrl) => change(one.id, { baseUrl }),
                            "https://api.openai.com/v1",
                            "The part before /chat/completions"
                          )}
                          {field("Model", one.model, (model) => change(one.id, { model }), "gpt-5.6")}
                          {field(
                            "API key",
                            one.apiKey ?? "",
                            (apiKey) => change(one.id, { apiKey }),
                            one.hasKey ? "•••••••• — stored. Type to replace it." : "sk-…",
                            one.hasKey
                              ? "A key is stored for this model."
                              : "Required before this model can be used."
                          )}

                          <div className="figy-field-row">
                            <span className="figy-field-label">Price per million tokens</span>
                            <div className="figy-field-group">
                              {number("input", one.inputPrice, (n) =>
                                change(one.id, { inputPrice: n })
                              )}
                              {number("cached", one.cachedPrice, (n) =>
                                change(one.id, { cachedPrice: n })
                              )}
                              {number("output", one.outputPrice, (n) =>
                                change(one.id, { outputPrice: n })
                              )}
                            </div>
                            <span className="figy-field-hint">
                              What the status bar will claim a turn cost. Nobody is charged
                              from here — and cached input is usually a tenth of input,
                              which is the whole reason the hit rate is worth watching.
                            </span>
                          </div>

                          {/*
                            A claim about the model, not a preference.

                            Off is the safe default: sending a picture
                            to a model that cannot read one comes back
                            as a 400 after the screenshot has been
                            attached and the question typed.
                          */}
                          <button
                            type="button"
                            role="switch"
                            aria-checked={!!one.vision}
                            className={`figy-settings-row ${one.vision ? "on" : ""}`}
                            onClick={() => change(one.id, { vision: !one.vision })}
                          >
                            <span className="figy-settings-icon">
                              {one.vision ? <Check size={12} /> : null}
                            </span>
                            <span className="figy-settings-label">Reads images</span>
                            <span className="figy-settings-value dim">
                              {one.vision
                                ? "screenshots can be attached to a message"
                                : "attaching one will be refused"}
                            </span>
                          </button>

                          <div className="figy-field-row">
                            <span className="figy-field-label">Window and temperature</span>
                            <div className="figy-field-group">
                              {number(
                                "context, tokens",
                                one.contextWindow,
                                (n) => change(one.id, { contextWindow: n }),
                                "200000"
                              )}
                              {number(
                                "temperature",
                                one.temperature,
                                (n) => change(one.id, { temperature: n }),
                                "default"
                              )}
                            </div>
                            <span className="figy-field-hint">
                              Nothing on the wire reports the window, so without it nothing
                              can say how close a conversation is to its limit — or when to
                              compact.
                            </span>
                          </div>
                        </div>
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      )}

      <button type="button" className="figy-add-model" onClick={add}>
        <Plus size={12} />
        Add a model
      </button>
    </>
  );

  const webPanel = (
    <>
      <div className="figy-dialog-note">
        Exa backs <code>search_web</code> and <code>fetch_url</code>. Without a key the
        agent has no web tools at all — which is a configuration rather than a failure,
        and the tools say so if the model reaches for them.
      </div>
      <div className="figy-form">
        {field(
          "Exa API key",
          exa,
          setExa,
          status.hasExaKey ? "•••••••• — stored. Type to replace it." : "optional",
          status.hasExaKey
            ? "search_web and fetch_url are available."
            : "Everything else works without one."
        )}
      </div>
      <div className="figy-dialog-note muted">
        Exa charges per call and reports what each one cost. That lands in the ledger as
        a column of its own, so a search-heavy session does not read as an expensive
        model — see Session → Tokens and spend.
      </div>
    </>
  );

  const behaviourPanel = (
    <>
      <div className="figy-dialog-section first">
        <div className="figy-dialog-section-head">Permission</div>
        {/*
          The mode as three rows rather than a thing you cycle.
          shift+tab stays and is faster once you know it; it is also
          invisible, and this is the one setting where not knowing which
          one you are in is actively dangerous.
        */}
        {MODES.map((one) => (
          <button
            type="button"
            key={one}
            role="menuitemradio"
            aria-checked={one === mode}
            className={`figy-settings-row ${one === mode ? "on" : ""}`}
            onClick={() => onMode(one)}
          >
            <span className="figy-settings-icon">
              {one === mode ? <Check size={12} /> : null}
            </span>
            <span className="figy-settings-label">{MODE_LABEL[one]}</span>
            <span className="figy-settings-value dim">{MODE_NOTE[one]}</span>
          </button>
        ))}
      </div>

      {/*
        The router, with what it trades said on the same screen as the
        switch. Somebody turning this on is making a bet about their
        own tool set, and the window owes them the numbers to make it
        with rather than a word and a toggle.
      */}
      <div className="figy-dialog-section">
        <div className="figy-dialog-section-head">Tool picking</div>
        <button
          type="button"
          role="switch"
          aria-checked={router}
          className={`figy-settings-row ${router ? "on" : ""}`}
          onClick={() => setRouter((on) => !on)}
        >
          <span className="figy-settings-icon">{router ? <Check size={12} /> : null}</span>
          <span className="figy-settings-label">Let Jev choose the tools</span>
          <span className="figy-settings-value dim">
            {router ? (status.hasRouterKey || routerKey ? "on" : "needs a key") : "off"}
          </span>
        </button>

        <div className="figy-dialog-note muted">
          Off, the model is handed every tool and picks for itself — about{" "}
          <strong>3.8k tokens</strong> in the prefix, read from cache at a tenth of the
          price after the first turn. On, typesafe.ai&rsquo;s Jev is asked which tools
          the message needs and only those are sent. That is a round trip and a small
          bill per message, and a prefix rewrite each time the set grows — so it pays
          at a hundred tools and probably not at two dozen. The set only ever grows,
          reading and searching are always offered, and if Jev cannot be reached the
          turn gets everything.
        </div>

        {router && (
          <div className="figy-form">
            {field(
              "typesafe.ai API key",
              routerKey,
              setRouterKey,
              status.hasRouterKey ? "•••••••• — stored. Type to replace it." : "ts-…",
              status.hasRouterKey
                ? "A key is stored."
                : "From console.typesafe.ai/keys. Without one the model picks for itself."
            )}

            {/*
              Its model and its price, for the same reason the chat
              model's are fields: the one certain thing about a price
              in a binary is that it is out of date. Blank means the
              default, which is what shipped as true on the day it
              was written down.
            */}
            <div className="figy-field-row">
              <div className="figy-field-group">
                {field(
                  "Jev model",
                  routerModel,
                  setRouterModel,
                  "jev-latest",
                  undefined
                )}
                {number("$ per Mtok in", routerPrice, setRouterPrice, "0.042")}
              </div>
              <span className="figy-field-hint">
                What the picker charges, so its share lands in the ledger under the turn
                that paid it. Blank uses the published figures.
              </span>
            </div>

            {/*
              The answer to "is it actually running".

              During a turn a router that cannot be reached falls back
              to every tool and says nothing, which is the right
              behaviour and makes "off", "wrong key" and "endpoint
              moved" look identical. This is one call made on purpose,
              with the failure kept — and it has to be a button
              because it costs a request.

              Save first: it tests what is stored, not what is typed.
            */}
            <div className="figy-field-row">
              <button
                type="button"
                className="figy-button"
                disabled={checking}
                onClick={() => {
                  setChecking(true);
                  setCheck(null);
                  void onTest()
                    .then(setCheck)
                    .catch((error: unknown) =>
                      setCheck({
                        ok: false,
                        picked: [],
                        total: 0,
                        costUsd: 0,
                        error: String(error),
                      })
                    )
                    .finally(() => setChecking(false));
                }}
              >
                {checking ? "Asking…" : "Test the picker"}
              </button>

              {check && (
                <span className={`figy-check ${check.ok ? "ok" : "bad"}`}>
                  {check.ok ? (
                    <>
                      Working. For &ldquo;add a timeout, then run the tests&rdquo; it chose{" "}
                      <strong>
                        {check.picked.length} of {check.total}
                      </strong>
                      : {check.picked.join(", ")} · {formatCost(check.costUsd)}
                    </>
                  ) : (
                    <>Not working: {check.error}. Turns are getting every tool.</>
                  )}
                </span>
              )}
              <span className="figy-field-hint">
                One real request, billed to your account. It tests the saved key — save
                first if you have just typed one.
              </span>
            </div>
          </div>
        )}
      </div>

      <div className="figy-dialog-section">
        <div className="figy-dialog-section-head">Budget</div>
        <div className="figy-form">
          <div className="figy-field-row">
            <div className="figy-field-group">
              {number("dollars per conversation", budget, setBudget, "none")}
            </div>
            <span className="figy-field-hint">
              Checked before each request rather than reported after one: the point of a
              ceiling is not to record the overspend but to not make it. An agent looping
              on a broken test spends real money fast.
            </span>
          </div>
        </div>
      </div>
    </>
  );

  const sessionPanel = (
    <>
      <div className="figy-dialog-note">
        Not settings — views of what this window has done. They open behind this dialog,
        where there is room to read them.
      </div>
      {link("What is filling the context", "/context", "this conversation")}
      {link("Tools and what they cost", "/tools", rules ? `${rules} is read too` : "no FIGY.md")}
      {link(
        "Earlier conversations",
        "/resume",
        earlier > 0 ? `${earlier} kept in this folder` : "none yet"
      )}
      {link("Tokens and spend", "/usage", "this session")}
      {link("New conversation", "/clear", "keeps the folder and the model")}
    </>
  );

  return (
    <Dialog
      title="Settings"
      wide
      onClose={onClose}
      footer={
        /*
          The Atlas tab has no part in this one.

          Every other tab feeds the same draft and this button writes all of
          it; Atlas loads and saves itself, because its two keys never enter
          the draft at all. One Save that wrote four tabs and silently
          skipped the fifth would be the worse of the two surprises, so on
          that tab the button is not offered.
        */
        tab === "atlas" ? (
          <span className="figy-field-hint">
            Atlas has its own Save, at the foot of the tab.
          </span>
        ) : (
          <>
            <button type="button" className="figy-button primary" onClick={save}>
              Save
            </button>
            <span className="figy-field-hint">
              {/* Named every time: a secret in a place nobody mentioned is
                  worse than one in a place everybody knows about. */}
              {status.path ? (
                <>
                  Written, in plain text, to <code>{status.path}</code>
                </>
              ) : (
                "↵ saves."
              )}
            </span>
          </>
        )
      }
    >
      <div className="figy-dialog-split">
        <nav className="figy-tabs" role="tablist" aria-label="Settings sections">
          {TABS.map(({ id, label, icon: Icon }) => (
            <button
              type="button"
              key={id}
              role="tab"
              aria-selected={tab === id}
              className={`figy-tab ${tab === id ? "on" : ""}`}
              onClick={() => setTab(id)}
            >
              <Icon size={12} className="figy-tab-icon" />
              <span>{label}</span>
              {id === "models" && models.length > 0 && (
                <span className="figy-tab-count">{models.length}</span>
              )}
            </button>
          ))}
        </nav>

        <div className="figy-dialog-body" role="tabpanel">
          {tab === "models" && modelsPanel}
          {tab === "web" && webPanel}
          {/* Its own component, because it loads and saves itself — see the
              note on AtlasPanel for why it cannot share the one draft. */}
          {tab === "atlas" && <AtlasPanel surface={surface} />}
          {tab === "behaviour" && behaviourPanel}
          {tab === "session" && sessionPanel}
        </div>
      </div>
    </Dialog>
  );
}
