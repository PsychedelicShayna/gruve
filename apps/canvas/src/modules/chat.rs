//! A chat: one still page of a feed, as rows that can be said by number or pointed at. An experiment.
//!
//! The surface holds one thing, the feed. Its messages are not things: they are in the store (`crate::feeds`), which is
//! neither saved nor part of the history, and a page of them is painted on top. So this module is no entry of
//! [`super::ALL`]: it is found by name, painted with the store in hand, and refused wherever no feed was started.

// skeleton: the parts that call this are built at the same time. Remove when they are joined.
#![allow(dead_code)]

use serde_json::Value;

use super::{Gesture, Module};
use crate::feeds::{Feeds, Grant, Page};
use crate::scene::{Enter, Node, Rect, Scene, Shape};
use crate::schema::{Field, Kind, Type};
use crate::stage::{Stage, Surface};
use crate::text::Style;

pub const NAME: &str = "chat";

/// The kind of the one thing a chat holds.
pub const FEED: &str = "feed";

const KINDS: &[Kind] = &[Kind {
    name: FEED,
    about: "the messages of one feed, a page at a time; a chat holds exactly one",
    fields: &[Field::new("source", Type::Text).required().about("the name of a feed that the canvas was started with")],
}];

pub struct Chat;

impl Module for Chat {
    fn name(&self) -> &'static str {
        NAME
    }

    fn purpose(&self) -> &'static str {
        "what other people or programs wrote, to read and to copy from; you cannot read or change the messages"
    }

    fn kinds(&self) -> &'static [Kind] {
        KINDS
    }

    fn guide(&self) -> &'static str {
        "A chat shows one feed. The person turns its pages and copies its rows with the chat tools.\n\
         Example: [{\"op\":\"open\",\"surface\":\"team\",\"module\":\"chat\",\"title\":\"Team\"},\
         {\"kind\":\"feed\",\"id\":\"feed\",\"source\":\"team\"}]"
    }

    // skeleton (module): exactly one feed, and whatever else the schema cannot say.
    fn settle(&self, _surface: &mut Surface) -> Result<(), String> {
        Ok(())
    }

    fn tidies(&self) -> bool {
        false
    }

    /// Without the store there is no page: this is what a chat looks like where no feed was started.
    fn paint(&self, surface: &Surface) -> Scene {
        scene(surface, &Page::default())
    }

    /// Nothing here moves.
    fn gesture(&self, _surface: &Surface, _id: &str, _gesture: Gesture) -> Vec<Value> {
        Vec::new()
    }
}

/// The name of the feed that a surface shows, if it is a chat that has one.
pub fn feed_of(surface: &Surface) -> Option<&str> {
    let feed = surface.things.iter().find(|thing| thing.kind == FEED).filter(|_| surface.module == NAME)?;
    Some(feed.text("source")).filter(|source| !source.is_empty())
}

/// Paints a chat with the page its surface shows now.
pub fn paint(surface: &Surface, feeds: &Feeds) -> Scene {
    match feed_of(surface) {
        Some(feed) => scene(surface, &feeds.page(&surface.id, feed)),
        None => Chat.paint(surface),
    }
}

/// One still page: the header line and up to six rows. Each row is a node of the feed thing whose `part` is the id of
/// its message, so that a click means that row.
// skeleton (module): only the header line. The rows, their numbers, 'not connected' and an open row are to come.
pub fn scene(surface: &Surface, page: &Page) -> Scene {
    const HEAD: Style = Style::body(19.0, 680);
    const WIDE: f32 = 560.0;
    let head =
        if page.connected { format!("{} kept, {} newer", page.kept, page.newer) } else { "not connected".into() };
    let nodes = surface.things.iter().filter(|thing| thing.kind == FEED).map(|thing| Node {
        key: thing.id.clone(),
        thing: Some(thing.id.clone()),
        part: None,
        n: None,
        at: [0.0, 0.0],
        area: Rect::new(0.0, 0.0, WIDE, 54.0),
        traced: false,
        drag: false,
        enter: Enter::Fade,
        shapes: vec![Shape::text([16.0, 16.0], vec![head.clone()], HEAD, 1.35, "ink/60")],
    });
    Scene { bounds: Rect::new(0.0, 0.0, WIDE, 54.0), dots: false, nodes: nodes.collect(), space: None }
}

/// Refuses a batch that makes a chat, or points one at another feed, unless that feed may be shown. A chat that came from
/// a file stays, and is not connected. So a canvas that was started without feeds never comes to hold this module, and
/// a version that does not know it can still open the file.
// skeleton (module): the rule is here, its wording is the module's to choose.
pub fn admit(feeds: &Feeds, before: &Stage, after: &Stage) -> Result<(), String> {
    for surface in after.surfaces.iter().filter(|surface| surface.module == NAME) {
        if before.surface(&surface.id).is_some_and(|old| feed_of(old) == feed_of(surface)) {
            continue;
        }
        if !feeds.on() {
            return Err(format!("unknown module `{NAME}`"));
        }
        if let Some(feed) = feed_of(surface) {
            let known = feeds.names().join("`, `");
            feeds.granted(feed, Grant::Show).map_err(|_| format!("there is no feed `{feed}`; there is `{known}`"))?;
        }
    }
    Ok(())
}

/// What the assistant is told when the person points at a row: which row of which feed, and never what it says. `None`
/// if this is not a chat, so that the caller goes on as for any other thing.
// skeleton (module): says nothing yet.
pub fn pointing(_stage: &Stage, _feeds: &Feeds, _surface: &str, _id: &str, _part: Option<&str>) -> Option<String> {
    None
}

/// The section about chats in the assistant's instructions and in `/guide`, written like those of the other modules.
pub fn guide() -> String {
    let kinds: String = KINDS.iter().map(|kind| format!("- {}\n", kind.guide())).collect();
    format!("\n## {NAME}\n{}.\n{}\n{kinds}", Chat.purpose(), Chat.guide())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::feeds::tests::filled;
    use crate::stage::tests::stage;

    fn chat() -> Stage {
        let example = Chat.guide().split_once("Example: ").unwrap().1;
        stage(serde_json::from_str(example).unwrap())
    }

    #[test]
    fn the_example_in_the_guide_applies_and_paints() {
        let stage = chat();
        let surface = stage.current().unwrap();
        assert_eq!((surface.module.as_str(), feed_of(surface)), (NAME, Some("team")));
        let feeds = filled("team", &["Budget by Friday"]);
        assert!(paint(surface, &feeds).nodes.iter().any(|node| node.thing.as_deref() == Some("feed")));
    }

    #[test]
    fn a_chat_is_only_made_where_its_feed_was_started() {
        let (empty, made) = (Stage::default(), chat());
        assert!(admit(&Feeds::default(), &empty, &made).is_err());
        assert!(admit(&filled("other", &[]), &empty, &made).unwrap_err().contains("no feed `team`"));
        admit(&filled("team", &[]), &empty, &made).unwrap();
        // One that was there before stays, whatever was started.
        admit(&Feeds::default(), &made, &made).unwrap();
        let board = stage(json!([{"op": "open", "surface": "b", "module": "board", "title": "B"}]));
        admit(&Feeds::default(), &empty, &board).unwrap();
    }

    #[test]
    fn the_canvas_refuses_a_chat_until_its_feed_is_there_and_then_paints_its_page() {
        let hub = crate::hub::Hub::open(None).unwrap();
        let example: Vec<Value> = serde_json::from_str(Chat.guide().split_once("Example: ").unwrap().1).unwrap();
        assert!(hub.edit(&example).unwrap_err().contains("unknown module"));
        assert!(hub.stage().surfaces.is_empty());
        hub.feeds().add("team");
        hub.edit(&example).unwrap();
        assert!(hub.watch().0[0].contains("0 kept, 0 newer"));
    }
}
