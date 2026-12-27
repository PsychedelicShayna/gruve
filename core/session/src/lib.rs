//! Watch logind independently of the windows a screen locker may show.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use dbus::{
    Message, Path,
    arg::PropMap,
    blocking::{
        Connection,
        stdintf::org_freedesktop_dbus::{Properties, PropertiesPropertiesChanged},
    },
    message::MatchRule,
};

const LOGIN: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Available,
    Locked,
    Unavailable,
}

#[derive(Default)]
struct Flags {
    active: Option<bool>,
    locked: Option<bool>,
}

impl Flags {
    fn update(&mut self, changed: &PropMap, invalid: &[String]) -> Screen {
        for (name, flag) in [
            ("Active", &mut self.active),
            ("LockedHint", &mut self.locked),
        ] {
            if invalid.iter().any(|key| key == name) {
                *flag = None;
            } else if let Some(value) = changed.get(name) {
                *flag = value.0.as_i64().map(|v| v != 0);
            }
        }
        match (self.active, self.locked) {
            (Some(true), Some(false)) => Screen::Available,
            (Some(false), _) | (_, Some(true)) => Screen::Locked,
            _ => Screen::Unavailable,
        }
    }
}

type Notify = Arc<dyn Fn(Screen) -> bool + Send + Sync>;

/// Return the initial state and publish later changes. If an established
/// monitor goes away, stay unavailable until a new session is started.
pub fn watch(
    notify: impl Fn(Screen) -> bool + Send + Sync + 'static,
) -> Result<Screen, dbus::Error> {
    let bus = Connection::new_system()?;
    let notify: Notify = Arc::new(notify);
    let lost = Arc::new(AtomicBool::new(false));
    let lost_owner = lost.clone();
    let owner = MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged")
        .with_sender("org.freedesktop.DBus");
    bus.add_match(
        owner,
        move |(name, old, _): (String, String, String), _, _| {
            if name == LOGIN && !old.is_empty() {
                lost_owner.store(true, Ordering::Release);
            }
            true
        },
    )?;
    let manager = bus.with_proxy(LOGIN, "/org/freedesktop/login1", TIMEOUT);
    // Also works from a user service outside the graphical session's scope.
    let (path,): (Path<'static>,) =
        manager.method_call("org.freedesktop.login1.Manager", "GetSession", ("auto",))?;
    let session = bus.with_proxy(LOGIN, path, TIMEOUT);
    let flags = Arc::new(Mutex::new(Flags::default()));
    let change_flags = flags.clone();
    let report = notify.clone();
    session.match_signal(
        move |change: PropertiesPropertiesChanged, _: &Connection, _: &Message| {
            if change.interface_name != SESSION {
                return true;
            }
            let state = change_flags
                .lock()
                .unwrap()
                .update(&change.changed_properties, &change.invalidated_properties);
            report(state)
        },
    )?;
    let properties = session.get_all(SESSION)?;
    let state = flags.lock().unwrap().update(&properties, &[]);
    thread::spawn(move || {
        while !lost.load(Ordering::Acquire) && bus.process(Duration::from_secs(3600)).is_ok() {}
        notify(Screen::Unavailable);
    });
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbus::arg::Variant;

    #[test]
    fn both_properties_must_be_known_and_stay_true_to_their_meaning() {
        let mut flags = Flags::default();
        let mut change = |key: &str, value: bool| {
            let mut properties = PropMap::new();
            properties.insert(key.into(), Variant(Box::new(value)));
            flags.update(&properties, &[])
        };
        assert_eq!(change("LockedHint", false), Screen::Unavailable);
        assert_eq!(change("Active", true), Screen::Available);
        assert_eq!(change("LockedHint", true), Screen::Locked);
        assert_eq!(change("Active", false), Screen::Locked);
        assert_eq!(change("LockedHint", false), Screen::Locked);
        assert_eq!(change("Active", true), Screen::Available);
        for key in ["LockedHint", "Active"] {
            assert_eq!(
                flags.update(&PropMap::new(), &[key.into()]),
                Screen::Unavailable
            );
        }
    }
}
