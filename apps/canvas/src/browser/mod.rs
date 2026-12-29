//! Browser canvases, an experiment behind a switch: a web page as a thing on a board.
//!
//! With `--browser PROGRAM --page NAME=URL` the canvas starts a private browser that never shows a window, keeps
//! nothing, and can only be reached over a closed pipe that this process holds. A board can then hold a `page` tile. The
//! tile is covered until a person reveals it in a window that was opened with the address the canvas printed, and what
//! the page shows is never part of the scene: it travels on its own socket to those windows only.
//!
//! Everything that is done to a page is one of four acts, each behind one function of [`Browser`]: [`Browser::reveal`],
//! [`Browser::hands`], [`Browser::navigate`] and [`Browser::cover`]. They ask [`Browser::may`] first, which is the one
//! place that decides who may do what.
//!
//! The parts: `cdp`, `launch`, `door` and `tile` are the spine. `hands` is using the page, `keep` and `life` keep it on
//! its way and look after the browser program, `cover` and `words` hide it and listen for what is said about it.

pub mod cdp;
pub mod cover;
pub mod door;
pub mod hands;
pub mod keep;
pub mod launch;
pub mod life;
pub mod tile;
pub mod words;

use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail, ensure};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc};

use cdp::{Problem, Tab};
use cover::Cover;

/// The page's own size in its own points, outside of hands: wide enough for a site's usual layout.
pub const SIZE: [u32; 2] = [960, 600];
/// Pixels per point of a picture, so that it stays sharp when the tile is large.
pub const DENSITY: f64 = 2.0;
/// The most pages a canvas can be started with.
pub const MOST: usize = 2;
/// How long a page may load before its picture is taken anyway.
const LOAD: Duration = Duration::from_secs(8);
/// What a window may be behind before it loses its connection and starts afresh, covered.
const BEHIND: usize = 32;

/// One page the canvas was started with.
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub name: String,
    pub url: String,
    /// Where its top may go: the origin of `url` and those listed after it.
    pub origins: Vec<String>,
}

/// The switch: without one there is no browser.
#[derive(Clone, Debug)]
pub struct Setup {
    pub program: PathBuf,
    pub sites: Vec<Site>,
}

/// Reads `NAME=URL` or `NAME=URL,ORIGIN,ORIGIN`, as `--page` gives it.
pub fn site(flag: &str) -> anyhow::Result<Site> {
    let (name, rest) = flag.split_once('=').context("--page needs NAME=URL")?;
    let named = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    ensure!(named, "--page: the name `{name}` may only have small letters, digits and `-`, so that it can be said");
    let mut parts = rest.split(',').map(str::trim);
    let url = parts.next().filter(|url| !url.is_empty()).context("--page needs NAME=URL")?;
    let home = keep::origin(url).with_context(|| format!("--page {name}: `{url}` is no address a page can open"))?;
    let mut origins = vec![home];
    for other in parts.filter(|part| !part.is_empty()) {
        let origin = keep::origin(other).with_context(|| format!("--page {name}: `{other}` is no origin"))?;
        if !origins.contains(&origin) {
            origins.push(origin);
        }
    }
    Ok(Site { name: name.to_owned(), url: url.to_owned(), origins })
}

/// Takes `--browser PROGRAM` and every `--page NAME=URL` out of the command line. They are no settings: the switch is
/// given when the canvas starts, and is neither shown in the page's settings nor kept.
pub fn arguments(args: &mut Vec<String>) -> anyhow::Result<(Option<PathBuf>, Vec<Site>)> {
    let (mut program, mut sites) = (None, Vec::new());
    while let Some(i) = args.iter().position(|arg| arg == "--browser" || arg == "--page") {
        let value = args.get(i + 1).with_context(|| format!("{} needs a value", args[i]))?;
        if args[i] == "--page" {
            sites.push(site(value)?);
        } else {
            program = Some(PathBuf::from(value));
        }
        args.drain(i..i + 2);
    }
    Ok((program, sites))
}

/// Checks what the canvas was started with. `everyday_file` says that it would keep its drawing in the default file,
/// where a trial has no business.
pub fn setup(program: Option<PathBuf>, sites: Vec<Site>, everyday_file: bool) -> anyhow::Result<Option<Setup>> {
    let Some(program) = program else {
        ensure!(sites.is_empty(), "--page needs --browser PROGRAM, the browser that shows it");
        return Ok(None);
    };
    ensure!(!sites.is_empty(), "--browser needs at least one --page NAME=URL");
    ensure!(sites.len() <= MOST, "at most {MOST} pages for now");
    if let Some((i, twice)) = sites.iter().enumerate().find(|(i, site)| sites[..*i].iter().any(|s| s.name == site.name))
    {
        bail!("--page: `{}` is named twice ({} and before)", twice.name, i + 1);
    }
    ensure!(
        !everyday_file,
        "pages are an experiment: name a --file for the trial or pass --no-file, so that the everyday canvas stays as it is"
    );
    Ok(Some(Setup { program, sites }))
}

/// Why something was not done, in words for the person.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The canvas was started without pages.
    Off,
    NoPage(String),
    /// Whoever asked is not a window that was opened with the printed address.
    NotEnrolled,
    /// It is covered, and only revealing it changes that.
    Covered,
    /// The hands are not theirs, or not any more.
    NoLease,
    /// It was aimed at a document or a picture that is gone.
    Stale,
    /// The page may not go there.
    Unlisted(String),
    /// The browser could not do it, or is gone.
    Browser(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Off => write!(f, "This canvas was started without pages."),
            Refusal::NoPage(name) => write!(f, "There is no page called {name}."),
            Refusal::NotEnrolled => {
                write!(f, "Only the window opened with the address the canvas printed can do that.")
            }
            Refusal::Covered => write!(f, "The page is covered."),
            Refusal::NoLease => write!(f, "Another window uses the page, or nobody does."),
            Refusal::Stale => write!(f, "The page has changed since."),
            Refusal::Unlisted(origin) => write!(f, "The page may not go to {origin}."),
            Refusal::Browser(why) => write!(f, "The page could not be shown: {why}."),
        }
    }
}

impl From<Problem> for Refusal {
    fn from(problem: Problem) -> Self {
        Refusal::Browser(problem.to_string())
    }
}

/// What can be done to a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Reveal,
    Hands,
    Navigate,
    Cover,
}

/// Who asks for an act.
#[derive(Clone, Copy)]
pub enum Who<'a> {
    /// A window that enrolled with the code. Only [`Browser::enrol`] makes one.
    Viewer(&'a Viewer),
    /// A script, words from elsewhere, the assistant, another connection.
    Anyone,
}

/// Where a page is in its life.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Not loaded yet, or closed again.
    Asleep,
    Loading,
    Open,
    /// It cannot go on, and the caption says why.
    Stopped(String),
}

/// One picture of a page.
#[derive(Debug)]
pub struct Frame {
    pub page: String,
    /// The cover generation it was taken under. Shown only while that is still the page's.
    pub generation: u64,
    /// Counts the documents the page has shown. Input names the one it was aimed at.
    pub document: u64,
    /// Counts the pictures of this run.
    pub n: u64,
    /// The size of what it shows, in the page's own points.
    pub size: [u32; 2],
    /// One of a stream while a person uses the page. Otherwise it is the still that stays.
    pub live: bool,
    /// Such as `image/jpeg`.
    pub kind: &'static str,
    pub bytes: Vec<u8>,
}

impl Frame {
    /// As it travels: the length of a JSON header in four bytes, the header, the picture.
    pub fn packed(&self) -> Vec<u8> {
        let header = json!({
            "page": self.page, "generation": self.generation, "document": self.document, "frame": self.n,
            "size": self.size, "live": self.live, "kind": self.kind,
        })
        .to_string();
        let mut packed = (header.len() as u32).to_be_bytes().to_vec();
        packed.extend_from_slice(header.as_bytes());
        packed.extend_from_slice(&self.bytes);
        packed
    }
}

/// What goes to one window.
#[derive(Clone, Debug)]
pub enum Out {
    Text(Arc<str>),
    Frame(Arc<Frame>),
}

/// A window that enrolled. Whoever holds one may see and, with the hands, use the pages.
#[derive(Clone, Debug)]
pub struct Viewer {
    id: u64,
    to: mpsc::Sender<Out>,
}

impl Viewer {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Returns whether it took it. A window that is behind takes nothing, and its door closes.
    pub fn send(&self, out: Out) -> bool {
        self.to.try_send(out).is_ok()
    }

    pub fn tell(&self, message: &Value) -> bool {
        self.send(Out::Text(message.to_string().into()))
    }

    pub fn is_gone(&self) -> bool {
        self.to.is_closed()
    }
}

/// What every window hears.
#[derive(Clone, Debug)]
pub enum Change {
    /// How the pages are now, as [`Browser::told`] words it.
    State(Arc<str>),
    /// A still. Live pictures go only to the window that has the hands.
    Frame(Arc<Frame>),
}

/// One page as the canvas knows it. Nothing of what the page shows is in here except the last still.
pub struct Page {
    pub site: Site,
    pub cover: Cover,
    pub stage: Stage,
    /// The latest still, kept in memory only and dropped on cover.
    pub still: Option<Arc<Frame>>,
    /// When that still was taken, in milliseconds since 1970.
    pub at: Option<u64>,
    /// The page's title has changed since the still.
    pub changed: bool,
    /// What the caption says beside the state, such as where the page was kept from going.
    pub note: Option<String>,
    pub document: u64,
    /// The window that has the hands, by [`Viewer::id`].
    pub hands: Option<u64>,
    tab: Option<Tab>,
    /// The browser's own name for that tab, by which it is closed.
    target: Option<String>,
    /// The latest live pictures the tab's watcher came by, by the time the browser says each was taken, with the
    /// document the page showed then. The watcher hears of pictures and of new documents in one order, so this says
    /// for certain which document a picture is of.
    pub(crate) cast: VecDeque<(f64, u64)>,
}

impl Page {
    /// Whether `tab` is the tab this page is shown in.
    pub(crate) fn has(&self, tab: &Tab) -> bool {
        self.tab.as_ref().is_some_and(|own| own.id() == tab.id())
    }
}

#[derive(Default)]
struct State {
    pages: Vec<Page>,
    viewers: Vec<Viewer>,
    last_viewer: u64,
    frames: u64,
    /// Every tab the canvas made itself, by the browser's name for it. Such a tab is never taken for a popup.
    made: HashSet<String>,
}

/// The pages of this canvas and the browser that shows them. One exists in every hub; without [`Browser::start`] it is
/// off and refuses everything.
pub struct Browser {
    me: Weak<Browser>,
    setup: OnceLock<Setup>,
    /// What a window presents to be let in. New in every run.
    code: OnceLock<String>,
    state: Mutex<State>,
    changes: broadcast::Sender<Change>,
    /// One tab is opened at a time.
    opening: tokio::sync::Mutex<()>,
    /// The canvas has asked the browser for a tab and does not know its name yet.
    creating: AtomicBool,
    pub life: life::Life,
    pub hands: hands::Hands,
    pub heard: words::Heard,
}

impl Browser {
    pub fn new() -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            setup: OnceLock::new(),
            code: OnceLock::new(),
            state: Mutex::default(),
            changes: broadcast::channel(BEHIND).0,
            opening: tokio::sync::Mutex::default(),
            creating: AtomicBool::new(false),
            life: life::Life::default(),
            hands: hands::Hands::default(),
            heard: words::Heard::default(),
        })
    }

    /// Turns the switch on. The browser program itself starts when a page is first revealed.
    pub fn start(&self, setup: Setup) -> anyhow::Result<()> {
        let code = secret().context("cannot make the code for this run")?;
        let pages = setup.sites.iter().map(|site| Page {
            site: site.clone(),
            cover: Cover::default(),
            stage: Stage::Asleep,
            still: None,
            at: None,
            changed: false,
            note: None,
            document: 0,
            hands: None,
            tab: None,
            target: None,
            cast: VecDeque::new(),
        });
        self.state().pages = pages.collect();
        ensure!(self.setup.set(setup).is_ok() && self.code.set(code).is_ok(), "the pages were started twice");
        tile::switch_on();
        Ok(())
    }

    pub fn on(&self) -> bool {
        self.setup.get().is_some()
    }

    /// Another handle to this, for a task that outlives the call.
    pub fn handle(&self) -> Arc<Browser> {
        self.me.upgrade().expect("a browser is only made by `new`")
    }

    /// What follows the canvas's address when it is printed: the code, where no server ever sees it.
    pub fn mark(&self) -> String {
        self.code.get().map(|code| format!("/#pages={code}")).unwrap_or_default()
    }

    pub fn names(&self) -> Vec<String> {
        self.state().pages.iter().map(|page| page.site.name.clone()).collect()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether the tab the browser calls `target` is one the canvas made itself. While the canvas waits for the name of
    /// a tab it asked for, any new tab may be that one: that is the one command, not the loading that follows it.
    pub(crate) fn made(&self, target: &str) -> bool {
        self.creating.load(Ordering::SeqCst) || self.state().made.contains(target)
    }

    /// Looks at one page.
    pub fn see<T>(&self, page: &str, look: impl FnOnce(&Page) -> T) -> Result<T, Refusal> {
        let state = self.state();
        let found = state.pages.iter().find(|p| p.site.name == page);
        found.map(look).ok_or_else(|| if self.on() { Refusal::NoPage(page.to_owned()) } else { Refusal::Off })
    }

    /// Changes one page and tells every window how the pages are now.
    pub fn change<T>(&self, page: &str, change: impl FnOnce(&mut Page) -> T) -> Result<T, Refusal> {
        let mut state = self.state();
        let off = || if self.on() { Refusal::NoPage(page.to_owned()) } else { Refusal::Off };
        let result = state.pages.iter_mut().find(|p| p.site.name == page).map(change).ok_or_else(off)?;
        let _ = self.changes.send(Change::State(told(&state)));
        Ok(result)
    }

    /// Changes what only the canvas itself looks at in one page. No window hears of it.
    pub(crate) fn quietly(&self, page: &str, change: impl FnOnce(&mut Page)) {
        if let Some(page) = self.state().pages.iter_mut().find(|p| p.site.name == page) {
            change(page);
        }
    }

    /// Changes every page, and tells once.
    pub fn change_all(&self, mut change: impl FnMut(&mut Page)) {
        let mut state = self.state();
        state.pages.iter_mut().for_each(&mut change);
        let _ = self.changes.send(Change::State(told(&state)));
    }

    /// How the pages are now, as a window hears it. It says nothing of what a page shows, not even its title.
    pub fn told(&self) -> Arc<str> {
        told(&self.state())
    }

    /// Everything that happens to the pages from now on.
    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.changes.subscribe()
    }

    /// Lets a window in that presents the code of this run, and gives it the end at which what it is sent arrives.
    pub fn enrol(&self, code: &str) -> Option<(Viewer, mpsc::Receiver<Out>)> {
        let known = self.code.get()?;
        // Every byte is compared, so that the time it takes says nothing about where the first difference is.
        let same =
            code.len() == known.len() && code.bytes().zip(known.bytes()).fold(0, |all, (a, b)| all | (a ^ b)) == 0;
        if !same {
            return None;
        }
        let (to, own) = mpsc::channel(BEHIND);
        let mut state = self.state();
        state.last_viewer += 1;
        let viewer = Viewer { id: state.last_viewer, to };
        state.viewers.retain(|other| !other.is_gone());
        state.viewers.push(viewer.clone());
        Some((viewer, own))
    }

    /// A window by its number, if it is still there.
    pub fn viewer(&self, id: u64) -> Option<Viewer> {
        self.state().viewers.iter().find(|viewer| viewer.id == id && !viewer.is_gone()).cloned()
    }

    /// A window has gone, with whatever it held.
    pub fn leave(&self, viewer: &Viewer) {
        self.state().viewers.retain(|other| other.id != viewer.id);
        hands::left(self, viewer);
        cover::left(self, viewer);
    }

    /// The one place that decides who may do what. Covering takes something away, so anyone may; everything that shows
    /// or uses a page takes a window that enrolled.
    pub fn may(&self, act: Act, who: Who<'_>) -> Result<(), Refusal> {
        if !self.on() {
            return Err(Refusal::Off);
        }
        match (act, who) {
            (Act::Cover, _) | (_, Who::Viewer(_)) => Ok(()),
            (Act::Reveal | Act::Hands | Act::Navigate, Who::Anyone) => Err(Refusal::NotEnrolled),
        }
    }

    /// The act of revealing: takes the cover off a page and shows a still of it, loading the page if this is the first
    /// time. A page that cannot be shown stops and says why.
    ///
    /// `since` is the cover generation the page was in when a window asked: a cover that came after the request is not
    /// undone by it, however late the request is carried out.
    pub async fn reveal(&self, who: Who<'_>, page: &str, since: Option<u64>) -> Result<(), Refusal> {
        self.may(Act::Reveal, who)?;
        let generation = self.uncover(who, page, since)?;
        let tab = self.tab(page).await;
        let shown = match &tab {
            Ok(tab) => self.shoot(page, tab, generation).await,
            Err(refusal) => Err(refusal.clone()),
        };
        let ours = tab.as_ref().ok().map(Tab::id);
        if let Some(used) = self.hands.front().filter(|used| Some(used.id()) != ours) {
            // A page that is being used draws its live pictures only in front, so it comes back there, also when the
            // other page's new tab could not be loaded.
            let _ = used.call_within("Page.bringToFront", json!({}), Duration::from_secs(3)).await;
        }
        let tab = tab?;
        if let Err(refusal @ Refusal::Browser(_)) = &shown {
            // A tab that does not answer is not asked again: the next reveal opens a new one.
            self.retire(page, &tab, &refusal.to_string());
        }
        shown
    }

    /// Takes the cover off a page and returns its generation. A window has to be in still, and if the request names
    /// the generation it was made in, the page has to be in it still: what was covered since stays covered.
    pub(crate) fn uncover(&self, who: Who<'_>, page: &str, since: Option<u64>) -> Result<u64, Refusal> {
        let mut state = self.state();
        if let Who::Viewer(viewer) = who
            && !state.viewers.iter().any(|other| other.id == viewer.id)
        {
            return Err(Refusal::NotEnrolled);
        }
        let off = || if self.on() { Refusal::NoPage(page.to_owned()) } else { Refusal::Off };
        let found = state.pages.iter_mut().find(|p| p.site.name == page).ok_or_else(off)?;
        if since.is_some_and(|since| since != found.cover.generation) {
            return Err(Refusal::Covered);
        }
        found.cover.covered = false;
        let generation = found.cover.generation;
        let _ = self.changes.send(Change::State(told(&state)));
        Ok(generation)
    }

    /// Gives up `tab` if it is still the tab of `page`, because it cannot be trusted or does not answer any more: the
    /// page stops and says `why`, the hands are taken away from that tab, it is closed, and the next reveal opens a new
    /// one behind a new rule. A tab the page has left already is not the page's business: nothing happens then, so
    /// that a late failure of an old tab never touches the one that replaced it.
    pub(crate) fn retire(&self, page: &str, tab: &Tab, why: &str) {
        let given_up = self.change(page, |p| {
            p.has(tab).then(|| {
                (p.stage, p.tab) = (Stage::Stopped(why.to_owned()), None);
                p.target.take()
            })
        });
        let Ok(Some(target)) = given_up else { return };
        hands::release_tab(self, tab);
        if let Some(target) = target {
            close(tab.session().clone(), json!(target));
        }
    }

    /// The act of taking the hands: from then on this window's pointer and keys go to the page, until it lets go.
    /// `since` is as for [`Browser::reveal`].
    pub async fn hands(
        &self,
        who: Who<'_>,
        page: &str,
        room: [f32; 2],
        since: Option<u64>,
    ) -> Result<hands::Lease, Refusal> {
        self.may(Act::Hands, who)?;
        let Who::Viewer(viewer) = who else { return Err(Refusal::NotEnrolled) };
        hands::take(self, viewer, page, room, since).await
    }

    /// The act of sending a page somewhere in its own history. It takes the hands.
    pub async fn navigate(&self, who: Who<'_>, lease: u64, how: hands::Travel) -> Result<(), Refusal> {
        self.may(Act::Navigate, who)?;
        let Who::Viewer(viewer) = who else { return Err(Refusal::NotEnrolled) };
        hands::travel(self, viewer, lease, how).await
    }

    /// The act of covering: one page, or all of them. It also takes the hands away.
    pub fn cover(&self, who: Who<'_>, page: Option<&str>) -> Result<(), Refusal> {
        self.may(Act::Cover, who)?;
        cover::cover(self, page)
    }

    /// Takes a still of a page that is not covered, from `tab` if that is still the page's tab, and shows it to the
    /// windows. It never opens a tab: a page whose tab was given up stays as it is until somebody asks for it.
    pub async fn still(&self, page: &str, tab: &Tab) -> Result<(), Refusal> {
        let generation = self.see(page, |p| (p.has(tab) && !p.cover.covered).then_some(p.cover.generation))?;
        self.shoot(page, tab, generation.ok_or(Refusal::Covered)?).await
    }

    /// Takes a still for the cover generation `generation`. The pages are tabs of one window, and the browser takes no
    /// picture of a tab behind another, so the tab comes to the front first.
    async fn shoot(&self, page: &str, tab: &Tab, generation: u64) -> Result<(), Refusal> {
        tab.call("Page.bringToFront", json!({})).await?;
        let shot = tab.call("Page.captureScreenshot", json!({"format": "jpeg", "quality": 82})).await?;
        let bytes = shot["data"].as_str().and_then(unbase64).ok_or(Refusal::Browser("it sent no picture".into()))?;
        let document = self.see(page, |p| p.document)?;
        let from = Some(tab.id().to_owned());
        let frame = Frame {
            page: page.to_owned(),
            generation,
            document,
            n: 0,
            size: SIZE,
            live: false,
            kind: "image/jpeg",
            bytes,
        };
        self.publish(frame, from.as_deref()).map(|_| ()).ok_or(Refusal::Covered)
    }

    /// Numbers a picture and hands it back if it may be shown: `None` if its page has been covered since it was taken.
    /// A still is also kept and sent to every window. A live one is only handed back, and whoever streams sends it to
    /// the window that has the hands.
    pub fn show(&self, frame: Frame) -> Option<Arc<Frame>> {
        self.publish(frame, None)
    }

    /// As [`Browser::show`]. A picture that says which tab it is `from` is shown only while that is the page's tab
    /// still: a still that comes after its tab was given up never takes the place of what the next tab showed.
    fn publish(&self, mut frame: Frame, from: Option<&str>) -> Option<Arc<Frame>> {
        let mut state = self.state();
        state.frames += 1;
        frame.n = state.frames;
        let page = state.pages.iter_mut().find(|p| p.site.name == frame.page)?;
        let left = from.is_some_and(|from| page.tab.as_ref().is_none_or(|tab| tab.id() != from));
        if left || !page.cover.shows(frame.generation) {
            return None;
        }
        let frame = Arc::new(frame);
        if !frame.live {
            (page.still, page.at, page.changed) = (Some(frame.clone()), Some(now()), false);
            let _ = self.changes.send(Change::Frame(frame.clone()));
            let _ = self.changes.send(Change::State(told(&state)));
        }
        Some(frame)
    }

    /// The page's tab, opened and loaded if this is the first time or the browser is a new one.
    pub async fn tab(&self, page: &str) -> Result<Tab, Refusal> {
        let _one_at_a_time = self.opening.lock().await;
        let (site, open) = self.see(page, |p| (p.site.clone(), p.tab.clone()))?;
        if let Some(tab) = open.filter(|tab| !tab.session().is_closed()) {
            return Ok(tab);
        }
        let setup = self.setup.get().ok_or(Refusal::Off)?;
        self.change(page, |p| (p.stage, p.tab, p.target) = (Stage::Loading, None, None))?;
        let made = self.make(page, &site, setup).await;
        if let Err(refusal) = &made {
            // Said here, while no other tab can be opened: a failure that is told later never stops a newer tab.
            let why = refusal.to_string();
            self.change(page, |p| p.stage = Stage::Stopped(why))?;
        }
        made
    }

    /// Asks the browser for a new tab and makes it the page's own.
    async fn make(&self, page: &str, site: &Site, setup: &Setup) -> Result<Tab, Refusal> {
        let session = self.life.session(self, setup).await.map_err(Refusal::Browser)?;
        let target = {
            let _asked = Creating::begin(&self.creating);
            let target = session.call("Target.createTarget", json!({"url": "about:blank"})).await?;
            if let Some(name) = target["targetId"].as_str() {
                // Before the wait is over, so that there is no moment at which the tab is nobody's.
                self.state().made.insert(name.to_owned());
            }
            target["targetId"].clone()
        };
        let loaded = self.load(page, site, &session, &target).await;
        if loaded.is_err() {
            // What could not be loaded is not left behind as a tab nobody knows of, nor as the page's.
            let _ = self.change(page, |p| {
                if target.as_str().is_some_and(|name| p.target.as_deref() == Some(name)) {
                    (p.tab, p.target) = (None, None);
                }
            });
            close(session, target);
        }
        loaded
    }

    /// Makes the new tab `target` the page's own: sized, kept on its way, and loaded.
    async fn load(&self, page: &str, site: &Site, session: &cdp::Session, target: &Value) -> Result<Tab, Refusal> {
        let attach = json!({"targetId": target, "flatten": true});
        let attached = session.call("Target.attachToTarget", attach).await?;
        let tab = session.tab(attached["sessionId"].as_str().ok_or(Refusal::Browser("it gave no tab".into()))?);
        // The page's own from here on, before anything watches it: whatever gives the tab up while it loads finds it.
        let name = target.as_str().map(str::to_owned);
        self.change(page, |p| (p.tab, p.target) = (Some(tab.clone()), name))?;
        let metrics = json!({"width": SIZE[0], "height": SIZE[1], "deviceScaleFactor": DENSITY, "mobile": false});
        tab.call("Emulation.setDeviceMetricsOverride", metrics).await?;
        // Part keep: the page goes nowhere before this has said where it may go.
        keep::install(self, &tab, site).await?;
        tab.call("Page.enable", json!({})).await?;
        let mut events = session.events();
        let went = tab.call("Page.navigate", json!({"url": site.url})).await?;
        if let Some(problem) = went["errorText"].as_str().filter(|text| !text.is_empty()) {
            return Err(Refusal::Browser(problem.to_owned()));
        }
        // A page that never finishes loading is shown as far as it has come.
        let _ = cdp::until(&mut events, LOAD, |event| tab.has(event) && event.method == "Page.loadEventFired").await;
        // The count is above what any earlier tab of this page had, whatever the browser told of its documents. Part
        // keep counts on from here, one for every new document of the page.
        let ours = self.change(page, |p| {
            let ours = p.has(&tab);
            if ours {
                (p.stage, p.document) = (Stage::Open, p.document + 1);
            }
            ours
        })?;
        // A tab that was given up while it loaded is not shown as open.
        ours.then_some(tab).ok_or(Refusal::Browser("it stopped working while it loaded".into()))
    }

    /// Ends the browser program and removes what it kept. The canvas calls this before it leaves.
    pub async fn end(&self) {
        self.change_all(|page| {
            page.cover.cover();
            (page.still, page.tab, page.target, page.stage, page.hands) = (None, None, None, Stage::Asleep, None);
        });
        self.life.end().await;
    }
}

/// Says for as long as it lives that the canvas waits for the name of a tab it asked for, however that wait ends.
struct Creating<'a>(&'a AtomicBool);

impl<'a> Creating<'a> {
    fn begin(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(flag)
    }
}

impl Drop for Creating<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Closes a tab without waiting for it.
fn close(session: cdp::Session, target: Value) {
    tokio::spawn(async move {
        drop(session.call_within("Target.closeTarget", json!({"targetId": target}), Duration::from_secs(3)).await);
    });
}

/// The state of all pages in one message.
fn told(state: &State) -> Arc<str> {
    let pages = state.pages.iter().map(|page| {
        let (stage, why) = match &page.stage {
            Stage::Asleep => ("asleep", None),
            Stage::Loading => ("loading", None),
            Stage::Open => ("open", None),
            Stage::Stopped(why) => ("stopped", Some(why.as_str())),
        };
        json!({
            "name": page.site.name, "generation": page.cover.generation, "covered": page.cover.covered,
            "stage": stage, "why": why, "at": page.at.filter(|_| page.still.is_some()), "changed": page.changed,
            "note": page.note, "hands": page.hands, "document": page.document,
        })
    });
    json!({"type": "pages", "pages": pages.collect::<Vec<_>>()}).to_string().into()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// Words nobody can guess, from the system.
fn secret() -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Reads base64 as the browser writes it. `None` for anything else.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=').as_bytes();
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    let (mut held, mut bits) = (0u32, 0);
    for &c in text {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = (held << 6) | u32::from(six);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
pub mod tests {
    use super::cdp::play::{Peer, played};
    use super::*;

    /// A browser that is on, with one page called `docs`, and the program a test plays.
    pub fn on() -> (Arc<Browser>, Peer) {
        let browser = Browser::new();
        let docs = site("docs=https://docs.example/start").unwrap();
        browser.start(Setup { program: "unused".into(), sites: vec![docs] }).unwrap();
        let (session, peer) = played();
        browser.life.play(session);
        (browser, peer)
    }

    /// A window that enrolled, and what it is sent.
    pub fn window(browser: &Browser) -> (Viewer, mpsc::Receiver<Out>) {
        let code = browser.mark().trim_start_matches("/#pages=").to_owned();
        browser.enrol(&code).unwrap()
    }

    /// Plays the browser through the opening of one tab, up to the picture.
    pub async fn opens(peer: &mut Peer, picture: &str) {
        let (id, asked) = peer.expect("Target.createTarget").await;
        assert_eq!(asked["url"], "about:blank");
        peer.reply(id, json!({"targetId": "target"})).await;
        let (id, _) = peer.expect("Target.attachToTarget").await;
        peer.reply(id, json!({"sessionId": "tab"})).await;
        let (id, _) = peer.expect("Emulation.setDeviceMetricsOverride").await;
        peer.reply(id, json!({})).await;
        // The rule that keeps the page on its way is in force before it goes anywhere.
        let (id, _) = peer.expect("Page.getFrameTree").await;
        peer.reply(id, json!({"frameTree": {"frame": {"id": "top", "url": "about:blank"}}})).await;
        let (id, _) = peer.expect("Target.getTargetInfo").await;
        peer.reply(id, json!({"targetInfo": {"targetId": "target", "type": "page"}})).await;
        let (id, _) = peer.expect("Page.enable").await;
        peer.reply(id, json!({})).await;
        let (id, asked) = peer.expect("Fetch.enable").await;
        assert_eq!(asked["patterns"][0]["resourceType"], "Document");
        peer.reply(id, json!({})).await;
        let (id, _) = peer.expect("Page.enable").await;
        peer.reply(id, json!({})).await;
        let (id, asked) = peer.expect("Page.navigate").await;
        assert_eq!(asked["url"], "https://docs.example/start");
        peer.reply(id, json!({"frameId": "f"})).await;
        peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
        shoots(peer, picture).await;
    }

    pub async fn shoots(peer: &mut Peer, picture: &str) {
        let (id, _) = peer.expect("Page.bringToFront").await;
        peer.reply(id, json!({})).await;
        let (id, _) = peer.expect("Page.captureScreenshot").await;
        peer.reply(id, json!({"data": picture})).await;
    }

    fn pages(out: Out) -> Value {
        let Out::Text(text) = out else { panic!("a picture where words were expected") };
        serde_json::from_str::<Value>(&text).unwrap()["pages"].take()
    }

    #[test]
    fn a_page_flag_names_a_page_and_where_it_may_go() {
        let docs = site("docs=https://docs.example/start, https://cdn.example:8443/x,https://docs.example").unwrap();
        assert_eq!((docs.name.as_str(), docs.url.as_str()), ("docs", "https://docs.example/start"));
        assert_eq!(docs.origins, ["https://docs.example", "https://cdn.example:8443"]);
        for wrong in ["docs", "=https://docs.example", "My Docs=https://docs.example", "docs=", "docs=nowhere"] {
            assert!(site(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_switch_is_taken_out_of_the_command_line() {
        let mut args = ["--page", "docs=https://docs.example", "--port", "9100", "--browser", "chrome", "--no-file"]
            .map(str::to_owned)
            .to_vec();
        let (program, sites) = arguments(&mut args).unwrap();
        assert_eq!((program, sites), (Some("chrome".into()), vec![site("docs=https://docs.example").unwrap()]));
        assert_eq!(args, ["--port", "9100", "--no-file"]);
        // Without the switch nothing is taken and nothing is on.
        assert_eq!(arguments(&mut args).unwrap(), (None, vec![]));
        assert!(arguments(&mut vec!["--browser".to_owned()]).is_err());
        assert!(arguments(&mut vec!["--page".to_owned(), "docs".to_owned()]).is_err());
    }

    #[test]
    fn the_switch_needs_a_browser_a_page_and_another_file_than_the_everyday_one() {
        let docs = || site("docs=https://docs.example").unwrap();
        assert!(setup(None, vec![], true).unwrap().is_none());
        assert!(setup(None, vec![docs()], false).is_err());
        assert!(setup(Some("chrome".into()), vec![], false).is_err());
        assert!(setup(Some("chrome".into()), vec![docs(), docs()], false).is_err());
        assert!(setup(Some("chrome".into()), vec![docs()], true).unwrap_err().to_string().contains("--no-file"));
        assert_eq!(setup(Some("chrome".into()), vec![docs()], false).unwrap().unwrap().sites, [docs()]);
    }

    #[test]
    fn without_the_switch_everything_is_refused() {
        let browser = Browser::new();
        assert!(!browser.on() && browser.mark().is_empty());
        assert!(browser.enrol("").is_none());
        assert_eq!(browser.cover(Who::Anyone, None), Err(Refusal::Off));
        assert_eq!(browser.see("docs", |_| ()), Err(Refusal::Off));
    }

    #[tokio::test]
    async fn only_a_window_with_the_code_is_let_in_and_only_such_a_window_reveals() {
        let (browser, _peer) = on();
        assert!(browser.enrol("").is_none() && browser.enrol("0000").is_none());
        assert!(browser.enrol(&"0".repeat(32)).is_none());
        assert_eq!(browser.reveal(Who::Anyone, "docs", None).await, Err(Refusal::NotEnrolled));
        assert_eq!(browser.hands(Who::Anyone, "docs", [0.0, 0.0], None).await.err(), Some(Refusal::NotEnrolled));
        // Covering takes nothing but a wish.
        assert_eq!(browser.cover(Who::Anyone, None), Ok(()));
        let (viewer, _own) = window(&browser);
        assert_eq!(
            browser.reveal(Who::Viewer(&viewer), "elsewhere", None).await,
            Err(Refusal::NoPage("elsewhere".into()))
        );
    }

    #[tokio::test]
    async fn a_covered_page_is_loaded_at_its_first_reveal_and_shows_one_still() {
        let (browser, mut peer) = on();
        let (viewer, _own) = window(&browser);
        let mut changes = browser.changes();
        assert_eq!(browser.see("docs", |p| (p.cover.covered, p.stage.clone())), Ok((true, Stage::Asleep)));
        // "cGFnZQ" is "page".
        let (revealed, ()) =
            tokio::join!(browser.reveal(Who::Viewer(&viewer), "docs", None), opens(&mut peer, "cGFnZQ=="));
        assert_eq!(revealed, Ok(()));
        let mut stills = Vec::new();
        while let Ok(change) = changes.try_recv() {
            if let Change::Frame(frame) = change {
                stills.push(frame);
            }
        }
        let [still] = &stills[..] else { panic!("{} stills", stills.len()) };
        assert_eq!((still.bytes.as_slice(), still.generation, still.live, still.size), (&b"page"[..], 0, false, SIZE));
        let told = pages(Out::Text(browser.told()));
        assert_eq!(
            (&told[0]["covered"], &told[0]["stage"], &told[0]["document"]),
            (&json!(false), &json!("open"), &json!(1))
        );
        assert!(told[0]["at"].is_u64());
        // The second reveal finds the tab open and only takes a new picture.
        let (again, ()) =
            tokio::join!(browser.reveal(Who::Viewer(&viewer), "docs", None), shoots(&mut peer, "cGFnZTI="));
        assert_eq!(again, Ok(()));
    }

    #[tokio::test]
    async fn a_still_that_comes_after_its_tab_was_given_up_is_not_shown() {
        let (browser, mut peer) = on();
        let (viewer, _own) = window(&browser);
        let (revealed, ()) =
            tokio::join!(browser.reveal(Who::Viewer(&viewer), "docs", None), opens(&mut peer, "cGFnZQ=="));
        assert_eq!(revealed, Ok(()));
        let (tab, first) = browser.see("docs", |p| (p.tab.clone().unwrap(), p.still.clone().unwrap().n)).unwrap();
        let given_up_meanwhile = async {
            let (id, _) = peer.expect("Page.bringToFront").await;
            peer.reply(id, json!({})).await;
            let (id, _) = peer.expect("Page.captureScreenshot").await;
            // The page has another tab by the time the picture of this one comes.
            browser.quietly("docs", |p| p.tab = None);
            peer.reply(id, json!({"data": "bGF0ZQ=="})).await;
        };
        let (late, ()) = tokio::join!(browser.still("docs", &tab), given_up_meanwhile);
        assert_eq!(late, Err(Refusal::Covered));
        assert_eq!(browser.see("docs", |p| p.still.clone().unwrap().n), Ok(first));
    }

    #[tokio::test]
    async fn a_picture_taken_before_the_cover_is_never_shown_after_it() {
        let (browser, mut peer) = on();
        let (viewer, _own) = window(&browser);
        let mut changes = browser.changes();
        let covers_meanwhile = async {
            let (id, _) = peer.expect("Target.createTarget").await;
            browser.cover(Who::Anyone, Some("docs")).unwrap();
            peer.reply(id, json!({"targetId": "target"})).await;
            let (id, _) = peer.expect("Target.attachToTarget").await;
            peer.reply(id, json!({"sessionId": "tab"})).await;
            // Everything up to the navigation is answered with something that suits each of them.
            loop {
                let command = peer.next().await.unwrap();
                peer.reply(command["id"].as_u64().unwrap(), json!({"frameTree": {"frame": {"id": "top"}}})).await;
                if command["method"] == "Page.navigate" {
                    break;
                }
            }
            peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
            shoots(&mut peer, "cGFnZQ==").await;
        };
        let (revealed, ()) = tokio::join!(browser.reveal(Who::Viewer(&viewer), "docs", None), covers_meanwhile);
        assert_eq!(revealed, Err(Refusal::Covered));
        while let Ok(change) = changes.try_recv() {
            assert!(matches!(change, Change::State(_)), "a picture got out");
        }
        let seen = browser.see("docs", |p| (p.cover, p.still.is_some(), p.stage.clone())).unwrap();
        assert_eq!(seen, (Cover { generation: 1, covered: true }, false, Stage::Open));
    }

    #[test]
    fn a_frame_travels_with_what_it_is_a_picture_of() {
        let frame = Frame {
            page: "docs".into(),
            generation: 3,
            document: 2,
            n: 9,
            size: SIZE,
            live: false,
            kind: "image/jpeg",
            bytes: vec![0xff, 0xd8, 0xff],
        };
        let packed = frame.packed();
        let length = u32::from_be_bytes(packed[..4].try_into().unwrap()) as usize;
        let header: Value = serde_json::from_slice(&packed[4..4 + length]).unwrap();
        assert_eq!(
            header,
            json!({"page": "docs", "generation": 3, "document": 2, "frame": 9, "size": [960, 600], "live": false, "kind": "image/jpeg"})
        );
        assert_eq!(&packed[4 + length..], [0xff, 0xd8, 0xff]);
    }

    #[test]
    fn base64_reads_what_a_browser_writes() {
        assert_eq!(unbase64("cGFnZQ==").as_deref(), Some(&b"page"[..]));
        assert_eq!(unbase64("cGFnZXM=").as_deref(), Some(&b"pages"[..]));
        assert_eq!(unbase64("+/8=").as_deref(), Some(&[0xfb, 0xff][..]));
        assert_eq!(unbase64("not base64!"), None);
    }
}
