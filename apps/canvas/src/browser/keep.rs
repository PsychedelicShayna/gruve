//! Part keep: a page stays on its way. Its top may only go to the origins it was started with; popups are closed,
//! downloads and permissions are denied, and nothing makes a sound.
//!
//! skeleton: `origin` and `listed` work, because the switch needs them. The rest is for the part.

use super::cdp::{Problem, Session, Tab};
use super::{Browser, Site};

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

/// More for the browser's command line. skeleton: nothing yet.
pub fn flags() -> Vec<String> {
    Vec::new()
}

/// Called once for every start of the browser program, before any tab exists: what the browser as a whole is denied.
/// skeleton: nothing yet.
pub async fn guard(_browser: &Browser, _session: &Session) -> Result<(), Problem> {
    Ok(())
}

/// Called for every new tab before it goes anywhere: installs the rule that keeps it on its way, and starts whatever
/// watches the tab from then on (requests that wait for an answer, new documents, a changed title, popups). The spine
/// navigates only after this returned `Ok`. skeleton: nothing yet.
pub async fn install(_browser: &Browser, _tab: &Tab, _site: &Site) -> Result<(), Problem> {
    Ok(())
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
}
