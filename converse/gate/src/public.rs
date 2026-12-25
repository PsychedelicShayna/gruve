//! Which addresses belong to the public Internet. In doubt an address does not: a few that are
//! reserved for special services are public in truth and closed here.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [first, second, third, _] = address.octets();
    let is_special = match first {
        // This network, and everything from 224 on: groups, reserved, everybody.
        0 | 224.. => true,
        // Between a provider and its customers. Tailscale uses it too.
        100 => (64..128).contains(&second),
        // For the protocols themselves, and old relays.
        192 => second == 0 && third == 0 || second == 88 && third == 99,
        // For measuring networks.
        198 => second == 18 || second == 19,
        _ => false,
    };
    !(is_special
        || address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_documentation())
}

/// Only 2000::/3 is given out for the Internet. Parts of it carry an IPv4 address or lead through a
/// tunnel, and nobody can tell where those end.
fn is_public_v6(address: Ipv6Addr) -> bool {
    let [first, second, ..] = address.segments();
    let is_given_out = (0x2000..0x4000).contains(&first);
    let is_special = match first {
        // Teredo and other special uses, and documentation.
        0x2001 => second < 0x200 || second == 0xdb8,
        // 6to4, and documentation.
        0x2002 | 0x3fff => true,
        _ => false,
    };
    is_given_out && !is_special
}

pub fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

/// Whether a public address leads back to this PC or into its own network, where every device can
/// have a public IPv6 address. A provider gives a home up to as many of them as share three groups,
/// and a network for guests can have another fourth one.
pub fn is_at_home(own: IpAddr, other: IpAddr) -> bool {
    match (own.to_canonical(), other.to_canonical()) {
        (IpAddr::V6(own), IpAddr::V6(other)) => own.segments()[..3] == other.segments()[..3],
        (own, other) => own == other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_internet_is_public() {
        for address in [
            "1.1.1.1",
            "100.63.0.1",
            "100.128.0.1",
            "172.32.0.1",
            "192.0.1.1",
            "223.255.255.1",
            "2606:4700:4700::1111",
            "2a00:1450:4001::1",
            "::ffff:1.1.1.1",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.1",
            "100.64.0.1",
            "100.127.255.255",
            "127.0.0.1",
            "127.8.9.1",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.51.100.1",
            "224.0.0.251",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::127.0.0.1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.1.1",
            "64:ff9b::7f00:1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:1::1",
            "3fff::1",
            "fc00::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn a_neighbour_is_at_home() {
        let is_at_home = |own: &str, other: &str| {
            super::is_at_home(own.parse().unwrap(), other.parse().unwrap())
        };
        assert!(is_at_home("2a00:1:2:3::5", "2a00:1:2:3:9::1"));
        assert!(is_at_home("2a00:1:2:3::5", "2a00:1:2:4::5"));
        assert!(!is_at_home("2a00:1:2:3::5", "2a00:1:3:3::5"));
        assert!(is_at_home("5.6.7.8", "5.6.7.8"));
        assert!(is_at_home("5.6.7.8", "::ffff:5.6.7.8"));
        assert!(!is_at_home("::ffff:192.168.1.2", "::ffff:5.6.7.8"));
        assert!(!is_at_home("192.168.1.2", "5.6.7.8"));
    }
}
