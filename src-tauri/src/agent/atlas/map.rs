//! The project card: what this repository is, in about a hundred tokens.
//!
//! A model that opens a session knowing nothing spends its first two or three
//! turns finding out — `ls`, `ls` again, `read package.json`, `glob **/*.rs`.
//! Those turns cost more than this card does and produce a worse answer,
//! because each one is a round trip and none of them sees the whole shape at
//! once.
//!
//! ## Generated, never written
//!
//! Every line here comes from something the repository already declares: the
//! file list from the same walker the scanner uses, the languages from
//! extensions, the build commands from the manifests that declare them.
//! Nothing is summarised by a model, and `FIGY-ATLAS.md` is blunt about why:
//!
//! > A 5,000-file repository is 5,000 *completion* calls before anybody has
//! > asked a question — hundreds of times the price of embedding the same
//! > repo — repeated on every rebuild, producing unreviewed prose the agent
//! > will quote back as fact.
//!
//! A generated card costs nothing and cannot hallucinate. It can be *stale*,
//! which is a different and much better problem: it is wrong in ways a `read`
//! immediately corrects, rather than wrong in ways that sound right.
//!
//! ## Two pieces, and the split is the whole design
//!
//! The task list asked for one block containing both the project's shape and
//! a line reading `indexed 4 min ago`. Those cannot live together, and the
//! reason is the rule the whole agent is built on: **the frozen prefix may
//! not contain anything that moves.** Order on the wire is
//! `tools → system → messages`, caching is a prefix match, and "4 min ago" is
//! a different string every minute. Put it in the system prompt and every
//! turn pays full price for the entire prefix.
//!
//! So:
//!
//! - [`card`] is **structural and frozen** — languages, layout, manifests.
//!   It goes in the system prompt beside `FIGY.md` and is built once.
//! - [`status`] is **volatile** — how many symbols, how fresh, or how far
//!   through a scan. It rides in the first user message, past the
//!   breakpoint, where changing it costs one message instead of a session.
//!
//! This is the same arrangement the git branch line uses, for the same
//! reason. `session.rs` has the argument in full.

use std::collections::BTreeMap;
use std::path::Path;

use super::service::State;

/// What the card needs to know about a file, and nothing else.
///
/// Deliberately narrower than [`super::db::FileRow`]. The card is wanted at
/// session start, which is often *before* the first scan has finished, so it
/// has to be buildable from a bare walk as well as from the database — and a
/// walk has no content hash to give. Taking the two fields that are actually
/// read means neither caller has to invent one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub lang: Option<String>,
}

impl Entry {
    /// From a path alone, working the language out from the extension.
    pub fn of(path: &str) -> Self {
        Self {
            path: path.to_string(),
            lang: super::walk::language_of(path).map(String::from),
        }
    }
}

/// What the card may cost, in tokens.
///
/// Enforced in [`card`] by building sections in priority order and stopping,
/// not by whoever writes the next section remembering to be brief. Six
/// hundred is about a tenth of the tool registry and roughly what two `ls`
/// calls would cost — the thing it replaces.
pub const MAX_TOKENS: usize = 600;

/// How many languages and directories are worth naming.
///
/// The long tail of a repository is not informative: the twelfth language by
/// file count is three `.yml` files in a CI directory, and a model does not
/// plan differently for knowing it.
const TOP_LANGUAGES: usize = 8;
const TOP_DIRECTORIES: usize = 8;

/// The structural half: what this repository is made of.
///
/// Deterministic for a given input — the same files produce the same bytes,
/// byte for byte, every time. That is not a nicety; it is what lets this sit
/// in the cached prefix at all.
pub fn card(root: &Path, files: &[Entry]) -> String {
    if files.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(512);
    out.push_str("## This project\n\n");
    out.push_str(&format!(
        "{} — {} files.\n",
        name_of(root),
        thousands(files.len())
    ));

    // In priority order, each section skipped rather than truncated if it
    // would not fit. Half a directory listing is worse than none: the model
    // cannot tell a short list from a cut one.
    let sections = [
        ("Languages", languages(files)),
        ("Layout", directories(files)),
        ("Build", manifests(root)),
    ];

    for (label, body) in sections {
        let Some(body) = body else { continue };
        let line = format!("{label:<12}{body}\n");
        if approx_tokens(&out) + approx_tokens(&line) > MAX_TOKENS {
            break;
        }
        out.push_str(&line);
    }

    out
}

/// The volatile half: how current the index is, right now.
///
/// Never in the frozen block. See the module docs — this string changes
/// every minute by design, and that is exactly what must not go in a cache
/// prefix.
pub fn status(state: &State) -> String {
    match state {
        State::Cold => "atlas: not indexed yet".to_string(),
        State::Indexing { .. } => match state.percent() {
            Some(percent) => format!("atlas: building, {percent}%"),
            None => "atlas: building".to_string(),
        },
        State::Failed(why) => format!("atlas: unavailable ({why})"),
        State::Ready { files, symbols, .. } => {
            let age = state
                .age()
                .map(|age| ago(age.as_secs()))
                .unwrap_or_else(|| "just now".into());
            format!(
                "atlas: {} files · {} symbols · indexed {age}",
                thousands(*files),
                thousands(*symbols)
            )
        }
    }
}

/// `4 min ago`, and deliberately coarse.
///
/// Rounded to the unit rather than reported exactly, because this string is
/// re-sent on every turn: a value that changes every second would make the
/// first user message a different message every time, and the point of
/// putting it there was to pay for one message rather than a whole prefix.
fn ago(seconds: u64) -> String {
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=86_399 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86_400),
    }
}

/// The project's name, which is its directory's name.
///
/// Not read from a manifest. A repository with a `package.json` named
/// `@acme/web-internal` is still "the acme-web folder" to the person working
/// in it, and the folder name is the one thing every project has.
fn name_of(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this repository".to_string())
}

/// `rust 198 · typescript 142 · tsx 48`
fn languages(files: &[Entry]) -> Option<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        if let Some(lang) = &file.lang {
            *counts.entry(lang.as_str()).or_default() += 1;
        }
    }
    ranked(counts, TOP_LANGUAGES)
}

/// `src-tauri/src 198 · src 202 · docs 41`
///
/// Two levels deep, not one. One level on this repository gives `src 202` and
/// `src-tauri 212`, which says nothing a glance at the root would not; two
/// gives `src-tauri/src` and `src/services`, which is where the code is.
fn directories(files: &[Entry]) -> Option<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        let Some(directory) = two_levels(&file.path) else {
            continue;
        };
        *counts.entry(directory).or_default() += 1;
    }
    ranked(counts, TOP_DIRECTORIES)
}

/// `src/agent/atlas/map.rs` → `src/agent`; `README.md` → `None`.
fn two_levels(path: &str) -> Option<&str> {
    let first = path.find('/')?;
    match path[first + 1..].find('/') {
        Some(second) => Some(&path[..first + 1 + second]),
        // One level deep: the directory is the whole of it.
        None => Some(&path[..first]),
    }
}

/// The top `limit` by count, then by name — a total order, so the output is
/// identical between runs and the cache holds.
fn ranked(counts: BTreeMap<&str, usize>, limit: usize) -> Option<String> {
    if counts.is_empty() {
        return None;
    }
    let mut ranked: Vec<(&str, usize)> = counts.into_iter().collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(right.0)));

    Some(
        ranked
            .into_iter()
            .take(limit)
            .map(|(what, count)| format!("{what} {count}"))
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

/// What the project's own manifests say it is built with.
///
/// Only what is **declared**, which is the whole rule for this section. The
/// temptation is to guess an entry point from a filename — `src/main.rs`
/// exists, so that must be it — and a guess in the frozen prefix is a wrong
/// fact the model carries for the entire session without ever being told it
/// was a guess. If no manifest declares it, the line is simply absent.
fn manifests(root: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();

    if let Some(scripts) = npm_scripts(root) {
        parts.push(format!("npm: {scripts}"));
    }

    /*
      Looked for at the root *and* one level under it.

      Root-only was the first version and it was wrong on the very first
      repository it met: this one is a Tauri app, so `package.json` is at the
      top and `Cargo.toml` is in `src-tauri/`. The card said "npm" and not a
      word about Rust, in a project that is half Rust. A frontend at the root
      with its backend in a subdirectory is one of the most common shapes
      there is.

      One level, not a recursive search. Deeper than that and a monorepo
      with forty packages fills the card with forty identical entries.
    */
    for (directory, label) in manifest_roots(root) {
        let shown = match directory.as_str() {
            "" => label.to_string(),
            under => format!("{label} ({under})"),
        };
        if !parts.contains(&shown) {
            parts.push(shown);
        }
    }

    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The build tools declared at the root and one level under it, as
/// `(directory, label)` with an empty directory meaning the root.
fn manifest_roots(root: &Path) -> Vec<(String, &'static str)> {
    const MANIFESTS: &[(&str, &str)] = &[
        ("Cargo.toml", "cargo"),
        ("go.mod", "go"),
        ("pyproject.toml", "python"),
        ("requirements.txt", "pip"),
        ("Gemfile", "bundler"),
        ("pom.xml", "maven"),
        ("build.gradle", "gradle"),
        ("composer.json", "composer"),
    ];

    let mut found: Vec<(String, &'static str)> = Vec::new();
    let look = |directory: &Path, name: String, found: &mut Vec<(String, &'static str)>| {
        for (file, label) in MANIFESTS {
            if directory.join(file).is_file() {
                found.push((name.clone(), label));
            }
        }
    };

    look(root, String::new(), &mut found);

    let Ok(entries) = std::fs::read_dir(root) else {
        return found;
    };
    // Sorted, because `read_dir` order is the filesystem's and this string
    // goes in a cache prefix that has to be byte-identical between runs.
    let mut children: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    children.sort();

    for child in children {
        let Some(name) = child.file_name().map(|name| name.to_string_lossy().to_string()) else {
            continue;
        };
        // The places a manifest exists but means nothing: somebody else's
        // dependencies, and our own build output.
        if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "vendor" | "dist" | "build") {
            continue;
        }
        look(&child, name, &mut found);
    }

    found
}

/// The script names from `package.json`, in the order the file lists them.
///
/// Names only, never the command bodies. `"build": "tsc && vite build"` is
/// the maintainer's business; what the model needs to know is that
/// `npm run build` is a thing it may run, and the body would triple the cost
/// of this line for nothing.
fn npm_scripts(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("package.json")).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&text).ok()?;
    let scripts = parsed.get("scripts")?.as_object()?;
    if scripts.is_empty() {
        return None;
    }
    /*
      Lifecycle hooks are dropped, and this repository is why.

      npm runs `prebuild` before `build` and `postinstall` after `install`,
      by itself. Listing them tells the model that `npm run prebuild` is a
      thing to do, which it is not — it is an implementation detail of
      `build`. The card said "build, dev, postinstall, prebuild, predev,
      preview, tauri, test" and three of those eight were noise.

      Only dropped when the thing they hook exists — either another script
      in this same file, or one of npm's own lifecycle events. A script
      genuinely called `preview` or `prefetch` survives, because there is no
      `view` or `fetch` for it to be hooking.

      `postinstall` is the one that needs the second half: it hooks
      `npm install`, which is npm's, not a script in the file. The first
      version of this rule let it through for exactly that reason.
    */
    const NPM_LIFECYCLE: &[&str] = &[
        "install", "uninstall", "pack", "publish", "restart", "start", "stop", "test", "version",
        "shrinkwrap", "prepare",
    ];

    let names: Vec<&str> = scripts
        .keys()
        .map(String::as_str)
        .filter(|name| {
            !["pre", "post"].iter().any(|hook| {
                name.strip_prefix(hook).is_some_and(|hooked| {
                    scripts.contains_key(hooked) || NPM_LIFECYCLE.contains(&hooked)
                })
            })
        })
        // Capped: a repository with sixty scripts would otherwise spend the
        // card's whole budget listing them.
        .take(12)
        .collect();

    (!names.is_empty()).then(|| names.join(", "))
}

fn approx_tokens(text: &str) -> usize {
    crate::agent::tools::output::approx_tokens(text)
}

/// `5242` → `5,242`. The card is read by a person as often as by a model.
pub(crate) fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn file(path: &str) -> Entry {
        Entry::of(path)
    }

    fn sample() -> Vec<Entry> {
        let mut files: Vec<Entry> = vec![
            file("src/main.tsx"),
            file("src/services/session.ts"),
            file("src/services/lsp.ts"),
            file("src-tauri/src/main.rs"),
            file("src-tauri/src/agent/mod.rs"),
            file("src-tauri/src/agent/atlas/map.rs"),
            file("docs/TOOLS.md"),
            file("README.md"),
        ];
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("figy-atlas-map-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn the_card_names_the_project_its_languages_and_its_layout() {
        let card = card(&scratch("shape"), &sample());

        assert!(card.contains("figy-atlas-map-shape"), "{card}");
        assert!(card.contains("8 files"), "{card}");
        assert!(card.contains("rust 3"), "{card}");
        assert!(card.contains("src-tauri/src"), "{card}");
    }

    #[test]
    fn the_same_files_produce_the_same_bytes_every_time() {
        // The property the cache rests on. A `HashMap` iteration order, a
        // timestamp or an unstable sort anywhere in here and the system
        // prompt differs between two sessions that are otherwise identical
        // — and nobody would notice except on the bill.
        let root = scratch("stable");
        let once = card(&root, &sample());
        for _ in 0..20 {
            assert_eq!(card(&root, &sample()), once);
        }
    }

    #[test]
    fn ties_are_broken_by_name_so_the_order_never_wobbles() {
        // Two languages with the same count must come out in the same order
        // every run. Sorting by count alone leaves them in whatever order
        // the map yielded, which is stable within a build and not across
        // one — the worst kind of bug to find on a bill.
        let files = vec![file("a.rs"), file("b.py"), file("c.go"), file("d.ts")];
        let ranked = languages(&files).unwrap();
        assert_eq!(ranked, "go 1 · python 1 · rust 1 · typescript 1");
    }

    #[test]
    fn nothing_in_the_frozen_card_moves() {
        /*
          The cache-prefix guard, and the one most likely to catch a mistake
          that is otherwise invisible — a card with a timestamp in it costs
          a full prefix on every turn of every session, and nothing on
          screen ever says so.

          It checks for the shapes a volatile value takes rather than for a
          specific string, because the next person to add a line here will
          not have read this comment.
        */
        let card = card(&scratch("frozen"), &sample());
        for moving in ["ago", "%", "building", "just now", "indexed", ":"] {
            assert!(
                !card.contains(moving),
                "{moving:?} is in the frozen card: {card}"
            );
        }
    }

    #[test]
    fn the_cap_holds_on_a_fifty_thousand_file_monorepo() {
        let mut files: Vec<Entry> = Vec::with_capacity(50_000);
        for n in 0..50_000 {
            // Spread across many directories and every language the walker
            // knows, so both lists have a long tail to be cut off.
            let extension = ["rs", "ts", "tsx", "py", "go", "java", "rb", "css", "md"][n % 9];
            files.push(file(&format!(
                "package{}/module{}/sub{}/file{n}.{extension}",
                n % 400,
                n % 70,
                n % 11
            )));
        }

        let card = card(&scratch("monorepo"), &files);
        let tokens = approx_tokens(&card);
        assert!(tokens <= MAX_TOKENS, "the card is {tokens} tokens:\n{card}");
        // And it still says something useful rather than being cut to a stub.
        assert!(card.contains("50,000 files"), "{card}");
        assert!(card.contains("rust"), "{card}");
    }

    #[test]
    fn a_project_with_no_files_has_no_card_rather_than_an_empty_heading() {
        assert!(card(&scratch("nothing"), &[]).is_empty());
    }

    #[test]
    fn build_commands_come_from_the_manifest_and_are_absent_when_it_is() {
        let root = scratch("manifests");
        assert_eq!(manifests(&root), None, "nothing is declared, so nothing is said");

        std::fs::write(
            root.join("package.json"),
            r#"{"scripts": {"dev": "vite", "test": "node x.mjs"}}"#,
        )
        .unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();

        let said = manifests(&root).unwrap();
        assert!(said.contains("npm: dev, test"), "{said}");
        assert!(said.contains("cargo"), "{said}");
        // The command bodies are the maintainer's business and would triple
        // the cost of the line.
        assert!(!said.contains("vite"), "{said}");
    }

    #[test]
    fn a_manifest_one_level_down_is_found_and_named() {
        /*
          Found by running the card against this repository, which is a Tauri
          app: `package.json` at the top, `Cargo.toml` in `src-tauri/`. The
          root-only version said "npm" and nothing about Rust, in a project
          that is half Rust.
        */
        let root = scratch("nested");
        std::fs::write(root.join("package.json"), r#"{"scripts":{"dev":"vite"}}"#).unwrap();
        std::fs::create_dir_all(root.join("src-tauri")).unwrap();
        std::fs::write(root.join("src-tauri/Cargo.toml"), "[package]\n").unwrap();

        let said = manifests(&root).unwrap();
        assert!(said.contains("cargo (src-tauri)"), "{said}");
    }

    #[test]
    fn somebody_elses_dependencies_are_not_this_project_s_build() {
        // `node_modules` and `target` are full of manifests. None of them
        // says anything about how *this* project is built.
        let root = scratch("vendored");
        for directory in ["node_modules", "target", ".cache", "vendor"] {
            std::fs::create_dir_all(root.join(directory)).unwrap();
            std::fs::write(root.join(directory).join("Cargo.toml"), "[package]\n").unwrap();
        }
        assert_eq!(manifests(&root), None, "vendored manifests were counted");
    }

    #[test]
    fn npm_lifecycle_hooks_are_not_things_to_run() {
        /*
          Also found on this repository. npm runs `prebuild` before `build`
          by itself; telling the model `npm run prebuild` is a thing to do
          is telling it something untrue.
        */
        let root = scratch("hooks");
        std::fs::write(
            root.join("package.json"),
            r#"{"scripts": {
                 "build": "tsc", "prebuild": "node x.mjs", "postinstall": "node y.mjs",
                 "dev": "vite", "preview": "vite preview"
               }}"#,
        )
        .unwrap();

        let scripts = npm_scripts(&root).unwrap();
        assert!(!scripts.contains("prebuild"), "{scripts}");
        // Hooks `npm install`, which is npm's own lifecycle and not a script
        // in this file — the case the first version of the rule let through.
        assert!(!scripts.contains("postinstall"), "{scripts}");
        assert!(scripts.contains("build"), "{scripts}");
        // `preview` only looks like a hook. There is no `view` script, so it
        // is a real command and must survive.
        assert!(scripts.contains("preview"), "{scripts}");
    }

    #[test]
    fn the_order_of_the_manifest_line_does_not_depend_on_the_filesystem() {
        // `read_dir` yields in whatever order the filesystem feels like, and
        // this string goes in a cache prefix.
        let root = scratch("manifest-order");
        for directory in ["zeta", "alpha", "mid"] {
            std::fs::create_dir_all(root.join(directory)).unwrap();
            std::fs::write(root.join(directory).join("go.mod"), "module x\n").unwrap();
        }

        let once = manifests(&root).unwrap();
        for _ in 0..20 {
            assert_eq!(manifests(&root).unwrap(), once);
        }
        assert!(once.starts_with("go (alpha)"), "{once}");
    }

    #[test]
    fn a_broken_package_json_costs_the_line_and_not_the_card() {
        let root = scratch("broken-json");
        std::fs::write(root.join("package.json"), "{ this is not json").unwrap();

        assert_eq!(npm_scripts(&root), None);
        // And the card still builds.
        assert!(card(&root, &sample()).contains("Languages"));
    }

    #[test]
    fn the_volatile_line_says_which_of_the_four_states_it_is_in() {
        assert_eq!(status(&State::Cold), "atlas: not indexed yet");
        assert_eq!(
            status(&State::Indexing { done: 38, total: 100 }),
            "atlas: building, 38%"
        );
        assert!(status(&State::Failed("no disk".into())).contains("no disk"));

        let ready = State::Ready {
            files: 1204,
            symbols: 18330,
            at: Instant::now(),
        };
        let said = status(&ready);
        assert!(said.contains("1,204 files"), "{said}");
        assert!(said.contains("18,330 symbols"), "{said}");
        assert!(said.contains("just now"), "{said}");
    }

    #[test]
    fn freshness_is_rounded_so_the_first_message_does_not_change_every_second() {
        assert_eq!(ago(0), "just now");
        assert_eq!(ago(59), "just now");
        assert_eq!(ago(60), "1 min ago");
        assert_eq!(ago(245), "4 min ago");
        assert_eq!(ago(7200), "2 h ago");
        assert_eq!(ago(90_000), "1 d ago");

        // The property that matters: a whole minute of elapsed time is one
        // string. A value that moved every second would make the first user
        // message a different message on every turn.
        let a = State::Ready {
            files: 1,
            symbols: 1,
            at: Instant::now() - Duration::from_secs(301),
        };
        let b = State::Ready {
            files: 1,
            symbols: 1,
            at: Instant::now() - Duration::from_secs(359),
        };
        assert_eq!(status(&a), status(&b));
    }

    #[test]
    fn a_directory_two_levels_down_is_named_by_two_levels() {
        assert_eq!(two_levels("src/agent/atlas/map.rs"), Some("src/agent"));
        assert_eq!(two_levels("src/main.rs"), Some("src"));
        assert_eq!(two_levels("README.md"), None);
    }

    #[test]
    fn counts_are_written_the_way_somebody_would_say_them() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(18330), "18,330");
        assert_eq!(thousands(1234567), "1,234,567");
    }
}
