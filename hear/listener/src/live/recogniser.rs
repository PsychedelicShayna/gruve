//! Turns finished speech into text on a thread of its own, so that listening never waits for it.

use std::{
    sync::{
        Arc,
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
};

use anyhow::Result;
use gruve_events::{Event, Problem, SegId, Witness};

use super::publisher::Publisher;

/// Speech that waits for its turn. It can take 5 minutes to say this much, and 10 MB to keep it.
const MOST_WAITING: usize = 16;

pub struct Speech {
    pub seg: SegId,
    pub pcm: Vec<i16>,
    /// The number of its `speech.end`.
    pub ended_by: u64,
}

/// It finishes what it was given after the sender is dropped.
pub fn start(
    publisher: Arc<Publisher>,
    mut recognise: impl FnMut(&[i16]) -> Result<String> + Send + 'static,
) -> Result<(SyncSender<Speech>, JoinHandle<()>)> {
    let (sender, speech) = mpsc::sync_channel::<Speech>(MOST_WAITING);
    let thread = thread::Builder::new()
        .name("recognise-speech".into())
        .spawn(move || {
            for Speech { seg, pcm, ended_by } in speech {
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
