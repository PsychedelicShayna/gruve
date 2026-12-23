//! Files that only their owner can read, and that are never half written.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, FileExt, OpenOptionsExt};
use std::path::Path;

use gruve_events::Envelope;

pub fn make_folder(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

pub fn open_for_append(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .mode(0o600)
        .open(path)
}

/// Replaces the file as a whole: after a crash it holds either the old or the new content.
pub fn replace(path: &Path, content: &[u8]) -> io::Result<()> {
    let unfinished = path.with_extension("new");
    let written = write_through(&unfinished, content);
    if written.is_err() {
        let _ = fs::remove_file(&unfinished);
        return written;
    }
    fs::rename(&unfinished, path)
}

fn write_through(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content)?;
    file.sync_data()
}

/// Adds one JSON line, or nothing at all.
pub fn append_line(file: &mut File, envelope: &Envelope) -> io::Result<()> {
    let before = file.metadata()?.len();
    let mut line = serde_json::to_vec(envelope)?;
    line.push(b'\n');

    let written = file.write_all(&line);
    if written.is_err() {
        // A full disk can take half a line. The next one must not continue it.
        let _ = file.set_len(before);
    }
    written
}

/// Reads the events of one file. A line that a crash cut short is left out.
pub fn read_lines(path: &Path) -> io::Result<Vec<Envelope>> {
    let mut envelopes = Vec::new();
    for line in BufReader::new(File::open(path)?).split(b'\n') {
        if let Ok(envelope) = serde_json::from_slice(&line?) {
            envelopes.push(envelope);
        }
    }
    Ok(envelopes)
}

/// Ends a line that a crash cut short, so that the next one starts fresh.
pub fn close_torn_line(file: &mut File) -> io::Result<()> {
    let length = file.metadata()?.len();
    let mut last = *b"\n";
    if length > 0 {
        file.read_exact_at(&mut last, length - 1)?;
    }
    if last != *b"\n" {
        file.write_all(b"\n")?;
    }
    Ok(())
}
