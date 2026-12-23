//! The document: surfaces, the things on them, and the edits that change both.
//!
//! The assistant and the person change the canvas through the same edits. A batch applies completely or not at all.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::modules::{self, Module};
use crate::schema::{self, Kind, Place, Type};

const MAX_THINGS: usize = 1000;
const MAX_SURFACES: usize = 40;

/// Anything that can be pointed at and talked about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thing {
    pub id: String,
    /// The number a person sees and says: `#3`. It stays with the thing and is never reused on its surface.
    pub n: u32,
    pub kind: String,
    /// The settled centre, for modules in which position is part of the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[f32; 2]>,
    pub props: Map<String, Value>,
}

impl Thing {
    pub fn text(&self, field: &str) -> &str {
        self.props.get(field).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn list(&self, field: &str) -> impl Iterator<Item = &str> {
        self.props.get(field).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)
    }

    /// The things that `field` type `Ref` names, which this thing cannot exist without.
    fn anchors(&self, kind: &Kind) -> Vec<&str> {
        kind.fields
            .iter()
            .filter(|f| matches!(f.kind, Type::Ref))
            .map(|f| self.text(f.name))
            .filter(|id| !id.is_empty())
            .collect()
    }
}

/// One picture, painted by one module.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    pub id: String,
    pub module: String,
    pub title: String,
    pub options: Map<String, Value>,
    pub things: Vec<Thing>,
    next_n: u32,
    /// The number of every id there has been, so that a thing that comes back has the one people know it by.
    #[serde(skip)]
    names: BTreeMap<String, u32>,
}

impl Surface {
    pub fn module(&self) -> &'static dyn Module {
        // `open` and `Stage::load` only accept modules that exist.
        modules::find(&self.module).expect("a surface has a known module")
    }

    pub fn thing(&self, id: &str) -> Option<&Thing> {
        self.things.iter().find(|t| t.id == id)
    }

    fn kind(&self, name: &str) -> Result<&'static Kind, String> {
        let kinds = self.module().kinds();
        kinds.iter().find(|k| k.name == name).ok_or_else(|| {
            let known: Vec<_> = kinds.iter().map(|k| k.name).collect();
            format!("a {} has no kind `{name}`; it has {}", self.module, known.join(", "))
        })
    }

    /// The id behind an id or a call number.
    pub fn resolve(&self, name: &str) -> Result<String, String> {
        let found = match name.strip_prefix('#').and_then(|n| n.parse::<u32>().ok()) {
            Some(n) => self.things.iter().find(|t| t.n == n),
            None => self.thing(name),
        };
        found.map(|t| t.id.clone()).ok_or_else(|| format!("there is no `{name}` on surface `{}`", self.id))
    }

    /// Replaces call numbers by ids in every reference, and refuses references to nothing.
    fn link_up(&mut self) -> Result<(), String> {
        for i in 0..self.things.len() {
            let kind = self.kind(&self.things[i].kind)?;
            for field in kind.fields {
                let Some(value) = self.things[i].props.get(field.name) else { continue };
                let resolve = |name: &str| {
                    let owner = &self.things[i];
                    self.resolve(name).map_err(|e| format!("`{}` of {} `{}`: {e}", field.name, owner.kind, owner.id))
                };
                let linked = match field.kind {
                    Type::Ref => json!(resolve(value.as_str().unwrap_or_default())?),
                    Type::Refs => {
                        let mut ids: Vec<String> = Vec::new();
                        for name in self.things[i].list(field.name) {
                            let id = resolve(name)?;
                            if !ids.contains(&id) {
                                ids.push(id);
                            }
                        }
                        json!(ids)
                    }
                    Type::Place => match Place::parse(value) {
                        Some(Place::Beside(id, _)) => {
                            let direction = value.as_str().unwrap_or_default().trim_end().trim_end_matches(&id);
                            json!(format!("{direction}{}", resolve(&id)?))
                        }
                        Some(Place::Between(a, b)) => json!(format!("between {} and {}", resolve(&a)?, resolve(&b)?)),
                        _ => continue,
                    },
                    _ => continue,
                };
                self.things[i].props.insert(field.name.to_owned(), linked);
            }
        }
        Ok(())
    }

    /// Removes a thing, everything anchored to it, and its name from lists.
    fn remove(&mut self, id: &str) {
        let mut gone = vec![id.to_owned()];
        while let Some(id) = gone.pop() {
            // References from the same batch may still use the number.
            let number = self.thing(&id).map(|t| format!("#{}", t.n)).unwrap_or_default();
            let named = |name: &str| name == id || name == number;
            self.things.retain(|t| t.id != id);
            let kinds = self.module().kinds();
            for thing in &mut self.things {
                let Some(kind) = kinds.iter().find(|k| k.name == thing.kind) else { continue };
                for field in kind.fields.iter().filter(|f| matches!(f.kind, Type::Refs)) {
                    if let Some(Value::Array(items)) = thing.props.get_mut(field.name) {
                        items.retain(|item| !item.as_str().is_some_and(named));
                    }
                }
                if thing.anchors(kind).into_iter().any(named) && !gone.contains(&thing.id) {
                    gone.push(thing.id.clone());
                }
            }
        }
    }

    /// The surface in words: what the assistant sees.
    pub fn describe(&self) -> String {
        let things = self.things.iter().map(|t| format!("\n{}", self.describe_thing(t)));
        self.describe_head() + &things.collect::<String>()
    }

    pub fn describe_head(&self) -> String {
        let mut text =
            format!("Surface `{}`: {} \"{}\", {} things", self.id, self.module, self.title, self.things.len());
        for (name, value) in &self.options {
            text += &format!(", {name} {}", plain(value));
        }
        text
    }

    pub fn describe_thing(&self, thing: &Thing) -> String {
        let mut text = format!("#{} {} {}", thing.n, thing.id, thing.kind);
        for (name, value) in &thing.props {
            text += &format!(" {name}:{value}");
        }
        if let Some([x, y]) = thing.pos {
            text += &format!(" at:[{x:.0},{y:.0}]");
        }
        text
    }
}

fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

/// Everything on the canvas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub surfaces: Vec<Surface>,
    /// The surfaces in view, in reading order. The first one is current: edits go there if they name no surface and
    /// none was opened before them.
    pub shown: Vec<String>,
    /// The ids of surfaces that are gone. A new one cannot have them: words about the old one may still be on their way,
    /// and undo can bring it back.
    #[serde(skip)]
    retired: BTreeSet<String>,
    /// The numbers in surfaces that were only a draft, in case the assistant tries again.
    #[serde(skip)]
    tried: BTreeMap<String, (u32, BTreeMap<String, u32>)>,
}

/// The result of a batch of edits.
#[derive(Debug)]
pub struct Applied {
    pub stage: Stage,
    /// Things that are new, with their surface: how the assistant learns their numbers.
    pub added: Vec<(String, u32, String)>,
}

impl Stage {
    /// Reads a saved stage, and refuses one that this version could not paint.
    pub fn load(text: &str) -> Result<Self, String> {
        let mut stage: Stage = serde_json::from_str(text).map_err(|e| e.to_string())?;
        for surface in &mut stage.surfaces {
            let module =
                modules::find(&surface.module).ok_or_else(|| format!("unknown module `{}`", surface.module))?;
            // The checks every batch of edits goes through. They change nothing in a stage that passed them before.
            surface.link_up()?;
            module.settle(surface)?;
            surface.names = surface.things.iter().map(|t| (t.id.clone(), t.n)).collect();
        }
        match stage.shown.iter().find(|id| stage.surface(id).is_none()) {
            Some(id) => Err(format!("shows `{id}`, which does not exist")),
            None => Ok(stage),
        }
    }

    pub fn surface(&self, id: &str) -> Option<&Surface> {
        self.surfaces.iter().find(|s| s.id == id)
    }

    /// The surfaces a person sees.
    pub fn in_view(&self) -> impl Iterator<Item = &Surface> {
        self.shown.iter().filter_map(|id| self.surface(id))
    }

    /// The surfaces in view, and the names of the others.
    pub fn describe(&self) -> String {
        if self.surfaces.is_empty() {
            return "The canvas is empty.".into();
        }
        let mut parts: Vec<String> = self.in_view().map(Surface::describe).collect();
        let hidden = self.surfaces.iter().filter(|s| !self.shown.contains(&s.id));
        let hidden: Vec<_> = hidden.map(|s| format!("`{}` ({} \"{}\")", s.id, s.module, s.title)).collect();
        if !hidden.is_empty() {
            parts.push(format!("Not in view: {}", hidden.join(", ")));
        }
        parts.join("\n\n")
    }

    pub fn current(&self) -> Option<&Surface> {
        self.shown.first().and_then(|id| self.surface(id))
    }

    /// Never gives out a number again that `other`, a draft or another state of this stage, has given to something else.
    pub fn keep_numbers(&mut self, other: &Stage) {
        let known = other.surfaces.iter().map(|s| (&s.id, s.next_n, &s.names));
        for (id, next_n, names) in known.chain(other.tried.iter().map(|(id, (next_n, names))| (id, *next_n, names))) {
            let (next, all) = match self.surfaces.iter_mut().find(|s| s.id == *id) {
                Some(surface) => (&mut surface.next_n, &mut surface.names),
                None => {
                    let (next, all) = self.tried.entry(id.clone()).or_default();
                    (next, all)
                }
            };
            *next = next_n.max(*next);
            for (id, n) in names {
                all.entry(id.clone()).or_insert(*n);
            }
        }
    }

    /// Takes the place of `other` in the history. Surfaces that only `other` has stay reserved for coming back.
    pub fn succeed(&mut self, other: &Stage) {
        self.keep_numbers(other);
        self.retired.extend(other.retired.iter().cloned());
        self.retired.extend(other.surfaces.iter().map(|s| s.id.clone()));
        let there = &self.surfaces;
        self.retired.retain(|id| there.iter().all(|s| s.id != *id));
    }

    /// Applies all edits, or explains which one is wrong and changes nothing.
    pub fn apply(&self, edits: &[Value]) -> Result<Applied, String> {
        let mut stage = self.clone();
        let mut touched: Vec<String> = Vec::new();
        // What was opened last is what the edits after it are about, even if something else stands first in view.
        let mut opened = None;
        for (i, edit) in edits.iter().enumerate() {
            let surface = stage
                .edit(edit, opened.as_ref())
                .map_err(|e| format!("Edit {} is wrong: {e}. Nothing was changed.", i + 1))?;
            if edit["op"] == "open" {
                opened = surface.clone();
            }
            touched.extend(surface.filter(|id| !touched.contains(id)));
        }
        let mut added = Vec::new();
        for id in touched {
            // A surface can be closed again later in the same batch.
            let Some(surface) = stage.surfaces.iter_mut().find(|s| s.id == id) else { continue };
            let settled = surface.link_up().and_then(|()| surface.module().settle(surface));
            settled.map_err(|e| format!("{}. Nothing was changed.", capitalized(&e)))?;
            let before = self.surface(&id);
            let new =
                surface.things.iter().filter(|t| before.and_then(|s| s.thing(&t.id)).is_none_or(|old| old.n != t.n));
            added.extend(new.map(|t| (surface.id.clone(), t.n, t.id.clone())));
        }
        Ok(Applied { stage, added })
    }

    /// Applies one edit and returns the surface whose things it changed. Unless the edit names one, that is `opened`.
    fn edit(&mut self, edit: &Value, opened: Option<&String>) -> Result<Option<String>, String> {
        let mut edit = edit.as_object().ok_or("an edit is an object such as {\"op\":\"put\", ...}")?.clone();
        // `put` is by far the most common edit, so it may be left out.
        let op = take_text(&mut edit, "op")?.unwrap_or_else(|| "put".into());
        let named = take_text(&mut edit, "surface")?;
        if op == "open" {
            return self.open(named, edit).map(Some);
        }
        if op == "show" {
            let mut ids: Vec<String> = Vec::new();
            for id in take_ids(&mut edit, "surfaces")? {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            no_more(&op, &edit)?;
            if let Some(id) = ids.iter().find(|id| self.surface(id).is_none()) {
                return Err(self.no_surface(id));
            }
            self.shown = ids;
            return Ok(None);
        }
        if op == "close" && named.is_none() {
            return Err("`close` needs a `surface`, because it deletes it".into());
        }
        let id = named
            .or_else(|| opened.cloned())
            .or_else(|| self.current().map(|s| s.id.clone()))
            .ok_or("nothing is open yet; start with {\"op\":\"open\", ...}")?;
        let missing = self.no_surface(&id);
        let index = self.surfaces.iter().position(|s| s.id == id).ok_or(missing)?;
        let surface = &mut self.surfaces[index];
        match op.as_str() {
            "put" => put(surface, edit)?,
            "set" => {
                for id in take_ids(&mut edit, "id")? {
                    let id = surface.resolve(&id)?;
                    let thing = surface.things.iter().position(|t| t.id == id).expect("resolved");
                    let kind = surface.kind(&surface.things[thing].kind)?;
                    schema::merge(
                        &format!("{} `{id}`", kind.name),
                        kind.fields,
                        &edit,
                        &mut surface.things[thing].props,
                    )?;
                    surface.module().edited(surface, &id, &edit);
                }
            }
            "remove" => {
                let ids = take_ids(&mut edit, "id")?;
                no_more(&op, &edit)?;
                let ids: Vec<_> = ids.iter().map(|id| surface.resolve(id)).collect::<Result<_, _>>()?;
                surface.module().removing(surface);
                ids.iter().for_each(|id| surface.remove(id));
            }
            "tidy" => {
                no_more(&op, &edit)?;
                if !surface.module().tidies() {
                    return Err(format!("a {} has nothing to arrange; change its things instead", surface.module));
                }
                surface.things.iter_mut().for_each(|t| t.pos = None);
            }
            "close" => {
                no_more(&op, &edit)?;
                self.surfaces.remove(index);
                self.retired.insert(id.clone());
                self.shown.retain(|s| *s != id);
                if self.shown.is_empty() {
                    self.shown.extend(self.surfaces.last().map(|s| s.id.clone()));
                }
                return Ok(None);
            }
            _ => return Err(format!("there is no op `{op}`; the ops are open, put, set, remove, tidy, show, close")),
        }
        Ok(Some(id))
    }

    /// Creates a surface, or changes the title and options of one that exists. Either way it is in view afterwards.
    fn open(&mut self, id: Option<String>, mut edit: Map<String, Value>) -> Result<String, String> {
        let id = id.ok_or("`open` needs a `surface`: a short id for it")?;
        check_id(&id)?;
        let module = take_text(&mut edit, "module")?;
        let title = take_text(&mut edit, "title")?;
        let index = match self.surfaces.iter().position(|s| s.id == id) {
            Some(index) => index,
            None => {
                let module = module.clone().ok_or("`open` needs a `module`")?;
                if modules::find(&module).is_none() {
                    let known: Vec<_> = modules::ALL.iter().map(|m| m.name()).collect();
                    return Err(format!("there is no module `{module}`; there is {}", known.join(", ")));
                }
                if self.surfaces.len() >= MAX_SURFACES {
                    return Err(format!("there are already {MAX_SURFACES} surfaces; close one first"));
                }
                if self.retired.contains(&id) {
                    return Err(format!("there was a surface `{id}` before; give the new one another id"));
                }
                let title = title.clone().unwrap_or_default();
                let (next_n, names) = self.tried.get(&id).cloned().unwrap_or_default();
                self.surfaces.push(Surface {
                    id: id.clone(),
                    module,
                    title,
                    options: Map::new(),
                    things: vec![],
                    next_n: next_n.max(1),
                    names,
                });
                self.surfaces.len() - 1
            }
        };
        if !self.shown.contains(&id) {
            self.shown = vec![id.clone()];
        }
        let surface = &mut self.surfaces[index];
        if module.is_some_and(|m| m != surface.module) {
            return Err(format!("`{id}` is already a {}; open a new surface instead", surface.module));
        }
        if let Some(title) = title {
            surface.title = title;
        }
        schema::merge(&format!("{} `{id}`", surface.module), surface.module().options(), &edit, &mut surface.options)?;
        Ok(id)
    }

    fn no_surface(&self, id: &str) -> String {
        let known: Vec<_> = self.surfaces.iter().map(|s| s.id.as_str()).collect();
        format!(
            "there is no surface `{id}`; there is {}",
            if known.is_empty() { "none yet".into() } else { known.join(", ") }
        )
    }
}

/// Adds a thing, or replaces one while keeping its number and place.
fn put(surface: &mut Surface, mut edit: Map<String, Value>) -> Result<(), String> {
    let kind = take_text(&mut edit, "kind")?;
    let id = take_text(&mut edit, "id")?;
    let existing = match &id {
        Some(id) if id.starts_with('#') || surface.thing(id).is_some() => {
            let id = surface.resolve(id)?;
            surface.things.iter().position(|t| t.id == id)
        }
        _ => None,
    };
    let kind = match (kind, existing) {
        (Some(kind), _) => kind,
        (None, Some(i)) => surface.things[i].kind.clone(),
        (None, None) => return Err("`put` needs a `kind`".into()),
    };
    let kind = surface.kind(&kind)?;
    let known = id.as_ref().and_then(|id| surface.names.get(id)).copied();
    // Not a name that something else had.
    let free = |n: &u32| !surface.names.contains_key(&format!("{}-{n}", kind.name));
    let next = || if id.is_some() { surface.next_n } else { (surface.next_n..).find(free).unwrap() };
    let n = existing.map(|i| surface.things[i].n).or(known).unwrap_or_else(next);
    let id = match (existing, id) {
        (Some(i), _) => surface.things[i].id.clone(),
        (None, Some(id)) => id,
        (None, None) => format!("{}-{n}", kind.name),
    };
    check_id(&id)?;
    let mut props = Map::new();
    schema::merge(&format!("{} `{id}`", kind.name), kind.fields, &edit, &mut props)?;
    match existing {
        Some(i) => {
            let pos = surface.things[i].pos;
            surface.things[i] = Thing { id, n, kind: kind.name.into(), pos, props };
        }
        None => {
            if surface.things.len() >= MAX_THINGS {
                return Err(format!("`{}` already holds {MAX_THINGS} things", surface.id));
            }
            if surface.thing(&id).is_some() {
                return Err(format!("`{id}` is taken; choose another id"));
            }
            surface.next_n = surface.next_n.max(n + 1);
            surface.names.insert(id.clone(), n);
            surface.things.push(Thing { id, n, kind: kind.name.into(), pos: None, props });
        }
    }
    Ok(())
}

/// Ids appear inside spoken places and links, so they are single plain words.
fn check_id(id: &str) -> Result<(), String> {
    let plain = id.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if plain && !id.is_empty() && id.chars().count() <= 60 {
        return Ok(());
    }
    Err(format!("`{id}` cannot be an id; use letters, digits, - and _"))
}

fn take_text(edit: &mut Map<String, Value>, field: &str) -> Result<Option<String>, String> {
    match edit.shift_remove(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(other) => Err(format!("`{field}` must be text, not {other}")),
    }
}

/// One id or a list of them.
fn take_ids(edit: &mut Map<String, Value>, field: &str) -> Result<Vec<String>, String> {
    let ids: Vec<String> = match edit.shift_remove(field) {
        Some(Value::String(id)) => vec![id],
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => {
            items.iter().filter_map(Value::as_str).map(str::to_owned).collect()
        }
        _ => vec![],
    };
    if ids.is_empty() { Err(format!("`{field}` must be an id or a list of ids")) } else { Ok(ids) }
}

fn no_more(op: &str, edit: &Map<String, Value>) -> Result<(), String> {
    match edit.keys().next() {
        Some(extra) => Err(format!("`{op}` has no field `{extra}`")),
        None => Ok(()),
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn stage(edits: Value) -> Stage {
        Stage::default().apply(edits.as_array().unwrap()).unwrap().stage
    }

    fn board() -> Stage {
        stage(json!([
            {"op": "open", "surface": "plan", "module": "board", "title": "Plan"},
            {"kind": "link", "id": "ab", "from": "a", "to": "b"},
            {"kind": "card", "id": "a", "title": "First"},
            {"kind": "card", "id": "b", "title": "Second"},
            {"kind": "group", "id": "g", "title": "Both", "of": ["a", "#3"]},
        ]))
    }

    fn ids(stage: &Stage) -> Vec<&str> {
        stage.current().unwrap().things.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn a_batch_may_refer_to_things_it_adds_later() {
        let stage = board();
        assert_eq!(ids(&stage), ["ab", "a", "b", "g"]);
        assert_eq!(stage.current().unwrap().thing("g").unwrap().props["of"], json!(["a", "b"]));
    }

    #[test]
    fn a_wrong_edit_changes_nothing_and_is_named() {
        let error =
            board().apply(&[json!({"op": "remove", "id": "a"}), json!({"op": "set", "id": "zzz"})]).unwrap_err();
        assert_eq!(error, "Edit 2 is wrong: there is no `zzz` on surface `plan`. Nothing was changed.");
        let error = board().apply(&[json!({"kind": "link", "from": "a", "to": "nowhere"})]).unwrap_err();
        assert_eq!(error, "`to` of link `link-5`: there is no `nowhere` on surface `plan`. Nothing was changed.");
    }

    #[test]
    fn a_list_of_ids_is_taken_whole_or_not_at_all() {
        let error = board().apply(&[json!({"op": "remove", "id": ["a", 3]})]).unwrap_err();
        assert!(error.contains("must be an id or a list of ids"), "{error}");
        let shown = board().apply(&[json!({"op": "show", "surfaces": ["plan", "plan"]})]).unwrap().stage.shown;
        assert_eq!(shown, ["plan"]);
    }

    #[test]
    fn removing_a_thing_takes_its_links_and_leaves_its_group() {
        let stage = board().apply(&[json!({"op": "remove", "id": "#2"})]).unwrap().stage;
        assert_eq!(ids(&stage), ["b", "g"]);
        assert_eq!(stage.current().unwrap().thing("g").unwrap().props["of"], json!(["b"]));
    }

    #[test]
    fn numbers_are_never_reused_and_survive_replacement() {
        let edits = [
            json!({"op": "remove", "id": "g"}),
            json!({"kind": "card", "id": "c", "title": "Third"}),
            json!({"kind": "note", "id": "a", "text": "Now a note"}),
        ];
        let applied = board().apply(&edits).unwrap();
        assert_eq!(applied.added, [("plan".to_owned(), 5, "c".to_owned())]);
        let a = applied.stage.current().unwrap().thing("a").unwrap().clone();
        assert_eq!((a.n, a.kind.as_str()), (2, "note"));
        assert_eq!(a.pos, board().current().unwrap().thing("a").unwrap().pos);
    }

    #[test]
    fn a_thing_that_comes_back_has_its_number_again() {
        let edits = [json!({"op": "remove", "id": "a"}), json!({"kind": "card", "id": "c", "title": "New"})];
        let without = board().apply(&edits).unwrap().stage;
        let applied = without.apply(&[json!({"kind": "note", "id": "a", "text": "Again"})]).unwrap();
        assert_eq!(applied.added, [("plan".to_owned(), 2, "a".to_owned())]);
        let more = applied.stage.apply(&[json!({"kind": "note", "text": "x"})]).unwrap();
        assert_eq!(more.added, [("plan".to_owned(), 6, "note-6".to_owned())]);
    }

    #[test]
    fn the_id_of_a_closed_surface_is_not_used_again() {
        let anew =
            [json!({"op": "close", "surface": "plan"}), json!({"op": "open", "surface": "plan", "module": "board"})];
        let error = board().apply(&anew).unwrap_err();
        assert!(error.starts_with("Edit 2 is wrong: there was a surface `plan` before"), "{error}");
        let closed = board().apply(&anew[..1]).unwrap().stage;
        assert!(closed.apply(&anew[1..]).is_err());
    }

    #[test]
    fn removing_takes_references_by_number_from_the_same_batch() {
        let edits = [json!({"kind": "link", "from": "#2", "to": "b"}), json!({"op": "remove", "id": "a"})];
        assert_eq!(ids(&board().apply(&edits).unwrap().stage), ["b", "g"]);
    }

    #[test]
    fn surfaces_open_change_show_and_close() {
        let stage = board()
            .apply(&[json!({"op": "open", "surface": "other", "module": "board", "flow": "down"})])
            .unwrap()
            .stage;
        assert_eq!(stage.shown, ["other"]);
        let stage = stage
            .apply(&[
                json!({"op": "open", "surface": "plan", "title": "New title"}),
                json!({"op": "show", "surfaces": ["plan", "other"]}),
            ])
            .unwrap()
            .stage;
        assert_eq!(stage.surface("plan").unwrap().title, "New title");
        assert_eq!(stage.surface("plan").unwrap().things.len(), 4);
        assert_eq!(stage.shown, ["plan", "other"]);
        assert!(stage.apply(&[json!({"op": "close"})]).unwrap_err().contains("needs a `surface`"));
        let stage = stage.apply(&[json!({"op": "close", "surface": "plan"})]).unwrap().stage;
        assert_eq!(stage.shown, ["other"]);
    }

    #[test]
    fn opening_a_surface_again_brings_it_back_for_the_edits_that_follow() {
        let stage = board().apply(&[json!({"op": "open", "surface": "other", "module": "board"})]).unwrap().stage;
        let edits = [json!({"op": "open", "surface": "plan"}), json!({"kind": "note", "text": "x"})];
        let applied = stage.apply(&edits).unwrap();
        assert_eq!(applied.stage.shown, ["plan"]);
        assert_eq!(applied.added, [("plan".to_owned(), 5, "note-5".to_owned())]);
        // The same holds when it is in view already, but not first.
        let both = stage.apply(&[json!({"op": "show", "surfaces": ["other", "plan"]})]).unwrap().stage;
        let applied = both.apply(&edits).unwrap();
        assert_eq!(applied.stage.shown, ["other", "plan"]);
        assert_eq!(applied.added, [("plan".to_owned(), 5, "note-5".to_owned())]);
    }

    #[test]
    fn a_saved_stage_loads_again_and_a_broken_one_is_refused() {
        let stage = board();
        assert_eq!(Stage::load(&serde_json::to_string(&stage).unwrap()).unwrap(), stage);
        let broken = serde_json::to_string(&stage).unwrap().replace("\"module\":\"board\"", "\"module\":\"gone\"");
        assert_eq!(Stage::load(&broken).unwrap_err(), "unknown module `gone`");
        let circle = serde_json::to_string(&stage).unwrap().replace("[\"a\",\"b\"]", "[\"g\"]");
        assert!(Stage::load(&circle).unwrap_err().contains("cannot hold `g`"));
    }
}
