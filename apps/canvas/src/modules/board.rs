//! The board: ideas as cards and notes, linked and grouped. This is what the original whiteboard was for.
//!
//! The assistant says what belongs together and the board finds the room. Once placed, a thing stays where it is until
//! someone moves it or asks for a tidy-up, because people remember where they left things.

use serde_json::{Map, Value, json};

use super::layered::{self, Flow};
use super::{Gesture, Module, picture};
use crate::browser::tile;
use crate::embed;
use crate::scene::{Align, Enter, Node, Rect, Scene, Shape};
use crate::schema::{Field, Kind, Place, Type};
use crate::stage::{Surface, Thing};
use crate::text::{self, Style};

const TITLE: Style = Style::body(18.0, 650);
const TEXT: Style = Style::body(15.0, 420);
const NOTE: Style = Style::body(17.0, 500);
const HEADING: Style = Style::body(34.0, 700);
const LABEL: Style = Style::body(13.5, 560);
const LEADING: f32 = 1.4;

const PAD: f32 = 20.0;
const GAP: f32 = 44.0;
/// The room a usual window has for content at natural size, above the conversation.
const SCREEN: [f32; 2] = [1350.0, 600.0];
/// Room between a group's border and its members, and above them for its title.
const GROUP_PAD: f32 = 28.0;
const GROUP_TITLE: f32 = 30.0;

const COLOR: Field = Field::new("color", Type::Color);
const AT: Field = Field::new("at", Type::Place)
    .about("only when a person asks for a place: \"right of a\", \"below a\", \"between a and b\", [x,y]");

const KINDS: &[Kind] = &[
    Kind {
        name: "card",
        about: "an idea with a title and a little explanation",
        fields: &[Field::new("title", Type::Text).required(), Field::new("text", Type::Text), COLOR, AT],
    },
    Kind {
        name: "note",
        about: "a sticky note with a few words",
        fields: &[Field::new("text", Type::Text).required(), COLOR, AT],
    },
    Kind {
        name: "heading",
        about: "large text without a box",
        fields: &[Field::new("text", Type::Text).required(), COLOR, AT],
    },
    Kind {
        name: picture::NAME,
        about: picture::ABOUT,
        fields: &[picture::IMAGE, picture::TITLE, picture::SIZE, picture::FIT, AT],
    },
    Kind {
        name: "link",
        about: "a line from one thing to another",
        fields: &[
            Field::new("from", Type::Ref).required(),
            Field::new("to", Type::Ref).required(),
            Field::new("label", Type::Text).about("a word or two, only if the line does not explain itself"),
            Field::new("line", Type::Choice(&["solid", "dashed"])),
            Field::new("arrow", Type::Choice(&["end", "both", "none"])),
            COLOR,
        ],
    },
    Kind {
        name: "group",
        about: "a titled area around things that belong together",
        fields: &[Field::new("title", Type::Text), Field::new("of", Type::Refs).required(), COLOR],
    },
    embed::KIND,
    // Browser lane: a page tile. Only a canvas that was started with pages names it or makes one.
    tile::KIND,
];

pub struct Board;

impl Module for Board {
    fn name(&self) -> &'static str {
        "board"
    }

    fn purpose(&self) -> &'static str {
        "ideas and how they relate: brainstorms, plans, architectures, flows, mind maps"
    }

    fn kinds(&self) -> &'static [Kind] {
        KINDS
    }

    fn options(&self) -> &'static [Field] {
        const OPTIONS: &[Field] = &[Field::new("flow", Type::Choice(&["right", "down"]))];
        OPTIONS
    }

    fn guide(&self) -> &'static str {
        "Leave out `at` and `flow` unless the person asks for a place or a direction: linked things are arranged along their \
         links so that everything stays readable, and the rest is fitted in. Links and groups may name \
         things from the same batch. `tidy` arranges everything again.\n\
         A board can also show another surface, such as a chart, among its cards: an `embed` names it as `source` and \
         stays up to date with it. One batch can make both: [{\"op\":\"open\",\"surface\":\"spend\",\"module\":\"chart\",\
         \"title\":\"Spending\"},{\"kind\":\"series\",\"id\":\"costs\",\"as\":\"donut\",\"values\":{\"Rent\":900,\"Food\":400}},\
         {\"op\":\"open\",\"surface\":\"plan\",\"module\":\"board\"},\
         {\"kind\":\"embed\",\"id\":\"spend-chart\",\"source\":\"spend\"}]. \
         Change the chart later with \"surface\":\"spend\"; `show` opens it by itself. A chart with many bars or \
         a line needs a larger `size`, about [1000,520], to stay readable. An embed that was made larger may cover \
         its neighbours: move them, or `tidy`.\n\
         Example: [{\"op\":\"open\",\"surface\":\"signup\",\"module\":\"board\",\"title\":\"Sign-up\"},\
         {\"kind\":\"card\",\"id\":\"form\",\"title\":\"Form\",\"text\":\"Email only\",\"color\":\"sky\"},\
         {\"kind\":\"card\",\"id\":\"mail\",\"title\":\"Confirm\"},\
         {\"kind\":\"link\",\"id\":\"form-mail\",\"from\":\"form\",\"to\":\"mail\",\"label\":\"sends\"}]"
    }

    fn edited(&self, surface: &mut Surface, id: &str, given: &Map<String, Value>, before: Option<&Thing>) {
        picture::edited(surface, id, given, before);
    }

    fn settle(&self, surface: &mut Surface) -> Result<(), String> {
        for thing in &surface.things {
            for (field, id) in [("from", thing.text("from")), ("to", thing.text("to"))] {
                if surface.thing(id).is_some_and(is_link) {
                    return Err(format!("`{field}` of link `{}` cannot be another link", thing.id));
                }
            }
            let place = thing.props.get("at").and_then(Place::parse);
            let beside = place.iter().flat_map(Place::neighbours).find(|id| surface.thing(id).is_some_and(is_link));
            if let Some(id) = beside {
                return Err(format!("`at` of `{}` cannot name link `{id}`; name one of the things it joins", thing.id));
            }
            if let Some(id) = thing.list("of").find(|id| surface.thing(id).is_some_and(|t| !is_box(t))) {
                return Err(format!(
                    "group `{}` cannot hold `{id}`; groups hold cards, notes, headings, images and embeds",
                    thing.id
                ));
            }
        }
        picture::settle(surface);
        // A replaced thing keeps its place, which means nothing to a link or a group.
        surface.things.iter_mut().filter(|t| !is_box(t)).for_each(|t| t.pos = None);
        settle_asked(surface);
        settle_new(surface);
        // Now the places that were asked for beside something new.
        settle_asked(surface);
        // What is left waits for something that never gets a place, such as itself. It is placed like anything new.
        surface.things.iter_mut().for_each(|t| drop(t.props.shift_remove("at")));
        settle_new(surface);
        Ok(())
    }

    fn paint(&self, surface: &Surface) -> Scene {
        let areas: Vec<(&Thing, Rect)> = surface.things.iter().filter_map(|t| Some((t, area(surface, t)?))).collect();
        let area_of = |id: &str| areas.iter().find(|(t, _)| t.id == id).map(|(_, r)| *r);
        let of_kind = |kind: &'static str| surface.things.iter().filter(move |t| t.kind == kind);

        let mut nodes: Vec<Node> = Vec::new();
        nodes.extend(of_kind("group").filter_map(|t| Some(group(t, area_of(&t.id)?))));
        let flow = flow(surface).unwrap_or(Flow::Right);
        nodes.extend(of_kind("link").filter_map(|t| {
            let ends = [t.text("from"), t.text("to")];
            // Of two links that join the same things there and back, the later one makes way for the other.
            let twin = of_kind("link")
                .take_while(|other| other.id != t.id)
                .any(|other| [other.text("to"), other.text("from")] == ends);
            let others = areas.iter().filter(|(t, _)| is_box(t) && !ends.contains(&t.id.as_str()));
            let others: Vec<Rect> = others.map(|(_, r)| *r).collect();
            let (from, to) = (area_of(ends[0])?, area_of(ends[1])?);
            Some(link(t, from, to, route(from, to, flow, &others, twin)))
        }));
        nodes.extend(areas.iter().filter(|(t, _)| is_box(t)).map(|(t, r)| boxed(t, *r)));
        // A link in a bow has its middle, where its number and label are, outside the boxes.
        let middles = nodes.iter().map(|n| Rect::centered(n.at, [n.area.w, n.area.h]));
        let bounds = Rect::around(areas.iter().map(|(_, r)| *r).chain(middles)).unwrap_or_default();
        Scene { bounds, dots: true, nodes, space: None }
    }

    /// A box goes where it is dropped, and into the group it is dropped in. A group goes with everything in it. An embed
    /// can be made larger and smaller.
    fn gesture(&self, surface: &Surface, id: &str, gesture: Gesture) -> Vec<Value> {
        let Some(thing) = surface.thing(id) else { return vec![] };
        match gesture {
            Gesture::Move(to) if is_box(thing) => {
                let mut edits = vec![json!({"op": "set", "id": id, "at": to})];
                edits.extend(joining(surface, id, to));
                edits
            }
            Gesture::Move(to) => {
                let from = self.anchor(surface, id);
                from.map(|from| self.carry(surface, id, [to[0] - from[0], to[1] - from[1]])).unwrap_or_default()
            }
            Gesture::Resize(size) if thing.kind == embed::KIND.name => {
                // What the pointer sends is whole, so the size it has is compared as a whole one too.
                vec![super::sized(thing, embed::size(thing).map(f32::round), embed::size_within(size).map(f32::round))]
            }
            Gesture::Resize(_) => vec![],
        }
    }

    /// A group is where its members are, so its place is the middle of the area around them.
    fn anchor(&self, surface: &Surface, id: &str) -> Option<[f32; 2]> {
        let thing = surface.thing(id)?;
        if thing.kind == "group" { area(surface, thing).map(|r| r.center()) } else { thing.pos }
    }

    /// Moving never changes what belongs to what: that is for a drop of one thing alone.
    fn carry(&self, surface: &Surface, id: &str, by: [f32; 2]) -> Vec<Value> {
        let Some(thing) = surface.thing(id) else { return vec![] };
        let moved = |t: &Thing| {
            let [x, y] = t.pos.filter(|_| is_box(t))?;
            Some(json!({"op": "set", "id": t.id, "at": [x + by[0], y + by[1]]}))
        };
        match thing.kind.as_str() {
            "group" => thing.list("of").filter_map(|member| moved(surface.thing(member)?)).collect(),
            _ => moved(thing).into_iter().collect(),
        }
    }

    fn handle(&self, surface: &Surface, thing: &Thing) -> Option<&'static str> {
        match thing.kind.as_str() {
            "group" if area(surface, thing).is_some() => Some("move"),
            "embed" => Some("size"),
            _ => None,
        }
    }
}

/// The edits that put a box dropped at `to` into the group painted there, and take it out of the ones it was in. A
/// group that would be left with nothing in it goes, unless a link holds on to it. A group is as big as it is without
/// the box, so that one which the box itself stretched over a neighbour does not keep it. Dropped inside a group that
/// holds it, a box stays what it was.
fn joining(surface: &Surface, id: &str, to: [f32; 2]) -> Vec<Value> {
    let holds = |group: &Thing| group.list("of").any(|member| member == id);
    let groups = || surface.things.iter().filter(|t| t.kind == "group");
    let under = groups().filter_map(|g| Some((g, room(surface, g, Some(id))?))).filter(|(_, r)| r.contains(to));
    // Of groups that lie over each other, the smaller one is the one that was aimed at.
    let Some((into, _)) = under.min_by(|(_, a), (_, b)| (a.w * a.h).total_cmp(&(b.w * b.h))) else {
        return vec![];
    };
    if holds(into) {
        return vec![];
    }
    let members: Vec<&str> = into.list("of").chain([id]).collect();
    let mut edits = vec![json!({"op": "set", "id": into.id, "of": members})];
    let linked = |group: &Thing| {
        surface.things.iter().any(|t| is_link(t) && [t.text("from"), t.text("to")].contains(&&*group.id))
    };
    for old in groups().filter(|group| holds(group)) {
        let left: Vec<&str> = old.list("of").filter(|member| *member != id).collect();
        edits.push(if left.is_empty() && !linked(old) {
            json!({"op": "remove", "id": old.id})
        } else {
            json!({"op": "set", "id": old.id, "of": left})
        });
    }
    edits
}

fn is_link(thing: &Thing) -> bool {
    thing.kind == "link"
}

/// Whether a thing takes up room of its own.
fn is_box(thing: &Thing) -> bool {
    matches!(thing.kind.as_str(), "card" | "note" | "heading" | picture::NAME | "embed" | "page")
}

/// Titles and texts broken into lines, and the size they need.
fn measure(thing: &Thing) -> (Vec<String>, Vec<String>, [f32; 2]) {
    let widest = |lines: &[String], style| lines.iter().map(|l| text::width(l, style)).fold(0.0, f32::max);
    let height = |lines: &[String], style: Style| lines.len() as f32 * style.size * LEADING;
    match thing.kind.as_str() {
        "card" => {
            let body = thing.text("text");
            let limit = if body.chars().count() > 160 { 330.0 } else { 230.0 };
            let title = text::wrap(thing.text("title"), TITLE, limit);
            let body = if body.trim().is_empty() { vec![] } else { text::wrap(body, TEXT, limit) };
            let w = widest(&title, TITLE).max(widest(&body, TEXT)).clamp(110.0, limit);
            let between = if body.is_empty() { 0.0 } else { 6.0 };
            let h = height(&title, TITLE) + between + height(&body, TEXT);
            (title, body, [(w + 2.0 * PAD).ceil(), (h + 2.0 * PAD - 4.0).ceil()])
        }
        picture::NAME => (vec![], vec![], picture::layout(thing, LABEL, LEADING).size),
        "heading" => {
            let title = text::wrap(thing.text("text"), HEADING, 640.0);
            let size = [widest(&title, HEADING).ceil(), (title.len() as f32 * HEADING.size * 1.15).ceil()];
            (title, vec![], size)
        }
        "embed" => (vec![], vec![], embed::size(thing)),
        "page" => (vec![], vec![], tile::size(thing)),
        _ => {
            let body = text::wrap(thing.text("text"), NOTE, 176.0);
            let size = [212.0, (height(&body, NOTE) + 2.0 * PAD).max(120.0).ceil()];
            (vec![], body, size)
        }
    }
}

/// Where a placed box or a group is.
fn area(surface: &Surface, thing: &Thing) -> Option<Rect> {
    if thing.kind != "group" {
        return Some(Rect::centered(thing.pos?, measure(thing).2));
    }
    room(surface, thing, None)
}

/// The area of a group, as it is or as it would be without one of its members.
fn room(surface: &Surface, group: &Thing, without: Option<&str>) -> Option<Rect> {
    let of = group.list("of").filter(|id| Some(*id) != without);
    let members = Rect::around(of.filter_map(|id| area(surface, surface.thing(id)?)))?;
    let title = if group.text("title").is_empty() { 0.0 } else { GROUP_TITLE };
    let r = members.grow(GROUP_PAD);
    Some(Rect::new(r.x, r.y - title, r.w, r.h + title))
}

/// The flow that was asked for, or else the one most placed links already have.
fn flow(surface: &Surface) -> Option<Flow> {
    match surface.options.get("flow").and_then(|f| f.as_str()) {
        Some("down") => return Some(Flow::Down),
        Some(_) => return Some(Flow::Right),
        None => {}
    }
    // Notes hang beside the flow, so they have no say in it.
    let center = |id: &str| surface.thing(id).filter(|t| t.kind != "note")?.pos;
    let spans = surface
        .things
        .iter()
        .filter(|t| t.kind == "link")
        .filter_map(|t| Some((center(t.text("from"))?, center(t.text("to"))?)));
    let votes: Vec<bool> = spans.map(|(a, b)| (b[0] - a[0]).abs() >= (b[1] - a[1]).abs()).collect();
    let right = votes.iter().filter(|v| **v).count();
    if votes.is_empty() { None } else { Some(if right * 2 >= votes.len() { Flow::Right } else { Flow::Down }) }
}

/// The areas of everything placed, except the thing itself, its group, and links.
fn taken(surface: &Surface, except: &str) -> Vec<Rect> {
    let others = surface.things.iter().filter(|t| t.id != except && t.list("of").all(|id| id != except));
    others.filter_map(|t| area(surface, t)).collect()
}

/// The areas of all placed cards, notes and headings except one.
fn boxes(surface: &Surface, except: &str) -> Vec<Rect> {
    surface.things.iter().filter(|t| is_box(t) && t.id != except).filter_map(|t| area(surface, t)).collect()
}

/// Moves a box in steps along `step` until it is clear of everything else.
fn slide(mut rect: Rect, step: [f32; 2], taken: &[Rect]) -> Rect {
    // A step always leaves the box it hit, so this ends after at most one step for every box.
    while let Some(hit) = taken.iter().find(|t| t.grow(GAP / 2.0 - 1.0).overlaps(&rect)) {
        let clear = GAP / 2.0;
        match step {
            [x, _] if x > 0.0 => rect.x = hit.right() + clear,
            [x, _] if x < 0.0 => rect.x = hit.x - clear - rect.w,
            [_, y] if y < 0.0 => rect.y = hit.y - clear - rect.h,
            _ => rect.y = hit.bottom() + clear,
        }
    }
    rect
}

fn beside(anchor: Rect, size: [f32; 2], [dx, dy]: [f32; 2], gap: f32) -> Rect {
    let [x, y] = anchor.center();
    Rect::centered([x + dx * ((anchor.w + size[0]) / 2.0 + gap), y + dy * ((anchor.h + size[1]) / 2.0 + gap)], size)
}

/// The area to stay clear of when `new` goes beside `id` in this direction: the thing itself, extended to the far side of
/// the group around it. Things in the same group can be direct neighbours.
fn edge(surface: &Surface, id: &str, new: &str, direction: [f32; 2]) -> Option<Rect> {
    let own = area(surface, surface.thing(id)?)?;
    let holds = |t: &&Thing, id: &str| t.list("of").any(|member| member == id);
    let groups = surface.things.iter().filter(|t| holds(t, id) && !holds(t, new));
    let whole = Rect::around(groups.filter_map(|g| area(surface, g)).chain([own]))?;
    Some(if direction[0] == 0.0 {
        Rect::new(own.x, whole.y, own.w, whole.h)
    } else {
        Rect::new(whole.x, own.y, whole.w, own.h)
    })
}

/// Gives things the place that was asked for in `at`, as far as it is known yet.
fn settle_asked(surface: &mut Surface) {
    // A place may refer to a thing that is itself waiting for its place, so repeat while that helps.
    loop {
        let settled = |t: &Thing| area(surface, t).is_some() && !t.props.contains_key("at");
        // Whether everything a place depends on is settled. The group around a neighbour counts too, if that is possible.
        let ready = |t: &Thing, with_borders: bool| {
            let holds = |group: &Thing, id: &str| group.list("of").any(|member| member == id);
            // The thing itself may be a member. It does not have to wait for itself.
            let complete = |group: &Thing| {
                group.list("of").filter(|id| *id != t.id).filter_map(|id| surface.thing(id)).all(settled)
            };
            let known = |id: &str| {
                let around = |group: &&Thing| holds(group, id) && !holds(group, &t.id);
                id != t.id
                    && surface.thing(id).is_some_and(|n| settled(n) && complete(n))
                    && (!with_borders || surface.things.iter().filter(around).all(complete))
            };
            t.props.get("at").and_then(Place::parse).is_some_and(|place| place.neighbours().into_iter().all(known))
        };
        let next = |with_borders| surface.things.iter().position(|t| ready(t, with_borders));
        let ready = next(true).or_else(|| next(false));
        let Some(i) = ready else { break };
        let place = surface.things[i].props.shift_remove("at").as_ref().and_then(Place::parse);
        let thing = &surface.things[i];
        let size = measure(thing).2;
        let around = |id: &str| surface.thing(id).and_then(|t| area(surface, t)).unwrap_or_default();
        let center = match place {
            Some(Place::Point(point)) => point,
            Some(Place::Beside(id, direction)) => {
                let across = if direction[0] == 0.0 { [1.0, 0.0] } else { [0.0, 1.0] };
                let anchor = edge(surface, &id, &thing.id, direction).unwrap_or_default();
                slide(beside(anchor, size, direction, GAP), across, &taken(surface, &thing.id)).center()
            }
            Some(Place::Between(a, b)) => {
                let ([ax, ay], [bx, by]) = (around(&a).center(), around(&b).center());
                let middle = Rect::centered([(ax + bx) / 2.0, (ay + by) / 2.0], size);
                let boxes = boxes(surface, &thing.id);
                if boxes.iter().any(|b| b.overlaps(&middle)) {
                    // Not enough room, so it goes to the nearer free side of the line between them.
                    let across = if (bx - ax).abs() >= (by - ay).abs() { [0.0, 1.0] } else { [1.0, 0.0] };
                    let [one, other] = [across, across.map(|d| -d)].map(|step| slide(middle, step, &boxes).center());
                    let far = |c: [f32; 2]| (c[0] - middle.center()[0]).abs() + (c[1] - middle.center()[1]).abs();
                    if far(one) <= far(other) { one } else { other }
                } else {
                    middle.center()
                }
            }
            None => continue,
        };
        surface.things[i].pos = Some(center);
    }
}

/// The group a thing belongs to and the area of the members that have a place.
fn membership<'a>(surface: &'a Surface, id: &str) -> Option<(&'a Thing, Rect)> {
    let group = surface.things.iter().find(|t| t.list("of").any(|member| member == id))?;
    Some((group, Rect::around(group.list("of").filter_map(|id| area(surface, surface.thing(id)?)))?))
}

/// How much of the boxes that are not members the group of `id` would cover with `id` at `rect`. An area, because a
/// close neighbour can touch the border without being taken in.
fn taken_in(surface: &Surface, id: &str, rect: Rect) -> f32 {
    let Some((group, members)) = membership(surface, id) else { return 0.0 };
    let r = members.union(&rect).grow(GROUP_PAD);
    let r = Rect::new(r.x, r.y - GROUP_TITLE, r.w, r.h + GROUP_TITLE);
    let others = surface.things.iter().filter(|t| is_box(t) && group.list("of").all(|member| member != t.id));
    let shared = |o: Rect| {
        let (w, h) = (r.right().min(o.right()) - r.x.max(o.x), r.bottom().min(o.bottom()) - r.y.max(o.y));
        w.max(0.0) * h.max(0.0)
    };
    others.filter_map(|t| area(surface, t)).map(shared).sum()
}

/// Room for a new member at the side of its group where the group stays compact and grows over nothing else.
fn join(surface: &Surface, id: &str) -> Option<Rect> {
    let (_, members) = membership(surface, id)?;
    let size = measure(surface.thing(id)?).2;
    let cost = |rect: &Rect| {
        let grown = members.union(rect);
        (taken_in(surface, id, *rect), (grown.w / SCREEN[0]).max(grown.h / SCREEN[1]))
    };
    let sides = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]].map(|side| beside(members, size, side, GAP * 0.6));
    let best = sides.into_iter().min_by(|a, b| {
        let (a, b) = (cost(a), cost(b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    })?;
    // Without a free side, not covering a neighbour matters more than staying close.
    Some(slide(best, [0.0, 1.0], &boxes(surface, id)))
}

/// Finds room for everything that has no place yet and does not wait for one it asked for.
fn settle_new(surface: &mut Surface) {
    let is_waiting = |t: &&Thing| is_box(t) && t.pos.is_none() && !t.props.contains_key("at");
    let links: Vec<(String, String)> = surface
        .things
        .iter()
        .filter(|t| t.kind == "link")
        .map(|t| (t.text("from").to_owned(), t.text("to").to_owned()))
        .collect();
    let waiting = surface.things.iter().filter(is_waiting).map(|t| t.id.clone());
    let (mut remarks, mut waiting): (Vec<_>, Vec<_>) = waiting.partition(|id| is_remark(surface, id, &links));
    settle_linked(surface, &mut waiting, &links);
    settle_block(surface, waiting, &links);
    // Remarks come last, when what they are about has its place.
    settle_linked(surface, &mut remarks, &links);
    // Some are about something without a place, such as an empty group.
    settle_block(surface, remarks, &links);
}

/// A note linked to something that is not a note is a remark about it, not a step in the flow.
fn is_remark(surface: &Surface, id: &str, links: &[(String, String)]) -> bool {
    let is_note = |id: &str| surface.thing(id).is_some_and(|t| t.kind == "note");
    is_note(id) && links.iter().any(|(a, b)| (a == id && !is_note(b)) || (b == id && !is_note(a)))
}

/// Puts things next to what they are linked to, as far as that already has a place.
fn settle_linked(surface: &mut Surface, waiting: &mut Vec<String>, links: &[(String, String)]) {
    let flow = flow(surface).unwrap_or(Flow::Right);
    let label = widest_label(surface);
    let (onward, across) = if flow == Flow::Right { ([1.0, 0.0], [0.0, 1.0]) } else { ([0.0, 1.0], [1.0, 0.0]) };
    loop {
        let next = waiting.iter().enumerate().find_map(|(i, id)| {
            let remark = is_remark(surface, id, links);
            links.iter().find_map(|(from, to)| {
                let (other, direction) = if to == id {
                    (from, onward_from(surface, from, links, flow).unwrap_or(onward))
                } else if from == id {
                    (to, onward.map(|d| -d))
                } else {
                    return None;
                };
                let beside = if remark { free_side(surface, other, id, [across, onward]) } else { direction };
                Some((i, edge(surface, other, id, beside)?, beside, remark))
            })
        });
        let Some((i, anchor, direction, remark)) = next else {
            // Next to the other members of its group, if those already have a place.
            let joining = waiting.iter().enumerate().find_map(|(i, id)| Some((i, join(surface, id)?)));
            let Some((i, rect)) = joining else { break };
            place(surface, &waiting.remove(i), rect.center());
            continue;
        };
        let id = waiting.remove(i);
        let size = measure(surface.thing(&id).expect("waiting things exist")).2;
        let along = if direction[0] == 0.0 { Flow::Down } else { Flow::Right };
        let (gap, step) = match along {
            Flow::Right if remark => (GAP, [0.0, 1.0]),
            Flow::Down if remark => (GAP, [1.0, 0.0]),
            Flow::Right => (between_ranks(along, label), [0.0, 1.0]),
            Flow::Down => (between_ranks(along, label), [1.0, 0.0]),
        };
        let rect = slide(beside(anchor, size, direction, gap), step, &taken(surface, &id));
        // Beside its link, unless its group would then take in more neighbours than it has to.
        let rect = match join(surface, &id) {
            Some(joined) if taken_in(surface, &id, joined) < taken_in(surface, &id, rect) => joined,
            _ => rect,
        };
        place(surface, &id, rect.center());
    }
}

/// The first of these sides, or else of the opposite ones, where nothing stands between `id` and a new thing beside it.
fn free_side(surface: &Surface, id: &str, new: &str, sides: [[f32; 2]; 2]) -> [f32; 2] {
    let clear = |side: &[f32; 2]| {
        let own = area(surface, surface.thing(id)?)?;
        let there = beside(edge(surface, id, new, *side)?, measure(surface.thing(new)?).2, *side, GAP);
        let way = Rect::around([own, there])?;
        let others = surface.things.iter().filter(|t| is_box(t) && t.id != id && t.id != new);
        Some(!others.filter_map(|t| area(surface, t)).any(|r| r.overlaps(&way)))
    };
    let all = [sides[0], sides[1], sides[0].map(|d| -d), sides[1].map(|d| -d)];
    all.into_iter().find(|side| clear(side) == Some(true)).unwrap_or(sides[0])
}

/// The direction in which links run at this thing, going by the one that leads to it. It differs from the flow of the whole
/// board in every second row of a folded chain, and in a group that is turned.
fn onward_from(surface: &Surface, id: &str, links: &[(String, String)], flow: Flow) -> Option<[f32; 2]> {
    let (before, _) = links.iter().find(|(from, to)| to == id && from != id)?;
    let (a, b) = (area(surface, surface.thing(before)?)?, area(surface, surface.thing(id)?)?);
    let sideways = (a.right() < b.x || b.right() < a.x).then_some([(b.x - a.x).signum(), 0.0]);
    let vertical = (a.bottom() < b.y || b.bottom() < a.y).then_some([0.0, (b.y - a.y).signum()]);
    if flow == Flow::Right { sideways.or(vertical) } else { vertical.or(sideways) }
}

/// Lays out what is connected to nothing that has a place yet, and puts it beside or below everything else.
fn settle_block(surface: &mut Surface, waiting: Vec<String>, links: &[(String, String)]) {
    if waiting.is_empty() {
        return;
    }
    // Everything runs to the right, unless turning the groups, the way between them, or both fits a screen at a clearly
    // larger scale. A flow that is already there is followed.
    let shapes = match flow(surface) {
        Some(flow) => vec![(flow, flow), (if flow == Flow::Right { Flow::Down } else { Flow::Right }, flow)],
        None => [Flow::Right, Flow::Down].into_iter().flat_map(|o| [(Flow::Right, o), (Flow::Down, o)]).collect(),
    };
    let mut best: Option<(f32, Vec<(String, Rect)>)> = None;
    for (within, between) in shapes {
        let boxes = compose(surface, &waiting, links, within, between);
        let scale = scale(boxes.iter().map(|(_, r)| *r));
        if best.as_ref().is_none_or(|(least, _)| scale > least * 1.1) {
            best = Some((scale, boxes));
        }
    }
    let boxes = best.map(|(_, boxes)| boxes).unwrap_or_default();

    // The block goes below what is there, or to its right if that keeps the picture closer to the shape of a screen.
    let outer = Rect::around(boxes.iter().map(|(_, r)| *r)).unwrap_or_default();
    let present = Rect::around(surface.things.iter().filter_map(|t| area(surface, t)));
    let [dx, dy] = match present {
        None => [-outer.center()[0], -outer.center()[1]],
        Some(p) if p.w + outer.w < SCREEN[0] / SCREEN[1] * p.h.max(outer.h) => {
            [p.right() + GAP * 1.5 - outer.x, p.center()[1] - outer.center()[1]]
        }
        Some(p) => [p.center()[0] - outer.center()[0], p.bottom() + GAP * 1.5 - outer.y],
    };
    for (id, rect) in boxes {
        let [x, y] = rect.center();
        place(surface, &id, [x + dx, y + dy]);
    }
}

/// Arranges things that have no place yet: first inside each group, then the groups and what is in none.
fn compose(
    surface: &Surface,
    waiting: &[String],
    links: &[(String, String)],
    within: Flow,
    between: Flow,
) -> Vec<(String, Rect)> {
    let mut alone = waiting.to_vec();
    let mut blocks: Vec<Vec<(String, Rect)>> = Vec::new();
    let mut frames: Vec<Rect> = Vec::new();
    for group in surface.things.iter().filter(|t| t.kind == "group") {
        let (members, rest): (Vec<_>, Vec<_>) = alone.into_iter().partition(|id| group.list("of").any(|m| m == id));
        alone = rest;
        if !members.is_empty() {
            let block = arrange(surface, &members, links, within);
            let around = Rect::around(block.iter().map(|(_, r)| *r)).unwrap_or_default().grow(GROUP_PAD);
            frames.push(Rect::new(around.x, around.y - GROUP_TITLE, around.w, around.h + GROUP_TITLE));
            blocks.push(block);
        }
    }
    for id in alone {
        let block = arrange(surface, &[id], links, within);
        frames.push(block[0].1);
        blocks.push(block);
    }
    // A link to a group is a link to its block.
    let block_of = |id: &str| {
        let holds = |member: &str| surface.thing(id).is_some_and(|t| t.list("of").any(|m| m == member));
        blocks.iter().position(|b| b.iter().any(|(member, _)| member == id || holds(member)))
    };
    let edges: Vec<(usize, usize)> =
        links.iter().filter_map(|(a, b)| Some((block_of(a)?, block_of(b)?))).filter(|(a, b)| a != b).collect();
    let sizes: Vec<[f32; 2]> = frames.iter().map(|r| [r.w, r.h]).collect();
    let centers = connected_then_loose(&sizes, &edges, between, widest_label(surface));
    let moved = blocks.into_iter().zip(frames).zip(centers).flat_map(|((block, frame), center)| {
        let from = frame.center();
        let by = [center[0] - from[0], center[1] - from[1]];
        block.into_iter().map(move |(id, r)| (id, Rect::new(r.x + by[0], r.y + by[1], r.w, r.h)))
    });
    moved.collect()
}

/// The scale at which all of this fits a screen, up to life size.
fn scale(boxes: impl Iterator<Item = Rect>) -> f32 {
    let around = Rect::around(boxes).unwrap_or_default();
    (SCREEN[0] / around.w).min(SCREEN[1] / around.h).min(1.0)
}

/// Room for a link and its label. Labels are wide and low, so only a rightward flow depends on them.
fn between_ranks(flow: Flow, label: f32) -> f32 {
    if flow == Flow::Right { (label + 34.0).max(GAP * 2.0) } else { GAP * 1.3 }
}

/// The width of the widest link label on the surface.
fn widest_label(surface: &Surface) -> f32 {
    surface.things.iter().map(|t| text::width(&label(t), LABEL)).fold(0.0, f32::max)
}

fn label(link: &Thing) -> String {
    text::clip(link.text("label"), LABEL, 170.0)
}

fn place(surface: &mut Surface, id: &str, [x, y]: [f32; 2]) {
    if let Some(thing) = surface.things.iter_mut().find(|t| t.id == id) {
        thing.pos = Some([x.round(), y.round()]);
    }
}

fn arrange(surface: &Surface, ids: &[String], links: &[(String, String)], flow: Flow) -> Vec<(String, Rect)> {
    let index = |id: &str| ids.iter().position(|i| i == id);
    let edges: Vec<_> = links.iter().filter_map(|(a, b)| Some((index(a)?, index(b)?))).collect();
    let sizes: Vec<_> = ids.iter().map(|id| surface.thing(id).map(|t| measure(t).2).unwrap_or_default()).collect();
    let centers = connected_then_loose(&sizes, &edges, flow, widest_label(surface));
    ids.iter().cloned().zip(centers.into_iter().zip(sizes).map(|(c, s)| Rect::centered(c, s))).collect()
}

/// Linked boxes in ranks, with a grid of the unlinked ones underneath.
fn connected_then_loose(sizes: &[[f32; 2]], edges: &[(usize, usize)], flow: Flow, label: f32) -> Vec<[f32; 2]> {
    let (linked, loose): (Vec<usize>, Vec<usize>) =
        (0..sizes.len()).partition(|i| edges.iter().any(|(a, b)| a == i || b == i));
    let mut centers = vec![[0.0; 2]; sizes.len()];
    let edges: Vec<_> = edges
        .iter()
        .filter_map(|(a, b)| Some((linked.iter().position(|i| i == a)?, linked.iter().position(|i| i == b)?)))
        .collect();
    let linked_sizes: Vec<_> = linked.iter().map(|&i| sizes[i]).collect();
    // A line may be a little longer than the screen: slightly smaller text is better than one more line.
    let (ahead, length, turn) = match flow {
        Flow::Right => (between_ranks(flow, label), SCREEN[0] * 1.1, Flow::Down),
        Flow::Down => (between_ranks(flow, label), SCREEN[1] * 1.1, Flow::Right),
    };
    let straight = layered::layout(&linked_sizes, &edges, flow, [ahead, GAP * 0.75]);
    let folded = layered::fold(&linked_sizes, &edges, flow, length, [ahead, GAP * 0.75, between_ranks(turn, label)]);
    let fits = |centers: &[[f32; 2]]| scale(centers.iter().zip(&linked_sizes).map(|(c, s)| Rect::centered(*c, *s)));
    let placed = folded.filter(|folded| fits(folded) > fits(&straight) * 1.1).unwrap_or(straight);
    for (&i, center) in linked.iter().zip(placed) {
        centers[i] = center;
    }
    let ranks = Rect::around(linked.iter().map(|&i| Rect::centered(centers[i], sizes[i])));

    // As many columns as make the grid about as wide as a screen.
    let area: f32 = loose.iter().map(|&i| (sizes[i][0] + GAP) * (sizes[i][1] + GAP)).sum();
    let widest = loose.iter().map(|&i| sizes[i][0]).fold(1.0, f32::max);
    let width = ranks.map_or(0.0, |r| r.w).max((area * SCREEN[0] / SCREEN[1]).sqrt());
    let columns = (((width + GAP) / (widest + GAP * 0.6)).round() as usize).clamp(1, 8);
    // One row less wide is better than a single thing left over in the last row.
    let columns =
        if columns > 2 && loose.len() > columns && loose.len() % columns == 1 { columns - 1 } else { columns };
    let left = ranks.map_or(0.0, |r| r.x);
    let mut top = ranks.map_or(0.0, |r| r.bottom() + GAP * 1.4);
    for row in loose.chunks(columns) {
        let height = row.iter().map(|&i| sizes[i][1]).fold(0.0, f32::max);
        for (column, &i) in row.iter().enumerate() {
            centers[i] = [left + column as f32 * (widest + GAP * 0.6) + sizes[i][0] / 2.0, top + sizes[i][1] / 2.0];
        }
        top += height + GAP * 0.6;
    }
    centers
}

fn color<'a>(thing: &'a Thing, default: &'a str) -> &'a str {
    match thing.text("color") {
        "" => default,
        color => color,
    }
}

/// The colour of text on a sheet of this colour.
fn text_on(sheet: &str) -> &'static str {
    // `ink` is dark in one theme and light in the other, and the canvas is always its opposite.
    if sheet == "ink" {
        return "canvas";
    }
    let part = |at: usize| sheet.get(at..at + 2).and_then(|h| u32::from_str_radix(h, 16).ok());
    match (sheet.starts_with('#'), part(1), part(3), part(5)) {
        (true, Some(r), Some(g), Some(b)) if 3 * r + 6 * g + b < 1200 => "#ffffff",
        _ => "on-color",
    }
}

fn heading_color(thing: &Thing) -> String {
    match thing.text("color") {
        "" | "ink" => "ink".to_owned(),
        color => format!("{color}-ink"),
    }
}

fn node(thing: &Thing, area: Rect, enter: Enter, shapes: Vec<Shape>) -> Node {
    let at = area.center();
    let area = Rect::centered([0.0, 0.0], [area.w, area.h]);
    Node {
        key: thing.id.clone(),
        thing: Some(thing.id.clone()),
        part: None,
        traced: false,
        n: Some(thing.n),
        at,
        area,
        drag: is_box(thing),
        enter,
        shapes,
    }
}

/// A card, note or heading.
fn boxed(thing: &Thing, area: Rect) -> Node {
    let (title, body, [w, h]) = measure(thing);
    let r = Rect::centered([0.0, 0.0], [w, h]);
    let shapes = match thing.kind.as_str() {
        "card" => {
            let hue = color(thing, "ink");
            let below = r.y + PAD - 2.0 + title.len() as f32 * TITLE.size * LEADING + 6.0;
            let panel =
                Shape::Rect { rect: r, r: 16.0, fill: Some("panel".into()), stroke: None, width: 0.0, lift: true };
            let tint = Shape::Rect {
                rect: r,
                r: 16.0,
                fill: Some(format!("{hue}/{}", if hue == "ink" { 3 } else { 15 })),
                stroke: Some(format!("{hue}/{}", if hue == "ink" { 16 } else { 50 })),
                width: 1.5,
                lift: false,
            };
            let mut shapes = vec![panel, tint, Shape::text([r.x + PAD, r.y + PAD - 2.0], title, TITLE, LEADING, "ink")];
            if !body.is_empty() {
                shapes.push(Shape::text([r.x + PAD, below], body, TEXT, LEADING, "ink/76"));
            }
            shapes
        }
        picture::NAME => picture::shapes(thing, LABEL, LEADING, Some("panel"), "ink/76"),
        "heading" => vec![Shape::text([r.x, r.y], title, HEADING, 1.15, heading_color(thing))],
        // Only the frame. What it shows is on another surface, which `embed::scene` composes into it.
        "embed" => vec![
            Shape::Rect { rect: r, r: 16.0, fill: Some("panel".into()), stroke: None, width: 0.0, lift: true },
            Shape::Rect {
                rect: r,
                r: 16.0,
                fill: Some("ink/3".into()),
                stroke: Some("ink/16".into()),
                width: 1.5,
                lift: false,
            },
        ],
        // Browser lane: only the frame and the name. The window draws the page over it.
        "page" => tile::shapes(thing, r),
        _ => {
            let hue = color(thing, "amber");
            let sheet = Shape::Rect { rect: r, r: 5.0, fill: Some(hue.into()), stroke: None, width: 0.0, lift: true };
            let height = body.len() as f32 * NOTE.size * LEADING;
            vec![sheet, Shape::text([r.x + 18.0, -height / 2.0], body, NOTE, LEADING, text_on(hue))]
        }
    };
    node(thing, area, Enter::Pop, shapes)
}

fn group(thing: &Thing, area: Rect) -> Node {
    let hue = color(thing, "ink");
    let r = Rect::centered([0.0, 0.0], [area.w, area.h]);
    let mut shapes = vec![Shape::Rect {
        rect: r,
        r: 26.0,
        fill: Some(format!("{hue}/{}", if hue == "ink" { 4 } else { 8 })),
        stroke: Some(format!("{hue}/22")),
        width: 1.5,
        lift: false,
    }];
    if !thing.text("title").is_empty() {
        let style = Style::body(15.0, 650);
        let title = text::clip(thing.text("title"), style, r.w - 2.0 * GROUP_PAD);
        let fill = if hue == "ink" { "ink/70".to_owned() } else { format!("{hue}-ink") };
        shapes.push(Shape::text([r.x + GROUP_PAD, r.y + 20.0], vec![title], style, LEADING, fill));
    }
    node(thing, area, Enter::Fade, shapes)
}

/// The curve of a link: from side to side along the flow, or in a bow if something stands in the way or `aside` asks for it.
fn route(from: Rect, to: Rect, flow: Flow, others: &[Rect], aside: bool) -> [[f32; 2]; 4] {
    let (a, b) = (from.center(), to.center());
    let apart = [(b[0] - a[0]).abs() - (from.w + to.w) / 2.0, (b[1] - a[1]).abs() - (from.h + to.h) / 2.0];
    // The sides along the flow, as long as there is room for a line between them.
    let along = if flow == Flow::Right { 0 } else { 1 };
    let axis = if apart[along] > 24.0 || apart[along] >= apart[1 - along] { along } else { 1 - along };
    let direction = if b[axis] >= a[axis] { 1.0 } else { -1.0 };
    let half = |r: Rect, axis| if axis == 0 { r.w / 2.0 } else { r.h / 2.0 };
    let (mut start, mut end) = (a, b);
    start[axis] += direction * (half(from, axis) + 5.0);
    end[axis] -= direction * (half(to, axis) + 7.0);
    let bend = ((end[axis] - start[axis]).abs() * 0.5).clamp(18.0, 160.0) * direction;
    let (mut leave, mut arrive) = (start, end);
    leave[axis] += bend;
    arrive[axis] -= bend;
    let direct = [start, leave, arrive, end];

    let hits = |curve: &[[f32; 2]; 4]| {
        let points = (1..32).map(|i| on_curve(curve, i as f32 / 32.0));
        points
            .filter(|&[x, y]| {
                others.iter().chain([&from, &to]).any(|r| r.x < x && x < r.right() && r.y < y && y < r.bottom())
            })
            .count()
    };
    let blocked = hits(&direct);
    if blocked == 0 && !aside {
        return direct;
    }
    // Leave and arrive on whichever sides give a free way: the same side if possible, first below or to the right, and as
    // flat as possible.
    let length = (b[axis] - a[axis]).abs();
    let sides = [(1 - axis, 1.0), (1 - axis, -1.0), (axis, 1.0), (axis, -1.0)];
    let same = sides.map(|side| (side, side));
    let mixed = sides.into_iter().flat_map(|s| sides.map(|e| (s, e))).filter(|(s, e)| s != e);
    let pairs: Vec<_> = same.into_iter().chain(mixed).collect();
    let bows = [0.16, 0.3, 0.5].into_iter().flat_map(|depth| {
        let reach = f32::max(length * depth, 34.0);
        pairs.iter().map(move |&((leaves, out), (arrives, back))| {
            let (mut start, mut end) = (a, b);
            start[leaves] += out * (half(from, leaves) + 5.0);
            end[arrives] += back * (half(to, arrives) + 7.0);
            let (mut leave, mut arrive) = (start, end);
            leave[leaves] += out * reach;
            arrive[arrives] += back * reach;
            [start, leave, arrive, end]
        })
    });
    let best = bows.map(|bow| (hits(&bow), bow)).min_by_key(|(hits, _)| *hits);
    best.filter(|(hits, _)| aside || *hits < blocked).map_or(direct, |(_, bow)| bow)
}

fn on_curve([a, b, c, d]: &[[f32; 2]; 4], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let at = |i: usize| u * u * u * a[i] + 3.0 * u * u * t * b[i] + 3.0 * u * t * t * c[i] + t * t * t * d[i];
    [at(0), at(1)]
}

fn link(thing: &Thing, from: Rect, to: Rect, curve: [[f32; 2]; 4]) -> Node {
    let middle = on_curve(&curve, 0.5);
    let local = |p: [f32; 2]| [p[0] - middle[0], p[1] - middle[1]];
    let hue = match thing.text("color") {
        "" => "ink/45".to_owned(),
        color => format!("{color}-ink"),
    };
    let arrow = thing.text("arrow");
    let mut shapes = vec![Shape::Curve {
        points: curve.map(local).to_vec(),
        stroke: hue,
        width: 2.25,
        dashed: thing.text("line") == "dashed",
        heads: [arrow == "both", arrow != "none"],
    }];
    let mut size = [44.0, 30.0];
    if !thing.text("label").is_empty() {
        let label = label(thing);
        size[0] = text::width(&label, LABEL) + 12.0;
        let high = LABEL.size * LEADING;
        let covered = Rect::centered(middle, [size[0], high]);
        // Cards are painted over links. Where they stand too close for the label, it goes above them.
        let top = if curve[0][1] == curve[1][1] && (covered.overlaps(&from) || covered.overlaps(&to)) {
            from.y.min(to.y) - high - 6.0 - middle[1]
        } else {
            -high / 2.0
        };
        shapes.push(Shape::Text {
            at: [0.0, top],
            lines: vec![label],
            size: LABEL.size,
            leading: LEADING,
            weight: LABEL.weight,
            font: LABEL.font,
            fill: "ink/85".into(),
            align: Align::Center,
            halo: Some("canvas".into()),
        });
    }
    node(thing, Rect::centered(middle, size), Enter::Draw, shapes)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::stage::{Stage, tests::stage};

    fn board(mut things: Vec<Value>) -> Stage {
        things.insert(0, json!({"op": "open", "surface": "s", "module": "board"}));
        stage(Value::Array(things))
    }

    fn card(id: &str) -> Value {
        json!({"kind": "card", "id": id, "title": format!("Card {id}"), "text": "Some words that explain it"})
    }

    fn link(from: &str, to: &str) -> Value {
        json!({"kind": "link", "id": format!("{from}-{to}"), "from": from, "to": to})
    }

    fn rect(stage: &Stage, id: &str) -> Rect {
        let surface = stage.current().unwrap();
        area(surface, surface.thing(id).unwrap()).unwrap()
    }

    fn assert_apart(stage: &Stage) {
        let surface = stage.current().unwrap();
        let boxes: Vec<_> =
            surface.things.iter().filter(|t| is_box(t)).map(|t| (&t.id, area(surface, t).unwrap())).collect();
        for (i, (id, a)) in boxes.iter().enumerate() {
            for (other, b) in &boxes[i + 1..] {
                assert!(!a.overlaps(b), "{id} overlaps {other}");
            }
        }
    }

    #[test]
    fn linked_cards_follow_the_flow() {
        let stage = board(vec![card("a"), card("b"), card("c"), link("a", "b"), link("b", "c")]);
        assert!(rect(&stage, "a").right() < rect(&stage, "b").x && rect(&stage, "b").right() < rect(&stage, "c").x);
        assert_apart(&stage);
    }

    #[test]
    fn a_label_fits_between_the_cards() {
        let mut ab = link("a", "b");
        ab["label"] = json!("requires approval");
        let stage = board(vec![card("a"), card("b"), ab]);
        let room = rect(&stage, "b").x - rect(&stage, "a").right();
        assert!(room > text::width("requires approval", LABEL));
    }

    #[test]
    fn a_label_between_cards_that_stand_close_goes_above_them() {
        let mut ab = link("a", "b");
        ab["label"] = json!("requires approval");
        let stage = board(vec![card("a"), card("b")]).apply(&[ab]).unwrap().stage;
        let scene = Board.paint(stage.current().unwrap());
        let node = scene.nodes.iter().find(|n| n.key == "a-b").unwrap();
        let Some(Shape::Text { at, .. }) = node.shapes.last() else { panic!("no label") };
        assert!(node.at[1] + at[1] + LABEL.size * LEADING < rect(&stage, "a").y);
    }

    #[test]
    fn a_deep_tree_turns_to_fit_the_screen_and_growth_keeps_its_direction() {
        let mut things: Vec<Value> = ["a", "b", "c", "d", "e", "x"].map(card).to_vec();
        let label = "a rather long explanation";
        things.extend([("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("b", "x")].map(|(from, to)| {
            let mut link = link(from, to);
            link["label"] = label.into();
            link
        }));
        let tall = board(things);
        assert!(rect(&tall, "e").y > rect(&tall, "d").bottom());
        let grown = tall.apply(&[card("h"), link("e", "h")]).unwrap().stage;
        assert!(rect(&grown, "h").y > rect(&grown, "e").bottom());
    }

    #[test]
    fn steps_in_groups_stay_readable() {
        let ids = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let mut things: Vec<Value> = ids.map(card).to_vec();
        things.extend(ids.windows(2).map(|w| link(w[0], w[1])));
        things.push(json!({"kind": "group", "id": "here", "title": "Here", "of": ["a", "b", "c", "d"]}));
        things.push(json!({"kind": "group", "id": "there", "title": "There", "of": ["f", "g", "h"]}));
        let stage = board(things);
        assert_apart(&stage);
        let around = Rect::around(["here", "e", "there"].map(|id| rect(&stage, id))).unwrap();
        let scale = (SCREEN[0] / around.w).min(SCREEN[1] / around.h);
        assert!(scale > 0.7, "{around:?}");
    }

    #[test]
    fn a_note_has_a_clear_way_to_what_it_is_about() {
        // The board runs down, but the group is a row, so a note to the right of `a` would be behind `b`.
        let stage = board(vec![
            json!({"op": "open", "surface": "s", "flow": "down"}),
            json!({"kind": "card", "id": "a", "title": "A", "at": [0, 0]}),
            json!({"kind": "card", "id": "b", "title": "B", "at": "right of a"}),
            link("a", "b"),
            json!({"kind": "group", "id": "g", "title": "G", "of": ["a", "b"]}),
            json!({"kind": "note", "id": "n", "text": "about a"}),
            link("n", "a"),
        ]);
        assert!(rect(&stage, "n").y > rect(&stage, "g").bottom());
        assert!((rect(&stage, "n").center()[0] - rect(&stage, "a").center()[0]).abs() < 1.0);
    }

    #[test]
    fn links_go_around_what_stands_between() {
        let [a, b, c] = [0.0, 300.0, 600.0].map(|x| Rect::new(x, 0.0, 200.0, 100.0));
        let clear = |curve: &[[f32; 2]; 4]| {
            (0..=50).map(|i| on_curve(curve, i as f32 / 50.0)).all(|[x, y]| !b.overlaps(&Rect::new(x, y, 0.1, 0.1)))
        };
        assert!(clear(&route(a, c, Flow::Right, &[b], false)));
        assert!(clear(&route(c, a, Flow::Right, &[b], false)));
        let [there, back] = [route(a, b, Flow::Right, &[], false), route(b, a, Flow::Right, &[], true)];
        assert_eq!(on_curve(&there, 0.5)[1], 50.0);
        assert!(on_curve(&back, 0.5)[1] > 100.0);
    }

    #[test]
    fn a_long_chain_folds_into_rows_and_goes_on_the_way_it_runs() {
        let ids = ["a", "b", "c", "d", "e", "f", "g"];
        let mut things: Vec<Value> = ids.map(card).to_vec();
        things.extend(ids.windows(2).map(|w| link(w[0], w[1])));
        let folded = board(things);
        assert_apart(&folded);
        let around = Rect::around(ids.map(|id| rect(&folded, id))).unwrap();
        assert!(around.w < SCREEN[0] * 1.1 && around.h < SCREEN[1], "{around:?}");
        assert!(rect(&folded, "g").right() < rect(&folded, "f").x);
        let columns = folded.apply(&[json!({"op": "open", "surface": "s", "flow": "down"}), json!({"op": "tidy"})]);
        let columns = columns.unwrap().stage;
        assert_apart(&columns);
        let around = Rect::around(ids.map(|id| rect(&columns, id))).unwrap();
        assert!(around.w < SCREEN[0] && around.h < SCREEN[1] * 1.1, "{around:?}");
        assert!(rect(&columns, "b").y > rect(&columns, "a").bottom());
        let grown = folded.apply(&[card("h"), link("g", "h")]).unwrap().stage;
        assert!(rect(&grown, "h").right() < rect(&grown, "g").x);
        assert_eq!(rect(&grown, "h").y, rect(&grown, "g").y);
    }

    #[test]
    fn adding_never_moves_what_is_there() {
        let before = board(vec![card("a"), card("b"), link("a", "b")]);
        let after = before.apply(&[card("c"), link("a", "c"), card("d"), card("e")]).unwrap().stage;
        for id in ["a", "b"] {
            assert_eq!(rect(&before, id), rect(&after, id));
        }
        assert!(rect(&after, "c").x > rect(&after, "a").right());
        assert_apart(&after);
    }

    #[test]
    fn asked_places_are_kept_even_when_they_depend_on_each_other() {
        let stage = board(vec![
            json!({"kind": "note", "id": "c", "text": "c", "at": "below b"}),
            json!({"kind": "note", "id": "b", "text": "b", "at": "right of a"}),
            json!({"kind": "note", "id": "a", "text": "a", "at": [100, 50]}),
        ]);
        let (a, b, c) = (rect(&stage, "a"), rect(&stage, "b"), rect(&stage, "c"));
        assert_eq!(a.center(), [100.0, 50.0]);
        assert!(b.x > a.right() && b.center()[1] == 50.0);
        assert!(c.y > b.bottom() && c.center()[0] == b.center()[0]);
        assert!(stage.current().unwrap().things.iter().all(|t| !t.props.contains_key("at")));
    }

    #[test]
    fn a_place_beside_something_new_is_kept() {
        let stage = board(vec![card("a"), card("b"), json!({"kind": "note", "id": "c", "text": "c", "at": "below b"})]);
        let (b, c) = (rect(&stage, "b"), rect(&stage, "c"));
        assert!(c.y > b.bottom() && c.center()[0] == b.center()[0]);
        assert_apart(&stage);
    }

    #[test]
    fn a_place_beside_a_member_of_a_group_is_on_the_side_that_was_asked_for() {
        let stage = board(vec![card("a"), json!({"kind": "group", "id": "g", "title": "Group", "of": ["a"]})]);
        let put = |at: &str| {
            let note = json!({"kind": "note", "id": "n", "text": "n", "at": at});
            rect(&stage.apply(&[note]).unwrap().stage, "n")
        };
        let (a, g) = (rect(&stage, "a").center(), rect(&stage, "g"));
        let (below, right) = (put("below a"), put("right of a"));
        assert!(below.y > g.bottom() && below.center()[0] == a[0]);
        assert!(right.x > g.right() && right.center()[1] == a[1]);
        assert!(put("above a").bottom() < g.y && put("left of a").right() < g.x);
    }

    #[test]
    fn a_place_beside_a_link_is_refused() {
        let stage = board(vec![card("a"), card("b"), link("a", "b")]);
        let error = stage.apply(&[json!({"op": "set", "id": "a", "at": "below #3"})]).unwrap_err();
        assert!(error.contains("cannot name link `a-b`"), "{error}");
    }

    #[test]
    fn a_place_beside_a_group_waits_for_all_its_members() {
        let stage = board(vec![
            json!({"kind": "note", "id": "a", "text": "a", "at": [0, 0]}),
            json!({"kind": "note", "id": "c", "text": "c", "at": "right of g"}),
            json!({"kind": "note", "id": "b", "text": "b", "at": [284, 0]}),
            json!({"kind": "group", "id": "g", "of": ["a", "b"]}),
        ]);
        assert!(rect(&stage, "c").x > rect(&stage, "g").right());
    }

    #[test]
    fn a_place_beside_a_member_waits_for_the_rest_of_the_group() {
        let stage = board(vec![
            json!({"kind": "note", "id": "a", "text": "a", "at": [0, 0]}),
            json!({"kind": "note", "id": "c", "text": "c", "at": "right of a"}),
            json!({"kind": "note", "id": "b", "text": "b", "at": [262, 0]}),
            json!({"kind": "group", "id": "g", "of": ["a", "b"]}),
        ]);
        assert!(rect(&stage, "c").x > rect(&stage, "g").right());
        // Here the group cannot be complete first, because its other member waits for c.
        let stage = board(vec![
            json!({"kind": "note", "id": "a", "text": "a", "at": [0, 0]}),
            json!({"kind": "note", "id": "c", "text": "c", "at": "right of a"}),
            json!({"kind": "note", "id": "b", "text": "b", "at": "below c"}),
            json!({"kind": "group", "id": "g", "of": ["a", "b"]}),
        ]);
        assert!(rect(&stage, "c").x > rect(&stage, "a").right() && rect(&stage, "b").y > rect(&stage, "c").bottom());
    }

    #[test]
    fn a_member_can_move_beside_its_own_group() {
        let stage = board(vec![
            json!({"kind": "note", "id": "a", "text": "a", "at": [0, 0]}),
            json!({"kind": "note", "id": "c", "text": "c", "at": [0, 200]}),
            json!({"kind": "group", "id": "g", "of": ["a", "c"]}),
        ]);
        let moved = stage.apply(&[json!({"op": "set", "id": "c", "at": "right of g"})]).unwrap().stage;
        assert!(rect(&moved, "c").x > rect(&stage, "g").right());
    }

    #[test]
    fn a_place_between_two_things_covers_neither() {
        let note = |id: &str| json!({"kind": "note", "id": id, "text": id});
        let mut c = note("c");
        c["at"] = json!("between a and b");
        let stage = board(vec![note("a"), note("b"), c]);
        assert_apart(&stage);
        let (a, b, c) = (rect(&stage, "a").center(), rect(&stage, "b").center(), rect(&stage, "c").center());
        assert_eq!(c[0], (a[0] + b[0]) / 2.0);
    }

    #[test]
    fn a_card_that_becomes_a_link_takes_no_room() {
        let stage = board(vec![card("a"), card("b"), card("c")]);
        let stage = stage.apply(&[json!({"kind": "link", "id": "c", "from": "a", "to": "b"})]).unwrap().stage;
        assert_eq!(stage.current().unwrap().thing("c").unwrap().pos, None);
    }

    #[test]
    fn a_place_beside_something_does_not_cover_a_neighbour() {
        let stage = board(vec![card("a"), json!({"kind": "note", "id": "b", "text": "b", "at": "right of a"})]);
        let stage = stage.apply(&[json!({"kind": "note", "id": "c", "text": "c", "at": "right of a"})]).unwrap().stage;
        assert_apart(&stage);
        assert!(rect(&stage, "c").x > rect(&stage, "a").right());
    }

    #[test]
    fn places_that_go_in_a_circle_still_settle() {
        let stage = board(vec![
            json!({"kind": "note", "id": "a", "text": "a", "at": "right of b"}),
            json!({"kind": "note", "id": "b", "text": "b", "at": "right of a"}),
            json!({"kind": "note", "id": "c", "text": "c", "at": "right of c"}),
        ]);
        assert_apart(&stage);
    }

    #[test]
    fn groups_hold_their_members_and_keep_others_out() {
        let stage = board(vec![
            card("a"),
            card("b"),
            card("c"),
            card("d"),
            json!({"kind": "group", "id": "g", "title": "Inside", "of": ["a", "b"]}),
            link("c", "a"),
        ]);
        let group = rect(&stage, "g");
        for id in ["a", "b"] {
            assert_eq!(group.union(&rect(&stage, id)), group);
        }
        for id in ["c", "d"] {
            assert!(!group.overlaps(&rect(&stage, id)), "{id} is inside the group");
        }
        assert_apart(&stage);
    }

    #[test]
    fn what_is_linked_into_a_group_lands_beside_the_group() {
        let stage =
            board(vec![card("a"), card("b"), link("a", "b"), json!({"kind": "group", "id": "g", "of": ["a", "b"]})]);
        let stage = stage.apply(&[card("c"), link("a", "c")]).unwrap().stage;
        assert!(rect(&stage, "c").x > rect(&stage, "g").right());
    }

    #[test]
    fn a_note_about_something_without_a_place_still_gets_one() {
        let stage = board(vec![card("a"), json!({"kind": "group", "id": "g", "of": ["a"]})]);
        let edits =
            [json!({"op": "remove", "id": "a"}), json!({"kind": "note", "id": "n", "text": "n"}), link("n", "g")];
        let stage = stage.apply(&edits).unwrap().stage;
        assert!(stage.current().unwrap().thing("n").unwrap().pos.is_some());
    }

    #[test]
    fn a_link_in_a_bow_is_inside_the_picture() {
        let at = |id: &str, x: f32| json!({"kind": "card", "id": id, "title": id, "at": [x, 0]});
        let stage = board(vec![at("a", 0.0), at("b", 400.0), at("c", 800.0), link("a", "c")]);
        let scene = Board.paint(stage.current().unwrap());
        let link = scene.nodes.iter().find(|n| n.key == "a-c").unwrap();
        assert!(!rect(&stage, "b").contains(link.at));
        let [w, h] = [link.area.w, link.area.h];
        let around = scene.bounds.union(&Rect::centered(link.at, [w, h]));
        assert_eq!((around.y, around.h), (scene.bounds.y, scene.bounds.h));
    }

    #[test]
    fn a_note_linked_to_a_card_stays_beside_it() {
        let mut things = vec![card("a"), card("b"), card("c"), link("a", "b"), link("b", "c")];
        things.push(json!({"kind": "group", "id": "g", "of": ["b", "c"]}));
        things.push(json!({"kind": "note", "id": "n", "text": "Three weeks"}));
        things.push(link("n", "b"));
        let stage = board(things);
        let (n, b) = (rect(&stage, "n"), rect(&stage, "b"));
        assert_eq!(n.center()[0], b.center()[0]);
        assert!(n.y > rect(&stage, "g").bottom() && n.y < b.bottom() + 120.0);
        assert!(rect(&stage, "a").right() < b.x);

        // Asking for a place steps out of the group in that direction too, not somewhere along its border.
        let stage = stage.apply(&[json!({"kind": "note", "id": "m", "text": "m", "at": "above b"})]).unwrap().stage;
        let m = rect(&stage, "m");
        assert_eq!(m.center()[0], b.center()[0]);
        assert!(m.bottom() < rect(&stage, "g").y);
    }

    #[test]
    fn a_new_member_joins_its_group_without_taking_in_others() {
        let stage = board(vec![card("a")]).apply(&[card("b")]).unwrap().stage;
        let group = json!({"kind": "group", "id": "g", "of": ["a", "c"]});
        let after = stage.apply(&[card("c"), group]).unwrap().stage;
        assert_eq!(rect(&after, "b"), rect(&stage, "b"));
        assert!(!rect(&after, "g").overlaps(&rect(&after, "b")));
        assert_apart(&after);
    }

    #[test]
    fn a_linked_member_joins_its_group_without_taking_in_others() {
        let stage = board(vec![card("a"), card("b")]);
        let group = json!({"kind": "group", "id": "g", "of": ["a", "c"]});
        let after = stage.apply(&[card("c"), group, link("a", "c")]).unwrap().stage;
        // The two stand so close that the border of the group touches b, but b stays outside.
        assert!(!rect(&after, "g").contains(rect(&after, "b").center()));
        assert_apart(&after);
    }

    #[test]
    fn linked_groups_follow_the_flow() {
        let stage = stage(json!([
            {"op": "open", "surface": "s", "module": "board", "flow": "down"},
            card("a"), card("b"),
            {"kind": "group", "id": "g", "of": ["a"]}, {"kind": "group", "id": "h", "of": ["b"]},
            link("g", "h"),
        ]));
        assert!(rect(&stage, "h").y > rect(&stage, "g").bottom());
    }

    #[test]
    fn tidying_arranges_everything_again() {
        let stage = board(vec![card("a"), card("b"), link("a", "b")]);
        let messy = stage.apply(&[json!({"op": "set", "id": "a", "at": [900, 900]})]).unwrap().stage;
        assert_eq!(rect(&messy, "a").center(), [900.0, 900.0]);
        let tidy = messy.apply(&[json!({"op": "tidy"})]).unwrap().stage;
        assert_eq!(tidy, stage);
    }

    #[test]
    fn links_cannot_hang_from_links_and_groups_cannot_nest() {
        let stage = board(vec![card("a"), card("b"), link("a", "b"), json!({"kind": "group", "id": "g", "of": ["a"]})]);
        assert!(stage.apply(&[link("a", "a-b")]).unwrap_err().contains("cannot be another link"));
        assert!(
            stage.apply(&[json!({"kind": "group", "id": "h", "of": ["g"]})]).unwrap_err().contains("cannot hold `g`")
        );
    }

    #[test]
    fn every_thing_is_painted_with_its_number() {
        let stage = board(vec![
            card("a"),
            json!({"kind": "note", "id": "b", "text": "hi"}),
            link("a", "b"),
            json!({"kind": "group", "id": "g", "of": ["b"]}),
        ]);
        let scene = Board.paint(stage.current().unwrap());
        let mut numbers: Vec<_> = scene.nodes.iter().filter_map(|n| n.n).collect();
        numbers.sort();
        assert_eq!(numbers, [1, 2, 3, 4]);
        assert!(scene.nodes.iter().all(|n| scene.bounds.grow(1.0).contains(n.at)));
    }

    #[test]
    fn text_is_readable_on_every_sheet() {
        assert_eq!(["amber", "ink", "#102040", "#ffee88"].map(text_on), ["on-color", "canvas", "#ffffff", "on-color"]);
    }

    #[test]
    fn an_empty_board_paints_nothing() {
        assert!(Board.paint(board(vec![]).current().unwrap()).nodes.is_empty());
    }

    /// A board with two groups, a loose card and an embed.
    fn grouped() -> Stage {
        stage(json!([
            {"op": "open", "surface": "spend", "module": "chart"},
            {"kind": "series", "id": "costs", "as": "donut", "values": {"Rent": 900, "Food": 400}},
            {"op": "open", "surface": "s", "module": "board"},
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Confirm", "at": [300, 0]},
            {"kind": "card", "id": "c", "title": "Budget", "at": [0, 600]},
            {"kind": "card", "id": "d", "title": "Later", "at": [900, 0]},
            {"kind": "embed", "id": "e", "source": "spend", "at": [900, 700]},
            {"kind": "link", "id": "ab", "from": "a", "to": "b"},
            {"kind": "group", "id": "g", "title": "Sign-up", "of": ["a", "b"]},
            {"kind": "group", "id": "h", "title": "Money", "of": ["c"]},
        ]))
    }

    fn gesture(stage: &Stage, id: &str, gesture: Gesture) -> Stage {
        let edits = Board.gesture(stage.current().unwrap(), id, gesture);
        if edits.is_empty() { stage.clone() } else { stage.apply(&edits).unwrap().stage }
    }

    fn members(stage: &Stage, group: &str) -> Vec<String> {
        let group = stage.current().unwrap().thing(group);
        group.map(|g| g.list("of").map(str::to_owned).collect()).unwrap_or_default()
    }

    #[test]
    fn a_group_moves_with_its_members_its_area_and_their_links() {
        let before = grouped();
        let from = rect(&before, "g");
        let [x, y] = from.center();
        let after = gesture(&before, "g", Gesture::Move([x + 70.0, y - 30.0]));
        for id in ["a", "b", "g"] {
            let (was, now) = (rect(&before, id), rect(&after, id));
            assert_eq!([now.x - was.x, now.y - was.y, now.w, now.h], [70.0, -30.0, was.w, was.h], "{id}");
        }
        let link =
            |stage: &Stage| Board.paint(stage.current().unwrap()).nodes.into_iter().find(|n| n.key == "ab").unwrap();
        let (was, now) = (link(&before), link(&after));
        assert_eq!([now.at[0] - was.at[0], now.at[1] - was.at[1]], [70.0, -30.0]);
        assert_eq!(rect(&after, "d"), rect(&before, "d"));
        // A link has no place of its own to give.
        assert!(Board.gesture(before.current().unwrap(), "ab", Gesture::Move([5.0, 5.0])).is_empty());
    }

    #[test]
    fn a_box_dropped_inside_a_group_joins_it_and_leaves_the_one_it_was_in() {
        let before = grouped();
        let inside = rect(&before, "g").center();
        // A loose card joins.
        let after = gesture(&before, "d", Gesture::Move(inside));
        assert_eq!(members(&after, "g"), ["a", "b", "d"]);
        assert_eq!(rect(&after, "d").center(), inside);
        // A member of another group changes groups, and the group it leaves empty goes.
        let after = gesture(&before, "c", Gesture::Move(inside));
        assert_eq!(members(&after, "g"), ["a", "b", "c"]);
        assert!(after.current().unwrap().thing("h").is_none());
        // One of two members leaves the other behind in a group that stays.
        let money = rect(&before, "h").center();
        let after = gesture(&before, "a", Gesture::Move(money));
        assert_eq!([members(&after, "g"), members(&after, "h")], [vec!["b"], vec!["c", "a"]]);
        // An embed is a box like the others.
        let after = gesture(&before, "e", Gesture::Move(inside));
        assert_eq!(members(&after, "g"), ["a", "b", "e"]);
    }

    #[test]
    fn a_box_dropped_in_its_own_group_or_outside_of_all_stays_what_it_was() {
        let before = grouped();
        let g = rect(&before, "g");
        for to in [g.center(), [g.x + 5.0, g.y + 5.0], [g.right() + 400.0, g.y - 400.0]] {
            let after = gesture(&before, "a", Gesture::Move(to));
            assert_eq!([members(&after, "g"), members(&after, "h")], [vec!["a", "b"], vec!["c"]], "{to:?}");
            assert_eq!(rect(&after, "a").center(), to);
        }
    }

    #[test]
    fn a_box_that_missed_can_still_join_and_links_to_a_group_are_kept() {
        let before = grouped();
        let (g, h) = (rect(&before, "g"), rect(&before, "h"));
        // a missed h and lies beyond it: its own group now covers h, and the next drop inside h still joins.
        let missed = gesture(&before, "a", Gesture::Move([h.center()[0], h.bottom() + 300.0]));
        assert_eq!(members(&missed, "g"), ["a", "b"]);
        assert!(rect(&missed, "g").contains(h.center()));
        let joined = gesture(&missed, "a", Gesture::Move(h.center()));
        assert_eq!([members(&joined, "g"), members(&joined, "h")], [vec!["b"], vec!["c", "a"]]);
        // A smaller group inside the painted area of its own group is a place to go to as well.
        let wide = gesture(&before, "b", Gesture::Move([0.0, 1200.0]));
        assert!(rect(&wide, "g").contains(h.center()));
        assert_eq!(members(&gesture(&wide, "b", Gesture::Move(h.center())), "h"), ["c", "b"]);
        // The last member leaves a group that a link holds on to: the group and the link stay.
        let link = json!({"kind": "link", "id": "dh", "from": "d", "to": "h"});
        let linked = before.apply(&[link]).unwrap().stage;
        let after = gesture(&linked, "c", Gesture::Move(g.center()));
        assert_eq!(members(&after, "g"), ["a", "b", "c"]);
        let surface = after.current().unwrap();
        assert!(surface.thing("h").is_some() && surface.thing("dh").is_some());
    }

    #[test]
    fn only_an_embed_takes_a_new_size_from_a_pointer() {
        let before = grouped();
        let surface = before.current().unwrap();
        for id in ["a", "g", "ab"] {
            assert!(Board.gesture(surface, id, Gesture::Resize([300.0, 300.0])).is_empty(), "{id}");
        }
        let after = gesture(&before, "e", Gesture::Resize([801.4, 20.0]));
        let (was, now) = (rect(&before, "e"), rect(&after, "e"));
        assert_eq!([now.w, now.h], [801.0, 140.0]);
        assert_eq!(now.center(), was.center());
        // Pulled out and back to the size it has, it is what it was: no size is written where none was.
        let back = Board.gesture(surface, "e", Gesture::Resize([was.w, was.h]));
        assert_eq!(before.apply(&back).unwrap().stage.current().unwrap().thing("e"), surface.thing("e"));
        // Also when the size it has is not a whole number: back at the same whole size, what was written stays.
        let odd = before.apply(&[json!({"op": "set", "id": "e", "size": [640.5, 360.5]})]).unwrap().stage;
        let surface = odd.current().unwrap();
        let back = Board.gesture(surface, "e", Gesture::Resize([641.0, 361.0]));
        assert_eq!(odd.apply(&back).unwrap().stage.current().unwrap().thing("e"), surface.thing("e"));
    }
}
