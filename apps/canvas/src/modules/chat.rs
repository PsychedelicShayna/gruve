//! A chat: one still page of a feed, as rows that can be said by number or pointed at. An experiment.
//!
//! The surface holds one thing, the feed. Its messages are not things: they are in the store (`crate::feeds`), which is
//! neither saved nor part of the history, and a page of them is painted on top. So this module is no entry of
//! [`super::ALL`]: it is found by name, painted with the store in hand, and refused wherever no feed was started.

use std::hash::{Hash, Hasher};

use serde_json::Value;

use super::{Gesture, Module};
use crate::feeds::{Feeds, Grant, Page, ROWS, Row, RowKind, when};
use crate::scene::{Enter, Node, Rect, Scene, Shape};
use crate::schema::{Field, Kind, Type};
use crate::stage::{Stage, Surface};
use crate::text::{self, Style};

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
        "A chat shows one feed, a page of six rows at a time. Open one chat for a feed, and put nothing else on it. Its \
         rows are messages and not things: you do not see them and cannot change them, and the numbers 1 to 6 written \
         on it are rows of the page as the person sees it. While a surface of things is in view beside a chat, its rows \
         are written and said as \"row 1\" to \"row 6\": \"row N\" then means a row of the chat, and a bare number \
         means a thing on the other surface. Two chats alone keep bare numbers.\n\
         Example: [{\"op\":\"open\",\"surface\":\"team\",\"module\":\"chat\",\"title\":\"Team\"},\
         {\"kind\":\"feed\",\"id\":\"feed\",\"source\":\"team\"}]"
    }

    /// Exactly one feed, which names its source. The schema cannot say either.
    fn settle(&self, surface: &mut Surface) -> Result<(), String> {
        let mut feeds = surface.things.iter().filter(|thing| thing.kind == FEED);
        match (feeds.next(), feeds.next()) {
            (Some(feed), None) if !feed.text("source").trim().is_empty() => Ok(()),
            (Some(feed), None) => Err(format!("`{}` needs the name of a feed as its `source`", feed.id)),
            (None, _) => {
                Err(format!("a chat holds one `{FEED}`: put it in the same list as the `open` of `{}`", surface.id))
            }
            (Some(first), Some(_)) => Err(format!(
                "a chat holds one `{FEED}`, and `{}` has `{}`: open another chat for another feed",
                surface.id, first.id
            )),
        }
    }

    fn tidies(&self) -> bool {
        false
    }

    /// Without the store there is no page: this is what a chat looks like where no feed was started.
    fn paint(&self, surface: &Surface) -> Scene {
        scene(surface, &Page::default(), false)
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
pub fn paint(surface: &Surface, feeds: &Feeds, beside: bool) -> Scene {
    match feed_of(surface) {
        Some(feed) => scene(surface, &feeds.page(&surface.id, feed), beside),
        None => Chat.paint(surface),
    }
}

const HEAD: Style = Style::body(17.0, 600);
const NUMBER: Style = Style::body(32.0, 700);
/// The word over a row's number, where things beside the chat have numbers too.
const ROW: Style = Style::body(19.0, 700);
const SENDER: Style = Style::body(16.0, 640);
const TIME: Style = Style::body(14.0, 520);
const TEXT: Style = Style::body(17.0, 420);
const LEADING: f32 = 1.35;

const WIDE: f32 = 720.0;
const HEAD_HIGH: f32 = 44.0;
const ROW_PAD: f32 = 10.0;
/// The lines of a message that a row shows. What is longer ends in "…" and is read by opening the row.
const LINES: usize = 4;
/// A page is as high as a window lets it be, so a row is no higher than its four lines: who wrote it stands beside them.
const ROW_HIGH: f32 = 2.0 * ROW_PAD + LINES as f32 * TEXT.size * LEADING;
const ROW_GAP: f32 = 8.0;
const BODY_HIGH: f32 = ROWS as f32 * ROW_HIGH + (ROWS as f32 - 1.0) * ROW_GAP;
/// Where the words of a row begin: right of its number.
const LEFT: f32 = 58.0;
/// The room for the sender and the time, between the number and the message.
const WHO: f32 = 124.0;
const EDGE: f32 = 16.0;
/// The room for a message beside its sender, and for one below it in an open row.
const ROOM: f32 = WIDE - LEFT - WHO - 14.0 - EDGE;
const OPEN_ROOM: f32 = WIDE - LEFT - EDGE;
/// The line with the sender and the time in an open row.
const TOP_LINE: f32 = 26.0;
/// Every page has the same size, so that turning one never zooms or moves the picture.
const BOUNDS: Rect = Rect::new(0.0, 0.0, WIDE, HEAD_HIGH + BODY_HIGH);

/// One still page: the header line and up to six rows. Each row is a node of the feed thing whose `part` is the id of
/// its message, so that a click means that row. A row's number is written in the row, where it is always visible, and
/// it is the row's place on the page: the fading numbers of things are not used.
///
/// `beside` says that another surface is in view with it, whose things have numbers from 1 as well. Then every row has
/// the word "row" over its number, so that it is seen and said as "row 2" and a bare "2" stays a thing over there.
pub fn scene(surface: &Surface, page: &Page, beside: bool) -> Scene {
    let Some(feed) = surface.things.iter().find(|thing| thing.kind == FEED) else {
        return Scene { bounds: BOUNDS, dots: false, nodes: Vec::new(), space: None };
    };
    let mut nodes = vec![header(&feed.id, page)];
    if page.rows.is_empty() && page.connected {
        nodes[0].shapes.push(Shape::text(
            [LEFT, HEAD_HIGH + ROW_PAD],
            vec!["No messages yet.".into()],
            TEXT,
            LEADING,
            "ink/45",
        ));
    }
    nodes.extend(
        page.rows
            .iter()
            .filter(|row| (1..=ROWS as u32).contains(&row.n))
            .map(|row| paint_row(&feed.id, row, page.open, beside)),
    );
    Scene { bounds: BOUNDS, dots: false, nodes, space: None }
}

/// What is kept and since when on the left, how many are newer on the right. This line is the only thing on a page
/// that changes without being asked.
fn header(thing: &str, page: &Page) -> Node {
    let mut said = Vec::new();
    if !page.connected {
        said.push("not connected".to_owned());
    }
    if page.kept > 0 || page.connected {
        let since = page.since.as_deref().and_then(when).map(|since| format!("since {since}, "));
        said.push(format!("{}{} kept", since.unwrap_or_default(), page.kept));
    }
    let mut shapes = vec![Shape::text([4.0, 12.0], vec![said.join(", ")], HEAD, LEADING, "ink/60")];
    if page.newer > 0 {
        let newer = format!("{} newer", page.newer);
        let at = [WIDE - 4.0 - text::width(&newer, HEAD), 12.0];
        shapes.push(Shape::text(at, vec![newer], HEAD, LEADING, "ink"));
    }
    Node {
        key: thing.to_owned(),
        thing: Some(thing.to_owned()),
        part: None,
        n: None,
        at: [0.0, 0.0],
        area: Rect::new(0.0, 0.0, WIDE, HEAD_HIGH),
        traced: false,
        drag: false,
        enter: Enter::Fade,
        shapes,
    }
}

fn paint_row(thing: &str, row: &Row, open: bool, beside: bool) -> Node {
    // An open row stands alone and takes the whole page. A row among others is as high as any other, whatever it says,
    // so that a number is always at the same place.
    let (top, high) = match open {
        true => (HEAD_HIGH, BODY_HIGH),
        false => (HEAD_HIGH + (row.n - 1) as f32 * (ROW_HIGH + ROW_GAP), ROW_HIGH),
    };
    let message = row.kind == RowKind::Message;
    let strong = if message { "ink" } else { "ink/45" };
    let mut shapes = vec![Shape::Rect {
        rect: Rect::new(0.0, 0.0, WIDE, high),
        r: 14.0,
        fill: (row.kind != RowKind::Gap).then(|| "panel".into()),
        stroke: Some("ink/16".into()),
        width: 1.25,
        lift: false,
    }];
    let number = row.n.to_string();
    // The word and the number stand in the middle together, in the room the number has alone.
    let word = if beside { ROW.size * LEADING - 4.0 } else { 0.0 };
    let middle = if open { ROW_PAD } else { (high - word - NUMBER.size * LEADING) / 2.0 };
    if beside {
        let at = [(LEFT - text::width("row", ROW)) / 2.0, middle];
        shapes.push(Shape::text(at, vec!["row".to_owned()], ROW, LEADING, strong));
    }
    let at = [(LEFT - text::width(&number, NUMBER)) / 2.0, middle + word];
    shapes.push(Shape::text(at, vec![number], NUMBER, LEADING, strong));
    // Where the message begins, and how much room it has.
    let (mut at, mut room) = ([LEFT + WHO + 14.0, ROW_PAD], ROOM);
    if row.kind == RowKind::Gap {
        (at, room) = ([LEFT, ROW_PAD], OPEN_ROOM);
    } else {
        let time = row.at.as_deref().and_then(when).unwrap_or_default();
        let time_wide = text::width(&time, TIME);
        let sender_room = if open { OPEN_ROOM - time_wide - 16.0 } else { WHO };
        let sender = text::clip(&plain(&row.from, 200), SENDER, sender_room);
        shapes.push(Shape::text([LEFT, ROW_PAD + 1.0], vec![sender], SENDER, LEADING, strong));
        let time_at = if open { [LEFT + OPEN_ROOM - time_wide, ROW_PAD + 3.0] } else { [LEFT, ROW_PAD + 26.0] };
        if !time.is_empty() {
            shapes.push(Shape::text(time_at, vec![time], TIME, LEADING, "ink/55"));
        }
        if open {
            (at, room) = ([LEFT, ROW_PAD + TOP_LINE + 6.0], OPEN_ROOM);
        }
    }
    let most = if open { ((high - at[1] - ROW_PAD) / (TEXT.size * LEADING)) as usize } else { LINES };
    let (lines, ink) = match row.kind {
        RowKind::Message => (lines(&row.text, most, room, open), "ink/80"),
        RowKind::Gone => (vec!["This message was withdrawn.".to_owned()], "ink/45"),
        RowKind::Gap => {
            let gap = "The source stopped and came back here. Messages in between may be missing.";
            (text::wrap(gap, TEXT, room), "ink/45")
        }
    };
    shapes.push(Shape::text(at, lines, TEXT, LEADING, ink));
    Node {
        key: key(thing, row, open),
        thing: Some(thing.to_owned()),
        // A gap is no row to point at, and a source may call a message what the store calls a gap.
        part: (row.kind != RowKind::Gap).then(|| row.id.clone()),
        n: None,
        at: [0.0, top],
        area: Rect::new(0.0, 0.0, WIDE, high),
        traced: false,
        drag: false,
        enter: Enter::Fade,
        shapes,
    }
}

/// Names a row from one picture to the next: the same message at the same place. A message at another place, or another
/// message at this one, is another node, so that a turned page fades in and nothing glides across it. The id of a
/// message is its source's choice and may be long or the same as a gap's, so it is only counted in.
fn key(thing: &str, row: &Row, open: bool) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    row.id.hash(&mut hasher);
    format!("{thing}/{}{}/{:016x}", row.n, if open { "/open" } else { "" }, hasher.finish())
}

/// A message as it can be painted: no characters that move the cursor or turn the direction of the text around it, and
/// no more of it than a page can show. Whoever wrote it is not the person at the canvas.
pub fn plain(text: &str, most: usize) -> String {
    let hidden = |c: &char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}');
    let shown = text.chars().filter(|c| !hidden(c)).map(|c| if c == '\t' { ' ' } else { c });
    shown.filter(|c| *c == '\n' || !c.is_control()).take(most).collect()
}

/// The lines of a message, at most `most` of them. What does not fit ends in "…".
fn lines(message: &str, most: usize, room: f32, open: bool) -> Vec<String> {
    // More than this cannot be on the lines, however narrow its letters are, so the rest is never measured.
    let longest = most * 200;
    let shown = plain(message, longest + 1);
    let mut cut = shown.chars().count() > longest;
    let mut lines = text::wrap(shown.trim(), TEXT, room);
    if !open {
        // Four lines are few: an empty one would hide what is said.
        lines.retain(|line| !line.trim().is_empty());
    }
    cut |= lines.len() > most;
    lines.truncate(most);
    if let Some(last) = lines.last_mut().filter(|_| cut) {
        while !last.is_empty() && text::width(&format!("{last} …"), TEXT) > room {
            last.pop();
        }
        *last = format!("{} …", last.trim_end());
    }
    lines
}

/// Refuses a batch that makes a chat, or points one at another feed, unless that feed may be shown. A chat that came from
/// a file stays, and is not connected. So a canvas that was started without feeds never comes to hold this module, and
/// a version that does not know it can still open the file.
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
            feeds
                .granted(feed, Grant::Show)
                .map_err(|_| format!("there is no feed `{feed}`; this canvas was started with `{known}`"))?;
        }
    }
    Ok(())
}

/// What the assistant is told when the person points at a row: which row of which chat, by its number on the page as
/// it is now, and never what it says or who wrote it. `None` if this is not a chat, so that the caller goes on as for
/// any other thing.
pub fn pointing(stage: &Stage, feeds: &Feeds, surface: &str, _id: &str, part: Option<&str>) -> Option<String> {
    let chat = stage.surface(surface).filter(|chat| chat.module == NAME)?;
    let shown = feed_of(chat).filter(|feed| feeds.granted(feed, Grant::Show).is_ok());
    let Some(feed) = shown else {
        return Some(format!("The person points at the chat `{surface}`, which is not connected."));
    };
    let Some(part) = part else {
        return Some(format!("The person points at the chat `{surface}`, and at none of its rows."));
    };
    let meant = |row: &&Row| row.kind != RowKind::Gap && row.id == part;
    Some(match feeds.page(surface, feed).rows.iter().find(meant) {
        Some(row) => format!("The person points at row {} of the chat `{surface}`.", row.n),
        None => format!("The person pointed at a row of the chat `{surface}` that is no longer on its page."),
    })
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

    /// Everything written on a node, line by line.
    fn words(node: &Node) -> Vec<&str> {
        let lines = node.shapes.iter().filter_map(|shape| match shape {
            Shape::Text { lines, .. } => Some(lines.iter().map(String::as_str)),
            _ => None,
        });
        lines.flatten().collect()
    }

    /// The scene of a page with these rows, numbered from 1.
    fn painted(page: Page) -> Scene {
        let stage = chat();
        scene(stage.current().unwrap(), &Page { source: "team".into(), connected: true, ..page }, false)
    }

    fn row(n: u32, kind: RowKind, text: &str) -> Row {
        let at = Some(format!("2026-01-27T09:{n:02}:00+01:00"));
        Row { n, kind, id: format!("m{n}"), from: "Sam".into(), at, text: text.into() }
    }

    #[test]
    fn beside_things_with_numbers_every_row_says_that_it_is_a_row() {
        let stage = chat();
        let surface = stage.current().unwrap();
        let feeds = filled("team", &["Form", "Confirm"]);
        let (alone, beside) = (paint(surface, &feeds, false), paint(surface, &feeds, true));
        assert_eq!(words(&alone.nodes[1]), ["1", "Sam", "Tue 09:00", "Form"]);
        assert_eq!(words(&beside.nodes[1]), ["row", "1", "Sam", "Tue 09:00", "Form"]);
        assert_eq!(words(&beside.nodes[2])[..2], ["row", "2"]);
        // The word stands over the number, large, and both in the room that the number has alone.
        let left = |node: &Node| {
            let texts = node.shapes.iter().filter_map(|shape| match shape {
                Shape::Text { at, lines, size, .. } => Some((lines[0].clone(), *at, *size)),
                _ => None,
            });
            texts.take_while(|(line, ..)| line != "Sam").collect::<Vec<_>>()
        };
        let (word, number) = (left(&beside.nodes[1])[0].clone(), left(&beside.nodes[1])[1].clone());
        assert!(word.2 >= 18.0 && word.1[1] + word.2 <= number.1[1] + 4.0);
        assert!(number.1[1] + number.2 * LEADING <= beside.nodes[1].area.h);
        for (line, at, size) in [word, number] {
            let wide = text::width(&line, Style::body(size, 700));
            assert!(at[0] >= 0.0 && at[0] + wide <= LEFT, "{line}");
        }
        // Nothing else is different: the same rows at the same places, named the same, and the header as it was.
        assert_eq!(words(&beside.nodes[0]), words(&alone.nodes[0]));
        for (one, other) in alone.nodes.iter().zip(&beside.nodes) {
            assert_eq!((&one.key, one.at, one.area, &one.part), (&other.key, other.at, other.area, &other.part));
        }
        // An open row says it too, and the assistant is told what the word means.
        let rows = vec![row(2, RowKind::Message, "Form")];
        let open = Page { source: "team".into(), connected: true, open: true, rows, ..Page::default() };
        assert_eq!(words(&scene(surface, &open, true).nodes[1])[..2], ["row", "2"]);
        assert!(Chat.guide().contains("\"row N\" then means a row of the chat"));
    }

    #[test]
    fn the_example_in_the_guide_applies_and_paints() {
        let stage = chat();
        let surface = stage.current().unwrap();
        assert_eq!((surface.module.as_str(), feed_of(surface)), (NAME, Some("team")));
        let feeds = filled("team", &["Budget by Friday"]);
        assert!(paint(surface, &feeds, false).nodes.iter().any(|node| node.thing.as_deref() == Some("feed")));
    }

    #[test]
    fn a_page_is_a_header_and_six_rows_with_their_numbers_written_in_them() {
        let stage = chat();
        let surface = stage.current().unwrap();
        let feeds = filled("team", &["Form", "Confirm", "Budget", "Plan", "Draft", "Review", "Send", "Rest"]);
        let scene = paint(surface, &feeds, false);
        assert_eq!(words(&scene.nodes[0]), ["since Tue 09:00, 8 kept"]);
        let rows = &scene.nodes[1..];
        assert_eq!(rows.len(), ROWS);
        for (i, node) in rows.iter().enumerate() {
            let (number, minute) = ((i + 1).to_string(), format!("Tue 09:{:02}", i + 2));
            let text = ["Budget", "Plan", "Draft", "Review", "Send", "Rest"][i];
            assert_eq!(words(node), [number.as_str(), "Sam", minute.as_str(), text]);
            // A click means this message, and the number is not one of a thing: it is the row's place.
            assert_eq!(
                (node.thing.as_deref(), node.part.clone(), node.n),
                (Some("feed"), Some(format!("m{}", i + 3)), None)
            );
            assert!(!node.drag);
        }
        // They are below each other and as large as each other.
        assert!(rows.windows(2).all(|pair| pair[1].at[1] >= pair[0].at[1] + pair[0].area.h));
        assert!(rows.iter().all(|node| node.area == rows[0].area));
        assert!(rows[5].at[1] + rows[5].area.h <= scene.bounds.bottom() + 0.01);
        // The header says how many came since, and nothing else changes.
        feeds.take("team", crate::feeds::parse(r#"{"id":"m9","from":"Sam","text":"Later"}"#).unwrap());
        let later = paint(surface, &feeds, false);
        assert_eq!(words(&later.nodes[0]), ["since Tue 09:00, 9 kept", "1 newer"]);
        assert_eq!(later.nodes[1..], scene.nodes[1..]);
    }

    #[test]
    fn a_long_message_ends_after_four_lines_and_an_open_row_shows_all_of_it() {
        let long = "Confirm the budget with everyone who has to sign it before the end of the week. ".repeat(12);
        let closed = painted(Page { rows: vec![row(2, RowKind::Message, &long)], ..Page::default() });
        let lines = &words(&closed.nodes[1])[3..];
        assert_eq!(lines.len(), LINES);
        assert!(lines[3].ends_with('…') && lines.iter().all(|line| text::width(line, TEXT) <= ROOM));
        assert!(!lines[..3].iter().any(|line| line.contains('…')));
        // A short one is not marked, and neither is one of exactly four lines.
        let short =
            painted(Page { rows: vec![row(1, RowKind::Message, "one\ntwo\n\nthree\nfour")], ..Page::default() });
        assert_eq!(words(&short.nodes[1])[3..], ["one", "two", "three", "four"]);
        // Open, it keeps its number, is alone and is whole.
        let open = painted(Page { open: true, rows: vec![row(2, RowKind::Message, &long)], ..Page::default() });
        let shown = words(&open.nodes[1]);
        assert_eq!((open.nodes.len(), shown[0]), (2, "2"));
        assert_eq!(shown[3..].join(" "), long.trim());
        assert_eq!(open.nodes[1].area.h, BODY_HIGH);
        // Even open, a page has an end, and says that there was more.
        let endless =
            painted(Page { open: true, rows: vec![row(2, RowKind::Message, &long.repeat(40))], ..Page::default() });
        let shown = words(&endless.nodes[1]);
        assert!(shown.last().unwrap().ends_with('…'));
        assert!(TOP_LINE + 6.0 + shown[3..].len() as f32 * TEXT.size * LEADING <= BODY_HIGH - 2.0 * ROW_PAD);
        assert!(shown[3..].iter().all(|line| text::width(line, TEXT) <= OPEN_ROOM));
    }

    #[test]
    fn a_withdrawn_row_and_a_gap_say_what_they_are_and_keep_their_place() {
        let rows = vec![row(1, RowKind::Message, "Form"), row(2, RowKind::Gone, ""), row(3, RowKind::Gap, "")];
        let scene = painted(Page { rows, ..Page::default() });
        assert_eq!(words(&scene.nodes[2]), ["2", "Sam", "Tue 09:02", "This message was withdrawn."]);
        let gap = words(&scene.nodes[3]);
        assert_eq!(gap[0], "3");
        assert!(gap[1..].join(" ").contains("may be missing") && !gap.contains(&"Sam"));
        // A click on a gap points at no row, whatever its name is.
        assert!(scene.nodes[2].part.is_some() && scene.nodes[3].part.is_none());
        let step = scene.nodes[2].at[1] - scene.nodes[1].at[1];
        assert_eq!(scene.nodes[3].at[1] - scene.nodes[2].at[1], step);
    }

    #[test]
    fn where_no_feed_was_started_a_chat_says_that_it_is_not_connected() {
        let stage = chat();
        let surface = stage.current().unwrap();
        for scene in [
            Chat.paint(surface),
            paint(surface, &Feeds::default(), false),
            paint(surface, &filled("other", &["Form"]), false),
        ] {
            assert_eq!(scene.nodes.len(), 1);
            assert_eq!(words(&scene.nodes[0]), ["not connected"]);
            assert_eq!(scene.nodes[0].thing.as_deref(), Some("feed"));
        }
        // A feed whose program has ended keeps what it said, and says that no more comes.
        let page = Page { kept: 1, rows: vec![row(1, RowKind::Message, "Form")], ..Page::default() };
        let ended = scene(surface, &page, false);
        assert_eq!(words(&ended.nodes[0]), ["not connected, 1 kept"]);
        assert_eq!(ended.nodes.len(), 2);
        // One that runs and has said nothing yet is not a blank page.
        let quiet = paint(surface, &filled("team", &[]), false);
        assert_eq!(words(&quiet.nodes[0]), ["0 kept", "No messages yet."]);
    }

    #[test]
    fn turning_a_page_neither_zooms_nor_lets_a_row_glide() {
        let empty = painted(Page::default());
        let one = painted(Page { rows: vec![row(1, RowKind::Message, "Form")], ..Page::default() });
        let other = Row { id: "m7".into(), ..row(1, RowKind::Message, "Confirm") };
        let other = painted(Page { rows: vec![other], ..Page::default() });
        let open = painted(Page { open: true, rows: vec![row(1, RowKind::Message, "Form")], ..Page::default() });
        let off = Chat.paint(chat().current().unwrap());
        for scene in [&empty, &one, &other, &open, &off] {
            assert_eq!(scene.bounds, one.bounds);
        }
        // The header stays; another message at the same place is another node, and so is the same message elsewhere.
        assert_eq!(one.nodes[0].key, other.nodes[0].key);
        let moved = Row { n: 2, ..row(1, RowKind::Message, "Form") };
        let moved = painted(Page { rows: vec![moved], ..Page::default() });
        let mut same = row(1, RowKind::Message, "Confirm");
        same.id = "m1".into();
        let edited = painted(Page { rows: vec![same], ..Page::default() });
        assert_eq!(one.nodes[1].key, edited.nodes[1].key);
        let keys = [&one, &other, &open, &moved].map(|scene| scene.nodes[1].key.clone());
        assert!(keys.iter().enumerate().all(|(i, key)| !keys[..i].contains(key)), "{keys:?}");
    }

    #[test]
    fn what_a_stranger_wrote_cannot_break_the_page() {
        let hostile = Row {
            from: "Sam\u{202e}\n\tSam".repeat(40),
            text: format!("Form\u{202e}\u{7}\r\nConfirm\u{2066}\tBudget {}", "x".repeat(60_000)),
            id: "m".repeat(5000),
            ..row(1, RowKind::Message, "")
        };
        let gap = Row { id: hostile.id.clone(), n: 2, ..row(2, RowKind::Gap, "") };
        let scene = painted(Page { rows: vec![hostile, gap, row(9, RowKind::Message, "Rest")], ..Page::default() });
        // A row that no page has is not painted over the others.
        assert_eq!(scene.nodes.len(), 3);
        let shown = words(&scene.nodes[1]);
        assert!(
            shown.iter().all(|line| !line.chars().any(|c| c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c)))
        );
        assert!(shown[1].ends_with('…') && text::width(shown[1], SENDER) <= WHO);
        assert_eq!((shown[2], shown[3], shown[4]), ("Tue 09:01", "Form", "Confirm Budget"));
        assert_eq!(shown.len(), 3 + LINES);
        // Keys are short and differ even where a source repeats an id.
        assert!(scene.nodes.iter().all(|node| node.key.len() < 40));
        assert_ne!(scene.nodes[1].key, scene.nodes[2].key);
    }

    #[test]
    fn a_chat_holds_exactly_one_feed() {
        let open = json!({"op": "open", "surface": "team", "module": "chat", "title": "Team"});
        let feed = |id: &str, source: &str| json!({"kind": "feed", "id": id, "source": source});
        let apply = |edits: Value| Stage::default().apply(edits.as_array().unwrap()).map(|_| ()).unwrap_err();
        assert!(apply(json!([open])).contains("same list"));
        assert!(apply(json!([open, feed("a", "team"), feed("b", "other")])).contains("another chat"));
        assert!(apply(json!([open, feed("a", " ")])).contains("source"));
        let made = stage(json!([open, feed("a", "team")]));
        assert!(made.apply(&[json!({"op": "remove", "id": "a"})]).is_err());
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
        assert!(hub.watch().0[0].contains("0 kept"));
    }

    #[test]
    fn what_a_feed_says_is_in_the_picture_and_not_in_what_the_canvas_is_in_words() {
        let hub = crate::hub::Hub::open(None).unwrap();
        hub.feeds().add("team");
        hub.feeds()
            .take("team", crate::feeds::parse(r#"{"id":"m1","from":"Robin","text":"Quince for the budget"}"#).unwrap());
        let example: Vec<Value> = serde_json::from_str(Chat.guide().split_once("Example: ").unwrap().1).unwrap();
        hub.edit(&example).unwrap();
        let picture = hub.watch().0[0].to_string();
        assert!(picture.contains("Quince for the budget") && picture.contains("Robin"));
        let told =
            [hub.look(), hub.stage().current().unwrap().describe(), serde_json::to_string(&hub.stage()).unwrap()];
        for text in told {
            assert!(!text.contains("Quince") && !text.contains("Robin"), "{text}");
            assert!(text.contains("team"));
        }
    }

    #[test]
    fn a_saved_chat_opens_where_no_feed_was_started_and_is_not_connected() {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-chat-{}", std::process::id()));
        let path = folder.join("canvas.json");
        let example: Vec<Value> = serde_json::from_str(Chat.guide().split_once("Example: ").unwrap().1).unwrap();
        {
            let hub = crate::hub::Hub::open(Some(path.clone())).unwrap();
            hub.feeds().add("team");
            hub.feeds().take("team", crate::feeds::parse(r#"{"id":"m1","from":"Sam","text":"Quince"}"#).unwrap());
            hub.edit(&example).unwrap();
        }
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("\"chat\"") && !saved.contains("Quince"));
        let hub = crate::hub::Hub::open(Some(path.clone())).unwrap();
        assert_eq!(feed_of(hub.stage().current().unwrap()), Some("team"));
        let picture = hub.watch().0[0].to_string();
        assert!(picture.contains("not connected") && !picture.contains("Quince"));
        // It stays through other edits, and still no new one is made.
        hub.edit(&[json!({"op": "open", "surface": "b", "module": "board", "title": "B"})]).unwrap();
        let again =
            json!([{"op": "open", "surface": "c", "module": "chat"}, {"kind": "feed", "id": "f", "source": "team"}]);
        assert!(hub.edit(again.as_array().unwrap()).is_err());
        assert_eq!(hub.stage().surfaces.len(), 2);
        drop(hub);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn pointing_at_a_row_tells_its_number_and_never_its_words() {
        let feeds = filled("team", &["Form", "Confirm", "Budget", "Plan", "Draft", "Review", "Send", "Quince"]);
        let stage =
            chat().apply(&[json!({"op": "open", "surface": "b", "module": "board", "title": "B"})]).unwrap().stage;
        let page = feeds.page("team", "team");
        assert_eq!(page.rows[3].id, "m6");
        let told = pointing(&stage, &feeds, "team", "feed", Some("m6")).unwrap();
        assert_eq!(told, "The person points at row 4 of the chat `team`.");
        let last = pointing(&stage, &feeds, "team", "feed", Some("m8")).unwrap();
        assert!(last.contains("row 6") && !last.contains("Quince") && !last.contains("Sam"));
        // A message that is kept but not on the page is not a row, and neither is the header.
        let gone = pointing(&stage, &feeds, "team", "feed", Some("m1")).unwrap();
        assert!(gone.contains("no longer on its page") && !gone.contains("row 1"), "{gone}");
        assert!(pointing(&stage, &feeds, "team", "feed", None).unwrap().contains("none of its rows"));
        // Looking does not turn the page.
        assert_eq!(feeds.page("team", "team"), page);
        // Without its feed there are no rows to mean, and any other module answers for itself.
        let off = pointing(&stage, &Feeds::default(), "team", "feed", Some("m6")).unwrap();
        assert!(off.contains("not connected") && !off.contains("row"));
        assert_eq!(pointing(&stage, &feeds, "b", "feed", Some("m6")), None);
        assert_eq!(pointing(&stage, &feeds, "nowhere", "feed", Some("m6")), None);
    }

    #[test]
    fn the_section_of_the_guide_says_what_a_chat_is_and_what_its_numbers_are() {
        let guide = guide();
        assert!(guide.starts_with("\n## chat\n") && guide.contains("- feed: "));
        assert!(guide.contains("rows") && guide.contains("Example: "));
        assert!(!crate::modules::guide().contains("## chat"));
    }
}
