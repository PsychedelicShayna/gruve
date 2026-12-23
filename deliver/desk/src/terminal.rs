//! Tells whether a program is a terminal, and whether something in it waits for a password.
//!
//! Every terminal, whatever its name, holds the outer end of a pseudo-terminal. Programs that
//! read a password switch off the echo of typed keys, but still read whole lines.
//!
//! This misses a password that is asked for on another machine or inside `tmux`, because
//! there the inner terminal belongs to a different program.

use std::fs::{self, File};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::termios::{LocalModes, tcgetattr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Terminal {
    /// Also true if this cannot be found out, because then it may be one.
    pub(crate) is_running: bool,
    pub(crate) asks_password: bool,
}

struct Status {
    state: String,
    parent: u32,
    threads: u32,
}

fn read_status(process: u32) -> Result<Status> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat"))?;
    parse_status(&stat).ok_or(ErrorKind::InvalidData.into())
}

fn parse_status(stat: &str) -> Option<Status> {
    // The name before this may contain anything.
    let (_, after_name) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = after_name.split_whitespace().collect();
    Some(Status {
        state: (*fields.first()?).to_owned(),
        parent: fields.get(1)?.parse().ok()?,
        threads: fields.get(17)?.parse().ok()?,
    })
}

fn is_gone(error: &Error) -> bool {
    error.kind() == ErrorKind::NotFound || error.raw_os_error() == Some(Errno::SRCH.raw_os_error())
}

/// Whether this status belongs to a process that is gone, or only waits to be cleared away. The
/// system closes it off then. If only its first thread has ended, it looks the same, but the
/// others may still hold a terminal. A status that cannot be read says nothing.
fn means_ended(status: &Result<Status>) -> bool {
    match status {
        Ok(status) => status.state == "Z" && status.threads <= 1,
        Err(error) => is_gone(error),
    }
}

/// The process and everything it started. An editor runs its shell in a helper process.
fn family_of(process: u32) -> Vec<u32> {
    let mut family = vec![process];
    let mut next = 0;

    let parents: Vec<(u32, u32)> = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter_map(|child| Some((child, read_status(child).ok()?.parent)))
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

fn find_number(details: &Path) -> Option<u32> {
    fs::read_to_string(details)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("tty-index:"))?
        .trim()
        .parse()
        .ok()
}

/// Looks for pseudo-terminals whose outer end this process holds. Notes all it finds, even if it
/// ends with an error because something could not be looked at.
fn note_terminals(process: &Path, found: &mut Terminal) -> Result<()> {
    let mut result = Ok(());

    for entry in fs::read_dir(process.join("fd"))? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                result = Err(error);
                continue;
            }
        };
        match fs::read_link(entry.path()) {
            Ok(target) => {
                if target == Path::new("/dev/ptmx") || target == Path::new("/dev/pts/ptmx") {
                    let details = process.join("fdinfo").join(entry.file_name());
                    found.is_running = true;
                    found.asks_password |= find_number(&details).is_some_and(is_reading_unseen);
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {} // Closed meanwhile.
            Err(error) => result = Err(error),
        }
    }

    result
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
        let has_looked = note_terminals(Path::new(&format!("/proc/{member}")), &mut found);
        let is_helper = Some(member) != process;
        if has_looked.is_err() && !(is_helper && means_ended(&read_status(member))) {
            found.is_running = true;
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
        let wait_until = |is_so: &dyn Fn() -> bool| {
            (0..200).any(|_| {
                std::thread::sleep(Duration::from_millis(5));
                is_so()
            })
        };
        assert!(wait_until(&|| means_ended(&read_status(ended.id()))));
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
        let mut helper = Command::new(&program)
            .arg("60")
            .spawn()
            .expect("programs must be allowed to run in the temporary folder");
        // The system closes it off a moment after the start.
        let is_closed_off = wait_until(&|| {
            fs::read_dir(format!("/proc/{}/fd", helper.id()))
                .is_err_and(|error| error.kind() == ErrorKind::PermissionDenied)
        });
        let found = look_into(own);
        helper.kill().unwrap();
        helper.wait().unwrap();
        ended.wait().unwrap();

        assert!(is_closed_off, "this test does not work as root");
        assert!(found.is_running);
    }

    #[test]
    fn a_status_that_cannot_be_read_does_not_mean_that_the_program_has_ended() {
        for error in [Errno::ACCESS, Errno::MFILE] {
            assert!(!means_ended(&Err(error.into())));
        }
        assert!(!means_ended(&Err(ErrorKind::InvalidData.into())));

        // A line as the system writes it, with a name that is meant to confuse.
        let read = |state, threads| {
            let stat = format!("7 (a) Z 1) {state} 1{} {threads} 0 9", " 0".repeat(15));
            Ok(parse_status(&stat).unwrap())
        };
        assert!(!means_ended(&read("S", 1)));
        assert!(!means_ended(&read("Z", 2)));
        assert!(means_ended(&read("Z", 1)));

        for error in [Errno::NOENT, Errno::SRCH] {
            assert!(means_ended(&Err(error.into())));
        }
    }

    #[test]
    fn something_unreadable_does_not_hide_a_terminal() {
        let process = tempfile::tempdir().unwrap();
        let descriptors = process.path().join("fd");
        fs::create_dir(&descriptors).unwrap();
        // A plain file cannot be read as a link.
        for name in ["0", "1", "2", "4", "5", "6"] {
            fs::write(descriptors.join(name), "").unwrap();
        }
        std::os::unix::fs::symlink("/dev/ptmx", descriptors.join("3")).unwrap();

        let mut found = Terminal {
            is_running: false,
            asks_password: false,
        };
        assert!(note_terminals(process.path(), &mut found).is_err());
        assert!(found.is_running);
    }
}
