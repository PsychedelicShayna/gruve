//! Modules: the ways the canvas can paint.
//!
//! A module declares its vocabulary and turns a surface into a scene. Addressing, validation, undo, storage, animation
//! and gestures are shared, so adding one means adding a file here and a line in [`ALL`].

mod board;
mod chart;
pub mod chat;
mod kanban;
mod layered;
pub mod picture;
mod sketch;
mod space;

use serde_json::{Map, Value, json};

use crate::scene::Scene;
use crate::schema::{Field, Kind};
use crate::stage::{Surface, Thing};

/// Something a person did to a thing with a pointer.
#[derive(Clone, Copy, Debug)]
pub enum Gesture {
    /// Dropped with its centre at this point.
    Move([f32; 2]),
    /// Pulled at a corner until it is this wide and this high. Its centre stays.
    Resize([f32; 2]),
}

pub trait Module: Sync {
    /// What `open` calls it.
    fn name(&self) -> &'static str;

    /// When to use it, for the assistant.
    fn purpose(&self) -> &'static str;

    /// The kinds of things it can show.
    fn kinds(&self) -> &'static [Kind];

    /// Settings of the whole surface, given to `open`.
    fn options(&self) -> &'static [Field] {
        &[]
    }

    /// Anything the vocabulary does not say by itself, with an example.
    fn guide(&self) -> &'static str;

    /// Called after every batch of edits: checks what the schema cannot, and gives new things a lasting place.
    fn settle(&self, _surface: &mut Surface) -> Result<(), String> {
        Ok(())
    }

    /// Whether `tidy` means anything here. If not, everything is where it is for a reason.
    fn tidies(&self) -> bool {
        true
    }

    /// Called right after `put` or `set` gave a thing these fields, with how it was until then.
    fn edited(&self, _surface: &mut Surface, _id: &str, _given: &Map<String, Value>, _before: Option<&Thing>) {}

    /// The things that are elsewhere only because others made room or left some. A person `held` some of the others.
    fn shifted<'a>(&self, _before: &Surface, _now: &'a Surface, _held: &[&str]) -> Vec<&'a str> {
        Vec::new()
    }

    /// Called before the things with these ids are removed, and with them what cannot exist without them.
    fn removing(&self, _surface: &mut Surface, _ids: &[String]) -> Result<(), String> {
        Ok(())
    }

    fn paint(&self, surface: &Surface) -> Scene;

    /// The edits a gesture stands for. A gesture that means nothing here gives none.
    fn gesture(&self, _surface: &Surface, id: &str, gesture: Gesture) -> Vec<Value> {
        match gesture {
            Gesture::Move(to) => vec![json!({"op": "set", "id": id, "at": to})],
            Gesture::Resize(_) => vec![],
        }
    }

    /// The point of a thing that a `Move` puts somewhere: where its node is. `None` for what has no place of its own.
    fn anchor(&self, surface: &Surface, id: &str) -> Option<[f32; 2]> {
        surface.thing(id)?.pos
    }

    /// The edits that move a thing by this much and do nothing else, for when it goes along with others.
    fn carry(&self, surface: &Surface, id: &str, by: [f32; 2]) -> Vec<Value> {
        let to = self.anchor(surface, id).map(|at| [at[0] + by[0], at[1] + by[1]]);
        to.map(|to| self.gesture(surface, id, Gesture::Move(to))).unwrap_or_default()
    }

    /// The edits that move several things by this much; the first is the one that is dragged.
    fn carry_all(&self, surface: &Surface, ids: &[&str], by: [f32; 2]) -> Vec<Value> {
        ids.iter().flat_map(|id| self.carry(surface, id, by)).collect()
    }

    /// Whether two things can be moved in one go. Where a place means an order, only things of one kind can.
    fn together(&self, _surface: &Surface, _id: &str, _other: &str) -> bool {
        true
    }

    /// What a pointer can do with a thing once it is pointed at, beyond the drag its node allows: `"move"` for one
    /// that is otherwise only a target, `"size"` for one that can be made larger and smaller.
    fn handle(&self, _surface: &Surface, _thing: &Thing) -> Option<&'static str> {
        None
    }
}

/// The edit that makes a thing, which is `now` this big, as big as `size`. Back at the size it has, it keeps what was
/// written about its size, or that nothing was, so that a pull out and back changes nothing.
pub fn sized(thing: &Thing, now: [f32; 2], size: [f32; 2]) -> Value {
    let size = if size == now { thing.props.get("size").cloned().unwrap_or(Value::Null) } else { json!(size) };
    json!({"op": "set", "id": thing.id, "size": size})
}

pub const ALL: &[&dyn Module] = &[&board::Board, &chart::Chart, &kanban::Kanban, &sketch::Sketch, &space::InSpace];

pub fn find(name: &str) -> Option<&'static dyn Module> {
    // chats (module): found by name, so that a canvas that holds a chat opens, but not in `ALL` and so not in the guide.
    let chat = || (name == chat::NAME).then_some(&chat::Chat as &dyn Module);
    ALL.iter().copied().find(|m| m.name() == name).or_else(chat)
}

/// Paints a surface for a viewport.
// chats (module): a feed's page is not part of its surface, so a chat is painted with the store in hand. `beside`
// says that another surface is in view with it: see `chat::scene`.
pub fn paint(surface: &Surface, feeds: &crate::feeds::Feeds, beside: bool) -> Scene {
    if surface.module == chat::NAME { chat::paint(surface, feeds, beside) } else { surface.module().paint(surface) }
}

/// How to write edits, for the assistant. It is generated from what the modules declare.
pub fn guide() -> String {
    let mut text = String::from(EDITS);
    text += &format!("\nColours: {}.\n", crate::schema::COLORS.join(", "));
    for module in ALL {
        text += &format!("\n## {}\n{}.\n{}\n", module.name(), module.purpose(), module.guide());
        if !module.options().is_empty() {
            text += &format!("Options for `open`: {}\n", crate::schema::describe(module.options()));
        }
        // Browser lane: a canvas without pages does not speak of them.
        for kind in module.kinds().iter().filter(|kind| crate::browser::tile::told(kind)) {
            text += &format!("- {}\n", kind.guide());
        }
    }
    text
}

const EDITS: &str = r##"The canvas holds surfaces. Each is painted by one module and holds things of the kinds that module knows. Every thing has an `id` that you choose and a number such as #3 that the person sees and says. Either one names it.

Edits, in a list that applies completely or not at all:
- {"op":"open","surface":ID,"module":NAME,"title":TEXT} creates a surface, or changes the title and options of one that exists, and brings it into view.
- {"op":"put","id":ID,"kind":KIND, ...fields} adds a thing, or replaces it. `op` may be left out here.
- {"op":"set","id":ID or [IDS], ...fields} changes only these fields. null clears one.
- {"op":"remove","id":ID or [IDS]}
- {"op":"tidy"} arranges the surface again.
- {"op":"show","surfaces":[IDS]} puts one or more surfaces in view.
- {"op":"close","surface":ID} deletes a surface. A new one cannot have the same id.
Edits are for the surface that was opened before them in the list, or else for the one the call names. A single edit can name another with "surface":ID. Fields marked * are required.
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::Stage;

    /// The examples in the guide are what the assistant copies, so they have to work.
    #[test]
    fn every_example_in_the_guide_applies_and_paints() {
        for module in ALL {
            let (_, example) = module.guide().split_once("Example: ").expect("every module has an example");
            let edits: Vec<Value> = serde_json::from_str(example).unwrap();
            let stage = Stage::default().apply(&edits).unwrap().stage;
            let surface = stage.current().unwrap();
            assert_eq!(surface.module, module.name());
            let nodes = module.paint(surface).nodes;
            for thing in &surface.things {
                assert!(nodes.iter().any(|n| n.thing.as_ref() == Some(&thing.id)), "{} is not painted", thing.id);
            }
        }
    }

    #[test]
    fn the_guide_names_every_kind() {
        let guide = guide();
        for kind in ALL.iter().flat_map(|m| m.kinds()).filter(|kind| crate::browser::tile::told(kind)) {
            assert!(guide.contains(&format!("- {}: {}", kind.name, kind.about)));
        }
        // chats: what only a tool of the experiment writes is in no guide, with or without a feed.
        let task = kanban::Kanban.kinds().iter().find(|kind| kind.name == "task").unwrap();
        assert!(task.fields.iter().any(|field| field.name == "source") && !task.guide().contains("source"));
    }
}
