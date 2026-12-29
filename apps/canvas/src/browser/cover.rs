//! Part cover: hiding the pages, and never showing a picture from before that.
//!
//! Covered is the rule. A page starts covered, a window that comes in finds every page covered, and when the last
//! window has gone every page is covered again, so that nothing of a page stays in memory with nobody looking. Whether
//! a page is covered is one fact for the whole canvas and not one per window: a page that one window reveals is shown in
//! every window that was let in. That is why a window that comes in covers the pages for the others as well.
//!
//! Every cover begins a new generation. A picture carries the generation it was taken under, and [`Cover::shows`] lets
//! only the page's own generation through, so a picture from before a cover is shown nowhere, wherever it was by then.

use super::{Browser, Refusal, Stage, Viewer, hands};

/// Whether a page is hidden, and how often it has been. Every picture carries the generation it was taken under, and a
/// picture of an older generation is never shown, wherever it is by then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cover {
    pub generation: u64,
    pub covered: bool,
}

impl Default for Cover {
    /// Covered is the rule: every page starts so.
    fn default() -> Self {
        Self { generation: 0, covered: true }
    }
}

impl Cover {
    /// Hides it. Everything taken until now belongs to the past.
    pub fn cover(&mut self) {
        self.generation += 1;
        self.covered = true;
    }

    /// Whether a picture taken under `generation` may still be shown.
    pub fn shows(&self, generation: u64) -> bool {
        !self.covered && generation == self.generation
    }
}

/// What the act of covering does: to one page, or to all. The still is dropped with what the caption said about the
/// page, the hands are taken away, and every window hears it. Covering what is covered already still counts, so whatever is on its way is too old afterwards.
pub fn cover(browser: &Browser, page: Option<&str>) -> Result<(), Refusal> {
    if let Some(page) = page {
        browser.see(page, |_| ())?;
    }
    // Covered first: from here on no picture of these pages is shown, also none of the stream to the hands. Only then
    // are the hands taken away, which finds the page covered and so takes no still of it.
    browser.change_all(|p| {
        if page.is_none_or(|name| name == p.site.name) {
            p.cover.cover();
            // What the caption said beside the state was about what was shown, so it goes with it.
            (p.still, p.at, p.changed, p.note) = (None, None, false, None);
            // A page that had stopped may be tried again at the next reveal.
            if matches!(p.stage, Stage::Stopped(_)) {
                p.stage = Stage::Asleep;
            }
        }
    });
    hands::release(browser, page);
    Ok(())
}

/// The canvas has changed, by an edit, an undo or anything else. A page that is revealed and has no tile on it any more
/// is covered, with its still dropped and the hands taken away: nobody sees it any more, and a tile that is made for
/// it later starts covered like every other, not with what was shown before.
pub fn kept(browser: &Browser, stage: &crate::stage::Stage) {
    if !browser.on() {
        return;
    }
    let revealed: Vec<String> =
        browser.state().pages.iter().filter(|p| !p.cover.covered).map(|p| p.site.name.clone()).collect();
    for name in revealed.iter().filter(|name| !super::tile::holds(stage, name)) {
        let _ = cover(browser, Some(name));
    }
}

/// Another canvas was opened. Whatever was revealed was revealed on the one that is put away, so every page is covered,
/// also a page that has a tile on the canvas that comes.
pub fn put_away(browser: &Browser) {
    if browser.on() {
        let _ = cover(browser, None);
    }
}

/// A window has enrolled, for the first time or again after it lost its connection. It starts with every page covered,
/// and so do the others: whoever opens a window may not be who was looking before, and a page that stayed revealed for
/// one window would be shown in the new one at its next picture.
pub fn enrolled(browser: &Browser, viewer: &Viewer) {
    browser.heard.came(viewer.id());
    let _ = cover(browser, None);
}

/// A window has gone. While another one is still there the pages stay as they are for it. When it was the last, every
/// page is covered: nobody is looking, and the next window to come would cover them anyway.
pub fn left(browser: &Browser, viewer: &Viewer) {
    if browser.heard.went(viewer.id()) {
        let _ = cover(browser, None);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{on, window};
    use super::super::{Frame, SIZE};
    use super::*;

    #[test]
    fn every_page_starts_covered_and_a_cover_makes_older_pictures_too_old() {
        let mut cover = Cover::default();
        assert!(cover.covered && !cover.shows(0));
        cover.covered = false;
        assert!(cover.shows(0));
        cover.cover();
        assert_eq!(cover, Cover { generation: 1, covered: true });
        cover.covered = false;
        assert!(!cover.shows(0) && cover.shows(1));
    }

    #[tokio::test]
    async fn covering_drops_the_still_and_a_new_window_covers_everything() {
        let (browser, _peer) = on();
        browser.change("docs", |p| p.cover.covered = false).unwrap();
        let still = |generation| Frame {
            page: "docs".into(),
            generation,
            document: 1,
            n: 0,
            size: SIZE,
            live: false,
            kind: "image/jpeg",
            bytes: vec![1],
        };
        assert!(browser.show(still(0)).is_some());
        assert_eq!(browser.see("docs", |p| p.still.is_some()), Ok(true));
        let (viewer, _own) = window(&browser);
        enrolled(&browser, &viewer);
        assert_eq!(
            browser.see("docs", |p| (p.cover, p.still.is_some(), p.at)),
            Ok((Cover { generation: 1, covered: true }, false, None))
        );
        assert!(browser.show(still(0)).is_none() && browser.show(still(1)).is_none());
        assert_eq!(cover(&browser, Some("elsewhere")), Err(Refusal::NoPage("elsewhere".into())));
    }

    fn still(generation: u64) -> Frame {
        Frame {
            page: "docs".into(),
            generation,
            document: 1,
            n: 0,
            size: SIZE,
            live: false,
            kind: "image/jpeg",
            bytes: vec![1],
        }
    }

    /// A window that came through the door.
    fn comes(browser: &Browser) -> Viewer {
        let (viewer, _own) = window(browser);
        enrolled(browser, &viewer);
        viewer
    }

    #[tokio::test]
    async fn the_last_window_that_leaves_covers_everything() {
        let (browser, _peer) = on();
        let (first, second) = (comes(&browser), comes(&browser));
        browser.change("docs", |p| p.cover.covered = false).unwrap();
        let generation = browser.see("docs", |p| p.cover.generation).unwrap();
        assert!(browser.show(still(generation)).is_some());
        // Somebody is still looking: the page stays as it is for them.
        browser.leave(&first);
        assert_eq!(browser.see("docs", |p| (p.cover.covered, p.still.is_some())), Ok((false, true)));
        // Nobody is: nothing of the page stays in memory, and a picture on its way is too old.
        browser.leave(&second);
        assert_eq!(
            browser.see("docs", |p| (p.cover, p.still.is_some())),
            Ok((Cover { generation: generation + 1, covered: true }, false))
        );
        assert!(browser.show(still(generation)).is_none());
    }

    #[tokio::test]
    async fn a_window_that_comes_back_starts_covered() {
        let (browser, _peer) = on();
        let (stays, comes_back) = (comes(&browser), comes(&browser));
        browser.change("docs", |p| p.cover.covered = false).unwrap();
        let generation = browser.see("docs", |p| p.cover.generation).unwrap();
        assert!(browser.show(still(generation)).is_some());
        browser.leave(&comes_back);
        let again = comes(&browser);
        // What it is told first says covered, and no picture from before is shown to anyone any more.
        let told: serde_json::Value = serde_json::from_str(&browser.told()).unwrap();
        assert_eq!((&told["pages"][0]["covered"], &told["pages"][0]["at"]), (&true.into(), &serde_json::Value::Null));
        assert!(browser.show(still(generation)).is_none());
        // Leaving in any order ends covered, and a window that never came through the door counts as none.
        browser.change("docs", |p| p.cover.covered = false).unwrap();
        browser.leave(&stays);
        assert_eq!(browser.see("docs", |p| p.cover.covered), Ok(false));
        browser.leave(&again);
        assert_eq!(browser.see("docs", |p| p.cover.covered), Ok(true));
    }
}
