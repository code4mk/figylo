# Figy Auth — the plan

An eighth service: a two-factor authenticator, a full one — its own window, on
the same footing as the code editor. Collections, entries, secrets, history and
arrangement all live in SQLite, owned by Rust, in a database file of its own,
and in nothing else.

This document is the argument and the design. [`TASKS.md`](./TASKS.md) is the
same work in build order, as things to tick off.

**Status (2026-12-16): proposed. Nothing is built.**

---

## 1 · Why this is a service and not a feature

The catalogue in `src/services/catalog.ts` already names seven things, and the
test for being one of them is whether a person would open a window for it. A
terminal, a browser, an editor, a REST client, a canvas — and codes. An
authenticator is the one tool on that list someone reaches for *while doing
something else in this window*: pasting a one-time code into the browser pane,
into a login the editor just sent them to, into a request Figy Man is about to
send. Today that is a phone, face down, next to the keyboard.

What makes it ours rather than a copy of the phone app:

- **The code can be typed for you.** The browser is a native webview in this
  same process and Figy Man already resolves `{{variables}}` before a send.
  A code that never passes through a human's short-term memory is the feature
  a phone cannot have.
- **Everything is already here.** SQLite with migrations, a window system, a
  command palette, a native menu. The new code is a vault, a hash loop and a
  list.

What it is **not**, stated once so it is not re-argued: not a password manager,
not WebAuthn/passkeys, not push approval, not SMS. It generates RFC 6238 TOTP
and RFC 4226 HOTP codes from secrets you already hold. That is the whole
product.

The vault is **two levels**: a collection, and the entries inside it. You make
the collection first and add entries to it; there is no loose account floating
at the top of the vault. §4.1 is why.

---

## 2 · Name, id and chord

| Field | Proposed | Why |
|---|---|---|
| `id` | `figy-auth` | The kebab id the catalogue's other seven use |
| `name` | Figy Auth | Reads as what it is; "Figy 2FA" sorts badly and says a standard rather than a job |
| `short` | Auth | Dock, tabs, menu |
| `accent` | `#fbbf24` | Unclaimed. The seven hold slate, amber-orange, indigo, sky, emerald, pink, cyan |
| `icon` | `ShieldCheck` (lucide) | No bespoke mark; only Claude Code and the harness have one, for reasons that do not apply here |
| `shortcut` | `otp` — `⌘⇧O` / `Ctrl+Shift+O` | `O` for one-time password. Free in both schemes: readline's own `Ctrl+O` is operate-and-get-next, and this is `Ctrl+Shift+O`. Every letter with a better claim is taken — `A` by Claude, `G` by the harness, `S` by the terminal, `H` by Figy Man |
| `badge` | `Preview` | Until phase 6 lands, a vault you cannot export is a vault in preview |

**Settled 2026-12-16: the name is Figy Auth.** It fixes `figyauth.db`, which
does not migrate on a rename — see the `figyterm` note in `secrets/mod.rs`,
the same lesson learned once already in this codebase.

**And it is a full service, in the sense the code editor is one.** Its own
window on the base slot or over another, its own chord, its own row in the
native menu and the palette, its own entry on the welcome screen — not a panel
inside something else and not a popover. It is sized for a person who keeps it
open on a second monitor all day.

---

## 3 · What "all information in SQLite" means here

The requirement is that the vault is a database, not a pile of files, and this
plan honours it: every collection, every entry, every field on it, every tag,
every usage record is a row in `figyauth.db`. There is no second store, no
JSON blob on disk, no settings file holding half the truth.

With no exception. Not the keychain, not a key file, not a passphrase:

> **`accounts.secret` is the base32 secret, as text, in the row.
> `figyauth.db` is the whole vault and opens with any copy of SQLite.**

**Settled 2026-12-16.** The alternatives were weighed and declined: the OS
keychain (rejected — it is the dependency this service was asked not to have),
and a master passphrase deriving the key through Argon2id with only a salt
stored (rejected — a lock screen between you and a code you need twenty times a
day). What that buys is a service with no unlock gesture, no key that can be
lost, no state outside one file, and a build with no crypto in it.

**What it costs, written down once and not re-argued:** anything that can read
`figyauth.db` has every second factor in it, permanently and undetectably — a
backup, a synced folder, a cloud-backed Documents directory, another process
running as you, anyone with the disk. A second factor is a *second* factor
precisely because it is supposed to survive the first being stolen; stored this
way it does not survive the machine being stolen. This is the right trade for a
local developer tool holding staging and CI accounts, and the wrong one for the
credential that protects a production account or a bank. §8 says so to the
user's face, in the app, once, when the vault is created.

What is still done, because it is free:

- **`0600` on the database, its WAL and its SHM**, set at creation on Unix. It
  does not stop a backup; it stops the other accounts on the machine.
- **The file lives in the app data directory**, which is not Documents, not
  Desktop, and not inside any project folder a tool might sweep up.
- **Nothing is logged, ever** — no secret, no URI, no code, not at `debug`, not
  in a panic message, not in an error returned to the webview.
- **The encrypted export in §7 is still encrypted**, with a passphrase, because
  that file is the one that leaves the machine.
- **Secrets still do not cross IPC**, per §5. That costs nothing and keeps them
  out of the webview, devtools and any future crash report.

---

## 4 · A database of its own

`figyauth.db`, beside `figyman.db` in the app data directory. Not a set of
tables inside the existing file, for three reasons, in order of weight:

1. **`figyman.db` syncs.** `sync/schema.rs` generates a Postgres mirror from
   `TABLES`, and `store/schema.rs` carries outbox triggers on every table in
   the file. Putting accounts in there makes "do not push the secrets" a thing
   somebody has to remember forever. A separate file makes it structural: the
   sync engine never opens this one.
2. **Different lifecycles.** `replace_with` swaps the whole collections
   database to undo a sync. A vault must not be collateral damage of that.
3. **Different durability wants.** A vault write happens a few times a month
   and must never be lost; `synchronous = FULL` is free at that rate and wrong
   for an autosaving canvas.

Everything else follows `store/mod.rs` as it stands: WAL, foreign keys on,
lazy open on first use, versioned through `PRAGMA user_version`, migrations
append-only, deletes are tombstones.

### 4.1 · A collection holds entries, and every entry is in one

The organising unit is the **collection, and a collection is a company or a
client** — *Acme Corp*, *Northwind*, *Personal*. Inside it are **entries**, one
per project or account of theirs that issues codes: `acme-aws`,
`acme-github`, `acme-staging-vpn`, each with its own issuer, label and secret.

That is the vocabulary the UI uses and the one the code should use. It also
decides things that would otherwise be arguments later: an entry moves between
clients and does not belong to two at once, a client's whole set exports as a
unit when the engagement ends, and "how many codes do I hold for Acme" is a
count on a rail row rather than a search.

Three rules, and the schema is the consequence of them:

1. **A collection is made before anything goes in it.** Adding an entry asks
   which collection, and offers to make one. This is the same gesture Figy Man
   already asks for — you do not get a request before you have a collection to
   put it in — and the two services now use the word the same way, which is
   worth more than either of them picking the prettier word alone.
2. **`collection_id` is `NOT NULL`.** A nullable parent means every query, every
   count, every screen and every importer grows an "and the ones with no
   collection" branch, and one of them is always missing it. The entry with no
   home is the bug this avoids by not existing.
3. **A first-run collection exists so rule 2 is never in the way.** Migration 1
   seeds one named *Personal*. An import with nowhere obvious to go, a paste
   into an empty vault, a first launch — all land there rather than stopping to
   ask. It can be renamed and it cannot be deleted while it is the only one.

Two levels and not three. Folders *inside* a collection — what Figy Man has —
are the obvious next ask and are deliberately not in version 1: tags cut across
collections and do the job for the case that actually comes up ("everything
`aws`, wherever it lives"), and a tree is a migration away if entries per
collection ever get past the point of scrolling. §9 holds that open.

### 4.2 · Schema, version 1

```sql
CREATE TABLE collections (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    /* Tints the rail row and the cards under it. Null is the service accent. */
    accent      TEXT,
    icon        TEXT,
    rank        TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    deleted_at  INTEGER
);
CREATE INDEX collections_live ON collections(deleted_at, rank);

CREATE TABLE accounts (
    id            TEXT PRIMARY KEY,
    collection_id TEXT NOT NULL REFERENCES collections(id),
    issuer        TEXT NOT NULL DEFAULT '',
    label         TEXT NOT NULL,
    kind          TEXT NOT NULL CHECK (kind IN ('totp', 'hotp')),
    algorithm     TEXT NOT NULL DEFAULT 'SHA1'
                       CHECK (algorithm IN ('SHA1', 'SHA256', 'SHA512')),
    digits        INTEGER NOT NULL DEFAULT 6 CHECK (digits BETWEEN 6 AND 10),
    period        INTEGER NOT NULL DEFAULT 30 CHECK (period > 0),
    counter       INTEGER NOT NULL DEFAULT 0,

    /* Base32, RFC 4648, upper case, unpadded — canonical on the way in, so
       two spellings of one secret are one row. Plain text; see §3. */
    secret        TEXT NOT NULL,
    fingerprint   BLOB NOT NULL,

    notes         TEXT NOT NULL DEFAULT '',
    icon          TEXT,
    pinned        INTEGER NOT NULL DEFAULT 0,
    rank          TEXT NOT NULL,
    last_used_at  INTEGER,
    use_count     INTEGER NOT NULL DEFAULT 0,

    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    deleted_at    INTEGER
);
CREATE INDEX accounts_live ON accounts(collection_id, deleted_at, rank);
CREATE UNIQUE INDEX accounts_unique ON accounts(collection_id, fingerprint)
    WHERE deleted_at IS NULL;

CREATE TABLE tags (
    id   TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE account_tags (
    account_id TEXT NOT NULL REFERENCES accounts(id),
    tag_id     TEXT NOT NULL REFERENCES tags(id),
    PRIMARY KEY (account_id, tag_id)
);

CREATE TABLE events (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id TEXT,
    kind       TEXT NOT NULL,
    at         INTEGER NOT NULL,
    /* The ids a collection delete took down, the source an import came from.
       Never a secret. */
    detail     TEXT
);
CREATE INDEX events_by_time ON events(at DESC);

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
```

Notes on the shape, since SQL says what and not why:

- **`rank` is a fractional index** on both tables — collections order in the
  rail, entries order within their collection. The same sortable string the API
  client uses, generated by the same `services/api/rank.ts` so there is one
  implementation and it is already tested. Both levels are reordered by
  dragging, and renumbering siblings is the thing fractional ranks exist to
  avoid.
- **Deleting a collection tombstones what is in it, in one transaction.** The
  rows are not orphaned and not hard-deleted: `deleted_at` is set on the
  collection and on every live entry under it, and restoring the collection
  restores exactly the entries that went down with it — which is why the
  cascade writes a `collection_delete` event carrying the ids rather than
  guessing on the way back up. Trash lists entries under the collection they
  came from.
- **`fingerprint` is `SHA-256(kind | algorithm | digits | period | secret)`**,
  and it is what makes "import the same Google export twice" a no-op instead of
  a list with every account on it twice. A column rather than a unique index
  over the six fields themselves, because it is one 32-byte comparison, it is
  what the import preview matches on, and it survives the day the secret column
  stops being plaintext.
- **Uniqueness is per collection, not per vault.** The same secret in two
  collections is usually a mistake and occasionally the point — a shared
  service that genuinely belongs to two clients' sets. The index refuses the
  duplicate where it is certainly wrong; the import preview *warns* about the
  cross-collection case and lets it through.
- **`counter` is on the row and advanced in a transaction**, before the code is
  returned. A HOTP counter that advances in memory and loses the write is an
  account you are locked out of.
- **`events` is local, uncapped-but-pruned, and never leaves.** `used`,
  `revealed`, `exported`, `import`, `collection_delete`. Enough to answer "did I copy
  this code at 3am or did something else", which is the only forensic question
  a vault owner ever asks. Pruned to 90 days.
- **No `rev`, no `device_id`.** Every table in `figyman.db` carries both, and
  `store/schema.rs` argues for adding them before there is anything to sync —
  correctly, for a database that is going to sync. This one is not, by the
  decision in §9, and a column no code reads is a schema telling a story about
  the app that is not true. `deleted_at` stays, because Trash and restore are
  features rather than sync machinery. If sync ever arrives it brings its own
  migration, as it would have had to anyway.
- **No `key_version`, no nonce column.** They were in an earlier draft of this
  schema and came out with the keychain. Adding at-rest encryption later means
  adding both back, re-encrypting in place, and accepting that what was already
  written was written in the clear — which is the paragraph in §3, and the
  reason the choice is made now rather than deferred.
- **No outbox triggers.** This file does not sync. When that changes it changes
  as a migration, with the discussion in §9 settled first.

---

## 5 · Where the secret is allowed to be

One rule, and the architecture falls out of it:

> **A secret is read by Rust, used for one HMAC, and dropped. It never crosses
> the IPC boundary except by an explicit, confirmed reveal or export.**

It is plain text on disk (§3) and that is not a reason to also hand it to the
webview. The boundary is free to hold, and it keeps secrets out of devtools,
out of any crash report, and out of the window's memory where an injected
script would be looking.

The webview gets codes, not secrets. `api.ts`-style typed commands return
`{ id, code, next_code, expires_at }`. There is no `vault_account_secret`
command in the ordinary path; there is `vault_reveal(id)`, it writes an
`events` row, and the UI makes you ask for it.

`vault_bootstrap` returns the whole vault in one call — collections, their
entries, trash — because it is tens of rows, not the thousands a collection
tree in Figy Man can be, and two calls would paint the rail twice.

This also settles the ticking question. Generating codes by calling Rust every
second would be sixty IPC round trips a minute to re-draw a number that changes
twice; instead:

- `vault_codes(ids)` returns the current code, the next one, and the wall-clock
  millisecond the current one expires, for every visible account **in one
  call**.
- The window counts down locally and calls again at the rollover boundary.
  Accounts sharing a period share a timer, which is nearly all of them.
- `next_code` is what makes the "about to expire, wait for the next one" hint
  possible without a second round trip — the behaviour every good authenticator
  has and every bad one lacks.

### 5.1 · The dependencies it costs

Three small, pure-Rust crates for the whole of phases 1–5. The tree already
builds `sha2`.

| Crate | For | Why not otherwise |
|---|---|---|
| `hmac` + `sha1` | RFC 4226's HMAC loop | SHA-1 is not optional: it is what every issuer's QR code assumes. `sha2`, already here, covers SHA-256/512 |
| `data-encoding` | Base32, RFC 4648, padded and not | Secrets are base32 in every QR code on earth. Hand-rolled base32 is a half-page that is wrong on padding |

Two more arrive in **phase 6 and nowhere else** — `argon2` and
`chacha20poly1305`, for the encrypted export file, which is the one artefact
that leaves the machine. They are not in the vault's read or write path and
nothing in phases 1–5 links against them.

**Deliberately not added:** `totp-rs` (we need thirty lines of HMAC, not a
framework with its own QR and URI opinions), `prost` (the Google migration
payload is a four-field protobuf; §7 hand-decodes its varints in sixty tested
lines rather than adding a code generator and a build step), any QR decoder
(phase 9, gated), and `keyring` — which is already in the tree for other
reasons and which this service does not touch.

### 5.2 · Rust layout

```
src-tauri/src/vault/
    mod.rs        VaultState, lazy open, migrate, file permissions
    schema.rs     migrations, versioned on PRAGMA user_version
    model.rs      Collection, Account, Code, Snapshot — serde, one shape for IPC
    otp.rs        RFC 4226 / 6238 — the only file that reads a secret
    uri.rs        otpauth:// parse and format, base32 canonicalisation
    import.rs     otpauth-migration, Aegis, 2FAS, plain URI lists
    export.rs     the encrypted backup — phase 6, and the only crypto here
    queries.rs    every statement, as store/queries.rs does
src-tauri/src/commands/vault.rs
```

**`secrets/mod.rs` is not touched.** It keeps its four credentials, its
keychain and its cache; this service has nothing to put there. That is the
whole of what dropping the keychain changes in existing code — one module
left alone, and `lib.rs` gaining a `.manage(VaultState::default())` beside the
twelve already there.

---

## 6 · The window

The same primitives as every other service — `useDraggableModal`,
`OverlayPortal`, `useBaseSlot`, `WindowControls`, `ServiceTitle` — so it docks,
stacks, minimizes and becomes the base like the other seven.

```
src/components/Auth/
    AuthModal.tsx        frame, keyboard, base-slot plumbing
    AuthList.tsx         the grid of entries in the selected collection
    AuthCard.tsx         one entry: issuer, label, code, ring, copy
    AuthRail.tsx         the collections, then All / Pinned / tags / Trash
    CollectionDialog.tsx new collection: name, description, accent
    AddAccountDialog.tsx paste a URI, or type the fields — into a collection
    AccountPane.tsx      edit, reveal, move to another collection, delete
    ImportExport.tsx     the four importers and the two exports
src/stores/authStore.ts
src/services/auth/
    client.ts   typed wrappers over the commands
    ticker.ts   one timer per period, rollover scheduling
    format.ts   grouping a code as 3+3, relative "last used"
```

The screen itself, in order of what a person does with it:

- **The rail is the collections** — the companies and clients — in rank order,
  each with its entry count and its accent. Under them: All, Pinned, the tags,
  Trash. The rail is navigation, not a filter stack: selecting a client is what
  the window is *about*, and the four below are the views that cut across.
- **The window opens on the collection you had open**, remembered in `meta`.
  A tool you keep on a second monitor should come back where you left it, not
  on a summary screen you have to click through.
- **A grid of cards for the selected collection.** Issuer in bold, label under
  it, the code at the size you can read across a desk, a countdown ring that
  turns amber in the last five seconds. Click anywhere on the card to copy.
- **An empty vault asks for a collection, not an account.** First launch shows
  *Personal* with one card in it: "Add your first account". The first thing a
  new person does is the thing the model is built around, without a tour.
- **Type to search.** No search box to click into: keystrokes filter, as the
  command palette does. Search spans **every** collection — a code you need is
  a code you need, and remembering which client it was filed under is exactly
  the work this should not make you do. Matches outside the selected collection
  carry its name on the card. `Enter` copies the top match, which makes the
  whole interaction `⌘⇧O`, `git`, `Enter`.
- **Codes are hidden until revealed**, with an "always show" setting. The
  default assumes the window may be on a shared screen, because in this app it
  frequently is — the browser pane is right there.
- **Pinned entries first**, then rank, within whatever is on screen. The four
  codes you use weekly should never need a scroll, and Pinned in the rail is
  the view that gathers them across collections.
- **Dragging an entry onto a collection in the rail moves it**, which is the
  only move gesture; `AccountPane` has the menu version for keyboards.
- **HOTP cards show a button, not a ring**, because that is what HOTP is, and
  the counter they advance is written before the code appears.

### 6.1 · Wiring it into the shell

The eight places a service touches, all of them already visible in the tree:

| File | Change |
|---|---|
| `src/services/catalog.ts` | One `ServiceDef`, `ServiceId` union gains `figy-auth` |
| `src/services/shortcuts.ts` | `otp` entry |
| `src/components/AppShell/AppShell.tsx` | `authOpen`/`authMounted` state (≈156), mount effect (≈575), `setServiceOpen` arm (≈611), the open record (≈703), the palette entry (≈1221), `openIds` (≈1251), the mount block (≈1457) |
| `src-tauri/src/menu.rs` | Label and accelerator beside the other seven |
| `src-tauri/src/commands/mod.rs` | `pub mod vault;` |
| `src-tauri/src/lib.rs` | `.manage(VaultState::default())` and the handler list |
| `src-tauri/Cargo.toml` | The four crates in §5.1 |
| `frontend/lib/services.ts`, `frontend/app/page.tsx` | The published catalogue, when it ships |

`ServicesScreen` and the welcome cards need nothing: both read
`selectableServices()`. That is the catalogue doing its job.

---

## 7 · Getting secrets in and out

An authenticator nobody can leave is an authenticator nobody should enter.
Import and export are not a late phase; they are phase 6, before the window is
pretty.

**In:**

| Source | Form |
|---|---|
| `otpauth://totp/...` | One URI, pasted. The universal format; every other path normalises to it |
| Google Authenticator | `otpauth-migration://offline?data=...` — base64 protobuf, up to ~10 accounts per QR. Hand-decoded, with the real payloads in the tests |
| Aegis, 2FAS, Bitwarden | Their JSON exports, plain or already decrypted by their own tool |
| Typed by hand | Issuer, label, secret, and the three advanced fields behind a disclosure |

Every import **names its destination collection first**, and offers a new one
pre-filled with where the file came from — *Google Authenticator*, *Aegis* —
because a twenty-account import into a collection you already curated is a
mess you then have to sort by hand.

Then it is **previewed before it is written**: what was found, what is already
in that collection (by fingerprint), what exists in a *different* collection
(allowed, flagged), and what could not be parsed. Then one transaction.

**Out:**

- **Encrypted backup** — `.figyauth`, Argon2id over a passphrase you type,
  XChaCha20-Poly1305 over the payload. The whole vault or one collection; the
  per-collection form is how a client's set is handed over when the engagement
  ends. Collection names, descriptions and ranks travel with the entries, so a
  restore is the vault you had and not a flat pile.

  **This is the one encrypted thing in the service, and deliberately so.** The
  database stays as it is because it sits in one directory on one machine that
  you control; an export is a file you put somewhere else — a USB stick, a
  backup drive, an email to yourself — and the threat model changes the moment
  it moves. It is also the recovery path for a machine that dies, which is the
  failure plain storage does nothing about.
- **Plain `otpauth://` list** — behind a dialog that makes you type the word,
  because this writes every second factor you own to a file in cleartext. It
  exists because refusing to export is how products hold people hostage, and
  this one will not.

QR **codes out** per account (your phone can read them) is cheap and in scope.
QR codes **in** from the screen or an image needs a decoder and a screen
capture path; it is phase 9 and gated on someone wanting it.

---

## 8 · The ways this hurts someone, and what answers each

| Risk | What it looks like | Answer |
|---|---|---|
| **The database is the vault** | A backup, a synced folder, malware, or another admin on the machine reads `figyauth.db` and has every secret, silently and for good | **Accepted, by decision, 2026-12-16 (§3).** What is done: `0600`, app data directory, nothing in logs, and — the part that is not optional — the app *says this* when the vault is created, in one sentence, with the advice to keep production and banking factors on a phone |
| **Lost machine** | No disk, no vault | Encrypted backup is offered after the *first* entry is added, not buried in settings. A vault with no backup shows a quiet banner until it has one |
| **Clock drift** | Codes rejected everywhere, user blames us | Opt-in check against an HTTP `Date` header over the `reqwest` already in the tree, surfaced as "your clock is 42s fast". One network call, on demand, never automatic |
| **Shoulder/screen share** | A code or a QR on a shared screen | Hidden until revealed, nothing legible in a screenshot of the list, and reveal auto-hides after ten seconds |
| **Clipboard residue** | The code sits in the clipboard for hours, and in clipboard-history tools forever | Cleared after 20 seconds if unchanged, and said so on the card. Clipboard-history managers are named in the docs as something we cannot defeat |
| **HOTP desync** | Counter advanced locally, code never used | Counter is durable before display; the pane offers resync by trying a window of counters against a code the user supplies |
| **Duplicate import** | Two of everything after a re-import | Unique fingerprint index per collection, and a preview that says "6 new, 14 already here, 1 also in Acme" |
| **A collection deleted with everything in it** | Twelve second factors gone in one click | The cascade is a tombstone, Trash lists them under the collection they came from, and restore puts back exactly that set. The confirmation says the number, not just the name |
| **Screen capture by other software** | Out of scope and should be said out loud | Documented limitation. A local vault on a compromised machine is a compromised vault |

---

## 9 · Settled, and deliberately not settled

**Settled 2026-12-16, not to be re-opened in a pull request:**

- **The name is Figy Auth**, and it is a full service with its own window.
- **Two levels: collection → entry.** A collection is a company or a client.
- **No keychain, no passphrase, no encryption at rest.** §3 has the trade and
  what is done instead. Changing this later is a migration *and* an admission
  that what was already written was written in the clear — which is why it was
  decided before line one rather than after.

**Genuinely open:**

- **Sync.** `figyauth.db` is outside the sync engine by construction, and this
  plan keeps it there. Syncing second factors through our Postgres mirror is a
  decision with a blast radius, and it needs the thing nothing here has yet:
  end-to-end encryption where the server cannot decrypt even in principle. If
  it is ever wanted, it is its own document.
- **Folders inside a collection.** The third level, which Figy Man has and this
  does not. Held open deliberately: tags already answer the cross-cutting case,
  and the tree is worth building the day a collection is too long to scroll
  rather than the day it is imagined. It is an added nullable column and a
  recursive rank, not a reshape.
- **A second database.** The only honest way to hold a production or banking
  factor in this app would be a separate, encrypted vault file with its own
  passphrase, listed beside the plain one. Not planned, not refused — if the
  need appears it is a second `VaultState`, not a change to this one.
- **Autofill into the browser pane.** The most valuable thing on this list and
  the one with the most ways to go wrong. Phase 8, as an explicit "insert code"
  action the user triggers — never as something that types on its own.
- **`{{otp:name}}` in Figy Man.** A one-line resolver in the send path and a
  genuinely good reason this is in the same app. Also phase 8, also opt-in per
  collection.

---

## 10 · Done means

- `cargo test --lib` covers: the RFC 6238 vectors for SHA-1, SHA-256 and
  SHA-512 at all six published timestamps; base32 with and without padding and
  with lowercase; `otpauth://` parse → format → parse round trips including
  the ones with a colon in the label; fingerprint stability and its refusal
  of a duplicate; a HOTP counter that survives the transaction; and the
  migration tests in the style `store/schema.rs` already has — fresh reaches
  current, twice is a no-op, newer is refused.
- `npm test` covers the ticker's rollover arithmetic across a period boundary
  and a system-clock jump, and the store's reducer.
- A person can make a collection, add several entries to it from pasted URIs,
  see their codes, copy one, move an entry to another collection, close the
  window, restart the app, and find the vault exactly as they left it.
- Deleting a collection with entries in it, then restoring it, returns the same
  entries — proved by a test, not by hand.
- Nothing anywhere in the service writes a secret, a URI or a code to a log,
  an error string or a panic message — checked by reading every `format!` in
  `vault/`, and by a test that round-trips an error out of each command.
- The sentence in §8 about what plain storage means is on screen the first time
  a vault is created, and it is one sentence, not a wall anyone clicks past.
