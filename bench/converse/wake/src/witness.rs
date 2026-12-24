//! Sends the scenes that `scenes.py` mixed through all three checks.

use gruve_wake::{SAMPLE_RATE, judge_segment, judge_wake, listen_to_playback, remove_playback};

use crate::{audio, confirm};

/// How much of the PC's sound counts, before and after the moment of noticing.
const PLAYBACK_BEFORE: usize = SAMPLE_RATE as usize * 3 / 2;
const PLAYBACK_AFTER: usize = SAMPLE_RATE as usize * 8 / 10;

/// The phrase begins this long after the beginning of a scene.
const LEAD: usize = SAMPLE_RATE as usize * 3;

/// The spotter notices a phrase at most this long after its end.
const LATE: usize = SAMPLE_RATE as usize * 2;

/// `hits` is what the spotter noticed in the microphone of the scenes. Prints a line for each hit,
/// and one for each scene without any: the kind of the scene, how much louder the person is, the
/// number of the scene, whether it noticed the call or something else, whether the second listen
/// found the phrase, what the witness says of it, what the witness says of the whole scene, the
/// words before the phrase that are left after removing those of the PC, the words of the person,
/// and what was heard of the scene and of the PC.
pub fn print(recogniser: &str, lead_in_ms: &str, folder: &str, hits: &str) {
    let microphone = audio::read(&format!("{folder}/microphone.s16"));
    let monitor = audio::read(&format!("{folder}/monitor.s16"));
    let hits = confirm::read_rows(hits);
    let mut recogniser = confirm::load(recogniser, lead_in_ms);

    let scenes = confirm::read_rows(&format!("{folder}/scenes.tsv"));
    for (number, row) in scenes.iter().enumerate() {
        let [begin, phrase_end, end] = [3, 4, 5].map(|at| row[at].parse::<usize>().unwrap());
        let call = begin + LEAD..phrase_end + LATE;

        let said = listen_to_playback(&monitor[begin..end], |heard| recogniser.recognise(heard));
        let segment = recogniser
            .recognise(&microphone[begin..end])
            .unwrap_or_default();
        let whole = judge_segment(&segment, said.as_deref());
        let said = said.unwrap_or_default();
        let print = |noticed: &str, found: &str, witness: &str, before: &str| {
            println!(
                "{}\t{}\t{number}\t{noticed}\t{found}\t{witness}\t{whole:?}\t{before}\t{}\t{segment}\t{said}",
                row[0], row[1], row[6],
            );
        };

        let mut is_quiet = true;
        for hit in &hits {
            let noticed_at: usize = hit[1].parse().unwrap();
            if !(begin..end).contains(&noticed_at) {
                continue;
            }
            is_quiet = false;
            let is_call = hit[0] == row[2] && call.contains(&noticed_at);
            let noticed = if is_call { "call" } else { "something else" };
            let phrase = confirm::find_phrase(&hit[0]);
            let answers = confirm::ask(&mut recogniser, phrase, &microphone, begin, noticed_at);

            let around_wake = noticed_at.saturating_sub(PLAYBACK_BEFORE)
                ..(noticed_at + PLAYBACK_AFTER).min(monitor.len());
            let said_at_wake =
                listen_to_playback(&monitor[around_wake], |heard| recogniser.recognise(heard));
            let witness = format!("{:?}", judge_wake(phrase, said_at_wake.as_deref()));
            match answers.last {
                Ok(around) => {
                    let before = remove_playback(&around.before, &said).join(" ");
                    print(noticed, "found", &witness, &before);
                }
                Err(_) => print(noticed, "dropped", &witness, ""),
            }
        }
        if is_quiet {
            print("nothing", "-", "-", "");
        }
    }
}
