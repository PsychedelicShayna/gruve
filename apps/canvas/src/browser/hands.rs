//! Part hands: using the page. One window at a time holds a lease; while it does, it gets live pictures and its pointer
//! and keys go to the page.
//!
//! The lease is bound to the connection of the window that took it: only that window's input counts, and when the
//! window goes, the lease goes. Every way out ends in [`release`]: letting go, covering, a lost connection, a browser
//! that died. What was pressed is remembered here and not in the window, so that a key or a button is let go in the
//! page even when the window can no longer say so.
//!
//! Pictures are live while the lease is out: one is on its way to the window at a time, the browser gets its
//! acknowledgement only when the window has acknowledged, and of the pictures that arrive meanwhile only the newest is
//! kept. So a slow window sees fewer pictures and never old ones.
//!
//! What a window says here, as JSON:
//! - `{"type":"hands","page":NAME,"room":[w,h],"ask":A}` asks for the hands. `room` is the room the page gets in the
//!   window, and `ask` the window's own number for the request, which a refusal of it says back.
//! - `{"type":"release","lease":L}` lets go.
//! - `{"type":"ack","frame":F}` says that the live picture `F` has arrived.
//! - `{"type":"navigate","lease":L,"how":"back"|"reload"}`.
//! - `{"type":"input","lease":L,"document":D,"frame":F,"kind":KIND,…}`, aimed at the picture `F` of the document `D`:
//!   `move`, `down` and `up` with `"at":[x,y]` in the page's points, `"button":0|1|2`, `"count":N`, `"mods":M`;
//!   `wheel` with `"at"` and `"by":[dx,dy]`; `key` with `"down":bool`, `"key"`, `"code"`, `"vk"`, `"text"`, `"repeat"`;
//!   `text` with `"text"`, for words that arrive whole and not key by key, as dictation does.
//!   `mods` is a sum of 1 Alt, 2 Control, 4 Meta, 8 Shift.
//!
//! What only the holder hears: `{"type":"lease","page":NAME,"lease":L,"size":[w,h]}` when it has the hands, and
//! `{"type":"lease","page":NAME,"lease":null,"ended":L,"why":TEXT}` when the lease `L` is over.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;

use super::cdp::{Event, Tab};
use super::{Act, Browser, DENSITY, Frame, Out, Refusal, SIZE, Viewer, Who, keep, unbase64};

/// The least and the most a page is high while it is used, in its own points.
const HIGH: [f32; 2] = [240.0, 1920.0];
/// How long the page gets to take one piece of input. A page that is busy does not hold up the way out for longer.
const INPUT: Duration = Duration::from_secs(3);
/// How many times five milliseconds a picture waits for its tab's watcher to say which document it is of.
const CAUGHT_UP: usize = 20;
/// After this long a picture that the window did not acknowledge counts as lost, and the next one may go.
const STALL: Duration = Duration::from_secs(2);
/// How good a live picture is, of 100.
const QUALITY: u32 = 72;
/// The most one turn of the wheel moves a page, in its points.
const WHEEL: f64 = 4000.0;
/// The most a browser is believed to draw around a page, in points.
const AROUND: u64 = 400;
/// The most text that arrives in one piece, in bytes.
const TEXT: usize = 4000;
/// The most keys that are remembered as held.
const KEYS: usize = 32;

/// The right of one window to use one page. Its number is told to that window only, and input has to name it.
#[derive(Clone, Debug, PartialEq)]
pub struct Lease {
    pub id: u64,
    pub page: String,
    /// The window it is bound to, by [`Viewer::id`]. It ends with that window's connection.
    pub viewer: u64,
}

/// Where a page can be sent by a word or a key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Travel {
    Back,
    Reload,
}

/// What the part remembers: who has the hands, and the stream to them.
#[derive(Default)]
pub struct Hands {
    state: Mutex<State>,
    /// One lease at a time does something to a tab: the next one waits until the last has left its page as it found
    /// it, so that what ends one stream never ends the next.
    turn: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct State {
    last: u64,
    held: Option<Held>,
}

/// The lease that is out. Dropping this ends both of its tasks: the one that carries the input lets everything go.
struct Held {
    lease: Lease,
    /// `None` while the page is still being opened for the hands.
    live: Option<Live>,
    /// The tab that was put in front for this lease, from before its stream starts: a reveal of another page that
    /// takes its still meanwhile brings this one back.
    front: Option<Tab>,
}

struct Live {
    tab: Tab,
    /// The page's size in its points while it is used.
    size: [u32; 2],
    /// Input, in the order it came.
    input: mpsc::UnboundedSender<Input>,
    /// The window's acknowledgements of pictures.
    acks: mpsc::UnboundedSender<u64>,
    /// The first and the latest picture this window was sent. Input has to be aimed at one of them.
    sent: Option<(u64, u64)>,
}

impl Hands {
    /// The lease that is out, if any.
    pub fn out(&self) -> Option<Lease> {
        self.state().held.as_ref().map(|held| held.lease.clone())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The tab that is being used, if a lease is out and streams or is about to.
    pub(crate) fn front(&self) -> Option<Tab> {
        self.state().held.as_ref().and_then(|held| held.front.clone())
    }

    fn holds(&self, lease: u64) -> bool {
        self.state().held.as_ref().is_some_and(|held| held.lease.id == lease)
    }

    /// Notes `tab` as the one in front for `lease`. `false` if that lease is not out any more.
    fn fronts(&self, lease: u64, tab: &Tab) -> bool {
        let mut state = self.state();
        let held = state.held.as_mut().filter(|held| held.lease.id == lease);
        held.map(|held| held.front = Some(tab.clone())).is_some()
    }
}

/// The lease `lease` if it is out and `viewer`'s, and what it streams with if it does already.
fn held<'a>(state: &'a State, viewer: &Viewer, lease: Option<u64>) -> Result<(&'a Lease, Option<&'a Live>), Refusal> {
    let held = state.held.as_ref().filter(|held| held.lease.viewer == viewer.id() && Some(held.lease.id) == lease);
    held.map(|held| (&held.lease, held.live.as_ref())).ok_or(Refusal::NoLease)
}

/// What the act of taking the hands does, after it was allowed: reveals the page, gives `viewer` the lease and starts
/// the live pictures. `room` is the size of the window in its own points, which the page is laid out for.
pub async fn take(
    browser: &Browser,
    viewer: &Viewer,
    page: &str,
    room: [f32; 2],
    since: Option<u64>,
) -> Result<Lease, Refusal> {
    // Before anything of another lease is touched: a request that a cover has overtaken changes nothing at all.
    let generation = browser.see(page, |p| p.cover.generation)?;
    if since.is_some_and(|since| since != generation) {
        return Err(Refusal::Covered);
    }
    let lease = loop {
        let mut state = browser.hands.state();
        match state.held.as_ref().map(|held| held.lease.clone()) {
            Some(other) if other.viewer != viewer.id() => return Err(Refusal::NoLease),
            // It has them already, or is about to.
            Some(same) if same.page == page => return Ok(same),
            Some(elsewhere) => {
                drop(state);
                end(browser, None, Some(elsewhere.id), None);
            }
            None => {
                state.last += 1;
                let lease = Lease { id: state.last, page: page.to_owned(), viewer: viewer.id() };
                state.held = Some(Held { lease: lease.clone(), live: None, front: None });
                break lease;
            }
        }
    };
    match open(browser, viewer, &lease, room, since).await {
        Ok(()) => Ok(lease),
        Err(refusal) => {
            end(browser, None, Some(lease.id), None);
            Err(refusal)
        }
    }
}

/// How large the page is laid out for a room: as wide as always, and as high as the room's shape asks.
fn laid([wide, high]: [f32; 2]) -> [u32; 2] {
    if !(wide.is_finite() && high.is_finite() && wide >= 1.0 && high >= 1.0) {
        return SIZE;
    }
    [SIZE[0], (SIZE[0] as f32 * high / wide).round().clamp(HIGH[0], HIGH[1]) as u32]
}

fn metrics([wide, high]: [u32; 2]) -> Value {
    json!({"width": wide, "height": high, "deviceScaleFactor": DENSITY, "mobile": false})
}

/// Opens the page for a lease that is reserved. If the lease is taken away meanwhile, nothing of it stays.
async fn open(
    browser: &Browser,
    viewer: &Viewer,
    lease: &Lease,
    room: [f32; 2],
    since: Option<u64>,
) -> Result<(), Refusal> {
    let page = lease.page.as_str();
    let generation = browser.uncover(Who::Viewer(viewer), page, since)?;
    let gone = || match browser.see(page, |p| p.cover.covered) {
        Ok(true) => Refusal::Covered,
        _ => Refusal::NoLease,
    };
    let tab = browser.tab(page).await?;
    let begun = begin(browser, viewer, lease, room, generation, &tab, gone).await;
    if let Err(Refusal::Browser(why)) = &begun {
        // A tab that does not answer is not asked again: the next time a new one is opened. Only this tab is given
        // up, and only if it is the page's still.
        browser.retire(page, &tab, why);
    }
    begun
}

/// Starts the stream and the input of a lease in the page's tab.
async fn begin(
    browser: &Browser,
    viewer: &Viewer,
    lease: &Lease,
    room: [f32; 2],
    generation: u64,
    tab: &Tab,
    gone: impl Fn() -> Refusal,
) -> Result<(), Refusal> {
    let (page, tab) = (lease.page.as_str(), tab.clone());
    // Waits for the lease before this one to have let go in the page and stopped its stream.
    let turn = browser.hands.turn.clone().lock_owned().await;
    // The pages are tabs of one window, and a tab behind another draws no pictures. Noted before it is asked for, so
    // that whoever puts another tab in front from now on puts this one back.
    if !browser.hands.fronts(lease.id, &tab) {
        return Err(gone());
    }
    tab.call("Page.bringToFront", json!({})).await?;
    let size = laid(room);
    let window = fitted(&tab, size).await;
    tab.call("Emulation.setDeviceMetricsOverride", metrics(size)).await?;
    // Listening before the stream starts, so that its first picture is not missed.
    let events = tab.session().events();
    let most = [f64::from(size[0]) * DENSITY, f64::from(size[1]) * DENSITY];
    let stream =
        json!({"format": "jpeg", "quality": QUALITY, "maxWidth": most[0], "maxHeight": most[1], "everyNthFrame": 1});
    tab.call("Page.startScreencast", stream).await?;
    let (input, queue) = mpsc::unbounded_channel();
    let (acks, acked) = mpsc::unbounded_channel();
    // `None` if the lease is over, `Some(false)` if the tab was given up while the stream started: whoever gave it up
    // found no hands in it to take away, so they are not put there now.
    let ours = {
        let mut state = browser.hands.state();
        state.held.as_mut().filter(|held| held.lease.id == lease.id).map(|held| {
            // Under the same lock as the way out, so that the page never says "hands" for a lease that is over.
            let kept = browser.change(page, |p| {
                if p.has(&tab) {
                    p.hands = Some(viewer.id());
                }
                p.has(&tab)
            });
            if kept == Ok(true) {
                held.live = Some(Live { tab: tab.clone(), size, input, acks, sent: None });
            }
            kept == Ok(true)
        })
    };
    if ours != Some(true) {
        settle(browser, &tab, page, window).await;
        return Err(if ours.is_none() { gone() } else { Refusal::Browser("it stopped working".into()) });
    }
    viewer.tell(&json!({"type": "lease", "page": page, "lease": lease.id, "size": size}));
    tokio::spawn(carry(browser.handle(), tab.clone(), lease.clone(), queue, window, turn));
    tokio::spawn(stream_to(browser.handle(), tab, lease.clone(), viewer.clone(), generation, size, events, acked));
    Ok(())
}

/// Makes the browser's own window fit a page of this size, and returns how to undo that. The stream shows what the
/// window has room for, whatever the page is laid out as, so a window of another height would cut the pictures or
/// pad them from the first navigation on. The window is higher than its page by what the browser draws around it,
/// which is found by asking how much room the page has when nothing is laid over it. `None` if the browser does not
/// say: then the pictures say their own size, and a point still means the right point.
async fn fitted(tab: &Tab, size: [u32; 2]) -> Option<Value> {
    let window = tab.call("Browser.getWindowForTarget", json!({})).await.ok()?;
    let id = window["windowId"].as_u64()?;
    let outer = [window["bounds"]["width"].as_u64()?, window["bounds"]["height"].as_u64()?];
    tab.call("Emulation.clearDeviceMetricsOverride", json!({})).await.ok()?;
    let inner = tab.call("Page.getLayoutMetrics", json!({})).await.ok()?;
    // Only the height: the page is as wide in hands as always, and what is missing at its side is its own scrollbar.
    let around = outer[1].saturating_sub(inner["cssLayoutViewport"]["clientHeight"].as_u64()?).min(AROUND);
    let bounds = json!({"width": outer[0], "height": u64::from(size[1]) + around});
    tab.call("Browser.setWindowBounds", json!({"windowId": id, "bounds": bounds})).await.ok()?;
    Some(json!({"windowId": id, "bounds": {"width": outer[0], "height": outer[1]}}))
}

/// What the act of navigating does, after it was allowed. The lease has to be the one that is out, and `viewer`'s.
pub async fn travel(browser: &Browser, viewer: &Viewer, lease: u64, how: Travel) -> Result<(), Refusal> {
    let (page, tab) = {
        let state = browser.hands.state();
        let (lease, live) = held(&state, viewer, Some(lease))?;
        (lease.page.clone(), live.ok_or(Refusal::NoLease)?.tab.clone())
    };
    match how {
        Travel::Reload => {
            tab.call("Page.reload", json!({})).await?;
        }
        Travel::Back => {
            let history = tab.call("Page.getNavigationHistory", json!({})).await?;
            let before = history["currentIndex"].as_u64().and_then(|current| current.checked_sub(1));
            // The first page has nothing before it.
            let Some(entry) = before.and_then(|i| history["entries"].get(i as usize)) else { return Ok(()) };
            let (site, url) = (browser.see(&page, |p| p.site.clone())?, entry["url"].as_str().unwrap_or_default());
            if !keep::listed(&site, url) {
                // The empty page every tab starts with is nowhere to go back to, and anything else is not allowed.
                return keep::origin(url).map_or(Ok(()), |origin| Err(Refusal::Unlisted(origin)));
            }
            tab.call("Page.navigateToHistoryEntry", json!({"entryId": entry["id"]})).await?;
        }
    }
    Ok(())
}

/// Takes the hands away from one page, or from all: every key and button is released in the page, the stream stops,
/// a still is taken unless the page is covered, and the window hears that the lease is over. Covering calls this, and it
/// does nothing when no lease is out.
pub fn release(browser: &Browser, page: Option<&str>) {
    end(browser, page, None, None);
}

/// Every way out. `page` and `lease` narrow down what is ended, and `why` is told to the window if it is worth saying.
fn end(browser: &Browser, page: Option<&str>, lease: Option<u64>, why: Option<&str>) {
    let over = {
        let mut state = browser.hands.state();
        let meant = |held: &&Held| {
            page.is_none_or(|page| page == held.lease.page) && lease.is_none_or(|id| id == held.lease.id)
        };
        if state.held.as_ref().filter(meant).is_none() {
            return;
        }
        let over = state.held.take();
        if let Some(over) = &over {
            let _ = browser.change(&over.lease.page, |p| p.hands = None);
        }
        over
    };
    let Some(over) = over else { return };
    if let Some(viewer) = browser.viewer(over.lease.viewer) {
        // `ended` says which lease is over: a window that let go of one and asked again must not take this for the
        // end of what it asked for since.
        let (page, ended) = (&over.lease.page, over.lease.id);
        viewer.tell(&json!({"type": "lease", "page": page, "lease": null, "ended": ended, "why": why}));
    }
    // Dropping what was held closes the queues: the task that carries input lets everything go and takes the still.
}

/// Takes the hands away if they are in this very tab. A lease that still waits for its page is left alone: it may
/// wait for the tab that comes after this one.
pub(crate) fn release_tab(browser: &Browser, tab: &Tab) {
    let lease = {
        let state = browser.hands.state();
        let in_tab = |held: &&Held| held.live.as_ref().is_some_and(|live| live.tab.id() == tab.id());
        state.held.as_ref().filter(in_tab).map(|held| held.lease.id)
    };
    if let Some(lease) = lease {
        end(browser, None, Some(lease), None);
    }
}

/// A window has gone. If it had the hands, they are released as above.
pub fn left(browser: &Browser, viewer: &Viewer) {
    if let Some(lease) = browser.hands.out().filter(|lease| lease.viewer == viewer.id()) {
        end(browser, None, Some(lease.id), None);
    }
}

/// Everything a window says on its socket that is not `reveal` or `cover`: `hands`, `release`, `input`, `ack` and
/// `navigate`. It does not wait: the door reads the next message only after this returned, and that may be `cover`.
pub fn heard(browser: &Browser, viewer: &Viewer, message: &Value) -> Result<(), Refusal> {
    let lease = message["lease"].as_u64();
    // `ask` is the window's own number for a request for the hands, said back so that it knows which one was refused.
    let ask = message["ask"].as_u64();
    let refused = move |viewer: &Viewer, what: &str, page: &str, refusal: Refusal| {
        let why = refusal.to_string();
        viewer.tell(&json!({"type": "refused", "what": what, "page": page, "why": why, "ask": ask}));
    };
    match message["type"].as_str() {
        Some("hands") => {
            let page = message["page"].as_str().unwrap_or_default().to_owned();
            let room = [0, 1].map(|i| message["room"][i].as_f64().unwrap_or(0.0) as f32);
            // What can be refused at once is, so that the door says it with the message it answers.
            browser.may(Act::Hands, Who::Viewer(viewer))?;
            browser.see(&page, |_| ())?;
            if browser.hands.out().is_some_and(|out| out.viewer != viewer.id()) {
                return Err(Refusal::NoLease);
            }
            // Noted here, in the order of the socket: a cover that is heard after this is not undone by it.
            let since = browser.see(&page, |p| p.cover.generation).ok();
            let (browser, viewer) = (browser.handle(), viewer.clone());
            // Opening a page can take as long as starting a browser.
            tokio::spawn(async move {
                if let Err(refusal) = browser.hands(Who::Viewer(&viewer), &page, room, since).await {
                    refused(&viewer, "hands", &page, refusal);
                }
            });
            Ok(())
        }
        Some("navigate") => {
            let how = match message["how"].as_str() {
                Some("back") => Travel::Back,
                Some("reload") => Travel::Reload,
                _ => return Ok(()),
            };
            browser.may(Act::Navigate, Who::Viewer(viewer))?;
            let page = held(&browser.hands.state(), viewer, lease)?.0.page.clone();
            let (browser, viewer, lease) = (browser.handle(), viewer.clone(), lease.unwrap_or_default());
            tokio::spawn(async move {
                if let Err(refusal) = browser.navigate(Who::Viewer(&viewer), lease, how).await {
                    refused(&viewer, "navigate", &page, refusal);
                }
            });
            Ok(())
        }
        Some("release") => {
            // Letting go of what is gone already is no mistake.
            if held(&browser.hands.state(), viewer, lease).is_ok() {
                end(browser, None, lease, None);
            }
            Ok(())
        }
        Some("ack") => {
            let state = browser.hands.state();
            let live = state.held.as_ref().filter(|held| held.lease.viewer == viewer.id());
            if let (Some(live), Some(frame)) = (live.and_then(|held| held.live.as_ref()), message["frame"].as_u64()) {
                let _ = live.acks.send(frame);
            }
            Ok(())
        }
        Some("input") => match input(browser, viewer, message) {
            // A click or a key that went nowhere is said. What follows the pointer is dropped without a word.
            Err(refusal) if pressed(message) => Err(refusal),
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

/// Whether this input begins something: a button or a key going down.
fn pressed(message: &Value) -> bool {
    match message["kind"].as_str() {
        Some("down") => true,
        Some("key") => message["down"] == true && message["repeat"] != true,
        Some("text") => true,
        _ => false,
    }
}

/// One piece of input from a window. It counts only with the lease that is out, and only if it was aimed at a picture
/// this window was sent of the document the page shows now. Letting go counts whatever it was aimed at.
fn input(browser: &Browser, viewer: &Viewer, message: &Value) -> Result<(), Refusal> {
    let state = browser.hands.state();
    let (lease, live) = held(&state, viewer, message["lease"].as_u64())?;
    let live = live.ok_or(Refusal::NoLease)?;
    let Some(input) = Input::read(message, live.size) else { return Ok(()) };
    if !input.lets_go() {
        let document = browser.see(&lease.page, |p| p.document)?;
        let aimed = message["frame"].as_u64();
        let seen = live.sent.zip(aimed).is_some_and(|((first, latest), aimed)| first <= aimed && aimed <= latest);
        if message["document"].as_u64() != Some(document) || !seen {
            return Err(Refusal::Stale);
        }
    }
    live.input.send(input).map_err(|_| Refusal::NoLease)
}

/// What a person did, as the page is to hear it. `Text` is words that arrive whole, where the page's focus is.
#[derive(Clone, Debug, PartialEq)]
enum Input {
    Move { at: [f64; 2], mods: u64 },
    Button { down: bool, at: [f64; 2], button: u64, count: u64, mods: u64 },
    Wheel { at: [f64; 2], by: [f64; 2], mods: u64 },
    Key { down: bool, key: String, code: String, vk: u64, text: Option<String>, repeat: bool, mods: u64 },
    Text(String),
}

/// A button as the browser names it and as it counts among the buttons that are down.
fn button(number: u64) -> (&'static str, u64) {
    match number {
        1 => ("middle", 4),
        2 => ("right", 2),
        _ => ("left", 1),
    }
}

impl Input {
    /// Reads what a window sent. A point is kept inside the page, and anything that makes no sense is `None`.
    fn read(message: &Value, size: [u32; 2]) -> Option<Self> {
        let pair = |value: &Value| {
            Some([value[0].as_f64()?, value[1].as_f64()?]).filter(|[x, y]| x.is_finite() && y.is_finite())
        };
        let at =
            || pair(&message["at"]).map(|[x, y]| [x.clamp(0.0, f64::from(size[0])), y.clamp(0.0, f64::from(size[1]))]);
        let short = |value: &Value, most: usize| value.as_str().filter(|text| text.len() <= most).map(str::to_owned);
        let mods = message["mods"].as_u64().unwrap_or(0) & 15;
        Some(match message["kind"].as_str()? {
            "move" => Input::Move { at: at()?, mods },
            kind @ ("down" | "up") => Input::Button {
                down: kind == "down",
                at: at()?,
                // The middle button opens a link in a tab of its own, and so does a click with Control, Meta or Shift
                // held: a tab that nothing keeps on its way. So the middle button is not passed on, and a press of the
                // others goes without these keys.
                button: message["button"].as_u64().filter(|button| matches!(button, 0 | 2))?,
                count: message["count"].as_u64().unwrap_or(1).clamp(1, 3),
                mods: mods & 1,
            },
            "wheel" => Input::Wheel { at: at()?, by: pair(&message["by"])?.map(|by| by.clamp(-WHEEL, WHEEL)), mods },
            "key" => Input::Key {
                down: message["down"].as_bool()?,
                key: short(&message["key"], 32)?,
                code: short(&message["code"], 32)?,
                vk: message["vk"].as_u64().unwrap_or(0).min(255),
                text: short(&message["text"], 8).filter(|text| !text.is_empty()),
                repeat: message["repeat"] == true,
                mods,
            },
            "text" => Input::Text(short(&message["text"], TEXT).filter(|text| !text.is_empty())?),
            _ => return None,
        })
    }

    /// Whether it only ends something: such input is never too old.
    fn lets_go(&self) -> bool {
        matches!(self, Input::Button { down: false, .. } | Input::Key { down: false, .. })
    }
}

/// What is down in the page right now, so that all of it can be let go.
#[derive(Default)]
struct Down {
    buttons: u64,
    at: [f64; 2],
    keys: Vec<(String, String, u64)>,
}

impl Down {
    /// Remembers what this input changes, and words it for the browser.
    fn hear(&mut self, input: &Input) -> (&'static str, Value) {
        match input {
            Input::Move { at, mods } => {
                self.at = *at;
                let held = [0, 2, 1].into_iter().map(button).find(|(_, bit)| self.buttons & bit != 0);
                let held = held.map_or("none", |(name, _)| name);
                let event = json!({"type": "mouseMoved", "x": at[0], "y": at[1], "button": held, "buttons": self.buttons, "modifiers": mods});
                ("Input.dispatchMouseEvent", event)
            }
            Input::Button { down, at, button: number, count, mods } => {
                let (name, bit) = button(*number);
                self.at = *at;
                self.buttons = if *down { self.buttons | bit } else { self.buttons & !bit };
                let kind = if *down { "mousePressed" } else { "mouseReleased" };
                let event = json!({
                    "type": kind, "x": at[0], "y": at[1], "button": name, "buttons": self.buttons, "clickCount": count,
                    "modifiers": mods,
                });
                ("Input.dispatchMouseEvent", event)
            }
            Input::Wheel { at, by, mods } => {
                let event = json!({
                    "type": "mouseWheel", "x": at[0], "y": at[1], "deltaX": by[0], "deltaY": by[1], "button": "none",
                    "buttons": self.buttons, "modifiers": mods,
                });
                ("Input.dispatchMouseEvent", event)
            }
            Input::Key { down, key, code, vk, text, repeat, mods } => {
                self.keys.retain(|(_, held, _)| held != code);
                if *down && self.keys.len() < KEYS {
                    self.keys.push((key.clone(), code.clone(), *vk));
                }
                let kind = match (down, text) {
                    (true, Some(_)) => "keyDown",
                    (true, None) => "rawKeyDown",
                    (false, _) => "keyUp",
                };
                let mut event = json!({
                    "type": kind, "key": key, "code": code, "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk,
                    "autoRepeat": repeat, "modifiers": mods,
                });
                if let (true, Some(text)) = (down, text) {
                    event["text"] = json!(text);
                }
                ("Input.dispatchKeyEvent", event)
            }
            Input::Text(text) => ("Input.insertText", json!({"text": text})),
        }
    }

    /// The input that lets go of everything that is still down.
    fn let_go(&self) -> Vec<Input> {
        let keys = self.keys.iter().map(|(key, code, vk)| Input::Key {
            down: false,
            key: key.clone(),
            code: code.clone(),
            vk: *vk,
            text: None,
            repeat: false,
            mods: 0,
        });
        let buttons = (0..3).filter(|number| self.buttons & button(*number).1 != 0);
        let buttons = buttons.map(|button| Input::Button { down: false, at: self.at, button, count: 1, mods: 0 });
        keys.chain(buttons).collect()
    }
}

/// Carries the input of one lease to the page, in order, and when the lease is over lets go of everything in the page
/// and leaves it as it was found.
async fn carry(
    browser: Arc<Browser>,
    tab: Tab,
    lease: Lease,
    mut queue: mpsc::UnboundedReceiver<Input>,
    window: Option<Value>,
    // Held until the page is as it was found.
    _turn: tokio::sync::OwnedMutexGuard<()>,
) {
    let (mut down, mut ahead) = (Down::default(), None);
    loop {
        let next = match ahead.take() {
            Some(input) => Some(input),
            None => queue.recv().await,
        };
        // The queue closes when the lease is over. Of what still waits then, only what lets go is carried out: nothing
        // new begins in a page that was let go or covered.
        let Some(input) = next else { break };
        if !input.lets_go() && !browser.hands.holds(lease.id) {
            continue;
        }
        if matches!(input, Input::Move { .. }) {
            // Of a row of movements only the last one matters.
            ahead = queue.try_recv().ok();
            if matches!(ahead, Some(Input::Move { .. })) {
                continue;
            }
        }
        let (method, event) = down.hear(&input);
        let _ = tab.call_within(method, event, INPUT).await;
    }
    for input in down.let_go() {
        let (method, event) = down.hear(&input);
        let _ = tab.call_within(method, event, INPUT).await;
    }
    settle(&browser, &tab, &lease.page, window).await;
}

/// Leaves a page as it is outside of hands: no stream, its own size, and a still of how it is now unless it is covered.
/// `window` is what [`fitted`] returned.
async fn settle(browser: &Browser, tab: &Tab, page: &str, window: Option<Value>) {
    let _ = tab.call_within("Page.stopScreencast", json!({}), INPUT).await;
    if let Some(as_before) = window {
        let _ = tab.call_within("Browser.setWindowBounds", as_before, INPUT).await;
    }
    let _ = tab.call_within("Emulation.setDeviceMetricsOverride", metrics(SIZE), INPUT).await;
    // From this very tab, and in front, where it draws: a tab that was given up meanwhile is not opened again for a
    // picture, and neither is a browser that is gone.
    if !tab.session().is_closed() {
        let _ = browser.still(page, tab).await;
    }
}

/// Sends the live pictures of one lease to its window: one on its way at a time, and of those that come meanwhile only
/// the newest. The browser is told that a picture arrived when the window said so, which is what slows it down.
#[allow(clippy::too_many_arguments)]
async fn stream_to(
    browser: Arc<Browser>,
    tab: Tab,
    lease: Lease,
    viewer: Viewer,
    generation: u64,
    size: [u32; 2],
    mut events: broadcast::Receiver<Arc<Event>>,
    mut acked: mpsc::UnboundedReceiver<u64>,
) {
    let confirm = |number: Value| {
        let tab = tab.clone();
        async move {
            let _ = tab.call_within("Page.screencastFrameAck", json!({"sessionId": number}), INPUT).await;
        }
    };
    // The picture that is on its way: its number here, the browser's number for it, and since when.
    let mut flight: Option<(u64, Value, Instant)> = None;
    // The newest picture that waits, with the document the page showed when it came.
    let mut newest: Option<(Arc<Event>, u64)> = None;
    let died = loop {
        let patience = flight.as_ref().map(|(_, _, since)| *since + STALL);
        let stalled = async {
            match patience {
                Some(until) => tokio::time::sleep_until(until).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) if tab.has(&event) && event.method == "Page.screencastFrame" => {
                    match noted(&browser, &lease.page, &event).await {
                        Some(document) => {
                            if let Some((older, _)) = newest.replace((event, document)) {
                                confirm(older.params["sessionId"].clone()).await;
                            }
                        }
                        // Too old to say what it shows.
                        None => confirm(event.params["sessionId"].clone()).await,
                    }
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break true,
            },
            ack = acked.recv() => match ack {
                Some(frame) => {
                    if let Some((_, number, _)) = flight.take_if(|(sent, ..)| *sent == frame) {
                        confirm(number).await;
                    }
                }
                // The lease is over.
                None => break false,
            },
            () = stalled => {
                if let Some((_, number, _)) = flight.take() {
                    confirm(number).await;
                }
            }
            () = tab.session().closed() => break true,
        }
        if flight.is_none()
            && let Some((event, document)) = newest.take()
        {
            let number = event.params["sessionId"].clone();
            match picture(&browser, &lease, generation, document, size, &event)
                .filter(|frame| viewer.send(Out::Frame(frame.clone())))
            {
                Some(frame) => flight = Some((frame.n, number, Instant::now())),
                None => confirm(number).await,
            }
        }
    };
    if died {
        end(&browser, None, Some(lease.id), Some("The browser is gone."));
    }
}

/// The document a live picture is of. The tab's watcher hears of pictures and of new documents in one order and notes
/// the document of each picture, so if it has come by this one, that is the answer. If it has not come that far, the
/// page's count is no later than the picture. If it is so far ahead that it has forgotten the picture, nothing can be
/// said, and the picture is not shown. A picture that does not say when it was taken is read as before the watcher
/// noted anything: by the page's count.
fn document_of(browser: &Browser, page: &str, event: &Event) -> Option<u64> {
    seen(browser, page, event).map(|(document, _)| document)
}

/// As [`document_of`], and whether the watcher itself said so. The page's count is only a guess.
fn seen(browser: &Browser, page: &str, event: &Event) -> Option<(u64, bool)> {
    let taken = keep::taken(&event.params);
    browser
        .see(page, |p| {
            let noted = taken.and_then(|taken| p.cast.iter().rev().find(|(noted, _)| *noted == taken));
            match (noted, taken, p.cast.back()) {
                (Some((_, document)), ..) => Some((*document, true)),
                (None, Some(taken), Some((latest, _))) if *latest > taken => None,
                // Nothing to wait for if the picture does not say when it was taken: the watcher never notes it.
                _ => Some((p.document, taken.is_none())),
            }
        })
        .ok()
        .flatten()
}

/// The document a live picture is of, giving the watcher a moment to come by the picture if it has not yet. Whoever
/// sends pictures may read faster than the watcher: then the page's count is that of the document before, and a
/// picture numbered so could never be aimed at once the watcher has caught up.
async fn noted(browser: &Browser, page: &str, event: &Event) -> Option<u64> {
    for _ in 0..CAUGHT_UP {
        match seen(browser, page, event) {
            Some((_, false)) => tokio::time::sleep(Duration::from_millis(5)).await,
            known => return known.map(|(document, _)| document),
        }
    }
    document_of(browser, page, event)
}

/// One picture of the stream as a frame that may be shown, or `None`: covered since, the lease over, or no picture.
fn picture(
    browser: &Browser,
    lease: &Lease,
    generation: u64,
    document: u64,
    size: [u32; 2],
    event: &Event,
) -> Option<Arc<Frame>> {
    let bytes = event.params["data"].as_str().and_then(unbase64)?;
    let told = &event.params["metadata"];
    let told = [told["deviceWidth"].as_f64(), told["deviceHeight"].as_f64()].map(|side| side.filter(|v| *v >= 1.0));
    let size = match told {
        [Some(wide), Some(high)] => [wide.round() as u32, high.round() as u32],
        _ => size,
    };
    let page = lease.page.clone();
    let frame =
        browser.show(Frame { page, generation, document, n: 0, size, live: true, kind: "image/jpeg", bytes })?;
    let mut state = browser.hands.state();
    let live = state.held.as_mut().filter(|held| held.lease.id == lease.id)?.live.as_mut()?;
    live.sent = Some((live.sent.map_or(frame.n, |(first, _)| first), frame.n));
    Some(frame)
}

#[cfg(test)]
mod tests {
    use super::super::cdp::play::Peer;
    use super::super::tests::{on, window};
    use super::super::{Change, Stage};
    use super::*;

    const ROOM: [f32; 2] = [1920.0, 1000.0];
    type Asked = Vec<(String, Value)>;

    /// The next command, answered with something that suits every command a page is opened and looked at with.
    async fn answer(peer: &mut Peer, asked: &mut Asked) {
        let command = tokio::time::timeout(Duration::from_secs(5), peer.next()).await;
        let command = command.unwrap_or_else(|_| panic!("the browser was asked nothing more after {asked:?}")).unwrap();
        let top = json!({"frame": {"id": "top", "url": "about:blank"}});
        let suits = json!({"targetId": "target", "sessionId": "tab", "data": "c3RpbGw=", "frameTree": top});
        peer.reply(command["id"].as_u64().unwrap(), suits).await;
        asked.push((command["method"].as_str().unwrap().to_owned(), command["params"].clone()));
    }

    /// Answers the next commands, and returns what they were.
    async fn answers(peer: &mut Peer, count: usize) -> Asked {
        let mut asked = Vec::new();
        for _ in 0..count {
            answer(peer, &mut asked).await;
        }
        asked
    }

    /// Answers every command up to this one.
    async fn answers_until(peer: &mut Peer, last: &str) -> Asked {
        let mut asked = Vec::new();
        while asked.last().is_none_or(|(method, _)| method != last) {
            answer(peer, &mut asked).await;
        }
        asked
    }

    /// Whether the browser is asked nothing for a moment.
    async fn quiet(peer: &mut Peer) -> bool {
        tokio::time::timeout(Duration::from_millis(60), peer.next()).await.is_err()
    }

    fn methods(asked: &[(String, Value)]) -> Vec<&str> {
        asked.iter().map(|(method, _)| method.as_str()).collect()
    }

    /// Plays the browser while a page is opened for the hands for the first time. Returns the last two commands.
    async fn opens(peer: &mut Peer) -> Asked {
        answers_until(peer, "Page.navigate").await;
        peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
        let asked = answers_until(peer, "Page.startScreencast").await;
        asked[asked.len() - 2..].to_vec()
    }

    /// A browser, a window that has the hands of `docs`, what that window is sent, and the browser a test plays.
    async fn in_hands() -> (Arc<Browser>, Viewer, mpsc::Receiver<Out>, Peer, Lease) {
        let (browser, mut peer) = on();
        let (viewer, own) = window(&browser);
        let (lease, asked) = tokio::join!(browser.hands(Who::Viewer(&viewer), "docs", ROOM, None), opens(&mut peer));
        assert_eq!(methods(&asked), ["Emulation.setDeviceMetricsOverride", "Page.startScreencast"]);
        assert_eq!(asked[0].1, json!({"width": 960, "height": 500, "deviceScaleFactor": 2.0, "mobile": false}));
        (browser, viewer, own, peer, lease.unwrap())
    }

    /// What a window was told in words.
    fn told(own: &mut mpsc::Receiver<Out>) -> Vec<Value> {
        let mut all = Vec::new();
        while let Ok(out) = own.try_recv() {
            if let Out::Text(text) = out {
                all.push(serde_json::from_str::<Value>(&text).unwrap());
            }
        }
        all
    }

    async fn frame(own: &mut mpsc::Receiver<Out>) -> Arc<Frame> {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), own.recv()).await.expect("no picture came") {
                Some(Out::Frame(frame)) => return frame,
                Some(Out::Text(_)) => {}
                None => panic!("the window is gone"),
            }
        }
    }

    /// The browser sends one picture of its stream. "bGl2ZQ" is "live".
    async fn casts(peer: &mut Peer, number: u64) {
        let metadata = json!({"deviceWidth": 960, "deviceHeight": 500});
        let shown = json!({"data": "bGl2ZQ==", "sessionId": number, "metadata": metadata});
        peer.event(Some("tab"), "Page.screencastFrame", shown).await;
    }

    /// One picture reaches the window and is acknowledged, so that there is something to aim at. Returns its number.
    async fn sees(browser: &Browser, viewer: &Viewer, own: &mut mpsc::Receiver<Out>, peer: &mut Peer) -> u64 {
        casts(peer, 1).await;
        let seen = frame(own).await.n;
        heard(browser, viewer, &json!({"type": "ack", "frame": seen})).unwrap();
        assert_eq!(methods(&answers(peer, 1).await), ["Page.screencastFrameAck"]);
        seen
    }

    fn click(lease: u64, document: u64, frame: u64, kind: &str) -> Value {
        json!({
            "type": "input", "lease": lease, "document": document, "frame": frame, "kind": kind, "at": [480.5, 250.0],
            "button": 0, "count": 1, "mods": 0,
        })
    }

    fn key(lease: u64, frame: u64, down: bool) -> Value {
        json!({
            "type": "input", "lease": lease, "document": 1, "frame": frame, "kind": "key", "down": down, "key": "a",
            "code": "KeyA", "vk": 65, "text": "a", "mods": 0,
        })
    }

    #[test]
    fn a_page_in_hands_is_as_wide_as_always_and_as_high_as_the_room_asks() {
        assert_eq!(laid([1920.0, 1000.0]), [960, 500]);
        assert_eq!(laid([960.0, 600.0]), SIZE);
        // A room no page fits is answered with a size that works.
        assert_eq!(laid([4000.0, 100.0]), [960, 240]);
        assert_eq!(laid([300.0, 3000.0]), [960, 1920]);
        for none in [[0.0, 0.0], [f32::NAN, 10.0], [100.0, f32::INFINITY], [-5.0, 5.0]] {
            assert_eq!(laid(none), SIZE, "{none:?}");
        }
    }

    #[tokio::test]
    async fn the_lease_is_one_windows_and_a_second_window_is_refused() {
        let (browser, viewer, mut own, _peer, lease) = in_hands().await;
        assert_eq!(lease, Lease { id: 1, page: "docs".into(), viewer: viewer.id() });
        assert_eq!(browser.hands.out(), Some(lease.clone()));
        assert_eq!(browser.see("docs", |p| (p.hands, p.cover.covered)), Ok((Some(viewer.id()), false)));
        assert_eq!(told(&mut own), [json!({"type": "lease", "page": "docs", "lease": 1, "size": [960, 500]})]);
        let (other, mut others) = window(&browser);
        assert_eq!(browser.hands(Who::Viewer(&other), "docs", ROOM, None).await, Err(Refusal::NoLease));
        let asks = json!({"type": "hands", "page": "docs", "room": ROOM});
        assert_eq!(heard(&browser, &other, &asks), Err(Refusal::NoLease));
        // Knowing the number is not having the lease: it is bound to the window it was given to.
        assert_eq!(input(&browser, &other, &click(lease.id, 1, 1, "down")), Err(Refusal::NoLease));
        assert_eq!(browser.navigate(Who::Viewer(&other), lease.id, Travel::Reload).await, Err(Refusal::NoLease));
        assert_eq!(heard(&browser, &other, &json!({"type": "release", "lease": lease.id})), Ok(()));
        assert_eq!(browser.hands.out(), Some(lease.clone()));
        assert!(told(&mut others).is_empty(), "the other window heard of a lease");
        // Asking again changes nothing for the window that has them.
        assert_eq!(browser.hands(Who::Viewer(&viewer), "docs", ROOM, None).await, Ok(lease));
        assert_eq!(browser.hands(Who::Anyone, "docs", ROOM, None).await, Err(Refusal::NotEnrolled));
    }

    #[tokio::test]
    async fn input_with_an_old_lease_or_for_an_old_document_is_dropped() {
        let (browser, viewer, mut own, mut peer, lease) = in_hands().await;
        // Before any picture arrived there is nothing a click could be aimed at.
        assert_eq!(input(&browser, &viewer, &click(lease.id, 1, 1, "down")), Err(Refusal::Stale));
        let seen = sees(&browser, &viewer, &mut own, &mut peer).await;
        assert_eq!(input(&browser, &viewer, &click(lease.id + 1, 1, seen, "down")), Err(Refusal::NoLease));
        assert_eq!(input(&browser, &viewer, &click(lease.id, 1, seen + 1, "down")), Err(Refusal::Stale));
        assert_eq!(input(&browser, &viewer, &click(lease.id, 1, seen, "down")), Ok(()));
        let asked = answers(&mut peer, 1).await;
        let pressed = json!({
            "type": "mousePressed", "x": 480.5, "y": 250.0, "button": "left", "buttons": 1, "clickCount": 1, "modifiers": 0,
        });
        assert_eq!(asked[0], ("Input.dispatchMouseEvent".to_owned(), pressed));
        // The page went on to another document: what was aimed at the old one must not land on the new one.
        browser.change("docs", |p| p.document = 2).unwrap();
        assert_eq!(input(&browser, &viewer, &click(lease.id, 1, seen, "down")), Err(Refusal::Stale));
        assert_eq!(input(&browser, &viewer, &key(lease.id, seen, true)), Err(Refusal::Stale));
        // The door says a click that went nowhere, and says nothing of a movement.
        assert_eq!(heard(&browser, &viewer, &click(lease.id, 1, seen, "down")), Err(Refusal::Stale));
        assert_eq!(heard(&browser, &viewer, &click(lease.id, 1, seen, "move")), Ok(()));
        assert!(quiet(&mut peer).await, "input for an old document reached the page");
        // Letting go is never too old: the button that went down in the old document comes up.
        assert_eq!(input(&browser, &viewer, &click(lease.id, 1, seen, "up")), Ok(()));
        let asked = answers(&mut peer, 1).await;
        assert_eq!((asked[0].1["type"].as_str(), asked[0].1["buttons"].as_u64()), (Some("mouseReleased"), Some(0)));
        // After the way out the lease is old, whatever it names.
        release(&browser, Some("docs"));
        assert_eq!(input(&browser, &viewer, &click(lease.id, 2, seen, "down")), Err(Refusal::NoLease));
    }

    #[tokio::test]
    async fn one_picture_is_on_its_way_at_a_time_and_the_newest_wins() {
        let (browser, viewer, mut own, mut peer, _lease) = in_hands().await;
        casts(&mut peer, 1).await;
        let first = frame(&mut own).await;
        assert_eq!(
            (first.live, first.size, first.document, first.bytes.as_slice()),
            (true, [960, 500], 1, &b"live"[..])
        );
        assert!(browser.see("docs", |p| p.still.is_none()).unwrap(), "a live picture was kept");
        // Two more come before the window has said that the first arrived. The older of them is given up, which the
        // browser hears, and nothing goes to the window.
        casts(&mut peer, 2).await;
        casts(&mut peer, 3).await;
        let (id, given_up) = peer.expect("Page.screencastFrameAck").await;
        assert_eq!(given_up["sessionId"], 2);
        peer.reply(id, json!({})).await;
        // An acknowledgement of something else changes nothing.
        heard(&browser, &viewer, &json!({"type": "ack", "frame": first.n + 40})).unwrap();
        assert!(quiet(&mut peer).await, "the browser was told that a picture arrived which had not");
        assert!(own.try_recv().is_err(), "a second picture went out before the first was acknowledged");
        heard(&browser, &viewer, &json!({"type": "ack", "frame": first.n})).unwrap();
        let (id, arrived) = peer.expect("Page.screencastFrameAck").await;
        assert_eq!(arrived["sessionId"], 1);
        peer.reply(id, json!({})).await;
        let newest = frame(&mut own).await;
        assert!(newest.n > first.n);
        heard(&browser, &viewer, &json!({"type": "ack", "frame": newest.n})).unwrap();
        let (_, arrived) = peer.expect("Page.screencastFrameAck").await;
        assert_eq!(arrived["sessionId"], 3);
    }

    /// Presses a key and a button and leaves both down.
    async fn holds_down(
        browser: &Browser,
        viewer: &Viewer,
        own: &mut mpsc::Receiver<Out>,
        peer: &mut Peer,
        lease: u64,
    ) {
        let seen = sees(browser, viewer, own, peer).await;
        heard(browser, viewer, &key(lease, seen, true)).unwrap();
        heard(browser, viewer, &click(lease, 1, seen, "down")).unwrap();
        let asked = answers(peer, 2).await;
        assert_eq!(methods(&asked), ["Input.dispatchKeyEvent", "Input.dispatchMouseEvent"]);
        assert_eq!((asked[0].1["type"].as_str(), asked[0].1["text"].as_str()), (Some("keyDown"), Some("a")));
        told(own);
    }

    /// What the browser is asked on the way out: the key and the button come up, the stream stops, the page gets its
    /// own size again.
    async fn lets_go(peer: &mut Peer) {
        let asked = answers(peer, 4).await;
        let expected = [
            "Input.dispatchKeyEvent",
            "Input.dispatchMouseEvent",
            "Page.stopScreencast",
            "Emulation.setDeviceMetricsOverride",
        ];
        assert_eq!(methods(&asked), expected);
        assert_eq!((asked[0].1["type"].as_str(), asked[0].1["code"].as_str()), (Some("keyUp"), Some("KeyA")));
        let up = &asked[1].1;
        assert_eq!(
            (up["type"].as_str(), up["button"].as_str(), up["buttons"].as_u64()),
            (Some("mouseReleased"), Some("left"), Some(0))
        );
        assert_eq!((up["x"].as_f64(), up["y"].as_f64()), (Some(480.5), Some(250.0)));
        assert_eq!(asked[3].1, json!({"width": 960, "height": 600, "deviceScaleFactor": 2.0, "mobile": false}));
    }

    #[tokio::test]
    async fn letting_go_releases_keys_and_buttons_stops_the_stream_and_leaves_a_still() {
        let (browser, viewer, mut own, mut peer, lease) = in_hands().await;
        holds_down(&browser, &viewer, &mut own, &mut peer, lease.id).await;
        let mut changes = browser.changes();
        heard(&browser, &viewer, &json!({"type": "release", "lease": lease.id})).unwrap();
        // At once, before the browser has done anything: nobody has the hands, and the window knows.
        assert_eq!((browser.hands.out(), browser.see("docs", |p| p.hands)), (None, Ok(None)));
        assert_eq!(
            told(&mut own),
            [json!({"type": "lease", "page": "docs", "lease": null, "ended": lease.id, "why": null})]
        );
        lets_go(&mut peer).await;
        // The page is still revealed, so it shows how it was left.
        assert_eq!(methods(&answers(&mut peer, 2).await), ["Page.bringToFront", "Page.captureScreenshot"]);
        let still = async {
            loop {
                if let Ok(Change::Frame(frame)) = changes.recv().await {
                    return frame;
                }
            }
        };
        let still = tokio::time::timeout(Duration::from_secs(5), still).await.expect("no still was taken");
        assert_eq!((still.live, still.size, still.bytes.as_slice()), (false, SIZE, &b"still"[..]));
        // Pictures of the stream that are still on their way are for nobody.
        casts(&mut peer, 9).await;
        assert!(quiet(&mut peer).await && own.try_recv().is_err());
    }

    #[tokio::test]
    async fn covering_takes_the_hands_away_and_takes_no_picture() {
        let (browser, viewer, mut own, mut peer, lease) = in_hands().await;
        holds_down(&browser, &viewer, &mut own, &mut peer, lease.id).await;
        browser.cover(Who::Anyone, None).unwrap();
        assert_eq!(
            (browser.hands.out(), browser.see("docs", |p| (p.hands, p.cover.covered))),
            (None, Ok((None, true)))
        );
        assert_eq!(
            told(&mut own),
            [json!({"type": "lease", "page": "docs", "lease": null, "ended": lease.id, "why": null})]
        );
        lets_go(&mut peer).await;
        assert!(quiet(&mut peer).await, "a covered page was looked at");
        assert!(own.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_lost_connection_releases_keys_and_buttons() {
        let (browser, viewer, mut own, mut peer, lease) = in_hands().await;
        // Another window looks on, as the door enrols one, so the page stays revealed when the first goes.
        let (other, _others) = window(&browser);
        browser.heard.came(other.id());
        holds_down(&browser, &viewer, &mut own, &mut peer, lease.id).await;
        drop(own);
        browser.leave(&viewer);
        assert_eq!(
            (browser.hands.out(), browser.see("docs", |p| (p.hands, p.cover.covered))),
            (None, Ok((None, false)))
        );
        lets_go(&mut peer).await;
        assert_eq!(methods(&answers(&mut peer, 2).await), ["Page.bringToFront", "Page.captureScreenshot"]);
        // The other window may have the hands now.
        let (taken, asked) =
            tokio::join!(browser.hands(Who::Viewer(&other), "docs", ROOM, None), answers(&mut peer, 4));
        assert_eq!(taken.map(|lease| (lease.id, lease.viewer)), Ok((2, other.id())));
        // The tab comes to the front first: behind the tab of another page it would draw nothing.
        let expected = [
            "Page.bringToFront",
            "Browser.getWindowForTarget",
            "Emulation.setDeviceMetricsOverride",
            "Page.startScreencast",
        ];
        assert_eq!(methods(&asked), expected);
    }

    #[tokio::test]
    async fn when_the_last_window_goes_with_the_hands_the_page_is_covered_and_no_picture_is_taken() {
        let (browser, viewer, mut own, mut peer, lease) = in_hands().await;
        browser.heard.came(viewer.id());
        holds_down(&browser, &viewer, &mut own, &mut peer, lease.id).await;
        drop(own);
        browser.leave(&viewer);
        assert_eq!(
            (browser.hands.out(), browser.see("docs", |p| (p.hands, p.cover.covered))),
            (None, Ok((None, true)))
        );
        // What was held is let go in the page all the same, and nobody is there to look at a still.
        lets_go(&mut peer).await;
        assert!(quiet(&mut peer).await, "a page that nobody looks at was pictured");
    }

    #[tokio::test]
    async fn a_browser_that_dies_ends_the_lease_and_says_why() {
        let (browser, _viewer, mut own, peer, lease) = in_hands().await;
        told(&mut own);
        drop(peer);
        let ended = async {
            loop {
                match own.recv().await {
                    Some(Out::Text(text)) if text.contains("\"lease\"") => return text,
                    Some(_) => {}
                    None => panic!("the window is gone"),
                }
            }
        };
        let ended = tokio::time::timeout(Duration::from_secs(5), ended).await.unwrap();
        let ended: Value = serde_json::from_str(&ended).unwrap();
        let gone = "The browser is gone.";
        assert_eq!(ended, json!({"type": "lease", "page": "docs", "lease": null, "ended": lease.id, "why": gone}));
        assert_eq!(browser.hands.out(), None);
    }

    #[tokio::test]
    async fn a_cover_while_the_page_opens_leaves_no_lease_and_no_stream() {
        let (browser, mut peer) = on();
        let (viewer, mut own) = window(&browser);
        let covers_meanwhile = async {
            answers(&mut peer, 1).await;
            browser.cover(Who::Anyone, None).unwrap();
            answers_until(&mut peer, "Page.navigate").await;
            peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
        };
        let (taken, ()) = tokio::join!(browser.hands(Who::Viewer(&viewer), "docs", ROOM, None), covers_meanwhile);
        assert_eq!(taken, Err(Refusal::Covered));
        assert_eq!(
            (browser.hands.out(), browser.see("docs", |p| (p.hands, p.cover.covered))),
            (None, Ok((None, true)))
        );
        assert!(told(&mut own).iter().all(|said| said["lease"].is_null()), "a lease was given");
        assert!(quiet(&mut peer).await, "the page was laid out or streamed for nobody");
    }

    #[tokio::test]
    async fn the_browsers_own_window_is_made_to_fit_the_page_and_put_back() {
        let (browser, mut peer) = on();
        let (viewer, _own) = window(&browser);
        // A window of 960 by 600 that has room for 457 points of a page: 143 are the browser's own.
        let plays = async {
            answers_until(&mut peer, "Page.navigate").await;
            peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
            let (id, _) = peer.expect("Page.bringToFront").await;
            peer.reply(id, json!({})).await;
            let (id, _) = peer.expect("Browser.getWindowForTarget").await;
            peer.reply(id, json!({"windowId": 5, "bounds": {"left": 10, "top": 10, "width": 960, "height": 600}}))
                .await;
            let (id, _) = peer.expect("Emulation.clearDeviceMetricsOverride").await;
            peer.reply(id, json!({})).await;
            let (id, _) = peer.expect("Page.getLayoutMetrics").await;
            peer.reply(id, json!({"cssLayoutViewport": {"clientWidth": 945, "clientHeight": 457}})).await;
            answers(&mut peer, 3).await
        };
        let (lease, asked) = tokio::join!(browser.hands(Who::Viewer(&viewer), "docs", ROOM, None), plays);
        assert_eq!(
            methods(&asked),
            ["Browser.setWindowBounds", "Emulation.setDeviceMetricsOverride", "Page.startScreencast"]
        );
        assert_eq!(asked[0].1, json!({"windowId": 5, "bounds": {"width": 960, "height": 643}}));
        assert_eq!(asked[1].1["height"], 500);
        release(&browser, Some(&lease.unwrap().page));
        let asked = answers(&mut peer, 3).await;
        assert_eq!(
            methods(&asked),
            ["Page.stopScreencast", "Browser.setWindowBounds", "Emulation.setDeviceMetricsOverride"]
        );
        assert_eq!(asked[1].1, json!({"windowId": 5, "bounds": {"width": 960, "height": 600}}));
    }

    /// Plays the browser while a page is sent back: its history, and then `more` commands.
    async fn remembers(peer: &mut Peer, entries: Value, current: u64, more: usize) -> Asked {
        let (id, _) = peer.expect("Page.getNavigationHistory").await;
        peer.reply(id, json!({"currentIndex": current, "entries": entries})).await;
        answers(peer, more).await
    }

    #[tokio::test]
    async fn going_back_stays_among_the_listed_origins_and_needs_the_lease() {
        let (browser, viewer, _own, mut peer, lease) = in_hands().await;
        let goes = |how| browser.navigate(Who::Viewer(&viewer), lease.id, how);
        let blank = json!({"id": 1, "url": "about:blank"});
        let start = json!({"id": 2, "url": "https://docs.example/start"});
        let next = json!({"id": 3, "url": "https://docs.example/next"});
        let elsewhere = json!({"id": 4, "url": "https://elsewhere.example/"});
        let (went, asked) = tokio::join!(goes(Travel::Back), remembers(&mut peer, json!([blank, start, next]), 2, 1));
        assert_eq!((went, asked), (Ok(()), vec![("Page.navigateToHistoryEntry".to_owned(), json!({"entryId": 2}))]));
        // Before the first page is the empty one every tab starts with: there is nothing to go back to.
        let (went, _) = tokio::join!(goes(Travel::Back), remembers(&mut peer, json!([blank, start]), 1, 0));
        assert_eq!(went, Ok(()));
        let (went, _) = tokio::join!(goes(Travel::Back), remembers(&mut peer, json!([elsewhere, start]), 1, 0));
        assert_eq!(went, Err(Refusal::Unlisted("https://elsewhere.example".into())));
        let (went, asked) = tokio::join!(goes(Travel::Reload), answers(&mut peer, 1));
        assert_eq!((went, methods(&asked)), (Ok(()), vec!["Page.reload"]));
        assert_eq!(browser.navigate(Who::Viewer(&viewer), lease.id + 1, Travel::Reload).await, Err(Refusal::NoLease));
        assert_eq!(browser.navigate(Who::Anyone, lease.id, Travel::Reload).await, Err(Refusal::NotEnrolled));
    }

    #[test]
    fn input_is_read_carefully() {
        let read = |more: Value| {
            let mut message = json!({"type": "input", "lease": 1, "document": 1, "frame": 1});
            message.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            Input::read(&message, [960, 500])
        };
        // A point beside the page is the nearest point of the page.
        let beside = read(json!({"kind": "move", "at": [-4.0, 9000.0], "mods": 8}));
        assert_eq!(beside, Some(Input::Move { at: [0.0, 500.0], mods: 8 }));
        let far = read(json!({"kind": "wheel", "at": [1.0, 2.0], "by": [0.0, -99999.0]}));
        assert_eq!(far, Some(Input::Wheel { at: [1.0, 2.0], by: [0.0, -4000.0], mods: 0 }));
        let long = "a".repeat(40);
        for none in [
            json!({"kind": "down", "at": [1.0, 2.0], "button": 7}),
            // The middle button would open a link in a tab of its own.
            json!({"kind": "down", "at": [1.0, 2.0], "button": 1}),
            json!({"kind": "down", "at": [1.0], "button": 0}),
            json!({"kind": "move", "at": ["1", "2"]}),
            json!({"kind": "key", "down": true, "key": long, "code": "KeyA"}),
            json!({"kind": "key", "key": "a", "code": "KeyA"}),
            json!({"kind": "paste", "text": "words"}),
            json!({}),
        ] {
            assert_eq!(read(none.clone()), None, "{none}");
        }
        // So would a click with Control, Meta or Shift, which goes without them. Alt stays.
        let held = read(json!({"kind": "down", "at": [1.0, 2.0], "button": 0, "mods": 15}));
        assert_eq!(held, Some(Input::Button { down: true, at: [1.0, 2.0], button: 0, count: 1, mods: 1 }));
        let said = read(json!({"kind": "text", "text": "Budget for May"})).unwrap();
        assert_eq!(Down::default().hear(&said), ("Input.insertText", json!({"text": "Budget for May"})));
        assert_eq!(read(json!({"kind": "text", "text": ""})), None);
        // A key without text of its own is a raw key, and a movement with a button down says which.
        let mut down = Down::default();
        let tab = read(json!({"kind": "key", "down": true, "key": "Tab", "code": "Tab", "vk": 9})).unwrap();
        assert_eq!(down.hear(&tab).1["type"], "rawKeyDown");
        down.hear(&read(json!({"kind": "down", "at": [5.0, 6.0], "button": 2})).unwrap());
        let dragged = down.hear(&read(json!({"kind": "move", "at": [7.0, 8.0]})).unwrap()).1;
        assert_eq!((dragged["button"].as_str(), dragged["buttons"].as_u64()), (Some("right"), Some(2)));
        // What is down is let go where the pointer was last.
        let let_go = down.let_go();
        let [Input::Key { down: false, code, .. }, Input::Button { down: false, button: 2, at, .. }] = &let_go[..]
        else {
            panic!("{let_go:?}")
        };
        assert_eq!((code.as_str(), *at), ("Tab", [7.0, 8.0]));
    }

    #[tokio::test]
    async fn the_next_hands_wait_until_the_last_have_left_the_page_as_it_was() {
        let (browser, viewer, _own, mut peer, lease) = in_hands().await;
        heard(&browser, &viewer, &json!({"type": "release", "lease": lease.id})).unwrap();
        // The page is slow to stop its stream, and the person takes the hands again meanwhile.
        let (stops, _) = peer.expect("Page.stopScreencast").await;
        let again = tokio::spawn({
            let (browser, viewer) = (browser.handle(), viewer.clone());
            async move { browser.hands(Who::Viewer(&viewer), "docs", ROOM, None).await }
        });
        assert!(quiet(&mut peer).await, "the new hands touched the page before the old ones had left it");
        peer.reply(stops, json!({})).await;
        let asked = answers_until(&mut peer, "Page.startScreencast").await;
        // The old lease's still comes before anything of the new one.
        let first = ["Emulation.setDeviceMetricsOverride", "Page.bringToFront", "Page.captureScreenshot"];
        assert_eq!(methods(&asked)[..3], first);
        assert!(again.await.unwrap().is_ok());
    }

    /// Answers whatever the browser is asked until it is asked nothing more, and returns what it was.
    async fn answers_all(peer: &mut Peer) -> Asked {
        let mut asked = Vec::new();
        while let Ok(Some(command)) = tokio::time::timeout(Duration::from_millis(150), peer.next()).await {
            peer.reply(command["id"].as_u64().unwrap(), json!({"data": "c3RpbGw="})).await;
            asked.push((command["method"].as_str().unwrap().to_owned(), command["params"].clone()));
        }
        asked
    }

    #[tokio::test]
    async fn a_tab_that_is_given_up_in_hands_is_not_opened_again_for_a_picture() {
        let (browser, _viewer, mut own, mut peer, lease) = in_hands().await;
        peer.event(Some("tab"), "Inspector.targetCrashed", json!({})).await;
        let asked = answers_all(&mut peer).await;
        let asked = methods(&asked);
        // The tab is closed and left as it is. Nothing is made, loaded or pictured until somebody asks for the page.
        assert!(asked.contains(&"Target.closeTarget"), "{asked:?}");
        for never in ["Target.createTarget", "Page.navigate", "Page.captureScreenshot", "Page.bringToFront"] {
            assert!(!asked.contains(&never), "{never} in {asked:?}");
        }
        assert_eq!(browser.see("docs", |p| p.stage.clone()), Ok(Stage::Stopped("it stopped working".into())));
        assert_eq!(browser.hands.out(), None);
        let ended = json!({"type": "lease", "page": "docs", "lease": null, "ended": lease.id, "why": null});
        assert!(told(&mut own).contains(&ended));
    }

    #[tokio::test]
    async fn a_tab_that_is_given_up_while_it_loads_is_never_shown_as_open() {
        let (browser, mut peer) = on();
        let plays = async {
            answers_until(&mut peer, "Page.navigate").await;
            peer.event(Some("tab"), "Inspector.targetCrashed", json!({})).await;
            let (id, asked) = peer.expect("Target.closeTarget").await;
            assert_eq!(asked, json!({"targetId": "target"}));
            peer.reply(id, json!({"success": true})).await;
            peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
        };
        let (tab, ()) = tokio::join!(browser.tab("docs"), plays);
        assert_eq!(tab.err(), Some(Refusal::Browser("it stopped working while it loaded".into())));
        let stopped = browser.see("docs", |p| (matches!(p.stage, Stage::Stopped(_)), p.tab.is_none())).unwrap();
        assert_eq!(stopped, (true, true));
    }

    #[tokio::test]
    async fn a_tab_that_is_given_up_while_its_stream_starts_gets_no_hands() {
        let (browser, mut peer) = on();
        let (viewer, mut own) = window(&browser);
        let plays = async {
            answers_until(&mut peer, "Page.navigate").await;
            peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
            // The stream is asked for, and the tab stops working before the browser says that it runs.
            let starts = loop {
                let command = peer.next().await.unwrap();
                if command["method"] == "Page.startScreencast" {
                    break command["id"].as_u64().unwrap();
                }
                peer.reply(command["id"].as_u64().unwrap(), json!({})).await;
            };
            peer.event(Some("tab"), "Inspector.targetCrashed", json!({})).await;
            let (closes, _) = peer.expect("Target.closeTarget").await;
            peer.reply(closes, json!({"success": true})).await;
            peer.reply(starts, json!({})).await;
            answers_all(&mut peer).await;
        };
        let (taken, ()) = tokio::join!(browser.hands(Who::Viewer(&viewer), "docs", ROOM, None), plays);
        assert_eq!(taken, Err(Refusal::Browser("it stopped working".into())));
        assert_eq!((browser.hands.out(), browser.see("docs", |p| p.hands)), (None, Ok(None)));
        assert!(told(&mut own).iter().all(|said| said["lease"].is_null()), "a lease was given for a tab that is gone");
    }

    #[tokio::test]
    async fn a_page_whose_hands_are_on_their_way_is_the_one_in_front() {
        let (browser, _viewer, _own, _peer, lease) = in_hands().await;
        let tab = browser.see("docs", |p| p.tab.clone()).unwrap().unwrap();
        // As it is between the moment the tab is put in front and the moment its stream runs.
        browser.hands.state().held.as_mut().unwrap().live = None;
        assert_eq!(browser.hands.front().map(|front| front.id().to_owned()), Some(tab.id().to_owned()));
        end(&browser, None, Some(lease.id), None);
        assert!(browser.hands.front().is_none());
    }

    #[tokio::test]
    async fn a_picture_waits_for_its_watcher_to_say_which_document_it_is_of() {
        let (browser, _peer) = on();
        let params = json!({"sessionId": 1, "metadata": {"timestamp": 2.5}});
        let cast = Event { tab: Some("tab".into()), method: "Page.screencastFrame".into(), params };
        // Whoever sends the pictures has read of this one first. The watcher has still to read of the new document.
        browser.quietly("docs", |p| (p.document, p.cast) = (3, [(1.5, 3)].into()));
        let catches_up = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            browser.quietly("docs", |p| {
                p.document = 4;
                p.cast.push_back((2.5, 4));
            });
        };
        let (document, ()) = tokio::join!(noted(&browser, "docs", &cast), catches_up);
        assert_eq!(document, Some(4));
        // A watcher that never comes by it does not hold the picture back for ever.
        browser.quietly("docs", |p| p.cast.clear());
        assert_eq!(noted(&browser, "docs", &cast).await, Some(4));
    }

    #[tokio::test]
    async fn a_request_that_a_cover_has_overtaken_leaves_the_hands_where_they_are() {
        let (browser, viewer, _own, _peer, lease) = in_hands().await;
        let generation = browser.see("docs", |p| p.cover.generation).unwrap();
        // Asked in another cover generation than the page is in when the request is carried out.
        let late = browser.hands(Who::Viewer(&viewer), "docs", ROOM, Some(generation + 1)).await;
        assert_eq!(late, Err(Refusal::Covered));
        assert_eq!(browser.hands.out(), Some(lease));
    }

    #[tokio::test]
    async fn a_live_picture_is_of_the_document_its_watcher_noted_for_it() {
        let (browser, _peer) = on();
        let cast = |number: u64| Event {
            tab: Some("tab".into()),
            method: "Page.screencastFrame".into(),
            // The browser's number is the same for every picture of a stream. When each was taken tells them apart.
            params: json!({"sessionId": 1, "metadata": {"timestamp": number as f64 + 0.5}}),
        };
        browser.quietly("docs", |p| (p.document, p.cast) = (4, [(1.5, 3), (2.5, 4)].into()));
        // The page went on to its fourth document after the first picture, whoever reads of it first.
        assert_eq!(document_of(&browser, "docs", &cast(1)), Some(3));
        assert_eq!(document_of(&browser, "docs", &cast(2)), Some(4));
        // A picture the watcher has not come by is no older than the page's count.
        assert_eq!(document_of(&browser, "docs", &cast(3)), Some(4));
        // One it has forgotten is of nobody knows what.
        browser.quietly("docs", |p| p.cast = [(8.5, 4)].into());
        assert_eq!(document_of(&browser, "docs", &cast(5)), None);
        // One that does not say when it was taken is read by the page's count.
        let unmarked = Event { tab: Some("tab".into()), method: "Page.screencastFrame".into(), params: json!({}) };
        assert_eq!(document_of(&browser, "docs", &unmarked), Some(4));
    }
}
