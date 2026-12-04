//! What the atlas is allowed to see.
//!
//! The walker is `ignore`, ripgrep's — already a dependency, and already what
//! makes the editor's project search skip `node_modules` rather than us
//! reimplementing that badly. It prunes an ignored directory instead of
//! walking into it, which is the difference between indexing a repository and
//! indexing its dependencies.
//!
//! On top of it sit three filters, in this order, and the order is the point:
//!
//! 1. **The secret denylist**, by name, **regardless of `.gitignore`.** The
//!    common case is a `.env` somebody committed by accident. An index that
//!    honoured only `.gitignore` would be the thing that ships it to an
//!    embedding provider and makes it searchable afterwards.
//! 2. **Generated and binary paths**, by name, extension and size. A minified
//!    bundle is ten thousand useless chunks and a few dollars.
//! 3. **A content sniff**, when the bytes are read anyway — a NUL in the first
//!    8 KiB and it was never text.
//!
//! The first two run before anything is opened, so a skipped file costs a
//! `stat` and nothing else.
//!
//! ## `.figyignore`
//!
//! Layered additively on top of `.gitignore`, the way claude-context layers
//! `.contextignore`: a repository can have files that belong in git and not in
//! an index — fixtures, vendored snapshots, a folder of sample payloads — and
//! the alternative is asking people to choose between the two.

use std::path::Path;

use ignore::WalkBuilder;

/// Files larger than this are not indexed.
///
/// A source file over a megabyte is generated, vendored, or a data blob
/// somebody checked in. The cap is on the walk rather than on the reader
/// because the point is to never open it.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// A file the atlas is willing to look at, with the two numbers that decide
/// whether it has to be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Relative to the workspace root, `/`-separated on every platform.
    pub path: String,
    pub size: u64,
    /// Milliseconds since the Unix epoch. Milliseconds rather than seconds
    /// because an edit and a save inside the same second is an ordinary thing
    /// for an editor to do, and a scan that missed it would be wrong until
    /// something else touched the file.
    pub mtime: i64,
}

/// Secrets, by name, whatever `.gitignore` says.
///
/// The list is the one in `docs/code-intillegence-idea/FIGY-ATLAS.md`. It is
/// deliberately short and deliberately crude: every entry here is a filename
/// people actually use, and a clever pattern that misses one is worse than a
/// blunt one that catches it.
pub fn is_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(".env")
        || lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || lower.starts_with("credentials")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
        || lower.ends_with(".keystore")
}

/// Generated, minified or vendored output — true of the bytes, useless to a
/// reader, and expensive to embed.
pub fn is_generated(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".min.js")
        || lower.ends_with(".min.css")
        || lower.ends_with(".map")
        || lower.ends_with(".lock")
        || lower.ends_with(".snap")
        || lower == "package-lock.json"
        || lower == "pnpm-lock.yaml"
        || lower == "composer.lock"
}

/// Whether a path holds tests rather than the code under test.
///
/// Not for skipping — tests are indexed, and "where is this tested" is a
/// question worth answering. It is for *ranking*: a question asked in words
/// should surface the implementation above the tests of it.
///
/// This matters more than it sounds, and the evidence is this repository.
/// The house style gives tests long descriptive names —
/// `an_empty_file_produces_no_chunks` — which is excellent prose and, to a
/// search engine, a document matching almost any question asked in words.
/// Asking "chunk file" here returned five tests and no code. The tests were
/// the better *textual* match; they were not the better answer.
///
/// The conventions below are the ones that exist, not an invented scheme:
/// Cargo's `tests/`, Go's `_test.go` and `TestXxx`, pytest's `test_*.py` and
/// `test_*`, and the `.test.ts` / `.spec.ts` of every JavaScript runner.
pub fn is_test_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);

    lower.starts_with("tests/")
        || lower.starts_with("test/")
        || lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
        || lower.contains("/spec/")
        || name.starts_with("test_")
        || name.ends_with("_test.rs")
        || name.ends_with("_test.go")
        || name.ends_with("_test.py")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.ends_with("_spec.rb")
}

/// Whether a declaration is a test, from where it sits and what it is called.
///
/// The path is the strong signal; the other two catch the case that path
/// alone misses and that is everywhere in Rust — a `#[cfg(test)] mod tests`
/// at the bottom of the file it tests, which shares its path with the code
/// completely.
pub fn is_test_symbol(path: &str, parent: Option<&str>, name: &str) -> bool {
    if is_test_path(path) {
        return true;
    }
    if parent.is_some_and(|parent| parent == "tests" || parent == "test") {
        return true;
    }
    // Go's `TestXxx` and pytest's `test_xxx`.
    //
    // Both are stricter than they look, and both have to be. `test` as a
    // bare prefix is not enough — `testConnection` on a settings page is a
    // feature — and `Test` as a bare prefix catches `Tester`, which is a
    // noun. Go's convention is a capital straight after `Test`, so that is
    // what is checked.
    name.starts_with("test_")
        || name
            .strip_prefix("Test")
            .and_then(|rest| rest.chars().next())
            .is_some_and(char::is_uppercase)
}

/// Extensions that are not text and never will be.
///
/// The content sniff in the scanner catches anything this misses; the list
/// exists so the common cases never get opened.
const BINARY_EXTENSIONS: &[&str] = &[
    // images
    "png", "jpg", "jpeg", "gif", "bmp", "ico", "icns", "webp", "avif", "tiff", "psd", "svgz",
    // media
    "mp3", "mp4", "wav", "ogg", "webm", "mov", "avi", "mkv", "flac", "m4a",
    // archives and packages
    "zip", "gz", "bz2", "xz", "zst", "tar", "7z", "rar", "jar", "war", "apk", "dmg", "iso", "deb",
    "rpm", "msi", "cab", "pkg", "crate", "whl", "nupkg",
    // compiled and linked
    "exe", "dll", "so", "dylib", "a", "o", "obj", "lib", "class", "pyc", "pyo", "pdb", "wasm",
    "bin", "elf", "rlib", "rmeta",
    // fonts
    "woff", "woff2", "ttf", "otf", "eot",
    // documents and data blobs
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "sqlite", "db", "mdb", "parquet", "avro",
    "pack", "idx", "bak",
];

pub fn is_binary_extension(name: &str) -> bool {
    let Some(extension) = name.rsplit_once('.').map(|(_, ext)| ext) else {
        return false;
    };
    let lower = extension.to_ascii_lowercase();
    BINARY_EXTENSIONS.contains(&lower.as_str())
}

/// Whether a filename survives all three name-based filters.
pub fn is_indexable(name: &str) -> bool {
    !is_secret(name) && !is_generated(name) && !is_binary_extension(name)
}

/// The language a path is in, from its extension.
///
/// A table, because there is nothing to probe: an extension means what it
/// means. `None` is not a reason to skip a file — it is hashed for change
/// detection like any other, and the chunker decides later whether it can
/// make anything of it.
pub fn language_of(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();

    // Extensionless files that are nonetheless definitely something.
    match lower.as_str() {
        "dockerfile" => return Some("dockerfile"),
        "makefile" | "gnumakefile" => return Some("make"),
        "cmakelists.txt" => return Some("cmake"),
        _ => {}
    }

    let extension = lower.rsplit_once('.').map(|(_, ext)| ext)?;
    Some(match extension {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "py" | "pyi" => "python",
        "go" => "go",
        "rb" => "ruby",
        "php" => "php",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "scala" | "sc" => "scala",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "cs" => "csharp",
        "m" | "mm" => "objc",
        "dart" => "dart",
        "lua" => "lua",
        "ex" | "exs" => "elixir",
        "erl" | "hrl" => "erlang",
        "hs" => "haskell",
        "ml" | "mli" => "ocaml",
        "clj" | "cljs" | "cljc" => "clojure",
        "zig" => "zig",
        "sol" => "solidity",
        "sh" | "bash" | "zsh" | "fish" => "shell",
        "ps1" => "powershell",
        "sql" => "sql",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" | "sass" => "scss",
        "less" => "less",
        "vue" => "vue",
        "svelte" => "svelte",
        "md" | "markdown" | "mdx" => "markdown",
        "json" | "jsonc" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" => "xml",
        "ini" | "cfg" | "conf" => "ini",
        "graphql" | "gql" => "graphql",
        "proto" => "protobuf",
        "tf" | "tfvars" => "terraform",
        "r" => "r",
        "jl" => "julia",
        "nix" => "nix",
        "vim" => "vim",
        "tex" => "latex",
        "txt" | "text" => "text",
        _ => return None,
    })
}

/// Walks `root` and returns every file the atlas may index.
///
/// Hidden files and directories are skipped, which is also how `.git`,
/// `.vscode` and `.idea` stay out without naming them. Symlinked directories
/// are not followed: a link back up the tree turns the walk into an infinite
/// one.
///
/// Returns paths sorted, so two scans of an unchanged tree produce byte-equal
/// output and anything downstream comparing them is comparing the tree rather
/// than the filesystem's mood.
pub fn walk(root: &Path) -> Vec<Candidate> {
    let mut candidates = Vec::new();

    let walker = WalkBuilder::new(root)
        .hidden(true)
        .follow_links(false)
        .add_custom_ignore_filename(".figyignore")
        // `ignore` honours `.gitignore` only inside a git repository unless
        // told otherwise, and **this is the one place Figy Atlas deliberately
        // differs from the editor's walker.** A folder with a `.gitignore` and
        // no `.git` is an ordinary thing — an exported worktree, a vendored
        // copy, a project somebody has not `git init`-ed yet — and for project
        // search, walking it anyway costs a slow search. Here it costs money:
        // phase 6 sends what this walk returns to an embedding provider, so
        // indexing a `node_modules` nobody asked for is a bill and a pile of
        // somebody else's source in the index. An ignore file that is present
        // is honoured, git or no git.
        .require_git(false)
        .build();

    for entry in walker {
        let Ok(entry) = entry else { continue };
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(true) {
            continue;
        }

        let Some(name) = entry.file_name().to_str() else {
            continue;
        };
        if !is_indexable(name) {
            continue;
        }

        let Ok(relative) = entry.path().strip_prefix(root) else {
            continue;
        };
        let path = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if path.is_empty() {
            continue;
        }

        let Ok(metadata) = entry.path().metadata() else {
            continue;
        };
        if metadata.len() > MAX_FILE_BYTES {
            continue;
        }

        candidates.push(Candidate {
            path,
            size: metadata.len(),
            mtime: modified_millis(&metadata),
        });
    }

    candidates.sort_by(|left, right| left.path.cmp(&right.path));
    candidates
}

/// Milliseconds, and the only place that decision is made.
///
/// `search.rs` compares the same two numbers to decide whether a quoted
/// chunk can still be trusted, and it calls this rather than writing the
/// conversion again — a copy in seconds reads every unchanged file as
/// changed, silently, and nothing fails but the output gets worse.
pub(crate) fn modified_millis(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("figy-atlas-walk-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    fn paths(root: &Path) -> Vec<String> {
        walk(root).into_iter().map(|file| file.path).collect()
    }

    #[test]
    fn a_dotenv_is_skipped_even_when_gitignore_does_not_mention_it() {
        // The whole reason the denylist is by name and not by ignore rule:
        // the dangerous case is the `.env` nobody remembered to ignore.
        let root = scratch("dotenv");
        write(&root, "src/main.rs", "fn main() {}");
        write(&root, ".env", "OPENAI_API_KEY=sk-live-do-not-index");
        write(&root, ".env.local", "SECRET=1");

        let found = paths(&root);
        assert_eq!(found, vec!["src/main.rs".to_string()]);
    }

    #[test]
    fn keys_and_certificates_are_skipped_by_extension() {
        for name in [
            "server.pem",
            "private.key",
            "bundle.p12",
            "cert.pfx",
            "release.keystore",
            "id_rsa",
            "id_ed25519",
            "credentials.json",
        ] {
            assert!(is_secret(name), "{name} should be treated as a secret");
        }
        assert!(!is_secret("keyboard.ts"), "a false positive on a normal name");
        assert!(!is_secret("monkey.rs"), "a false positive on a normal name");
    }

    #[test]
    fn generated_and_minified_output_is_skipped() {
        let root = scratch("generated");
        write(&root, "src/app.ts", "export const a = 1;");
        write(&root, "dist/app.min.js", "!function(){}();");
        write(&root, "dist/app.js.map", "{\"version\":3}");
        write(&root, "package-lock.json", "{}");
        write(&root, "Cargo.lock", "[[package]]");

        assert_eq!(paths(&root), vec!["src/app.ts".to_string()]);
    }

    #[test]
    fn binaries_are_skipped_without_being_opened() {
        let root = scratch("binary");
        write(&root, "src/a.rs", "fn a() {}");
        std::fs::write(root.join("logo.png"), [0x89, 0x50, 0x4e, 0x47]).unwrap();
        std::fs::write(root.join("app.wasm"), [0x00, 0x61, 0x73, 0x6d]).unwrap();

        assert_eq!(paths(&root), vec!["src/a.rs".to_string()]);
    }

    #[test]
    fn gitignored_paths_are_not_walked() {
        let root = scratch("gitignore");
        write(&root, ".gitignore", "node_modules/\ntarget/\n");
        write(&root, "src/a.ts", "export const a = 1;");
        write(&root, "node_modules/left-pad/index.js", "module.exports = 1;");
        write(&root, "target/debug/build.rs", "fn main() {}");

        assert_eq!(paths(&root), vec!["src/a.ts".to_string()]);
    }

    #[test]
    fn figyignore_excludes_what_git_keeps() {
        // The case it exists for: fixtures belong in the repository and not
        // in an index.
        let root = scratch("figyignore");
        write(&root, ".figyignore", "fixtures/\n");
        write(&root, "src/a.ts", "export const a = 1;");
        write(&root, "fixtures/huge-payload.ts", "export const data = [];");

        assert_eq!(paths(&root), vec!["src/a.ts".to_string()]);
    }

    #[test]
    fn a_file_over_the_cap_is_skipped() {
        let root = scratch("toobig");
        write(&root, "src/a.rs", "fn a() {}");
        std::fs::write(
            root.join("generated.rs"),
            "x".repeat(MAX_FILE_BYTES as usize + 1),
        )
        .unwrap();

        assert_eq!(paths(&root), vec!["src/a.rs".to_string()]);
    }

    #[test]
    fn paths_come_back_sorted_and_slash_separated() {
        let root = scratch("sorted");
        write(&root, "z.rs", "fn z() {}");
        write(&root, "a/b/c.rs", "fn c() {}");
        write(&root, "a/a.rs", "fn a() {}");

        assert_eq!(
            paths(&root),
            vec![
                "a/a.rs".to_string(),
                "a/b/c.rs".to_string(),
                "z.rs".to_string()
            ]
        );
    }

    #[test]
    fn the_size_and_mtime_come_back_with_the_path() {
        let root = scratch("stat");
        write(&root, "a.rs", "fn a() {}");

        let found = walk(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].size, "fn a() {}".len() as u64);
        assert!(found[0].mtime > 0, "no mtime came back");
    }

    #[test]
    fn languages_come_from_the_extension() {
        assert_eq!(language_of("src/agent/atlas/walk.rs"), Some("rust"));
        assert_eq!(language_of("src/App.tsx"), Some("tsx"));
        assert_eq!(language_of("Dockerfile"), Some("dockerfile"));
        assert_eq!(language_of("Makefile"), Some("make"));
        assert_eq!(language_of("docs/README.md"), Some("markdown"));
        // Unknown is not a refusal: the file is still hashed for change
        // detection, and the chunker decides later.
        assert_eq!(language_of("weird.qqq"), None);
    }

    #[test]
    fn the_test_conventions_of_five_languages_are_recognised() {
        for path in [
            "tests/integration.rs",
            "src/agent/__tests__/session.ts",
            "src/services/figycode-session.test.ts",
            "src/services/session.spec.ts",
            "internal/store/store_test.go",
            "api/test_client.py",
            "spec/models/user_spec.rb",
            "test/helper.js",
        ] {
            assert!(is_test_path(path), "{path} was not recognised as a test");
        }
    }

    #[test]
    fn code_that_merely_mentions_testing_is_not_a_test() {
        // The failure mode of a looser rule: everything under a directory
        // called `latest/`, or a file about test *infrastructure*, ranked
        // below real tests for every query.
        for path in [
            "src/agent/atlas/walk.rs",
            "src/latest/version.rs",
            "src/contest/rules.ts",
            "src/testing-library-setup.ts",
        ] {
            assert!(!is_test_path(path), "{path} was mistaken for a test");
        }
    }

    #[test]
    fn a_rust_test_module_is_caught_by_its_parent_not_its_path() {
        // The case that matters most in this repository: `#[cfg(test)] mod
        // tests` sits in the same file as the code it covers, so the path
        // says nothing at all.
        assert!(is_test_symbol(
            "src/agent/atlas/chunk.rs",
            Some("tests"),
            "an_empty_file_produces_no_chunks"
        ));
        assert!(!is_test_symbol("src/agent/atlas/chunk.rs", None, "windows"));
    }

    #[test]
    fn go_and_pytest_name_their_tests_and_that_is_enough() {
        assert!(is_test_symbol("store.go", None, "TestInsert"));
        assert!(is_test_symbol("client.py", None, "test_connects"));
        // `test` as a prefix of an ordinary word is not a test. A settings
        // page's "test connection" button is a feature.
        assert!(!is_test_symbol("settings.ts", None, "testConnection"));
        assert!(!is_test_symbol("harness.rs", None, "Tester"));
    }
}
