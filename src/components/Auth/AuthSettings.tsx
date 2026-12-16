/**
 * Figy Auth's own settings, in Figy Auth's own window.
 *
 * An overlay inside the service rather than a page in the app's Settings
 * dialog, for the reasons the editor's settings are: that dialog is Headless
 * UI's and makes `#root` inert while it is open, which would freeze the window
 * behind it — and everything here is judged against the codes on screen, which
 * have to stay on screen. Built from the same `FigyFields` kit, so a row here
 * is the same row as a row in the harness's settings.
 *
 * Every control applies immediately. There is nothing to batch and no Apply
 * button to pretend otherwise.
 *
 * # What is not here
 *
 * No lock screen, no master passphrase, no idle timeout. Those were taken off
 * the table by the decision in §3 of the plan, and the Vault page says so in
 * as many words rather than leaving a gap somebody has to infer. A settings
 * screen that quietly omits the protection people expect is a settings screen
 * that implies it exists.
 */

import { useEffect, useRef, useState } from "react";
import {
  Activity,
  Clock,
  Database,
  Download,
  Eye,
  FolderOpen,
  Loader2,
  ShieldAlert,
  X,
} from "lucide-react";
import {
  Callout,
  NumberField,
  PageHead,
  Row,
  SectionHead,
  SettingsRail,
  Toggle,
  type SettingsEntry,
  type SettingsPage,
} from "../FigyCode/FigyFields";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import * as vault from "../../services/auth/client";
import { useAuthStore } from "../../stores/authStore";
import { MAX_SECONDS } from "../../services/auth/preferences";
import { lastUsed } from "../../services/auth/format";
import type { AuthDrift } from "../../types/auth";

type Tab = "codes" | "vault" | "activity";

const PAGES: SettingsPage<Tab>[] = [
  {
    id: "codes",
    group: "Figy Auth",
    label: "Codes",
    icon: Eye,
    blurb: "What is on screen, and for how long.",
  },
  {
    id: "vault",
    group: "Figy Auth",
    label: "Vault",
    icon: Database,
    blurb: "Where the accounts are kept, and what that means.",
  },
  {
    id: "activity",
    group: "Figy Auth",
    label: "Activity",
    icon: Activity,
    blurb: "What this vault has done lately, and whether its clock is right.",
  },
];

const INDEX: SettingsEntry<Tab>[] = [
  {
    tab: "codes",
    label: "Show codes without asking",
    anchor: "codes.reveal",
    words: "reveal show hide cover codes default visible shoulder privacy",
  },
  {
    tab: "codes",
    label: "Hide a revealed code after",
    anchor: "codes.timeout",
    words: "reveal timeout hide auto seconds privacy screen",
  },
  {
    tab: "codes",
    label: "Clear the clipboard after",
    anchor: "codes.clipboard",
    words: "clipboard clear copy paste seconds history manager",
  },
  {
    tab: "vault",
    label: "Where the database is",
    anchor: "vault.path",
    words: "database file path folder sqlite backup location disk",
  },
  {
    tab: "vault",
    label: "Back up or export",
    anchor: "vault.backup",
    words: "backup export import restore copy save archive otpauth qr migrate",
  },
  {
    tab: "vault",
    label: "How the secrets are stored",
    anchor: "vault.plain",
    words: "encryption plain text password passphrase lock keychain security",
  },
  {
    tab: "activity",
    label: "Check this computer's clock",
    anchor: "activity.clock",
    words: "clock time drift ntp wrong codes rejected network internet",
  },
  {
    tab: "activity",
    label: "Recent activity",
    anchor: "activity.log",
    words: "log events history audit copied revealed deleted imported",
  },
];

/** What each event kind is called on screen. */
const KINDS: Record<string, string> = {
  add: "Added",
  update: "Changed",
  move: "Moved",
  delete: "Deleted",
  restore: "Restored",
  copy: "Code copied",
  reveal: "Secret shown",
  reveal_qr: "QR shown",
  advance: "Counter advanced",
  resync: "Counter resynced",
  import: "Imported",
  export_plain: "Exported in the clear",
  collection_create: "Collection added",
  collection_delete: "Collection deleted",
};

export function AuthSettings({
  onTransfer,
  onClose,
}: {
  /** Opens the import/export dialog, which is where that work actually is. */
  onTransfer: () => void;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<Tab>("codes");
  const [query, setQuery] = useState("");
  const [flash, setFlash] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null!);
  const bodyRef = useRef<HTMLDivElement>(null);

  const prefs = useAuthStore((s) => s.preferences);
  const change = useAuthStore((s) => s.set);
  const events = useAuthStore((s) => s.events);
  const eventDays = useAuthStore((s) => s.eventDays);
  const loadEvents = useAuthStore((s) => s.loadEvents);

  const [path, setPath] = useState("");
  const [backedUp, setBackedUp] = useState<number | null>(null);
  const [drift, setDrift] = useState<AuthDrift | null>(null);
  const [driftError, setDriftError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);

  useEffect(() => {
    vault.databasePath().then(setPath).catch(() => {});
    vault.backedUpAt().then(setBackedUp).catch(() => {});
  }, []);

  useEffect(() => {
    if (tab === "activity") void loadEvents();
  }, [tab, loadEvents]);

  /* Take the page to the setting a search result named — as an effect,
     because the element is on a page the click has only just opened. */
  useEffect(() => {
    if (!flash) return;
    bodyRef.current
      ?.querySelector(`[data-setting="${flash}"]`)
      ?.scrollIntoView({ block: "center", behavior: "smooth" });
    const timer = window.setTimeout(() => setFlash(null), 1800);
    return () => window.clearTimeout(timer);
  }, [flash, tab]);

  const section = (anchor: string, first?: boolean) => ({
    className: `figy-dialog-section${first ? " first" : ""}${
      flash === anchor ? " hit" : ""
    }`,
    "data-setting": anchor,
  });

  const page = PAGES.find((one) => one.id === tab) ?? PAGES[0];

  const codesPanel = (
    <>
      <div {...section("codes.reveal", true)}>
        <SectionHead title="On screen" />
        <div className="figy-form">
          <Toggle
            on={prefs.alwaysReveal}
            label="Show codes without asking"
            note="Off, a card shows dots until you click it. On, every code in the list is readable by anyone who can see the screen."
            onClick={() => change({ alwaysReveal: !prefs.alwaysReveal })}
          />
          <Row
            label="Hide a revealed code after"
            hint="Counted from the moment it was revealed, per card. Zero keeps it on screen until you cover it or change collection."
            note={prefs.revealSeconds === 0 ? "Revealed codes stay until hidden." : undefined}
          >
            <span className="figy-field-group">
              <NumberField
                label=""
                value={prefs.revealSeconds}
                placeholder="10"
                onChange={(value) => change({ revealSeconds: value ?? 0 })}
              />
              <span className="figy-field-hint">seconds, up to {MAX_SECONDS}</span>
            </span>
          </Row>
        </div>
      </div>

      <div {...section("codes.clipboard")}>
        <SectionHead title="Clipboard" />
        <div className="figy-form">
          <Row
            label="Clear the clipboard after"
            hint="Only if the clipboard still holds the code that was copied. Something else copied since is left alone."
            note={
              prefs.clipboardSeconds === 0
                ? "Copied codes are left in the clipboard."
                : undefined
            }
          >
            <span className="figy-field-group">
              <NumberField
                label=""
                value={prefs.clipboardSeconds}
                placeholder="20"
                onChange={(value) => change({ clipboardSeconds: value ?? 0 })}
              />
              <span className="figy-field-hint">seconds, up to {MAX_SECONDS}</span>
            </span>
          </Row>
          {/*
            Said plainly, because the feature reads as more protection than it
            is. Clearing the clipboard defeats a later paste; it does nothing
            about a manager that recorded the copy as it happened.
          */}
          <Callout>
            This clears the clipboard. It cannot take a code back out of a
            clipboard manager that recorded it when it was copied — if one is
            running, every code you copy is in its history.
          </Callout>
        </div>
      </div>
    </>
  );

  const vaultPanel = (
    <>
      <div {...section("vault.plain", true)}>
        <SectionHead title="How the secrets are stored" />
        <div className="figy-form">
          {/*
            The §3 decision, stated to the person it concerns. A settings
            screen that leaves this out is a settings screen that implies a
            lock exists somewhere further down.
          */}
          <Callout tone="warn">
            The secrets behind these codes are kept as ordinary text in a
            database on this computer. There is no master passphrase and no
            lock screen — anything that can read that file can generate every
            code in this vault. The file is readable only by your account, and
            nothing here is ever sent anywhere, but a copy of it is a copy of
            your second factors. Keep anything protecting money, production or
            an email account on a phone instead.
          </Callout>
        </div>
      </div>

      <div {...section("vault.backup")}>
        <SectionHead title="Backing up" />
        <div className="figy-form">
          <Row
            label="Back up, import or restore"
            hint="An encrypted backup takes a passphrase and holds every collection. Importing reads an export from another authenticator. Both are in one dialog, because people arrive wanting one and leave wanting the other."
            note={
              backedUp === null
                ? "This vault has never been backed up."
                : `Last backed up ${lastUsed(backedUp, Date.now())}.`
            }
          >
            <button
              className="figy-button ghost"
              onClick={() => {
                onClose();
                onTransfer();
              }}
            >
              <Download size={12} /> Open
            </button>
          </Row>
        </div>
      </div>

      <div {...section("vault.path")}>
        <SectionHead title="The database" />
        <div className="figy-form">
          <Row label="Where it is" hint="Also where its -wal and -shm files live. Copy all three or none.">
            <span className="figy-field-group">
              <code className="auth-path">{path || "…"}</code>
              <button
                className="figy-button ghost"
                disabled={!path}
                /* The folder, not the file: opening `figyauth.db` itself
                   would hand it to whatever the system thinks opens a `.db`,
                   which on a developer's machine is a database browser
                   showing every secret in it. */
                onClick={() => void openExternal(folderOf(path)).catch(() => {})}
                title="Show the folder it is in"
              >
                <FolderOpen size={12} /> Show
              </button>
            </span>
          </Row>
        </div>
      </div>
    </>
  );

  const activityPanel = (
    <>
      <div {...section("activity.clock", true)}>
        <SectionHead title="This computer's clock" />
        <div className="figy-form">
          {/*
            The one thing in Figy Auth that touches the network, and the
            reason it is a button rather than a check on startup: a vault that
            calls out on its own tells a network when somebody is looking at
            their second factors, and generating codes locally is the whole
            point.
          */}
          <Toggle
            on={prefs.driftAllowed}
            label="Allow the clock check to use the internet"
            note="Off by default. Nothing in Figy Auth contacts anything until this is on and the button below is pressed."
            onClick={() => change({ driftAllowed: !prefs.driftAllowed })}
          />
          <Row
            label="Check the clock"
            hint="Codes are worked out from the time. A clock more than a few seconds out produces codes the other end will refuse, and the error it gives back never says so."
            note={
              driftError ??
              (drift
                ? describeDrift(drift)
                : "Compares this computer's clock to a web server's. Nothing about your accounts is sent.")
            }
          >
            <button
              className="figy-button ghost"
              disabled={!prefs.driftAllowed || checking}
              onClick={async () => {
                setChecking(true);
                setDriftError(null);
                try {
                  setDrift(await vault.drift());
                } catch (failure) {
                  setDrift(null);
                  setDriftError(vault.message(failure));
                } finally {
                  setChecking(false);
                }
              }}
            >
              {checking ? <Loader2 size={12} className="animate-spin" /> : <Clock size={12} />}
              {checking ? "Checking" : "Check now"}
            </button>
          </Row>
        </div>
      </div>

      <div {...section("activity.log")}>
        <SectionHead
          title="Recent activity"
          hint="Kept on this computer and nowhere else, pruned to the last 90 days. No code and no secret is ever written to it — only that one was shown."
        />
        <div className="figy-form">
          {events.length === 0 ? (
            <p className="figy-field-hint">Nothing yet.</p>
          ) : (
            <ul className="auth-log">
              {events.map((event) => (
                <li key={event.id} className="auth-log-row">
                  <span className="auth-log-kind">{KINDS[event.kind] ?? event.kind}</span>
                  <span className="auth-log-name">{event.name || event.detail}</span>
                  <span className="auth-log-when">{lastUsed(event.at, Date.now())}</span>
                </li>
              ))}
            </ul>
          )}
          <p className="figy-field-hint">
            {eventDays > 0
              ? `Showing the most recent ${events.length} of about ${eventDays} day${
                  eventDays === 1 ? "" : "s"
                } kept.`
              : "Pruned to 90 days every time the vault opens."}
          </p>
        </div>
      </div>
    </>
  );

  return (
    <div
      className="auth-dialog-scrim"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-label="Figy Auth settings"
        tabIndex={-1}
        className="figy-dialog wide"
        onMouseDown={(e) => e.stopPropagation()}
        onKeyUp={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          // Nothing in here is one of the window's chords, and a keystroke
          // reaching the grid behind would start a search nobody can see.
          e.stopPropagation();
          if (e.key === "Escape") {
            e.preventDefault();
            if (query) setQuery("");
            else onClose();
          } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
            e.preventDefault();
            searchRef.current?.focus();
            searchRef.current?.select();
          }
        }}
      >
        <header className="figy-dialog-head">
          <span className="figy-dialog-title">Figy Auth Settings</span>
          <button
            className="figy-iconbtn"
            onClick={onClose}
            title="Close (Esc)"
            aria-label="Close settings"
          >
            <X size={12} />
          </button>
        </header>

        <div className="figy-dialog-split">
          <SettingsRail
            label="Figy Auth settings"
            pages={PAGES}
            index={INDEX}
            tab={tab}
            onTab={setTab}
            onPick={(entry) => {
              setTab(entry.tab);
              setFlash(entry.anchor);
            }}
            query={query}
            onQuery={setQuery}
            searchRef={searchRef}
            mark={(id) =>
              id === "vault" ? <ShieldAlert size={11} className="auth-rail-mark" /> : null
            }
          />

          <div className="figy-dialog-body" role="tabpanel" ref={bodyRef}>
            <PageHead page={page} />
            {tab === "codes" && codesPanel}
            {tab === "vault" && vaultPanel}
            {tab === "activity" && activityPanel}
          </div>
        </div>

        <footer className="figy-dialog-foot">
          <span className="figy-foot-note">
            Every change here is already in effect — there is nothing to apply.
          </span>
          <div className="figy-foot-actions">
            <button className="figy-button primary" onClick={onClose}>
              Done
            </button>
          </div>
        </footer>
      </div>
    </div>
  );
}

/** The directory a path is in, on either kind of separator. */
function folderOf(path: string): string {
  const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return cut > 0 ? path.slice(0, cut) : path;
}

/** The clock result, in a sentence rather than a number. */
function describeDrift(drift: AuthDrift): string {
  const seconds = Math.round(Math.abs(drift.offsetMs) / 1000);
  if (seconds < 10) {
    return `This computer's clock agrees with ${drift.source} to within ${
      seconds === 0 ? "a second" : `${seconds} seconds`
    }. Codes from here will be accepted.`;
  }
  const direction = drift.offsetMs > 0 ? "ahead of" : "behind";
  return `This computer's clock is ${seconds} seconds ${direction} ${drift.source}. That is enough for codes to be refused — set the clock to update automatically.`;
}
