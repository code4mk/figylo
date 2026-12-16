# Figy Auth — tasks

The design in [`README.md`](./README.md), in build order. Checked means written
**and tested**; a task with no test is not done.

**Where it stands (2026-12-17): phases 1 to 8 are in, and phase 9's QR work
with them, on branch `figy-auth`.**

Figy Auth is the eighth service, opens on `⌘⇧O`, and no longer wears a
`Preview` badge. A rail of clients that filters and collapses, a grid of
codes, and `⌘K` → three letters → Enter when the window is not even open.
Searching stays inside the client you picked; `All` is the view that crosses
them. Accounts come in by QR — a viewfinder dragged over a browser, the whole
screen, or a saved picture — or from Google Authenticator, Aegis, 2FAS,
Bitwarden, a pasted link or typed fields; and go out as an encrypted backup, a
QR for a phone, or, behind a typed word, plain links. Codes cover themselves,
the clipboard empties itself, drifted counters can be found again, and the
Settings pane says in as many words what plain storage means.

`cargo test --lib` is 1259 passing, `npm test` passes, `tsc` is clean in both
the app and the site, and clippy is quiet across `vault/`.

Two phase-8 items were **dropped rather than deferred**, at the user's
direction: `{{otp:name}}` in Figy Man, and inserting a code into the browser
pane. Neither Figy Man nor Figy Browser reaches into the vault.

What is left of phase 9 is folders inside a collection, which is gated on
somebody wanting it.

The order is chosen so that the thing which can lose someone's second factor is
never the newest code in the tree. The vault is built before the window, and
export is built before the window is worth looking at.

---

## 1 · The vault

- [x] `vault/mod.rs` — `VaultState`, lazy open of `figyauth.db` in the app data
      directory, WAL, `foreign_keys = ON`, `synchronous = FULL`
- [x] `vault/schema.rs` — migration 1 from §4.2, versioned on
      `PRAGMA user_version`, append-only
- [x] The seeded *Personal* collection, so `collection_id NOT NULL` is never in
      anybody's way on a first launch
- [x] Migration tests in the style of `store/schema.rs`: fresh reaches current,
      migrating twice is a no-op, a newer database is refused, the `kind`,
      `digits` and `period` checks bite, an entry with no collection is
      refused, the seeded collection is there exactly once after migrating
      twice, a secret cannot repeat inside one collection but may appear in
      two, and a tombstone frees its fingerprint
- [x] `vault/model.rs` — `Collection`, `Account`, `Code`, `Snapshot`, `Kind`,
      `Algorithm`, serde-derived, one shape for Rust and the webview
- [x] `pub mod vault;` in `lib.rs`
- [x] **Dropped `rev` and `device_id` from both tables**, against what §4.2
      first said. They exist in `figyman.db` for a sync this database is
      deliberately outside of; `deleted_at` stays because Trash is a feature.
      The README now records this

## 2 · Storing a secret in the clear, carefully

The decision is §3 and is not re-litigated here. These are the things that are
free and therefore not optional.

- [x] `0600` on `figyauth.db`, `-wal` and `-shm` at creation, on Unix. Verified
      by a test that stats the file after a fresh open
- [x] The file is in the app data directory and nowhere else — not Documents,
      not a project folder
- [x] Base32 canonicalised on the way in — upper case, unpadded, spaces
      stripped — so one secret is one row and one fingerprint
- [x] `fingerprint()` — `SHA-256(kind | algorithm | digits | period | secret)`,
      length-prefixed so two entries cannot hash alike by running their fields
      together. Unique within a collection, merely flagged across two
- [ ] **A redaction pass over the whole module**: no secret, URI or code in any
      `format!`, `log::`, `expect`, panic message or error returned to the
      webview. A test round-trips an error out of every command and asserts the
      secret is not in it
- [ ] The first-run notice: one sentence on what a plain vault means and what
      belongs on a phone instead, shown once when the vault is created, with an
      `events` row recording that it was shown
- [ ] `secrets/mod.rs` is **not** modified — confirm at review

## 3 · The code generator

- [x] `vault/otp.rs` — RFC 4226 HOTP: HMAC, dynamic truncation, `digits`
- [x] TOTP over it: counter from `now / period`, SHA-1 / SHA-256 / SHA-512
- [x] **The RFC 6238 appendix B vectors**, all three algorithms, all six
      timestamps — and RFC 4226 appendix D's ten counters besides
- [x] Base32 in and out via `data-encoding`: padded, unpadded, lowercase,
      embedded spaces as issuers print them
- [x] `pair()` — this code, the next one, and when the first expires, so a card
      can offer the next without a second round trip
- [x] `resync()` — searching outward from where the counter was thought to be,
      so the nearest match wins over a far-off coincidence
- [x] `vault/uri.rs` — `otpauth://` parse and format, including a label with a
      colon in it, a missing issuer, a shouted scheme, percent escapes, a
      non-Latin label, and the non-default `algorithm`, `digits` and `period`
      parameters. Round-trip tested
- [x] No error message in either module quotes a secret or a URI — tested in
      both, after `agent::atlas::probe`'s precedent

## 4 · Queries and the IPC surface

- [x] `vault/queries.rs` — snapshot, create, update, delete (tombstone),
      restore, reorder by fractional rank, move between collections, the event
      log and its prune at 90 days
- [x] Collection delete: tombstones the collection **and its live entries** in
      one transaction, writing a `collection_delete` event with their ids
- [x] Collection restore: puts back exactly the entries that event names, and
      nothing an entry-level delete had already taken down
- [x] Tests for both, and for a restore after the collection was emptied by
      hand first
- [x] Restoring an entry brings its collection back too, so what is restored is
      never somewhere invisible
- [x] The last collection cannot be deleted; renaming it is how you get rid of
      *Personal*
- [x] HOTP advance in a transaction that commits **before** the code is returned
- [x] `resync()` writes back where the token actually is, and leaves the counter
      alone when it finds nothing
- [x] `codes()` leaves out an entry it cannot generate rather than failing the
      batch — one hand-edited row must not blank every card in the window
- [x] `commands/vault.rs` — twenty commands, all `(async)` as the store's are:
      `vault_bootstrap`, `vault_path`, the five `vault_collection_*` plus
      `vault_collection_select`, `vault_add`, `vault_add_uri`, `vault_update`,
      `vault_move`, `vault_reorder`, `vault_delete`, `vault_restore`,
      `vault_codes`, `vault_used`, `vault_advance`, `vault_resync`,
      `vault_reveal`
- [x] `vault_add` and `vault_add_uri` take a `collection_id` and refuse without
      one — no server-side "put it somewhere sensible"
- [x] `vault_codes(ids)` returns `{ id, code, next, expiresAt }` per entry, in
      one call, with the clock read in Rust rather than sent by the webview
- [x] `vault_reveal` writes an `events` row every time, without exception
- [x] Register in `commands/mod.rs`, `lib.rs` (`manage` + handler list)
- [x] `hmac`, `sha1` and `data-encoding` in Cargo.toml, each with the comment
      that says why it is there, as every other dependency in that file has.
      No crypto crate until phase 6, and then only for the export file
- [ ] Tags: the table, the join and the read are in; nothing writes one yet.
      With phase 5's rail, which is what would show them

## 5 · The window

- [x] `catalog.ts` entry and the `ServiceId` union
- [x] `shortcuts.ts` — `otp`, `⌘⇧O` / `Ctrl+Shift+O`
- [x] `menu.rs` — label and accelerator beside the other seven, and the
      `menu://auth` event the shell listens for
- [x] `AppShell.tsx` — the seven touch points in §6.1, plus the lazy import
      and the chord
- [x] `types/auth.ts` — one type per `serde` struct, and no secret in any
- [x] `services/auth/client.ts` — typed wrappers, one per command
- [x] `stores/authStore.ts` — collections, entries, trash, the selected rail
      row, search, codes. Writes are **not** optimistic: Rust can refuse a
      duplicate, the last collection, an entry already gone, and a list that
      moved before the refusal arrived would have to be put back
- [x] `services/auth/ticker.ts` — one timer for every card, scheduled from the
      soonest expiry rather than run once a second
- [x] Ticker tests: a boundary crossing, a clock jumped forward, a clock jumped
      back, a window hidden for an hour. The floor on the delay is the one that
      matters — without it a laptop waking up asks for codes as fast as the IPC
      will carry it
- [x] `services/auth/format.ts` and its tests — what is on screen, in what
      order, and how each card reads
- [x] `AuthRail`: the collections with their counts and accents, then All,
      Pinned, Trash
- [x] `CollectionDialog`: new and edit — name, note, colour — and the delete
      that says how many accounts go with it
- [x] Collections reordered by dragging in the rail, through `between()` from
      the API client's tested rank module
- [x] `AuthModal` + `AuthCard`: the selected collection's entries, the code
      drawn larger than anything else, a countdown ring, click anywhere to
      copy, amber in the last five seconds with the next code offered
- [x] The empty state, and the one sentence about what plain storage means
- [x] Type-to-search across every collection, `Enter` copying the top match,
      out-of-collection matches labelled with where they live
- [x] Drag an entry onto a rail collection to move it; the same move in
      `EntryDialog` for keyboards
- [x] Codes hidden until revealed, with the setting that changes the default —
      in `localStorage`, read before the database opens, so a first paint never
      flashes every code at a shared office
- [x] Trash: entries under the collection they came from, restore for both
- [x] The selected collection remembered in `meta`, so the window reopens there
- [x] The dialogs are built from `FigyFields` — the same `Field`, `Select` and
      `Toggle` the settings screens use, never a native `<select>`
- [ ] A separate `AuthList`. The grid is twenty lines inside `AuthModal` and a
      component that only maps an array would be a file to open on the way to
      the one that matters. Split it when it earns the split

## 6 · In and out

- [x] Add by pasted `otpauth://` URI, into the chosen collection — brought
      forward to phase 5, because a window nothing can be added to cannot be
      tried at all
- [x] Add by hand, advanced fields behind a disclosure
- [x] Every import picks its destination collection first, above the paste box
- [x] `vault/import.rs` — `otpauth-migration://`, the protobuf decoded by hand,
      tested against payloads built the way Google builds them
- [x] Aegis, 2FAS and Bitwarden JSON, told apart by the key they hang
      everything off rather than by a dropdown somebody has to answer
- [x] An encrypted Aegis export is told apart from an unreadable file and says
      what to do about it — the commonest way this import goes wrong
- [x] A file of `otpauth://` links, one per line, with comments and junk lines
      counted rather than quoted
- [x] Import preview: new / already here / in another collection, then one
      transaction. Nothing is written before the preview
- [x] A chosen file is read **in Rust**. The window holds the path, never the
      contents — an export from another authenticator is a file full of
      secrets and has no business in the webview
- [x] Encrypted `.figyauth` backup — Argon2id (19 MiB, two passes) and
      XChaCha20-Poly1305, whole vault or one collection, carrying names,
      descriptions and accents
- [x] Restore into a vault that already has collections: by name where one
      matches, as a new one where none does. Entries match by secret, which is
      the vault's own rule, so an account renamed since the backup keeps the
      name it has here
- [x] A restore adds and only adds — tested twice over, including the second
      restore of the same file
- [x] Plain `otpauth://` export behind a typed word, with the warning above it
- [x] Per-account QR, so a phone can take a copy
- [x] The backup banner: a vault with accounts and no backup says so, once,
      and can be waved off
- [ ] Reading a QR **in** — from the screen or a camera. That needs a decoder
      and a screen-capture path, and is phase 9
- [ ] Importing straight from another app's encrypted export. Every one of
      them has its own KDF, and the honest answer is the sentence telling
      somebody to export without encryption and delete the file

## 7 · The things that make it trustworthy to use daily

No lock screen, no unlock, no idle timer — §3 took those off the table. What is
left is everything that is about the code on screen rather than the bytes on
disk.

- [x] Clipboard cleared after 20 seconds if unchanged, and the card says it
      will — on the card that was just copied, where the surprise would be
- [x] The timeout is a preference, and `0` turns it off rather than meaning
      "immediately"
- [x] Reveal auto-hides, by default after ten seconds. Worked out from the
      moment it was revealed rather than run from a timer per card, so it
      costs nothing and cannot leave a timer behind
- [x] A clock set backwards mid-reveal hides the code rather than leaving it
      up until the clock catches up
- [x] Clock-drift check against an HTTP `Date` header — on demand, behind a
      preference that is off, and never on a timer. The round trip is halved
- [x] HOTP resync in the entry dialog: type a code off the token and the
      counter moves to where it actually is
- [x] `events` pruned to 90 days, and the Activity pane that shows them —
      named by the account they were about, including accounts since deleted
- [x] A test that no log line can carry a secret
- [x] A Settings pane built from `FigyFields`, as the editor's is: reveal
      default, reveal timeout, clipboard timeout, backup and export, the
      database's path with a show-the-folder button, and §3 stated plainly in
      a callout rather than left to be inferred
- [x] Preferences survive a hand-edited `localStorage`: junk, negatives,
      fractions and an absurd value all fall back or clamp
- [ ] A reveal that hides itself while the dialog is open mid-type. The
      secret box and the QR both reset on the same clock, which is right, but
      somebody copying a long secret by hand gets ten seconds at a time

## 8 · Earning its place in this app

- [x] Command palette: Open Figy Auth, and **Copy code for…** across every
      collection. ⌘K, three letters of the issuer, Enter — without opening the
      window at all, which is the sequence this service exists to shorten
- [x] The vault is read when the palette opens, not at startup: one SQLite
      read, of the file holding every second factor, and it happens because
      somebody asked rather than because the app launched
- [x] The clipboard path moved into the store, so the palette and the window
      copy by one route rather than two — including the clearing and the
      not-wiping-a-clipboard-somebody-has-since-filled
- [x] `frontend/lib/services.ts`, its screenshots, the home page showcase, and
      every "seven services" on the site
- [x] The `Preview` badge is off. A vault you can back up, export and walk
      away from is not in preview
- [ ] `{{otp:name}}` in Figy Man's send path. **Dropped at the user's
      direction**, not deferred: nothing in Figy Man or Figy Browser is to
      reach into the vault. The seam exists if that is ever revisited —
      `executeRequest` already unshifts a scope before resolution, and the
      template grammar already accepts a colon in a name
- [ ] "Insert code" into the browser pane's focused field. Same direction, and
      it would have meant a new command that runs script in a page you have
      open. Copying a code and pasting it is two keystrokes and already works

`README.md` and `docs/figylo-rebrand.md` in `frontend/` still say seven
services. Both are documentation, and this plan does not edit documentation
without being asked.

## 9 · Gated on someone wanting it

- [ ] Folders inside a collection — the third level, when a collection is long
      enough to need one
- [ ] A second, encrypted vault file beside the plain one, for the factors that
      should not be stored this way — a second `VaultState`, not a change to
      this one
- [x] QR from an image file. `rqrr` fed greyscale pixels directly rather than
      through its `image` feature, which would have tied the two crates'
      versions together; `image` itself is cut to PNG, JPEG and WebP
- [x] Every QR in the picture, not the first — so a screenshot with two codes
      on it is two accounts, through the file-of-links path the importer
      already had. A Google export QR works for free: it decodes to an
      `otpauth-migration://` link
- [x] QR from a **screen capture**, through `xcap` — every monitor, on a
      button press, never on a timer. The capture is turned to greyscale,
      scanned and dropped inside Rust; only decoded QR text comes back
- [x] **Scan a QR code** as the first tab of Add an account, which is the
      gesture that matches what is happening: the site is showing a QR in a
      browser right now
- [x] A **floating viewfinder**: its own transparent, always-on-top window,
      dragged over the QR in a browser. Only what is inside the frame is read
- [x] The scan preview carries no secret — who the accounts are with and
      whether the vault has them. The decoded text waits in Rust for the Add
      that may follow, and is dropped when used or when the dialog closes
- [ ] Sync. Not without end-to-end encryption the server cannot undo, and not
      without its own document

---

## Decided, 2026-12-16

1. **Figy Auth**, a full service like the code editor — its own window, chord,
   menu row and welcome card. `figyauth.db` is named from it and does not
   migrate on a rename.
2. **Two levels: collection → entry.** A collection is a company or a client.
   The folder level is §9, not migration 1.
3. **No keychain and no encryption at rest.** Secrets are plain rows. The trade
   is §3 of the README, the mitigations that remain are phase 2, and the
   sentence shown to the user when a vault is created is not optional.

One thing still worth saying out loud, not a blocker: **import lands in phase 6,
before the window is finished.** That is deliberate — a vault you cannot leave
is one nobody should enter — and it does mean the first demo looks plainer than
it could.

Nothing is blocking. Phase 1 can start.
