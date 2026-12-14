import { useEffect, useState } from "react";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import { FolderOpen, FolderPlus, X } from "lucide-react";
import { Row, Select, type Choice } from "../FigyCode/FigyFields";
import { ClaudeDialog, KeyHint } from "./ClaudeDialog";
import {
  lastSegment,
  normalizeFolder,
  PermissionMode,
} from "../../services/claude-project";
import { collapseHome } from "../../services/recent-dirs";

/**
 * New project: one folder, and any others Claude may also touch.
 *
 * **There is no name field.** The project is called whatever the primary folder
 * is called, which is nearly always what anyone would have typed — and a name
 * that can drift from its folder is a name that will. Two checkouts of one
 * repository are told apart by the path under the name in the switcher.
 *
 * The ✕ on an additional folder here is not a contradiction of the add-only
 * rule elsewhere: nothing has been granted yet, so this is undoing a click
 * rather than revoking access. Once the project exists, its folder set only
 * grows.
 *
 * **Four rows against one label rail**, built from the same `Row` and `Select`
 * the harness's settings are built from. It had label-above-box fields and its
 * own two native `<select>`s, which paint the operating system's menu in the
 * system's font — the one control in a window that cannot be made to match the
 * rest of it. Model and permissions were also folded away behind a *Model and
 * permissions…* link, which is the right trade when a field costs a labelled
 * block and the wrong one when it costs a row against a rail that is already
 * there: a launch option you cannot see is one nobody sets.
 */

const MODES: Choice<PermissionMode | "">[] = [
  { value: "", label: "Default", hint: "whatever the CLI is set to" },
  { value: "manual", label: "Ask every time", hint: "every edit and command" },
  { value: "acceptEdits", label: "Accept edits", hint: "files yes, commands asked" },
  { value: "plan", label: "Plan first", hint: "a plan before anything runs" },
];

const MODELS: Choice<string>[] = [
  { value: "", label: "Default", hint: "whatever the CLI is set to" },
  { value: "opus", label: "Opus", hint: "the most capable" },
  { value: "sonnet", label: "Sonnet", hint: "the everyday one" },
  { value: "haiku", label: "Haiku", hint: "the quickest" },
];

interface ClaudeSetupProps {
  /** The focused pane's working directory — the folder this usually wants. */
  suggestedRoot?: string;
  onCancel: () => void;
  onCreate: (project: {
    root: string;
    extraDirs: string[];
    model?: string;
    permissionMode?: PermissionMode;
  }) => void;
}

export function ClaudeSetup({ suggestedRoot, onCancel, onCreate }: ClaudeSetupProps) {
  const [root, setRoot] = useState(suggestedRoot ? normalizeFolder(suggestedRoot) : "");
  const [extraDirs, setExtraDirs] = useState<string[]>([]);
  const [model, setModel] = useState("");
  const [permissionMode, setPermissionMode] = useState<PermissionMode | "">("");

  // The pane's cwd moves while the dialog is closed, and a stale suggestion is
  // worse than none — but only until the user has made this field theirs.
  const [touched, setTouched] = useState(false);
  useEffect(() => {
    if (!touched && suggestedRoot) setRoot(normalizeFolder(suggestedRoot));
  }, [suggestedRoot, touched]);

  const browse = async (into: "root" | "extra") => {
    const picked = await openFolderDialog({
      directory: true,
      multiple: false,
      defaultPath: root || undefined,
    });
    if (typeof picked !== "string") return;
    const folder = normalizeFolder(picked);

    if (into === "root") {
      setTouched(true);
      setRoot(folder);
      // A folder that became the primary one has no business also being an
      // extra: it would be a chip granting access that is already granted.
      setExtraDirs((dirs) => dirs.filter((dir) => dir !== folder));
      return;
    }

    setExtraDirs((dirs) =>
      dirs.includes(folder) || folder === normalizeFolder(root) ? dirs : [...dirs, folder]
    );
  };

  const submit = () => {
    const folder = normalizeFolder(root);
    if (!folder) return;
    onCreate({
      root: folder,
      extraDirs,
      model: model || undefined,
      permissionMode: permissionMode || undefined,
    });
  };

  const name = lastSegment(normalizeFolder(root));

  return (
    <ClaudeDialog
      title="New project"
      shape="form"
      onClose={onCancel}
      // ⌘↵ from anywhere in the form, since the folder field is the only thing
      // most people touch.
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) submit();
      }}
      footer={
        <>
          <KeyHint keys={["⌘", "↵"]}>start</KeyHint>
          <div className="flex-1 min-w-[8px]" />
          <button
            className="editor-dialog-btn px-3 py-1.5 rounded-md text-[11px] font-medium shrink-0"
            onClick={onCancel}
          >
            Cancel
          </button>
          <button
            className="editor-dialog-btn primary px-3 py-1.5 rounded-md text-[11px] font-medium shrink-0"
            onClick={submit}
            disabled={!root.trim()}
          >
            Start
          </button>
        </>
      }
    >
      <div className="claude-form figy-form px-3.5 py-3.5">
        <Row
          label="Folder"
          note={
            name
              ? `Claude runs here, and the project is called “${name}”.`
              : "Claude runs here. The project takes this folder’s name."
          }
          hint={
            <>
              The project’s primary folder, and the only one it has to have. It
              is what <strong>claude</strong> is started in, so it is also the
              folder every relative path in the conversation is read against.
            </>
          }
        >
          <span className="figy-field-actions">
            <input
              autoFocus
              value={root}
              onChange={(e) => {
                setTouched(true);
                setRoot(e.target.value);
              }}
              onPaste={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.metaKey && !e.ctrlKey) {
                  e.preventDefault();
                  submit();
                }
              }}
              spellCheck={false}
              placeholder="~/code/my-project"
              aria-label="Project folder"
              className="figy-input"
            />
            <button
              className="editor-dialog-btn flex items-center gap-1.5 px-2.5 py-1.5 rounded-md text-[11px] shrink-0"
              onClick={() => void browse("root")}
            >
              <FolderOpen size={12} />
              Browse
            </button>
          </span>
        </Row>

        <Row
          label="Also reachable"
          note="They can be added later, but not removed — a narrower set is a new project."
          hint={
            <>
              Folders outside the project that Claude may also read and edit,
              passed as <strong>--add-dir</strong>. A shared library beside the
              checkout is the usual one.
            </>
          }
        >
          {extraDirs.map((dir) => (
            <span
              key={dir}
              className="claude-folder-row flex items-center gap-2 px-2 py-1.5 rounded-md"
            >
              <span className="text-[11px] truncate flex-1" title={dir}>
                {collapseHome(dir)}
              </span>
              <button
                className="editor-icon-btn p-0.5 rounded shrink-0"
                onClick={() => setExtraDirs((dirs) => dirs.filter((d) => d !== dir))}
                title="Remove from this new project"
                aria-label={`Remove ${dir}`}
              >
                <X size={11} />
              </button>
            </span>
          ))}
          <button
            className="editor-dialog-btn flex items-center gap-1.5 px-2.5 py-1.5 rounded-md text-[11px] self-start"
            onClick={() => void browse("extra")}
          >
            <FolderPlus size={12} />
            Add folder…
          </button>
        </Row>

        <Row
          label="Model"
          hint={
            <>
              Passed as <strong>--model</strong> at launch, and a property of the
              project rather than of one conversation. Every conversation started
              here uses it; <strong>/model</strong> inside a conversation still
              changes that conversation.
            </>
          }
        >
          <Select
            value={model}
            options={MODELS}
            onChange={setModel}
            ariaLabel="Model"
          />
        </Row>

        <Row
          label="Permissions"
          hint={
            <>
              Passed as <strong>--permission-mode</strong>. It decides what Claude
              may do without asking you first, and the CLI's own{" "}
              <strong>/permissions</strong> is where it is changed afterwards.
            </>
          }
        >
          <Select
            value={permissionMode}
            options={MODES}
            onChange={setPermissionMode}
            ariaLabel="Permission mode"
          />
        </Row>
      </div>
    </ClaudeDialog>
  );
}
