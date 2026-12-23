//! What the tests of the journal share.

use std::fs;
use std::path::Path;

use gruve_events::{Envelope, Event, UttId, VERSION};
use gruve_journal::Journal;

pub const UTT: UttId = UttId(7);

pub struct Places {
    pub state: tempfile::TempDir,
    pub runtime: tempfile::TempDir,
}

impl Places {
    pub fn new() -> Places {
        Places {
            state: tempfile::tempdir().unwrap(),
            runtime: tempfile::tempdir().unwrap(),
        }
    }

    pub fn open(&self) -> Journal {
        Journal::open(self.state.path(), self.runtime.path()).unwrap()
    }
}

pub fn numbered(seq: u64, event: Event) -> Envelope {
    Envelope {
        v: VERSION,
        seq,
        mono_ms: seq * 10,
        audio: 0,
        cause: None,
        event,
    }
}

/// Every file below the folder, as one text.
pub fn all_text_in(folder: &Path) -> String {
    let mut text = String::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            text += &all_text_in(&path);
        } else {
            text += &String::from_utf8_lossy(&fs::read(&path).unwrap());
        }
    }
    text
}
