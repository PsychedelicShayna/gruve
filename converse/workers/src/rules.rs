//! What a scout may do. NeoPi asks before each call, and the answer comes from here.

use serde_json::Value;

/// The tools of NeoPi that a scout has.
pub const TOOLS: [&str; 2] = ["read", "web_search"];

const ONLY_PAGES: &str = "You can only read one address per call, and it has to begin with http:// \
     or https://. Files are closed to you.";
const NO_VIDEOS: &str = "Videos are closed to you, because reading one needs other programs. A \
     search can still tell you about it.";
/// NeoPi downloads and starts a program for their pages.
const VIDEOS: [&str; 3] = ["youtube.com", "youtu.be", "youtube-nocookie.com"];
const ONLY_PLAIN: &str = "This address has a sign in it that is not allowed. Write a comma as %2C, \
     a semicolon as %3B, a space as %20 and other signs in percent form as well, and read only one \
     address per call.";

/// NeoPi's `read` opens files, archives, databases and pages of its own under the same name as web
/// pages, and takes several of them in one text. So an address may have no sign that could begin
/// another one.
fn read_address(path: &str) -> Result<&str, &'static str> {
    let address = path.strip_prefix("https://");
    let Some(address) = address.or_else(|| path.strip_prefix("http://")) else {
        return Err(ONLY_PAGES);
    };

    let is_plain = |it: u8| it.is_ascii_alphanumeric() || b"-._~:/?#@!$&()+=%".contains(&it);
    if !address.bytes().all(is_plain) {
        return Err(ONLY_PLAIN);
    }

    let end = address.find(['/', '?', '#']).unwrap_or(address.len());
    let host = &address[..end];
    // Before an "@" stands a name to sign in with. That can hide where an address leads, and so can
    // a letter in percent form.
    if !host.starts_with(|it: char| it.is_ascii_alphanumeric()) || host.contains(['@', '%']) {
        return Err(ONLY_PAGES);
    }

    let name = host.split(':').next().unwrap_or_default();
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let mut parents = name.match_indices('.').map(|(dot, _)| &name[dot + 1..]);
    let is_video = |it: &str| VIDEOS.contains(&it);
    match is_video(&name) || parents.any(is_video) {
        true => Err(NO_VIDEOS),
        false => Ok(host),
    }
}

/// Something foreign, short enough for the bar.
fn shorten(text: &str) -> String {
    const MOST: usize = 80;
    let words = text.split(|it: char| it.is_whitespace() || it.is_control());
    let line = words.filter(|it| !it.is_empty()).collect::<Vec<_>>();
    let line = line.join(" ");
    match line.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// What the person sees while the call runs, or why it does not.
pub fn decide(tool: &str, arguments: &Value) -> Result<String, &'static str> {
    let is_alone = arguments.as_object().is_some_and(|it| it.len() == 1);
    match (
        tool,
        arguments["path"].as_str(),
        arguments["query"].as_str(),
    ) {
        ("read", Some(path), _) if is_alone => {
            read_address(path).map(|host| format!("Reading {}", shorten(host)))
        }
        ("web_search", _, Some(query)) => Ok(format!("Searching for {}", shorten(query))),
        _ => Err("This call makes no sense here."),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn it_reads_one_web_page_at_a_time() {
        for (path, host) in [
            ("https://example.org", "example.org"),
            ("http://example.org:8080/a?b=c#d", "example.org:8080"),
            (
                "https://en.wikipedia.org/wiki/Mercury_(planet)",
                "en.wikipedia.org",
            ),
            ("https://example.org/a%3Bb%2Cc:raw", "example.org"),
            (
                "https://web.archive.org/web/2020/https://example.org/",
                "web.archive.org",
            ),
        ] {
            let decided = decide("read", &json!({"path": path}));
            assert_eq!(decided, Ok(format!("Reading {host}")), "{path}");
        }
    }

    #[test]
    fn everything_else_stays_closed() {
        for path in [
            "",
            "/etc/passwd",
            "~/.ssh/config",
            "notes.txt",
            "file:///etc/passwd",
            "ssh://example.org/",
            "issue://1",
            "https:/etc/passwd",
            "https:///etc/passwd",
            " https://example.org",
            "HTTPS://example.org",
            "https://me@example.org/",
            "https://example.org;/etc/passwd",
            "https://example.org,/etc/passwd",
            "https://example.org /etc/passwd",
            "https://example.org\n/etc/passwd",
            "https://example.org/\"/etc/passwd\"",
            "https://example.org/'/etc/passwd'",
            "https://example.org/{a,b}",
            "https://example.org/*",
            "https://example.org/a|b",
            "https://example.org\\etc",
            "https://[::1]/",
            "https://exämple.org/",
        ] {
            assert!(decide("read", &json!({"path": path})).is_err(), "{path}");
        }
        for (tool, arguments) in [
            (
                "read",
                json!({"path": "https://example.org", "also": "/etc/passwd"}),
            ),
            ("read", json!({"path": ["https://example.org"]})),
            ("read", json!("https://example.org")),
            ("web_search", json!({})),
            (
                "bash",
                json!({"command": "ls", "path": "https://example.org", "query": "x"}),
            ),
        ] {
            assert!(decide(tool, &arguments).is_err(), "{tool} {arguments}");
        }
    }

    #[test]
    fn a_search_is_shown_in_one_line() {
        let arguments = json!({"query": "how to\nfold a map", "recency": "year"});
        let decided = decide("web_search", &arguments);
        assert_eq!(decided, Ok("Searching for how to fold a map".to_owned()));

        let decided = decide("web_search", &json!({"query": "é".repeat(81)}));
        let shown = format!("Searching for {}…", "é".repeat(80));
        assert_eq!(decided, Ok(shown));
    }

    #[test]
    fn videos_are_closed() {
        for host in [
            "youtube.com",
            "www.YouTube.com:443",
            "m.youtube.com.",
            "youtu.be",
        ] {
            let decided = decide(
                "read",
                &json!({"path": format!("https://{host}/watch?v=1")}),
            );
            assert_eq!(decided, Err(NO_VIDEOS), "{host}");
        }
        let hidden = json!({"path": "https://www.youtube%2Ecom/watch?v=1"});
        assert_eq!(decide("read", &hidden), Err(ONLY_PAGES));
        let other = json!({"path": "https://notyoutube.com/"});
        assert!(decide("read", &other).is_ok());
    }
}
