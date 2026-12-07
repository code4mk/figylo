/**
 * Settings, as a dialog over the window.
 *
 * Four pages in two groups, a search box over the rail, and a footer
 * that knows whether anything has changed. The transcript stays
 * visible underneath on purpose: changing a setting is a thing you do
 * *to* a conversation, not instead of it.
 *
 * ## Why it reads the way it does
 *
 * The old version explained itself in paragraphs — a screen of prose
 * per page, most of it about trade-offs nobody was weighing right
 * then. Prose in a settings window is read once and skipped for ever,
 * and it pushes the fields off the bottom. So the rule here is: the
 * screen says *what* a setting is, and an ⓘ beside it says *why*, on
 * hover, for the one time in fifty somebody wants it. Nothing was
 * deleted; it moved into `Hint`.
 *
 * The exception is money. The Atlas estimate and what it has billed
 * stay on screen as text, because they are the consent — a price that
 * only appears on hover is not one somebody agreed to.
 *
 * ## One draft, one Apply
 *
 * Every page but Atlas edits one draft; Apply writes it and stays, OK
 * writes it and closes, Cancel puts it back. The draft is compared
 * against what is stored, so the rail can mark which page holds an
 * unwritten edit and Apply can be dimmed when there is nothing to
 * write. Atlas is the exception and says why at `AtlasPanel`.
 */

import {
  Fragment,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  Check,
  ChevronRight,
  Cpu,
  Database,
  Globe,
  Plus,
  Search,
  ShieldCheck,
  Split,
  Trash2,
  X,
} from "lucide-react";
import { RulesEditor } from "./FigyPermissions";
import { Dialog, Hint } from "./FigyDialog";
import {
  formatCost,
  formatTokens,
  typedNumber,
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

/* ─── The pages ───────────────────────────────────────────────────────────── */

type Tab = "models" | "picker" | "web" | "atlas" | "permissions";

type Group = "Agent" | "Tools";

type Page = {
  id: Tab;
  group: Group;
  label: string;
  icon: typeof Cpu;
  /** One line under the heading. Any longer and it belongs in a Hint. */
  blurb: string;
};

const PAGES: Page[] = [
  {
    id: "models",
    group: "Agent",
    label: "Models",
    icon: Cpu,
    blurb: "Where a turn is sent, what it costs, and what one conversation may spend.",
  },
  {
    id: "picker",
    group: "Tools",
    label: "Tool picker",
    icon: Split,
    blurb: "Let Jev narrow the tool list before the model sees it.",
  },
  {
    id: "web",
    group: "Tools",
    label: "Web search",
    icon: Globe,
    blurb: "The key behind search_web and fetch_url.",
  },
  {
    id: "atlas",
    group: "Tools",
    label: "Atlas",
    icon: Database,
    blurb: "Index this project so the agent can search it by meaning.",
  },
  {
    id: "permissions",
    group: "Agent",
    label: "Permissions",
    icon: ShieldCheck,
    blurb: "Standing rules for every project. A project's own rules win over these.",
  },
];

const GROUPS: Group[] = ["Agent", "Tools"];

/**
 * What search looks through.
 *
 * An index rather than a walk of the rendered page, for the reason
 * every settings search is an index: half of what somebody types is a
 * word the screen does not contain. Nobody searches for "Price per
 * Mtok" — they search for *cost*, or *billing*, or the provider's
 * name. `anchor` matches a `data-setting` attribute below; a stale one
 * is visible, because the result opens the page and nothing flashes.
 */
type Entry = { tab: Tab; label: string; anchor: string; words: string };

const INDEX: Entry[] = [
  {
    tab: "models",
    label: "Models and endpoints",
    anchor: "models.table",
    words:
      "model provider endpoint base url api key secret token openai compatible chat completions anthropic ollama lmstudio vllm groq together local price cost billing per million input output cached context window tokens temperature vision images active default",
  },
  {
    tab: "models",
    label: "Spending cap",
    anchor: "models.budget",
    words: "budget cap limit dollars spend money ceiling cost per conversation runaway loop",
  },
  {
    tab: "models",
    label: "When to summarise",
    anchor: "models.budget",
    words:
      "compact compaction summarise summarize auto automatic threshold percent window full context " +
      "limit shrink trim history older turns forget memory long conversation",
  },
  {
    tab: "picker",
    label: "Jev tool picker",
    anchor: "picker.router",
    words:
      "tool picking picker router jev typesafe prefix tokens narrow tools cache round trip api key model price test",
  },
  {
    tab: "web",
    label: "Exa API key",
    anchor: "web.exa",
    words: "exa api key web search fetch url internet browse online research",
  },
  {
    tab: "atlas",
    label: "Send code to a provider",
    anchor: "atlas.enabled",
    words: "atlas enable switch privacy send code embedding provider third party opt in",
  },
  {
    tab: "atlas",
    label: "Milvus",
    anchor: "atlas.milvus",
    words:
      "milvus zilliz vector database uri host token api key username password collection schema cloud",
  },
  {
    tab: "atlas",
    label: "Embeddings",
    anchor: "atlas.embed",
    words:
      "embedding embeddings base url model api key price per million concurrency requests dimensions width openai text-embedding",
  },
  {
    tab: "atlas",
    label: "This project",
    anchor: "atlas.project",
    words: "index reindex embed store forget project chunks files estimate spend billed progress",
  },
  {
    tab: "permissions",
    label: "Rules for every project",
    anchor: "permissions.rules",
    words:
      "permission permissions rule rules allow deny ask block exclude ignore secret secrets env dotenv credentials key pem certificate private read write edit bash command glob pattern safety guard",
  },
];

/**
 * Which page was open last time, across closes and reopens.
 *
 * Module state rather than component state, doing two jobs. The
 * obvious one every IDE does: somebody who closes this on Atlas is
 * coming back to Atlas. The load-bearing one is that the window
 * remounts this dialog whenever the stored settings change — which is
 * what Apply does — so without somewhere outside the component to keep
 * it, Apply would throw you back to Models every time it worked.
 */
let lastPage: Tab = "models";

/** A new model's id. Stable from the moment the row exists, because
    `active` is a pointer to one and a row keyed by position changes
    identity the first time somebody deletes the one above it. */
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

/* ─── Telling a change from a non-change ──────────────────────────────────── */

/**
 * Empty, absent and off are the same thing here.
 *
 * Every optional field comes back `undefined` from the backend and is
 * `""` after somebody has typed into the box and deleted it again.
 * Counting those as different is how a dialog ends up with Apply lit
 * over a form nobody changed, which teaches people to ignore it.
 */
function same(a: unknown, b: unknown): boolean {
  const flat = (v: unknown) => (v === undefined || v === null || v === "" || v === false ? "" : v);
  return flat(a) === flat(b);
}

const MODEL_FIELDS = [
  "label",
  "baseUrl",
  "model",
  "apiKey",
  "inputPrice",
  "cachedPrice",
  "outputPrice",
  "contextWindow",
  "temperature",
  "vision",
] as const;

function sameModels(a: ProviderModel[], b: ProviderModel[]): boolean {
  if (a.length !== b.length) return false;
  return a.every((one, i) => {
    const other = b[i];
    if (one.id !== other.id) return false;
    return MODEL_FIELDS.every((key) => same(one[key], other[key]));
  });
}

/* ─── Pieces ──────────────────────────────────────────────────────────────── */

/** A line the page states rather than whispers. Used for money and for
    anything that is a prerequisite rather than an explanation. */
function Callout({ children, tone }: { children: ReactNode; tone?: "warn" }) {
  return <div className={`figy-callout ${tone ?? ""}`}>{children}</div>;
}

/**
 * A label in its own column, the control in the next one.
 *
 * Label-above-box reads fine as one field and badly as nine: every
 * label starts at a different left edge, so there is no column for the
 * eye to run down and no way to see which boxes are still empty. The
 * wrapper exists so a note can sit under the box rather than under the
 * label.
 */
function Field({
  label,
  value,
  onChange,
  placeholder,
  hint,
  note,
  anchor,
  flash,
  onSubmit,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder: string;
  /** The explanation, behind an ⓘ. */
  hint?: ReactNode;
  /** The rare line that has to be on screen — an error, mostly. */
  note?: ReactNode;
  anchor?: string;
  flash?: boolean;
  onSubmit?: () => void;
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
 * The thresholds offered, inside the band the backend holds them to.
 *
 * A short list rather than a free number: this is a judgement about
 * when a conversation is nearly full, not a dial, and `agent/session.rs`
 * clamps anything outside 50–95 anyway. 85 is the default and the
 * middle of the useful range — late enough that the cache has paid for
 * itself, early enough that there is room to summarise in.
 */
const COMPACT_CHOICES = [60, 70, 80, 85, 90] as const;

/**
 * The threshold in tokens, for the model that is actually chosen.
 *
 * A percentage is the right thing to store and the wrong thing to
 * read: nobody holds 85% of 400,000 in their head, and the number that
 * decides is the one in tokens.
 *
 * It also says the thing nothing else can. A model with no context
 * window configured **cannot compact at any setting** — nothing on the
 * wire reports a window, so there is no percentage to be 85% of — and
 * that is not the same as having chosen never. Without this line the
 * feature is simply off, with a threshold on screen claiming
 * otherwise.
 */
function compactionNote(percent: number | null, model?: ProviderModel): string {
  if (percent === null) {
    return "The conversation grows until the provider refuses it. /compact summarises it by hand.";
  }
  if (!model) return "Choose a model above to see where this falls.";
  if (!model.contextWindow) {
    return `No context window is set for ${
      model.label.trim() || model.model || "this model"
    }, so nothing can tell how full it is — fill that in above, or this never happens.`;
  }
  const at = Math.round((model.contextWindow * percent) / 100);
  return `${model.label.trim() || model.model} · ${formatTokens(
    model.contextWindow
  )} window → summarises at about ${formatTokens(at)} tokens.`;
}

/**
 * A number field that holds what was typed, not what it parses to.
 *
 * The arithmetic is in `typedNumber`; what needs a component is that
 * the text is state while the field is mounted and the parsed value is
 * pushed up on every keystroke. Stacked, because these only appear
 * inside a group whose own label is the one that matters.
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

/** A switch drawn as the box it is, rather than a tick floating in space. */
function Toggle({
  on,
  label,
  note,
  onClick,
}: {
  on: boolean;
  label: string;
  note?: string;
  onClick: () => void;
}) {
  return (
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
}

/** A section heading, with its explanation behind an ⓘ. */
function SectionHead({ title, hint }: { title: string; hint?: ReactNode }) {
  return (
    <div className="figy-dialog-section-head">
      {title}
      {hint && <Hint>{hint}</Hint>}
    </div>
  );
}

/** Where you are, at the top of where you are. A rail selection is a few
    per cent of tint seen out of the corner of the eye; it is not a
    heading, and a screenshot of this pane used to be unidentifiable. */
function PageHead({ page }: { page: Page }) {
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

/* ─── Figy Atlas ──────────────────────────────────────────────────────────── */

/**
 * Figy Atlas, which is the one page that saves itself.
 *
 * Every other page edits one draft and the dialog's Apply writes all of
 * it. This one departs from that for a reason that is not stylistic:
 * **the two credentials live in the OS keychain and never cross into the
 * window.** They cannot be part of a draft loaded from the backend,
 * because nothing loads them — the window is told whether a key exists,
 * never what it is.
 *
 * So the key boxes start empty and mean *leave what is stored alone*.
 * Typing replaces; clearing a box that says "stored" does nothing.
 *
 * **A Test button writes the form before it asks anything**, because what
 * it tests is what is stored. That used to mean a Test on an unsaved form
 * answered a freshly typed Zilliz URI with *"No Milvus URI is set."* — a
 * sentence that reads as a broken account rather than as an unsaved form.
 */
function AtlasPanel({ surface, flash }: { surface: Surface; flash: string | null }) {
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
  /** Whether the model is being offered the search tool at all. Four
      conditions gate it and every one of them is silent. */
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
    /* Polled rather than pushed, and only while this page is on screen:
       a scan emits no event of its own. The interval dies with the page,
       so it costs nothing when nobody is looking. */
    const timer = window.setInterval(look, 2000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [surface]);

  if (failure) {
    return <Callout tone="warn">Atlas settings could not be read: {failure}</Callout>;
  }
  if (!view) {
    return <div className="figy-dialog-note muted">Reading settings…</div>;
  }

  const patch = (change: Partial<AtlasView>) => setView({ ...view, ...change });

  /** Writes the form and the typed credentials with it. Shared by Save
      and by both Test buttons; the field list comes from `atlasDraft`
      so a setting added later cannot be left out of the one place that
      sends it. */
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

  /** Makes the collection early, which no run requires. It reports where
      Test does, because it answers the same question. */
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

  /** The only button here that spends money. It waits for the run rather
      than firing and forgetting: the sentence above it carried a price,
      so whoever pressed it is owed a way to tell a finished run from one
      that never started. */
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
    hint?: ReactNode,
    note?: ReactNode,
  ) => (
    <Field
      key={label}
      label={label}
      value={value}
      onChange={onChange}
      placeholder={placeholder}
      hint={hint}
      note={note}
      /* Enter saves, as on every other page — this one just saves itself. */
      onSubmit={() => void save()}
    />
  );

  const result = (check: AtlasCheck | null) =>
    check && (
      <div className={`figy-check ${check.ok ? "ok" : "bad"}`}>
        {check.ok ? "✓ " : "✗ "}
        {check.message}
      </div>
    );

  return (
    <>
      <div
        className={`figy-dialog-section first${flash === "atlas.enabled" ? " hit" : ""}`}
        data-setting="atlas.enabled"
      >
        <Toggle
          on={view.enabled}
          label="Send code to an embedding provider"
          note={view.enabled ? "on" : "off — nothing leaves this machine"}
          onClick={() => patch({ enabled: !view.enabled })}
        />
        <div className="figy-dialog-note muted">
          Symbol search works either way and costs nothing. This switch is only the half
          that embeds your code with a provider and stores the vectors in Milvus.
        </div>
      </div>

      <div
        className={`figy-dialog-section${flash === "atlas.milvus" ? " hit" : ""}`}
        data-setting="atlas.milvus"
      >
        <SectionHead
          title="Milvus"
          hint="Self-hosted or Zilliz Cloud — both speak the same API. The collection is made by the button below, or by the first index if it is not there."
        />
        <div className="figy-form">
          {text(
            "URI",
            view.milvusUri,
            (milvusUri) => patch({ milvusUri }),
            "https://in01-….zillizcloud.com:19530",
          )}
          {text(
            "Database",
            view.milvusDatabase,
            (milvusDatabase) => patch({ milvusDatabase }),
            "the server's default",
            // Zilliz refuses `default` with a message naming a database
            // nobody typed, so Test lists what is actually there.
            "Zilliz Cloud needs the cluster's own database here. Test connection names them.",
          )}
          {text(
            "Username",
            view.milvusUsername,
            (milvusUsername) => patch({ milvusUsername }),
            "blank for an API key",
            "Only for a server that authenticates by user. The password goes in the box below.",
          )}
          {text(
            view.milvusUsername.trim() ? "Password" : "Token",
            milvusToken,
            setMilvusToken,
            view.hasMilvusToken ? "•••••••• — stored. Type to replace it." : "optional on a local server",
            "Kept in this machine's keychain, never in a settings file.",
            view.keychainError,
          )}
          {text(
            "Collection",
            view.milvusCollection,
            (milvusCollection) => patch({ milvusCollection }),
            "figy_atlas",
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
                : `Creates ${view.milvusCollection || "the collection"} with ${view.embedDimensions}-wide vectors.`
            }
          >
            {busy === "collection" ? "Creating…" : "Create collection"}
          </button>
        </div>
        {result(milvusCheck)}
      </div>

      <div
        className={`figy-dialog-section${flash === "atlas.embed" ? " hit" : ""}`}
        data-setting="atlas.embed"
      >
        <SectionHead
          title="Embeddings"
          hint="Any OpenAI-compatible embeddings endpoint, including your own. The model is typed rather than chosen from a list, so one released tomorrow works tomorrow."
        />
        <div className="figy-form">
          {text(
            "Base URL",
            view.embedBaseUrl,
            (embedBaseUrl) => patch({ embedBaseUrl }),
            "https://api.openai.com/v1",
          )}
          {text(
            "Model",
            view.embedModel,
            (embedModel) => patch({ embedModel }),
            "text-embedding-3-small",
          )}
          {text(
            "API key",
            embeddingKey,
            setEmbeddingKey,
            view.hasEmbeddingKey ? "•••••••• — stored. Type to replace it." : "required",
            "Kept in this machine's keychain.",
          )}
          {text(
            "Price per Mtok",
            view.embedPricePerMillion === null ? "" : String(view.embedPricePerMillion),
            (raw) =>
              patch({
                embedPricePerMillion: raw.trim() === "" ? null : Number(raw) || null,
              }),
            "0.02",
            // Declared rather than discovered, and the hint says why so
            // nobody files it as a missing feature.
            "No embedding API reports its own price, so this one is yours to set. Without it the estimate below cannot name a figure.",
          )}
          {text(
            "Requests at once",
            String(view.embedConcurrency),
            (raw) => patch({ embedConcurrency: Number(raw) || 0 }),
            "4",
            // Indexing happens while somebody is working. Unbounded, it
            // gets them rate limited during their own session.
            "1 to 16. Higher finishes sooner and is likelier to be rate limited mid-session.",
          )}
        </div>
        <div className="figy-dialog-row">
          <button
            type="button"
            className="figy-button"
            disabled={busy !== null}
            onClick={() => test("embed")}
          >
            {busy === "embed" ? "Asking…" : "Test and read dimensions"}
          </button>
        </div>
        {result(embedCheck)}
        {view.embedDimensions !== null && (
          <div className="figy-dialog-note muted">
            Vectors are {view.embedDimensions} wide, read from the provider. This decides
            the Milvus schema.
          </div>
        )}
      </div>

      <div
        className={`figy-dialog-section${flash === "atlas.project" ? " hit" : ""}`}
        data-setting="atlas.project"
      >
        <SectionHead title="This project" />
        {estimate === undefined ? (
          <div className="figy-dialog-note muted">Counting…</div>
        ) : estimate === null ? (
          <div className="figy-dialog-note muted">No folder is open.</div>
        ) : (
          <>
            <div className="figy-dialog-note">{progress || "Not indexed yet."}</div>

            {/* Four silent conditions gate the search tool, and a model
                that cannot see it greps instead and answers perfectly
                well — so an index somebody has just paid for looks used
                and is not. */}
            {offered && (
              <div className={`figy-dialog-note ${offered.includes("not offered") ? "" : "muted"}`}>
                {offered}
              </div>
            )}

            {estimate.chunks > 0 && (
              /* The whole confirmation, before anything is sent, and the
                 one block here that stays out loud: it names the volume,
                 the money and both destinations. A price behind a hover
                 is not consent. */
              <Callout>
                {formatTokens(estimate.chunks)} chunks over {formatTokens(estimate.files)}{" "}
                files, about {formatTokens(estimate.tokens)} tokens. Embedding sends the
                code to <strong>{estimate.embedder}</strong> ({estimate.model}) and stores
                the vectors in Milvus at <strong>{estimate.milvus}</strong>
                {estimate.dollars === null
                  ? ", for an unknown amount — no price is set."
                  : `, for about ${formatCost(estimate.dollars)}.`}
              </Callout>
            )}

            <div className="figy-dialog-row">
              <button type="button" className="figy-button" onClick={() => void index()}>
                {/* One button, because a Merkle re-index *is* an index —
                    it just finds less to do. */}
                {estimate.chunks > 0 ? "Re-index" : "Index"}
              </button>
              {/* Only when the switch is on. This is the button that sends
                  code to a third party; offering it while the feature is
                  off would make the switch a suggestion. */}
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
                <button type="button" className="figy-button danger" onClick={() => void forget()}>
                  Forget this project
                </button>
              )}
            </div>

            {said && <div className="figy-dialog-note">{said}</div>}

            {spend && spend.requests > 0 && (
              /* What it really cost, beside what it was quoted: the
                 estimate above is a guess from byte counts, and this is
                 what the provider said it billed. A guess that is badly
                 wrong is then visible rather than believed for ever. */
              <div className="figy-dialog-note muted">
                {spend.progress} Billed so far: {formatTokens(spend.tokens)} tokens over{" "}
                {spend.requests} request{spend.requests === 1 ? "" : "s"},{" "}
                {formatCost(spend.costUsd)}.
                {spend.bytesPerToken !== null &&
                  ` Measured at ${spend.bytesPerToken.toFixed(1)} bytes a token, which the estimate above now uses.`}
              </div>
            )}
          </>
        )}
      </div>

      {/* Its own Save, pinned to the foot of the page: the footer's Apply
          writes the draft, and this page is not in the draft. Two buttons
          that look alike and write different things is the surprise worth
          a row to avoid. */}
      <div className="figy-dialog-section">
        <div className="figy-dialog-row">
          <button
            type="button"
            className="figy-button primary"
            disabled={busy !== null}
            onClick={save}
          >
            {busy === "save" ? "Saving…" : "Save Atlas settings"}
          </button>
          <span className="figy-foot-note">
            Atlas keeps its own Save — the footer&rsquo;s Apply does not write this page.
          </span>
        </div>
      </div>
    </>
  );
}

/* ─── The dialog ──────────────────────────────────────────────────────────── */

export function SettingsDialog({
  status,
  onSave,
  onTest,
  onClose,
  surface,
}: {
  /** What the backend says is stored. The only source there is. */
  status: AgentStatus;
  /** Which window's project the Atlas page reports on. */
  surface: Surface;
  onSave: (settings: AgentSettings) => void | Promise<unknown>;
  /** One real call to the tool picker, for the button that asks. */
  onTest: () => Promise<RouterCheck>;
  onClose: () => void;
}) {
  const [tab, setTabState] = useState<Tab>(lastPage);
  const setTab = useCallback((next: Tab) => {
    lastPage = next;
    setTabState(next);
  }, []);

  const [models, setModels] = useState<ProviderModel[]>(status.models);
  const [active, setActive] = useState<string | null>(status.active);
  const [budget, setBudget] = useState<number | undefined>(status.budgetUsd);
  /**
   * Where the line is for summarising on its own, or `null` for off.
   *
   * `null` is a value here rather than the absence of one: the stored
   * settings are read with a default of 85, so leaving the field out
   * of a save is read as "the default" and would switch somebody's
   * choice of off back on.
   */
  const [compact, setCompact] = useState<number | null>(
    status.compactAtPercent ?? null
  );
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
  /** What is typed in the rail's search box. */
  const [query, setQuery] = useState("");
  /** The anchor a search result asked for, until it has been shown. */
  const [flash, setFlash] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  /** Shown for a moment after Apply, so a write that worked looks like one. */
  const [applied, setApplied] = useState(false);
  /** Whether Cancel is waiting to be told that discarding is meant. */
  const [confirming, setConfirming] = useState(false);
  /** Which row is open for editing. With exactly one model, that one:
      there is nothing to choose between, so a collapsed row is a click
      in the way of the only thing anybody opened this to change. */
  const [editing, setEditing] = useState<string | null>(
    status.models.length === 1 ? status.models[0].id : null
  );

  const bodyRef = useRef<HTMLDivElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);

  /* ─── What has changed ───────────────────────────────────────────────────── */

  /**
   * Which pages hold an edit that has not been written yet.
   *
   * A set rather than a boolean, because it does three jobs: the dot
   * beside a page in the rail, the count in the footer, and whether
   * Apply is lit at all. One pass, so those three cannot disagree.
   */
  const dirty = useMemo(() => {
    const pages = new Set<Tab>();
    if (
      !sameModels(models, status.models) ||
      !same(active, status.active) ||
      !same(budget, status.budgetUsd) ||
      !same(compact, status.compactAtPercent ?? null)
    ) {
      pages.add("models");
    }
    if (exa.trim()) pages.add("web");
    if (
      router !== status.router ||
      routerKey.trim() ||
      !same(routerModel, status.routerModel ?? "") ||
      !same(routerPrice, status.routerPrice ?? undefined)
    ) {
      pages.add("picker");
    }
    return pages;
  }, [
    active,
    budget,
    compact,
    exa,
    models,
    router,
    routerKey,
    routerModel,
    routerPrice,
    status.active,
    status.budgetUsd,
    status.compactAtPercent,
    status.models,
    status.router,
    status.routerModel,
    status.routerPrice,
  ]);

  const changed = dirty.size > 0;

  /* ─── Writing and leaving ────────────────────────────────────────────────── */

  const draft = useCallback(
    (): AgentSettings => ({
      models,
      active,
      budgetUsd: budget,
      /* Always sent, never left out. See the state above. */
      compact,
      exaKey: exa.trim() || undefined,
      router,
      routerKey: routerKey.trim() || undefined,
      routerModel: routerModel.trim() || undefined,
      routerPrice,
    }),
    [active, budget, compact, exa, models, router, routerKey, routerModel, routerPrice]
  );

  const write = useCallback(async () => {
    setSaving(true);
    try {
      await Promise.resolve(onSave(draft()));
    } finally {
      setSaving(false);
    }
  }, [draft, onSave]);

  const apply = useCallback(async () => {
    await write();
    setApplied(true);
  }, [write]);

  const ok = useCallback(async () => {
    if (changed) await write();
    onClose();
  }, [changed, onClose, write]);

  /** Back to what is stored, without leaving. */
  const reset = useCallback(() => {
    setModels(status.models);
    setActive(status.active);
    setBudget(status.budgetUsd);
    setCompact(status.compactAtPercent ?? null);
    setExa("");
    setRouter(status.router);
    setRouterKey("");
    setRouterModel(status.routerModel ?? "");
    setRouterPrice(status.routerPrice ?? undefined);
    setConfirming(false);
  }, [status]);

  /** Cancel, or the backdrop, or Escape: one door, one guard. */
  const leave = useCallback(() => {
    if (changed) setConfirming(true);
    else onClose();
  }, [changed, onClose]);

  /* ─── Keyboard ───────────────────────────────────────────────────────────── */

  /**
   * Caught on the way down, because the window is listening too.
   *
   * `FigyCodeModal` closes whatever dialog is open on Escape, from a
   * listener on the document. That is right for a viewer and wrong for
   * a form with unsaved changes in it, and the capture phase is the
   * only way to get in front of it.
   */
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (confirming) {
          e.stopPropagation();
          e.preventDefault();
          setConfirming(false);
          return;
        }
        if (query) {
          e.stopPropagation();
          e.preventDefault();
          setQuery("");
          return;
        }
        if (changed) {
          e.stopPropagation();
          e.preventDefault();
          setConfirming(true);
        }
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
        e.stopPropagation();
        e.preventDefault();
        void ok();
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.stopPropagation();
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [changed, confirming, ok, query]);

  /** "Applied" is a moment, not a state. */
  useEffect(() => {
    if (!applied) return;
    const timer = window.setTimeout(() => setApplied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [applied]);

  /** Take the page to the setting a search result named — as an effect,
      because the element is on a page the click has only just opened. */
  useEffect(() => {
    if (!flash) return;
    const found = bodyRef.current?.querySelector(`[data-setting="${flash}"]`);
    found?.scrollIntoView({ block: "center", behavior: "smooth" });
    const timer = window.setTimeout(() => setFlash(null), 1800);
    return () => window.clearTimeout(timer);
  }, [flash, tab]);

  /* ─── The model list ─────────────────────────────────────────────────────── */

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

  /* ─── Search ─────────────────────────────────────────────────────────────── */

  /** Every page, with whichever of its settings match. A page whose own
      name matches is kept whole: somebody who types "atlas" wants the
      page, not a list of the four things on it. */
  const rail = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return PAGES.map((page) => {
      if (!needle) return { page, hits: [] as Entry[], shown: true };
      const byName = `${page.group} ${page.label} ${page.blurb}`.toLowerCase().includes(needle);
      const hits = INDEX.filter(
        (entry) =>
          entry.tab === page.id &&
          `${entry.label} ${entry.words}`.toLowerCase().includes(needle)
      );
      return { page, hits: byName ? [] : hits, shown: byName || hits.length > 0 };
    }).filter((row) => row.shown);
  }, [query]);

  const goTo = (entry: Entry) => {
    setTab(entry.tab);
    setFlash(entry.anchor);
  };

  const page = PAGES.find((one) => one.id === tab) ?? PAGES[0];

  /* ─── Small helpers ──────────────────────────────────────────────────────── */

  const field = (
    label: string,
    value: string,
    onChange: (value: string) => void,
    placeholder: string,
    hint?: ReactNode
  ) => (
    <Field
      key={label}
      label={label}
      value={value}
      onChange={onChange}
      placeholder={placeholder}
      hint={hint}
      onSubmit={() => void ok()}
    />
  );

  const number = (
    label: string,
    value: number | undefined,
    set: (n: number | undefined) => void,
    placeholder = "0"
  ) => (
    <NumberField key={label} label={label} value={value} placeholder={placeholder} onChange={set} />
  );

  /* ─── Panels ─────────────────────────────────────────────────────────────── */

  const modelsPanel = (
    <>
      <div
        className={`figy-dialog-section first${flash === "models.table" ? " hit" : ""}`}
        data-setting="models.table"
      >
        {/*
          The one thing somebody has to know before they fill anything
          in, said once and in plain words.

          "Anything that speaks the OpenAI chat API" was the old line and
          it is the right fact in the wrong shape: it reads as a boast
          about this window rather than as the answer to *will my
          provider work here*. Most endpoints worth adding — Ollama,
          vLLM, Groq, LM Studio, OpenRouter — advertise themselves as
          OpenAI-compatible in those words, so those are the words.
        */}
        <Callout>
          Works with any <strong>OpenAI API–compatible</strong> chat or text completion
          endpoint — OpenAI, Ollama, vLLM, LM Studio, Groq, OpenRouter and the rest. A
          base URL, a model name and a key is the whole of it.
        </Callout>

        {models.length === 0 ? (
          <div className="figy-empty">No models yet.</div>
        ) : (
          /* A table, because these are rows of the same few facts and a
             column is how you compare them: the thing somebody does here
             with two models is decide which to use, and that is price
             and window side by side. */
          <table className="figy-table">
            {/* Fixed widths. `table-layout: auto` sizes to content, so
                the longest base URL anybody pastes would decide how wide
                the dialog is. */}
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
                      {/* The dot is the choice and the name is the editor,
                          kept apart: picking which model answers is done
                          far more often than editing one. */}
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
                          <ChevronRight
                            size={11}
                            className={`figy-table-caret ${open ? "on" : ""}`}
                          />
                          <span className="truncate">
                            {one.label.trim() || one.model || "Untitled model"}
                          </span>
                        </button>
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
                        {/* On the row rather than inside the editor: a
                            model with no key is the commonest reason a
                            window will not send. */}
                        <span className={`figy-pip ${one.hasKey || one.apiKey ? "ok" : "bad"}`}>
                          {one.hasKey || one.apiKey ? "stored" : "missing"}
                        </span>
                      </td>

                      <td className="act">
                        <button
                          type="button"
                          className="figy-iconbtn danger"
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
                              "What to call it here. Blank uses the model name."
                            )}
                            {field(
                              "Base URL",
                              one.baseUrl,
                              (baseUrl) => change(one.id, { baseUrl }),
                              "https://api.openai.com/v1",
                              "The part before /chat/completions."
                            )}
                            {field(
                              "Model",
                              one.model,
                              (model) => change(one.id, { model }),
                              "gpt-5.6"
                            )}
                            {field(
                              "API key",
                              one.apiKey ?? "",
                              (apiKey) => change(one.id, { apiKey }),
                              one.hasKey ? "•••••••• — stored. Type to replace it." : "sk-…",
                              one.hasKey
                                ? "A key is stored. Typing replaces it."
                                : "Required before this model can be used."
                            )}

                            <div className="figy-field-row">
                              <span className="figy-field-label">
                                <span className="truncate">Price per Mtok</span>
                                <Hint>
                                  Dollars per million tokens, used only for what the status
                                  bar claims a turn cost — nobody is charged from here.
                                  Cached input is usually a tenth of input, which is why the
                                  hit rate is worth watching.
                                </Hint>
                              </span>
                              <span className="figy-field-main">
                                <span className="figy-field-group">
                                  {number("input", one.inputPrice, (n) =>
                                    change(one.id, { inputPrice: n })
                                  )}
                                  {number("cached", one.cachedPrice, (n) =>
                                    change(one.id, { cachedPrice: n })
                                  )}
                                  {number("output", one.outputPrice, (n) =>
                                    change(one.id, { outputPrice: n })
                                  )}
                                </span>
                              </span>
                            </div>

                            <div className="figy-field-row">
                              <span className="figy-field-label">
                                <span className="truncate">Window, temp.</span>
                                <Hint>
                                  Nothing on the wire reports the context window, so without
                                  it nothing can say how close a conversation is to its
                                  limit — or when to compact.
                                </Hint>
                              </span>
                              <span className="figy-field-main">
                                <span className="figy-field-group">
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
                                </span>
                              </span>
                            </div>

                            {/* A claim about the model, not a preference.
                                Off is the safe default: sending a picture
                                to a model that cannot read one comes back
                                as a 400 after the screenshot has been
                                attached and the question typed. */}
                            <div className="figy-field-row">
                              <span className="figy-field-label">
                                <span className="truncate">Images</span>
                              </span>
                              <span className="figy-field-main">
                                <Toggle
                                  on={!!one.vision}
                                  label="Reads images"
                                  note={one.vision ? "attachable" : "will be refused"}
                                  onClick={() => change(one.id, { vision: !one.vision })}
                                />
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
      </div>

      <div
        className={`figy-dialog-section${flash === "models.budget" ? " hit" : ""}`}
        data-setting="models.budget"
      >
        <SectionHead title="Limits" />
        <div className="figy-form">
          <div className="figy-field-row">
            <span className="figy-field-label">
              <span className="truncate">Cap per conversation</span>
              <Hint>
                Checked before each request rather than reported after one: the point of a
                ceiling is not to record the overspend but to not make it. An agent
                looping on a broken test spends real money fast. Blank means none.
              </Hint>
            </span>
            <span className="figy-field-main">
              <span className="figy-field-group">
                {number("dollars", budget, setBudget, "none")}
              </span>
            </span>
          </div>

          <div className="figy-field-row">
            <span className="figy-field-label">
              <span className="truncate">Summarise at</span>
              <Hint>
                Late and once, rather than trimming as it goes: every compaction rewrites
                the whole prefix, so one at 85% beats three at 50%. A share of the window
                rather than a number of tokens, because the model can be changed from the
                list above and 400k against a 200k model is a line that is never reached.
              </Hint>
            </span>
            <span className="figy-field-main">
              <span className="figy-field-group">
                <select
                  className="figy-select"
                  value={compact === null ? "off" : String(compact)}
                  onChange={(e) =>
                    setCompact(e.target.value === "off" ? null : Number(e.target.value))
                  }
                  aria-label="When to summarise the conversation"
                >
                  <option value="off">never — let it fill up</option>
                  {COMPACT_CHOICES.map((percent) => (
                    <option key={percent} value={percent}>
                      {percent}% of the window
                    </option>
                  ))}
                </select>
              </span>
              {/*
                The arithmetic for the model that is actually chosen.
                A percentage is the right thing to store and the wrong
                thing to read: nobody holds 85% of 400,000 in their
                head, and the figure that matters is the one in tokens.
              */}
              <span className="figy-field-hint">
                {compactionNote(compact, models.find((one) => one.id === active))}
              </span>
            </span>
          </div>
        </div>
      </div>
    </>
  );

  const pickerPanel = (
    <div
      className={`figy-dialog-section first${flash === "picker.router" ? " hit" : ""}`}
      data-setting="picker.router"
    >
      <Toggle
        on={router}
        label="Let Jev choose the tools"
        note={router ? (status.hasRouterKey || routerKey ? "on" : "needs a key") : "off"}
        onClick={() => setRouter((on) => !on)}
      />

      <div className="figy-dialog-note muted">
        Off, the model is handed every tool and picks for itself — about{" "}
        <strong>3.8k tokens</strong> of prefix, cached after the first turn.{" "}
        <Hint>
          On, typesafe.ai&rsquo;s Jev is asked which tools each message needs and only
          those are sent. That is a round trip and a small bill per message, plus a prefix
          rewrite each time the set grows — so it pays at a hundred tools and probably not
          at two dozen. The set only ever grows, reading and searching are always offered,
          and if Jev cannot be reached the turn gets everything.
        </Hint>
      </div>

      {router && (
        <div className="figy-form">
          {field(
            "typesafe.ai key",
            routerKey,
            setRouterKey,
            status.hasRouterKey ? "•••••••• — stored. Type to replace it." : "ts-…",
            status.hasRouterKey
              ? "A key is stored. Typing replaces it."
              : "From console.typesafe.ai/keys. Without one the model picks for itself."
          )}

          <div className="figy-field-row">
            <span className="figy-field-label">
              <span className="truncate">Picker and price</span>
              <Hint>
                What the picker charges, so its share lands in the ledger under the turn
                that paid it. Blank uses the published figures — which is the one thing
                about a price in a binary that is certainly out of date.
              </Hint>
            </span>
            <span className="figy-field-main">
              <span className="figy-field-group">
                <label className="figy-field narrow">
                  <span className="figy-field-label">model</span>
                  <input
                    className="figy-input"
                    value={routerModel}
                    placeholder="jev-latest"
                    spellCheck={false}
                    onChange={(e) => setRouterModel(e.target.value)}
                    onPaste={(e) => e.stopPropagation()}
                  />
                </label>
                {number("$ per Mtok in", routerPrice, setRouterPrice, "0.042")}
              </span>
            </span>
          </div>

          {/* The answer to "is it actually running". During a turn a
              router that cannot be reached falls back to every tool and
              says nothing, which is right and makes "off", "wrong key"
              and "endpoint moved" look identical. One call made on
              purpose, with the failure kept. */}
          <div className="figy-field-row">
            <span className="figy-field-label">
              <span className="truncate">Check</span>
              <Hint>
                One real request, billed to your account. It tests the saved key — Apply
                first if you have just typed one.
              </Hint>
            </span>
            <span className="figy-field-main">
              <span className="figy-field-actions">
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
              </span>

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
            </span>
          </div>
        </div>
      )}
    </div>
  );

  const webPanel = (
    <div
      className={`figy-dialog-section first${flash === "web.exa" ? " hit" : ""}`}
      data-setting="web.exa"
    >
      <div className="figy-form">
        {field(
          "Exa API key",
          exa,
          setExa,
          status.hasExaKey ? "•••••••• — stored. Type to replace it." : "optional",
          <>
            Exa backs <code>search_web</code> and <code>fetch_url</code>. Without a key the
            agent has no web tools at all — a configuration rather than a failure, and the
            tools say so if the model reaches for them. Exa charges per call and reports
            what each one cost, which lands in the ledger as a column of its own.
          </>
        )}
      </div>
      <div className="figy-dialog-note muted">
        {status.hasExaKey
          ? "search_web and fetch_url are available."
          : "Everything else works without one."}
      </div>
    </div>
  );

  /* ─── The footer ─────────────────────────────────────────────────────────── */

  const note = () => {
    if (applied) return <span className="figy-foot-note ok">Applied.</span>;
    if (changed) {
      return (
        <span className="figy-foot-note warn">
          {dirty.size === 1 ? "1 page" : `${dirty.size} pages`} changed and not applied
        </span>
      );
    }
    return (
      <span className="figy-foot-note">
        {status.path ? (
          <>
            Written, in plain text, to <code>{status.path}</code>
          </>
        ) : (
          "Nothing to apply."
        )}
      </span>
    );
  };

  const footer = confirming ? (
    <div className="figy-discard">
      <span className="figy-discard-ask">
        Close without applying? The {dirty.size === 1 ? "page" : `${dirty.size} pages`} you
        changed will go back to what is stored.
      </span>
      <button type="button" className="figy-button" onClick={() => setConfirming(false)}>
        Keep editing
      </button>
      <button type="button" className="figy-button danger" onClick={onClose}>
        Discard
      </button>
    </div>
  ) : (
    <>
      <button
        type="button"
        className="figy-button ghost"
        disabled={!changed || saving}
        onClick={reset}
        title="Put every page back to what is stored"
      >
        Reset
      </button>
      {note()}
      <div className="figy-foot-actions">
        <button type="button" className="figy-button" onClick={leave}>
          Cancel
        </button>
        <button
          type="button"
          className="figy-button"
          disabled={!changed || saving}
          onClick={() => void apply()}
        >
          {saving ? "Saving…" : "Apply"}
        </button>
        <button
          type="button"
          className="figy-button primary"
          disabled={saving}
          onClick={() => void ok()}
          title="Apply and close  ⌘↵"
        >
          OK
        </button>
      </div>
    </>
  );

  /* ─── The whole thing ────────────────────────────────────────────────────── */

  return (
    /*
      Named for the thing it configures, which is not the app.

      Figylo's own Settings — the theme, the font, the shell — is a
      different window off the native menu, and both were called
      "Settings". Two dialogs with one name in one app is a question
      somebody has to answer every time they go looking for one of
      them. This is the harness: the models, the keys, the tools and
      what a conversation may spend.
    */
    <Dialog title="Harness Settings" size="wide" onClose={leave} footer={footer}>
      <div className="figy-dialog-split">
        <nav className="figy-tabs" aria-label="Harness settings sections">
          <div className="figy-tab-search">
            <Search size={12} className="figy-tab-search-icon" />
            <input
              ref={searchRef}
              className="figy-tab-search-input"
              value={query}
              placeholder="Search settings"
              spellCheck={false}
              aria-label="Search settings"
              onChange={(e) => setQuery(e.target.value)}
              onPaste={(e) => e.stopPropagation()}
            />
            {query && (
              <button
                type="button"
                className="figy-tab-search-clear"
                onClick={() => {
                  setQuery("");
                  searchRef.current?.focus();
                }}
                aria-label="Clear the search"
              >
                <X size={11} />
              </button>
            )}
          </div>

          <div className="figy-tab-list" role="tablist" aria-label="Harness settings pages">
            {GROUPS.map((group) => {
              const rows = rail.filter((row) => row.page.group === group);
              if (rows.length === 0) return null;
              return (
                <div className="figy-nav-group" key={group}>
                  <div className="figy-nav-group-head">{group}</div>
                  {rows.map(({ page: one, hits }) => (
                    <Fragment key={one.id}>
                      <button
                        type="button"
                        role="tab"
                        aria-selected={tab === one.id}
                        className={`figy-tab ${tab === one.id ? "on" : ""}`}
                        onClick={() => setTab(one.id)}
                      >
                        <one.icon size={12} className="figy-tab-icon" />
                        <span className="truncate">{one.label}</span>
                        {dirty.has(one.id) && (
                          <span className="figy-tab-dot" title="Changed, not applied" />
                        )}
                        {one.id === "models" && models.length > 0 && (
                          <span className="figy-tab-count">{models.length}</span>
                        )}
                      </button>
                      {hits.map((entry) => (
                        <button
                          type="button"
                          key={entry.anchor}
                          className="figy-nav-hit"
                          onClick={() => goTo(entry)}
                        >
                          {entry.label}
                        </button>
                      ))}
                    </Fragment>
                  ))}
                </div>
              );
            })}

            {rail.length === 0 && (
              <div className="figy-nav-empty">
                Nothing matches &ldquo;{query.trim()}&rdquo;.
              </div>
            )}
          </div>
        </nav>

        <div className="figy-dialog-body" role="tabpanel" ref={bodyRef}>
          <PageHead page={page} />
          {tab === "models" && modelsPanel}
          {tab === "picker" && pickerPanel}
          {tab === "web" && webPanel}
          {/* Its own component, because it loads and saves itself. */}
          {tab === "atlas" && <AtlasPanel surface={surface} flash={flash} />}
          {/* Its own component too, and the same one `/permissions` draws:
              a global rule and a project rule differ by a boolean. */}
          {tab === "permissions" && (
            <RulesEditor
              scope={{ global: true, surface }}
              anchor="permissions.rules"
              where="Applied in every project, unless that project has a rule of its own about the same thing — a project's list wins, so one repository can be looser than this and not only stricter."
            />
          )}
        </div>
      </div>
    </Dialog>
  );
}
