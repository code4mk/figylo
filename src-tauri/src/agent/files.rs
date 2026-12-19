//! What this conversation has already been given, and is still being
//! charged for.
//!
//! A tool result is a permanent subscription: it is re-sent on every
//! later turn until the session ends. So a file read on step 2 and read
//! again on step 9 is not two cheap calls — it is two copies of the same
//! text in every request for the rest of the conversation, and the
//! second copy buys nothing the first did not.
//!
//! This is the map that lets the second one be answered with a sentence.
//!
//! ## Why it is not a cache
//!
//! Nothing here holds the file's text. The text is in the history, which
//! is the only copy that matters, and the model can read it there. What
//! is stored is **which lines of which file the model has already been
//! handed, and what the file looked like at the time** — enough to say
//! *you have this already* and nothing more.
//!
//! ## Freshness is the whole difficulty
//!
//! An agent told it already has a file it has just edited is an agent
//! reasoning about a stale copy, which is worse than paying for the
//! read. Two guards, deliberately overlapping:
//!
//! - **Modified time and size**, checked on every answer. This is the
//!   one that holds against changes nothing here can see — `bash`
//!   running `sed -i`, the person saving in the editor, a build writing
//!   a generated file.
//! - **Forgetting the file when a tool writes to it**, which covers the
//!   case the first cannot: an edit inside the same millisecond that
//!   leaves the length unchanged.
//!
//! Neither is enough alone. Together the only way through is a change
//! that happens in the same clock tick, keeps the byte count identical,
//! and comes from somewhere this never hears about.

use std::collections::HashMap;
use std::path::Path;

/// What a file was when its lines were handed over.
///
/// Milliseconds and bytes, because that is what both guards compare and
/// neither needs more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub modified_ms: u64,
    pub size: u64,
}

impl Stamp {
    /// What the file on disk is right now, or `None` where it cannot be
    /// asked.
    ///
    /// A file that cannot be stat'd is never a hit: unknown is not
    /// unchanged, and the honest answer to "has this moved" when the
    /// question cannot be put is to read it again.
    pub fn of(path: &Path) -> Option<Self> {
        let data = std::fs::metadata(path).ok()?;
        let modified = data
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis() as u64;
        Some(Self { modified_ms: modified, size: data.len() })
    }
}

/// One file, as this conversation has seen it.
#[derive(Debug, Clone)]
struct Seen {
    stamp: Stamp,
    /// How many lines the file had when it was read.
    ///
    /// Needed because a request runs past the end of a file all the
    /// time: `read` with no arguments asks for two hundred lines, and
    /// a forty-line file answers all of it. Without this, that file
    /// would never be recognised as already held, which is the
    /// commonest read there is.
    total: usize,
    /// The line ranges handed over, 1-based and inclusive, merged as
    /// they arrive so that four overlapping reads are one span rather
    /// than four.
    spans: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct Files {
    /// Keyed by the path as the tool displays it, which is the project
    /// -relative form: `./src/main.rs` and `src/main.rs` are one file
    /// and have to be one key.
    seen: HashMap<String, Seen>,
}

impl Files {
    /// Writes down what was just handed over.
    pub fn saw(&mut self, path: &str, from: usize, to: usize, total: usize, stamp: Stamp) {
        let entry = self.seen.entry(path.to_string()).or_insert(Seen {
            stamp,
            total,
            spans: Vec::new(),
        });

        /*
          A file that has moved starts again.

          Keeping the old spans and adding the new one would be a map
          claiming the conversation holds lines 1–40 of a file that no
          longer has those lines in it.
        */
        if entry.stamp != stamp {
            entry.stamp = stamp;
            entry.spans.clear();
        }
        entry.total = total;
        entry.spans.push((from, to));
        merge(&mut entry.spans);
    }

    /// Where this range already is, if the conversation holds all of it
    /// and the file has not moved since.
    ///
    /// **Containment, not overlap.** A request half of which is already
    /// here is answered by reading it, in full, as asked: handing back
    /// the missing part alone would be giving the model something other
    /// than what it asked for, and a model that skimmed the note would
    /// then reason about lines it never saw. The saving is in the
    /// repeated read, which is the one that actually happens.
    pub fn already(&self, path: &str, from: usize, to: usize, now: Stamp) -> Option<(usize, usize)> {
        let seen = self.seen.get(path)?;
        if seen.stamp != now {
            return None;
        }
        /*
          Past the end of the file is the end of the file.

          `read` with no arguments asks for two hundred lines, and a
          forty-line file answers with forty. Comparing the request as
          written would miss every short file, which is most of them.
        */
        let to = to.min(seen.total.max(1));
        seen.spans
            .iter()
            .find(|(start, end)| *start <= from && *end >= to)
            .copied()
    }

    /// Forgets a file, because something wrote to it.
    pub fn forget(&mut self, path: &str) {
        self.seen.remove(path);
    }

    /// Forgets everything, because the conversation it described has
    /// been summarised away.
    pub fn clear(&mut self) {
        self.seen.clear();
    }

    /// How many files this conversation is holding lines of. What
    /// `/context` would show, and what a test counts.
    pub fn len(&self) -> usize {
        self.seen.len()
    }
}

/// Overlapping and touching spans become one.
///
/// Touching as well as overlapping: lines 1–40 and 41–80 are 1–80, and
/// leaving them apart would mean a later read of 20–60 — plainly held —
/// finding no single span that contains it.
fn merge(spans: &mut Vec<(usize, usize)>) {
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (from, to) in spans.drain(..) {
        match merged.last_mut() {
            Some(last) if from <= last.1.saturating_add(1) => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    *spans = merged;
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: Stamp = Stamp { modified_ms: 1_000, size: 4_096 };
    const MOVED: Stamp = Stamp { modified_ms: 2_000, size: 4_096 };

    #[test]
    fn a_range_already_handed_over_is_known_to_be_here() {
        let mut files = Files::default();
        files.saw("src/main.rs", 40, 120, 400, STAMP);

        assert_eq!(files.already("src/main.rs", 40, 120, STAMP), Some((40, 120)));
        // And any part of it, which is the commoner case: the model
        // asks for a function it has already been shown the file around.
        assert_eq!(files.already("src/main.rs", 50, 60, STAMP), Some((40, 120)));
    }

    #[test]
    fn a_range_that_runs_past_what_is_here_is_read_rather_than_half_answered() {
        // Containment, not overlap. Handing back only the missing part
        // would be answering a question nobody asked.
        let mut files = Files::default();
        files.saw("src/main.rs", 40, 120, 400, STAMP);

        assert_eq!(files.already("src/main.rs", 1, 50, STAMP), None);
        assert_eq!(files.already("src/main.rs", 100, 200, STAMP), None);
    }

    /*
      The guard the whole map rests on.

      An agent told it already has a file it has just edited is an agent
      reasoning about a copy that is no longer true, and that is worse
      than paying for the read twice.
    */
    #[test]
    fn a_file_that_has_moved_since_is_not_here_whatever_was_read_of_it() {
        let mut files = Files::default();
        files.saw("src/main.rs", 1, 200, 400, STAMP);

        assert_eq!(files.already("src/main.rs", 1, 200, MOVED), None);
        // Same instant, different length: an edit that happened inside
        // the clock's resolution still moves the size.
        let resized = Stamp { modified_ms: STAMP.modified_ms, size: STAMP.size + 1 };
        assert_eq!(files.already("src/main.rs", 1, 200, resized), None);
    }

    #[test]
    fn reading_a_file_that_moved_replaces_what_was_known_of_it() {
        // Not adds to it: the old line numbers describe a file that no
        // longer exists, and keeping them would claim the conversation
        // holds text it never saw.
        let mut files = Files::default();
        files.saw("src/main.rs", 1, 200, 400, STAMP);
        files.saw("src/main.rs", 1, 10, 400, MOVED);

        assert_eq!(files.already("src/main.rs", 1, 10, MOVED), Some((1, 10)));
        assert_eq!(
            files.already("src/main.rs", 1, 200, MOVED),
            None,
            "the old span described a file that no longer exists"
        );
    }

    #[test]
    fn two_reads_either_side_of_a_boundary_are_one_span() {
        // 1–40 and 41–80 is 1–80. Left apart, a later read of 20–60 —
        // plainly here — would find no single span holding it.
        let mut files = Files::default();
        files.saw("src/main.rs", 1, 40, 400, STAMP);
        files.saw("src/main.rs", 41, 80, 400, STAMP);

        assert_eq!(files.already("src/main.rs", 20, 60, STAMP), Some((1, 80)));
    }

    #[test]
    fn a_file_written_to_is_forgotten() {
        let mut files = Files::default();
        files.saw("src/main.rs", 1, 40, 400, STAMP);
        files.forget("src/main.rs");

        assert_eq!(files.already("src/main.rs", 1, 40, STAMP), None);
        assert_eq!(files.len(), 0);
    }

    #[test]
    fn one_file_is_not_another() {
        let mut files = Files::default();
        files.saw("src/main.rs", 1, 40, 400, STAMP);

        assert_eq!(files.already("src/other.rs", 1, 40, STAMP), None);
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn a_summarised_conversation_no_longer_holds_the_text_it_held() {
        // Compaction replaces the tool results with a summary, so the
        // lines are gone from the history and the map must say so.
        let mut files = Files::default();
        files.saw("src/main.rs", 1, 40, 400, STAMP);
        files.clear();

        assert_eq!(files.already("src/main.rs", 1, 40, STAMP), None);
    }
}
