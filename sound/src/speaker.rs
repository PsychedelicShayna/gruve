//! Plays the mixer through PipeWire, in one stream that stays open.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamState};
use rustix::time::{ClockId, clock_gettime};

use crate::SAMPLE_RATE;
use crate::mixer::{Mixer, Reports};
use crate::sound::Listeners;

const BYTES_PER_SAMPLE: usize = size_of::<f32>();
/// The most samples that are mixed at once. If PipeWire asks for more, it gets this many.
const LONGEST_BLOCK: usize = 8192;
/// How often to look for sounds that are over.
const REPORT_INTERVAL: Duration = Duration::from_millis(10);

struct Quit;

/// When the loss or the closing of the speaker was noticed, in nanoseconds of the monotonic clock.
#[derive(Clone)]
struct OpenUntil(Arc<AtomicU64>);

impl OpenUntil {
    const FURTHER_NOTICE: u64 = u64::MAX;

    fn further_notice() -> OpenUntil {
        OpenUntil(Arc::new(AtomicU64::new(OpenUntil::FURTHER_NOTICE)))
    }

    /// Later calls change nothing.
    fn close(&self, now: Duration) {
        self.0.fetch_min(now.as_nanos() as u64, Ordering::Relaxed);
    }

    fn is_open(&self) -> bool {
        self.0.load(Ordering::Relaxed) == OpenUntil::FURTHER_NOTICE
    }

    fn was_open_at(&self, time: Duration) -> bool {
        time.as_nanos() as u64 <= self.0.load(Ordering::Relaxed)
    }
}

pub struct Speaker {
    quit: pw::channel::Sender<Quit>,
    open_until: OpenUntil,
    thread: Option<JoinHandle<()>>,
}

/// What the audio callback owns.
struct Callback {
    mixer: Mixer,
    block: Box<[f32; LONGEST_BLOCK]>,
    last_length: usize,
}

fn monotonic_now() -> Duration {
    let now = clock_gettime(ClockId::Monotonic);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

/// When a sample that is handed to PipeWire now will leave the speaker.
///
/// This is an estimate that is rather late than early, so that nobody takes a cue for finished
/// while it still sounds: PipeWire also counts the buffer that it is playing right now.
fn find_time_heard(stream: &Stream, buffer_length: usize) -> Duration {
    let Ok(time) = stream.time() else {
        return monotonic_now();
    };
    let rate = time.rate();
    if rate.denom == 0 {
        return monotonic_now();
    }

    let on_the_way = time.delay().max(0) as f64 * f64::from(rate.num) / f64::from(rate.denom);
    let samples_before = time.buffered() + u64::from(time.queued_buffers()) * buffer_length as u64;
    Duration::from_nanos(time.now().max(0) as u64)
        + Duration::from_secs_f64(on_the_way + samples_before as f64 / f64::from(SAMPLE_RATE))
}

/// The audio callback: hands the next samples to PipeWire.
fn fill_buffer(stream: &Stream, callback: &mut Callback) {
    let heard_at = find_time_heard(stream, callback.last_length);
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let requested = buffer.requested() as usize;
    let Some(data) = buffer.datas_mut().first_mut() else {
        return;
    };
    let Some(bytes) = data.data() else { return };

    let room = (bytes.len() / BYTES_PER_SAMPLE).min(LONGEST_BLOCK);
    let length = if requested == 0 {
        room
    } else {
        requested.min(room)
    };
    let block = &mut callback.block[..length];
    callback.last_length = length;
    callback.mixer.mix(block, heard_at);
    let (targets, _) = bytes.as_chunks_mut::<BYTES_PER_SAMPLE>();
    for (target, sample) in targets.iter_mut().zip(block) {
        *target = sample.to_le_bytes();
    }

    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = BYTES_PER_SAMPLE as i32;
    *chunk.size_mut() = (length * BYTES_PER_SAMPLE) as u32;
}

/// Describes one channel of 32-bit floats, in the form PipeWire reads.
fn describe_format() -> Result<Vec<u8>> {
    let mut format = spa::param::audio::AudioInfoRaw::new();
    format.set_format(spa::param::audio::AudioFormat::F32LE);
    format.set_rate(SAMPLE_RATE);
    format.set_channels(1);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    format.set_position(position);

    let description = spa::pod::Value::Object(spa::pod::Object {
        type_: spa::sys::SPA_TYPE_OBJECT_Format,
        id: spa::sys::SPA_PARAM_EnumFormat,
        properties: format.into(),
    });
    let (cursor, _) =
        spa::pod::serialize::PodSerializer::serialize(Cursor::new(Vec::new()), &description)
            .context("audio format")?;
    Ok(cursor.into_inner())
}

/// Plays until told to quit or until the connection is lost. Says once whether it could start.
fn run_stream(
    mixer: Mixer,
    quit: pw::channel::Receiver<Quit>,
    open_until: &OpenUntil,
    started: &mpsc::Sender<Result<()>>,
) -> Result<()> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None).context("cannot reach PipeWire")?;

    let _quit = quit.attach(main_loop.loop_(), {
        let (main_loop, open_until) = (main_loop.clone(), open_until.clone());
        move |Quit| {
            open_until.close(monotonic_now());
            main_loop.quit();
        }
    });
    let _core_listener = core
        .add_listener_local()
        .error({
            let (main_loop, open_until) = (main_loop.clone(), open_until.clone());
            move |_, _, _, message| {
                open_until.close(monotonic_now());
                eprintln!("gruve-sound: PipeWire: {message}");
                main_loop.quit();
            }
        })
        .register();

    let stream = pw::stream::StreamBox::new(
        &core,
        "GRUVE",
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::APP_NAME => "GRUVE",
            *pw::keys::NODE_NAME => "gruve-sound",
            *pw::keys::NODE_LATENCY => "256/48000",
        },
    )?;
    let _stream_listener = stream
        .add_local_listener_with_user_data(Callback {
            mixer,
            block: Box::new([0.0; LONGEST_BLOCK]),
            last_length: 0,
        })
        .process(fill_buffer)
        .state_changed({
            let (main_loop, open_until) = (main_loop.clone(), open_until.clone());
            move |_, _, _, state| {
                if let StreamState::Error(message) = state {
                    open_until.close(monotonic_now());
                    eprintln!("gruve-sound: speaker: {message}");
                    main_loop.quit();
                }
            }
        })
        .register()?;

    let format = describe_format()?;
    let format = spa::pod::Pod::from_bytes(&format).context("audio format")?;
    stream.connect(
        spa::utils::Direction::Output,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
        &mut [format],
    )?;

    let _ = started.send(Ok(()));
    main_loop.run();
    Ok(())
}

/// Passes each report on when its sound has really ended, not when it was mixed. If the speaker
/// is lost before that, the end was not heard and nobody is told.
fn pass_on_reports(mut reports: Reports, listeners: &Listeners, open_until: &OpenUntil) {
    loop {
        let mixer_is_gone = reports.played.is_abandoned();
        while let Ok(report) = reports.played.pop() {
            thread::sleep(report.end.saturating_sub(monotonic_now()));
            if open_until.was_open_at(report.end) {
                listeners.tell(report);
            }
        }
        while reports.retired.pop().is_ok() {}
        if mixer_is_gone {
            return;
        }
        thread::sleep(REPORT_INTERVAL);
    }
}

impl Speaker {
    pub fn open(mixer: Mixer, reports: Reports, listeners: Listeners) -> Result<Speaker> {
        let (quit, quit_receiver) = pw::channel::channel();
        let (started, has_started) = mpsc::channel();
        let open_until = OpenUntil::further_notice();

        thread::Builder::new().name("sound-reports".into()).spawn({
            let open_until = open_until.clone();
            move || pass_on_reports(reports, &listeners, &open_until)
        })?;
        let thread = thread::Builder::new().name("speaker".into()).spawn({
            let open_until = open_until.clone();
            move || {
                if let Err(why) = run_stream(mixer, quit_receiver, &open_until, &started) {
                    let _ = started.send(Err(why));
                }
                open_until.close(monotonic_now());
            }
        })?;

        has_started.recv().context("the speaker thread died")??;
        Ok(Speaker {
            quit,
            open_until,
            thread: Some(thread),
        })
    }

    pub fn is_open(&self) -> bool {
        self.open_until.is_open()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        let _ = self.quit.send(Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use gruve_events::Cue;
    use rtrb::RingBuffer;

    use super::*;
    use crate::mixer::{Heard, Played};

    #[test]
    fn a_cue_is_reported_only_if_it_ended_before_the_speaker_was_lost() {
        let (mut reports, played) = RingBuffer::new(2);
        let (_, retired) = RingBuffer::new(1);
        let listeners = Listeners::default();
        let heard = listeners.add();
        let lost_at = monotonic_now();
        for (cue, end) in [
            (Cue::Listening, lost_at),
            (Cue::Sent, lost_at + Duration::from_millis(1)),
        ] {
            let report = Played {
                what: Heard::Cue { cue, asked_by: 0 },
                start: Duration::ZERO,
                end,
            };
            reports.push(report).unwrap();
        }
        drop(reports);

        let open_until = OpenUntil::further_notice();
        open_until.close(lost_at);
        open_until.close(lost_at + Duration::from_millis(2));
        pass_on_reports(Reports { played, retired }, &listeners, &open_until);

        let heard: Vec<Heard> = heard.try_iter().map(|played| played.what).collect();
        let cue = Cue::Listening;
        assert_eq!(heard, [Heard::Cue { cue, asked_by: 0 }]);
    }
}
