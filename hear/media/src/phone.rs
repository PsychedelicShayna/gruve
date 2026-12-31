//! A phone exception is tied to the listener's actual capture links.
//! A default-device label or a second application using a phone is insufficient.
use pipewire::{registry::GlobalObject, spa::utils::dict::DictRef, types::ObjectType};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use crate::meter::Links;

#[derive(Default, Clone)]
pub struct PhoneRoute(Arc<AtomicU64>);

impl PhoneRoute {
    /// An odd generation means there is one current, verified phone route.
    /// A disconnection revokes every older generation, even after reconnect.
    pub fn generation(&self) -> Option<u64> {
        let value = self.0.load(Ordering::Acquire);
        (value % 2 == 1).then_some(value)
    }

    fn set(&self, active: bool) {
        if active != self.generation().is_some() {
            self.0.fetch_add(1, Ordering::Release);
        }
    }
}

fn parent(pid: u32, names: &[&str]) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .map(str::trim)
    };
    names.contains(&field("Name:")?).then_some(())?;
    field("PPid:")?.parse().ok()
}

fn listener(pid: u32) -> bool {
    parent(pid, &["arecord", "pw-record"]).and_then(|pid| parent(pid, &["gruve-listen"]))
        == Some(std::process::id())
}

fn phone(name: &str) -> bool {
    matches!(
        name,
        "voiceportal"
            | "voiceportal-voice-communication"
            | "voiceportal-camcorder"
            | "voiceportal-unprocessed"
            | "voiceportal-voice-recognition"
    )
}

#[derive(Default)]
pub(super) struct Routes {
    pub verified: Option<PhoneRoute>,
    phones: HashSet<u32>,
    clients: HashSet<u32>,
    inputs: HashMap<u32, u32>,
    active: Option<(u32, u32)>,
}

impl Routes {
    pub fn add(&mut self, item: &GlobalObject<&DictRef>, links: &Links) {
        if self.verified.is_none() {
            return;
        }
        let Some(props) = item.props else { return };
        match item.type_ {
            ObjectType::Client => {
                // PipeWire's server-supplied PID, not an application title.
                if props
                    .get("pipewire.sec.pid")
                    .and_then(|s| s.parse().ok())
                    .is_some_and(listener)
                {
                    self.clients.insert(item.id);
                }
            }
            ObjectType::Node => match props.get("media.class") {
                Some("Audio/Source") if props.get("node.name").is_some_and(phone) => {
                    self.phones.insert(item.id);
                }
                Some("Stream/Input/Audio") => {
                    if let Some(client) = props.get("client.id").and_then(|s| s.parse().ok()) {
                        self.inputs.insert(item.id, client);
                    }
                }
                _ => return,
            },
            ObjectType::Link => {}
            _ => return,
        }
        self.refresh(links);
    }

    pub fn remove(&mut self, id: u32, links: &Links) {
        if self.verified.is_none() {
            return;
        }
        self.phones.remove(&id);
        self.clients.remove(&id);
        self.inputs.remove(&id);
        self.refresh(links);
    }

    fn selected(&self, links: &Links) -> Option<(u32, u32)> {
        let mut inputs = self
            .inputs
            .iter()
            .filter(|(_, client)| self.clients.contains(client));
        let (&input, _) = inputs.next()?;
        if inputs.next().is_some() {
            return None;
        }
        let mut sources = links.values().filter(|link| link.target == input);
        let node = sources.next()?.source;
        (self.phones.contains(&node) && sources.all(|link| link.source == node))
            .then_some((node, input))
    }

    fn refresh(&mut self, links: &Links) {
        let next = self.selected(links);
        if next != self.active
            && let Some(route) = &self.verified
        {
            route.set(false);
            route.set(next.is_some());
        }
        self.active = next;
    }
}

impl Drop for Routes {
    fn drop(&mut self) {
        if let Some(route) = &self.verified {
            route.set(false)
        }
    }
}

#[test]
fn only_the_listener_and_an_exclusive_phone_route_can_open_playback() {
    use crate::meter::Link;
    let route = PhoneRoute::default();
    let mut routes = Routes::default();
    routes.verified = Some(route.clone());
    routes.inputs.insert(20, 51);
    routes.inputs.insert(21, 52);
    routes.phones.insert(11);
    let wire = |source, target| Link {
        source,
        target,
        output: 1,
        input: 1,
    };
    let mut links = Links::from([(1, wire(11, 21)), (2, wire(10, 20))]);
    routes.clients.insert(51);
    routes.refresh(&links);
    assert_eq!(route.generation(), None);
    links.insert(3, wire(11, 20));
    routes.refresh(&links);
    assert_eq!(route.generation(), None);
    links.remove(&2);
    routes.refresh(&links);
    let first = route.generation().unwrap();
    links.remove(&3);
    routes.refresh(&links);
    assert_eq!(route.generation(), None);
    links.insert(4, wire(11, 20));
    routes.refresh(&links);
    assert_ne!(route.generation().unwrap(), first);
    routes.remove(51, &links);
    assert_eq!(route.generation(), None);
}
