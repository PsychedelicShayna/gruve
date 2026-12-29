//! Carrying things from one canvas to another. Part of the experiment with groups of canvases (`--groups`).
//!
//! What crosses is always a surface, whole or cut down to the things that were asked for, and it arrives as a new
//! surface: no id of a thing is rewritten. Everything here is a function of stages, with no file and no hub. The
//! order that keeps a move from losing anything is the caller's: `carry`, `land`, save, `arrived`, and only then
//! `without` at the place the things came from.

use std::fs::{DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use serde_json::{Value, json};

use crate::names::Names;
use crate::schema::{Place, Spot, Type};
use crate::stage::{MAX_SURFACES, Stage, Surface, Thing};
use crate::{assets, embed};

/// What was taken up from a canvas, ready to be put on another. The canvas it came from is as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    /// The surface that crosses, whole or with only what was asked for and what that needs.
    pub surface: Surface,
    /// The surfaces its embeds show. They cross with it, because an embed without its surface shows nothing.
    pub shown: Vec<Surface>,
    /// The ids of the things that were asked for. All things of the surface, if none were named.
    pub asked: Vec<String>,
    /// The ids of things that were not asked for and came along, because one that was asked for is anchored to them:
    /// the column of a task, the ends of a link, the cards of a group.
    pub along: Vec<String>,
    /// The pictures these things show, by their hashes. Their files have to be where the other canvas keeps its own.
    pub pictures: Vec<String>,
}

/// What a stage looks like with something put on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Landed {
    pub stage: Stage,
    /// The id the surface got there. Its own, or that with a number if there is or was a surface of that name.
    pub surface: String,
    /// Surfaces that got another id than they had, old and new. Embeds that showed them show them still.
    pub renamed: Vec<(String, String)>,
}

/// Whether a surface is a chat, by the test the chats use themselves. A chat is never carried anywhere, and nothing of
/// what it shows is told about another canvas.
pub fn is_chat(surface: &Surface) -> bool {
    surface.module == crate::modules::chat::NAME
}

/// Takes up a surface, or `things` of it (ids or numbers such as `#3`, as `Surface::resolve` reads them), together
/// with everything those are anchored to. Refuses a chat, a surface or thing that is not there, and an empty list.
/// The stage is not changed.
pub fn carry(stage: &Stage, surface: &str, things: Option<&[String]>) -> Result<Carried, String> {
    let source = stage.surface(surface).ok_or_else(|| {
        let known: Vec<_> = stage.surfaces.iter().map(|s| format!("`{}`", s.id)).collect();
        let known = if known.is_empty() { "no surface at all".to_owned() } else { known.join(", ") };
        format!("there is no surface `{surface}` on the canvas it is taken from; that canvas has {known}")
    })?;
    if is_chat(source) {
        return Err(format!("`{surface}` is a chat, and a chat is never carried to another canvas"));
    }
    let (taken, asked, along) = match things {
        None => (source.clone(), source.things.iter().map(|thing| thing.id.clone()).collect(), vec![]),
        Some(named) => {
            let mut asked: Vec<String> = Vec::new();
            for name in named {
                let id = source.resolve(name)?;
                if !asked.contains(&id) {
                    asked.push(id);
                }
            }
            if asked.is_empty() {
                return Err("`things` names nothing; leave it out to take the whole surface".into());
            }
            // Whatever one of them cannot be without comes along, and what that cannot be without.
            let mut kept = asked.clone();
            let mut at = 0;
            while at < kept.len() {
                let thing = source.thing(&kept[at]).ok_or_else(|| format!("`{}` is not on `{surface}`", kept[at]))?;
                for id in needs(source, thing)? {
                    if !kept.contains(&id) {
                        kept.push(id);
                    }
                }
                at += 1;
            }
            let rest: Vec<&str> =
                source.things.iter().filter(|thing| !kept.contains(&thing.id)).map(|thing| thing.id.as_str()).collect();
            let taken = if rest.is_empty() {
                source.clone()
            } else {
                // Taken away the way a person takes things away, so the surface is one its module has settled.
                let alone = stage
                    .apply(&[json!({"op": "remove", "surface": surface, "id": rest})])
                    .map_err(|why| format!("these things cannot be taken without the rest of `{surface}`: {why}"))?;
                alone.stage.surface(surface).cloned().ok_or_else(|| format!("`{surface}` did not hold together"))?
            };
            if let Some(gone) = kept.iter().find(|id| taken.thing(id).is_none()) {
                return Err(format!("`{gone}` cannot be taken without things that were not asked for"));
            }
            let along = kept.split_off(asked.len());
            (taken, asked, along)
        }
    };
    let mut shown: Vec<Surface> = Vec::new();
    for (thing, id) in embed::sources(&taken) {
        if shown.iter().any(|surface| surface.id == id) {
            continue;
        }
        let found = stage.surface(id).filter(|found| !is_chat(found)).cloned();
        shown.push(found.ok_or_else(|| format!("embed `{}` shows `{id}`, which cannot be carried", thing.id))?);
    }
    let mut pictures: Vec<String> = Vec::new();
    for surface in std::iter::once(&taken).chain(&shown) {
        let own = surface.module().options().iter().map(|field| (field, surface.options.get(field.name)));
        let of_things = surface.things.iter().flat_map(|thing| {
            let fields = surface.kind(&thing.kind).map_or(&[][..], |kind| kind.fields);
            fields.iter().map(move |field| (field, thing.props.get(field.name)))
        });
        for (field, value) in own.chain(of_things) {
            let hash = value.and_then(Value::as_str).filter(|hash| assets::is_hash(hash));
            let new = hash.filter(|hash| matches!(field.kind, Type::Picture) && !pictures.iter().any(|p| p == hash));
            pictures.extend(new.map(str::to_owned));
        }
    }
    Ok(Carried { surface: taken, shown, asked, along, pictures })
}

/// The things a thing cannot be without, by their ids: those it is anchored to, those it is made of, and those its
/// place is described by.
fn needs(surface: &Surface, thing: &Thing) -> Result<Vec<String>, String> {
    let kind = surface.kind(&thing.kind)?;
    let mut names: Vec<String> = thing.anchors(kind).into_iter().map(str::to_owned).collect();
    for field in kind.fields {
        let Some(value) = thing.props.get(field.name) else { continue };
        // What a thing is made of, such as the cards of a group: without them it would arrive with nothing in it.
        if let (Type::Refs, Some(held)) = (&field.kind, value.as_array()) {
            names.extend(held.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        if !value.is_string() {
            continue;
        }
        match field.kind {
            Type::Spot => names.extend(Spot::parse(value).iter().flat_map(Spot::neighbours).map(str::to_owned)),
            Type::Place => names.extend(Place::parse(value).iter().flat_map(Place::neighbours).map(str::to_owned)),
            _ => {}
        }
    }
    // What names nothing on this surface is no thing to bring along.
    Ok(names.iter().filter_map(|name| surface.resolve(name).ok()).filter(|id| *id != thing.id).collect())
}

/// Puts what was carried on a stage as a new surface, which is not put in view. The surface and those its embeds show
/// get ids that neither the stage nor `names` have had, and the embeds are pointed at the new ids. Refuses when the
/// stage would hold more surfaces than it may, and when the result is no stage that loads. The stage is not changed.
///
/// A stage with nothing on it shows what arrives, because a canvas with surfaces always has one in view.
pub fn land(stage: &Stage, names: &Names, carried: &Carried) -> Result<Landed, String> {
    if is_chat(&carried.surface) || carried.shown.iter().any(is_chat) {
        return Err("a chat is never carried to another canvas".into());
    }
    let coming = 1 + carried.shown.len();
    if stage.surfaces.len() + coming > MAX_SURFACES {
        return Err(format!(
            "the canvas it would go to has {} surfaces and may hold {MAX_SURFACES}, so {coming} more do not fit; close \
             one there first",
            stage.surfaces.len()
        ));
    }
    let mut given: Vec<String> = Vec::new();
    let mut fresh = |id: &str| {
        let free = |name: &str| stage.surface(name).is_none() && !names.had(name) && !given.iter().any(|g| g == name);
        let numbered = |n: usize| {
            // An id is at most this long, with its number.
            let number = format!("-{n}");
            id.chars().take(60 - number.len()).chain(number.chars()).collect::<String>()
        };
        let name =
            if free(id) { id.to_owned() } else { (2..).map(numbered).find(|name| free(name)).unwrap_or_default() };
        given.push(name.clone());
        name
    };
    let mut surface = carried.surface.clone();
    surface.id = fresh(&carried.surface.id);
    let mut shown = carried.shown.clone();
    shown.iter_mut().for_each(|shown| shown.id = fresh(&shown.id));
    // Every embed shows the surface that came with it, whatever else is called so where it arrives.
    let embeds: Vec<String> = embed::sources(&surface).map(|(thing, _)| thing.id.clone()).collect();
    for thing in surface.things.iter_mut().filter(|thing| embeds.contains(&thing.id)) {
        let at = carried.shown.iter().position(|shown| shown.id == thing.text("source"));
        let at = at.ok_or_else(|| format!("embed `{}` came without the surface it shows", thing.id))?;
        thing.props.insert("source".into(), json!(shown[at].id));
    }
    let before = std::iter::once(&carried.surface).chain(&carried.shown).map(|surface| &surface.id);
    let after = std::iter::once(&surface).chain(&shown).map(|surface| &surface.id);
    let renamed = before.zip(after).filter(|(old, new)| old != new).map(|(old, new)| (old.clone(), new.clone()));
    let renamed: Vec<(String, String)> = renamed.collect();
    let mut next = stage.clone();
    if next.shown.is_empty() {
        next.shown = vec![surface.id.clone()];
    }
    let id = surface.id.clone();
    next.surfaces.push(surface);
    next.surfaces.extend(shown);
    // Read as its file would be read, so that nothing is saved that could not be opened again.
    let text = serde_json::to_string(&next).map_err(|error| error.to_string())?;
    let stage = Stage::load(&text).map_err(|why| format!("it would not be a canvas that can be opened: {why}"))?;
    Ok(Landed { stage, surface: id, renamed })
}

/// Whether everything that was asked for is on `surface` of `stage`, with what it is anchored to. This is asked of the
/// stage as it was read back after saving, before anything is removed where the things came from.
pub fn arrived(stage: &Stage, surface: &str, carried: &Carried) -> Result<(), String> {
    let there = stage.surface(surface).ok_or_else(|| format!("surface `{surface}` is not there"))?;
    let sent = &carried.surface;
    let alike = |one: &Surface, other: &Surface| {
        (&one.module, &one.title, &one.options) == (&other.module, &other.title, &other.options)
    };
    if !alike(there, sent) {
        return Err(format!("surface `{surface}` is not the one that was sent"));
    }
    let embeds: Vec<&str> = embed::sources(sent).map(|(thing, _)| thing.id.as_str()).collect();
    for thing in &sent.things {
        let name = format!("{} `{}` (#{})", thing.kind, thing.id, thing.n);
        let found = there.thing(&thing.id).ok_or_else(|| format!("{name} is not there"))?;
        if !embeds.contains(&thing.id.as_str()) {
            if found != thing {
                return Err(format!("{name} is not there as it was sent"));
            }
            continue;
        }
        // An embed shows the surface that came with it, under the id that one got there.
        let mut as_sent = found.clone();
        as_sent.props.insert("source".into(), json!(thing.text("source")));
        let original = carried.shown.iter().find(|shown| shown.id == thing.text("source"));
        let source = stage.surface(found.text("source"));
        let same = original.zip(source).is_some_and(|(one, other)| alike(one, other) && one.things == other.things);
        if as_sent != *thing || !same {
            return Err(format!("{name} is not there with the surface it shows"));
        }
    }
    Ok(())
}

/// The stage a move leaves behind: without the things that were asked for, or without the whole surface if none were
/// named. What came along stays, because other things are anchored to it. For a canvas that is not open.
///
/// Refuses when that would take anything that did not cross, such as the tasks of a column that was asked for
/// without them, or a link to a thing that stays. So a move that this allows loses nothing.
pub fn without(stage: &Stage, carried: &Carried, whole: bool) -> Result<Stage, String> {
    let after = stage.apply(&removal(carried, whole)).map_err(|why| why.replace(" Nothing was changed.", ""))?.stage;
    let lost = lost(stage, &after, carried);
    if lost.is_empty() {
        return Ok(after);
    }
    Err(format!(
        "taking that away where it is would also take {}, which cannot be without it and was not asked for. Name \
         that too, or copy instead of moving",
        lost.join(", ")
    ))
}

/// What is on the surface it came from in `before`, is gone in `after`, and did not cross.
pub fn lost(before: &Stage, after: &Stage, carried: &Carried) -> Vec<String> {
    let id = &carried.surface.id;
    let stays = |thing: &Thing| after.surface(id).is_some_and(|surface| surface.thing(&thing.id).is_some());
    let crossed = |thing: &Thing| {
        carried.surface.thing(&thing.id).is_some_and(|sent| (sent.n, &sent.kind) == (thing.n, &thing.kind))
    };
    let things = before.surface(id).into_iter().flat_map(|surface| &surface.things);
    let lost = things.filter(|thing| !stays(thing) && !crossed(thing));
    lost.map(|thing| format!("{} `{}` (#{})", thing.kind, thing.id, thing.n)).collect()
}

/// The same as edits, for the canvas that is open: `Hub::part_with` applies them as one step that can be undone.
pub fn removal(carried: &Carried, whole: bool) -> Vec<Value> {
    let surface = &carried.surface.id;
    if whole {
        return vec![json!({"op": "close", "surface": surface})];
    }
    vec![json!({"op": "remove", "surface": surface, "id": carried.asked})]
}

/// Copies the files of `pictures` from the folder of one canvas to that of another, so that what arrives can be shown
/// there. `from` and `to` are the files of the two canvases. Nothing is copied that is there already, and a picture
/// that is missing at the source is a refusal.
pub fn bring_pictures(from: &Path, to: &Path, pictures: &[String]) -> Result<(), String> {
    let (from, to) = (assets::folder_of(from), assets::folder_of(to));
    // A name becomes the name of a file, so nothing that is no name of a picture gets as far as a path.
    if let Some(wrong) = pictures.iter().find(|hash| !assets::is_hash(hash)) {
        return Err(format!("`{wrong}` is no picture"));
    }
    // All of them or none, as far as that can be known before the first is written.
    let wanted: Vec<&String> = pictures.iter().filter(|hash| !to.join(hash.as_str()).is_file()).collect();
    if let Some(gone) = wanted.iter().find(|hash| !from.join(hash.as_str()).is_file()) {
        return Err(format!("the picture `{gone}` is not with the canvas it is taken from"));
    }
    let copy = |hash: &str| -> std::io::Result<()> {
        // Pictures are as private as the drawing they belong to, and are there completely or not at all.
        DirBuilder::new().recursive(true).mode(0o700).create(&to)?;
        let (partial, path) = (to.join(format!("{hash}.partial")), to.join(hash));
        std::fs::copy(from.join(hash), &partial)?;
        std::fs::set_permissions(&partial, Permissions::from_mode(0o600))?;
        std::fs::File::open(&partial)?.sync_all()?;
        std::fs::rename(&partial, &path)
    };
    for hash in wanted {
        copy(hash).map_err(|error| format!("the picture `{hash}` could not be copied: {error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::tests::stage;
    use serde_json::json;
    use std::slice;

    /// A board with two linked cards, a note and a group of the cards.
    fn sign_up() -> Stage {
        stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "form", "title": "Form"},
            {"kind": "card", "id": "confirm", "title": "Confirm"},
            {"kind": "link", "id": "then", "from": "form", "to": "confirm"},
            {"kind": "note", "id": "why", "text": "Budget"},
            {"kind": "group", "id": "both", "title": "Steps", "of": ["form", "confirm"]},
        ]))
    }

    /// A kanban with two columns and three tasks.
    fn week() -> Stage {
        stage(json!([
            {"op": "open", "surface": "week", "module": "kanban", "title": "Week"},
            {"kind": "column", "id": "todo", "title": "To do"},
            {"kind": "column", "id": "done", "title": "Done"},
            {"kind": "task", "id": "form", "title": "Form", "column": "todo"},
            {"kind": "task", "id": "confirm", "title": "Confirm", "column": "todo"},
            {"kind": "task", "id": "budget", "title": "Budget", "column": "done"},
        ]))
    }

    /// The destination: a canvas that has a surface `s` of its own.
    fn travel() -> Stage {
        stage(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Travel"},
            {"kind": "note", "id": "why", "text": "Tickets"},
        ]))
    }

    fn named(things: &[&str]) -> Vec<String> {
        things.iter().map(|name| (*name).to_owned()).collect()
    }

    fn ids(surface: &Surface) -> Vec<&str> {
        surface.things.iter().map(|thing| thing.id.as_str()).collect()
    }

    #[test]
    fn a_chat_is_known_by_the_test_of_the_chats() {
        let stage = stage(json!([{"op": "open", "surface": "s", "module": "board", "title": "Sign-up"}]));
        assert!(!is_chat(&stage.surfaces[0]));
        let chat = Surface { module: crate::modules::chat::NAME.into(), ..stage.surfaces[0].clone() };
        assert!(is_chat(&chat));
    }

    #[test]
    fn a_whole_surface_arrives_with_its_things_their_places_and_their_numbers() {
        let (from, to) = (sign_up(), travel());
        let carried = carry(&from, "s", None).unwrap();
        assert_eq!(carried.asked, ["form", "confirm", "then", "why", "both"]);
        assert!(carried.along.is_empty() && carried.shown.is_empty() && carried.pictures.is_empty());
        let landed = land(&to, &Names::of(&to), &carried).unwrap();
        // The destination has an `s` of its own, which stays what it was and stays in view.
        assert_eq!((landed.surface.as_str(), &landed.renamed), ("s-2", &vec![("s".to_owned(), "s-2".to_owned())]));
        assert_eq!(landed.stage.surface("s"), to.surface("s"));
        assert_eq!(landed.stage.shown, ["s"]);
        let (there, was) = (landed.stage.surface("s-2").unwrap(), from.surface("s").unwrap());
        assert_eq!((&there.things, there.next_n, &there.title), (&was.things, was.next_n, &was.title));
        assert!(there.things.iter().all(|thing| thing.pos == was.thing(&thing.id).unwrap().pos));
        arrived(&landed.stage, "s-2", &carried).unwrap();
        // What it came from is as it was, until the caller says otherwise.
        assert_eq!(from, sign_up());
        // And a stage with nothing on it shows what came.
        let alone = land(&Stage::default(), &Names::default(), &carried).unwrap();
        assert_eq!((alone.surface.as_str(), &alone.stage.shown, alone.renamed.len()), ("s", &named(&["s"]), 0));
    }

    #[test]
    fn a_task_comes_with_its_column_and_nothing_else() {
        let from = week();
        let carried = carry(&from, "week", Some(&named(&["#3"]))).unwrap();
        assert_eq!((&carried.asked, &carried.along), (&named(&["form"]), &named(&["todo"])));
        assert_eq!(ids(&carried.surface), ["todo", "form"]);
        let landed = land(&travel(), &Names::of(&travel()), &carried).unwrap();
        let there = landed.stage.surface("week").unwrap();
        assert_eq!((there.thing("form").unwrap().n, there.thing("form").unwrap().text("column")), (3, "todo"));
        arrived(&landed.stage, "week", &carried).unwrap();
        // The move takes the task and leaves the column that came along, with its other task.
        let rest = without(&from, &carried, false).unwrap();
        assert_eq!(ids(rest.surface("week").unwrap()), ["todo", "done", "confirm", "budget"]);
    }

    #[test]
    fn a_group_comes_with_what_is_in_it_and_a_move_of_it_leaves_those_where_they_were() {
        let from = sign_up();
        let carried = carry(&from, "s", Some(&named(&["both"]))).unwrap();
        assert_eq!((carried.asked.clone(), carried.along.clone()), (named(&["both"]), named(&["form", "confirm"])));
        assert_eq!(carried.surface.thing("both").unwrap().props["of"], json!(["form", "confirm"]));
        let landed = land(&travel(), &Names::of(&travel()), &carried).unwrap();
        arrived(&landed.stage, &landed.surface, &carried).unwrap();
        // Only the group was asked for, so only the group goes: its cards are in both places.
        let left = without(&from, &carried, false).unwrap();
        assert_eq!(ids(left.surface("s").unwrap()), ["form", "confirm", "then", "why"]);
    }

    #[test]
    fn a_move_that_would_take_what_did_not_cross_is_refused() {
        let from = week();
        // The column alone: taking it away would take its two tasks, which did not cross.
        let carried = carry(&from, "week", Some(&named(&["todo"]))).unwrap();
        assert_eq!(ids(&carried.surface), ["todo"]);
        let refused = without(&from, &carried, false).unwrap_err();
        assert!(refused.contains("task `form` (#3), task `confirm` (#4)"), "{refused}");
        // With its tasks it goes.
        let carried = carry(&from, "week", Some(&named(&["todo", "form", "confirm"]))).unwrap();
        assert_eq!(ids(without(&from, &carried, false).unwrap().surface("week").unwrap()), ["done", "budget"]);
        // A card with a link to a card that stays: the link could be in neither place.
        let from = sign_up();
        let carried = carry(&from, "s", Some(&named(&["form"]))).unwrap();
        let refused = without(&from, &carried, false).unwrap_err();
        assert!(refused.contains("link `then` (#3)") && refused.contains("copy instead"), "{refused}");
        // A whole surface that another one shows cannot go while it is shown.
        let from = shown_in_a_board();
        let refused = without(&from, &carry(&from, "spend", None).unwrap(), true).unwrap_err();
        assert!(refused.contains("shows surface `spend`"), "{refused}");
    }

    #[test]
    fn things_taken_out_of_a_surface_lose_only_the_links_that_lost_an_end() {
        let from = sign_up();
        let carried = carry(&from, "s", Some(&named(&["form", "why", "both"]))).unwrap();
        // The group is whole where it arrives, so the card of it that was not named comes along. Their link does not.
        assert_eq!(carried.along, named(&["confirm"]));
        assert_eq!(ids(&carried.surface), ["form", "confirm", "why", "both"]);
        assert_eq!(carried.surface.thing("both").unwrap().props["of"], json!(["form", "confirm"]));
        // A link asked for by itself brings both its ends.
        let carried = carry(&from, "s", Some(&named(&["then"]))).unwrap();
        assert_eq!((&carried.asked, &carried.along), (&named(&["then"]), &named(&["form", "confirm"])));
        let landed = land(&travel(), &Names::of(&travel()), &carried).unwrap();
        arrived(&landed.stage, &landed.surface, &carried).unwrap();
        // Something that is not there, and nothing at all, are refused.
        assert!(carry(&from, "s", Some(&named(&["nobody"]))).unwrap_err().contains("there is no `nobody`"));
        assert!(carry(&from, "s", Some(&[])).unwrap_err().contains("names nothing"));
        assert!(carry(&from, "nowhere", None).unwrap_err().contains("that canvas has `s`"));
    }

    #[test]
    fn an_id_that_a_surface_had_where_it_arrives_is_not_used_again() {
        let to = travel();
        let mut names = Names::of(&to);
        // `s-2` was closed there, and what was said about it must not come to mean this.
        names.close("s-2");
        let landed = land(&to, &names, &carry(&sign_up(), "s", None).unwrap()).unwrap();
        assert_eq!(landed.surface, "s-3");
    }

    #[test]
    fn a_canvas_that_is_full_takes_nothing_and_stays_as_it_is() {
        let open = |n: usize| json!({"op": "open", "surface": format!("b{n}"), "module": "board"});
        let opens = (0..crate::stage::MAX_SURFACES).map(open);
        let full = stage(Value::Array(opens.collect()));
        let before = full.clone();
        let refused = land(&full, &Names::of(&full), &carry(&sign_up(), "s", None).unwrap()).unwrap_err();
        assert!(refused.contains("40 surfaces"), "{refused}");
        assert_eq!(full, before);
    }

    /// A chart, and a board that shows it beside a card.
    fn shown_in_a_board() -> Stage {
        stage(json!([
            {"op": "open", "surface": "spend", "module": "chart", "title": "Spending"},
            {"kind": "series", "id": "costs", "values": {"Rent": 900}},
            {"op": "open", "surface": "plan", "module": "board", "title": "Budget"},
            {"kind": "card", "id": "form", "title": "Form"},
            {"kind": "embed", "id": "e", "source": "spend"},
        ]))
    }

    #[test]
    fn an_embed_arrives_showing_the_surface_that_came_with_it_under_a_new_id() {
        let from = shown_in_a_board();
        // The destination has a `spend` too, which is another chart.
        let to = stage(json!([
            {"op": "open", "surface": "spend", "module": "chart", "title": "Travel"},
            {"kind": "series", "id": "costs", "values": {"Tickets": 120}},
        ]));
        let carried = carry(&from, "plan", None).unwrap();
        assert_eq!(carried.shown, [from.surface("spend").unwrap().clone()]);
        let landed = land(&to, &Names::of(&to), &carried).unwrap();
        assert_eq!(landed.surface, "plan");
        assert_eq!(landed.renamed, [("spend".to_owned(), "spend-2".to_owned())]);
        let embed = landed.stage.surface("plan").unwrap().thing("e").unwrap();
        assert_eq!(embed.text("source"), "spend-2");
        assert_eq!(landed.stage.surface("spend-2").unwrap().things, from.surface("spend").unwrap().things);
        assert_eq!(landed.stage.surface("spend"), to.surface("spend"));
        arrived(&landed.stage, "plan", &carried).unwrap();
        // If the chart that came is not the one that was sent, it has not arrived.
        let mut wrong = landed.stage.clone();
        wrong.surfaces.iter_mut().find(|surface| surface.id == "spend-2").unwrap().things.clear();
        assert!(arrived(&wrong, "plan", &carried).unwrap_err().contains("embed `e` (#2)"));
        // An embed that is left behind brings no surface.
        assert!(carry(&from, "plan", Some(&named(&["form"]))).unwrap().shown.is_empty());
    }

    #[test]
    fn what_did_not_arrive_as_it_was_sent_is_said() {
        let carried = carry(&sign_up(), "s", None).unwrap();
        let landed = land(&Stage::default(), &Names::default(), &carried).unwrap();
        let mut short = landed.stage.clone();
        short.surfaces[0].things.retain(|thing| thing.id != "why");
        assert_eq!(arrived(&short, "s", &carried).unwrap_err(), "note `why` (#4) is not there");
        let mut other = landed.stage.clone();
        other.surfaces[0].things[0].props.insert("title".into(), json!("Budget"));
        assert_eq!(arrived(&other, "s", &carried).unwrap_err(), "card `form` (#1) is not there as it was sent");
        assert!(arrived(&landed.stage, "nowhere", &carried).is_err());
    }

    #[test]
    fn a_chat_is_never_taken_up_or_put_down() {
        let mut from = sign_up();
        from.surfaces[0].module = crate::modules::chat::NAME.into();
        from.surfaces[0].things.clear();
        let refused = carry(&from, "s", None).unwrap_err();
        assert!(refused.contains("a chat is never carried"), "{refused}");
        // Nor does one get onto a canvas by being called something else on the way.
        let mut carried = carry(&sign_up(), "s", None).unwrap();
        carried.surface.module = crate::modules::chat::NAME.into();
        assert!(land(&travel(), &Names::of(&travel()), &carried).unwrap_err().contains("a chat is never carried"));
    }

    #[test]
    fn the_pictures_of_what_is_carried_are_named_and_their_files_follow() {
        let hash = crate::assets::store().put(&crate::assets::samples::png(40, 30)).unwrap().hash;
        let from = stage(json!([
            {"op": "open", "surface": "trip", "module": "board", "title": "Travel"},
            {"kind": "image", "id": "map", "image": hash, "title": "Route"},
            {"kind": "card", "id": "form", "title": "Form"},
        ]));
        assert_eq!(carry(&from, "trip", None).unwrap().pictures, slice::from_ref(&hash));
        assert!(carry(&from, "trip", Some(&named(&["form"]))).unwrap().pictures.is_empty());

        let folder = std::env::temp_dir().join(format!("gruve-canvas-carried-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let (one, other) = (folder.join("canvas.json"), folder.join("canvases").join("trip.json"));
        // The picture is not with the canvas it is taken from: nothing is copied, and that is said.
        let missing = bring_pictures(&one, &other, slice::from_ref(&hash)).unwrap_err();
        assert!(missing.contains("is not with the canvas"), "{missing}");
        assert!(!assets::folder_of(&other).exists());
        std::fs::create_dir_all(assets::folder_of(&one)).unwrap();
        std::fs::write(assets::folder_of(&one).join(&hash), b"picture").unwrap();
        bring_pictures(&one, &other, slice::from_ref(&hash)).unwrap();
        let there = assets::folder_of(&other).join(&hash);
        assert_eq!(std::fs::read(&there).unwrap(), b"picture");
        assert_eq!(std::fs::metadata(&there).unwrap().permissions().mode() & 0o777, 0o600);
        // What is there already is left alone, also when it is gone where it came from.
        std::fs::remove_dir_all(assets::folder_of(&one)).unwrap();
        bring_pictures(&one, &other, slice::from_ref(&hash)).unwrap();
        // A name that is no picture is no path either, also where a file of that name is.
        std::fs::write(&one, "{}").unwrap();
        let wrong = bring_pictures(&other, &one, &named(&["../canvas.json"])).unwrap_err();
        assert_eq!(wrong, "`../canvas.json` is no picture");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
