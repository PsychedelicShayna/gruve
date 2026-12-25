//! Finds where speech starts and ends in a running recording, and how sure that is meanwhile.

use std::{ops::Range, path::Path, time::Duration};

use anyhow::{Result, bail};
use firered_vad::{Vad, VadOptions};

use crate::vad::{int16_to_f32, single_threaded_vad};

/// How much the detector hears at once, about as much as a recorder delivers.
const PIECE: usize = 512;

const SAMPLES_PER_FRAME: u64 = 160;
const SAMPLES_PER_LEVEL: u64 = 1_600;

/// All positions count samples since the source was first opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    Start {
        from: u64,
    },
    Level {
        sample: u64,
        prob: f32,
    },
    /// Speech lasted until `to`. The detector waited until `heard_until` to be sure of it.
    End {
        from: u64,
        to: u64,
        heard_until: u64,
    },
}

/// A stretch of speech that has not ended yet.
struct OpenSpeech {
    from: u64,
    /// The end of the last frame that was speech.
    to: u64,
    last_level: u64,
}

impl OpenSpeech {
    fn end(self, heard_until: u64) -> Heard {
        Heard::End {
            from: self.from,
            to: self.to,
            heard_until,
        }
    }
}

pub struct SpeechDetector {
    vad: Vad,
    /// Where the detector's own count began.
    offset: u64,
    /// The end of the last frame it has judged.
    heard_until: u64,
    open: Option<OpenSpeech>,
}

impl SpeechDetector {
    /// `folder` holds the detector's model and its statistics.
    pub fn load_from(folder: &Path) -> Result<Self> {
        let options = VadOptions::new()
            .with_speech_threshold(0.6)
            .with_min_speech_duration(Duration::from_millis(20))
            .with_min_silence_duration(Duration::from_millis(750))
            .with_max_speech_duration(Duration::from_secs(20))
            .with_pad_start(Duration::from_millis(100));
        Ok(Self {
            vad: single_threaded_vad(folder, options)?,
            offset: 0,
            heard_until: 0,
            open: None,
        })
    }

    pub fn hear(&mut self, pcm: &[i16]) -> Result<Vec<Heard>> {
        let mut heard = Vec::new();
        // It also returns whole segments. The frames say the same, and say it in order.
        let mut segment = self.vad.push_samples(&int16_to_f32(pcm))?;
        for frame in self.vad.recent_frames() {
            let frame_end = self.offset + (frame.frame_index() + 1) * SAMPLES_PER_FRAME;
            self.heard_until = frame_end;
            if frame.is_speech_start()
                && let Some(start) = frame.speech_start_frame()
            {
                let from = self.offset + start * SAMPLES_PER_FRAME;
                self.open = Some(OpenSpeech {
                    from,
                    to: frame_end,
                    last_level: from,
                });
                heard.push(Heard::Start { from });
            }
            let Some(open) = &mut self.open else {
                continue;
            };
            if frame.is_speech() {
                open.to = frame_end;
            }
            if frame.is_speech_end() {
                heard.extend(self.open.take().map(|speech| speech.end(frame_end)));
            } else if frame_end - open.last_level >= SAMPLES_PER_LEVEL {
                open.last_level = frame_end;
                heard.push(Heard::Level {
                    sample: frame_end,
                    prob: frame.smoothed_prob(),
                });
            }
        }
        while segment.is_some() {
            segment = self.vad.push_samples(&[])?;
        }
        Ok(heard)
    }

    /// Ends what is being said, if anything, because the recording stops at `next_sample`.
    pub fn stop(&mut self, next_sample: u64) -> Option<Heard> {
        let end = self.open.take().map(|mut speech| {
            // The detector waits for 25 ms before it judges 10. The rest was speech if that was.
            if speech.to == self.heard_until {
                speech.to = next_sample;
            }
            speech.end(next_sample)
        });
        self.vad.reset();
        self.offset = next_sample;
        self.heard_until = next_sample;
        end
    }
}

/// The samples of a finished recording in which somebody speaks. Each stretch includes the silence
/// after it, as it does for live speech. An hour takes a while, so it stops when nobody wants it.
pub fn find_speech(
    folder: &Path,
    pcm: &[i16],
    is_wanted: impl Fn() -> bool,
) -> Result<Vec<Range<usize>>> {
    let mut detector = SpeechDetector::load_from(folder)?;
    let mut heard = Vec::new();
    for piece in pcm.chunks(PIECE) {
        if !is_wanted() {
            bail!("nobody waits for it");
        }
        heard.extend(detector.hear(piece)?);
    }
    heard.extend(detector.stop(pcm.len() as u64));

    let stretch = |heard: &Heard| match *heard {
        Heard::End {
            from, heard_until, ..
        } => Some(from as usize..heard_until as usize),
        _ => None,
    };
    Ok(heard.iter().filter_map(stretch).collect())
}
