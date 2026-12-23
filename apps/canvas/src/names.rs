//! What ids and numbers have meant since the canvas was opened.
//!
//! Words, calls and drags can arrive after the thing they are about has changed or gone, and undo can bring it back. They
//! still mean the right one, because an id or a number that was seen once never goes to anything else. This is no part of
//! the document, so undo does not touch it, and it also knows what was only shown in a draft.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::stage::{Applied, Stage};

#[derive(Clone, Debug, Default)]
pub struct Names {
    surfaces: BTreeMap<String, Numbers>,
    /// The surfaces there have been, apart from those that were only drafts. The assistant can try again with these.
    opened: BTreeSet<String>,
    /// The ids made for edits that came without one, by call and place in it. Drafts are painted again and again.
    made: BTreeMap<(u64, usize), String>,
}

#[derive(Clone, Debug, Default)]
struct Numbers {
    next: u32,
    of: BTreeMap<String, u32>,
}

impl Names {
    /// For a stage without a past.
    pub fn of(stage: &Stage) -> Self {
        let mut names = Self::default();
        for surface in &stage.surfaces {
            names.surfaces.entry(surface.id.clone()).or_default().next = surface.next_n;
            surface.things.iter().for_each(|t| names.give(&surface.id, &t.id, t.n));
            names.opened.insert(surface.id.clone());
        }
        names
    }

    pub fn number(&self, surface: &str, id: &str) -> Option<u32> {
        self.surfaces.get(surface)?.of.get(id).copied()
    }

    /// The first number that was never used on a surface.
    pub fn next(&self, surface: &str) -> u32 {
        self.surfaces.get(surface).map_or(1, |s| s.next.max(1))
    }

    pub fn give(&mut self, surface: &str, id: &str, n: u32) {
        let numbers = self.surfaces.entry(surface.to_owned()).or_default();
        numbers.of.insert(id.to_owned(), n);
        numbers.next = numbers.next.max(n + 1);
    }

    /// Whether there was a surface of this name. It is for the stage to say whether it is still there.
    pub fn had(&self, surface: &str) -> bool {
        self.opened.contains(surface)
    }

    pub fn close(&mut self, surface: &str) {
        self.opened.insert(surface.to_owned());
    }

    /// Remembers what a draft shows.
    pub fn show(&mut self, call: u64, applied: &Applied) {
        for (surface, numbers) in &applied.names.surfaces {
            numbers.of.iter().for_each(|(id, n)| self.give(surface, id, *n));
        }
        self.made.extend(applied.made.iter().map(|(i, id)| ((call, *i), id.clone())));
    }

    /// Remembers what has become part of the canvas.
    pub fn keep(&mut self, applied: &Applied) {
        self.show(0, applied);
        self.made.retain(|(call, _), _| *call != 0);
        self.opened.extend(applied.names.opened.iter().cloned());
        self.opened.extend(applied.stage.surfaces.iter().map(|s| s.id.clone()));
    }

    /// Gives edits that came without an id the one that was made for them before.
    pub fn complete(&self, stage: &Stage, call: u64, edits: &[Value]) -> Vec<Value> {
        let mut edits = edits.to_vec();
        for ((_, i), id) in self.made.range((call, 0)..=(call, usize::MAX)) {
            let Some(edit) = edits.get_mut(*i).filter(|edit| edit.is_object() && edit["id"].is_null()) else {
                continue;
            };
            // Unless someone took it on purpose meanwhile.
            if stage.surface(edit["surface"].as_str().unwrap_or_default()).is_none_or(|s| s.thing(id).is_none()) {
                edit["id"] = json!(id);
            }
        }
        edits
    }

    /// Forgets the ids made for calls that are over.
    pub fn end(&mut self, goes_on: impl Fn(u64) -> bool) {
        self.made.retain(|(call, _), _| goes_on(*call));
    }
}
