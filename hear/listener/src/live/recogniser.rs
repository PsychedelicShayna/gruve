//! Turns finished speech and recordings into text on a thread of its own, so that listening never
//! waits for it.

use std::{
    sync::{
        Arc,
        mpsc::{self, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
};

use anyhow::Result;
use gruve_events::{Event, Problem, SegId, Witness};

use super::publisher::Publisher;

/// How much waits for its turn. It can take 5 minutes to say this much, and 10 MB to keep it.
const MOST_WAITING: usize = 16;

pub struct Speech {
    pub seg: SegId,
    pub pcm: Vec<i16>,
    /// The number of its `speech.end`.
    pub ended_by: u64,
}

/// Part of a recording that another program sent.
pub struct Piece {
    pub pcm: Vec<i16>,
    pub answer: Sender<Result<String>>,
}

pub enum Work {
    Speech(Speech),
    Piece(Piece),
}

/// It finishes what it was given after the sender is dropped.
pub fn start(
    publisher: Arc<Publisher>,
    mut recognise: impl FnMut(&[i16]) -> Result<String> + Send + 'static,
) -> Result<(SyncSender<Work>, JoinHandle<()>)> {
    let (sender, waiting) = mpsc::sync_channel::<Work>(MOST_WAITING);
    let thread = thread::Builder::new()
        .name("recognise-speech".into())
        .spawn(move || {
            for work in waiting {
                let Speech { seg, pcm, ended_by } = match work {
                    Work::Speech(speech) => speech,
                    Work::Piece(Piece { pcm, answer }) => {
                        // Whoever asked may be gone.
                        let _ = answer.send(recognise(&pcm));
                        continue;
                    }
                };
                let event = match recognise(&pcm) {
                    Ok(text) => Event::TextSegment {
                        seg,
                        rev: 1,
                        text,
                        last: true,
                        witness: Witness::Unknown,
                    },
                    Err(err) => {
                        eprintln!(
                            "gruve-listen: segment {} was not recognised: {err:#}",
                            seg.0
                        );
                        Event::TextFailed {
                            seg,
                            problem: Problem::Recognition,
                        }
                    }
                };
                if publisher.publish(event, Some(ended_by)).is_err() {
                    break;
                }
            }
        })?;
    Ok((sender, thread))
}
