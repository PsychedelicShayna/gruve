//! Two local listener modes with no NeoPi session. The check only counts
//! wakes. Dictation dispatches a confirmed start to the ordinary recorder.

use std::time::Duration;

use anyhow::{Context, bail, ensure};
use gruve_events::Event;
use gruve_session::Screen;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

use super::{Controls, HandsFree, Moment};
use crate::clock::Clock;
use crate::dictation::follow_dictation;
use crate::handle::{Arrived, Input};
use crate::hearing::Hearing;
use crate::listener::{Listener, Report};
use crate::service::take_lock;
use crate::{Folders, Handle, launch_listener, players};
use gruve_steps::Hands;

#[derive(Default, Debug, PartialEq)]
struct Counts {
    speech: u64,
    wakes: u64,
    ignored: u64,
    failed: u64,
}

impl Counts {
    fn show(&self) {
        println!(
            "Speech segments {} · Would wake {} · Blocked names {} · Recognition failures {}",
            self.speech, self.wakes, self.ignored, self.failed
        );
    }

    /// Observe onsets and cancellations through the same path as a live turn.
    /// Consume the final text here, before it can become an order.
    fn observe(&mut self, wake: &mut HandsFree, event: &Event, now: Moment) {
        match event {
            Event::TextSegment {
                seg,
                text,
                witness,
                last: true,
                ..
            } => {
                let Some(piece) = wake.pieces.remove(seg) else {
                    return;
                };
                self.speech += 1;
                if wake.controls.address(text, false).is_some()
                    || wake.controls.starts_dictation(text)
                    || wake.controls.starts_live(text)
                {
                    if wake.clear(&piece, now.mono_ms, *witness) {
                        self.wakes += 1;
                    } else {
                        self.ignored += 1;
                    }
                }
            }
            Event::TextFailed { seg, .. } => {
                if wake.pieces.remove(seg).is_some() {
                    self.failed += 1;
                }
            }
            Event::SpeechStart { .. } | Event::SpeechEnd { .. } => {
                wake.listen(event, true, now, || None);
            }
            _ => {}
        }
    }
}

/// Listen in the foreground for a bounded time. Never run alongside another
/// profile. A lock, session change or lost microphone ends this check.
pub async fn check_wake(folders: &Folders, duration: Duration) -> anyhow::Result<()> {
    listen(folders, Some(duration)).await
}

/// No assistant settings, credential, prompt or task host are required here.
pub async fn dictate(folders: &Folders) -> anyhow::Result<()> {
    listen(folders, None).await
}

async fn listen(folders: &Folders, duration: Option<Duration>) -> anyhow::Result<()> {
    let mut controls = Controls::read(&folders.settings()?)?;
    if duration.is_some() && folders.settings()?.is_file() {
        crate::live::read(&folders.settings()?, &mut controls)?;
    }
    let desktop = if duration.is_none() {
        ensure!(
            controls.dictate.is_some(),
            "Set [hands_free] dictate in the profile first."
        );
        let open =
            crate::service::find_desktop(folders).context("Dictation needs an X11 desktop")?;
        Some(Hands::new(open, |_| {}))
    } else {
        None
    };
    folders.create_runtime()?;
    let _lock = take_lock(folders)?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let (sender, mut input) = mpsc::unbounded_channel();
    let clock = Clock::start();
    let handle = Handle::new(sender.clone(), clock, Default::default());
    let reports = handle.clone();
    let screen = gruve_session::watch(move |screen| reports.screen_changed(screen))?;
    ensure!(
        screen == Screen::Available,
        "Unlock the desktop before checking the microphone."
    );
    follow_dictation(&folders.dictation(), handle)?;
    let mut wake = HandsFree {
        controls,
        enabled: true,
        loading: true,
        ..Default::default()
    };
    wake.screen(screen, clock.now_ms());
    let phone = wake
        .controls
        .phone_during_playback
        .then(gruve_media::PhoneRoute::default);
    let _players = players::begin(
        Some(players::for_wake(
            false,
            wake.meter_active.clone(),
            phone.clone(),
        )),
        sender.downgrade(),
        clock,
    )
    .context("cannot tell when this PC is playing audio")?;
    let mut hearing = Hearing::default();
    let mut counts = Counts::default();
    let mut listener = Listener::new(
        launch_listener(folders.listener(), vec![]),
        sender.downgrade(),
        clock,
    );
    println!("Loading local speech recognition. Ctrl+C ends listening.");
    listener.start();
    let mut until = Instant::now() + Duration::from_secs(90);
    loop {
        let Arrived { input: next, at_ms } = tokio::select! {
            _ = interrupt.recv() => break,
            _ = terminate.recv() => break,
            _ = sleep_until(until), if duration.is_some() || !wake.ready => {
                ensure!(!wake.loading, "Local speech recognition did not finish loading. Check the models.");
                ensure!(wake.ready, "No audio arrived. Check the selected microphone.");
                break;
            }
            Some(arrived) = input.recv() => arrived,
        };
        let now = Moment {
            mono_ms: at_ms,
            sample: hearing.newest_sample(),
        };
        let heard = match next {
            Input::Listener(Report::Ready) => {
                hearing.begin_program();
                listener.recognise(u64::MAX, vec![0; 16_000]);
                continue;
            }
            Input::Listener(Report::Text(u64::MAX, text)) => {
                ensure!(
                    text.is_some(),
                    "Local speech recognition failed to load. Check the models."
                );
                wake.decoder_loaded(true);
                println!("Opening the microphone for a local check.");
                listener.open(true);
                until = Instant::now() + Duration::from_secs(10);
                continue;
            }
            Input::Listener(Report::Gone(_)) => {
                bail!("The local listener stopped. Check the models and microphone.")
            }
            Input::Listener(Report::Event(envelope)) => {
                match envelope.event {
                    Event::MicUp { .. } if !wake.loading && !wake.ready => {
                        wake.ready = true;
                        if let Some(duration) = duration {
                            until = Instant::now() + duration;
                            println!(
                                "Local check for {} seconds. {} No commands run.",
                                duration.as_secs(),
                                wake.controls.label()
                            );
                        } else {
                            println!(
                                "Dictation only. Say “{}” and wait for the recording cue.",
                                wake.controls.dictate.as_deref().unwrap()
                            );
                        }
                    }
                    Event::MicDown { .. } => bail!("The microphone disconnected."),
                    _ => {}
                }
                hearing.follow(&envelope, at_ms)
            }
            Input::Listener(Report::Samples(from, samples)) => {
                hearing.add_samples(from, &samples);
                hearing.settle(at_ms)
            }
            Input::PcAudio { playing } => {
                wake.phone = phone.as_ref().and_then(gruve_media::PhoneRoute::generation);
                wake.observe(&Event::PcAudio { playing }, now);
                hearing.note_pc_audio(playing);
                println!(
                    "{}",
                    if wake.phone_playback().is_some() {
                        "Playback active. Explicit wakes on the phone only."
                    } else if playing {
                        "Ignoring speech during playback."
                    } else {
                        "Playback quiet."
                    }
                );
                continue;
            }
            Input::Event {
                event: Event::Dictation { active },
                number,
            } => {
                wake.observe(&Event::Dictation { active }, now);
                let _ = number.send(Ok(0));
                if active {
                    println!("Ignoring speech during dictation.");
                    hearing.begin_dictation(at_ms)
                } else {
                    println!("Dictation ended.");
                    hearing.end_dictation();
                    continue;
                }
            }
            Input::Screen(state) if duration.is_none() => {
                wake.screen(state, at_ms);
                listener.open(state == Screen::Available);
                continue;
            }
            Input::Review(id) if duration.is_none() => {
                wake.offered(id, now);
                if let Some(notice) = wake.take_notice() {
                    println!("{notice}");
                }
                continue;
            }
            Input::Screen(state) if state != Screen::Available => {
                println!("Desktop unavailable. Ending the microphone check.");
                break;
            }
            _ => continue,
        };
        wake.phone = phone.as_ref().and_then(gruve_media::PhoneRoute::generation);
        for seg in wake.expire(at_ms) {
            hearing.discard(seg);
        }
        for event in heard {
            if let Some(hands) = desktop.as_ref() {
                match &event {
                    Event::SpeechStart { .. } | Event::SpeechEnd { .. } => {
                        wake.listen(&event, true, now, || Some(hands.look()));
                    }
                    Event::TextSegment {
                        seg,
                        text,
                        witness,
                        last: true,
                        ..
                    } => {
                        if let Some(piece) = wake.pieces.remove(seg)
                            && !wake.review_words(&piece, text, *witness, now)
                            && wake.clear(&piece, at_ms, *witness)
                            && wake.controls.starts_dictation(text)
                        {
                            wake.start_dictation(*seg, piece.target, at_ms);
                            if let Some(start) = wake.start.take() {
                                let ok = start.request(&folders.dictation()).await;
                                wake.start_result(ok);
                            }
                            if let Some(notice) = wake.take_notice() {
                                println!("{notice}");
                            }
                        }
                    }
                    Event::TextFailed { seg, .. } => {
                        wake.pieces.remove(seg);
                        wake.withdraw_review();
                    }
                    _ => {}
                }
            } else {
                let names = counts.wakes + counts.ignored;
                counts.observe(&mut wake, &event, now);
                if counts.wakes + counts.ignored != names {
                    counts.show();
                }
            }
            if let Event::TextSegment {
                seg, last: true, ..
            }
            | Event::TextFailed { seg, .. } = event
            {
                hearing.discard(seg);
            }
        }
        if duration.is_none()
            && let Some(review) = wake.review_command(now, hearing.find_going_on().is_some())
        {
            let submit = review.submit;
            let ok = review.finish(&folders.dictation()).await;
            if submit {
                println!(
                    "{}",
                    if ok {
                        "Submitted."
                    } else {
                        "Unable to confirm Enter."
                    }
                );
            }
        }
    }
    listener.open(false);
    if wake.ready && duration.is_some() {
        counts.show();
        ensure!(
            wake.playing.is_some(),
            "No playback state arrived. Wake detection stayed off."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gruve_events::{SegId, Witness};

    #[test]
    fn count_only_confirmed_names_and_never_prepare_an_order() {
        let mut wake = HandsFree {
            ready: true,
            enabled: true,
            playing: Some(false),
            ..Default::default()
        };
        let mut counts = Counts::default();
        for (id, text, witness) in [
            (1, "Computer, move the window", Witness::Clear),
            (2, "I have a computer", Witness::Clear),
            (3, "Number one, answer me", Witness::Unknown),
            (4, "Computer", Witness::Echo),
            (5, "Right, number one, take a picture", Witness::Clear),
            (6, "Computer", Witness::Clear),
        ] {
            let now = Moment {
                mono_ms: id * 5000,
                sample: id * 80000,
            };
            let seg = SegId(id);
            counts.observe(
                &mut wake,
                &Event::SpeechStart {
                    seg,
                    sample: now.sample,
                },
                now,
            );
            counts.observe(
                &mut wake,
                &Event::SpeechEnd {
                    seg,
                    from: now.sample,
                    to: now.sample + 8000,
                },
                now,
            );
            if id == 6 {
                wake.observe(&Event::Dictation { active: true }, now);
            }
            let event = Event::TextSegment {
                seg,
                text: text.into(),
                witness,
                last: true,
                rev: 1,
            };
            counts.observe(&mut wake, &event, now);
            counts.observe(&mut wake, &event, now);
            assert!(wake.pieces.is_empty() && wake.pending.is_none() && !wake.take_cue());
        }
        assert_eq!(
            counts,
            Counts {
                speech: 6,
                wakes: 2,
                ignored: 3,
                failed: 0
            }
        );
    }
}
