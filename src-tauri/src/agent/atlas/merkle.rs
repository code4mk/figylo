//! The Merkle tree, which is what makes "maintained continuously" affordable.
//!
//! `docs/code-intillegence-idea/FIGY-ATLAS.md` sets out the shape and this
//! module is it, exactly:
//!
//! ```text
//! leaf(file) = sha256(relative_path ‖ 0x00 ‖ contents)
//! node(dir)  = sha256(sorted child hashes, concatenated)
//! root       = node(workspace)
//! ```
//!
//! ## Why a tree and not a list of hashes
//!
//! A flat `path → hash` map answers "what changed" perfectly well, and that is
//! most of what we need. What it cannot do is answer **"did anything change"**
//! without comparing every row. The root hash answers it in one comparison —
//! and after a `stat`-only pass over a clean repository, that is the whole of
//! the work: no file read, no parse, no embedding, no spend.
//!
//! The directory nodes earn their place a second time when only one path is
//! known to have moved, which is the watcher's case: recomputing a single
//! leaf and the nodes above it is one path from leaf to root, not a walk.
//!
//! ## The name is inside the hash
//!
//! A leaf hashes its own relative path before its contents, so two identical
//! files in different folders have different leaves and a pure rename is a
//! change. The separator is a NUL, which cannot occur in a path, so
//! `a/bc` + `d` and `a/b` + `cd` cannot collide.
//!
//! A directory node therefore does **not** need to hash its children's names:
//! each child hash already binds its own full path. Sorting the child hashes
//! before concatenating them is what makes the result independent of the order
//! the filesystem happened to hand them over in.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

/// `sha256(relative_path ‖ 0x00 ‖ contents)`, hex.
pub fn leaf_hash(relative_path: &str, contents: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(relative_path.as_bytes());
    hasher.update([0u8]);
    hasher.update(contents);
    hex(&hasher.finalize())
}

/// `sha256(sorted child hashes, concatenated)`, hex.
///
/// Takes the children already sorted; [`Tree::from_leaves`] is the only
/// caller and sorts them, and a second sort here would hide a mistake there.
fn node_hash(sorted_children: &[String]) -> String {
    let mut hasher = Sha256::new();
    for child in sorted_children {
        hasher.update(child.as_bytes());
    }
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The directory a relative path sits in, or `None` for the root itself.
///
/// `src/a.rs` → `src`; `a.rs` → `""` (the root); `""` → `None`.
fn parent_of(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    Some(match path.rfind('/') {
        Some(cut) => path[..cut].to_string(),
        None => String::new(),
    })
}

fn depth(path: &str) -> usize {
    if path.is_empty() {
        0
    } else {
        path.matches('/').count() + 1
    }
}

/// What changed between two trees.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub removed: Vec<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.modified.is_empty() && self.removed.is_empty()
    }

    /// Every path that needs reparsing, re-chunking or deleting downstream.
    pub fn len(&self) -> usize {
        self.added.len() + self.modified.len() + self.removed.len()
    }
}

/// A workspace's files and the directory nodes above them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    files: BTreeMap<String, String>,
    nodes: BTreeMap<String, String>,
}

impl Tree {
    /// Builds the tree from `(relative_path, leaf_hash)` pairs.
    ///
    /// Linear in the number of files and directories. The obvious
    /// implementation — for each directory, scan every file to find its
    /// children — is quadratic, and on a 50,000-file monorepo with 5,000
    /// directories that is 250 million comparisons to answer a question that
    /// should take milliseconds. So children are bucketed by parent once, and
    /// each directory's hash is pushed into its own parent's bucket as it is
    /// computed, deepest first.
    pub fn from_leaves(leaves: impl IntoIterator<Item = (String, String)>) -> Self {
        let files: BTreeMap<String, String> = leaves.into_iter().collect();

        // Every directory on the way to every file, the root included — the
        // root is always present so that an empty workspace still has a hash
        // to compare against.
        let mut directories: BTreeSet<String> = BTreeSet::new();
        directories.insert(String::new());
        for path in files.keys() {
            let mut cursor = parent_of(path);
            while let Some(directory) = cursor {
                cursor = parent_of(&directory);
                directories.insert(directory);
            }
        }

        let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (path, hash) in &files {
            children
                .entry(parent_of(path).unwrap_or_default())
                .or_default()
                .push(hash.clone());
        }

        // Deepest first, so a directory's own hash is in its parent's bucket
        // before the parent is hashed.
        let mut deepest_first: Vec<&String> = directories.iter().collect();
        deepest_first.sort_by_key(|directory| std::cmp::Reverse(depth(directory)));

        let mut nodes: BTreeMap<String, String> = BTreeMap::new();
        for directory in deepest_first {
            let mut hashes = children.remove(directory).unwrap_or_default();
            hashes.sort_unstable();
            let hash = node_hash(&hashes);
            if let Some(parent) = parent_of(directory) {
                children.entry(parent).or_default().push(hash.clone());
            }
            nodes.insert(directory.clone(), hash);
        }

        Self { files, nodes }
    }

    /// The one comparison that says whether anything changed.
    pub fn root(&self) -> &str {
        self.nodes.get("").map(String::as_str).unwrap_or_default()
    }

    pub fn files(&self) -> &BTreeMap<String, String> {
        &self.files
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// A directory's node hash, for the watcher's single-path recompute.
    pub fn node(&self, directory: &str) -> Option<&str> {
        self.nodes.get(directory).map(String::as_str)
    }

    /// What moved between `previous` and this one.
    ///
    /// Short-circuits on the root: equal roots mean equal trees, which is the
    /// case this whole module exists to make cheap.
    pub fn diff(&self, previous: &Tree) -> Changes {
        let mut changes = Changes::default();
        if self.root() == previous.root() {
            return changes;
        }

        for (path, hash) in &self.files {
            match previous.files.get(path) {
                None => changes.added.push(path.clone()),
                Some(before) if before != hash => changes.modified.push(path.clone()),
                Some(_) => {}
            }
        }
        for path in previous.files.keys() {
            if !self.files.contains_key(path) {
                changes.removed.push(path.clone());
            }
        }
        changes
    }

    /// The directories whose node hash differs, nearest the root first.
    ///
    /// Not used by the full scan, which has every leaf in hand anyway. It is
    /// here for the watcher and for explaining a scan to a person: "everything
    /// under `src/services` moved" is a more useful sentence than four hundred
    /// paths.
    pub fn changed_directories(&self, previous: &Tree) -> Vec<String> {
        let mut changed: Vec<String> = self
            .nodes
            .iter()
            .filter(|(directory, hash)| previous.nodes.get(*directory) != Some(*hash))
            .map(|(directory, _)| directory.clone())
            .collect();
        changed.sort_by_key(|directory| (depth(directory), directory.clone()));
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> Tree {
        Tree::from_leaves(
            files
                .iter()
                .map(|(path, body)| (path.to_string(), leaf_hash(path, body.as_bytes()))),
        )
    }

    #[test]
    fn an_unchanged_repository_is_one_comparison() {
        let before = tree(&[("src/a.rs", "fn a() {}"), ("src/b.rs", "fn b() {}")]);
        let after = tree(&[("src/a.rs", "fn a() {}"), ("src/b.rs", "fn b() {}")]);

        assert_eq!(before.root(), after.root());
        assert!(after.diff(&before).is_empty());
    }

    #[test]
    fn one_character_changes_one_file_and_the_root() {
        let before = tree(&[("src/a.rs", "fn a() {}"), ("src/b.rs", "fn b() {}")]);
        let after = tree(&[("src/a.rs", "fn a() {};"), ("src/b.rs", "fn b() {}")]);

        assert_ne!(before.root(), after.root());

        let changes = after.diff(&before);
        assert_eq!(changes.modified, vec!["src/a.rs".to_string()]);
        assert!(changes.added.is_empty());
        assert!(changes.removed.is_empty());
    }

    #[test]
    fn a_rename_is_an_add_and_a_remove_even_with_identical_contents() {
        // The leaf hashes its own path, so the same bytes under a new name is
        // genuinely a different leaf. Downstream this matters: the chunks
        // carry the path, so the old ones have to go.
        let before = tree(&[("src/a.rs", "fn a() {}")]);
        let after = tree(&[("src/renamed.rs", "fn a() {}")]);

        let changes = after.diff(&before);
        assert_eq!(changes.added, vec!["src/renamed.rs".to_string()]);
        assert_eq!(changes.removed, vec!["src/a.rs".to_string()]);
        assert!(changes.modified.is_empty());
    }

    #[test]
    fn identical_contents_in_two_folders_hash_differently() {
        let same = "export const x = 1;\n";
        assert_ne!(
            leaf_hash("a/x.ts", same.as_bytes()),
            leaf_hash("b/x.ts", same.as_bytes())
        );
    }

    #[test]
    fn the_nul_separator_stops_a_path_and_its_contents_running_together() {
        // Without the separator, ("a/bc", "d") and ("a/b", "cd") would be the
        // same bytes and so the same hash.
        assert_ne!(leaf_hash("a/bc", b"d"), leaf_hash("a/b", b"cd"));
    }

    #[test]
    fn a_deleted_file_is_reported_and_moves_the_root() {
        let before = tree(&[("a.rs", "one"), ("b.rs", "two")]);
        let after = tree(&[("a.rs", "one")]);

        assert_ne!(before.root(), after.root());
        assert_eq!(after.diff(&before).removed, vec!["b.rs".to_string()]);
    }

    #[test]
    fn a_directory_node_changes_only_on_the_path_to_the_change() {
        let before = tree(&[("src/a.rs", "one"), ("docs/b.md", "two")]);
        let after = tree(&[("src/a.rs", "one!"), ("docs/b.md", "two")]);

        assert_eq!(before.node("docs"), after.node("docs"));
        assert_ne!(before.node("src"), after.node("src"));

        // Root first, then the directory that actually moved.
        assert_eq!(
            after.changed_directories(&before),
            vec![String::new(), "src".to_string()]
        );
    }

    #[test]
    fn a_file_moved_between_directories_moves_both_of_them() {
        let before = tree(&[("src/a.rs", "one")]);
        let after = tree(&[("lib/a.rs", "one")]);

        assert_ne!(before.root(), after.root());
        assert!(after.node("lib").is_some());
        assert_ne!(before.node("src"), after.node("src"));
    }

    #[test]
    fn an_empty_workspace_still_has_a_root_to_compare() {
        let empty = Tree::from_leaves(Vec::new());
        assert!(!empty.root().is_empty());
        assert_eq!(empty.root(), Tree::from_leaves(Vec::new()).root());
        assert!(empty.diff(&Tree::from_leaves(Vec::new())).is_empty());
    }

    #[test]
    fn deep_nesting_builds_every_node_on_the_way_down() {
        let built = tree(&[("a/b/c/d/e.rs", "deep")]);
        for directory in ["", "a", "a/b", "a/b/c", "a/b/c/d"] {
            assert!(
                built.node(directory).is_some(),
                "no node for {directory:?}"
            );
        }
    }

    #[test]
    fn the_order_files_arrive_in_does_not_change_the_root() {
        let forward = tree(&[("a.rs", "one"), ("b.rs", "two"), ("c/d.rs", "three")]);
        let backward = tree(&[("c/d.rs", "three"), ("b.rs", "two"), ("a.rs", "one")]);
        assert_eq!(forward.root(), backward.root());
    }
}
