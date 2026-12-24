//! What a program asks of its proxy: a tunnel to an address, or one plain page.

/// Where a request wants to go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// A name or an address, without brackets.
    pub host: String,
    pub port: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    /// Everything behind it is encrypted, so nobody can look inside.
    Tunnel(Target),
    /// `head` is what the server gets, up to the empty line and with it.
    Plain { target: Target, head: String },
}

impl Request {
    pub fn target(&self) -> &Target {
        match self {
            Request::Tunnel(target) | Request::Plain { target, .. } => target,
        }
    }
}

fn read_target(authority: &str, usual_port: Option<u16>) -> Option<Target> {
    // An IPv6 address has colons of its own, so it stands in brackets.
    let (host, rest) = match authority.strip_prefix('[') {
        Some(rest) => rest.split_once(']')?,
        None => authority.split_at(authority.find(':').unwrap_or(authority.len())),
    };
    let port = match rest.strip_prefix(':') {
        Some(port) => port.parse().ok()?,
        None if rest.is_empty() => usual_port?,
        None => return None,
    };
    let is_name = |it: char| it.is_ascii_alphanumeric() || matches!(it, '.' | '-' | '_' | ':');
    (!host.is_empty() && host.chars().all(is_name)).then(|| Target {
        host: host.to_owned(),
        port,
    })
}

/// These are about the connection to the proxy, or say who the program is to it. The server gets a
/// connection for this one request, because a second one could want to go somewhere else.
fn is_for_proxy(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    name.starts_with("proxy-") || matches!(&*name, "connection" | "keep-alive" | "host")
}

/// Reads everything up to the empty line, without it.
pub fn read_request(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut words = lines.next()?.split(' ');
    let (method, address, version) = (words.next()?, words.next()?, words.next()?);
    if words.next().is_some() || !version.starts_with("HTTP/1.") {
        return None;
    }
    if method == "CONNECT" {
        return read_target(address, None).map(Request::Tunnel);
    }

    let (scheme, address) = address.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let end = address.find(['/', '?', '#']).unwrap_or(address.len());
    let (authority, path) = address.split_at(end);
    let target = read_target(authority, Some(80))?;

    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut head = format!("{method} {slash}{path} {version}\r\nHost: {authority}\r\n");
    for line in lines {
        let (name, _) = line.split_once(':')?;
        if !is_for_proxy(name) {
            head.push_str(line);
            head.push_str("\r\n");
        }
    }
    head.push_str("Connection: close\r\n\r\n");
    Some(Request::Plain { target, head })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to(host: &str, port: u16) -> Target {
        Target {
            host: host.to_owned(),
            port,
        }
    }

    #[test]
    fn a_tunnel_names_its_end() {
        for (address, target) in [
            ("example.org:443", Some(to("example.org", 443))),
            ("[2606:4700::1]:8443", Some(to("2606:4700::1", 8443))),
            ("example.org", None),
            (":443", None),
            ("example.org:99999", None),
            ("[::1]443", None),
            ("me@example.org:443", None),
            ("2606:4700::1:443", None),
        ] {
            let request = read_request(&format!("CONNECT {address} HTTP/1.1\r\nHost: x"));
            assert_eq!(request, target.map(Request::Tunnel), "{address}");
        }
    }

    #[test]
    fn a_page_is_asked_for_once_and_by_its_own_name() {
        let head = "GET http://example.org:81?q=1 HTTP/1.1\r\nHost: other.example\r\n\
                    Proxy-Authorization: Basic x\r\nAccept: */*\r\nconnection: keep-alive";
        let Some(Request::Plain { target, head }) = read_request(head) else {
            panic!("this is a page");
        };
        assert_eq!(target, to("example.org", 81));
        assert_eq!(
            head,
            "GET /?q=1 HTTP/1.1\r\nHost: example.org:81\r\nAccept: */*\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn anything_else_makes_no_sense() {
        for head in [
            "",
            "GET / HTTP/1.1",
            "GET https://example.org/ HTTP/1.1",
            "GET ftp://example.org/ HTTP/1.1",
            "GET http://me@example.org/ HTTP/1.1",
            "GET http://example.org/a b HTTP/1.1",
            "GET http://example.org/ HTTP/2",
            "GET http://example.org/ HTTP/1.1\r\nno name",
        ] {
            assert_eq!(read_request(head), None, "{head}");
        }
    }
}
