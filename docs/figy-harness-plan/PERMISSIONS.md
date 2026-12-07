# Permissions

**Status: built.** Everything here is in `src-tauri/src/agent/permissions.rs`
and the two screens that edit it, checked against the code on **2026-12-08**.

This is the document for somebody who has to *manage* permissions — decide
what the agent may touch in a repository, write the rule, and understand why
it did or did not fire. The reasoning behind the design is in the module
header; this is the operating manual.

---

## The one thing to understand first

There are four layers, and they are consulted in this order. The first one
with an opinion wins.

| | Layer | Where it lives | Can you change it? |
|---|---|---|---|
| 1 | **The built-in floor** | Code | No |
| 2 | **This project's rules** | SQLite, filed under the project root | `/permissions` |
| 3 | **The global rules** | SQLite, filed under `global` | Settings → Permissions |
| 4 | **The mode, and what you allowed this session** | Memory, until the window closes | The mode switch, and the cards |

Two consequences worth stating plainly, because they are the two things people
get wrong:

- **A project's rules beat the global ones.** They do not merge. If the
  project says anything at all about a call, the global list is not consulted
  for it. That is what lets one trusted repository be *looser* than your
  global settings and not only stricter.
- **An `allow` does not override the mode.** It means "do not ask me about
  this", not "do it whatever the mode says". In plan mode nothing is written,
  rule or no rule — a key you are holding down now beats a rule you wrote in
  August.

---

## The three effects

The pickers call them by what they do rather than by their stored names,
because `deny` / `ask` / `allow` read as jargon in a list you scan.

| Shown | Stored | What happens |
|---|---|---|
| **Never** | `deny` | Refused, in every mode. The agent is told why and told to ask you. |
| **Always ask** | `ask` | A card goes up, even for a class that is normally silent — this is the only way to get asked about a `read`. |
| **Don't ask** | `allow` | No card. The mode still applies. |

Within one layer, **the strictest match wins**: `deny` beats `ask` beats
`allow`. Rules are not ordered and there is no "last one wins" — an ordered
list is a list nobody can read and a bug nobody can see.

This means you **cannot** carve an exception out of a deny at the same level:

```
global:   Never   read   **            ← refuses everything
global:   Don't ask read  docs/**      ← does NOT re-open docs/
```

Carve it out one level down instead. Write the deny globally and the allow in
the project — that is what the levels are for.

---

## Writing a pattern

Patterns are globs, and they are matched against **different things**
depending on the tool. This is the single most common surprise, so it is the
hint the form shows you as you pick a tool.

### Path tools — `read` `write` `edit` `delete` `move` `ls` `glob` `grep`

Matched against the file path. `*` stays inside one folder; `**` goes all the
way down.

| Pattern | Matches | Does not match |
|---|---|---|
| `*.pem` | `server.pem` | `certs/server.pem` |
| `**/*.pem` | both | |
| `src/**` | `src/a.ts`, `src/deep/b.ts` | `app/src/a.ts` |
| `**/secrets/**` | a `secrets/` folder at any depth | |

A call is matched against **both** names the path has: the absolute one the
tool was handed, and the one relative to the project root. So `src/**` works
even though the agent is really calling `read("/Users/you/app/src/x.ts")`,
and you never have to write your home directory into a rule.

`move` is matched on **both** its paths — what is moving and where it lands.

### `bash`

Matched against the **whole command line**, and `*` crosses everything,
including `/` and spaces.

| Pattern | Catches |
|---|---|
| `git push*` | every push |
| `*rm -rf*` | a recursive delete anywhere in the line |
| `npm run test*` | the test script and its arguments |

This is blunt on purpose. A command line is not a path and cannot be parsed
into one reliably, so a bash rule is a substring check with wildcards. It will
occasionally catch something innocent; that is the trade, and the row is one
click from gone.

### Both

`{a,b,c}` is alternation, and it is the way to keep one row instead of five:

```
*{id_rsa,id_ed25519,.pem,.key,.p12,.pfx,.keystore}*
```

There is **no negation**. You cannot write "deny `.env` but not
`.env.example`" as a single glob. Where that matters, it is handled in the
floor instead — see below.

### The tool picker

The full list a rule may name: `read`, `write`, `edit`, `delete`, `move`,
`ls`, `glob`, `grep`, `bash`, `search_web`, `fetch_url`, `task`.

`*` as the tool means every tool — and its pattern is compiled against
whichever tool is *calling*. The same `*` row behaves as a path pattern when
`read` is matched against it and as a command pattern when `bash` is. If that
matters for what you are writing, write two rows naming the tools instead.

`search_web`, `fetch_url` and `task` are matched like a command line, against
the URL or the query. `https://internal.example.com/*` covers the whole site,
because `*` crosses `/` there.

A pattern that will not compile **matches nothing**, not everything. Both
readings are defensible for a `deny` and only one of them is defensible for
an `allow`. The form refuses a bad pattern when you add it, so this only
arises for a row written by an older version.

---

## The built-in floor

The one place the design says *no* rather than *ask*, and the one thing no
rule at any level can re-open.

**Refused to every path tool, at any depth:**

- anything named `.env…` — `.env`, `.env.local`, `.env.production`
- `id_rsa…`, `id_ed25519…`, `credentials…`
- `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.keystore`
- anything inside `.figy/`, the app's own folder for a project

**Not refused — these are templates, and they are committed on purpose:**

- `.env.example`, `.env.sample`, `.env.template`, `.env.dist`
- `example.env`, `config/.env.example`, `certs/server.pem.example`

The carve-out is any dot-separated *part* of the filename being `example`,
`sample`, `template` or `dist`. By part rather than by suffix, so all the
spellings people actually use read the same way. It is a whole word, so
`.env.examples-old` and `.env.distributed` are still refused.

`.env.example` matters more than it looks: it is the one file that says what
a project expects without saying any of it, and an agent that cannot read it
does not know what to configure, or add a variable to when it adds one to the
code.

### Why `grep` is special

`grep` is the only tool the floor cannot check by its argument — it is given
a regex, not a path, and it opens whatever the walk reaches. Hidden and
ignored files are already skipped, which covers `.env`. But a
`credentials.json` somebody committed is neither hidden nor ignored, and a
hit is a matched *line*. So the floor is applied inside the walk, per file, in
`tools/grep.rs`.

### What the floor does not cover

`bash`. The floor reads a path, and deliberately does not read a command line
as one — it would have to refuse `grep -r SECRET .`. That is the right call
there and it leaves the obvious way in, which is what the starting rules below
exist to close.

---

## What a new installation starts with

Four global rules, written once, the first time the store is opened. All of
them are `bash`, because the file tools are already covered by the floor.

| | Pattern | Why |
|---|---|---|
| Never | `*.env*` | The shell route to the file the floor protects — `cat`, `cp`, `curl -T` |
| Never | `*{id_rsa,id_ed25519,.pem,.key,.p12,.pfx,.keystore}*` | Private keys and certificates, the same list |
| Never | `*.figy/*` | The app's own folder, where configuration lives |
| Always ask | `*rm -rf*` | A recursive delete does not go to the trash |

**A rule you delete stays deleted.** The seed is recorded under a versioned
name in a `permission_seeds` table, in the same transaction as the rows. A
default that comes back every launch is not a default, it is a setting that
will not stay changed.

The first row is blunter than the floor it mirrors: because a bash pattern
matches the whole command line and globs have no negation, it also stops
`cat .env.example`, which `read` allows. The note on the row says so. Delete
it if it gets in your way.

---

## Where things are

| | |
|---|---|
| **Project rules** | `/permissions` in the agent window, or the panel's permissions dialog |
| **Global rules** | Settings → Agent → Permissions |
| **Stored in** | `figy-agent.db`, in the app data directory, table `permissions` |
| **Scope column** | the project's absolute root path, or the literal word `global` |
| **Code** | `src-tauri/src/agent/permissions.rs`; enforced in `agent/session.rs` |
| **UI** | `src/components/FigyCode/FigyPermissions.tsx`, one editor used by both screens |

A root cannot be called `global`, so the two can never collide.

Rules live in SQLite rather than beside `FIGY.md` because they are edited from
two screens and read on every tool call: what matters is that there is exactly
one copy and that writing to it is atomic, not that it is diffable. The
project's *instructions* are a different matter and stay in `FIGY.md`,
precisely so they show up in `git log`.

If the store cannot be opened, a window behaves like one with no rules
written — which is how it behaved before they existed. The floor is in code
and survives even that.

---

## Recipes

**Keep the agent out of a folder entirely**

```
Never   *       vendor/**
```

`*` as the tool covers reads, writes, greps and listings in one row.

**Let it run your test script without a card, but nothing else**

```
Always ask  bash  *
Don't ask   bash  npm run test*
```

…except that these are the same level, and deny-beats-ask-beats-allow only
applies between the three. `ask` and `allow` both matching means `ask` wins.
So put the `ask` in the global list and the `allow` in the project — the
project has the last word.

**Get asked before anything leaves the machine**

```
Always ask  fetch_url    *
Always ask  search_web   *
```

**Be told when it reads something sensitive, without refusing it**

```
Always ask  read  **/migrations/**
```

`ask` on a `read` is the only way to see a card for one: reads are allowed in
every mode by design, because a card on every file read is a card nobody
looks at.

---

## Troubleshooting

**"My rule did not fire."** Three things, in order of likelihood:

1. The project has a rule about the same call. Check `/permissions` before
   Settings — the project wins outright.
2. The pattern is a path pattern and the path is deeper than one level.
   `*.pem` is not `**/*.pem`.
3. The tool is not the one you think. A command that reads a file is `bash`,
   not `read`, and is matched against the whole command line.

**"It refused something harmless."** If the reason mentions credentials or
`.figy/`, that is the floor and no rule will open it — paste the file in by
hand instead, which is a decision made per file, in the moment. Otherwise it
is a row in one of the two lists, and the refusal names which list to look in.

**"It asked me about a read."** Something has an `ask` rule on it. Reads are
otherwise silent in every mode.

**"A starting rule is in my way."** Delete it. It will not come back.
