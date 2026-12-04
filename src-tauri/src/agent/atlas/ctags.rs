//! Universal Ctags, for the languages no grammar covers.
//!
//! [`super::parse`] compiles in seven grammars and says, honestly, that
//! nothing is lost when a language is absent: the file is still walked,
//! hashed and chunked into windows. True, and it leaves a gap worth
//! closing. A Ruby, PHP, Java, C, C#, Swift, Kotlin, Lua or shell project
//! is indexed today with **zero symbols** — searchable by its text and
//! invisible to `atlas_symbol`, which is the tool somebody reaches for
//! first. Ctags has read those languages for thirty years.
//!
//! ## What it is allowed to touch, and what it is not
//!
//! **Symbols only. Never chunks.** A chunk's id is `sha256(path ‖ symbol ‖
//! line ‖ text)` and it is the primary key in Milvus, shared by everyone
//! indexing the same repository. If ctags could move a chunk boundary then
//! a machine with ctags installed and a machine without would produce
//! different ids for identical files, and the two would quietly write
//! rival rows into the same collection for ever. Symbols live in the local
//! SQLite index and nowhere else, so a machine without ctags simply has
//! fewer of them. That is a degradation; the other would be corruption.
//!
//! For the same reason the presence of ctags is deliberately **not** part
//! of [`super::parse::GRAMMAR_VERSION`]. A version that varied per machine
//! would have two people on one repository invalidating each other's index
//! on every pull.
//!
//! ## Everything it can do is asked, never assumed
//!
//! The `ctags` on `PATH` is very often not this program. macOS ships BSD
//! ctags at `/usr/bin/ctags`, which rejects `--version` outright; many
//! Linux images ship Exuberant Ctags, which accepts it and then answers
//! `--output-format=json` with its own unrelated format — the worse of the
//! two failures, because it parses as nothing and reports no error. And
//! Universal Ctags itself only emits JSON when it was built against
//! libjansson, which a surprising number of distribution builds were not.
//!
//! So three questions are asked of the binary before a single file is
//! handed to it, and the answers are what decide:
//!
//! 1. `--version` — is this Universal Ctags?
//! 2. `--list-features` — was JSON compiled in?
//! 3. `--list-maps` — **which extensions does *this build* handle?**
//! 4. `--list-fields` — **which fields can *this build* be asked for?**
//!    Upstream says plainly that the letters differ between releases and
//!    that this is the way to find out, so the `--fields=` argument is
//!    assembled from the answer rather than written here. A letter this
//!    build does not know is not a missing field: it is a fatal argument
//!    error, once per batch, on every scan, with nothing in the log.
//! 5. And then the real invocation, on a file whose contents we wrote, to
//!    see a tag come back. Four correct answers and a wrong flag still
//!    produce silence, and silence is indistinguishable from a repository
//!    with no symbols in it.
//!
//! The middle two have the rule behind them. What a ctags supports
//! depends on its version and its build options, and a list written here
//! would be a guess about somebody else's installation that goes stale
//! without ever saying so. Ask the program.
//!
//! ## And it cannot wedge a scan
//!
//! It is a third-party binary spawned inside the indexing loop, so it runs
//! under a watchdog that kills it at [`TIMEOUT`]. A scan that cannot
//! finish because somebody's ctags met a file it did not like would be a
//! far worse bug than the missing symbols this module exists to supply.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::parse::Symbol;

/// How long one batch gets before it is killed.
pub const TIMEOUT: Duration = Duration::from_secs(20);

/// Files per invocation. A bound on how much work one spawn can be asked
/// to do, and therefore on how much the watchdog can throw away.
pub const PER_BATCH: usize = 256;

/// The most symbols one file may contribute.
///
/// A generated or minified file can carry tens of thousands of tags, and
/// the symbol index is meant to answer "where is this declared" rather
/// than to hold every identifier in the repository.
pub const PER_FILE: usize = 2_000;

/// What ctags calls a thing, and what this index calls it.
///
/// An allowlist, and that is two decisions in one. It normalises onto the
/// vocabulary `atlas_symbol` publishes in its schema — a kind outside that
/// list is a value the tool says cannot occur. And it filters: ctags emits
/// tags for local variables, parameters, labels, Makefile targets and
/// JSON object keys, none of which anybody searches for by name, all of
/// which would bury the declarations that they do.
///
/// Anything not here is dropped, on purpose and quietly.
const KINDS: &[(&str, &str)] = &[
    // -- declarations ---------------------------------------------------
    ("function", "function"),
    ("func", "function"),
    ("subroutine", "function"),
    ("procedure", "function"),
    ("method", "method"),
    ("singletonMethod", "method"),
    ("class", "class"),
    ("struct", "struct"),
    ("record", "struct"),
    ("enum", "enum"),
    ("enumerator", "const"),
    ("interface", "interface"),
    ("protocol", "interface"),
    ("trait", "trait"),
    ("typedef", "type"),
    ("type", "type"),
    ("alias", "type"),
    ("union", "type"),
    ("module", "module"),
    ("namespace", "module"),
    ("package", "module"),
    ("constant", "const"),
    ("const", "const"),
    ("macro", "macro"),
    ("define", "macro"),
];

/// Languages whose tags are not declarations, by name as ctags reports it.
///
/// This is a policy, not a guess about the program — the rule everywhere
/// else here is to ask ctags what it can do, and this is instead a
/// decision about what belongs in a symbol index.
///
/// CSS is the one that forces it. Ctags reports a selector with kind
/// `class`, which collides exactly with Java's and Ruby's, so a
/// stylesheet would file a thousand `.figy-*` rules as classes and bury
/// every real one: in this repository `styles.css` alone would be a fifth
/// of the symbol table, matching any query containing "panel" or "row".
/// Markdown headings, JSON keys and YAML keys are the same shape of
/// problem with less volume.
///
/// None of it is lost — these files are chunked and searchable as text,
/// which is the right way to find a heading or a selector. Relaxing this
/// wants evidence from the evaluation set, not a hunch.
const NOT_DECLARATIONS: &[&str] = &[
    "css", "scss", "less", "markdown", "json", "yaml", "html", "xml", "svg", "ini", "diff",
    "pod", "rst", "asciidoc", "man", "texinfo",
];

/// A ctags we have asked about itself and decided to use.
#[derive(Debug, Clone)]
pub struct Ctags {
    /// Resolved through [`crate::spawn::find_program`], so a GUI launch
    /// with a minimal `PATH` finds what a terminal would.
    program: String,
    /// Lower-case, without the dot: `rb`, `php`, `swift`.
    extensions: BTreeSet<String>,
    /// The `--fields=` argument, built from what this build offers.
    fields: String,
}

/// The fields worth having, in the order they are requested.
///
/// `n` is the only one that is not optional — a symbol with no line
/// number has nowhere to send anybody — and the probe would fail without
/// it anyway, since nothing would parse. The rest improve a symbol and
/// none of them is required to have one.
const WANTED: &[(char, &str)] = &[
    ('n', "the line"),
    ('K', "the kind's full name rather than its letter"),
    ('z', "the field names"),
    ('S', "the signature, where the language has one"),
    ('e', "the end line, where the parser knows it"),
    // The only way to tell a CSS selector's `class` from a Ruby one.
    ('l', "the language"),
];

/// The one on this machine, probed once.
///
/// `None` means there is no usable Universal Ctags here, which is the
/// ordinary case and never an error: the window chunker already guarantees
/// no file is skipped.
pub fn available() -> Option<&'static Ctags> {
    static PROBED: OnceLock<Option<Ctags>> = OnceLock::new();
    PROBED.get_or_init(Ctags::probe).as_ref()
}

impl Ctags {
    fn probe() -> Option<Self> {
        let program = crate::spawn::find_program("ctags")?
            .to_string_lossy()
            .to_string();
        Self::interrogate(program)
    }

    /// The five questions, against a named program.
    ///
    /// Split from [`Self::probe`] only so a test can put a known ctags on
    /// the other end: the whole point of this module is what happens when
    /// the program is not what it says it is, and that cannot be tested
    /// through a `PATH` lookup on whatever the machine happens to have.
    fn interrogate(program: String) -> Option<Self> {
        if !is_universal(&ask(&program, &["--version"])?) {
            return None;
        }
        if !speaks_json(&ask(&program, &["--list-features"])?) {
            return None;
        }
        let extensions = extensions_in(&ask(&program, &["--list-maps"])?);
        if extensions.is_empty() {
            return None;
        }
        let fields = fields_from(&ask(&program, &["--list-fields"])?);

        let ctags = Self {
            program,
            extensions,
            fields,
        };
        ctags.answers_properly().then_some(ctags)
    }

    /// Run the real invocation on a file we wrote, and look for the tag we
    /// know is in it.
    ///
    /// The four questions above are all answered by a `ctags` that then
    /// rejects an argument and writes nothing, and the rest of this module
    /// would read that as a repository with no symbols — for ever, on
    /// every scan, with no error anywhere. The only way to know the
    /// invocation works is to make it and look.
    fn answers_properly(&self) -> bool {
        // Written in whichever of these this build actually claims, so the
        // check never fails over a language somebody compiled out.
        const PROBES: &[(&str, &str, &str)] = &[
            ("rb", "probe.rb", "class FigyProbe\n  def figy_probe_method\n  end\nend\n"),
            ("py", "probe.py", "class FigyProbe:\n    def figy_probe_method(self):\n        pass\n"),
            ("c", "probe.c", "int figy_probe_method(void) { return 0; }\n"),
            ("js", "probe.js", "function figy_probe_method() { return 0; }\n"),
            ("sh", "probe.sh", "figy_probe_method() {\n  return 0\n}\n"),
        ];
        let Some((_, name, source)) = PROBES
            .iter()
            .find(|(extension, _, _)| self.extensions.contains(*extension))
        else {
            return false;
        };

        // Unique per call, not just per process. `available()` probes once
        // and could get away with less, but the tests below interrogate
        // several impostors at once and a shared directory means one of
        // them deleting another's probe file halfway through.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let directory = std::env::temp_dir().join(format!(
            "figy-ctags-probe-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        if std::fs::create_dir_all(&directory).is_err() {
            return false;
        }
        let answered = std::fs::write(directory.join(name), source).is_ok()
            && self
                .run(&directory, &[name.to_string()])
                .map(|output| {
                    symbols_from(&output)
                        .values()
                        .flatten()
                        .any(|symbol| symbol.name == "figy_probe_method")
                })
                .unwrap_or(false);
        let _ = std::fs::remove_dir_all(&directory);
        answered
    }

    /// Whether this build claims the file, by its extension.
    pub fn handles(&self, path: &str) -> bool {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        match name.rsplit_once('.') {
            Some((_, extension)) => self.extensions.contains(&extension.to_ascii_lowercase()),
            // An extensionless file: ctags matches those by name, which
            // `--list-maps` does not report in a form worth parsing. Left
            // to the window chunker rather than guessed at.
            None => false,
        }
    }

    pub fn extensions(&self) -> &BTreeSet<String> {
        &self.extensions
    }

    /// Symbols for these files, keyed by the path as it was passed in.
    ///
    /// Paths are repository-relative and `root` is the working directory,
    /// so what comes back out of ctags is what the index already calls
    /// them. Failure of any kind — missing binary, timeout, output that
    /// does not parse — is an empty map, because the only thing riding on
    /// it is whether some extra symbols are found.
    pub fn symbols(&self, root: &Path, paths: &[String]) -> HashMap<String, Vec<Symbol>> {
        let mut all: HashMap<String, Vec<Symbol>> = HashMap::new();
        for batch in paths.chunks(PER_BATCH) {
            let Some(output) = self.run(root, batch) else {
                continue;
            };
            for (path, symbols) in symbols_from(&output) {
                all.entry(path).or_default().extend(symbols);
            }
        }
        for symbols in all.values_mut() {
            symbols.truncate(PER_FILE);
        }
        all
    }

    fn run(&self, root: &Path, batch: &[String]) -> Option<String> {
        let mut command = crate::spawn::command(&self.program);
        command
            .current_dir(root)
            .arg("--output-format=json")
            .arg(&self.fields)
            // No qualified or reference tags: one tag per declaration.
            .arg("--extras=")
            .arg("--sort=no")
            .arg("-f")
            .arg("-")
            .args(batch)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            // Ctags reports an unreadable file on stderr and carries on.
            // Nothing here can act on that, and a pipe nobody drains is a
            // way to deadlock.
            .stderr(Stdio::null());

        let mut child = command.spawn().ok()?;
        let mut stdout = child.stdout.take()?;

        // The watchdog holds the child; this thread holds the pipe. Killing
        // from there closes the pipe, so the read below ends rather than
        // blocking for ever on a ctags that will not finish.
        let child = Arc::new(Mutex::new(child));
        let watched = Arc::clone(&child);
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let still_running = Arc::clone(&finished);
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + TIMEOUT;
            while std::time::Instant::now() < deadline {
                if still_running.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            if let Ok(mut child) = watched.lock() {
                let _ = child.kill();
            }
        });

        let mut output = String::new();
        let read = stdout.read_to_string(&mut output);
        finished.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut child) = child.lock() {
            let _ = child.wait();
        }

        // A killed ctags has written valid lines up to the point it died,
        // and those are worth keeping: the alternative is throwing away
        // two hundred good files because the last one was pathological.
        read.ok().map(|_| output)
    }
}

/// Runs the program for one short answer about itself.
fn ask(program: &str, args: &[&str]) -> Option<String> {
    let output = crate::spawn::command(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    // Not `status.success()`: BSD ctags exits non-zero *and* prints its
    // usage, and the usage is what identifies it. The classifier below
    // reads the text and decides.
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Whether this is Universal Ctags rather than one of the two programs
/// that answer to the same name.
///
/// Positive identification, not elimination. Exuberant Ctags is the
/// dangerous one — it accepts `--version`, it accepts
/// `--output-format=json`, and it answers with its own format — so a check
/// that merely ruled out BSD ctags would hand files to it and silently get
/// nothing back.
pub fn is_universal(version: &str) -> bool {
    version.contains("Universal Ctags")
}

/// Whether JSON was compiled in.
///
/// `--list-features` prints one feature per line, and `json` is present
/// only when the build found libjansson. Without it `--output-format=json`
/// is a fatal error per invocation — once per batch, on every scan.
pub fn speaks_json(features: &str) -> bool {
    features.lines().any(|line| line.trim() == "json")
}

/// The `--fields=` argument, from this build's own `--list-fields`.
///
/// The table's first column is the letter, or `-` for a field that has
/// only a name. Only letters from `WANTED` that appear are asked for:
/// upstream documents that the letters differ between releases, and an
/// unknown one is not a field quietly omitted but a fatal argument error.
///
/// An empty answer — an old build, a changed table, anything — gives
/// `--fields=+n`, which every version has had and which is the one field
/// a symbol cannot do without.
pub fn fields_from(listing: &str) -> String {
    let offered: BTreeSet<char> = listing
        .lines()
        .skip_while(|line| line.starts_with('#'))
        .filter_map(|line| {
            let first = line.split_whitespace().next()?;
            let mut chars = first.chars();
            let letter = chars.next()?;
            (chars.next().is_none() && letter.is_ascii_alphabetic()).then_some(letter)
        })
        .collect();

    let asked: String = WANTED
        .iter()
        .map(|(letter, _)| *letter)
        .filter(|letter| offered.contains(letter))
        .collect();

    if asked.is_empty() {
        return "--fields=+n".to_string();
    }
    format!("--fields=+{asked}")
}

/// The extensions this build handles, from `--list-maps`.
///
/// Each line is a language and its patterns:
///
/// ```text
/// C        *.c *.h
/// Ruby     *.rb *.ruby
/// Make     *.mak *.mk Makefile GNUmakefile
/// ```
///
/// Only `*.ext` patterns are taken. A bare name like `Makefile` is a real
/// mapping and is skipped on purpose — matching it needs the whole name,
/// and [`Ctags::handles`] answers by extension.
pub fn extensions_in(maps: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for line in maps.lines() {
        // The language name is the first field; everything after it is
        // patterns. Splitting on whitespace is enough — a language name
        // with a space in it does not exist, and a pattern never starts
        // with `*.` by accident.
        for pattern in line.split_whitespace() {
            let Some(extension) = pattern.strip_prefix("*.") else {
                continue;
            };
            if extension.is_empty() || !extension.chars().all(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            found.insert(extension.to_ascii_lowercase());
        }
    }
    found
}

/// Parse ctags' JSON lines into symbols, grouped by file.
///
/// One object per line, and a line that does not parse is skipped rather
/// than ending the batch: ctags will happily print a warning into the
/// stream on some builds, and one bad line should not cost the other two
/// hundred files.
pub fn symbols_from(output: &str) -> HashMap<String, Vec<Symbol>> {
    let mut found: HashMap<String, Vec<Symbol>> = HashMap::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(tag) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if tag.get("_type").and_then(|t| t.as_str()) != Some("tag") {
            continue;
        }
        let (Some(path), Some(name), Some(kind), Some(line_number)) = (
            tag.get("path").and_then(|v| v.as_str()),
            tag.get("name").and_then(|v| v.as_str()),
            tag.get("kind").and_then(|v| v.as_str()),
            tag.get("line").and_then(serde_json::Value::as_u64),
        ) else {
            continue;
        };
        if let Some(language) = tag.get("language").and_then(|v| v.as_str()) {
            if NOT_DECLARATIONS
                .iter()
                .any(|skipped| skipped.eq_ignore_ascii_case(language))
            {
                continue;
            }
        }
        let Some(kind) = normalise(kind) else { continue };
        if name.is_empty() || line_number == 0 {
            continue;
        }

        let line_number = line_number as u32;
        let end = tag
            .get("end")
            .and_then(serde_json::Value::as_u64)
            .map(|end| end as u32)
            .filter(|end| *end >= line_number)
            .unwrap_or(line_number);

        found
            .entry(normalise_path(path))
            .or_default()
            .push(Symbol {
                name: name.to_string(),
                kind: kind.to_string(),
                line: line_number,
                // Ctags locates a tag by line and pattern, not by column.
                // One, rather than a number invented to look precise.
                col: 1,
                end_line: end,
                parent: tag
                    .get("scope")
                    .and_then(|v| v.as_str())
                    .filter(|scope| !scope.is_empty())
                    .map(|scope| {
                        // `Foo::Bar::baz` — the immediate parent is the
                        // last part, which is what `parent` means here.
                        scope
                            .rsplit([':', '.', '\\'])
                            .next()
                            .unwrap_or(scope)
                            .to_string()
                    }),
                signature: signature_of(&tag, name),
            });
    }
    found
}

/// Ctags onto this index's vocabulary, or nothing.
fn normalise(kind: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(theirs, _)| theirs.eq_ignore_ascii_case(kind))
        .map(|(_, ours)| *ours)
}

/// `./src/a.rb` and `src\a.rb` are both `src/a.rb`.
///
/// Ctags echoes the path as it was given, and the index keys on forward
/// slashes with no leading `./`. A mismatch here would not fail — it would
/// file the symbols under a path no file row has, where nothing ever finds
/// them.
fn normalise_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.strip_prefix("./").unwrap_or(&path).to_string()
}

/// The declaration on one line, in the shape [`super::parse`] produces.
fn signature_of(tag: &serde_json::Value, name: &str) -> String {
    if let Some(signature) = tag.get("signature").and_then(|v| v.as_str()) {
        if !signature.is_empty() {
            return super::chunk::collapse(&format!("{name}{signature}"));
        }
    }
    // The pattern is the declaration's own line wrapped as a regex. It is
    // more useful than the bare name and needs unwrapping rather than
    // interpreting.
    if let Some(pattern) = tag.get("pattern").and_then(|v| v.as_str()) {
        let inner = pattern
            .strip_prefix("/^")
            .and_then(|rest| rest.strip_suffix("$/").or_else(|| rest.strip_suffix('/')));
        if let Some(inner) = inner {
            let text = super::chunk::collapse(&inner.replace("\\/", "/"))
                .trim_end_matches(['{', '=', ':', ';'])
                .trim()
                .to_string();
            if !text.is_empty() {
                return text;
            }
        }
    }
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- telling the three ctags apart -------------------------------------

    #[test]
    fn universal_ctags_is_recognised_by_name() {
        assert!(is_universal(
            "Universal Ctags 6.1.0(v6.1.0), Copyright (C) 2015-2023 Universal Ctags Team"
        ));
    }

    /// The dangerous one. It answers `--version`, it accepts
    /// `--output-format=json`, and it replies in its own format — so a
    /// check that only ruled out BSD ctags would feed it every file and
    /// get nothing back, with no error anywhere.
    #[test]
    fn exuberant_ctags_is_refused_even_though_it_answers() {
        assert!(!is_universal(
            "Exuberant Ctags 5.8, Copyright (C) 1996-2009 Darren Hiebert"
        ));
    }

    /// What `/usr/bin/ctags` is on a stock Mac: it does not accept
    /// `--version` at all and prints its usage instead.
    #[test]
    fn the_bsd_ctags_that_ships_with_macos_is_refused() {
        assert!(!is_universal(
            "ctags: illegal option -- -\nusage: ctags [-BFTaduwvx] [-f tagsfile] file ..."
        ));
    }

    #[test]
    fn a_build_without_libjansson_cannot_be_asked_for_json() {
        let with = "wildcards\nregex\niconv\njson\nbinary-search";
        let without = "wildcards\nregex\niconv\nbinary-search";
        assert!(speaks_json(with));
        assert!(!speaks_json(without));
        // `jscript` is a language, not the `json` feature.
        assert!(!speaks_json("wildcards\njscript\nregex"));
    }

    // -- what the installed build says it can do ---------------------------

    #[test]
    fn the_extension_set_comes_out_of_the_programs_own_answer() {
        let maps = "\
C        *.c *.h
Ruby     *.rb *.ruby
Make     *.mak *.mk Makefile GNUmakefile
JSON     *.json";
        let found = extensions_in(maps);
        for extension in ["c", "h", "rb", "ruby", "mak", "mk", "json"] {
            assert!(found.contains(extension), "{extension} missing from {found:?}");
        }
        assert!(
            !found.contains("makefile"),
            "a bare filename is a real mapping and is matched by name, not extension"
        );
        assert!(!found.contains("c*"), "a language name is not a pattern");
    }

    #[test]
    fn a_map_line_in_any_shape_does_not_produce_rubbish() {
        assert!(extensions_in("").is_empty());
        assert!(extensions_in("Nothing here at all").is_empty());
        // `*.` with nothing after it, and a pattern with a wildcard inside
        // the extension, are both dropped rather than stored.
        assert!(extensions_in("X *. *.a?c *.d-e").is_empty());
    }

    // -- the tags themselves -----------------------------------------------

    /// Real Universal Ctags output, as `--output-format=json
    /// --fields=+nKzSe` emits it.
    const TAGS: &str = r#"
{"_type": "tag", "name": "Session", "path": "src/session.rb", "pattern": "/^class Session$/", "line": 4, "kind": "class"}
{"_type": "tag", "name": "refresh", "path": "src/session.rb", "pattern": "/^  def refresh(now)$/", "line": 11, "kind": "method", "scope": "Session", "scopeKind": "class", "signature": "(now)", "end": 18}
{"_type": "tag", "name": "count", "path": "src/session.rb", "pattern": "/^    count = 0$/", "line": 13, "kind": "variable", "scope": "Session.refresh"}
{"_type": "tag", "name": "MAX", "path": "src/limits.h", "pattern": "/^#define MAX 10$/", "line": 2, "kind": "macro"}
"#;

    #[test]
    fn tags_are_grouped_by_the_file_they_came_from() {
        let found = symbols_from(TAGS);
        assert_eq!(found.len(), 2);
        assert_eq!(found["src/session.rb"].len(), 2, "the local variable is dropped");
        assert_eq!(found["src/limits.h"].len(), 1);
    }

    #[test]
    fn a_kind_outside_this_indexs_vocabulary_is_dropped_rather_than_stored() {
        let found = symbols_from(TAGS);
        let kinds: Vec<&str> = found["src/session.rb"]
            .iter()
            .map(|symbol| symbol.kind.as_str())
            .collect();
        assert_eq!(kinds, vec!["class", "method"]);
        assert!(
            !kinds.contains(&"variable"),
            "`variable` is not a kind `atlas_symbol` says can occur, and a local \
             is not something anybody searches for by name"
        );
    }

    #[test]
    fn a_method_carries_its_signature_its_scope_and_the_lines_it_spans() {
        let found = symbols_from(TAGS);
        let refresh = found["src/session.rb"]
            .iter()
            .find(|symbol| symbol.name == "refresh")
            .expect("the method is there");
        assert_eq!(refresh.kind, "method");
        assert_eq!(refresh.signature, "refresh(now)");
        assert_eq!(refresh.parent.as_deref(), Some("Session"));
        assert_eq!(refresh.line, 11);
        assert_eq!(refresh.end_line, 18);
    }

    #[test]
    fn a_tag_with_no_signature_falls_back_to_its_declaration_line() {
        let found = symbols_from(TAGS);
        let session = &found["src/session.rb"][0];
        assert_eq!(session.signature, "class Session");
        assert_eq!(found["src/limits.h"][0].signature, "#define MAX 10");
    }

    #[test]
    fn a_tag_with_neither_ends_up_with_its_own_name_and_not_an_empty_string() {
        let found = symbols_from(
            r#"{"_type":"tag","name":"lonely","path":"a.lua","line":3,"kind":"function"}"#,
        );
        assert_eq!(found["a.lua"][0].signature, "lonely");
    }

    #[test]
    fn a_nested_scope_names_the_immediate_parent() {
        let found = symbols_from(
            r#"{"_type":"tag","name":"go","path":"a.rb","line":3,"kind":"method","scope":"Outer::Inner"}"#,
        );
        assert_eq!(found["a.rb"][0].parent.as_deref(), Some("Inner"));
    }

    #[test]
    fn the_path_is_filed_the_way_the_index_spells_it() {
        let found = symbols_from(
            r#"{"_type":"tag","name":"a","path":"./src\\a.rb","line":1,"kind":"class"}"#,
        );
        assert!(
            found.contains_key("src/a.rb"),
            "a path the file rows do not use files the symbols where nothing finds them: {:?}",
            found.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_line_that_is_not_a_tag_does_not_end_the_batch() {
        let mixed = format!(
            "ctags: Warning: cannot open source file\nnot json at all\n{}\n",
            TAGS.trim()
        );
        let found = symbols_from(&mixed);
        assert_eq!(found.len(), 2, "the good lines still arrive");
    }

    #[test]
    fn a_tag_without_the_fields_a_symbol_needs_is_skipped() {
        for line in [
            r#"{"_type":"tag","path":"a.rb","line":1,"kind":"class"}"#,
            r#"{"_type":"tag","name":"a","line":1,"kind":"class"}"#,
            r#"{"_type":"tag","name":"a","path":"a.rb","kind":"class"}"#,
            r#"{"_type":"tag","name":"a","path":"a.rb","line":1}"#,
            r#"{"_type":"ptag","name":"a","path":"a.rb","line":1,"kind":"class"}"#,
            r#"{"_type":"tag","name":"","path":"a.rb","line":1,"kind":"class"}"#,
            r#"{"_type":"tag","name":"a","path":"a.rb","line":0,"kind":"class"}"#,
        ] {
            assert!(symbols_from(line).is_empty(), "accepted {line}");
        }
    }

    /// The collision that forces `NOT_DECLARATIONS`: ctags calls a CSS
    /// selector a `class`, which is the same word Ruby and Java use for
    /// the thing somebody is actually looking for.
    #[test]
    fn a_css_selector_is_not_filed_as_a_class() {
        let found = symbols_from(
            r#"
{"_type":"tag","name":".figy-dialog-row","path":"src/styles.css","line":42,"kind":"class","language":"CSS"}
{"_type":"tag","name":"Session","path":"src/a.rb","line":1,"kind":"class","language":"Ruby"}
"#,
        );
        assert!(!found.contains_key("src/styles.css"));
        assert_eq!(found["src/a.rb"].len(), 1);
    }

    #[test]
    fn a_markdown_heading_and_a_json_key_are_text_rather_than_symbols() {
        let found = symbols_from(
            r#"
{"_type":"tag","name":"Install","path":"README.md","line":9,"kind":"chapter","language":"Markdown"}
{"_type":"tag","name":"scripts","path":"package.json","line":4,"kind":"object","language":"JSON"}
"#,
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn an_end_line_before_the_start_is_not_believed() {
        let found = symbols_from(
            r#"{"_type":"tag","name":"a","path":"a.rb","line":9,"kind":"class","end":3}"#,
        );
        assert_eq!(found["a.rb"][0].end_line, 9);
    }

    // -- the gate between ctags and the rest of the index -------------------

    fn fake(extensions: &[&str]) -> Ctags {
        Ctags {
            program: "ctags".into(),
            extensions: extensions.iter().map(|e| e.to_string()).collect(),
            fields: "--fields=+n".into(),
        }
    }

    // -- the fields this build will accept ---------------------------------

    /// Real `--list-fields` output, abridged. The first column is the
    /// letter, `-` where the field has only a name.
    const FIELDS: &str = "\
#LETTER NAME           ENABLED LANGUAGE         XFMT JSTYPE DESCRIPTION
F       input          yes     NONE             ...  s      input file
n       line           no      NONE             ...  i      line number
K       kind           no      NONE             ...  s      kind in long form
z       kind           no      NONE             ...  s      prepend \"kind:\"
S       signature      no      NONE             ...  s      signature of routine
e       end            no      NONE             ...  i      end lines
l       language       no      NONE             ...  s      language of input file
-       properties     no      C                ...  s      properties";

    #[test]
    fn the_fields_asked_for_are_the_ones_this_build_offers() {
        assert_eq!(fields_from(FIELDS), "--fields=+nKzSel");
    }

    /// Upstream says the letters differ between releases. A build without
    /// `e` and `l` must be asked for the rest, not handed a letter it
    /// will reject — which is a fatal argument error per batch, not a
    /// field quietly left out.
    #[test]
    fn a_build_missing_a_field_is_asked_for_the_others_rather_than_all_of_them() {
        let older: String = FIELDS
            .lines()
            .filter(|line| !line.starts_with("e ") && !line.starts_with("l "))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(fields_from(&older), "--fields=+nKzS");
    }

    #[test]
    fn an_unreadable_listing_falls_back_to_the_one_field_that_has_always_existed() {
        assert_eq!(fields_from(""), "--fields=+n");
        assert_eq!(fields_from("nothing like a table"), "--fields=+n");
    }

    #[test]
    fn a_letterless_field_is_not_mistaken_for_a_letter() {
        let found = fields_from("#LETTER NAME\n-       properties\n");
        assert_eq!(found, "--fields=+n", "`-` is not a field letter");
    }

    #[test]
    fn a_file_is_offered_only_when_this_build_claims_its_extension() {
        let ctags = fake(&["rb", "php"]);
        assert!(ctags.handles("src/a.rb"));
        assert!(ctags.handles("src/A.RB"), "an extension is not case sensitive");
        assert!(!ctags.handles("src/a.zig"));
        assert!(!ctags.handles("src/Makefile"), "matched by name, not extension");
        assert!(!ctags.handles("src/a."));
    }

    /// The whole path, through a real scan, and it asserts something
    /// either way.
    ///
    /// With a Universal Ctags on the machine the Ruby method is findable
    /// by name. Without one — which is this machine, and CI — the file is
    /// still indexed and still chunked, which is the promise
    /// [`super::super::parse`] makes about a language it does not know.
    /// A test that only ran where the tool happened to be installed would
    /// be a test nobody ever saw fail.
    #[test]
    fn a_language_with_no_grammar_gains_symbols_where_ctags_exists_and_loses_nothing_where_it_does_not()
    {
        let root = std::env::temp_dir().join("figy-atlas-ctags-scan");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/session.rb"),
            "class Session\n  def refresh_token(now)\n    now + 1\n  end\nend\n",
        )
        .unwrap();

        let atlas = super::super::Atlas::in_memory().unwrap();
        atlas.scan(&root, &super::super::Watch::none()).unwrap();
        let workspace = super::super::Atlas::workspace_id(&root);
        let db = atlas.db();

        assert_eq!(
            db.count(&workspace).unwrap(),
            1,
            "a file with no grammar is indexed either way"
        );
        assert!(
            db.chunk_count(&workspace).unwrap() > 0,
            "and chunked either way — ctags must never be what makes a file searchable"
        );

        let found = db.search_symbols(&workspace, "refresh token", None, 10).unwrap();
        match available() {
            Some(_) => {
                assert!(
                    found.iter().any(|(_, symbol)| symbol.name == "refresh_token"),
                    "with ctags installed the method is findable by name: {found:?}"
                );
            }
            None => assert!(
                found.is_empty(),
                "with no ctags there are no symbols, and that is the documented \
                 degradation rather than a failure: {found:?}"
            ),
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    // -- the whole path, against a ctags we control ------------------------

    /// A stand-in that answers the five questions the way Universal Ctags
    /// does, and can be told to answer one of them wrongly.
    ///
    /// Testing this against whatever `ctags` the machine happens to have
    /// tests nothing — this module exists *because* that program is
    /// usually one of the two impostors — so the impostors are built here
    /// and handed to the real code.
    #[cfg(unix)]
    fn impostor(name: &str, script: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("figy-fake-ctags-{name}"));
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().to_string()
    }

    #[cfg(unix)]
    const GOOD: &str = r#"#!/bin/sh
case "$1" in
  --version)       echo "Universal Ctags 6.1.0(v6.1.0)"; exit 0 ;;
  --list-features) printf 'wildcards\nregex\njson\n'; exit 0 ;;
  --list-maps)     printf 'Ruby *.rb\nC *.c *.h\n'; exit 0 ;;
  --list-fields)   printf '#LETTER NAME\nn line\nK kind\nz kind\nS signature\ne end\nl language\n'; exit 0 ;;
esac
# The real invocation. Echo one tag per file named on the command line.
for arg in "$@"; do
  case "$arg" in
    -*|-f|-) continue ;;
  esac
  if [ -f "$arg" ]; then
    name=$(grep -o 'figy_probe_method\|refresh_token' "$arg" | head -1)
    [ -n "$name" ] || name=thing
    printf '{"_type":"tag","name":"%s","path":"%s","line":2,"kind":"method","language":"Ruby","signature":"(now)"}\n' "$name" "$arg"
  fi
done
"#;

    #[cfg(unix)]
    #[test]
    fn a_ctags_that_answers_everything_correctly_is_used() {
        let ctags = Ctags::interrogate(impostor("good", GOOD)).expect("a good ctags is accepted");
        assert!(ctags.extensions().contains("rb"));
        assert_eq!(ctags.fields, "--fields=+nKzSel");
    }

    #[cfg(unix)]
    #[test]
    fn an_impostor_that_answers_the_name_wrongly_is_refused() {
        let script = GOOD.replace("Universal Ctags 6.1.0(v6.1.0)", "Exuberant Ctags 5.8");
        assert!(Ctags::interrogate(impostor("exuberant", &script)).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_build_without_json_is_refused_before_a_file_is_handed_to_it() {
        let script = GOOD.replace("\\njson\\n", "\\n");
        assert!(Ctags::interrogate(impostor("nojson", &script)).is_none());
    }

    /// The one the first four questions cannot catch: everything about
    /// the program is right and the invocation still produces nothing.
    /// Without the fifth question this is a repository that silently has
    /// no symbols, on every scan, for ever.
    #[cfg(unix)]
    #[test]
    fn a_ctags_that_answers_well_and_then_tags_nothing_is_refused() {
        let silent = GOOD
            .split("# The real invocation.")
            .next()
            .unwrap()
            .to_string()
            + "exit 1\n";
        assert!(
            Ctags::interrogate(impostor("silent", &silent)).is_none(),
            "four right answers and no tags is not a usable ctags"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symbols_come_back_keyed_by_the_file_they_were_asked_about() {
        let ctags = Ctags::interrogate(impostor("good2", GOOD)).expect("accepted");
        let root = std::env::temp_dir().join("figy-fake-ctags-run");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.rb"), "def refresh_token(now)\nend\n").unwrap();

        let found = ctags.symbols(&root, &["a.rb".to_string()]);
        assert_eq!(found["a.rb"].len(), 1);
        assert_eq!(found["a.rb"][0].name, "refresh_token");
        assert_eq!(found["a.rb"][0].signature, "refresh_token(now)");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Whatever is on this machine, probing it must not panic and must
    /// give the same answer twice — it is cached, and a cache that
    /// disagreed with itself would index a file differently depending on
    /// when it was reached.
    #[test]
    fn probing_this_machine_is_safe_and_settled() {
        let first = available().map(|c| c.extensions().len());
        let second = available().map(|c| c.extensions().len());
        assert_eq!(first, second);
        if let Some(ctags) = available() {
            assert!(
                !ctags.extensions().is_empty(),
                "a usable ctags that handles nothing is not usable"
            );
        }
    }
}
