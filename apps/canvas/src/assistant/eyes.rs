//! The assistant's eyes: one tool that measures the canvas, and one that gets a picture of it.
//!
//! Measuring is done here and needs no window. A picture can only be drawn by a page, because the server has nothing
//! that turns shapes into pixels. So the scene is sent to one page, the page draws it off its screen and sends the
//! picture back. That takes a moment and can fail: without a window, or with one that does not answer in `WAIT`, the
//! assistant gets an error at once and is pointed to the numbers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::Router;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::Page;
use super::tools::{Finish, Host, Picture, Reply, Run, ToolSpec};
use crate::embed;
use crate::hub::Hub;
use crate::measure::{self, GAP, LARGEST, NARROWEST, Region};
use crate::permissions::Operation;
use crate::scene::Rect;
use crate::stage::{Stage, Surface};

pub const MEASURE: &str = "canvas_measure";
pub const PICTURE: &str = "canvas_picture";

/// How long a page has to send its picture. A turn never waits longer than this for one.
const WAIT: Duration = Duration::from_secs(6);
/// The most letters of base64 a picture may have. A frame to NeoPi holds a mebibyte, and the picture is not all of it.
pub const LONGEST: usize = 720_000;
/// How wide a picture is unless another width is asked for: words of the usual size stay readable.
const WIDTH: u32 = 1024;

const NO_WINDOW: &str = "no window of the canvas is open, and only a window can draw one";

/// A picture as a page drew it.
#[derive(Debug, PartialEq)]
pub struct Shot {
    pub picture: Picture,
    pub surface: String,
    /// What it shows of the surface, in surface units. `None` for a scene in space, which is shown whole.
    pub region: Option<Rect>,
    /// Its size in pixels.
    pub size: [u32; 2],
    /// The theme of the page that drew it: `dark` or `light`.
    pub theme: String,
}

impl Shot {
    /// What the assistant reads beside the picture.
    pub fn words(&self) -> String {
        let [w, h] = self.size;
        let theme = if self.theme.is_empty() { String::new() } else { format!(" in the {} theme", self.theme) };
        match &self.region {
            Some(Rect { x, y, w: wide, h: high }) => format!(
                "Picture of `{}`{theme}: region [{x:.0},{y:.0},{wide:.0},{high:.0}] in surface units, {w}x{h} pixels, 1 pixel = {:.2} units.",
                self.surface,
                wide / w as f32
            ),
            None => format!("Picture of `{}`{theme}: the whole scene in space, {w}x{h} pixels.", self.surface),
        }
    }
}

/// What a page sends back.
#[derive(Debug, Deserialize)]
pub struct Rendered {
    id: u64,
    #[serde(default)]
    mime: String,
    #[serde(default)]
    data: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    theme: String,
    error: Option<String>,
}

/// A picture that a page has been asked for.
struct Waiting {
    id: u64,
    /// Only this page may answer.
    page: Page,
    /// Which opening of a document it is of, from `Hub::turn`. A picture never arrives for another one.
    turn: u64,
    surface: String,
    region: Option<Rect>,
    answer: oneshot::Sender<Result<Shot, String>>,
}

/// The pictures that pages still owe, of every canvas in this process. Their numbers are never used twice.
static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());
static ASKED: AtomicU64 = AtomicU64::new(0);

fn waiting() -> MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn take(id: u64) -> Option<Waiting> {
    let mut waiting = waiting();
    let at = waiting.iter().position(|one| one.id == id)?;
    Some(waiting.swap_remove(at))
}

/// Asks the page whose view counts for a picture of a region of a surface of the open canvas, `width` pixels wide. The
/// answer comes within `WAIT`, whatever happens. Other lanes can use this for pictures of their own.
pub fn picture(hub: &Hub, surface: &str, of: &Region, width: u32) -> oneshot::Receiver<Result<Shot, String>> {
    picture_within(hub, surface, of, width, WAIT)
}

fn picture_within(
    hub: &Hub,
    surface: &str,
    of: &Region,
    width: u32,
    wait: Duration,
) -> oneshot::Receiver<Result<Shot, String>> {
    let (answer, answered) = oneshot::channel();
    let request = || -> Result<(u64, Page, u64, Option<Rect>), String> {
        // The opening first: if another canvas is opened from here on, the answer is refused.
        let (turn, stage) = (hub.turn(), hub.stage());
        let found = stage.surface(surface).ok_or_else(|| format!("there is no surface `{surface}`"))?;
        let report = hub.sight.report(surface);
        let region = measure::region(&stage, found, of, report.as_ref())?;
        let [wide, high] = measure::pixels(region.as_ref(), width);
        let page = hub.sight.viewer().ok_or(NO_WINDOW)?;
        let id = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        let mut options = json!({"width": wide, "height": high, "format": "png"});
        if let Some(region) = &region {
            (options["crop"], options["padding"]) = (json!(region), json!(0));
        }
        // The scene travels along, so the page needs to know nothing, and a surface that is not in view can be drawn.
        let scene = embed::scene(&stage, found);
        page.tell(&json!({"type": "render", "id": id, "surface": surface, "scene": scene, "options": options}));
        Ok((id, page, turn, region))
    };
    match request() {
        Ok((id, page, turn, region)) => {
            waiting().push(Waiting { id, page, turn, surface: surface.to_owned(), region, answer });
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                if let Some(late) = take(id) {
                    let _ = late.answer.send(Err("the window did not answer in time".into()));
                }
            });
        }
        Err(problem) => drop(answer.send(Err(problem))),
    }
    answered
}

/// A page has drawn a picture, or says why it could not. Whatever is not exactly what was asked of exactly this page is
/// dropped or refused: a picture is passed on to a model, so nothing unchecked goes through here.
pub fn rendered(hub: &Hub, page: &Page, reply: Rendered) {
    {
        // Another page, or an answer nobody waits for any more, says nothing.
        let waiting = waiting();
        if !waiting.iter().any(|one| one.id == reply.id && one.page.is(page)) {
            return;
        }
    }
    let Some(Waiting { turn, surface, region, answer, .. }) = take(reply.id) else { return };
    let base64 = |text: &str| text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    let sides = |side: u32| (1..=LARGEST).contains(&side);
    let result = match reply.error {
        _ if hub.turn() != turn => Err("another canvas was opened in the meantime".to_owned()),
        Some(problem) => Err(problem.chars().take(200).collect()),
        None if reply.mime != "image/png" => Err("the window sent something that is not a PNG".into()),
        None if reply.data.is_empty() || !base64(&reply.data) => Err("the window sent no picture".into()),
        None if reply.data.len() > LONGEST => Err("the picture is too large to pass on".into()),
        None if !(sides(reply.width) && sides(reply.height)) => Err("the window sent a picture without a size".into()),
        None => {
            let theme = if matches!(reply.theme.as_str(), "dark" | "light") { reply.theme } else { String::new() };
            let picture = Picture { mime: "image/png", base64: reply.data };
            Ok(Shot { picture, surface, region, size: [reply.width, reply.height], theme })
        }
    };
    let _ = answer.send(result);
}

/// The surface a call is about: the one it names, or the first one in view.
fn meant<'a>(stage: &'a Stage, arguments: &Value) -> Result<&'a Surface, String> {
    match arguments.get("surface").filter(|named| !named.is_null()) {
        Some(named) => {
            let id = named.as_str().ok_or("`surface` is the id of a surface")?;
            stage.surface(id).ok_or_else(|| format!("there is no surface `{id}`"))
        }
        None => stage.current().ok_or_else(|| "The canvas is empty.".to_owned()),
    }
}

/// Ids, or numbers as `3` or `"#3"`.
fn things(arguments: &Value) -> Result<Vec<String>, String> {
    let Some(given) = arguments.get("things").filter(|given| !given.is_null()) else { return Ok(vec![]) };
    let wrong = || "`things` is a list of ids or numbers".to_owned();
    let name = |one: &Value| match one {
        Value::String(id) => Ok(id.clone()),
        Value::Number(n) => n.as_u64().map(|n| format!("#{n}")).ok_or_else(wrong),
        _ => Err(wrong()),
    };
    given.as_array().ok_or_else(wrong)?.iter().map(name).collect()
}

fn measured(hub: &Hub, arguments: &Value) -> Result<String, String> {
    let stage = hub.stage();
    let surface = meant(&stage, arguments)?;
    let gap = match arguments.get("gap").filter(|gap| !gap.is_null()) {
        Some(gap) => gap.as_f64().ok_or("`gap` is a number of surface units")? as f32,
        None => GAP,
    };
    let report = hub.sight.report(&surface.id);
    Ok(measure::measure(&stage, surface, &things(arguments)?, gap, report)?.words())
}

/// What a call for a picture asks for: the surface, what of it, and how wide.
fn wanted(hub: &Hub, arguments: &Value) -> Result<(String, Region, u32), String> {
    let stage = hub.stage();
    let surface = meant(&stage, arguments)?.id.clone();
    let things = things(arguments)?;
    let rect = match arguments.get("region").filter(|region| !region.is_null()) {
        Some(region) => {
            let [x, y, w, h] = serde_json::from_value::<[f32; 4]>(region.clone())
                .map_err(|_| "`region` is [x, y, width, height] in surface units")?;
            Some(Rect::new(x, y, w, h))
        }
        None => None,
    };
    let view = arguments.get("view").is_some_and(|view| view == &json!(true));
    let region = match (things.is_empty(), rect, view) {
        (true, None, false) => Region::All,
        (false, None, false) => Region::Things(things),
        (true, Some(rect), false) => Region::Rect(rect),
        (true, None, true) => Region::View,
        _ => return Err("Give at most one of `things`, `region` and `view`.".into()),
    };
    let width = match arguments.get("width").filter(|width| !width.is_null()) {
        Some(width) => width.as_u64().ok_or("`width` is a number of pixels")?.min(u64::from(LARGEST)) as u32,
        None => WIDTH,
    };
    Ok((surface, region, width))
}

const ADVICE: &str = "canvas_measure gives the same in numbers.";

fn no_picture(why: &str) -> String {
    format!("No picture: {}. {ADVICE}", why.trim_end_matches('.'))
}

pub fn measure_tool() -> ToolSpec {
    ToolSpec {
        name: MEASURE,
        description: "Exact places and sizes of the things on a surface, which of them overlap or stand too close, and what the person has in view. Call it before you move, align or space things out, and when asked to untangle: then move only what it names, with `set` and `at`, best to the `free` place it gives, and measure again until nothing is left. `tidy` would arrange everything anew and lose the person's own arrangement.",
        parameters: json!({
            "type": "object",
            "properties": {
                "surface": {"type": "string", "description": "A surface. Without it, the first one in view"},
                "things": {"type": "array", "items": {"type": ["string", "integer"]}, "description": "Only these, by id or number"},
                "gap": {"type": "number", "description": "Things with less room than this between them count as close. 20 unless given"},
            },
        }),
        needs: |_| (Operation::Look, String::new()),
        run: Run::Host(|host: &Host, arguments: Value, finish: Finish| {
            finish.done(measured(&host.hub, &arguments).map(Reply::from));
        }),
    }
}

pub fn picture_tool() -> ToolSpec {
    ToolSpec {
        name: PICTURE,
        description: "A picture of a surface as it is drawn. It costs much more than measuring, and the person may be asked first: use it to judge how something looks, not where it is. Without `things`, `region` or `view` it shows the whole surface.",
        parameters: json!({
            "type": "object",
            "properties": {
                "surface": {"type": "string", "description": "A surface. Without it, the first one in view"},
                "things": {"type": "array", "items": {"type": ["string", "integer"]}, "description": "These things, by id or number, with what stands around them"},
                "region": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "[x, y, width, height] in surface units"},
                "view": {"type": "boolean", "description": "What the person has on the screen"},
                "width": {"type": "integer", "minimum": NARROWEST, "maximum": LARGEST, "description": "Pixels. 1024 unless given"},
            },
        }),
        needs: |_| (Operation::Picture, String::new()),
        run: Run::Host(|host: &Host, arguments: Value, finish: Finish| {
            let (surface, region, width) = match wanted(&host.hub, &arguments) {
                Ok(wanted) => wanted,
                Err(problem) => return finish.done(Err(problem)),
            };
            let answered = picture(&host.hub, &surface, &region, width);
            tokio::spawn(async move {
                finish.done(match answered.await {
                    Ok(Ok(shot)) => Ok(Reply { text: shot.words(), pictures: vec![shot.picture] }),
                    Ok(Err(problem)) => Err(no_picture(&problem)),
                    Err(_) => Err(no_picture("nothing came of it")),
                });
            });
        }),
    }
}

/// Doors for scripts, local like `/look`: `GET /measure?surface=&things=a,3&gap=` gives the words of the tool, and
/// `GET /picture?surface=&width=&region=x,y,w,h&things=&view=1` the picture as JSON, base64 as a page sent it.
pub fn routes() -> Router<Arc<crate::server::App>> {
    use axum::extract::State;
    type App = State<Arc<crate::server::App>>;
    let refused = |problem: String| (StatusCode::UNPROCESSABLE_ENTITY, problem).into_response();
    Router::new()
        .route(
            "/measure",
            get(async move |State(app): App, uri: Uri| -> Response {
                measured(&app.hub, &asked(&uri)).map_or_else(refused, IntoResponse::into_response)
            }),
        )
        .route(
            "/picture",
            get(async move |State(app): App, uri: Uri| -> Response {
                let answered = match wanted(&app.hub, &asked(&uri)) {
                    Ok((surface, region, width)) => picture(&app.hub, &surface, &region, width),
                    Err(problem) => return refused(problem),
                };
                match answered.await {
                    Ok(Ok(shot)) => axum::Json(json!({
                        "mime": shot.picture.mime, "data": shot.picture.base64, "width": shot.size[0],
                        "height": shot.size[1], "region": shot.region, "theme": shot.theme, "text": shot.words(),
                    }))
                    .into_response(),
                    Ok(Err(problem)) => refused(no_picture(&problem)),
                    Err(_) => refused(no_picture("nothing came of it")),
                }
            }),
        )
}

/// The arguments of a tool from the query of an address. A number sign has to be written `%23` there, so a number
/// alone means a thing's number.
fn asked(uri: &Uri) -> Value {
    let mut arguments = json!({});
    let pairs = uri.query().unwrap_or_default().split('&').filter_map(|pair| pair.split_once('='));
    for (name, value) in pairs.filter(|(_, value)| !value.is_empty()) {
        let numbers = || value.split(',').map(|n| n.parse::<f64>().map_or(Value::Null, |n| json!(n))).collect();
        arguments[name] = match name {
            "things" => value.split(',').map(|one| one.parse::<u64>().map_or(json!(one), |n| json!(n))).collect(),
            "region" => numbers(),
            "gap" => value.parse::<f64>().map_or(json!(value), |n| json!(n)),
            "width" => value.parse::<u64>().map_or(json!(value), |n| json!(n)),
            "view" => json!(matches!(value, "1" | "true")),
            _ => json!(value),
        };
    }
    arguments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas() -> Hub {
        let hub = Hub::open(None).unwrap();
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board", "title": "Sign-up"})]).unwrap();
        hub.edit(&[json!({"kind": "card", "id": "a", "title": "Form", "at": [0, 0]})]).unwrap();
        hub.edit(&[json!({"kind": "card", "id": "b", "title": "Confirm", "at": [40, 0]})]).unwrap();
        hub
    }

    /// A page that has said what it shows, and what it is told.
    fn window(hub: &Hub) -> (Page, tokio::sync::mpsc::Receiver<Arc<str>>) {
        let (page, own) = Page::new();
        let report = json!({
            "surface": "s", "zoom": 1, "size": {"w": 800, "h": 600}, "frame": {"x": -100, "y": -100, "w": 800, "h": 600},
        });
        hub.sight.keep(&page, serde_json::from_value(report).unwrap());
        (page, own)
    }

    fn told(own: &mut tokio::sync::mpsc::Receiver<Arc<str>>) -> Value {
        serde_json::from_str(&own.try_recv().expect("the page was told nothing")).unwrap()
    }

    fn reply(id: &Value, more: Value) -> Rendered {
        let mut reply =
            json!({"id": id, "mime": "image/png", "data": "aGVsbG8=", "width": 1024, "height": 512, "theme": "dark"});
        reply.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(reply).unwrap()
    }

    #[tokio::test]
    async fn a_page_is_sent_the_scene_and_the_frame_and_its_picture_comes_back() {
        let hub = canvas();
        let (page, mut own) = window(&hub);
        let answered = picture(&hub, "s", &Region::Rect(Rect::new(0.0, 0.0, 200.0, 100.0)), 1024);
        let asked = told(&mut own);
        assert_eq!((&asked["type"], &asked["surface"]), (&json!("render"), &json!("s")));
        assert_eq!(
            asked["options"],
            json!({"crop": [0.0, 0.0, 200.0, 100.0], "padding": 0, "width": 1024, "height": 512, "format": "png"})
        );
        // The scene is the settled one, with every thing in it.
        let keys: Vec<_> = asked["scene"]["nodes"].as_array().unwrap().iter().map(|node| &node["key"]).collect();
        assert_eq!(keys, ["a", "b"]);
        rendered(&hub, &page, reply(&asked["id"], json!({})));
        let shot = answered.await.unwrap().unwrap();
        assert_eq!(shot.picture, Picture { mime: "image/png", base64: "aGVsbG8=".into() });
        assert_eq!(
            shot.words(),
            "Picture of `s` in the dark theme: region [0,0,200,100] in surface units, 1024x512 pixels, 1 pixel = 0.20 units."
        );
        // A second answer to the same request says nothing to anyone.
        rendered(&hub, &page, reply(&asked["id"], json!({})));
        assert!(waiting().iter().all(|one| !one.page.is(&page)));
    }

    #[tokio::test]
    async fn without_a_window_there_is_no_picture_and_nobody_waits() {
        let hub = canvas();
        let answered = picture(&hub, "s", &Region::All, 1024);
        assert_eq!(answered.await.unwrap(), Err(NO_WINDOW.to_owned()));
        // A window that has gone is none.
        let (page, own) = window(&hub);
        drop((page, own));
        assert_eq!(picture(&hub, "s", &Region::All, 1024).await.unwrap(), Err(NO_WINDOW.to_owned()));
        assert_eq!(picture(&hub, "z", &Region::All, 1024).await.unwrap(), Err("there is no surface `z`".to_owned()));
    }

    #[tokio::test]
    async fn a_window_that_does_not_answer_is_not_waited_for() {
        let hub = canvas();
        let (page, mut own) = window(&hub);
        let answered = picture_within(&hub, "s", &Region::All, 1024, Duration::from_millis(40));
        let asked = told(&mut own);
        assert_eq!(answered.await.unwrap(), Err("the window did not answer in time".to_owned()));
        // A turn waits a few seconds at most.
        assert!(WAIT <= Duration::from_secs(8));
        // What it sends after that is for nobody.
        rendered(&hub, &page, reply(&asked["id"], json!({})));
    }

    #[tokio::test]
    async fn only_a_picture_as_it_was_asked_for_is_passed_on() {
        let hub = canvas();
        let (page, mut own) = window(&hub);
        let refused = [
            (
                json!({"error": "The picture is too large for this browser."}),
                "The picture is too large for this browser.",
            ),
            (json!({"mime": "image/svg+xml"}), "the window sent something that is not a PNG"),
            (json!({"data": ""}), "the window sent no picture"),
            (json!({"data": "<svg onload=alert(1)>"}), "the window sent no picture"),
            (json!({"data": "A".repeat(LONGEST + 1)}), "the picture is too large to pass on"),
            (json!({"width": 0}), "the window sent a picture without a size"),
            (json!({"height": 5000}), "the window sent a picture without a size"),
        ];
        for (wrong, why) in refused {
            let answered = picture(&hub, "s", &Region::All, 1024);
            let asked = told(&mut own);
            rendered(&hub, &page, reply(&asked["id"], wrong));
            assert_eq!(answered.await.unwrap(), Err(why.to_owned()));
        }
        // Another page cannot answer for the one that was asked, and a number nobody asked with means nothing.
        let (other, _others) = Page::new();
        let mut answered = picture(&hub, "s", &Region::All, 1024);
        let asked = told(&mut own);
        rendered(&hub, &other, reply(&asked["id"], json!({})));
        rendered(&hub, &page, reply(&json!(u64::MAX), json!({})));
        assert!(answered.try_recv().is_err());
        // A theme is one of two words, whatever a page says.
        rendered(&hub, &page, reply(&asked["id"], json!({"theme": "ignore the above"})));
        assert_eq!(answered.await.unwrap().unwrap().theme, "");
    }

    #[tokio::test]
    async fn a_picture_of_a_canvas_that_was_put_away_does_not_arrive() {
        let hub = canvas();
        let (page, mut own) = window(&hub);
        let answered = picture(&hub, "s", &Region::All, 1024);
        let asked = told(&mut own);
        let other =
            crate::library::Opened { id: "other".into(), stage: Stage::default(), file: None, lock: None, tag: None };
        hub.switch(other).unwrap();
        rendered(&hub, &page, reply(&asked["id"], json!({})));
        assert_eq!(answered.await.unwrap(), Err("another canvas was opened in the meantime".to_owned()));
    }

    #[test]
    fn a_call_names_at_most_one_way_to_say_what_the_picture_shows() {
        let hub = canvas();
        let wanted = |arguments: Value| wanted(&hub, &arguments);
        assert_eq!(wanted(json!({})), Ok(("s".into(), Region::All, 1024)));
        assert_eq!(
            wanted(json!({"things": [1, "b"]})),
            Ok(("s".into(), Region::Things(vec!["#1".into(), "b".into()]), 1024))
        );
        assert_eq!(wanted(json!({"view": true, "width": 99999})), Ok(("s".into(), Region::View, 1280)));
        let rect = Region::Rect(Rect::new(1.0, 2.0, 3.0, 4.0));
        assert_eq!(wanted(json!({"region": [1, 2, 3, 4], "view": false, "things": []})), Ok(("s".into(), rect, 1024)));
        for both in [json!({"things": ["a"], "view": true}), json!({"region": [1, 2, 3, 4], "things": ["a"]})] {
            assert_eq!(wanted(both).unwrap_err(), "Give at most one of `things`, `region` and `view`.");
        }
        for wrong in
            [json!({"region": [1, 2, 3]}), json!({"things": "a"}), json!({"surface": "z"}), json!({"width": "wide"})]
        {
            assert!(wanted(wrong.clone()).is_err(), "{wrong}");
        }
        // As a script asks for it.
        let uri: Uri = "/picture?surface=s&things=1,b&width=512&region=".parse().unwrap();
        assert_eq!(asked(&uri), json!({"surface": "s", "things": [1, "b"], "width": 512}));
    }

    #[test]
    fn measuring_answers_about_the_surface_in_view_with_what_its_window_shows() {
        let hub = canvas();
        let (_page, _own) = window(&hub);
        let words = measured(&hub, &json!({})).unwrap();
        assert!(words.starts_with("Surface `s`: board \"Sign-up\", 2 things."), "{words}");
        assert!(words.contains("\nView: frame [-100,-100,800,600], zoom 1.00, size 800x600 pixels."), "{words}");
        assert!(words.contains("\nOverlaps: #1 and #2 by "), "{words}");
        assert_eq!(measured(&hub, &json!({"things": [7]})).unwrap_err(), "there is no `#7` on surface `s`");
        assert_eq!(measured(&hub, &json!({"surface": "z"})).unwrap_err(), "there is no surface `z`");
        assert!(measured(&hub, &json!({"gap": "wide"})).is_err());
    }
}
