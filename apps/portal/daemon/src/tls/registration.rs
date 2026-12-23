//! Pair into a configured registry without handing secrets to the host.
use super::{Credentials, Offer, Outcome};
use crate::phones::{self, IssueError, Registry};
use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::num::NonZeroU16;

/// The host supplies its validated listener configuration and the same bounded
/// source check as the input service. Only exact, unicast routes are eligible.
pub struct InputRoute<'a> {
    pub listeners: &'a [SocketAddr],
    pub allows: &'a dyn Fn(IpAddr) -> bool,
    pub shared_token: &'a str,
}

fn unicast(addr: SocketAddr) -> Option<IpAddr> {
    if let SocketAddr::V6(v6) = addr
        && v6.scope_id() != 0
    {
        return None;
    }
    let ip = addr.ip().to_canonical();
    (!ip.is_unspecified() && !ip.is_multicast()).then_some(ip)
}

impl InputRoute<'_> {
    fn port(&self, local: SocketAddr, peer: SocketAddr) -> Option<NonZeroU16> {
        let ip = unicast(local)?;
        let listener = self.listeners.iter().find(|l| unicast(**l) == Some(ip))?;
        let port = NonZeroU16::new(listener.port())?;
        (self.allows)(unicast(peer)?).then_some(port)
    }
}

pub struct Registration<'a> {
    pub registry: &'a Registry,
    pub name: &'a str,
    pub audio_port: NonZeroU16,
    pub shared_audio: &'a str,
    pub input: Option<InputRoute<'a>>,
}

/// A missing receipt does not undo a published entry. Reconcile by public ID.
/// A storage error can itself carry an ID if directory sync failed.
#[derive(Debug)]
pub enum Enrollment {
    Rejected,
    Failed(IssueError),
    Unconfirmed { id: String },
    Confirmed { id: String, input: bool },
}

impl Offer {
    /// The host owns admission, expiry and cancellation of the listening loop.
    /// Invoke on a worker since committing the roster can block on storage.
    pub fn register(&self, socket: TcpStream, config: &Registration<'_>) -> io::Result<Enrollment> {
        let mut result = Enrollment::Rejected;
        let outcome = self.serve(socket, |local, peer| {
            let input = config.input.as_ref().and_then(|route| {
                route
                    .port(local, peer)
                    .map(|port| (port, route.shared_token))
            });
            let issued = config
                .registry
                .managed_path()
                .ok_or(IssueError::Registry(phones::RegistryError::Unavailable))
                .and_then(|path| {
                    phones::issue(path, config.name, config.shared_audio, input.map(|i| i.1))
                });
            let phone = match issued {
                Ok(phone) => phone,
                Err(error) => {
                    result = Enrollment::Failed(error);
                    return None;
                }
            };
            result = Enrollment::Confirmed {
                id: phone.id,
                input: phone.input.is_some(),
            };
            Some(Credentials {
                port: config.audio_port,
                token: phone.audio,
                input: input.map(|i| i.0).zip(phone.input),
            })
        })?;
        Ok(match result {
            Enrollment::Confirmed { id, .. } if outcome != Outcome::Confirmed => {
                Enrollment::Unconfirmed { id }
            }
            other => other,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_both_the_peer_and_an_exact_listener() {
        let route = InputRoute {
            listeners: &[
                "0.0.0.0:42".parse().unwrap(),
                "127.0.0.1:43".parse().unwrap(),
            ],
            allows: &|ip| ip == IpAddr::from([127, 0, 0, 1]),
            shared_token: "fixture",
        };
        let ip = |s: &str| s.parse().unwrap();
        let local = ip("[::ffff:127.0.0.1]:80");
        let other = ip("127.0.0.2:80");
        assert_eq!(route.port(local, local), NonZeroU16::new(43));
        assert_eq!(route.port(local, other), None);
        assert_eq!(route.port(other, local), None);
        assert_eq!(route.port(ip("0.0.0.0:80"), local), None);
    }
}
