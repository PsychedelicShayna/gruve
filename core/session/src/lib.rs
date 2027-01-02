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
    channel::Token,
    message::MatchRule,
};

const LOGIN: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";
const TIMEOUT: Duration = Duration::from_secs(2);
/// How often to look for the next sign-in while the watched one is away.
const LOOK: Duration = Duration::from_secs(2);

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
        self.screen()
    }

    fn screen(&self) -> Screen {
        match (self.active, self.locked) {
            (Some(true), Some(false)) => Screen::Available,
            (Some(false), _) | (_, Some(true)) => Screen::Locked,
            _ => Screen::Unavailable,
        }
    }
}

type Notify = Arc<dyn Fn(Screen) -> bool + Send + Sync>;

/// What decides whether another sign-in can take over from the watched one.
struct Login {
    state: String,
    class: String,
    kind: String,
    seat: String,
}

impl Login {
    fn read(bus: &Connection, path: &Path<'static>) -> Result<Login, dbus::Error> {
        let session = bus.with_proxy(LOGIN, path.clone(), TIMEOUT);
        let (seat, _): (String, Path<'static>) = session.get(SESSION, "Seat")?;
        Ok(Login {
            state: session.get(SESSION, "State")?,
            class: session.get(SESSION, "Class")?,
            kind: session.get(SESSION, "Type")?,
            seat,
        })
    }

    /// Whether this is the person signing in again at this computer, in the same kind of
    /// session as before. A login over the network has no seat, and would read as unlocked
    /// while the screen here is not.
    fn can_replace(&self, kind: &str) -> bool {
        self.state != "closing"
            && self.class == "user"
            && self.kind == kind
            && !self.seat.is_empty()
    }
}

/// The session being reported on.
struct Watched {
    path: Path<'static>,
    kind: String,
    flags: Arc<Mutex<Flags>>,
    signal: Token,
}

impl Watched {
    fn follow(
        bus: &Connection,
        path: Path<'static>,
        report: &Notify,
    ) -> Result<Watched, dbus::Error> {
        let session = bus.with_proxy(LOGIN, path.clone(), TIMEOUT);
        let flags = Arc::new(Mutex::new(Flags::default()));
        let change_flags = flags.clone();
        let report = report.clone();
        let signal = session.match_signal(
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
        flags.lock().unwrap().update(&properties, &[]);
        let kind = session.get(SESSION, "Type")?;
        Ok(Watched {
            path,
            kind,
            flags,
            signal,
        })
    }

    fn screen(&self) -> Screen {
        self.flags.lock().unwrap().screen()
    }

    /// The sign-in that replaced this one. An ended session can stay listed as closing for
    /// as long as anything it started is still running, so its removal is not waited for.
    fn successor(&self, bus: &Connection) -> Option<Path<'static>> {
        let old = bus.with_proxy(LOGIN, self.path.clone(), TIMEOUT);
        let ended = match old.get::<String>(SESSION, "State") {
            Ok(state) => state == "closing",
            Err(error) => error.name() == Some("org.freedesktop.DBus.Error.UnknownObject"),
        };
        if !ended {
            return None;
        }
        let next = current(bus).ok()?;
        let fits = next != self.path && Login::read(bus, &next).ok()?.can_replace(&self.kind);
        fits.then_some(next)
    }
}

/// The session logind counts as this person's. Also answers a user service, which runs
/// outside every graphical session's scope.
fn current(bus: &Connection) -> Result<Path<'static>, dbus::Error> {
    let manager = bus.with_proxy(LOGIN, "/org/freedesktop/login1", TIMEOUT);
    let (path,): (Path<'static>,) =
        manager.method_call("org.freedesktop.login1.Manager", "GetSession", ("auto",))?;
    Ok(path)
}

/// Return the initial state and publish later changes. When the session ends and the same
/// person signs in again, the new session is followed. If logind itself goes away, stay
/// unavailable until the program is started again.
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
    let mut watched = Watched::follow(&bus, current(&bus)?, &notify)?;
    let state = watched.screen();
    thread::spawn(move || {
        while !lost.load(Ordering::Acquire) {
            // Nothing is announced on an ended session when the next one begins.
            let wait = match watched.screen() {
                Screen::Available => Duration::from_secs(3600),
                _ => LOOK,
            };
            if bus.process(wait).is_err() {
                break;
            }
            if watched.screen() == Screen::Available {
                continue;
            }
            let Some(path) = watched.successor(&bus) else {
                continue;
            };
            if let Ok(next) = Watched::follow(&bus, path, &notify) {
                let _ = bus.remove_match(watched.signal);
                watched = next;
                notify(watched.screen());
            }
        }
        notify(Screen::Unavailable);
    });
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbus::arg::Variant;

    #[test]
    fn only_a_sign_in_at_this_computer_can_take_over() {
        let login = |state: &str, class: &str, kind: &str, seat: &str| Login {
            state: state.into(),
            class: class.into(),
            kind: kind.into(),
            seat: seat.into(),
        };
        assert!(login("active", "user", "x11", "seat0").can_replace("x11"));
        assert!(login("online", "user", "x11", "seat0").can_replace("x11"));
        assert!(!login("closing", "user", "x11", "seat0").can_replace("x11"));
        assert!(!login("active", "greeter", "x11", "seat0").can_replace("x11"));
        assert!(!login("active", "user", "tty", "seat0").can_replace("x11"));
        assert!(!login("active", "user", "x11", "").can_replace("x11"));
        assert!(!login("active", "user", "tty", "").can_replace("tty"));
    }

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
