//! The document as boxes and edges, laid out.
//!
//! The second of the two views. Where the tree answers "what is in here", the
//! graph answers "what is this shaped like" — which is the question you have
//! when somebody hands you an API response you did not design.
//!
//! ## Why the layout is on this side
//!
//! For the same reason the parse is: what crosses the IPC boundary should be
//! what gets drawn and nothing else. The webview receives boxes with `x`, `y`,
//! `w`, `h` already decided and draws them. It does not receive the subtree and
//! work out where things go, because that would mean the subtree crossing — and
//! the subtree is the thing we are keeping over here.
//!
//! It is also the half that is pure arithmetic, which makes it the half worth
//! testing. A layout bug in a component is found by looking at it; a layout bug
//! in a function is found by `cargo test`.
//!
//! ## The shape of the drawing
//!
//! A box is a container — an object or an array. Its *scalar* children are rows
//! inside it, because a box per string would be a diagram of a thousand boxes
//! saying nothing. Its *container* children are boxes of their own, one column
//! to the right, joined by an edge that leaves from the row that owns them.
//!
//! That last detail is most of what makes this readable: an edge that leaves
//! from `"address":` rather than from the middle of the parent's right edge
//! says which key the child belongs to, and a diagram of twelve children
//! leaving from one point does not.
//!
//! Columns are depth. Within a column, a parent sits centred against the block
//! of its own descendants — the standard tidy-tree arrangement, computed in one
//! pass up for heights and one pass down for positions.

use std::collections::HashSet;

use serde::Serialize;

use super::parse::Kind;
use super::{clip, plural, unescape, Document};

/* ─── The metrics the drawing is built from ──────────────────────────────── */

/// Width of one character in the box font, in CSS pixels.
///
/// The font is the editor's monospace at 11px, so a character is a fixed width
/// and a string's width is its length — no measuring, no DOM, and the same
/// answer here as in the browser. A proportional font would make this a guess
/// and the layout would be wrong by however much the guess was.
const CHAR_W: f32 = 6.6;

const ROW_H: f32 = 20.0;
const HEADER_H: f32 = 24.0;
/// Left and right padding inside a box, together.
const PAD_X: f32 = 20.0;
/// The gap between one column and the next. Wide enough for an edge to bend in.
const GAP_X: f32 = 72.0;
/// Between two boxes stacked in the same column.
const GAP_Y: f32 = 20.0;
const MIN_W: f32 = 110.0;
const MAX_W: f32 = 320.0;

/// Rows drawn inside one box before the rest become a count.
///
/// A box is a summary. An object of four hundred keys drawn in full is a column
/// of text eight thousand pixels tall that nobody reads and everybody has to
/// scroll past — and the tree view is the thing that shows all four hundred.
const MAX_ROWS: usize = 10;

/// Boxes in one drawing before it stops and says so.
///
/// Past a few hundred the picture is no longer a picture: it is a grey mass at
/// any zoom that fits on screen. Rather than draw it slowly and uselessly, the
/// graph stops at the cap and reports what it left out, and the pane offers to
/// draw a subtree instead. The tree view has no such limit, because a list
/// stays a list at any size.
pub const MAX_BOXES: usize = 400;

/* ─── What goes over the wire ────────────────────────────────────────────── */

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphRow {
    /// `None` inside an array, where the position names it.
    pub key: Option<String>,
    pub kind: &'static str,
    pub preview: String,
    /// Where this row sits inside its box, from the box's top.
    pub y: f32,
    /// Set when this row's value is a container drawn as its own box.
    pub child: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphBox {
    pub id: u32,
    pub path: String,
    /// What the box is called: the key it hangs off, or the kind for a root.
    pub label: String,
    pub kind: &'static str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rows: Vec<GraphRow>,
    /// Children not drawn as rows, because the box was full.
    ///
    /// The box's own doing, not anybody's: see `hidden_boxes` for the ones a
    /// person put away.
    pub hidden: u32,
    /// Child boxes somebody hid by hand, and so the number to offer back.
    ///
    /// Their rows stay — a hidden box is still a key of this object, and a
    /// row that vanished would be a field missing from the drawing rather
    /// than a box put away. What goes is the box and its subtree.
    pub hidden_boxes: u32,
    pub line: u32,
    /// Which column this is in: the root is 0.
    ///
    /// The layout knows it anyway, and the webview wants it for "fold
    /// everything at this level" — a thing somebody asks for by pointing at
    /// one box and meaning its whole row of them.
    pub depth: u32,
    /// The box this one hangs off, or `None` for the root.
    ///
    /// Also derivable from the edges, and worth sending so that it does not
    /// have to be: the webview walks this to move a box with its subtree and
    /// to fold a branch whole.
    pub parent: Option<u32>,
    /// Whether somebody has folded this one shut.
    pub collapsed: bool,
    /// Container children that would be boxes of their own.
    ///
    /// Drawn on the fold as "+3", and it is what decides whether a box gets a
    /// chevron at all: a box whose children are all strings has nothing to
    /// fold, and a control that does nothing is worse than no control.
    pub boxes: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub from: u32,
    pub to: u32,
    /// Absolute, already resolved against the parent box — the webview draws a
    /// curve between two points and does no arithmetic of its own.
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    pub boxes: Vec<GraphBox>,
    pub edges: Vec<Edge>,
    pub width: f32,
    pub height: f32,
    /// Containers that reached the queue and were refused by the cap.
    ///
    /// The frontier, not the whole of what is missing: a box that was never
    /// built never enqueued *its* children either, so the true number below
    /// the cut is larger and unknown without doing the work the cap exists to
    /// avoid. It is reported as "and more beyond these" for that reason.
    pub omitted: u32,
}

/* ─── Building it ────────────────────────────────────────────────────────── */

/// One box while it is being laid out, before it has a position.
struct Pending {
    id: u32,
    parent: Option<u32>,
    path: String,
    collapsed: bool,
    boxes: u32,
    label: String,
    kind: &'static str,
    line: u32,
    rows: Vec<GraphRow>,
    hidden: u32,
    hidden_boxes: u32,
    w: f32,
    h: f32,
    depth: usize,
    children: Vec<usize>,
    /// Height of this box and everything under it, gaps included.
    block: f32,
    x: f32,
    y: f32,
}

impl Document {
    /// The subtree at `root`, as a drawing.
    ///
    /// `collapsed` holds the paths somebody has folded shut. A folded box
    /// keeps its own scalar rows — it is still a box with fields — and its
    /// container children are not drawn, nor is anything under them.
    ///
    /// It is an argument rather than state because the layout has to know:
    /// a folded subtree takes no room, so the boxes beside it move up. Hiding
    /// them in the webview would leave the gaps where they used to be.
    ///
    /// `hidden` is the other half of that, one box at a time: a path in it is
    /// not drawn at all, nor is anything under it, and its parent counts it so
    /// the pane can offer it back. Folding a box puts away everything under
    /// it; hiding is how somebody puts away the one branch that is in the way.
    ///
    /// A scalar root has no shape to show, so it comes back as one box with
    /// one row — which is a true and unhelpful picture, and better than an
    /// empty pane that looks broken.
    pub fn graph(
        &self,
        root: u32,
        collapsed: &HashSet<String>,
        hidden: &HashSet<String>,
    ) -> Graph {
        let mut pending: Vec<Pending> = Vec::new();
        let mut omitted = 0u32;

        // Breadth first, so the cap takes whole levels rather than one deep
        // branch: a drawing that is wide and shallow is a drawing you can
        // read, and the deep part is a click away.
        let mut queue: Vec<(u32, usize, usize)> = vec![(root, 0, usize::MAX)];
        let mut at = 0usize;

        while at < queue.len() {
            let (index, depth, parent_slot) = queue[at];
            at += 1;

            if pending.len() >= MAX_BOXES {
                omitted += 1;
                continue;
            }

            let slot = pending.len();
            let parent_id = if parent_slot == usize::MAX {
                None
            } else {
                Some(pending[parent_slot].id)
            };
            let node = self.node_at(index);
            let path = self.path_of(index);
            let folded = collapsed.contains(&path);
            let mut rows: Vec<GraphRow> = Vec::new();
            let mut widest: f32 = self.box_label(index).chars().count() as f32;
            let mut past_cap = 0u32;
            let mut boxes = 0u32;
            let mut hidden_boxes = 0u32;

            for child in self.child_indices(index) {
                let child_node = self.node_at(child);
                if rows.len() >= MAX_ROWS {
                    past_cap += 1;
                    continue;
                }
                let key = self.display_key(child);
                let preview = match child_node.kind {
                    Kind::Object => plural(child_node.children, "key", "keys"),
                    Kind::Array => plural(child_node.children, "item", "items"),
                    _ => self.scalar_preview(child),
                };
                let label_width = key.as_deref().map(|k| k.chars().count() + 2).unwrap_or(3)
                    + preview.chars().count();
                widest = widest.max(label_width as f32);

                let mut drawn = None;
                if child_node.kind.is_container() {
                    boxes += 1;
                    // Folded first, and then nothing else is asked about this
                    // child: a folded box reports how many boxes are under it
                    // and nothing about what state they are in. Counting the
                    // hidden ones here too would offer to restore them from a
                    // box where they are not visible either way.
                    //
                    // The path is only built when somebody has hidden
                    // something, because building one is a walk to the root
                    // and this runs for every container child of every box.
                    if !folded {
                        if !hidden.is_empty() && hidden.contains(&self.path_of(child)) {
                            hidden_boxes += 1;
                        } else {
                            queue.push((child, depth + 1, slot));
                            drawn = Some(child);
                        }
                    }
                }

                rows.push(GraphRow {
                    key,
                    kind: child_node.kind.as_str(),
                    preview,
                    y: HEADER_H + rows.len() as f32 * ROW_H,
                    // Named here rather than paired up afterwards. Pairing the
                    // nth container row with the nth drawn child looks right
                    // and is wrong the moment one of them is not drawn — the
                    // edge for a later child would leave from an earlier
                    // child's key, which is the one thing this diagram is for.
                    child: drawn,
                });
            }

            let w = (widest * CHAR_W + PAD_X).clamp(MIN_W, MAX_W);
            let shown = rows.len() as f32;
            let h = HEADER_H + shown * ROW_H + if past_cap > 0 { ROW_H } else { 0.0 } + 6.0;

            pending.push(Pending {
                id: index,
                parent: parent_id,
                path,
                collapsed: folded,
                boxes,
                label: self.box_label(index),
                kind: node.kind.as_str(),
                line: node.line,
                rows,
                hidden: past_cap,
                hidden_boxes,
                w,
                h,
                depth,
                children: Vec::new(),
                block: 0.0,
                x: 0.0,
                y: 0.0,
            });

            if parent_slot != usize::MAX {
                pending[parent_slot].children.push(slot);
            }
        }

        // A row may name a child the cap refused. Cleared rather than left
        // dangling: the webview takes `child` as "this row has a box over
        // there", and a link to a box that was never drawn is a lie it has no
        // way to check.
        let drawn: HashSet<u32> = pending.iter().map(|b| b.id).collect();
        for item in pending.iter_mut() {
            for row in item.rows.iter_mut() {
                if row.child.is_some_and(|id| !drawn.contains(&id)) {
                    row.child = None;
                }
            }
        }

        self.place(&mut pending);
        self.finish(pending, omitted)
    }

    /// Column positions, then vertical packing.
    fn place(&self, pending: &mut [Pending]) {
        if pending.is_empty() {
            return;
        }

        // Each column is as wide as its widest box, so the gaps between
        // columns are even however ragged the boxes are.
        let deepest = pending.iter().map(|b| b.depth).max().unwrap_or(0);
        let mut column_w = vec![0f32; deepest + 1];
        for b in pending.iter() {
            column_w[b.depth] = column_w[b.depth].max(b.w);
        }
        let mut column_x = vec![0f32; deepest + 1];
        for depth in 1..=deepest {
            column_x[depth] = column_x[depth - 1] + column_w[depth - 1] + GAP_X;
        }
        for b in pending.iter_mut() {
            b.x = column_x[b.depth];
        }

        // Up: how tall is this box together with everything under it.
        // Children are always later in the vector than their parent, because
        // the queue appended them — so one backwards pass is a post-order.
        for slot in (0..pending.len()).rev() {
            let children = pending[slot].children.clone();
            if children.is_empty() {
                pending[slot].block = pending[slot].h;
                continue;
            }
            let stacked: f32 = children.iter().map(|c| pending[*c].block).sum::<f32>()
                + GAP_Y * (children.len() as f32 - 1.0);
            pending[slot].block = pending[slot].h.max(stacked);
        }

        // Down: give each box its own block, then centre it in it.
        pending[0].y = 0.0;
        for slot in 0..pending.len() {
            let top = pending[slot].y;
            let block = pending[slot].block;
            let children = pending[slot].children.clone();
            if children.is_empty() {
                continue;
            }
            let stacked: f32 = children.iter().map(|c| pending[*c].block).sum::<f32>()
                + GAP_Y * (children.len() as f32 - 1.0);
            // The children's block is centred against the parent's, so a short
            // parent beside tall children sits in the middle of them rather
            // than at the top.
            let mut cursor = top + (block - stacked) / 2.0;
            for child in children {
                pending[child].y = cursor;
                cursor += pending[child].block + GAP_Y;
            }
        }

        // A box sits centred in the block it was given.
        for slot in 0..pending.len() {
            let offset = (pending[slot].block - pending[slot].h) / 2.0;
            pending[slot].y += offset;
        }
    }

    /// Pending boxes into the shape that goes over the wire.
    fn finish(&self, pending: Vec<Pending>, omitted: u32) -> Graph {
        let mut edges = Vec::new();
        let by_id: std::collections::HashMap<u32, usize> = pending
            .iter()
            .enumerate()
            .map(|(slot, b)| (b.id, slot))
            .collect();

        for parent in pending.iter() {
            for row in parent.rows.iter() {
                let Some(child_id) = row.child else { continue };
                let Some(child) = by_id.get(&child_id).map(|slot| &pending[*slot]) else {
                    continue;
                };
                edges.push(Edge {
                    from: parent.id,
                    to: child.id,
                    x1: parent.x + parent.w,
                    y1: parent.y + row.y + ROW_H / 2.0,
                    x2: child.x,
                    y2: child.y + HEADER_H / 2.0,
                });
            }
        }

        // The drawing starts at zero whatever the packing did, so the webview
        // can treat the canvas as its own coordinate space.
        let min_y = pending.iter().map(|b| b.y).fold(f32::MAX, f32::min);
        let shift = if pending.is_empty() { 0.0 } else { -min_y };

        let width = pending
            .iter()
            .map(|b| b.x + b.w)
            .fold(0f32, f32::max);
        let height = pending
            .iter()
            .map(|b| b.y + shift + b.h)
            .fold(0f32, f32::max);

        Graph {
            boxes: pending
                .into_iter()
                .map(|b| GraphBox {
                    id: b.id,
                    path: b.path,
                    label: b.label,
                    kind: b.kind,
                    x: b.x,
                    y: b.y + shift,
                    w: b.w,
                    h: b.h,
                    rows: b.rows,
                    hidden: b.hidden,
                    hidden_boxes: b.hidden_boxes,
                    line: b.line,
                    collapsed: b.collapsed,
                    boxes: b.boxes,
                    depth: b.depth as u32,
                    parent: b.parent,
                })
                .collect(),
            edges: edges
                .into_iter()
                .map(|mut edge| {
                    edge.y1 += shift;
                    edge.y2 += shift;
                    edge
                })
                .collect(),
            width,
            height,
            omitted,
        }
    }

    /// What a box is titled.
    fn box_label(&self, index: u32) -> String {
        match self.display_key(index) {
            Some(key) => key,
            None => match self.node_at(index).parent {
                // An array element with no key of its own.
                Some(parent) => {
                    let position = self
                        .child_indices(parent)
                        .position(|child| child == index)
                        .unwrap_or(0);
                    format!("[{position}]")
                }
                None => self.node_at(index).kind.as_str().to_string(),
            },
        }
    }
}

/// A scalar as one short line. Shared with the tree's row preview.
impl Document {
    fn scalar_preview(&self, index: u32) -> String {
        let (text, _) = clip(&unescape(self.scalar_text(index)));
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Document;

    fn doc(source: &str) -> Document {
        Document::open(source.to_string()).expect("this should parse")
    }

    /// Nothing hidden, which is every test but the ones about hiding.
    fn none() -> HashSet<String> {
        HashSet::new()
    }

    fn folded(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn a_scalar_child_is_a_row_and_a_container_child_is_a_box() {
        let graph = doc(r#"{"name": "figylo", "scripts": {"dev": "vite"}}"#).graph(0, &HashSet::new(), &none());
        assert_eq!(graph.boxes.len(), 2, "the root and `scripts`");
        let root = &graph.boxes[0];
        assert_eq!(root.rows.len(), 2, "both children get a row");
        assert_eq!(root.rows[0].child, None, "a string is only a row");
        assert!(root.rows[1].child.is_some(), "an object is also a box");
    }

    #[test]
    fn a_box_says_where_it_sits_in_the_family() {
        // The webview folds a branch and drags a subtree with these two, and
        // both are questions the layout has already answered for itself.
        let graph = doc(r#"{"a": {"b": {"c": 1}}, "d": {"e": 2}}"#).graph(0, &HashSet::new(), &none());
        let by_path = |path: &str| {
            graph
                .boxes
                .iter()
                .find(|b| b.path == path)
                .unwrap_or_else(|| panic!("no box at {path}"))
        };

        assert_eq!(by_path("$").depth, 0);
        assert_eq!(by_path("$").parent, None, "the root hangs off nothing");
        assert_eq!(by_path("$.a").depth, 1);
        assert_eq!(by_path("$.a.b").depth, 2);
        assert_eq!(by_path("$.d").depth, 1, "a sibling is in the same column");

        assert_eq!(by_path("$.a").parent, Some(by_path("$").id));
        assert_eq!(by_path("$.a.b").parent, Some(by_path("$.a").id));
    }

    #[test]
    fn every_box_but_the_root_is_reachable_from_its_parent() {
        // What the webview's walk rests on: a box with no parent and no edge
        // would be a branch that cannot be folded or dragged, and it would
        // look like a bug in the gesture rather than in the layout.
        let graph = doc(r#"{"a": {"b": {"c": [1, {"d": 2}]}}, "e": {}}"#).graph(0, &HashSet::new(), &none());
        for item in graph.boxes.iter().skip(1) {
            let parent = item.parent.unwrap_or_else(|| panic!("{} has none", item.path));
            assert!(
                graph.boxes.iter().any(|other| other.id == parent),
                "{} hangs off a box that was not drawn",
                item.path
            );
            assert!(
                graph.edges.iter().any(|edge| edge.to == item.id && edge.from == parent),
                "{} has no edge from its parent",
                item.path
            );
        }
    }

    /* ─── Put away by hand ─────────────────────────────────────────────── */

    #[test]
    fn a_hidden_box_is_not_drawn_and_nor_is_anything_under_it() {
        let source = r#"{"keep": {"k": 1}, "away": {"deep": {"x": 1}}}"#;
        let graph = doc(source).graph(0, &HashSet::new(), &folded(&["$.away"]));

        let paths: Vec<&str> = graph.boxes.iter().map(|b| b.path.as_str()).collect();
        assert_eq!(paths, ["$", "$.keep"]);
    }

    #[test]
    fn the_row_of_a_hidden_box_stays_where_it_was() {
        // A hidden box is still a key of its parent. Taking the row away as
        // well would be a field missing from the drawing rather than a box
        // put away, and there would be nothing left to say it had happened.
        let source = r#"{"away": {"x": 1}, "b": 2}"#;
        let graph = doc(source).graph(0, &HashSet::new(), &folded(&["$.away"]));
        let root = &graph.boxes[0];

        assert_eq!(root.rows.len(), 2, "both keys are still rows");
        assert_eq!(root.rows[0].child, None, "with nothing to point at");
        assert_eq!(root.hidden_boxes, 1, "and the box says one is put away");
        assert!(graph.edges.is_empty());
    }

    #[test]
    fn hiding_one_child_does_not_move_another_childs_edge() {
        /*
            The bug this guards is subtle and ruins the diagram: pair the nth
            container row with the nth drawn child and hiding the first makes
            the second's edge leave from the first's key. Every edge then says
            the wrong thing while still looking perfectly well drawn.
        */
        let source = r#"{"first": {"x": 1}, "second": {"y": 2}}"#;
        let graph = doc(source).graph(0, &HashSet::new(), &folded(&["$.first"]));
        let root = &graph.boxes[0];

        assert_eq!(root.rows[0].key.as_deref(), Some("first"));
        assert_eq!(root.rows[0].child, None, "it is the hidden one");
        let second = graph.boxes.iter().find(|b| b.path == "$.second").unwrap();
        assert_eq!(root.rows[1].child, Some(second.id), "`second` keeps its own row");

        let edge = &graph.edges[0];
        assert_eq!(edge.to, second.id);
        assert!(
            (edge.y1 - (root.y + root.rows[1].y + 10.0)).abs() < 0.01,
            "the edge leaves from `second`, not from `first`"
        );
    }

    #[test]
    fn the_boxes_beside_a_hidden_one_take_its_room() {
        // The same bargain as folding: hiding is known here so that the
        // packing can close the gap. Hiding in the webview would leave it.
        let source = r#"{"a": {"x": 1}, "b": {"y": 2}, "c": {"z": 3}}"#;
        let whole = doc(source).graph(0, &HashSet::new(), &none());
        let fewer = doc(source).graph(0, &HashSet::new(), &folded(&["$.b"]));
        assert!(fewer.height < whole.height, "{} < {}", fewer.height, whole.height);
    }

    #[test]
    fn hiding_something_that_is_not_there_changes_nothing() {
        // Routine rather than exotic: an edit renames a key while the path
        // that used to name it is still in the pane's hidden set.
        let source = r#"{"a": {"x": 1}}"#;
        let plain = doc(source).graph(0, &HashSet::new(), &none());
        let odd = doc(source).graph(0, &HashSet::new(), &folded(&["$.nowhere"]));
        assert_eq!(plain.boxes.len(), odd.boxes.len());
        assert_eq!(odd.boxes[0].hidden_boxes, 0);
    }

    #[test]
    fn a_hidden_box_inside_a_folded_one_is_counted_once_not_twice() {
        // Folded wins, because its children are never reached. The count has
        // to be of what this box put away, not of everything hidden anywhere
        // beneath it, or the offer to restore would be of the wrong size.
        let source = r#"{"a": {"b": {"x": 1}, "c": {"y": 2}}}"#;
        let graph = doc(source).graph(0, &folded(&["$.a"]), &folded(&["$.a.b"]));
        let a = graph.boxes.iter().find(|b| b.path == "$.a").unwrap();
        assert_eq!(a.hidden_boxes, 0, "nothing under a folded box was reached");
        assert!(a.collapsed);
    }

    #[test]
    fn a_child_box_is_one_column_to_the_right() {
        let graph = doc(r#"{"a": {"b": {"c": 1}}}"#).graph(0, &HashSet::new(), &none());
        let xs: Vec<f32> = graph.boxes.iter().map(|b| b.x).collect();
        assert!(xs[0] < xs[1] && xs[1] < xs[2], "{xs:?} should step right");
    }

    #[test]
    fn boxes_in_a_column_do_not_overlap() {
        let graph = doc(r#"{"a": {"x": 1}, "b": {"y": 2}, "c": {"z": 3}}"#).graph(0, &HashSet::new(), &none());
        let mut column: Vec<&GraphBox> = graph.boxes.iter().filter(|b| b.x > 0.0).collect();
        column.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap());
        for pair in column.windows(2) {
            assert!(
                pair[0].y + pair[0].h <= pair[1].y + 0.01,
                "{} overlaps {}",
                pair[0].path,
                pair[1].path
            );
        }
    }

    #[test]
    fn a_parent_sits_centred_against_its_children() {
        let graph = doc(r#"{"a": {"x": 1}, "b": {"y": 2}}"#).graph(0, &HashSet::new(), &none());
        let root = &graph.boxes[0];
        let children: Vec<&GraphBox> = graph.boxes.iter().filter(|b| b.x > 0.0).collect();
        let top = children.iter().map(|b| b.y).fold(f32::MAX, f32::min);
        let bottom = children
            .iter()
            .map(|b| b.y + b.h)
            .fold(f32::MIN, f32::max);
        let parent_middle = root.y + root.h / 2.0;
        assert!(
            (parent_middle - (top + bottom) / 2.0).abs() < 1.0,
            "parent at {parent_middle}, children span {top}–{bottom}"
        );
    }

    #[test]
    fn an_edge_leaves_from_the_row_that_owns_the_child() {
        // The detail that makes a wide object readable: twelve edges from
        // twelve keys rather than twelve from one point.
        let graph = doc(r#"{"a": {"x": 1}, "b": {"y": 2}}"#).graph(0, &HashSet::new(), &none());
        assert_eq!(graph.edges.len(), 2);
        assert_ne!(
            graph.edges[0].y1, graph.edges[1].y1,
            "two children cannot leave from the same height"
        );
        let root = &graph.boxes[0];
        for edge in &graph.edges {
            assert!(edge.y1 > root.y + HEADER_H - ROW_H, "below the header");
            assert_eq!(edge.x1, root.x + root.w, "from the right edge");
        }
    }

    #[test]
    fn the_drawing_starts_at_the_origin() {
        // Packing centres parents, which puts boxes above zero; the webview
        // treats the canvas as its own space and should not have to know.
        let graph = doc(r#"{"a": {"x": {"deep": 1}}, "b": 2}"#).graph(0, &HashSet::new(), &none());
        let top = graph.boxes.iter().map(|b| b.y).fold(f32::MAX, f32::min);
        assert!(top >= -0.01 && top < 1.0, "top was {top}");
        assert!(graph.width > 0.0 && graph.height > 0.0);
    }

    #[test]
    fn a_full_box_counts_what_it_did_not_draw() {
        let many = format!(
            "{{{}}}",
            (0..40)
                .map(|i| format!(r#""k{i}": {i}"#))
                .collect::<Vec<_>>()
                .join(",")
        );
        let graph = doc(&many).graph(0, &HashSet::new(), &none());
        assert_eq!(graph.boxes[0].rows.len(), MAX_ROWS);
        assert_eq!(graph.boxes[0].hidden, 40 - MAX_ROWS as u32);
    }

    #[test]
    fn a_child_past_the_row_cap_does_not_become_a_box_either() {
        // Otherwise it would be a box with no row to leave from, and an edge
        // that starts nowhere. The count on the box is what says it is there.
        let many = format!(
            "{{{}}}",
            (0..30)
                .map(|i| format!(r#""k{i}": {{"v": {i}}}"#))
                .collect::<Vec<_>>()
                .join(",")
        );
        let graph = doc(&many).graph(0, &HashSet::new(), &none());
        assert_eq!(graph.boxes.len(), 1 + MAX_ROWS, "the root and its drawn rows");
        assert_eq!(graph.boxes[0].hidden, 20);
        assert_eq!(graph.edges.len(), MAX_ROWS, "one per drawn container row");
    }

    #[test]
    fn a_drawing_too_big_to_read_stops_and_says_how_much_it_left() {
        // Reached by depth rather than width: a box draws at most ten rows, so
        // one enormous object cannot produce enormous numbers of boxes. Five
        // containers at each of four levels is 781 of them.
        fn nest(depth: usize) -> String {
            if depth == 0 {
                return r#"{"leaf": 1}"#.to_string();
            }
            let inner: Vec<String> = (0..5)
                .map(|i| format!(r#""c{i}": {}"#, nest(depth - 1)))
                .collect();
            format!("{{{}}}", inner.join(","))
        }

        let graph = doc(&nest(4)).graph(0, &HashSet::new(), &none());
        assert_eq!(graph.boxes.len(), MAX_BOXES);
        assert!(graph.omitted > 0, "it should say it stopped");
        // Breadth first, so what survives is the shallow part — the readable
        // part — rather than one branch followed to the bottom.
        let deepest = graph.boxes.iter().map(|b| b.x).fold(0f32, f32::max);
        assert!(deepest > 0.0);
    }

    #[test]
    fn a_scalar_document_is_one_box_rather_than_an_empty_pane() {
        let graph = doc("42").graph(0, &HashSet::new(), &none());
        assert_eq!(graph.boxes.len(), 1);
        assert!(graph.boxes[0].rows.is_empty());
        assert_eq!(graph.edges.len(), 0);
    }

    #[test]
    fn a_subtree_can_be_drawn_on_its_own() {
        let document = doc(r#"{"big": {"a": {"x": 1}}, "other": 2}"#);
        let big = document.resolve("$.big").unwrap();
        let graph = document.graph(big, &HashSet::new(), &none());
        assert_eq!(graph.boxes[0].path, "$.big");
        assert!(graph.boxes.iter().all(|b| b.path.starts_with("$.big")));
    }

    /* ─── Folding ──────────────────────────────────────────────────────── */

    #[test]
    fn a_folded_box_draws_none_of_what_is_under_it() {
        let source = r#"{"a": {"deep": {"deeper": 1}}, "b": 2}"#;
        let open = doc(source).graph(0, &HashSet::new(), &none());
        let shut = doc(source).graph(0, &folded(&["$.a"]), &none());

        assert_eq!(open.boxes.len(), 3, "the root, `a`, and `deep`");
        // `a` itself is still drawn — it is the root's child, and the root is
        // not folded. What folding `a` hides is everything *under* it.
        assert_eq!(shut.boxes.len(), 2);
        assert!(shut.boxes.iter().all(|b| b.path != "$.a.deep"));
        assert_eq!(shut.edges.len(), 1, "the root still joins to `a`");
        assert!(shut.boxes[1].collapsed);
    }

    #[test]
    fn a_folded_box_keeps_its_own_rows() {
        // It is still a box with fields. Folding hides the boxes under it,
        // which is a different thing from hiding what it says about itself.
        let graph = doc(r#"{"a": 1, "b": {"c": 2}}"#).graph(0, &folded(&["$"]), &none());
        assert_eq!(graph.boxes.len(), 1);
        assert_eq!(graph.boxes[0].rows.len(), 2);
        assert!(graph.boxes[0].collapsed);
    }

    #[test]
    fn folding_gives_the_room_back() {
        // The reason the fold is known over here at all: the boxes beside a
        // folded one move up. Hiding them in the webview would leave the gap.
        let source = r#"{"big": {"a": {"x": 1}, "b": {"y": 2}, "c": {"z": 3}}, "after": {"k": 1}}"#;
        let open = doc(source).graph(0, &HashSet::new(), &none());
        let shut = doc(source).graph(0, &folded(&["$.big"]), &none());
        assert!(
            shut.height < open.height,
            "{} should be shorter than {}",
            shut.height,
            open.height
        );
    }

    #[test]
    fn a_box_says_how_many_boxes_it_is_hiding() {
        let graph = doc(r#"{"a": {"x": 1}, "b": {"y": 2}, "s": "text"}"#).graph(0, &folded(&["$"]), &none());
        assert_eq!(graph.boxes[0].boxes, 2, "two containers, the string is not one");
    }

    #[test]
    fn a_box_with_only_scalars_has_nothing_to_fold() {
        // What decides whether a chevron is drawn. A control that does
        // nothing is worse than no control.
        let graph = doc(r#"{"a": 1, "b": "two"}"#).graph(0, &HashSet::new(), &none());
        assert_eq!(graph.boxes[0].boxes, 0);
    }

    #[test]
    fn folding_a_path_that_is_not_drawn_changes_nothing() {
        let source = r#"{"a": {"x": 1}}"#;
        let plain = doc(source).graph(0, &HashSet::new(), &none());
        let odd = doc(source).graph(0, &folded(&["$.nowhere", "$.a.x.y"]), &none());
        assert_eq!(plain.boxes.len(), odd.boxes.len());
    }

    #[test]
    fn an_array_of_objects_labels_its_boxes_by_position() {
        let graph = doc(r#"[{"a":1},{"b":2}]"#).graph(0, &HashSet::new(), &none());
        let labels: Vec<&str> = graph.boxes.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["array", "[0]", "[1]"]);
    }
}
