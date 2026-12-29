//! The document: surfaces, the things on them, and the edits that change both.
//!
//! The assistant and the person change the canvas through the same edits. A batch applies completely or not at all.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::embed;
use crate::modules::{self, Module};
use crate::names::Names;
use crate::schema::{self, Kind, Place, Spot, Type};

const MAX_THINGS: usize = 1000;
pub(crate) const MAX_SURFACES: usize = 40;

/// Anything that can be pointed at and talked about.
#[derive(Clone, Debug, Serialize, Deserialize)]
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

impl PartialEq for Thing {
    fn eq(&self, other: &Self) -> bool {
        let same = |(name, value)| other.props.get(name).is_some_and(|there| same(value, there));
        (&self.id, self.n, &self.kind, self.pos) == (&other.id, other.n, &other.kind, other.pos)
            && self.props.len() == other.props.len()
            && self.props.iter().all(same)
    }
}

/// Whether two fields say the same. To JSON, an object is the same in any order, but values are drawn in the order they
/// were given.
pub fn same(one: &Value, other: &Value) -> bool {
    let keys = |value: &Value| value.as_object().map(|object| object.keys().cloned().collect::<Vec<_>>());
    one == other && keys(one) == keys(other)
}

impl Thing {
    pub fn text(&self, field: &str) -> &str {
        self.props.get(field).and_then(Value::as_str).unwrap_or_default()
    }

    /// What a person would call it, if it says anything at all.
    pub fn name(&self) -> &str {
        ["title", "text", "label"]
            .map(|field| self.text(field))
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_default()
    }

    /// Whether it only joins two others.
    pub fn is_link(&self) -> bool {
        self.props.contains_key("from")
    }

    pub fn list(&self, field: &str) -> impl Iterator<Item = &str> {
        self.props.get(field).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str)
    }

    /// The things its `Ref` and `End` fields name, which this thing cannot exist without.
    pub(crate) fn anchors(&self, kind: &Kind) -> Vec<&str> {
        kind.fields
            .iter()
            .filter(|f| matches!(f.kind, Type::Ref | Type::End))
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
    pub next_n: u32,
}

impl Surface {
    pub fn module(&self) -> &'static dyn Module {
        // `open` and `Stage::load` only accept modules that exist.
        modules::find(&self.module).expect("a surface has a known module")
    }

    pub fn thing(&self, id: &str) -> Option<&Thing> {
        self.things.iter().find(|t| t.id == id)
    }

    pub(crate) fn kind(&self, name: &str) -> Result<&'static Kind, String> {
        let kinds = self.module().kinds();
        kinds.iter().find(|k| k.name == name).ok_or_else(|| {
            // Browser lane: a canvas without pages does not name their kind.
            let known: Vec<_> = kinds.iter().filter(|k| crate::browser::tile::told(k)).map(|k| k.name).collect();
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
    pub(crate) fn link_up(&mut self) -> Result<(), String> {
        self.link(true)
    }

    /// The same in the middle of a batch, where what a reference means may still be on its way if `all` is false.
    fn link(&mut self, all: bool) -> Result<(), String> {
        for i in 0..self.things.len() {
            let kind = self.kind(&self.things[i].kind)?;
            for field in kind.fields {
                let Some(value) = self.things[i].props.get(field.name) else { continue };
                let resolve = |name: &str| {
                    let owner = &self.things[i];
                    self.resolve(name).map_err(|e| format!("`{}` of {} `{}`: {e}", field.name, owner.kind, owner.id))
                };
                let known =
                    |name: &str| if all { resolve(name) } else { resolve(name).or_else(|_| Ok(name.to_owned())) };
                let linked = match field.kind {
                    Type::Ref => json!(known(value.as_str().unwrap_or_default())?),
                    Type::End if value.is_string() => json!(known(value.as_str().unwrap_or_default())?),
                    Type::Spot => match Spot::parse(value) {
                        Some(spot) if value.is_string() => spot.renamed(known)?,
                        _ => continue,
                    },
                    Type::Refs => {
                        let mut ids: Vec<String> = Vec::new();
                        for name in self.things[i].list(field.name) {
                            let id = known(name)?;
                            if !ids.contains(&id) {
                                ids.push(id);
                            }
                        }
                        json!(ids)
                    }
                    Type::Place => match Place::parse(value) {
                        Some(Place::Beside(id, _)) => {
                            let direction = value.as_str().unwrap_or_default().trim_end().trim_end_matches(&id);
                            json!(format!("{direction}{}", known(&id)?))
                        }
                        Some(Place::Between(a, b)) => json!(format!("between {} and {}", known(&a)?, known(&b)?)),
                        _ => continue,
                    },
                    _ => continue,
                };
                self.things[i].props.insert(field.name.to_owned(), linked);
            }
        }
        Ok(())
    }

    /// Removes a thing, everything anchored to it, and its name from lists. References have to be linked before.
    pub(crate) fn remove(&mut self, id: &str) {
        let mut gone = vec![id.to_owned()];
        while let Some(id) = gone.pop() {
            let named = |name: &str| name == id;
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
}

/// The result of a batch of edits.
#[derive(Debug)]
pub struct Applied {
    pub stage: Stage,
    /// Things that are new, with their surface: how the assistant learns their numbers.
    pub added: Vec<(String, u32, String)>,
    /// All names that were given, also to what is gone again at the end.
    pub names: Names,
    /// The ids made for edits that came without one, by their place.
    pub made: Vec<(usize, String)>,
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
        }
        if let Some(id) = stage.shown.iter().find(|id| stage.surface(id).is_none()) {
            return Err(format!("shows `{id}`, which does not exist"));
        }
        embed::check(&stage)?;
        Ok(stage)
    }

    pub fn surface(&self, id: &str) -> Option<&Surface> {
        self.surfaces.iter().find(|s| s.id == id)
    }

    /// The surfaces a person sees.
    pub fn in_view(&self) -> impl Iterator<Item = &Surface> {
        self.shown.iter().filter_map(|id| self.surface(id))
    }

    /// The surfaces in view with what they show of others, and the names of the rest.
    pub fn describe(&self) -> String {
        if self.surfaces.is_empty() {
            return "The canvas is empty.".into();
        }
        let mut parts: Vec<String> = Vec::new();
        let mut inside: Vec<&str> = Vec::new();
        for surface in self.in_view() {
            self.tell(surface, &self.shown, &mut inside, &mut parts);
        }
        let hidden = self.surfaces.iter().filter(|s| !self.shown.contains(&s.id) && !inside.contains(&s.id.as_str()));
        let hidden: Vec<_> = hidden.map(|s| format!("`{}` ({} \"{}\")", s.id, s.module, s.title)).collect();
        if !hidden.is_empty() {
            parts.push(format!("Not in view: {}", hidden.join(", ")));
        }
        parts.join("\n\n")
    }

    /// One surface in words, with what its embeds show. Whoever reads a board has to read this and not only the board:
    /// a person who looks at it sees what is inside its embeds. A source that is in view as well is still described
    /// here: this text is about one surface, and nothing beside it says what the source holds.
    pub fn told(&self, surface: &Surface) -> String {
        let mut parts = Vec::new();
        self.tell(surface, &[], &mut Vec::new(), &mut parts);
        parts.join("\n\n")
    }

    /// Adds a surface to `parts`, and after it what it shows of other surfaces: that is seen as well, so it is described
    /// and not only named. What the same text describes `apart` or has `inside` already is left out.
    fn tell<'a>(&'a self, surface: &'a Surface, apart: &[String], inside: &mut Vec<&'a str>, parts: &mut Vec<String>) {
        parts.push(surface.describe());
        for (thing, source) in embed::sources(surface) {
            let seen = |s: &&Surface| apart.contains(&s.id) || inside.contains(&s.id.as_str());
            let Some(source) = self.surface(source).filter(|s| !seen(s)) else { continue };
            inside.push(&source.id);
            parts.push(format!("Inside `{}` as #{}: {}", surface.id, thing.n, source.describe()));
        }
    }

    pub fn current(&self) -> Option<&Surface> {
        self.shown.first().and_then(|id| self.surface(id))
    }

    /// Whether a person would see any difference, apart from the numbers of things to come.
    pub fn looks_like(&self, other: &Stage) -> bool {
        let mut there = other.clone();
        there.surfaces.iter_mut().zip(&self.surfaces).for_each(|(there, here)| there.next_n = here.next_n);
        *self == there
    }

    /// Goes on counting where `names` is, so that a saved canvas does, too.
    pub fn count_on(&mut self, names: &Names) {
        self.surfaces.iter_mut().for_each(|s| s.next_n = s.next_n.max(names.next(&s.id)));
    }

    /// Applies edits to a stage without a past.
    pub fn apply(&self, edits: &[Value]) -> Result<Applied, String> {
        self.apply_after(&Names::of(self), edits)
    }

    /// Applies all edits, or explains which one is wrong and changes nothing. `past` is what names have meant so far.
    pub fn apply_after(&self, past: &Names, edits: &[Value]) -> Result<Applied, String> {
        let mut stage = self.clone();
        let mut names = Naming { past, new: Names::default(), view: &self.shown };
        let mut made = Vec::new();
        let mut touched: Vec<String> = Vec::new();
        // What was opened last is what the edits after it are about, even if something else stands first in view.
        let mut opened = None;
        for (i, edit) in edits.iter().enumerate() {
            let surface = stage
                .edit(edit, opened.as_ref(), &mut names, &mut |id| made.push((i, id)))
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
        // What an embed shows is on another surface, which the batch may have closed, or may only have opened later.
        embed::check(&stage).map_err(|e| format!("{}. Nothing was changed.", capitalized(&e)))?;
        Ok(Applied { stage, added, names: names.new, made })
    }

    /// Applies one edit and returns the surface whose things it changed. Unless the edit names one, that is `opened`.
    fn edit(
        &mut self,
        edit: &Value,
        opened: Option<&String>,
        names: &mut Naming,
        made: &mut dyn FnMut(String),
    ) -> Result<Option<String>, String> {
        let mut edit = edit.as_object().ok_or("an edit is an object such as {\"op\":\"put\", ...}")?.clone();
        // `put` is by far the most common edit, so it may be left out.
        let op = take_text(&mut edit, "op")?.unwrap_or_else(|| "put".into());
        let named = take_text(&mut edit, "surface")?;
        if op == "open" {
            return self.open(named, edit, names).map(Some);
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
            "put" => {
                put(surface, edit, names)?.map(made);
            }
            "set" => {
                for id in take_ids(&mut edit, "id")? {
                    let id = surface.resolve(&id)?;
                    let thing = surface.things.iter().position(|t| t.id == id).expect("resolved");
                    let (kind, before) = (surface.kind(&surface.things[thing].kind)?, surface.things[thing].clone());
                    schema::merge(
                        &format!("{} `{id}`", kind.name),
                        kind.fields,
                        &edit,
                        &mut surface.things[thing].props,
                    )?;
                    surface.module().edited(surface, &id, &edit, Some(&before));
                }
            }
            "remove" => {
                let ids = take_ids(&mut edit, "id")?;
                no_more(&op, &edit)?;
                let ids: Vec<_> = ids.iter().map(|id| surface.resolve(id)).collect::<Result<_, _>>()?;
                surface.link(false)?;
                surface.module().removing(surface, &ids)?;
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
                names.new.close(&id);
                self.shown.retain(|s| *s != id);
                if self.shown.is_empty() {
                    // Back to what was there before, if the one that is gone was only passing through.
                    self.shown = names.view.iter().filter(|id| self.surface(id).is_some()).cloned().collect();
                }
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
    fn open(&mut self, id: Option<String>, mut edit: Map<String, Value>, names: &Naming) -> Result<String, String> {
        let id = id.ok_or("`open` needs a `surface`: a short id for it")?;
        check_id(&id)?;
        let module = take_text(&mut edit, "module")?;
        let title = take_text(&mut edit, "title")?;
        let index = match self.surfaces.iter().position(|s| s.id == id) {
            Some(index) => index,
            None => {
                if names.past.had(&id) || names.new.had(&id) {
                    return Err(format!("the surface `{id}` was closed; open a new one with another id"));
                }
                let module = module.clone().ok_or("`open` needs a `module`")?;
                if modules::find(&module).is_none() {
                    let known: Vec<_> = modules::ALL.iter().map(|m| m.name()).collect();
                    return Err(format!("there is no module `{module}`; there is {}", known.join(", ")));
                }
                if self.surfaces.len() >= MAX_SURFACES {
                    return Err(format!("there are already {MAX_SURFACES} surfaces; close one first"));
                }
                let title = title.clone().unwrap_or_default();
                self.surfaces.push(Surface {
                    id: id.clone(),
                    module,
                    title,
                    options: Map::new(),
                    things: vec![],
                    next_n: 1,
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

/// The names a batch goes by: those from before, and those it gives.
struct Naming<'a> {
    past: &'a Names,
    new: Names,
    /// What was in view before it.
    view: &'a [String],
}

impl Naming<'_> {
    fn number(&self, surface: &str, id: &str) -> Option<u32> {
        self.past.number(surface, id).or_else(|| self.new.number(surface, id))
    }
}

/// Adds a thing, or replaces one while keeping its number and place. Returns the id if it had to make one.
fn put(surface: &mut Surface, mut edit: Map<String, Value>, names: &mut Naming) -> Result<Option<String>, String> {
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
    // Browser lane: a page tile can only be made by a canvas that was started with pages.
    crate::browser::tile::admit(kind, existing.is_some_and(|i| surface.things[i].kind == kind.name))?;
    let known = id.as_ref().and_then(|id| names.number(&surface.id, id));
    let next = surface.next_n.max(names.past.next(&surface.id)).max(names.new.next(&surface.id));
    // Not a name that something else had.
    let free = |n: &u32| names.number(&surface.id, &format!("{}-{n}", kind.name)).is_none();
    let new = || if id.is_some() { next } else { (next..).find(free).unwrap_or(next) };
    let n = existing.map(|i| surface.things[i].n).or(known).unwrap_or_else(new);
    let nameless = id.is_none();
    let id = match (existing, id) {
        (Some(i), _) => surface.things[i].id.clone(),
        (None, Some(id)) => id,
        (None, None) => format!("{}-{n}", kind.name),
    };
    check_id(&id)?;
    let mut props = Map::new();
    schema::merge(&format!("{} `{id}`", kind.name), kind.fields, &edit, &mut props)?;
    let before = existing.map(|i| surface.things[i].clone());
    match existing {
        Some(i) => {
            let pos = surface.things[i].pos;
            surface.things[i] = Thing { id: id.clone(), n, kind: kind.name.into(), pos, props };
        }
        None => {
            if surface.things.len() >= MAX_THINGS {
                return Err(format!("`{}` already holds {MAX_THINGS} things", surface.id));
            }
            if surface.thing(&id).is_some() {
                return Err(format!("`{id}` is taken; choose another id"));
            }
            surface.next_n = surface.next_n.max(n + 1);
            names.new.give(&surface.id, &id, n);
            surface.things.push(Thing { id: id.clone(), n, kind: kind.name.into(), pos: None, props });
        }
    }
    surface.module().edited(surface, &id, &edit, before.as_ref());
    Ok(nameless.then_some(id))
}

/// Ids appear inside spoken places and links, so they are single plain words.
fn check_id(id: &str) -> Result<(), String> {
    let plain = id.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if plain && !id.is_empty() && id.chars().count() <= 60 {
        return Ok(());
    }
    Err(format!("`{id}` cannot be an id; use 1 to 60 letters, digits, -, _ and ."))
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
    fn a_name_keeps_its_number_and_a_number_its_name() {
        let mut names = Names::of(&board());
        let remove = json!({"op": "remove", "id": "a"});
        let gone =
            board().apply_after(&names, &[remove, json!({"kind": "card", "id": "note-6", "title": "New"})]).unwrap();
        names.keep(&gone);
        let again = [json!({"kind": "note", "id": "a", "text": "Again"}), json!({"kind": "note", "text": "x"})];
        let applied = gone.stage.apply_after(&names, &again).unwrap();
        let added = |n, id: &str| ("plan".to_owned(), n, id.to_owned());
        assert_eq!(applied.added, [added(2, "a"), added(7, "note-7")]);
        assert_eq!(applied.made, [(1, "note-7".to_owned())]);
        // Also within one batch.
        let twice = [&again[1..], &[json!({"op": "remove", "id": "note-5"})], &again[1..]].concat();
        assert_eq!(board().apply(&twice).unwrap().added, [added(6, "note-6")]);
    }

    #[test]
    fn the_id_of_a_closed_surface_is_not_used_again() {
        let anew =
            [json!({"op": "close", "surface": "plan"}), json!({"op": "open", "surface": "plan", "module": "board"})];
        let error = board().apply(&anew).unwrap_err();
        assert!(error.starts_with("Edit 2 is wrong: the surface `plan` was closed; open a new one"), "{error}");
        let mut names = Names::of(&board());
        let closed = board().apply_after(&names, &anew[..1]).unwrap();
        names.keep(&closed);
        let bare = json!({"op": "open", "surface": "plan"});
        assert!(closed.stage.apply_after(&names, &[bare]).unwrap_err().contains("another id"));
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
