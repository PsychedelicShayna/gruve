//! Part cover: hiding the pages, and never showing a picture from before that.
//!
//! The spine built what is here so that one tile can be covered and revealed. The part makes it complete: every way a
//! window can come and go, the hands taken away, and the proof that no older picture is ever shown.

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

/// What the act of covering does: to one page, or to all. The still is dropped, the hands are taken away, and every
/// window hears it. Covering what is covered already still counts, so whatever is on its way is too old afterwards.
pub fn cover(browser: &Browser, page: Option<&str>) -> Result<(), Refusal> {
    if let Some(page) = page {
        browser.see(page, |_| ())?;
    }
    hands::release(browser, page);
    browser.change_all(|p| {
        if page.is_none_or(|name| name == p.site.name) {
            p.cover.cover();
            (p.still, p.at, p.changed) = (None, None, false);
            // A page that had stopped may be tried again at the next reveal.
            if matches!(p.stage, Stage::Stopped(_)) {
                p.stage = Stage::Asleep;
            }
        }
    });
    Ok(())
}

/// A window has enrolled, for the first time or again after it lost its connection. It starts with every page covered,
/// and so do the others: whoever opens a window may not be who was looking before.
pub fn enrolled(browser: &Browser, _viewer: &Viewer) {
    let _ = cover(browser, None);
}

/// A window has gone. skeleton: the part decides what that covers (the last window leaving covers everything).
pub fn left(_browser: &Browser, _viewer: &Viewer) {}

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
}
