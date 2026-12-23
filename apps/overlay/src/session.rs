//! Watch the login session even when the locker has no X window.

use std::{sync::mpsc::Sender, thread, time::Duration};

use dbus::{
    Message, Path,
    blocking::{
        Connection,
        stdintf::org_freedesktop_dbus::{Properties, PropertiesPropertiesChanged},
    },
    message::MatchRule,
};

use super::Happening;

const LOGIN: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";
const TIMEOUT: Duration = Duration::from_secs(2);

/// Without logind we can still watch X, but cannot safely raise the panel.
/// Losing a working monitor is different: the session may have just locked.
pub fn watch(sender: Sender<Happening>) -> Option<bool> {
    let (bus, locked) = subscribe(sender.clone()).ok()?;
    thread::spawn(move || {
        while bus.process(Duration::from_secs(3600)).is_ok() {}
        monitor_lost(&sender);
    });
    Some(locked)
}

fn monitor_lost(sender: &Sender<Happening>) {
    let _ = sender.send(Happening::Locked(true));
    eprintln!("gruve-overlay: lost the session lock monitor. Restart the overlay after unlocking.");
}

fn subscribe(sender: Sender<Happening>) -> Result<(Connection, bool), dbus::Error> {
    let bus = Connection::new_system()?;
    // A logind restart drops the subscription even if the system bus survives.
    let lost = sender.clone();
    let owner = MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged")
        .with_sender("org.freedesktop.DBus");
    bus.add_match(
        owner,
        move |(name, old, _): (String, String, String), _, _| {
            if name == LOGIN && !old.is_empty() {
                monitor_lost(&lost);
            }
            true
        },
    )?;
    let manager = bus.with_proxy(LOGIN, "/org/freedesktop/login1", TIMEOUT);
    // "auto" also works for a user service outside the graphical session's scope.
    let (path,): (Path<'static>,) =
        manager.method_call("org.freedesktop.login1.Manager", "GetSession", ("auto",))?;
    let session = bus.with_proxy(LOGIN, path, TIMEOUT);
    session.match_signal(
        move |change: PropertiesPropertiesChanged, _: &Connection, _: &Message| {
            if change.interface_name == SESSION {
                if let Some(value) = change.changed_properties.get("LockedHint") {
                    let locked = value.0.as_i64() != Some(0);
                    return sender.send(Happening::Locked(locked)).is_ok();
                }
                if change
                    .invalidated_properties
                    .iter()
                    .any(|name| name == "LockedHint")
                {
                    return sender.send(Happening::Locked(true)).is_ok();
                }
            }
            true
        },
    )?;
    let locked = session.get(SESSION, "LockedHint")?;
    Ok((bus, locked))
}
