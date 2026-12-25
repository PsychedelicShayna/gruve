//! Turns finished speech and recordings into text on a thread of its own, so that listening never
//! waits for it. Live speech goes before the recordings of other programs.

use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
};

use anyhow::Result;
use gruve_events::{Event, Problem, SegId, Witness};

use super::publisher::Publisher;

/// How much waits for its turn, of speech and of recordings each. It can take 5 minutes to say this
/// much, and 10 MB to keep it.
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
    /// Asked when its turn comes. If it is not wanted any more, there is no answer.
    pub is_wanted: Box<dyn Fn() -> bool + Send + Sync>,
}

/// Where work for the recogniser is left.
pub struct Recogniser {
    speech: SyncSender<Speech>,
    pieces: SyncSender<Piece>,
    /// Rung once for each piece of work, after it was left.
    bell: Sender<()>,
}

impl Recogniser {
    /// Never waits. If too much is waiting already, the speech comes back.
    pub fn leave_speech(&self, speech: Speech) -> Result<(), TrySendError<Speech>> {
        self.speech.try_send(speech)?;
        // If the thread has just ended, the next speech shows it.
        let _ = self.bell.send(());
        Ok(())
    }

    /// The same for a piece of a recording. Whatever waits here does not keep speech from its place.
    pub fn leave_piece(&self, piece: Piece) -> Result<(), TrySendError<Piece>> {
        self.pieces.try_send(piece)?;
        let _ = self.bell.send(());
        Ok(())
    }
}

/// It finishes what it was given after the `Recogniser` is dropped.
pub fn start(
    publisher: Arc<Publisher>,
    mut recognise: impl FnMut(&[i16]) -> Result<String> + Send + 'static,
) -> Result<(Recogniser, JoinHandle<()>)> {
    let (speech, waiting_speech): (_, Receiver<Speech>) = mpsc::sync_channel(MOST_WAITING);
    let (pieces, waiting_pieces): (_, Receiver<Piece>) = mpsc::sync_channel(MOST_WAITING);
    let (bell, rings) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("recognise-speech".into())
        .spawn(move || {
            for () in rings {
                let Ok(Speech { seg, pcm, ended_by }) = waiting_speech.try_recv() else {
                    if let Ok(piece) = waiting_pieces.try_recv()
                        && (piece.is_wanted)()
                    {
                        // Whoever asked may leave meanwhile.
                        let _ = piece.answer.send(recognise(&piece.pcm));
                    }
                    continue;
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
    let recogniser = Recogniser {
        speech,
        pieces,
        bell,
    };
    Ok((recogniser, thread))
}
