//! The JSON viewer's half of the IPC boundary.
//!
//! One parsed document per editor tab, kept here, read through windows. The
//! reasoning for that arrangement is in `json/mod.rs` and is not repeated; what
//! this file adds is the lifetime question — who holds these, and for how long.
//!
//! ## The documents are held, and that is the cost of the design
//!
//! A 40MB file parses to a source string plus an arena, which is roughly the
//! file again. Holding it is what makes every later request cheap, and it is
//! also the one way this feature can waste real memory: a window that opens
//! twenty JSON files and tells us about none of the closes would hold twenty.
//!
//! So two guards. The frontend calls `json_close` when a tab goes, which is the
//! ordinary path — and [`MAX_HELD`] is the one that does not depend on the
//! frontend being right. Past it the least recently touched document is
//! dropped, and the next request for it re-parses, which costs milliseconds and
//! is invisible. A cache that silently grows without limit is a leak with good
//! manners.
//!
//! ## Re-parsing is the update path
//!
//! There is no incremental edit. `json_open` with the same id replaces whatever
//! was there, and the frontend calls it on a debounce after typing stops. At
//! 340 MB/s a re-parse of a file somebody is hand-editing is not measurable,
//! and an incremental parser is a great deal of machinery to save it.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;
use tauri::State;

use crate::json::graph::Graph;
use crate::json::{Document, Hit, Opened, Row};

/// How many parsed documents are kept before the oldest is dropped.
///
/// Eight is more JSON files than anybody has open at once and few enough that
/// the worst case is bounded by something other than hope.
const MAX_HELD: usize = 8;

struct Held {
    document: Document,
    touched: Instant,
}

#[derive(Default)]
pub struct JsonState {
    documents: Mutex<HashMap<String, Held>>,
}

/// A window of a container's children.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowWindow {
    pub rows: Vec<Row>,
    /// Children the container has in all, so the frontend can size a scrollbar
    /// without asking for the rows behind it.
    pub total: u32,
    /// The path no longer names anything.
    ///
    /// The ordinary case after an edit — a key was renamed and a row that was
    /// expanded under it is gone — so it is a fact about the answer rather
    /// than an error about the request.
    pub gone: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Matches in the document, which is larger than `hits` when it was
    /// capped. Shown as "showing 500 of 12,000".
    pub total: u32,
}

impl JsonState {
    /// Runs `read` against a held document, or answers `None` if there is
    /// none under that id.
    fn with<T>(&self, id: &str, read: impl FnOnce(&Document) -> T) -> Option<T> {
        let mut documents = self.documents.lock().ok()?;
        let held = documents.get_mut(id)?;
        held.touched = Instant::now();
        Some(read(&held.document))
    }

    fn put(&self, id: String, document: Document) {
        let Ok(mut documents) = self.documents.lock() else {
            return;
        };
        documents.insert(
            id,
            Held {
                document,
                touched: Instant::now(),
            },
        );

        while documents.len() > MAX_HELD {
            let Some(oldest) = documents
                .iter()
                .min_by_key(|(_, held)| held.touched)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            documents.remove(&oldest);
        }
    }
}

/// Parses `text` and keeps it under `id`, replacing anything already there.
///
/// A failure is an answer rather than an `Err`: a file being typed into is
/// invalid for most of the time somebody is editing it, and a rejected promise
/// per keystroke is not a way to say so. The pane draws the error and keeps
/// showing the last good tree.
#[tauri::command(async)]
pub fn json_open(state: State<JsonState>, id: String, text: String) -> Opened {
    let bytes = text.len() as u64;
    match Document::open(text) {
        Ok(document) => {
            let opened = Opened {
                ok: true,
                error: None,
                nodes: document.nodes(),
                bytes: document.bytes(),
                root: Some(document.root_row()),
                lines: document.lines(),
            };
            state.put(id, document);
            opened
        }
        Err(error) => {
            /*
              The broken parse replaces the good one.

              Keeping the old document would mean the tree answering questions
              about a file that no longer says that — rows pointing at lines
              that have moved, a path resolving to a value that was renamed.
              An error the pane can draw is better than a tree that is quietly
              wrong, and the frontend keeps its own last-good copy for the
              "show me what it was" case.
            */
            if let Ok(mut documents) = state.documents.lock() {
                documents.remove(&id);
            }
            Opened {
                ok: false,
                error: Some(error),
                nodes: 0,
                bytes,
                root: None,
                lines: 0,
            }
        }
    }
}

/// The children of `path`, from `offset`.
#[tauri::command(async)]
pub fn json_rows(
    state: State<JsonState>,
    id: String,
    path: String,
    offset: u32,
    limit: u32,
) -> RowWindow {
    state
        .with(&id, |document| match document.resolve(&path) {
            None => RowWindow {
                rows: Vec::new(),
                total: 0,
                gone: true,
            },
            Some(index) => RowWindow {
                rows: document.rows(index, offset, limit),
                total: document.node_at(index).children,
                gone: false,
            },
        })
        .unwrap_or(RowWindow {
            rows: Vec::new(),
            total: 0,
            gone: true,
        })
}

#[tauri::command(async)]
pub fn json_search(state: State<JsonState>, id: String, query: String, limit: u32) -> Found {
    state
        .with(&id, |document| {
            let (hits, total) = document.search(&query, limit);
            Found { hits, total }
        })
        .unwrap_or(Found {
            hits: Vec::new(),
            total: 0,
        })
}

/// The subtree at `path`, laid out, with `collapsed` folded and `hidden` gone.
///
/// Both sets come in on every call rather than being remembered here, which
/// keeps this module free of view state: what somebody has folded or put away
/// is something they did to a pane, and panes are the frontend's. The cost is
/// a list of paths on the wire, which is a few hundred bytes against a layout
/// that is already being recomputed.
#[tauri::command(async)]
pub fn json_graph(
    state: State<JsonState>,
    id: String,
    path: String,
    collapsed: Vec<String>,
    hidden: Vec<String>,
) -> Option<Graph> {
    let folded: HashSet<String> = collapsed.into_iter().collect();
    let away: HashSet<String> = hidden.into_iter().collect();
    state.with(&id, |document| {
        document
            .resolve(&path)
            .map(|index| document.graph(index, &folded, &away))
    })?
}

/// The raw text of one value, for copying it out.
#[tauri::command(async)]
pub fn json_text(state: State<JsonState>, id: String, path: String) -> Option<String> {
    state.with(&id, |document| {
        document
            .resolve(&path)
            .map(|index| document.text_of(index).to_string())
    })?
}

/// Forgets a document. Called when its tab closes.
#[tauri::command]
pub fn json_close(state: State<JsonState>, id: String) {
    if let Ok(mut documents) = state.documents.lock() {
        documents.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> JsonState {
        JsonState::default()
    }

    fn open(state: &JsonState, id: &str, text: &str) {
        let document = Document::open(text.to_string()).expect("valid");
        state.put(id.to_string(), document);
    }

    #[test]
    fn a_document_is_held_under_its_id_and_read_back() {
        let state = state();
        open(&state, "tab-1", r#"{"a": 1}"#);
        let rows = state
            .with("tab-1", |document| document.rows(0, 0, 10))
            .expect("held");
        assert_eq!(rows[0].key.as_deref(), Some("a"));
    }

    #[test]
    fn an_id_that_was_never_opened_is_none_rather_than_a_panic() {
        assert!(state().with("nothing", |_| ()).is_none());
    }

    #[test]
    fn opening_the_same_id_again_replaces_what_was_there() {
        let state = state();
        open(&state, "tab-1", r#"{"a": 1}"#);
        open(&state, "tab-1", r#"{"b": 2, "c": 3}"#);
        let rows = state
            .with("tab-1", |document| document.rows(0, 0, 10))
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key.as_deref(), Some("b"));
    }

    #[test]
    fn closing_forgets_it() {
        let state = state();
        open(&state, "tab-1", "[]");
        state.documents.lock().unwrap().remove("tab-1");
        assert!(state.with("tab-1", |_| ()).is_none());
    }

    #[test]
    fn holding_too_many_drops_the_least_recently_touched() {
        let state = state();
        for n in 0..MAX_HELD {
            open(&state, &format!("tab-{n}"), "[]");
        }
        // Touch the first so it is no longer the oldest.
        state.with("tab-0", |_| ()).unwrap();
        open(&state, "one-too-many", "[]");

        assert_eq!(state.documents.lock().unwrap().len(), MAX_HELD);
        assert!(state.with("tab-0", |_| ()).is_some(), "touched, so kept");
        assert!(state.with("tab-1", |_| ()).is_none(), "oldest, so dropped");
    }
}
