//! Part keep: a page stays on its way. Its top may only go to the origins it was started with; popups are closed,
//! downloads and permissions are denied, and nothing makes a sound.
//!
//! The rule is the browser's own: before a tab goes anywhere, every request for a document is made to wait for an
//! answer ([`install`]), and one task per tab gives the answers for as long as the tab lives. What the top of the page
//! asks for is let through only to a listed origin; what is embedded in it is free, because this keeps a page on its
//! way and does not confine it. A second look at where the top has arrived catches what the first could not see.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast::{Receiver, error::RecvError};

use super::cdp::{Event, Problem, Session, Tab};
use super::{Browser, Change, Site};

/// The origin of an address, as `scheme://host` or `scheme://host:port` in small letters, or `None` if it is no address
/// a page can open. A file has the origin `file://`, and so has every other file.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme == "file" {
        return Some("file://".into());
    }
    if !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    // A name and a password before the host say nothing about where it goes.
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host).to_ascii_lowercase();
    let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']');
    (!host.is_empty() && !host.starts_with(':') && host.chars().all(known)).then(|| format!("{scheme}://{host}"))
}

/// Whether the top of this page may be at `url`.
pub fn listed(site: &Site, url: &str) -> bool {
    origin(url).is_some_and(|origin| site.origins.contains(&origin))
}

/// More for the browser's command line: nothing of its own goes out in the background, nothing asks the person, no
/// new window opens, and it keeps quiet. Sound is muted by the spine's own arguments.
pub fn flags() -> Vec<String> {
    const FLAGS: [&str; 15] = [
        // What a browser does by itself: updates, sync, reports, checks, and registering with a push service.
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--disable-default-apps",
        "--disable-extensions",
        "--disable-domain-reliability",
        "--disable-client-side-phishing-detection",
        "--disable-breakpad",
        "--metrics-recording-only",
        "--no-pings",
        "--disable-features=Translate,MediaRouter,OptimizationHints,PushMessaging,InterestFeedContentSuggestions",
        // What a page may ask for: the person is never asked, so nothing is granted. What a page may know about is not
        // taken away from it (a page that finds no notifications at all may stop working): `guard` denies them.
        "--deny-permission-prompts",
        "--block-new-web-contents",
        "--autoplay-policy=user-gesture-required",
        // Its own noise: only what ends it.
        "--log-level=3",
    ];
    FLAGS.iter().map(|flag| (*flag).to_owned()).collect()
}

/// What no page of this browser gets, whatever it asks.
const DENIED: [&str; 11] = [
    "geolocation",
    "notifications",
    "camera",
    "microphone",
    "clipboard-read",
    "midi",
    "display-capture",
    "idle-detection",
    "local-fonts",
    "window-management",
    "persistent-storage",
];

/// Called once for every start of the browser program, before any tab exists: what the browser as a whole is denied.
/// Downloads have to be refused or the browser is not used. A permission this browser does not know by that name is
/// one it cannot grant either. It is also asked to tell of every new tab, which is how a popup is noticed.
pub async fn guard(_browser: &Browser, session: &Session) -> Result<(), Problem> {
    session.call("Browser.setDownloadBehavior", json!({"behavior": "deny"})).await?;
    for name in DENIED {
        let denied = json!({"permission": {"name": name}, "setting": "denied"});
        match session.call("Browser.setPermission", denied).await {
            Ok(_) | Err(Problem::Refused(_)) => {}
            Err(problem) => return Err(problem),
        }
    }
    session.call("Target.setDiscoverTargets", json!({"discover": true})).await?;
    Ok(())
}

/// Every request for a document waits for an answer, before it is sent.
fn rule() -> Value {
    json!({"patterns": [{"urlPattern": "*", "resourceType": "Document", "requestStage": "Request"}]})
}

/// How often the title of a page that shows a still is looked at. The browser does not tell of a title by itself, and
/// what would make it tell is a mark by which a site knows that it is led.
const LOOK: Duration = Duration::from_secs(5);

/// Called for every new tab before it goes anywhere: installs the rule that keeps it on its way, and starts the task
/// that watches the tab from then on (requests that wait for an answer, new documents, popups, questions) and the one
/// that looks at its title. It returns `Ok` only when the browser has confirmed the rule, and the spine navigates only
/// after that.
pub async fn install(browser: &Browser, tab: &Tab, site: &Site) -> Result<(), Problem> {
    // Listening starts first, so that nothing the rule makes the browser tell is missed.
    let events = tab.session().events();
    let tree = tab.call("Page.getFrameTree", json!({})).await?;
    let top =
        tree["frameTree"]["frame"]["id"].as_str().ok_or(Problem::Refused("the tab has no top".into()))?.to_owned();
    // The tab's name among all tabs, by which a popup names its opener. It can do without.
    let target = match tab.call("Target.getTargetInfo", json!({})).await {
        Ok(told) => told["targetInfo"]["targetId"].as_str().map(str::to_owned),
        Err(Problem::Refused(_)) => None,
        Err(problem) => return Err(problem),
    };
    tab.call("Page.enable", json!({})).await?;
    tab.call("Fetch.enable", rule()).await?;
    let watch = Watch { browser: browser.handle(), tab: tab.clone(), site: site.clone(), top, target };
    tokio::spawn(watch.run(events));
    let titles = Titles { browser: browser.handle(), tab: tab.clone(), page: site.name.clone(), seen: None };
    // A played browser is asked for a title only where a test looks itself: a look now and then, whenever a still
    // happens to be shown, would come between the commands every other test expects in their order.
    if cfg!(not(test)) {
        tokio::spawn(titles.run());
    }
    Ok(())
}

/// The page is not what the still shows any more: its title changed, or it shows another document. Only a still can be
/// older than the page, and telling the windows what they know already helps nobody.
fn differs(browser: &Browser, page: &str) {
    if browser.see(page, |page| page.still.is_some() && !page.changed) == Ok(true) {
        let _ = browser.change(page, |page| page.changed = true);
    }
}

/// Looks at the title of one tab while its page shows a still that nobody uses, and says when it is another than it
/// was at that still. The title stays in here: the canvas only learns that it changed.
struct Titles {
    browser: Arc<Browser>,
    tab: Tab,
    page: String,
    /// The still that was looked at last, by its time, and the title the page had then.
    seen: Option<(u64, String)>,
}

impl Titles {
    /// Looks at once when there is a new still, so that the title of that moment is the measure, and now and then
    /// after it.
    async fn run(mut self) {
        let (session, mut changes) = (self.tab.session().clone(), self.browser.changes());
        let mut now_and_then = tokio::time::interval_at(tokio::time::Instant::now() + LOOK, LOOK);
        now_and_then.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                change = changes.recv() => match change {
                    Ok(Change::Frame(frame)) if frame.page == self.page && !frame.live => {}
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                },
                _ = now_and_then.tick() => {}
                () = session.closed() => return,
            }
            // A tab the page has left is looked at no more.
            if self.browser.see(&self.page, |page| page.has(&self.tab)) != Ok(true) {
                return;
            }
            self.look().await;
        }
    }

    async fn look(&mut self) {
        let showing =
            |page: &super::Page| page.at.filter(|_| page.still.is_some() && !page.changed && page.hands.is_none());
        let Ok(Some(still)) = self.browser.see(&self.page, showing) else { return };
        let Ok(told) = self.tab.call("Target.getTargetInfo", json!({})).await else { return };
        let Some(title) = told["targetInfo"]["title"].as_str() else { return };
        match &self.seen {
            Some((seen, was)) if *seen == still => {
                if was != title {
                    differs(&self.browser, &self.page);
                }
            }
            _ => self.seen = Some((still, title.to_owned())),
        }
    }
}

/// When the browser says a live picture was taken, which tells the pictures of a tab apart. The number it sends with
/// each is the same for a whole stream.
pub(crate) fn taken(picture: &Value) -> Option<f64> {
    picture["metadata"]["timestamp"].as_f64()
}

/// How many live pictures back the watcher remembers the document of.
const CAST: usize = 64;

/// The task that keeps one tab on its way.
struct Watch {
    browser: Arc<Browser>,
    tab: Tab,
    site: Site,
    /// The frame that is the page itself. Everything else is embedded in it.
    top: String,
    target: Option<String>,
}

impl Watch {
    async fn run(mut self, mut events: Receiver<Arc<Event>>) {
        let session = self.tab.session().clone();
        loop {
            let event = tokio::select! {
                event = events.recv() => event,
                () = session.closed() => return,
            };
            match event {
                Ok(event) if self.tab.has(&event) && event.method == "Inspector.targetCrashed" => {
                    return self.give_up("it stopped working");
                }
                // A tab the page has left is closed, and has nothing left to keep on its way.
                Ok(_) if self.browser.see(&self.site.name, |page| page.has(&self.tab)) != Ok(true) => return,
                Ok(event) => self.hear(&event),
                // Something the browser told was lost, perhaps a request that waits for an answer or the news of
                // where the top went. Nothing here can say any more where the page is or that it stays on its way.
                Err(RecvError::Lagged(_)) => return self.give_up("it could not be kept on its way"),
                Err(RecvError::Closed) => return,
            }
        }
    }

    /// Never waits for the browser, so that the next request is not kept waiting by this one.
    fn hear(&mut self, event: &Event) {
        let params = &event.params;
        if self.tab.has(event) {
            match event.method.as_str() {
                "Fetch.requestPaused" => self.paused(params),
                "Page.frameNavigated" => self.arrived(&params["frame"]),
                "Page.screencastFrame" => self.pictured(taken(params)),
                "Page.javascriptDialogOpening" => {
                    // A question would hold the page for ever, because nobody sees it. Leaving is always allowed.
                    let accept = params["type"] == "beforeunload";
                    self.ask("Page.handleJavaScriptDialog", json!({"accept": accept}));
                }
                _ => {}
            }
        } else if event.tab.is_none() && event.method == "Target.targetCreated" {
            self.opened(&params["targetInfo"]);
        }
    }

    /// Sends a command to the tab without waiting for its answer.
    fn ask(&self, method: &'static str, params: Value) {
        let tab = self.tab.clone();
        tokio::spawn(async move { drop(tab.call(method, params).await) });
    }

    fn note(&self, note: Option<String>) {
        let _ = self.browser.change(&self.site.name, |page| page.note = note);
    }

    /// Why the page is still where it was.
    fn stayed(&self, url: &str) -> String {
        match origin(url) {
            Some(origin) => format!("stayed: {origin} is not listed"),
            None => "stayed: it may only go to an address on the web".to_owned(),
        }
    }

    /// A request for a document waits. Every one gets exactly one answer: on, or no.
    fn paused(&mut self, params: &Value) {
        let (request, url) = (&params["requestId"], params["request"]["url"].as_str().unwrap_or_default());
        let top = params["frameId"].as_str() == Some(&self.top);
        if top && !listed(&self.site, url) {
            // Given up, not failed: the page stays as it was, and no page of errors takes its place.
            self.note(Some(self.stayed(url)));
            self.ask("Fetch.failRequest", json!({"requestId": request, "errorReason": "Aborted"}));
        } else {
            self.ask("Fetch.continueRequest", json!({"requestId": request}));
        }
    }

    /// A live picture came. Which document it is of is noted here, where pictures and new documents come in the order
    /// the browser told them, for whoever sends the picture on.
    fn pictured(&self, taken: Option<f64>) {
        let Some(number) = taken else { return };
        self.browser.quietly(&self.site.name, |page| {
            if page.cast.len() >= CAST {
                page.cast.pop_front();
            }
            page.cast.push_back((number, page.document));
        });
    }

    /// A frame shows a new document. For the top that is a new document of the page, and the place to look once more
    /// at where it is.
    fn arrived(&mut self, frame: &Value) {
        if frame["parentId"].is_string() {
            return;
        }
        if let Some(id) = frame["id"].as_str() {
            self.top = id.to_owned();
        }
        let url = frame["url"].as_str().unwrap_or_default();
        // The browser's own page for an address that could not be reached is no place the page went to.
        let nowhere =
            frame["unreachableUrl"].is_string() || url.starts_with("about:") || url.starts_with("chrome-error:");
        let fine = nowhere || listed(&self.site, url);
        let stayed = (!fine).then(|| self.stayed(url));
        let _ = self.browser.change(&self.site.name, |page| {
            page.document += 1;
            if !fine {
                page.note = stayed;
            } else if !nowhere {
                page.note = None;
            }
        });
        if !fine {
            self.ask("Page.navigate", json!({"url": self.site.url}));
        }
        differs(&self.browser, &self.site.name);
    }

    /// A new tab that a page opened is closed again. Without the tab's own name every opened tab is this one's to
    /// close. A tab that names no opener is closed as well, unless it is one the canvas made itself: a link can be
    /// opened in a tab of its own without the page asking for it.
    fn opened(&mut self, info: &Value) {
        let Some(opened) = info["targetId"].as_str() else { return };
        if info["type"] != "page" {
            return;
        }
        match info["openerId"].as_str() {
            Some(opener) if self.target.as_deref().is_some_and(|target| target != opener) => return,
            Some(_) => self.note(Some("a new window was closed".to_owned())),
            None if self.browser.made(opened) || self.target.as_deref() == Some(opened) => return,
            None => {}
        }
        let (session, closes) = (self.tab.session().clone(), json!({"targetId": opened}));
        tokio::spawn(async move { drop(session.call("Target.closeTarget", closes).await) });
    }

    /// The tab cannot go on: it is closed with the hands taken away, the page stops and says why, and the next reveal
    /// opens a new tab behind a new rule. The rule is never let go of to get a tab going again, because that would
    /// let every waiting request through.
    fn give_up(&self, why: &str) {
        // Only if the tab is still the page's own, which `retire` looks at and acts on in one step.
        self.browser.retire(&self.site.name, &self.tab, why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_is_the_scheme_the_host_and_the_port() {
        assert_eq!(origin("https://Docs.Example/a/b?c#d").as_deref(), Some("https://docs.example"));
        assert_eq!(origin("http://127.0.0.1:8080").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(origin("https://someone:secret@docs.example/").as_deref(), Some("https://docs.example"));
        assert_eq!(origin("file:///tmp/page.html").as_deref(), Some("file://"));
        for none in ["docs.example", "javascript://x", "https://", "https://:80", "about:blank", "https://a b"] {
            assert_eq!(origin(none), None, "{none}");
        }
    }

    #[test]
    fn a_page_may_be_where_it_was_started_and_where_it_was_told() {
        let site = crate::browser::site("docs=https://docs.example/start,https://cdn.example").unwrap();
        assert!(listed(&site, "https://docs.example/other") && listed(&site, "https://cdn.example/x"));
        assert!(!listed(&site, "http://docs.example/") && !listed(&site, "https://docs.example.evil.example/"));
        assert!(!listed(&site, "https://docs.example:8443/") && !listed(&site, "about:blank"));
    }

    use crate::browser::cdp::play::{Peer, played};
    use crate::browser::tests::on;
    use crate::browser::{Frame, SIZE, Stage, launch};

    /// A browser with the page `docs`, a tab of it that is kept on its way, and the program that a test plays.
    async fn kept() -> (Arc<Browser>, Peer) {
        let (browser, _) = on();
        let (session, mut peer) = played();
        let (tab, site) = (session.tab("tab"), browser.see("docs", |page| page.site.clone()).unwrap());
        // As the spine does: the tab is the page's own before anything watches it.
        browser.change("docs", |page| (page.tab, page.target) = (Some(tab.clone()), Some("top".into()))).unwrap();
        let (installed, ()) = tokio::join!(install(&browser, &tab, &site), installs(&mut peer));
        assert_eq!(installed, Ok(()));
        // The look at the title, which `install` starts by itself only for a real browser.
        tokio::spawn(Titles { browser: browser.handle(), tab, page: site.name, seen: None }.run());
        (browser, peer)
    }

    /// Plays the browser through what `install` asks.
    async fn installs(peer: &mut Peer) {
        let (id, _) = peer.expect("Page.getFrameTree").await;
        peer.reply(id, json!({"frameTree": {"frame": {"id": "top", "url": "about:blank"}}})).await;
        let (id, _) = peer.expect("Target.getTargetInfo").await;
        peer.reply(id, json!({"targetInfo": {"targetId": "top", "type": "page", "title": "about:blank"}})).await;
        let (id, _) = peer.expect("Page.enable").await;
        peer.reply(id, json!({})).await;
        let (id, asked) = peer.expect("Fetch.enable").await;
        assert_eq!(asked, rule());
        peer.reply(id, json!({})).await;
    }

    async fn pauses(peer: &mut Peer, request: &str, frame: &str, url: &str) {
        let paused =
            json!({"requestId": request, "frameId": frame, "resourceType": "Document", "request": {"url": url}});
        peer.event(Some("tab"), "Fetch.requestPaused", paused).await;
    }

    /// The next command, which has to be this one for this request.
    async fn answers(peer: &mut Peer, method: &str, request: &str) -> Value {
        let (id, asked) = peer.expect(method).await;
        assert_eq!(asked["requestId"], request);
        peer.reply(id, json!({})).await;
        asked
    }

    /// Returns when everything told before has been heard: the watcher hears in order, and this is answered last.
    async fn heard(peer: &mut Peer) {
        pauses(peer, "last", "embedded", "https://docs.example/").await;
        answers(peer, "Fetch.continueRequest", "last").await;
    }

    fn note(browser: &Browser) -> Option<String> {
        browser.see("docs", |page| page.note.clone()).unwrap()
    }

    #[tokio::test]
    async fn a_tab_goes_nowhere_before_the_browser_has_confirmed_the_rule() {
        let (browser, mut peer) = on();
        let plays = async {
            let (id, _) = peer.expect("Target.createTarget").await;
            peer.reply(id, json!({"targetId": "top"})).await;
            let (id, _) = peer.expect("Target.attachToTarget").await;
            peer.reply(id, json!({"sessionId": "tab"})).await;
            let (id, _) = peer.expect("Emulation.setDeviceMetricsOverride").await;
            peer.reply(id, json!({})).await;
            for (method, answer) in [
                ("Page.getFrameTree", json!({"frameTree": {"frame": {"id": "top"}}})),
                ("Target.getTargetInfo", json!({"targetInfo": {"targetId": "top"}})),
                ("Page.enable", json!({})),
            ] {
                let (id, _) = peer.expect(method).await;
                peer.reply(id, answer).await;
            }
            let (rule, _) = peer.expect("Fetch.enable").await;
            // As long as the browser has not said that the rule holds, nothing more is asked of it.
            let meanwhile = tokio::time::timeout(Duration::from_millis(60), peer.next()).await;
            assert!(meanwhile.is_err(), "asked before the rule held: {meanwhile:?}");
            peer.reply(rule, json!({})).await;
            let (id, _) = peer.expect("Page.enable").await;
            peer.reply(id, json!({})).await;
            let (id, asked) = peer.expect("Page.navigate").await;
            assert_eq!(asked["url"], "https://docs.example/start");
            peer.reply(id, json!({"frameId": "top"})).await;
            peer.event(Some("tab"), "Page.loadEventFired", json!({})).await;
        };
        let (tab, ()) = tokio::join!(browser.tab("docs"), plays);
        assert_eq!(tab.map(|tab| tab.id().to_owned()), Ok("tab".to_owned()));
    }

    #[tokio::test]
    async fn a_tab_whose_rule_is_refused_goes_nowhere() {
        let (browser, _) = on();
        let (session, mut peer) = played();
        let (tab, site) = (session.tab("tab"), browser.see("docs", |page| page.site.clone()).unwrap());
        let plays = async {
            let (id, _) = peer.expect("Page.getFrameTree").await;
            peer.reply(id, json!({"frameTree": {"frame": {"id": "top"}}})).await;
            let (id, _) = peer.expect("Target.getTargetInfo").await;
            peer.send(json!({"id": id, "error": {"message": "Not here"}})).await;
            // It can do without its name among the tabs, but not without the rule.
            let (id, _) = peer.expect("Page.enable").await;
            peer.reply(id, json!({})).await;
            let (id, _) = peer.expect("Fetch.enable").await;
            peer.send(json!({"id": id, "error": {"message": "No such thing"}})).await;
        };
        let (installed, ()) = tokio::join!(install(&browser, &tab, &site), plays);
        assert_eq!(installed, Err(Problem::Refused("No such thing".into())));
    }

    #[tokio::test]
    async fn a_chain_of_redirects_ends_where_the_list_ends_and_the_caption_says_so() {
        let (browser, mut peer) = kept().await;
        pauses(&mut peer, "1", "top", "https://docs.example/start").await;
        answers(&mut peer, "Fetch.continueRequest", "1").await;
        // The same request, sent on by the server, waits again at every step.
        pauses(&mut peer, "1", "top", "https://DOCS.example/moved").await;
        answers(&mut peer, "Fetch.continueRequest", "1").await;
        assert_eq!(note(&browser), None);
        pauses(&mut peer, "1", "top", "https://elsewhere.example/landing?from=docs").await;
        let failed = answers(&mut peer, "Fetch.failRequest", "1").await;
        assert_eq!(failed["errorReason"], "Aborted");
        assert_eq!(note(&browser).as_deref(), Some("stayed: https://elsewhere.example is not listed"));
        // Another port and another scheme are other origins, and what is no address on the web is none at all.
        for (request, url) in [("2", "https://docs.example:8443/"), ("3", "http://docs.example/"), ("4", "ftp://x/")] {
            pauses(&mut peer, request, "top", url).await;
            answers(&mut peer, "Fetch.failRequest", request).await;
        }
        assert_eq!(note(&browser).as_deref(), Some("stayed: it may only go to an address on the web"));
    }

    #[tokio::test]
    async fn what_is_embedded_is_free_and_every_waiting_request_is_answered_once() {
        let (browser, mut peer) = kept().await;
        pauses(&mut peer, "a", "embedded", "https://elsewhere.example/widget").await;
        pauses(&mut peer, "b", "top", "https://docs.example/next").await;
        pauses(&mut peer, "c", "top", "https://elsewhere.example/").await;
        let mut answered = Vec::new();
        for _ in 0..3 {
            let command = peer.next().await.unwrap();
            let (method, request) =
                (command["method"].as_str().unwrap(), command["params"]["requestId"].as_str().unwrap());
            answered.push(format!("{request} {method}"));
        }
        answered.sort();
        assert_eq!(answered, ["a Fetch.continueRequest", "b Fetch.continueRequest", "c Fetch.failRequest"]);
        // Nothing was answered twice: the next command is the answer to the next request.
        heard(&mut peer).await;
        assert_eq!(note(&browser).as_deref(), Some("stayed: https://elsewhere.example is not listed"));
    }

    #[tokio::test]
    async fn a_popup_is_closed_and_the_tab_of_another_page_is_left_alone() {
        let (browser, mut peer) = kept().await;
        let created = |id: &str, opener: Option<&str>| {
            let mut info = json!({"targetId": id, "type": "page", "url": "https://elsewhere.example/"});
            if let Some(opener) = opener {
                info["openerId"] = json!(opener);
            }
            json!({"targetInfo": info})
        };
        // A popup of another page is for that page's watcher.
        peer.event(None, "Target.targetCreated", created("theirs", Some("second"))).await;
        heard(&mut peer).await;
        assert_eq!(note(&browser), None);
        // A tab that names no opener, as a link opened in a tab of its own, is closed too. The canvas's own tabs have
        // none either, and are known by their names.
        peer.event(None, "Target.targetCreated", created("beside", None)).await;
        let (id, asked) = peer.expect("Target.closeTarget").await;
        assert_eq!(asked, json!({"targetId": "beside"}));
        peer.reply(id, json!({"success": true})).await;
        // A tab the canvas made is left alone whenever a watcher comes by the news of it, also long after it was made.
        browser.state().made.insert("second".into());
        peer.event(None, "Target.targetCreated", created("second", None)).await;
        heard(&mut peer).await;
        // While the canvas waits for the name of a tab it asked for, a new tab may be that one.
        {
            let _asked = crate::browser::Creating::begin(&browser.creating);
            peer.event(None, "Target.targetCreated", created("third", None)).await;
            heard(&mut peer).await;
        }
        // While a page of the canvas loads, which can take long, a tab from elsewhere is closed all the same.
        {
            let _loading = browser.opening.lock().await;
            peer.event(None, "Target.targetCreated", created("stray", None)).await;
            let (id, asked) = peer.expect("Target.closeTarget").await;
            assert_eq!(asked, json!({"targetId": "stray"}));
            peer.reply(id, json!({"success": true})).await;
        }
        peer.event(None, "Target.targetCreated", created("popup", Some("top"))).await;
        let (id, asked) = peer.expect("Target.closeTarget").await;
        assert_eq!(asked, json!({"targetId": "popup"}));
        peer.reply(id, json!({"success": true})).await;
        assert_eq!(note(&browser).as_deref(), Some("a new window was closed"));
    }

    fn still() -> Frame {
        Frame {
            page: "docs".into(),
            generation: 0,
            document: 1,
            n: 0,
            size: SIZE,
            live: false,
            kind: "image/jpeg",
            bytes: Vec::new(),
        }
    }

    #[tokio::test]
    async fn new_documents_of_the_top_are_counted_and_one_that_is_newer_than_the_still_is_told() {
        let (browser, mut peer) = kept().await;
        let seen = |browser: &Browser| browser.see("docs", |page| (page.document, page.changed)).unwrap();
        let top = |url: &str| json!({"frame": {"id": "top", "url": url}});
        // Before there is a still, nothing can differ from it. What is embedded is no document of the page.
        peer.event(Some("tab"), "Page.frameNavigated", top("https://docs.example/start")).await;
        let embedded = json!({"frame": {"id": "embedded", "parentId": "top", "url": "https://elsewhere.example/"}});
        peer.event(Some("tab"), "Page.frameNavigated", embedded).await;
        heard(&mut peer).await;
        assert_eq!(seen(&browser), (1, false));
        browser.change("docs", |page| page.cover.covered = false).unwrap();
        assert!(browser.show(still()).is_some());
        // The still is the moment at which the title is asked for, to have its measure.
        let (id, _) = peer.expect("Target.getTargetInfo").await;
        peer.reply(id, json!({"targetInfo": {"targetId": "top", "title": "Budget"}})).await;
        browser
            .change("docs", |page| page.note = Some("stayed: https://elsewhere.example is not listed".into()))
            .unwrap();
        // The next document is not what the still shows, and it clears what the caption said about the last one.
        peer.event(Some("tab"), "Page.frameNavigated", top("https://docs.example/next")).await;
        heard(&mut peer).await;
        assert_eq!((seen(&browser), note(&browser)), ((2, true), None));
    }

    #[tokio::test]
    async fn a_title_that_is_another_than_at_the_still_is_told_and_the_title_itself_never() {
        let (browser, _) = on();
        let (session, mut peer) = played();
        let mut titles = Titles { browser: browser.handle(), tab: session.tab("tab"), page: "docs".into(), seen: None };
        let changed = |browser: &Browser| browser.see("docs", |page| page.changed).unwrap();
        // Nothing is asked about a page that shows no still: covered, or in somebody's hands.
        titles.look().await;
        browser.change("docs", |page| page.cover.covered = false).unwrap();
        assert!(browser.show(still()).is_some());
        browser.change("docs", |page| page.hands = Some(1)).unwrap();
        titles.look().await;
        browser.change("docs", |page| page.hands = None).unwrap();
        for (title, differs) in [("Budget", false), ("Budget", false), ("Budget (2)", true)] {
            let plays = async {
                let (id, _) = peer.expect("Target.getTargetInfo").await;
                peer.reply(id, json!({"targetInfo": {"targetId": "top", "title": title}})).await;
            };
            tokio::join!(titles.look(), plays);
            assert_eq!(changed(&browser), differs, "{title}");
        }
        assert!(!browser.told().contains("Budget"));
        // Once it is told, nothing more is asked until there is a new still, and that one is the measure from then on.
        titles.look().await;
        tokio::time::sleep(Duration::from_millis(2)).await;
        assert!(browser.show(still()).is_some());
        let plays = async {
            let (id, _) = peer.expect("Target.getTargetInfo").await;
            peer.reply(id, json!({"targetInfo": {"targetId": "top", "title": "Budget (2)"}})).await;
        };
        tokio::join!(titles.look(), plays);
        assert!(!changed(&browser));
        drop(peer);
        assert_eq!(session.call("Anything", json!({})).await, Err(Problem::Closed));
    }

    #[tokio::test]
    async fn a_top_that_arrives_where_it_may_not_be_is_sent_home() {
        let (browser, mut peer) = kept().await;
        // The browser's page for an address that could not be reached is no arrival.
        let gone =
            json!({"id": "top", "url": "chrome-error://chromewebdata/", "unreachableUrl": "https://docs.example/gone"});
        let failed = json!({"frame": gone});
        peer.event(Some("tab"), "Page.frameNavigated", failed).await;
        heard(&mut peer).await;
        assert_eq!(note(&browser), None);
        let arrived = json!({"frame": {"id": "other-top", "url": "https://elsewhere.example/"}});
        peer.event(Some("tab"), "Page.frameNavigated", arrived).await;
        let (id, asked) = peer.expect("Page.navigate").await;
        assert_eq!(asked, json!({"url": "https://docs.example/start"}));
        peer.reply(id, json!({})).await;
        assert_eq!(note(&browser).as_deref(), Some("stayed: https://elsewhere.example is not listed"));
        // The top is known by its new name from then on.
        pauses(&mut peer, "9", "other-top", "https://elsewhere.example/again").await;
        answers(&mut peer, "Fetch.failRequest", "9").await;
    }

    #[tokio::test]
    async fn a_question_of_the_page_never_holds_it() {
        let (_browser, mut peer) = kept().await;
        for (kind, accepted) in [("alert", false), ("confirm", false), ("prompt", false), ("beforeunload", true)] {
            let opening = json!({"type": kind, "message": "Confirm"});
            peer.event(Some("tab"), "Page.javascriptDialogOpening", opening).await;
            let (id, asked) = peer.expect("Page.handleJavaScriptDialog").await;
            assert_eq!(asked, json!({"accept": accepted}), "{kind}");
            peer.reply(id, json!({})).await;
        }
    }

    #[tokio::test]
    async fn the_browser_as_a_whole_is_denied_downloads_and_permissions() {
        let (browser, _) = on();
        let (session, mut peer) = played();
        let plays = async {
            let (id, asked) = peer.expect("Browser.setDownloadBehavior").await;
            assert_eq!(asked, json!({"behavior": "deny"}));
            peer.reply(id, json!({})).await;
            let mut denied = Vec::new();
            for n in 0..DENIED.len() {
                let (id, asked) = peer.expect("Browser.setPermission").await;
                assert_eq!(asked["setting"], "denied");
                denied.push(asked["permission"]["name"].as_str().unwrap().to_owned());
                // A browser that does not know one of the names is still a browser to use.
                match n {
                    1 => peer.send(json!({"id": id, "error": {"message": "Unknown permission"}})).await,
                    _ => peer.reply(id, json!({})).await,
                }
            }
            assert_eq!(denied, DENIED);
            let (id, asked) = peer.expect("Target.setDiscoverTargets").await;
            assert_eq!(asked, json!({"discover": true}));
            peer.reply(id, json!({})).await;
        };
        let (guarded, ()) = tokio::join!(guard(&browser, &session), plays);
        assert_eq!(guarded, Ok(()));
        for wanted in ["camera", "microphone", "geolocation", "notifications", "clipboard-read"] {
            assert!(DENIED.contains(&wanted), "{wanted}");
        }
    }

    #[tokio::test]
    async fn a_browser_that_does_not_refuse_downloads_is_not_used() {
        let (browser, _) = on();
        let (session, mut peer) = played();
        let plays = async {
            let (id, _) = peer.expect("Browser.setDownloadBehavior").await;
            peer.send(json!({"id": id, "error": {"message": "Not supported"}})).await;
        };
        let (guarded, ()) = tokio::join!(guard(&browser, &session), plays);
        assert_eq!(guarded, Err(Problem::Refused("Not supported".into())));
    }

    #[test]
    fn the_browser_is_started_quiet_and_without_business_of_its_own() {
        let flags = flags();
        for wanted in [
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--deny-permission-prompts",
            "--block-new-web-contents",
            "--log-level=3",
        ] {
            assert!(flags.iter().any(|flag| flag == wanted), "{wanted}");
        }
        let opens_something = |flag: &String| {
            ["--remote-debugging", "--user-data-dir", "--enable-", "--disable-web-security", "--no-sandbox"]
                .iter()
                .any(|start| flag.starts_with(start))
        };
        assert!(flags.iter().all(|flag| flag.starts_with("--") && !opens_something(flag)));
        // They are on the command line with the spine's own, sound is off, and the address stays last.
        let arguments = launch::arguments(std::path::Path::new("/tmp/fresh"));
        assert!(flags.iter().all(|flag| arguments.contains(flag)));
        assert!(arguments.contains(&"--mute-audio".to_owned()));
        assert_eq!(arguments.last().map(String::as_str), Some("about:blank"));
    }

    #[tokio::test]
    async fn a_tab_that_stopped_working_is_closed_and_the_page_says_so() {
        let (browser, _) = on();
        let (session, mut peer) = played();
        let (tab, site) = (session.tab("tab"), browser.see("docs", |page| page.site.clone()).unwrap());
        browser.change("docs", |page| (page.tab, page.target) = (Some(tab.clone()), Some("top".into()))).unwrap();
        let (installed, ()) = tokio::join!(install(&browser, &tab, &site), installs(&mut peer));
        assert_eq!(installed, Ok(()));
        peer.event(Some("tab"), "Inspector.targetCrashed", json!({})).await;
        let (id, asked) = peer.expect("Target.closeTarget").await;
        assert_eq!(asked, json!({"targetId": "top"}));
        peer.reply(id, json!({"success": true})).await;
        // The next reveal finds no tab and opens a new one.
        let seen = browser.see("docs", |page| (page.stage.clone(), page.has(&tab))).unwrap();
        assert_eq!(seen, (Stage::Stopped("it stopped working".into()), false));
    }
}
