//! A log: one file per day, one event per line, only ever appended to.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use gruve_events::Envelope;
use jiff::civil::Date;

use crate::files;

pub struct Log {
    folder: PathBuf,
    today: Option<(Date, File)>,
}

impl Log {
    pub fn open(folder: &Path) -> io::Result<Log> {
        files::make_folder(folder)?;
        Ok(Log {
            folder: folder.to_owned(),
            today: None,
        })
    }

    pub fn append(&mut self, envelope: &Envelope) -> io::Result<()> {
        self.append_on(jiff::ZonedDateTime::now().date(), envelope)
    }

    fn append_on(&mut self, day: Date, envelope: &Envelope) -> io::Result<()> {
        if self
            .today
            .as_ref()
            .is_none_or(|(open_day, _)| *open_day != day)
        {
            let path = self.folder.join(format!("{day}.jsonl"));
            let mut file = files::open_for_append(&path)?;
            files::close_torn_line(&mut file)?;
            self.today = Some((day, file));
        }
        let (_, file) = self.today.as_mut().expect("opened above");
        files::append_line(file, envelope)
    }

    pub fn read(&self) -> io::Result<Vec<Envelope>> {
        let mut envelopes = Vec::new();
        for (_, path) in self.days()? {
            envelopes.extend(files::read_lines(&path)?);
        }
        Ok(envelopes)
    }

    /// Removes the days before `first`.
    pub fn remove_before(&mut self, first: Date) -> io::Result<usize> {
        // A file that is still open would keep its content although it has no name any more.
        self.today.take_if(|(day, _)| *day < first);
        let mut removed = 0;
        for (day, path) in self.days()? {
            if day < first {
                fs::remove_file(path)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// The files that exist, oldest first.
    fn days(&self) -> io::Result<Vec<(Date, PathBuf)>> {
        let mut days = Vec::new();
        for entry in fs::read_dir(&self.folder)? {
            let path = entry?.path();
            let day = path
                .file_stem()
                .and_then(|name| name.to_str()?.parse().ok());
            if let Some(day) = day {
                days.push((day, path));
            }
        }
        days.sort();
        Ok(days)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gruve_events::{Event, VERSION};
    use jiff::civil::date;

    fn event(seq: u64) -> Envelope {
        Envelope {
            v: VERSION,
            seq,
            mono_ms: 0,
            audio: 0,
            cause: None,
            event: Event::TurnStarted,
        }
    }

    #[test]
    fn a_new_day_starts_a_new_file_and_old_days_can_go() {
        let folder = tempfile::tempdir().unwrap();
        let mut log = Log::open(folder.path()).unwrap();
        log.append_on(date(2026, 3, 9), &event(1)).unwrap();
        log.append_on(date(2026, 3, 10), &event(2)).unwrap();
        log.append_on(date(2026, 3, 10), &event(3)).unwrap();
        assert_eq!(log.read().unwrap(), [event(1), event(2), event(3)]);

        assert_eq!(log.remove_before(date(2026, 3, 10)).unwrap(), 1);
        assert_eq!(log.read().unwrap(), [event(2), event(3)]);

        assert_eq!(log.remove_before(date(2026, 3, 11)).unwrap(), 1);
        log.append_on(date(2026, 3, 10), &event(4)).unwrap();
        assert_eq!(
            log.read().unwrap(),
            [event(4)],
            "it wrote to a deleted file"
        );
    }

    #[test]
    fn a_line_cut_short_by_a_crash_does_not_harm_the_next() {
        let folder = tempfile::tempdir().unwrap();
        let day = date(2026, 3, 9);
        fs::write(
            folder.path().join("2026-03-09.jsonl"),
            b"{\"v\":1,\"seq\":1,",
        )
        .unwrap();

        let mut log = Log::open(folder.path()).unwrap();
        log.append_on(day, &event(2)).unwrap();
        assert_eq!(log.read().unwrap(), [event(2)]);
    }

    #[test]
    fn a_full_disk_is_an_error_and_not_a_crash() {
        let folder = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/dev/full", folder.path().join("2026-03-09.jsonl")).unwrap();

        let mut log = Log::open(folder.path()).unwrap();
        let why = log.append_on(date(2026, 3, 9), &event(1)).unwrap_err();
        assert_eq!(why.kind(), io::ErrorKind::StorageFull);
    }
}
