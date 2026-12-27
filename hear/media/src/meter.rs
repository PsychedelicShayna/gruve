//! Some browsers play digital silence for seconds after the user presses pause.
//! Inspect a single playback stream in place. Keep no samples, and fall back to
//! "playing" unless every channel can be accounted for.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::core::CoreRc;
use pw::properties::properties;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamListener, StreamRc, StreamState};

/// A stalled stream is not evidence of silence. Shorter than the delay for
/// hearing a new player and far shorter than the quiet period in Steady.
const FRESH: Duration = Duration::from_millis(120);

#[derive(Clone, Copy)]
pub struct Link {
    pub source: u32,
    pub output: u32,
    pub target: u32,
    pub input: u32,
}

pub type Links = HashMap<u32, Link>;

/// One direct link per channel, without duplication, fallback or remixing.
fn complete(links: &Links, source: u32, target: u32, channels: u32) -> bool {
    let mut matches = links.values().filter(|link| link.target == target);
    let Some(first) = matches.next() else {
        return false;
    };
    if first.source != source {
        return false;
    }
    if channels == 2 {
        let Some(second) = matches.next() else {
            return false;
        };
        if second.source != source || second.input == first.input || second.output == first.output {
            return false;
        }
    }
    matches.next().is_none()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Block {
    Sound,
    Zeros,
    Neutral,
}

#[derive(Default)]
struct Level {
    last_zero: Cell<Option<Instant>>,
    /// A muted or misrouted capture can return valid zeros forever. Require
    /// evidence of sound on this connection before trusting a pause.
    carried_sound: Cell<bool>,
    /// Remember a nonzero block even when the loop drained several at once.
    heard: Cell<bool>,
}

impl Level {
    fn record(&self, block: Option<Block>, now: Instant) {
        match block {
            // PipeWire can interleave neutral blocks with real data. They
            // neither establish a quiet stream nor refresh the last reading.
            Some(Block::Neutral) => {}
            Some(Block::Zeros) => self.last_zero.set(Some(now)),
            Some(Block::Sound) | None => {
                self.last_zero.set(None);
                self.carried_sound.set(block.is_some());
                self.heard.set(true);
            }
        }
    }

    fn quiet(&self, now: Instant) -> bool {
        !self.heard.replace(false)
            && self.carried_sound.get()
            && self
                .last_zero
                .get()
                .is_some_and(|last| now.saturating_duration_since(last) < FRESH)
    }
}

fn samples(bytes: &[u8], channels: u32) -> Option<Block> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(4 * channels as usize) {
        return None;
    }
    let mut quiet = true;
    for word in bytes.as_chunks::<4>().0 {
        let value = f32::from_le_bytes(*word);
        if !value.is_finite() {
            return None;
        }
        quiet &= value == 0.0;
    }
    Some(if quiet { Block::Zeros } else { Block::Sound })
}

fn inspect(stream: &Stream, channels: u32) -> Option<Block> {
    let mut buffer = stream.dequeue_buffer()?;
    let [data] = buffer.datas_mut() else {
        return None;
    };
    let chunk = data.chunk();
    if chunk.flags().bits() as u32 == spa::sys::SPA_CHUNK_FLAG_EMPTY {
        return Some(Block::Neutral);
    }
    let start = chunk.offset() as usize;
    let end = start.checked_add(chunk.size() as usize)?;
    if !chunk.flags().is_empty() || ![0, channels as i32 * 4].contains(&chunk.stride()) {
        return None;
    }
    let block = data.data()?.get(start..end)?;
    samples(block, channels)
}

fn format(channels: u32) -> Option<Vec<u8>> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(48_000);
    info.set_channels(channels);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    match channels {
        1 => position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO,
        2 => {
            position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
            position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
        }
        _ => return None,
    }
    info.set_position(position);
    let format = spa::pod::Value::Object(spa::pod::Object {
        type_: spa::sys::SPA_TYPE_OBJECT_Format,
        id: spa::sys::SPA_PARAM_EnumFormat,
        properties: info.into(),
    });
    let (cursor, _) =
        spa::pod::serialize::PodSerializer::serialize(Cursor::new(Vec::new()), &format).ok()?;
    Some(cursor.into_inner())
}

pub struct Meter {
    _listener: StreamListener<()>,
    stream: StreamRc,
    level: Rc<Level>,
    channels: u32,
}

impl Meter {
    pub fn open(core: &CoreRc, serial: u64, channels: u32) -> Option<Self> {
        let raw = format(channels)?;
        let format = spa::pod::Pod::from_bytes(&raw)?;
        // Serial numbers identify a particular instance. Never follow the
        // default input when the player exits or a node ID is recycled.
        let stream = StreamRc::new(
            core.clone(),
            "GRUVE playback level",
            properties! {
                "media.type" => "Audio",
                "media.category" => "Capture",
                "node.name" => "gruve-playback-level",
                "target.object" => serial.to_string(),
                "node.passive" => "true",
                "node.dont-fallback" => "true",
                "node.dont-reconnect" => "true",
                "stream.capture.sink" => "true",
                "stream.dont-remix" => "true",
            },
        )
        .ok()?;
        let level = Rc::<Level>::default();
        let reading = level.clone();
        // The callback runs on the same loop as the registry. Nothing leaves
        // this process and the buffer is returned as soon as it is checked.
        let listener = stream
            .add_local_listener::<()>()
            .process(move |stream, _| {
                reading.record(inspect(stream, channels), Instant::now());
            })
            .register()
            .ok()?;
        stream
            .connect(
                spa::utils::Direction::Input,
                None,
                StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::DONT_RECONNECT,
                &mut [format],
            )
            .ok()?;
        Some(Self {
            _listener: listener,
            stream,
            level,
            channels,
        })
    }

    pub fn quiet(&self, source: u32, links: &Links, now: Instant) -> bool {
        if self.stream.state() != StreamState::Streaming
            || !complete(links, source, self.stream.node_id(), self.channels)
        {
            self.level.record(None, now);
            return false;
        }
        self.level.quiet(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_must_cover_every_sample_and_channel() {
        let mut bytes = [0; 16];
        assert_eq!(samples(&bytes, 2), Some(Block::Zeros));
        bytes[7] = 128;
        assert_eq!(samples(&bytes, 2), Some(Block::Zeros)); // negative zero
        bytes[8] = 1;
        assert_eq!(samples(&bytes, 2), Some(Block::Sound));
        assert_eq!(samples(&[0; 4], 2), None);
        assert_eq!(samples(&[], 1), None);
        assert_eq!(samples(&f32::NAN.to_le_bytes(), 1), None);
    }

    #[test]
    fn a_stalled_or_batched_stream_cannot_hide_playback() {
        let level = Level::default();
        let now = Instant::now();
        assert!(!level.quiet(now));
        level.record(Some(Block::Zeros), now);
        assert!(!level.quiet(now));
        level.record(Some(Block::Sound), now);
        level.record(Some(Block::Zeros), now);
        assert!(!level.quiet(now));
        assert!(level.quiet(now));
        assert!(!level.quiet(now + FRESH));
        level.record(None, now + FRESH);
        level.record(Some(Block::Zeros), now + FRESH);
        assert!(!level.quiet(now + FRESH));
        assert!(!level.quiet(now + FRESH));
    }

    #[test]
    fn neutral_packets_cannot_establish_or_extend_silence() {
        let level = Level::default();
        let now = Instant::now();
        level.record(Some(Block::Neutral), now);
        assert!(!level.quiet(now));
        level.record(Some(Block::Sound), now);
        assert!(!level.quiet(now));
        level.record(Some(Block::Neutral), now);
        assert!(!level.quiet(now));
        level.record(Some(Block::Zeros), now);
        level.record(Some(Block::Neutral), now + FRESH / 2);
        assert!(level.quiet(now + FRESH / 2));
        level.record(Some(Block::Neutral), now + FRESH);
        assert!(!level.quiet(now + FRESH));
        level.record(Some(Block::Zeros), now + FRESH);
        assert!(level.quiet(now + FRESH));
    }

    #[test]
    fn incomplete_or_misdirected_links_do_not_count() {
        let first = Link {
            source: 1,
            output: 2,
            target: 3,
            input: 4,
        };
        let mut links = Links::from([(0, first)]);
        assert!(complete(&links, 1, 3, 1));
        assert!(!complete(&links, 1, 3, 2));
        assert!(!complete(&links, 8, 3, 1));
        links.insert(1, Link { input: 5, ..first });
        assert!(!complete(&links, 1, 3, 2));
        links.get_mut(&1).unwrap().output = 6;
        assert!(complete(&links, 1, 3, 2));
        links.get_mut(&1).unwrap().source = 8;
        assert!(!complete(&links, 1, 3, 2));
    }
}
