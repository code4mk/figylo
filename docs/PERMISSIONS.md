# Permissions — telling the agent what it may touch

The agent asks before it changes anything. That is fine for an afternoon and
tiring by the second week, so you can write the answer down once instead.

A **rule** is three things: a tool, a pattern, and what should happen.

> **Never** · `bash` · `*git push*` — refuse every push, in every mode.

Rules outlive the session, the window and the app. This guide is how to write
good ones.

---

## Where to write them

There are two lists, and which one you want depends on how far you mean it to
reach.

| | Where | Reaches |
|---|---|---|
| **This project** | `/permissions` in the agent, or the panel's permissions button | Only the folder that's open |
| **Everywhere** | Settings → Agent → Permissions | Every project, unless that project says otherwise |

**The project list wins.** If a project has a rule about a call, the global
list isn't consulted for it at all. That's deliberate: it means you can lock
things down globally and then let one repository you trust be *looser*, rather
than being stuck with "strictest everywhere".

---

## Adding one

1. Open the list you want — `/permissions` for this project, Settings for
   everywhere.
2. Pick **what should happen**.
3. Pick **the tool**.
4. Type **the pattern**.
5. **Add**.

It takes effect on the next tool call. There's no save button and nothing to
restart.

### What should happen

| | What it does |
|---|---|
| **Never** | Refused, always. The agent is told why, and told to ask you. |
| **Always ask** | Puts a card up — even for reading, which normally never asks. |
| **Don't ask** | No card. |

**"Don't ask" is not "do it anyway."** It means *stop checking with me*, not
*ignore the mode I'm in*. In plan mode nothing gets written no matter what
your rules say. The mode is a decision you're making right now; a rule is one
you made in August.

### Which tool

Pick the tool that actually does the thing, which isn't always the obvious one:

| You want to stop… | The tool is |
|---|---|
| reading a file | `read` |
| changing a file | `write`, `edit` |
| deleting or renaming | `delete`, `move` |
| finding files or text | `ls`, `glob`, `grep` |
| **running a command — including one that reads a file** | `bash` |
| going online | `fetch_url`, `search_web` |
| spawning a sub-agent | `task` |

`cat secrets.txt` is a **`bash`** call, not a `read`. This catches everybody
once.

`*` means every tool. Handy for "stay out of this folder entirely".

---

## Writing the pattern

Patterns are globs — the `*.ts` kind. The catch is that **they're matched
against different things** depending on the tool, and that's where almost
every rule that doesn't fire goes wrong.

### For file tools

Matched against the path. **`*` stays inside one folder. `**` goes all the way
down.**

| Pattern | Matches | Doesn't match |
|---|---|---|
| `*.pem` | `server.pem` | `certs/server.pem` |
| `**/*.pem` | both of those | |
| `src/**` | `src/a.ts`, `src/deep/b.ts` | `app/src/a.ts` |
| `**/secrets/**` | a `secrets/` folder at any depth | |

> **If a rule isn't firing, this is usually why.** `*.pem` is not `**/*.pem`.
> When in doubt, start with `**/`.

You can write paths relative to the project — `src/**` works even though the
agent is really asking about `/Users/you/app/src/x.ts`. You never have to put
your home directory in a rule.

### For `bash`

Matched against **the whole command line**, and here `*` crosses everything —
slashes, spaces, all of it.

| Pattern | Catches |
|---|---|
| `git push*` | every push |
| `*rm -rf*` | a recursive delete anywhere in the command |
| `npm run test*` | the test script and whatever follows it |
| `*--force*` | anything forced |

This is a blunt instrument and it's meant to be. A command line isn't a path
and can't be taken apart reliably, so a bash rule is "does this text appear in
the command". It'll occasionally catch something innocent — delete the row
when it does.

### Shortcuts

`{a,b,c}` matches any one of them, which keeps one row instead of five:

```
*{id_rsa,id_ed25519,.pem,.key}*
```

There's **no "except"**. You can't write "deny `.env` but allow
`.env.example`" in one pattern. Where that genuinely matters, it's already
handled for you — see below.

---

## What's already protected

Some things are refused in the code, and **no rule you write can open them**:

- `.env` and anything starting with it, at any depth
- SSH keys — `id_rsa`, `id_ed25519`
- certificates and keystores — `.pem`, `.key`, `.p12`, `.pfx`, `.keystore`
- `credentials…`
- anything inside `.figy/`, where Figylo keeps what it knows about a project

**Templates are not on that list.** `.env.example`, `.env.sample`,
`.env.template`, `.env.dist` and `example.env` are read and written like any
other file. They're committed to your repository on purpose, they hold
variable names rather than values, and an agent that can't read one doesn't
know what your project needs configuring.

If you genuinely need a protected file looked at, paste it into the chat
yourself. That's a decision made once, for one file, in the moment — which is
the point.

---

## What you get out of the box

Four global rules, already written. All of them are about `bash`, because the
file tools are covered in code already and the shell is the way around that.

| | Pattern | Why |
|---|---|---|
| Never | `*.env*` | Stops `cat .env` and friends |
| Never | `*{id_rsa,id_ed25519,.pem,.key,.p12,.pfx,.keystore}*` | Keys and certificates, same idea |
| Never | `*.figy/*` | Figylo's own folder |
| Always ask | `*rm -rf*` | Recursive deletes don't go to the trash |

**Delete any of them you don't want.** They won't come back. The first one is
blunter than the code it mirrors — because it matches the whole command line,
it also stops `cat .env.example`, which `read` allows. If that bothers you,
remove the row.

---

## Recipes

**Keep it out of a folder entirely**

```
Never · *  · vendor/**
```

One row covers reading, writing, searching and listing.

**Never let it push**

```
Never · bash · *git push*
```

**Ask before anything leaves your machine**

```
Always ask · fetch_url  · *
Always ask · search_web · *
```

**Be told when it reads something sensitive, without blocking it**

```
Always ask · read · **/migrations/**
```

An `ask` rule is the only way to see a card for a read — reads are silent in
every mode otherwise, because a card on every file read is a card you'd stop
reading.

**Let one repository run its own test script without asking**

In **Settings**:

```
Always ask · bash · *
```

In that project's **`/permissions`**:

```
Don't ask · bash · npm run test*
```

Both have to be in different lists. Put them in the same one and the stricter
of the two wins — see below.

---

## Two rules both match. Now what?

**In the same list, the strictest wins.** Never beats Always ask beats Don't
ask. There's no ordering and no "the last one wins" — a list where the answer
depends on the order is a list you can't read.

So this does **not** work:

```
Never     · read · **          ← refuses everything
Don't ask · read · docs/**     ← does NOT bring docs/ back
```

Put the broad rule in Settings and the exception in the project. The project
has the last word, and that's what the two lists are for.

---

## When something doesn't work

**My rule isn't firing.** Three things, likeliest first:

1. **The project has a rule about it.** Check `/permissions` before Settings.
   The project wins outright, and the global list isn't even looked at.
2. **The pattern is only one level deep.** `*.pem` isn't `**/*.pem`.
3. **It's a different tool than you thought.** A command that reads a file is
   `bash`, and it's matched against the whole command line.

**It refused something harmless.** Read the refusal. If it mentions
credentials or `.figy/`, that's built into the code and no rule will open it.
Otherwise it's a row in one of your two lists, and the message says which.

**It asked me about reading a file.** Something has an **Always ask** rule on
it. Nothing else makes a read ask.

**One of the built-in rules is in my way.** Delete it. It stays deleted.

**I'm in plan mode and my "Don't ask" rule is being ignored.** Working as
intended — see [What should happen](#what-should-happen).

---

## Where they're kept

In `figy-agent.db` in Figylo's app data folder, alongside your conversations.
Project rules are filed under the project's path, global ones under the word
`global`. They survive updates. Nothing is sent anywhere.

---

If you want the reasoning behind any of this — why the layers are ordered the
way they are, why the floor can't be switched off — it's in
[figy-harness-plan/PERMISSIONS.md](figy-harness-plan/PERMISSIONS.md).
