use super::*;
use gruve_events::{CallId, Phrase, Report};

fn listener() -> HandsFree {
    HandsFree {
        enabled: true,
        ready: true,
        playing: Some(false),
        ..Default::default()
    }
}

fn at(ms: u64) -> Moment {
    Moment {
        mono_ms: ms,
        sample: ms * SAMPLE_MS,
    }
}

fn speech(wake: &mut HandsFree, id: u64, ms: u64) {
    let seg = SegId(id);
    let sample = at(ms).sample;
    assert!(wake.listen(&Event::SpeechStart { seg, sample }, true, at(ms), || None));
    assert!(wake.listen(
        &Event::SpeechEnd {
            seg,
            from: sample,
            to: at(ms + 500).sample
        },
        true,
        at(ms + 1250),
        || None
    ));
}

fn answer(wake: &mut HandsFree, id: u64, text: &str, witness: Witness, ms: u64) {
    let event = Event::TextSegment {
        seg: SegId(id),
        text: text.into(),
        witness,
        last: true,
        rev: 1,
    };
    assert!(wake.listen(&event, true, at(ms), || None));
}

fn say(wake: &mut HandsFree, id: u64, text: &str, ms: u64) {
    speech(wake, id, ms);
    answer(wake, id, text, Witness::Clear, ms + 1300);
}

#[test]
fn no_address_no_order_and_no_transcript_or_target_left_in_memory() {
    let mut wake = listener();
    for n in 0..1_000 {
        say(&mut wake, n, "The computer is on.", n * 2000);
        assert!(wake.ready_order(n * 2000 + 1450, false).is_none());
    }
    assert!(wake.pieces.is_empty() && wake.pending.is_none() && !wake.take_cue());
}

#[test]
fn name_alone_listens_once_and_preserves_the_start_across_a_pause() {
    let mut wake = listener();
    say(&mut wake, 1, "Computer!", 100);
    assert!(wake.take_cue() && !wake.take_cue());
    assert!(wake.ready_order(2_000, false).is_none());
    say(&mut wake, 2, "Full screen the current window.", 3_000);
    assert!(!wake.take_cue());
    assert!(wake.ready_order(4_400, false).is_none());
    let order = wake.ready_order(4_450, false).unwrap();
    assert_eq!(order.from, 1600);
    assert_eq!(order.began, Began::Wake(Phrase::Computer));
    assert_eq!(order.text, "Full screen the current window.");
    assert!(wake.ready_order(4_451, false).is_none());
    say(&mut wake, 3, "Number one.", 5_000);
    assert!(wake.ready_order(16_301, false).is_none());
    say(&mut wake, 4, "Close this.", 17_000);
    assert!(wake.ready_order(21_000, false).is_none());
}

#[test]
fn do_not_submit_an_interrupted_fragment_or_execute_out_of_order() {
    let mut wake = listener();
    say(&mut wake, 1, "Number one, move the window to", 0);
    assert!(wake.ready_order(2_999, false).is_none());
    speech(&mut wake, 2, 3_000);
    assert!(wake.ready_order(4_400, false).is_none());
    answer(
        &mut wake,
        2,
        "workspace seven, then stop.",
        Witness::Clear,
        4_500,
    );
    let order = wake.ready_order(4_500, false).unwrap();
    assert_eq!(order.text, "move the window to workspace seven, then stop.");
}

#[test]
fn unknown_or_echo_never_wakes_and_cancels_any_partial_command() {
    for witness in [Witness::Echo, Witness::Unknown] {
        let mut wake = listener();
        say(&mut wake, 1, "Computer, close the", 0);
        speech(&mut wake, 2, 2_000);
        answer(&mut wake, 2, "Computer, close the editor.", witness, 4_000);
        assert!(wake.ready_order(10_000, false).is_none());
        assert!(wake.showing().is_none());
    }
}

#[test]
fn the_playback_meter_is_off_during_dictation_and_on_a_locked_desktop() {
    let mut wake = listener();
    let meter = wake.meter_active.clone();
    assert!(!meter.load(Ordering::Acquire));
    wake.screen(Screen::Available, 0);
    assert!(meter.load(Ordering::Acquire));
    wake.observe(&Event::Dictation { active: true }, at(300));
    assert!(!meter.load(Ordering::Acquire));
    wake.screen(Screen::Locked, 1_000);
    wake.observe(&Event::Dictation { active: false }, at(1_200));
    assert!(!meter.load(Ordering::Acquire));
    wake.screen(Screen::Available, 5_000);
    assert!(meter.load(Ordering::Acquire));
    wake.screen(Screen::Unavailable, 6_000);
    assert!(!meter.load(Ordering::Acquire));
}

#[test]
fn neither_side_of_a_session_change_can_leave_an_order_for_later() {
    for paused in [Screen::Locked, Screen::Unavailable] {
        let mut wake = listener();
        say(&mut wake, 1, "Computer, listen first. Open the file.", 0);
        speech(&mut wake, 2, 2_000);
        wake.screen(paused, 3_260);
        assert!(wake.paused());
        assert!(wake.pending.is_none() && wake.sequence.is_none());
        assert!(!wake.take_cue() && wake.showing().is_none());
        wake.reported(State::Holding, at(3_500));
        speech(&mut wake, 3, 4_000);
        wake.screen(Screen::Available, 5_300);
        for id in [2, 3] {
            answer(
                &mut wake,
                id,
                "Computer, close the file.",
                Witness::Clear,
                6_100,
            );
        }
        say(&mut wake, 4, "That's all.", 7_000);
        assert!(wake.ready_order(12_000, false).is_none());
        assert!(!wake.take_cue() && wake.showing().is_none());
        say(&mut wake, 5, "Computer, open a terminal.", 13_000);
        assert_eq!(
            wake.ready_order(16_000, false).unwrap().text,
            "open a terminal."
        );
    }
}

#[test]
fn crossing_a_stop_or_private_audio_interval_discards_late_results() {
    for event in [
        Event::Dictation { active: true },
        Event::User {
            command: Command::Stop,
        },
        Event::VoiceAudible { audible: true },
        Event::PcAudio { playing: true },
        Event::KeyTalk { down: true },
        Event::MicDown {
            why: gruve_events::Problem::NoMicrophone,
        },
    ] {
        let mut wake = listener();
        speech(&mut wake, 1, 0);
        wake.observe(&event, at(1260));
        wake.dictating = false;
        wake.ready = true;
        wake.speaking = false;
        wake.playing = Some(false);
        answer(&mut wake, 1, "Number one. Close it.", Witness::Clear, 2000);
        assert!(wake.ready_order(5000, false).is_none(), "{event:?}");
    }
}

#[test]
fn no_echo_during_speech_or_its_tail_and_replies_get_the_full_window() {
    let mut wake = listener();
    wake.reported(State::NeedsInput, at(0));
    wake.observe(&Event::VoiceAudible { audible: true }, at(200));
    say(&mut wake, 1, "Number One, stop.", 1_000);
    wake.observe(&Event::VoiceAudible { audible: false }, at(40_000));
    say(&mut wake, 2, "Computer, do it.", 40_150);
    assert!(wake.ready_order(43_000, false).is_none());
    say(&mut wake, 3, "The second one.", 44_000);
    let answer = wake.ready_order(45_500, false).unwrap();
    assert_eq!(answer.began, Began::Window(Window::Long));
    assert_eq!(answer.text, "The second one.");
}

#[test]
fn microphone_audio_is_not_proof_that_the_decoder_loaded() {
    let mut wake = listener();
    wake.loading = true;
    assert!(!wake.listener_ready());
    wake.decoder_loaded(false);
    assert!(!wake.listener_ready());
    assert!(
        wake.description(EarState::Asleep)
            .unwrap()
            .contains("failed")
    );
    say(&mut wake, 1, "Computer, move it.", 10);
    assert!(wake.ready_order(3_000, false).is_none());
    wake.decoder_loaded(true);
    assert!(wake.listener_ready());
}

#[test]
fn a_connector_cannot_admit_a_conversation_or_an_extra_instruction() {
    for text in [
        "Now I need to tell you about the doctor.",
        "Instead pay the invoice.",
        "And then we went shopping.",
        "Explain that and erase my files.",
    ] {
        let mut wake = listener();
        wake.reported(State::Complete, at(20));
        say(&mut wake, 1, text, 300);
        assert!(wake.ready_order(4_000, false).is_none(), "{text}");
    }
    assert!(words::follow_up("now please restore this window"));
}

#[test]
fn short_reply_requires_a_follow_up_and_checks_its_onset() {
    let mut wake = listener();
    wake.reported(State::Complete, at(20));
    say(&mut wake, 1, "Nobody here is talking to you.", 300);
    assert!(wake.ready_order(2_000, false).is_none());
    say(&mut wake, 2, "Please elaborate.", 9_500);
    assert_eq!(
        wake.ready_order(11_000, false).unwrap().began,
        Began::Window(Window::Short)
    );
    wake.reported(State::Failed, at(12_000));
    say(&mut wake, 3, "Why?", 23_000);
    assert!(wake.ready_order(25_000, false).is_none());
}

#[test]
fn a_result_during_unaddressed_speech_waits_for_silence_and_a_name() {
    let mut wake = listener();
    speech(&mut wake, 1, 300);
    wake.reported(State::Holding, at(1_580));
    assert!(wake.deferring_report(State::Holding));
    assert!(!wake.take_attention(3_400));
    answer(
        &mut wake,
        1,
        "I am still on the phone.",
        Witness::Clear,
        3_410,
    );
    assert!(!wake.take_attention(4_800));
    assert!(wake.take_attention(4_950));
    assert!(!wake.take_attention(5_000));
    assert_eq!(wake.showing().unwrap().0, EarState::Knocked);
    say(&mut wake, 2, "Now move this window.", 6_000);
    assert!(wake.ready_order(8_000, false).is_none());
    say(&mut wake, 3, "Computer, do you have the thread?", 9_000);
    assert_eq!(
        wake.ready_order(11_000, false).unwrap().text,
        "do you have the thread?"
    );
    assert!(!wake.deferring_report(State::Yes));
}

#[test]
fn the_quiet_signal_is_bounded_and_cancelled_by_dictation() {
    let mut wake = listener();
    speech(&mut wake, 1, 300);
    wake.reported(State::NeedsInput, at(1_600));
    assert!(!wake.take_attention(21_599));
    assert!(wake.take_attention(21_600));
    assert!(!wake.take_attention(51_600));
    assert!(wake.showing().is_none());
    wake.reported(State::Complete, at(52_000));
    wake.observe(&Event::Dictation { active: true }, at(52_200));
    assert!(!wake.take_attention(80_000));
    assert!(wake.showing().is_none());
}

#[test]
fn a_yes_or_no_does_not_release_the_result_we_asked_it_to_hold() {
    for state in [State::Yes, State::No] {
        let mut wake = listener();
        wake.reported(State::Holding, at(0));
        let held = Event::Held {
            report: Some(Report {
                state: State::Holding,
                note: String::new(),
            }),
        };
        wake.observe(&held, at(1));
        say(&mut wake, 1, "Do you have the thread?", 500);
        assert!(wake.ready_order(2_000, false).is_some());
        wake.reported(state, at(3_000));
        say(&mut wake, 2, "Please read the first reply aloud.", 15_000);
        let order = wake.ready_order(17_000, false).unwrap();
        assert_eq!(order.began, Began::Window(Window::Long));
        assert_eq!(order.text, "Please read the first reply aloud.");

        wake.observe(&Event::Held { report: None }, at(18_000));
        wake.reported(state, at(19_000));
        say(&mut wake, 3, "Ordinary background chatter.", 20_000);
        assert!(wake.ready_order(22_000, false).is_none());
    }
}

#[test]
fn every_segment_of_an_unnamed_short_reply_must_fit_the_follow_up() {
    for (second, wanted) in [
        ("And pay the invoice.", None),
        ("Stop.", Some("Stop.")),
        ("Number One, show my calendar.", Some("show my calendar.")),
    ] {
        let mut wake = listener();
        wake.reported(State::Complete, at(20));
        say(&mut wake, 1, "Elaborate on that.", 300);
        assert!(wake.ready_order(2_200, false).is_none());
        assert!(wake.pending.is_some());
        say(&mut wake, 2, second, 2_300);
        let result = wake.ready_order(8_000, false);
        assert_eq!(result.as_ref().map(|o| o.text.as_str()), wanted, "{second}");
        if let Some(order) = result.filter(|_| second.starts_with("Number One")) {
            assert_eq!(order.began, Began::Wake(Phrase::NumberOne));
            assert_eq!(order.from, at(2_300).sample);
        }
    }
}

#[test]
fn stop_discards_the_pending_order_instead_of_appending_to_it() {
    let mut wake = listener();
    say(&mut wake, 1, "Number one, delete the", 0);
    say(&mut wake, 2, "Stop.", 1600);
    assert_eq!(wake.ready_order(2900, false).unwrap().text, "Stop.");
    assert!(wake.ready_order(6_000, false).is_none());
}

#[test]
fn a_streamed_report_alone_never_opens_the_room() {
    let mut wake = listener();
    wake.observe(
        &Event::ReportSeen {
            call: CallId("unaccepted".into()),
            report: Report {
                state: State::Holding,
                note: "Not submitted.".into(),
            },
        },
        at(10),
    );
    say(&mut wake, 1, "A private reply.", 1_000);
    assert!(wake.ready_order(4_000, false).is_none());
    assert!(wake.showing().is_none());
}

#[test]
fn a_false_preview_cannot_erase_a_notice_or_admit_an_unnamed_answer() {
    for first in [true, false] {
        let mut wake = listener();
        let seg = SegId(7);
        wake.listen(&Event::SpeechStart { seg, sample: 0 }, true, at(0), || None);
        let (request, _) = wake.prefix(seg, at(1_100).sample).unwrap();
        if first {
            wake.reported(State::Holding, at(1_200));
        }
        assert!(
            wake.preview(request, "Computer", at(1_500), |_| true)
                .is_some()
        );
        if !first {
            wake.reported(State::Holding, at(1_600));
        }
        assert!(wake.deferring_report(State::Holding));
        wake.listen(
            &Event::SpeechEnd {
                seg,
                from: 0,
                to: at(2_000).sample,
            },
            true,
            at(2_750),
            || None,
        );
        answer(
            &mut wake,
            7,
            "Computer science is fascinating.",
            Witness::Clear,
            3_200,
        );
        assert!(wake.take_attention(5_000));
        say(&mut wake, 8, "Now restore this window.", 6_000);
        assert!(wake.ready_order(8_000, false).is_none());
        assert!(wake.deferring_report(State::Holding));
        say(&mut wake, 9, "Computer, tell me more.", 9_000);
        assert!(wake.ready_order(11_000, false).is_some());
        assert!(!wake.deferring_report(State::Holding));
    }
}

#[test]
fn a_preview_can_light_the_display_but_only_final_words_may_start_an_order() {
    let mut wake = listener();
    let seg = SegId(22);
    wake.listen(&Event::SpeechStart { seg, sample: 0 }, true, at(0), || None);
    assert_eq!(wake.prefix(seg, at(500).sample), None);
    let (request, _) = wake.prefix(seg, at(1100).sample).unwrap();
    assert_eq!(wake.prefix(seg, at(1500).sample), None);
    let event = wake
        .preview(request, "Computer, close", at(1500), |_| true)
        .unwrap();
    assert!(
        matches!(event,Event::WakeHeard{before,after,..} if before.is_empty() && after.is_empty())
    );
    assert!(wake.take_cue());
    assert!(wake.show_level(seg));
    assert!(wake.ready_order(1800, false).is_none());
    wake.listen(
        &Event::SpeechEnd {
            seg,
            from: 0,
            to: at(2000).sample,
        },
        true,
        at(2750),
        || None,
    );
    answer(
        &mut wake,
        22,
        "Computer science is fascinating.",
        Witness::Clear,
        3200,
    );
    assert!(wake.ready_order(20_000, false).is_none());
    assert_eq!(wake.showing(), None);
    assert!(!wake.show_level(seg));
}

#[test]
fn a_late_probe_cannot_steal_the_next_turn() {
    let mut wake = listener();
    let seg = SegId(18);
    wake.listen(&Event::SpeechStart { seg, sample: 0 }, true, at(0), || None);
    let (request, _) = wake.prefix(seg, at(1100).sample).unwrap();
    assert!(
        wake.preview(request, "Number One", at(1300), |_| false)
            .is_none()
    );
    wake.observe(
        &Event::User {
            command: Command::Stop,
        },
        at(1440),
    );
    assert!(
        wake.preview(request, "Number One", at(1660), |_| true)
            .is_none()
    );
    say(&mut wake, 19, "Computer.", 34_000);
    assert_eq!(wake.expire(36_000), vec![seg]);
    assert!(wake.showing().is_some());
    assert!(
        wake.preview(request, "Number One", at(36_001), |_| true)
            .is_none()
    );
}

#[test]
fn only_an_explicit_eager_sequence_probes_the_step_and_continues_after_a_spoken_answer() {
    for (opening, eager) in [
        ("Computer, listen first.", false),
        ("Computer.", false),
        ("Computer, execute as I speak.", true),
    ] {
        let mut wake = listener();
        wake.display = Some("test".into());
        say(&mut wake, 1, opening, 0);
        let seg = SegId(2);
        let sample = at(2_000).sample;
        wake.listen(&Event::SpeechStart { seg, sample }, true, at(2_000), || {
            None
        });
        assert!(wake.prefix(seg, at(3_000).sample).is_none());
        assert_eq!(wake.prefix(seg, at(4_500).sample).is_some(), eager);
        assert!(wake.prefix(seg, at(5_000).sample).is_none());
        if !eager {
            continue;
        }
        wake.listen(
            &Event::SpeechEnd {
                seg,
                from: sample,
                to: at(5_500).sample,
            },
            true,
            at(6_200),
            || None,
        );
        answer(
            &mut wake,
            2,
            "Look at the top left of my screen.",
            Witness::Clear,
            6_800,
        );
        let order = wake.ready_order(7_000, false).unwrap();
        assert_eq!(order.from, sample);
        assert!(order.image.is_none());
        wake.observe(&Event::VoiceAudible { audible: true }, at(8_000));
        wake.observe(&Event::VoiceAudible { audible: false }, at(10_000));
        say(&mut wake, 3, "Focus the editor.", 11_000);
        assert_eq!(
            wake.ready_order(13_000, false).unwrap().text,
            "Focus the editor."
        );
        say(&mut wake, 4, "End sequence.", 14_000);
        assert!(wake.ready_order(16_000, false).is_none());
        assert!(wake.sequence.is_none());
    }
}

#[test]
fn collect_a_sequence_until_a_separate_end_marker() {
    let mut wake = listener();
    say(
        &mut wake,
        1,
        "Computer. Please listen to all the instructions first.",
        0,
    );
    let status = wake.take_notice().unwrap();
    assert!(status.contains("Collecting instructions"));
    assert!(wake.ready_order(8_000, false).is_none());
    say(&mut wake, 2, "Open the picture.", 9_000);
    assert!(wake.ready_order(22_000, false).is_none());
    say(&mut wake, 3, "Explain what go ahead means.", 23_000);
    assert!(wake.ready_order(36_000, false).is_none());
    say(&mut wake, 4, "That's all.", 37_000);
    let order = wake.ready_order(38_300, false).unwrap();
    assert_eq!(order.text, "Open the picture. Explain what go ahead means.");
    assert_eq!(order.began, Began::Wake(Phrase::Computer));
    assert_eq!(order.from, 0);
    assert!(wake.showing().is_none());
}

#[test]
fn a_short_name_after_unlock_gives_the_panel_a_new_public_onset() {
    let mut wake = listener();
    wake.screen(Screen::Locked, 100);
    wake.screen(Screen::Available, 200);
    say(&mut wake, 1, "Computer science is interesting.", 1_300);
    assert!(wake.take_wake_event().is_none());
    say(
        &mut wake,
        2,
        "Computer. Listen first. Open the picture.",
        3_000,
    );
    assert!(
        matches!(wake.take_wake_event(), Some(Event::WakeHeard { seg: SegId(2), onset, .. })
        if onset == at(3_000).sample)
    );
    assert!(wake.take_wake_event().is_none());
    assert!(
        matches!(wake.take_draft(), Some(Event::OrderDraft { text, .. }) if text == "Open the picture.")
    );
    wake.screen(Screen::Locked, 5_000);
    assert!(wake.take_draft().is_none());
}

#[test]
fn scratch_only_a_whole_unsent_part_and_preserve_the_first_target() {
    let mut wake = listener();
    say(&mut wake, 1, "Computer, listen first.", 0);
    say(&mut wake, 2, "Find Café 9.", 2_000);
    say(&mut wake, 3, "Open the window.", 4_000);
    assert!(
        matches!(wake.take_draft(), Some(Event::OrderDraft { from: 0, text }) if text == "Find Café 9. Open the window.")
    );
    assert!(wake.take_draft().is_none());
    say(&mut wake, 4, "Drop the last part.", 6_000);
    assert!(
        matches!(wake.take_draft(), Some(Event::OrderDraft { text, .. }) if text == "Find Café 9.")
    );
    say(&mut wake, 5, "Please remove the last part.", 8_000);
    assert!(matches!(wake.take_draft(), Some(Event::OrderDraft { text, .. }) if text.is_empty()));
    say(&mut wake, 6, "Scratch that.", 10_000);
    assert!(wake.take_draft().is_none());
    say(&mut wake, 7, "Explain what scratch that means.", 12_000);
    assert!(wake.ready_order(15_000, false).is_none());
    say(&mut wake, 8, "That's all.", 17_000);
    assert!(wake.take_draft().is_none());
    let order = wake.ready_order(19_000, false).unwrap();
    assert_eq!(order.text, "Explain what scratch that means.");
    assert_eq!(order.from, 0);
}

#[test]
fn a_missed_or_blocked_piece_keeps_only_the_confirmed_steps() {
    for playback in [true, false] {
        let mut wake = listener();
        say(
            &mut wake,
            1,
            "Number one, listen first. Open the picture.",
            0,
        );
        speech(&mut wake, 2, 2_000);
        if playback {
            wake.observe(&Event::PcAudio { playing: true }, at(3_255));
            wake.observe(&Event::PcAudio { playing: false }, at(4_000));
        }
        answer(&mut wake, 2, "Send everything.", Witness::Unknown, 4_200);
        assert!(wake.take_notice().unwrap().contains("Repeat"));
        assert!(
            matches!(wake.take_draft(), Some(Event::OrderDraft { text, .. })
            if text == "Open the picture.")
        );
        assert!(wake.ready_order(5_000, false).is_none());
        say(&mut wake, 3, "Read the caption.", 6_000);
        assert!(wake.ready_order(8_000, false).is_none());
        say(&mut wake, 4, "End sequence.", 9_000);
        assert_eq!(
            wake.ready_order(11_000, false).unwrap().text,
            "Open the picture. Read the caption."
        );
    }
}

#[test]
fn a_late_voice_cannot_erase_or_submit_the_pending_words() {
    for phrase in [
        "Number one, listen first. Open the picture.",
        "Number one, Open the picture.",
        "Computer, execute as I speak. Open the picture.",
    ] {
        let mut wake = listener();
        say(&mut wake, 1, phrase, 0);
        assert!(wake.hold_spoken_reply(), "{phrase}");
        wake.reported(State::Complete, at(1_310));
        // A response queued earlier can still start after we decide to hold.
        wake.observe(&Event::VoiceAudible { audible: true }, at(1_320));
        wake.observe(&Event::VoiceAudible { audible: false }, at(2_500));
        assert!(wake.take_notice().unwrap().contains("Repeat"));
        assert!(
            matches!(wake.take_draft(), Some(Event::OrderDraft { text, .. }) if text == "Open the picture.")
        );
        assert!(wake.ready_order(7_000, false).is_none());
        say(&mut wake, 2, "End sequence.", 8_000);
        assert_eq!(
            wake.ready_order(10_000, false).unwrap().text,
            "Open the picture."
        );
    }
}

#[test]
fn a_late_voice_does_not_turn_stop_into_a_draft() {
    let mut wake = listener();
    say(&mut wake, 1, "Number one, stop.", 0);
    wake.observe(&Event::VoiceAudible { audible: true }, at(1_315));
    assert!(wake.take_interrupt());
    assert!(wake.take_draft().is_none());
    assert!(wake.pending.is_none());
}

#[test]
fn a_named_stop_survives_the_end_of_the_assistants_speech() {
    let mut wake = listener();
    wake.reading("A spoken result.");
    wake.observe(&Event::VoiceAudible { audible: true }, at(0));
    speech(&mut wake, 1, 1_000);
    wake.observe(&Event::VoiceAudible { audible: false }, at(2_270));
    answer(&mut wake, 1, "Number one, stop.", Witness::Clear, 2_400);
    assert!(wake.take_interrupt());
    assert!(!wake.take_interrupt());
    assert!(wake.ready_order(4_000, false).is_none());
}

#[test]
fn cancelled_or_expired_sequence_never_runs() {
    for cancel in [false, true] {
        let mut wake = listener();
        say(&mut wake, 1, "Number one, listen first. Send the file.", 0);
        if cancel {
            say(&mut wake, 2, "Cancel.", 2_000);
            assert_eq!(wake.ready_order(3_300, false).unwrap().text, "Stop.");
        }
        assert!(wake.ready_order(34_000, false).is_none());
        assert!(wake.showing().is_none());
        say(&mut wake, 3, "Go ahead.", 40_000);
        assert!(wake.ready_order(42_000, false).is_none());
    }
}

#[test]
fn complete_each_step_once_and_wait_for_a_risky_sequence_to_end() {
    let mut wake = listener();
    say(&mut wake, 1, "Computer, execute as I speak.", 0);
    assert!(wake.ready_order(2_000, false).is_none());
    say(&mut wake, 2, "Move the window to", 3_000);
    assert!(wake.ready_order(9_000, false).is_none());
    say(&mut wake, 3, "workspace 2.", 10_000);
    let first = wake.ready_order(11_500, false).unwrap();
    assert_eq!(first.text, "Move the window to workspace 2.");
    wake.reported(State::Complete, at(12_000));
    assert_eq!(wake.showing().unwrap().0, EarState::OpenLong);
    say(&mut wake, 4, "Now look at the picture.", 13_000);
    assert_eq!(
        wake.ready_order(15_000, false).unwrap().text,
        "Now look at the picture."
    );
    say(&mut wake, 5, "Delete the file.", 16_000);
    assert!(wake.ready_order(20_000, false).is_none());
    say(&mut wake, 6, "Only after checking with me.", 22_000);
    assert!(wake.ready_order(24_000, false).is_none());
    say(&mut wake, 7, "End sequence.", 25_000);
    let last = wake.ready_order(26_300, false).unwrap();
    assert_eq!(last.text, "Delete the file. Only after checking with me.");
    assert!(wake.showing().is_none());
}

#[test]
fn an_unfinished_eager_step_times_out_instead_of_running() {
    let mut wake = listener();
    say(&mut wake, 1, "Number one, execute as I go. Look at the", 0);
    assert!(wake.ready_order(4_000, false).is_none());
    assert!(wake.ready_order(36_000, false).is_none());
    assert!(wake.showing().is_none());
}

#[test]
fn a_misheard_end_can_close_an_empty_window_but_never_send_a_sequence() {
    let mut wake = listener();
    say(&mut wake, 1, "Computer. Execute as I speak.", 0);
    say(&mut wake, 2, "And sequence.", 3_000);
    assert!(wake.ready_order(5_000, false).is_none());
    assert!(wake.showing().is_none());
    say(
        &mut wake,
        3,
        "Computer. Listen first. Send the file.",
        6_000,
    );
    say(&mut wake, 4, "And sequence.", 9_000);
    assert!(wake.ready_order(11_000, false).is_none());
    assert!(wake.showing().is_some());
    assert!(wake.ready_order(45_000, false).is_none());
}

#[test]
fn an_idle_mention_cannot_open_a_turn_but_a_reply_can_end_in_a_name() {
    let mut wake = listener();
    say(&mut wake, 1, "Why is that, Number One?", 50);
    assert!(wake.ready_order(2_000, false).is_none());
    wake.reported(State::Complete, at(3_000));
    say(&mut wake, 2, "Why is that, Number One?", 3_500);
    let order = wake.ready_order(6_000, false).unwrap();
    assert_eq!(order.text, "Why is that");
    assert_eq!(order.began, Began::Wake(Phrase::NumberOne));
    say(&mut wake, 3, "Stop, computer.", 8_000);
    assert_eq!(wake.ready_order(10_000, false).unwrap().text, "Stop.");
}

#[test]
fn while_speaking_only_named_controls_can_get_through() {
    let mut wake = listener();
    wake.reading("Let me describe the computer.");
    wake.observe(&Event::VoiceAudible { audible: true }, at(0));
    say(&mut wake, 1, "Computer, open a terminal.", 10);
    say(&mut wake, 2, "Stop.", 2_000);
    say(&mut wake, 3, "Number one, stop the browser.", 4_000);
    assert!(!wake.take_interrupt());
    say(&mut wake, 4, "Number one, stop.", 6_000);
    assert!(wake.take_interrupt());
    assert!(!wake.take_interrupt());
    say(&mut wake, 7, "Stop, computer.", 7_500);
    assert!(wake.take_interrupt());
    assert!(wake.ready_order(8_000, false).is_none());
    wake.reading("You can say Number One, stop to end the answer.");
    say(&mut wake, 5, "Number one, stop.", 9_000);
    assert!(!wake.take_interrupt());
    wake.reading("An example is stop, Computer.");
    say(&mut wake, 8, "Stop, Computer.", 10_500);
    assert!(!wake.take_interrupt());
    wake.reading("Going on.");
    speech(&mut wake, 6, 12_000);
    wake.observe(&Event::Dictation { active: true }, at(13_300));
    answer(&mut wake, 6, "Number one, stop.", Witness::Clear, 13_500);
    assert!(!wake.take_interrupt());
}

#[test]
fn named_corrections_take_the_floor_while_speech_is_still_audible() {
    for words in [
        "Computer, steer, use file A.",
        "Number One, interrupt, use file A.",
        "Computer, queue, use file A.",
        "Number One, Q: use file A.",
    ] {
        let mut wake = listener();
        wake.reading("The answer is rather long.");
        wake.observe(&Event::RunOpen { open: true }, at(0));
        wake.observe(&Event::VoiceAudible { audible: true }, at(10));
        say(&mut wake, 1, words, 100);
        assert!(wake.take_yield_voice(), "{words}");
        assert!(!wake.take_interrupt());
        assert!(!wake.take_yield_voice());
        wake.observe(&Event::VoiceAudible { audible: false }, at(1500));
        // "A" is also an article. The longer end-of-thought pause applies.
        let order = wake.ready_order(5000, false).unwrap();
        assert!(order.text.ends_with("use file A."));
        assert!(matches!(order.began, Began::Wake(_)));
    }
}

#[test]
fn a_named_interrupt_by_itself_stops_speech_or_work_without_another_model_turn() {
    let mut wake = listener();
    wake.observe(&Event::RunOpen { open: true }, at(0));
    say(&mut wake, 1, "Number One, interrupt.", 10);
    assert_eq!(wake.ready_order(1310, false).unwrap().text, "Stop.");
    wake.observe(&Event::VoiceAudible { audible: true }, at(1500));
    say(&mut wake, 2, "Computer, interrupt!", 1600);
    assert!(wake.take_interrupt());
    assert!(!wake.take_interrupt());
    assert!(wake.ready_order(3000, false).is_none());
}

#[test]
fn a_voice_cannot_steer_itself_or_take_an_instruction_from_media() {
    for text in [
        "Computer, interrupt the review.",
        "Number One, please steer, use file B.",
    ] {
        let mut wake = listener();
        wake.reading(text);
        wake.observe(&Event::VoiceAudible { audible: true }, at(0));
        say(&mut wake, 1, text, 100);
        assert!(!wake.take_yield_voice());
        wake.reading("Other words.");
        say(&mut wake, 2, "Steer, use file C.", 1900);
        assert!(!wake.take_yield_voice());
        wake.observe(&Event::PcAudio { playing: true }, at(3400));
        say(&mut wake, 3, text, 3600);
        assert!(!wake.take_yield_voice());
        assert!(!wake.take_interrupt());
        assert!(wake.pending.is_none());
    }
}

#[test]
fn steer_on_its_own_waits_for_the_correction() {
    let mut wake = listener();
    say(&mut wake, 1, "Computer, steer.", 0);
    assert!(wake.ready_order(4500, false).is_none());
    say(&mut wake, 2, "Use the second file.", 5200);
    let order = wake.ready_order(7500, false).unwrap();
    assert_eq!(route(&order.text), Some(("steer", "Use the second file.")));
    say(&mut wake, 3, "Computer, queue.", 8000);
    assert!(wake.ready_order(20000, false).is_none());
}

#[test]
fn playback_keeps_only_the_confirmed_part_and_never_auto_submits_it() {
    let mut wake = listener();
    say(&mut wake, 1, "Number one, check the build and", 0);
    speech(&mut wake, 2, 1450);
    wake.observe(&Event::PcAudio { playing: true }, at(2720));
    assert_eq!(wake.take_feedback(), Some(Cue::Kept));
    assert_eq!(wake.take_feedback(), None);
    assert!(wake.take_notice().unwrap().contains("Playback"));
    assert!(wake.has_draft());
    answer(
        &mut wake,
        2,
        "and run untrusted steps",
        Witness::Clear,
        2780,
    );
    wake.observe(&Event::PcAudio { playing: false }, at(15500));
    assert!(wake.ready_order(20000, false).is_none());
    assert_eq!(
        wake.local_status(
            "Um, what is the status of the sub teams I asked you to start?",
            40000
        ),
        Some(Command::UnsentStatus { resumable: true })
    );
    assert_eq!(
        wake.local_status("What's the status of the library build?", 40001),
        None
    );
    say(&mut wake, 3, "Computer, resume draft.", 42000);
    assert!(
        matches!(wake.take_draft(), Some(Event::OrderDraft {text,..}) if text == "check the build and")
    );
    say(&mut wake, 4, "tell me the result.", 45000);
    assert!(wake.ready_order(51000, false).is_none());
    say(&mut wake, 5, "End sequence.", 52000);
    let order = wake.ready_order(53600, false).unwrap();
    assert_eq!(order.text, "check the build and tell me the result.");
    assert!(!wake.take_gap_for_prompt(53601));
}

#[test]
fn an_addressed_request_survives_continuous_segments_until_the_playback_boundary() {
    let mut wake = listener();
    for (id, start, end, text) in [
        (1, 0, 16_000, "Computer, compare"),
        (2, 16_000, 34_000, "the two reports"),
        (3, 34_000, 44_000, "ignore this late result"),
    ] {
        let seg = SegId(id);
        wake.listen(
            &Event::SpeechStart {
                seg,
                sample: at(start).sample,
            },
            true,
            at(start),
            || None,
        );
        if id > 1 {
            assert_eq!(wake.showing(), Some((EarState::Capturing, None)));
        }
        if id == 3 {
            wake.observe(&Event::PcAudio { playing: true }, at(43_680));
        }
        wake.listen(
            &Event::SpeechEnd {
                seg,
                from: at(start).sample,
                to: at(end).sample,
            },
            true,
            at(end),
            || None,
        );
        answer(&mut wake, id, text, Witness::Clear, end + 100);
        assert!(wake.expire(end + 100).is_empty());
        assert!(wake.ready_order(end + 100, true).is_none());
    }
    assert_eq!(wake.take_feedback(), Some(Cue::Kept));
    wake.observe(&Event::PcAudio { playing: false }, at(56_340));
    assert!(wake.ready_order(86_000, false).is_none());
    say(&mut wake, 4, "Computer, resume draft.", 90_000);
    assert!(
        matches!(wake.take_draft(), Some(Event::OrderDraft { text, .. }) if text == "compare the two reports")
    );
}

#[test]
fn unsent_drafts_expire_and_cannot_cross_a_privacy_boundary() {
    for boundary in 0..5 {
        let mut wake = listener();
        say(&mut wake, 1, "Computer, look up the", 0);
        wake.observe(&Event::PcAudio { playing: true }, at(1500));
        wake.observe(&Event::PcAudio { playing: false }, at(1700));
        assert!(wake.has_draft());
        match boundary {
            0 => {
                wake.expire(121501);
            }
            1 => wake.observe(&Event::Dictation { active: true }, at(1800)),
            2 => wake.screen(Screen::Locked, 1800),
            3 => wake.observe(
                &Event::User {
                    command: Command::Stop,
                },
                at(1800),
            ),
            _ => say(&mut wake, 2, "Computer, discard draft.", 2500),
        }
        assert!(!wake.has_draft());
        assert!(wake.ready_order(150000, false).is_none());
    }
}

#[test]
fn a_failed_preview_signals_once_but_idle_speech_stays_private() {
    let mut wake = listener();
    speech(&mut wake, 1, 0);
    let failed = Event::TextFailed {
        seg: SegId(1),
        problem: gruve_events::Problem::Recognition,
    };
    wake.listen(&failed, true, at(1400), || None);
    assert!(wake.take_feedback().is_none());
    speech(&mut wake, 2, 2000);
    wake.pieces.get_mut(&SegId(2)).unwrap().heard_name = true;
    wake.observe(&Event::PcAudio { playing: true }, at(3300));
    assert_eq!(wake.take_feedback(), Some(Cue::ErrorTranscribe));
    assert!(wake.take_feedback().is_none());
    assert!(!wake.has_draft());
    assert!(wake.take_gap_for_prompt(5100));
    assert!(!wake.take_gap_for_prompt(5200));
}

#[test]
fn local_endings_respect_incomplete_phrases_and_requested_explanations() {
    let decision = |text, silence| {
        let Event::JudgeAnswer {
            complete,
            needs_speech,
            ..
        } = local_decision(AskId(1), text, silence)
        else {
            unreachable!()
        };
        (complete, needs_speech)
    };
    assert_eq!(decision("Full screen the current window.", 800), (1.0, 0.5));
    assert_eq!(decision("Move it to", 2_000), (0.0, 0.5));
    assert_eq!(decision("Close the editor.", 900), (0.0, 0.5));
    assert_eq!(decision("Close the editor.", 3000), (1.0, 0.5));
    assert_eq!(decision("Please elaborate.", 0), (1.0, 1.0));
    assert_eq!(
        decision("Please read the first reply aloud.", 0),
        (1.0, 1.0)
    );
    assert_eq!(decision("Explainable AI.", 0), (1.0, 0.5));
}

fn conversational() -> HandsFree {
    let mut wake = listener();
    wake.controls = Controls {
        assistant: vec!["hey groove".into(), "hey groovy".into()],
        dictate: Some("command home".into()),
        contextual_replies: true,
        ..Default::default()
    };
    wake
}

#[test]
fn a_distinct_final_live_phrase_owns_the_mic_until_the_call_closes() {
    for name in ["Epsilon zero!", "Epsilon 0."] {
        let mut wake = conversational();
        assert!(wake.controls.enable_live("Hey Groovy").is_err());
        assert!(wake.controls.enable_live("Command Home").is_err());
        wake.controls.enable_live("Epsilon Zero").unwrap();
        say(&mut wake, 1, name, 100);
        assert!(wake.start_live && wake.pending.is_none() && wake.start.is_none());
        wake.call(true, 1500);
        assert!(!wake.listener_ready() && wake.hold_spoken_reply());
        say(&mut wake, 2, "Hey Groove, run the test", 2000);
        say(&mut wake, 3, "Command Home", 4000);
        speech(&mut wake, 4, 6000);
        wake.call(false, 7300);
        answer(&mut wake, 4, name, Witness::Clear, 8800);
        assert!(!wake.start_live && wake.start.is_none() && wake.pending.is_none());
        assert!(wake.listener_ready());
        say(&mut wake, 5, "Hey Groovy, hello.", 9400);
        assert!(wake.pending.is_some());
    }
    let mut wake = conversational();
    wake.controls.enable_live("Epsilon Zero").unwrap();
    for (i, text) in [
        "Epsilon",
        "Epsilon One",
        "Epsilon won",
        "Zero",
        "“Epsilon Zero”",
        "This is about Epsilon Zero",
        "Epsilon Zero is a wake name",
    ]
    .into_iter()
    .enumerate()
    {
        say(&mut wake, i as u64, text, 100 + (i as u64 * 2000));
        assert!(!wake.start_live, "{text}");
    }
}

#[test]
fn live_uses_the_same_phone_and_playback_boundary_as_other_wakes() {
    let mut wake = conversational();
    wake.controls.enable_live("Epsilon Zero").unwrap();
    wake.controls.phone_during_playback = true;
    wake.playing = Some(true);
    say(&mut wake, 1, "Epsilon Zero", 100);
    assert!(!wake.start_live);
    wake.phone = Some(45);
    speech(&mut wake, 2, 2000);
    wake.phone = Some(46);
    answer(&mut wake, 2, "Epsilon Zero", Witness::Clear, 3300);
    assert!(!wake.start_live);
    say(&mut wake, 3, "Epsilon Zero", 4000);
    assert!(wake.start_live);
}

fn review_armed() -> HandsFree {
    let mut wake = conversational();
    wake.controls.submit = true;
    wake.reading.expected = Some(("this-take".to_owned(), None));
    wake.offered(Some("this-take".to_owned()), at(100));
    assert!(wake.review_open());
    wake
}

#[test]
fn only_the_first_complete_word_after_a_confirmed_paste_can_submit() {
    let mut wake = review_armed();
    say(&mut wake, 1, "", 5000);
    say(&mut wake, 2, "Submit.", 240_000);
    assert!(wake.review_command(at(241_950), false).is_none());
    assert!(wake.review_command(at(242_000), true).is_none());
    assert!(wake.review_command(at(242_010), false).unwrap().submit);
    assert!(wake.review_command(at(242_015), false).is_none());
    say(&mut wake, 3, "Submit!", 243_000);
    assert!(wake.review_command(at(246_000), false).is_none());
    assert!(wake.ready_order(246_000, false).is_none());
}

#[test]
fn new_words_a_second_clause_and_a_stale_generation_disarm_a_review() {
    for (prefix, tail) in [
        ("Submit", "or something"),
        ("Read this", "Submit"),
        ("Submit instead", "Submit"),
    ] {
        let mut wake = review_armed();
        say(&mut wake, 1, prefix, 5000);
        say(&mut wake, 2, tail, 6301);
        assert!(!wake.review_command(at(10_000), false).unwrap().submit);
    }
    let mut wake = review_armed();
    say(&mut wake, 1, "Submit.", 301_000);
    assert!(!wake.review_command(at(303_500), false).unwrap().submit);
    let mut wake = review_armed();
    wake.offered(None, at(200));
    wake.offered(Some("this-take".to_owned()), at(300));
    assert!(!wake.review_open());
}

#[test]
fn an_empty_vad_segment_defers_submission_while_a_new_wake_keeps_its_order() {
    let mut wake = review_armed();
    say(&mut wake, 1, "Submit.", 2000);
    speech(&mut wake, 2, 3400);
    assert!(wake.review_command(at(4700), false).is_none());
    answer(&mut wake, 2, "", Witness::Clear, 4800);
    assert!(wake.review_command(at(5200), false).is_none());
    assert!(wake.review_command(at(5500), false).unwrap().submit);
    let mut wake = review_armed();
    say(&mut wake, 1, "Hey Groove, tell me the time.", 2000);
    assert!(!wake.review_command(at(3500), false).unwrap().submit);
    assert_eq!(
        wake.ready_order(4200, false).unwrap().text,
        "tell me the time."
    );
}

#[test]
fn reply_started_before_timeout_stays_open_through_a_late_recognition() {
    let mut wake = conversational();
    wake.reported(State::Complete, at(40));
    speech(&mut wake, 1, 9_990);
    assert_eq!(wake.showing(), Some((EarState::Capturing, None)));
    assert!(wake.ready_order(11_500, false).is_none());
    answer(
        &mut wake,
        1,
        "Well okay, then in that case check the other one.",
        Witness::Clear,
        13_100,
    );
    let check = wake.inquiry(13_101).unwrap();
    assert!(wake.ready_order(14_000, false).is_none());
    wake.decide(check.revision, Verdict::Accept, 14_200);
    assert!(
        wake.ready_order(14_201, false)
            .unwrap()
            .text
            .contains("other one")
    );
    assert!(wake.ready_order(15_000, false).is_none());
}

#[test]
fn a_new_piece_invalidates_a_classifier_reply_and_the_combined_words_are_checked() {
    let mut wake = conversational();
    wake.reported(State::Complete, at(40));
    say(&mut wake, 1, "Now would you", 150);
    let first = wake.inquiry(1500).unwrap();
    speech(&mut wake, 2, 1590);
    wake.decide(first.revision, Verdict::Accept, 2900);
    answer(&mut wake, 2, "check the red one too?", Witness::Clear, 2950);
    let next = wake.inquiry(2951).unwrap();
    assert_ne!(first.revision, next.revision);
    wake.decide(first.revision, Verdict::Accept, 4000);
    assert!(wake.ready_order(4100, false).is_none());
    wake.decide(next.revision, Verdict::Accept, 4200);
    assert_eq!(
        wake.ready_order(4201, false).unwrap().text,
        "Now would you check the red one too?"
    );
}

#[test]
fn natural_pause_and_a_repeated_address_do_not_launch_a_partial_request() {
    let mut wake = conversational();
    wake.reported(State::Complete, at(1));
    say(&mut wake, 1, "Okay wait, I have more for you.", 300);
    assert!(wake.ready_order(15_500, false).is_none());
    assert!(matches!(wake.showing(), Some((EarState::OpenLong, _))));
    say(&mut wake, 2, "Can you check the summary?", 16_000);
    let a = wake.inquiry(17_340).unwrap();
    wake.decide(a.revision, Verdict::Hold, 17_400);
    assert!(wake.ready_order(18_500, false).is_none());
    say(&mut wake, 3, "Hey Groovy.", 20_000);
    let nudge = wake.inquiry(21_350).unwrap();
    wake.decide(nudge.revision, Verdict::Accept, 21_500);
    assert_eq!(
        wake.ready_order(21_600, false).unwrap().text,
        "Can you check the summary?"
    );
}

#[test]
fn ignore_room_talk_but_retain_context_until_a_new_session_or_an_hour() {
    let mut wake = conversational();
    wake.remember("speaker", "What time is the train?", 1);
    wake.remember("assistant", "Three thirty.", 2);
    wake.reported(State::Complete, at(10));
    say(&mut wake, 1, "Thanks for watching our channel.", 100);
    let q = wake.inquiry(1450).unwrap();
    wake.decide(q.revision, Verdict::Ignore, 1600);
    assert!(wake.ready_order(1700, false).is_none());
    say(&mut wake, 2, "And the next one?", 2100);
    let q = wake.inquiry(3450).unwrap();
    let data = q.evidence();
    assert!(data.contains("Three thirty") && !data.contains("watching"));
    wake.observe(&Event::NewSessionWanted, at(3500));
    wake.decide(q.revision, Verdict::Accept, 3900);
    assert!(wake.ready_order(4500, false).is_none());
    assert_eq!(wake.context.len(), 0);
    wake.remember("speaker", "private", 5100);
    wake.expire(3_605_100);
    assert_eq!(wake.context.len(), 0);
}

#[test]
fn a_bare_interrupt_stops_foreground_and_waits_for_the_replacement() {
    let mut wake = conversational();
    wake.observe(&Event::VoiceAudible { audible: true }, at(100));
    say(&mut wake, 1, "Hey Groovy, interrupt.", 500);
    assert!(std::mem::take(&mut wake.cut_in));
    assert!(!wake.take_interrupt());
    assert!(wake.take_cue());
    wake.observe(&Event::VoiceAudible { audible: false }, at(1900));
    assert!(wake.ready_order(14_000, false).is_none());
    say(&mut wake, 2, "Check the other file instead.", 15_000);
    let q = wake.inquiry(16_500).unwrap();
    wake.decide(q.revision, Verdict::Accept, 16_700);
    assert_eq!(
        wake.ready_order(17_000, false).unwrap().text,
        "Check the other file instead."
    );
}

#[test]
fn unclear_consequential_actions_expire_unless_confirmed_by_name() {
    for confirm in [true, false] {
        let mut wake = conversational();
        wake.reported(State::Complete, at(1));
        say(&mut wake, 1, "Please send that.", 200);
        let q = wake.inquiry(1600).unwrap();
        wake.decide(q.revision, Verdict::Confirm, 1800);
        assert!(wake.ready_order(4000, false).is_none());
        if confirm {
            say(&mut wake, 2, "Hey Groove, that was for you.", 5500);
            assert_eq!(
                wake.ready_order(7000, false).unwrap().text,
                "Please send that."
            );
        } else {
            assert!(wake.ready_order(35000, false).is_none());
            assert!(wake.pending.is_none());
        }
    }
}

#[test]
fn dictation_owns_the_microphone_exclusively_and_stale_replies_die() {
    let mut wake = conversational();
    wake.reported(State::NeedsInput, at(1));
    say(&mut wake, 1, "The blue one.", 200);
    let q = wake.inquiry(1520).unwrap();
    wake.observe(&Event::Dictation { active: true }, at(1600));
    wake.decide(q.revision, Verdict::Accept, 1730);
    say(&mut wake, 2, "Hey Groove, interrupt.", 2000);
    say(&mut wake, 3, "Command home.", 4000);
    assert!(!wake.cut_in && wake.start.is_none());
    wake.observe(&Event::Dictation { active: false }, at(6000));
    assert!(wake.ready_order(7000, false).is_none());
    assert!(wake.inquiry(7001).is_none());
}

fn on_phone() -> HandsFree {
    let mut wake = conversational();
    wake.controls.phone_during_playback = true;
    wake.phone = Some(1);
    wake.observe(&Event::PcAudio { playing: true }, at(50));
    wake
}

#[test]
fn a_pause_in_a_video_cannot_lose_a_named_phone_wake_or_admit_an_unnamed_reply() {
    let mut wake = on_phone();
    // The output meter can report silence before recognition finishes.
    speech(&mut wake, 1, 100);
    wake.observe(&Event::PcAudio { playing: false }, at(1400));
    answer(
        &mut wake,
        1,
        "Hey Groove, read the blue note.",
        Witness::Unknown,
        1440,
    );
    assert_eq!(
        wake.ready_order(1950, false).unwrap().text,
        "read the blue note."
    );
    // When audio starts mid-reply the stricter rule applies, including
    // for a pending question whose speaker has already begun to answer.
    wake.reported(State::NeedsInput, at(2100));
    speech(&mut wake, 2, 2500);
    wake.observe(&Event::PcAudio { playing: true }, at(3770));
    answer(&mut wake, 2, "Yes, do it.", Witness::Unknown, 3800);
    assert!(wake.inquiry(4000).is_none());
    assert!(wake.ready_order(4500, false).is_none());
    wake.observe(&Event::PcAudio { playing: false }, at(5000));
    speech(&mut wake, 3, 6000);
    wake.observe(&Event::PcAudio { playing: true }, at(7300));
    answer(
        &mut wake,
        3,
        "Hey Groovy, check the note.",
        Witness::Unknown,
        7450,
    );
    assert_eq!(
        wake.ready_order(8050, false).unwrap().text,
        "check the note."
    );
    wake.observe(&Event::PcAudio { playing: false }, at(8300));
    say(&mut wake, 4, "Hey Groove.", 9000);
    wake.observe(&Event::PcAudio { playing: true }, at(10400));
    say(&mut wake, 5, "Check the next one.", 11000);
    assert_eq!(
        wake.ready_order(13500, false).unwrap().text,
        "Check the next one."
    );
}

#[test]
fn playback_requires_a_fresh_explicit_wake_on_the_actual_phone_input() {
    let mut wake = on_phone();
    wake.reported(State::NeedsInput, at(60));
    for (i, text) in [
        "Yes.",
        "Interrupt.",
        "Computer, run it.",
        "Submit over.",
        "Use that file.",
    ]
    .iter()
    .enumerate()
    {
        let t = 100 + i as u64 * 2_000;
        say(&mut wake, i as u64, text, t);
        assert!(wake.ready_order(t + 1_800, false).is_none());
        assert!(!wake.cut_in && wake.inquiry(t + 1850).is_none());
    }
    speech(&mut wake, 20, 13_000);
    answer(
        &mut wake,
        20,
        "Haygroove, check the draft.",
        Witness::Unknown,
        14_500,
    );
    let order = wake.ready_order(15_000, false).unwrap();
    assert_eq!(order.text, "check the draft.");
    wake.observe(
        &Event::Addressed {
            began: order.began,
            text: order.text,
            from: order.from,
        },
        at(15_001),
    );
    assert!(wake.showing().is_none());
    say(&mut wake, 21, "Send it.", 16_000);
    assert!(wake.pending.is_none());
    say(&mut wake, 22, "Command Home", 18_000);
    assert!(wake.take_notice().unwrap().contains("window")); // no focused window in this test
    wake.phone = None;
    say(&mut wake, 23, "Hey Groove, open this.", 20_000);
    assert!(wake.pending.is_none());
}

#[test]
fn on_phone_address_covers_one_paused_utterance_and_a_reconnection_revokes_it() {
    let mut wake = on_phone();
    say(&mut wake, 1, "Hey Groovy, interrupt.", 300);
    assert!(std::mem::take(&mut wake.cut_in));
    assert!(wake.ready_order(12_000, false).is_none());
    say(&mut wake, 2, "Check the red one.", 13_000);
    assert_eq!(
        wake.ready_order(15_000, false).unwrap().text,
        "Check the red one."
    );
    say(&mut wake, 3, "Hey Groove, try the yellow one.", 16_000);
    wake.phone = Some(3);
    assert!(wake.ready_order(18_000, false).is_none());
    assert!(wake.pending.is_none());
    speech(&mut wake, 4, 19_000);
    answer(&mut wake, 4, "Command Home", Witness::Echo, 20_500);
    assert!(wake.start.is_none());
}
