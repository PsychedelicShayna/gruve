//! Tells whether a program is a terminal, and whether something in it waits for a password.
//!
//! Every terminal, whatever its name, holds the outer end of a pseudo-terminal. Programs that
//! read a password switch off the echo of typed keys, but still read whole lines.
//!
//! This misses a password that is asked for on another machine or inside `tmux`, because
//! there the inner terminal belongs to a different program.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{Mode, OFlags};
use rustix::termios::{LocalModes, tcgetattr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Terminal {
    /// Also true if this cannot be found out, because then it may be one.
    pub(crate) is_running: bool,
    pub(crate) asks_password: bool,
}

/// The state of a process and its parent.
fn read_status(process: u32) -> Option<(String, u32)> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    // The name before this may contain anything.
    let (_, after_name) = stat.rsplit_once(')')?;
    let mut fields = after_name.split_whitespace();
    Some((fields.next()?.to_owned(), fields.next()?.parse().ok()?))
}

/// Whether a process is gone, or only waits to be cleared away. The system closes it off then.
fn has_ended(process: u32) -> bool {
    read_status(process).is_none_or(|(state, _)| state == "Z")
}

/// The process and everything it started. An editor runs its shell in a helper process.
fn family_of(process: u32) -> Vec<u32> {
    let mut family = vec![process];
    let mut next = 0;

    let parents: Vec<(u32, u32)> = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter_map(|child| Some((child, read_status(child)?.1)))
        .collect();

    while let Some(parent) = family.get(next).copied() {
        family.extend(
            parents
                .iter()
                .filter(|(_, of)| *of == parent)
                .map(|(child, _)| *child),
        );
        next += 1;
    }

    family
}

fn find_number(process: u32, descriptor: &str) -> Option<u32> {
    fs::read_to_string(format!("/proc/{process}/fdinfo/{descriptor}"))
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("tty-index:"))?
        .trim()
        .parse()
        .ok()
}

/// The pseudo-terminals whose outer end this process holds, by number if that can be read. It
/// is an error if nobody may look.
fn terminals_held_by(process: u32) -> std::io::Result<Vec<Option<u32>>> {
    let mut terminals = Vec::new();

    for entry in fs::read_dir(format!("/proc/{process}/fd"))? {
        let descriptor = entry?;
        let target = match fs::read_link(descriptor.path()) {
            Err(error) if error.kind() == ErrorKind::NotFound => continue, // Closed meanwhile.
            target => target?,
        };
        if target == Path::new("/dev/ptmx") || target == Path::new("/dev/pts/ptmx") {
            let name = descriptor.file_name();
            terminals.push(name.to_str().and_then(|name| find_number(process, name)));
        }
    }

    Ok(terminals)
}

fn is_reading_unseen(number: u32) -> bool {
    let flags = OFlags::RDONLY | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let inner_end = rustix::fs::open(format!("/dev/pts/{number}"), flags, Mode::empty());

    let Ok(modes) = inner_end.and_then(|end: OwnedFd| tcgetattr(File::from(end))) else {
        return false;
    };
    let local = modes.local_modes;
    local.contains(LocalModes::ICANON) && !local.contains(LocalModes::ECHO)
}

pub(crate) fn look_into(process: Option<u32>) -> Terminal {
    let mut found = Terminal {
        is_running: process.is_none(),
        asks_password: false,
    };

    for member in process.map(family_of).unwrap_or_default() {
        match terminals_held_by(member) {
            Ok(terminals) => {
                found.is_running |= !terminals.is_empty();
                found.asks_password |= terminals.into_iter().flatten().any(is_reading_unseen);
            }
            Err(_) if Some(member) != process && has_ended(member) => {}
            Err(_) => found.is_running = true,
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_program_that_cannot_be_looked_into_may_be_a_terminal() {
        assert!(look_into(None).is_running);
        // No process has this number.
        assert!(look_into(Some(u32::MAX)).is_running);
    }

    #[test]
    fn a_helper_that_cannot_be_looked_into_may_be_a_terminal() {
        let own = Some(std::process::id());
        let mut ended = Command::new("true").spawn().unwrap();
        while !has_ended(ended.id()) {
            std::thread::yield_now();
        }
        assert!(!look_into(own).is_running);

        // Nobody may look into a program whose file cannot be read. Some systems have one file for
        // many programs, which goes by its name, so the copy keeps it.
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("sleep");
        let sleep = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|place| place.join("sleep"))
            .find(|place| place.exists());
        fs::copy(sleep.unwrap(), &program).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o111)).unwrap();
        let mut helper = Command::new(&program).arg("60").spawn().unwrap();
        // The system closes it off a moment after the start.
        let is_closed_off = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(5));
            fs::read_dir(format!("/proc/{}/fd", helper.id())).is_err()
        });
        let found = look_into(own);
        helper.kill().unwrap();
        helper.wait().unwrap();
        ended.wait().unwrap();

        assert!(is_closed_off, "this test does not work as root");
        assert!(found.is_running);
    }
}
