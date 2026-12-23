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

/// The parent of a process, unless the process has ended and only waits to be cleared away.
fn parent_of(process: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    // The name before this may contain anything.
    let (_, after_name) = stat.rsplit_once(')')?;
    let mut fields = after_name.split_whitespace();
    let has_ended = fields.next()? == "Z";
    fields.next()?.parse().ok().filter(|_| !has_ended)
}

/// The process and everything it started. An editor runs its shell in a helper process.
fn family_of(process: u32) -> Vec<u32> {
    let mut family = vec![process];
    let mut next = 0;

    let parents: Vec<(u32, u32)> = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter_map(|child| Some((child, parent_of(child)?)))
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

/// The numbers of the pseudo-terminals whose outer end this process holds. It is an error if
/// nobody may look.
fn terminals_held_by(process: u32) -> std::io::Result<Vec<u32>> {
    let descriptors = fs::read_dir(format!("/proc/{process}/fd"))?;

    Ok(descriptors
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let target = fs::read_link(entry.path()).ok()?;
            let is_outer_end =
                target == Path::new("/dev/ptmx") || target == Path::new("/dev/pts/ptmx");
            if !is_outer_end {
                return None;
            }

            let descriptor = entry.file_name().into_string().ok()?;
            let details =
                fs::read_to_string(format!("/proc/{process}/fdinfo/{descriptor}")).ok()?;
            let number = details
                .lines()
                .find_map(|line| line.strip_prefix("tty-index:"))?;
            number.trim().parse().ok()
        })
        .collect())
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
            Ok(numbers) => {
                found.is_running |= !numbers.is_empty();
                found.asks_password |= numbers.into_iter().any(is_reading_unseen);
            }
            // A helper that has ended meanwhile was no terminal.
            Err(error) if error.kind() == ErrorKind::NotFound && Some(member) != process => {}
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
        while parent_of(ended.id()).is_some() {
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
        let is_found = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(5));
            look_into(own).is_running
        });
        helper.kill().unwrap();
        helper.wait().unwrap();
        ended.wait().unwrap();

        assert!(is_found);
    }
}
