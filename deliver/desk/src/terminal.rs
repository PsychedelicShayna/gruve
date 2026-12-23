//! Tells whether a program is a terminal, and whether something in it waits for a password.
//!
//! Every terminal, whatever its name, holds the outer end of a pseudo-terminal. Programs that
//! read a password switch off the echo of typed keys, but still read whole lines.
//!
//! This misses a password that is asked for on another machine or inside `tmux`, because
//! there the inner terminal belongs to a different program.

use std::fs::{self, File};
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

/// The parent of a process, from the second field after its name. The name may contain anything.
fn parent_of(process: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    let (_, after_name) = stat.rsplit_once(')')?;
    after_name.split_whitespace().nth(1)?.parse().ok()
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

/// The numbers of the pseudo-terminals whose outer end this process holds.
fn terminals_held_by(process: u32) -> Vec<u32> {
    let descriptors = fs::read_dir(format!("/proc/{process}/fd"));

    descriptors
        .into_iter()
        .flatten()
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
        .collect()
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
    let is_readable = |process: &u32| fs::read_dir(format!("/proc/{process}/fd")).is_ok();
    let Some(process) = process.filter(is_readable) else {
        return Terminal {
            is_running: true,
            asks_password: false,
        };
    };

    let numbers: Vec<u32> = family_of(process)
        .into_iter()
        .flat_map(terminals_held_by)
        .collect();

    Terminal {
        is_running: !numbers.is_empty(),
        asks_password: numbers.into_iter().any(is_reading_unseen),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_cannot_be_looked_into_may_be_a_terminal() {
        assert!(look_into(None).is_running);
        // The first process belongs to the system, and ordinary programs cannot look into it.
        assert!(look_into(Some(1)).is_running);
    }
}
