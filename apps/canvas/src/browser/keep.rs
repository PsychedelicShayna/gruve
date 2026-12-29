//! Part keep: a page stays on its way. Its top may only go to the origins it was started with; popups are closed,
//! downloads and permissions are denied, and nothing makes a sound.
//!
//! skeleton: what the browser as a whole is started with and denied is here. The rule for a tab is the next step.

use serde_json::json;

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

/// Called for every new tab before it goes anywhere: installs the rule that keeps it on its way, and starts whatever
/// watches the tab from then on (requests that wait for an answer, new documents, a changed title, popups). The spine
/// navigates only after this returned `Ok`. skeleton: nothing yet.
pub async fn install(_browser: &Browser, _tab: &Tab, _site: &Site) -> Result<(), Problem> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::cdp::play::played;
    use crate::browser::launch;
    use crate::browser::tests::on;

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
}
