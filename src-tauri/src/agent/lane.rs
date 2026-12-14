//! Which conversation a call is about.
//!
//! [`Surface`] answers "window or panel", and for a long time that was the
//! whole question: there was one window conversation and one panel
//! conversation, and `label/surface` named each of them exactly once.
//!
//! The window holds several projects open at once now, each with its own
//! session, its own root, its own turn in flight and its own event stream —
//! so the address needs the project in it. That is the slot: a number the
//! window mints when it opens a project and keeps for as long as that
//! project is open. It is not the path. Two lanes on one folder are two
//! conversations, which is the same answer the editor's panel has always
//! given, and a key built from the path could not tell them apart.
//!
//! The surface stays, because the things that were about the surface still
//! are: which tools are offered, which column of the ledger a turn lands in,
//! which list of past conversations is offered to resume. Those are
//! questions about the *kind* of place, and a second project in the window
//! does not change the answer to any of them.
//!
//! A lane with no slot is a surface on its own — the editor's panel, and any
//! caller from before this existed. That is what keeps the wire compatible:
//! `"window"` still means what it meant.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::agent::ledger::Surface;

/// One conversation's address: where it is drawn, and which of them it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lane {
    pub surface: Surface,
    /// Which of the window's open projects, when there is more than one.
    pub slot: Option<u32>,
}

impl Default for Lane {
    fn default() -> Self {
        Lane::window()
    }
}

impl Lane {
    pub const fn window() -> Self {
        Lane { surface: Surface::Window, slot: None }
    }

    pub const fn panel() -> Self {
        Lane { surface: Surface::Panel, slot: None }
    }

    pub const fn slot(surface: Surface, slot: u32) -> Self {
        Lane { surface, slot: Some(slot) }
    }

    /// How it travels, and how it reads in a log: `window`, `window/3`.
    ///
    /// Also an event name — `agent://event/window/3` — so the slot is a
    /// number rather than anything the webview chooses the spelling of.
    pub fn wire(self) -> String {
        match self.slot {
            Some(slot) => format!("{}/{slot}", self.surface.as_str()),
            None => self.surface.as_str().to_string(),
        }
    }

    /// What this conversation's session, root, turn and desk are filed under.
    ///
    /// The window label comes first and is followed by a `/`, which is what
    /// `forget_window` sweeps on: a slot deeper in the key does not escape
    /// the teardown.
    pub fn key(self, label: &str) -> String {
        format!("{label}/{}", self.wire())
    }

    /// The other direction, forgiving in the same way [`Surface::parse`] is:
    /// an address that cannot be read is the window, because a conversation
    /// offered in the wrong place is better than one that cannot be reached.
    pub fn parse(text: &str) -> Self {
        let (head, tail) = match text.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (text, None),
        };
        Lane {
            surface: Surface::parse(head),
            slot: tail.and_then(|slot| slot.parse().ok()),
        }
    }
}

impl Serialize for Lane {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.wire())
    }
}

impl<'de> Deserialize<'de> for Lane {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Ok(Lane::parse(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_on_its_own_still_spells_itself_the_way_it_always_did() {
        // The wire is older than the slot, and the panel never grew one.
        assert_eq!(Lane::window().wire(), "window");
        assert_eq!(Lane::panel().wire(), "panel");
        assert_eq!(Lane::parse("window"), Lane::window());
        assert_eq!(Lane::parse("panel"), Lane::panel());
    }

    #[test]
    fn a_slot_survives_the_round_trip() {
        let lane = Lane::slot(Surface::Window, 7);
        assert_eq!(lane.wire(), "window/7");
        assert_eq!(Lane::parse("window/7"), lane);
    }

    #[test]
    fn two_projects_are_two_keys_under_one_window() {
        let one = Lane::slot(Surface::Window, 1).key("main");
        let two = Lane::slot(Surface::Window, 2).key("main");
        assert_ne!(one, two);
        // And both are the window's, so closing it takes them both.
        assert!(one.starts_with("main/"));
        assert!(two.starts_with("main/"));
    }

    #[test]
    fn an_address_that_cannot_be_read_is_the_window() {
        assert_eq!(Lane::parse(""), Lane::window());
        assert_eq!(Lane::parse("nonsense"), Lane::window());
        // A slot that is not a number is no slot, not a different window.
        assert_eq!(Lane::parse("window/abc"), Lane::window());
    }
}
