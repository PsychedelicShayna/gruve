//! Sends the scenes that `scenes.py` mixed through all three checks.

use gruve_wake::{SAMPLE_RATE, judge_segment, judge_wake, listen_to_playback, remove_playback};

use crate::{audio, confirm};

/// How much of the PC's sound counts, before and after the moment of noticing.
const PLAYBACK_BEFORE: usize = SAMPLE_RATE as usize * 3 / 2;
const PLAYBACK_AFTER: usize = SAMPLE_RATE as usize * 8 / 10;

/// `hits` is what the spotter noticed in the microphone of the scenes. Prints per scene: its
/// kind, how much louder the person is, whether the spotter noticed the phrase, whether the second
/// listen found it, what the witness says of it, the words before the phrase that are left after
/// removing those of the PC, what the witness says of the whole scene, the words of the person,
/// and what was heard of the scene and of the PC.
pub fn print(recogniser: &str, lead_in_ms: &str, folder: &str, hits: &str) {
    let microphone = audio::read(&format!("{folder}/microphone.s16"));
    let monitor = audio::read(&format!("{folder}/monitor.s16"));
    let hits = confirm::read_rows(hits);
    let mut recogniser = confirm::load(recogniser, lead_in_ms);

    for row in confirm::read_rows(&format!("{folder}/scenes.tsv")) {
        let [begin, end] = [3, 5].map(|column| row[column].parse::<usize>().unwrap());
        let noticed_at = hits
            .iter()
            .filter(|hit| hit[0] == row[2])
            .map(|hit| hit[1].parse::<usize>().unwrap())
            .find(|at| (begin..end).contains(at));

        let said = listen_to_playback(&monitor[begin..end], |heard| recogniser.recognise(heard));
        let segment = recogniser
            .recognise(&microphone[begin..end])
            .unwrap_or_default();

        let mut judged = [String::from("-"), String::from("-"), String::from("-")];
        if let Some(noticed_at) = noticed_at {
            let phrase = confirm::find_phrase(&row[2]);
            let answers = confirm::ask(&mut recogniser, phrase, &microphone, begin, noticed_at);

            let around_wake = noticed_at.saturating_sub(PLAYBACK_BEFORE)
                ..(noticed_at + PLAYBACK_AFTER).min(monitor.len());
            let said_at_wake =
                listen_to_playback(&monitor[around_wake], |heard| recogniser.recognise(heard));
            judged[1] = format!("{:?}", judge_wake(phrase, said_at_wake.as_deref()));
            judged[0] = match answers.last {
                Ok(around) => {
                    let said = said.as_deref().unwrap_or("");
                    judged[2] = remove_playback(&around.before, said).join(" ");
                    "found".into()
                }
                Err(_) => "dropped".into(),
            };
        }

        println!(
            "{}\t{}\t{}\t{}\t{:?}\t{}\t{segment}\t{}",
            row[0],
            row[1],
            if noticed_at.is_some() {
                "noticed"
            } else {
                "missed"
            },
            judged.join("\t"),
            judge_segment(&segment, said.as_deref()),
            row[6],
            said.unwrap_or_default(),
        );
    }
}
