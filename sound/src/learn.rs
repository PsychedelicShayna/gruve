//! Teaches the cues: first each one with its meaning, then a quiz that needs one key per answer.

use std::hash::{BuildHasher, RandomState};
use std::io::{Read, stdin};

use anyhow::{Context, Result};
use gruve_sound::{Cue, Pack, State};
use rustix::termios::{self, LocalModes, OptionalActions, Termios};

use crate::player::Player;

const QUESTIONS: usize = 12;
const CHOICES: usize = 4;
const CONTROL_C: u8 = 3;

fn meaning(cue: Cue) -> &'static str {
    match cue {
        Cue::Listening => "go ahead, I am listening",
        Cue::Transcribing => "recording closed, recognising it",
        Cue::Transcribed => "the text is there, cleaning it up",
        Cue::Sent => "delivered",
        Cue::Closed => "no longer listening",
        Cue::Kept => "heard and kept, but not sent",
        Cue::Working => "still busy",
        Cue::Raw => "clean-up failed, going on with the raw text",
        Cue::ErrorTranscribe => "error: could not be turned into text",
        Cue::ErrorSend => "error: did not arrive",
        Cue::ErrorAction => "error: something GRUVE was doing failed",
        Cue::ErrorEngine => "error: microphone or engine gone",
        Cue::Say(State::Received) => "order understood",
        Cue::Say(State::Progress) => "one step done, going on",
        Cue::Say(State::Yes) => "yes",
        Cue::Say(State::No) => "no",
        Cue::Say(State::Holding) => "done, I have it. What now?",
        Cue::Say(State::NeedsInput) => "I need you",
        Cue::Say(State::Unclear) => "I did not understand",
        Cue::Say(State::Declined) => "no, I will not do that",
        Cue::Say(State::Failed) => "I tried and could not",
        Cue::Say(State::Cancelled) => "stopped",
        Cue::Say(State::Complete) => "all done, nothing left",
        Cue::Attention => "call me when you are ready",
    }
}

fn shuffle<T: std::hash::Hash>(items: &mut [T]) {
    let random = RandomState::new();
    items.sort_by_cached_key(|item| random.hash_one(item));
}

/// The right cue among others, in random order.
fn choose_answers(right: Cue) -> Vec<Cue> {
    let mut others: Vec<Cue> = Cue::ALL.into_iter().filter(|&cue| cue != right).collect();
    shuffle(&mut others);
    others.truncate(CHOICES - 1);
    others.push(right);
    shuffle(&mut others);
    others
}

/// Reads single keys without Enter, and restores the terminal when dropped.
struct Keys {
    before: Termios,
}

impl Keys {
    fn open() -> Result<Keys> {
        let before = termios::tcgetattr(stdin()).context("learn needs a terminal")?;
        let mut single_keys = before.clone();
        // Without ISIG, Ctrl-C arrives as a key and cannot leave the terminal changed.
        single_keys.local_modes -= LocalModes::ICANON | LocalModes::ECHO | LocalModes::ISIG;
        termios::tcsetattr(stdin(), OptionalActions::Flush, &single_keys)?;
        Ok(Keys { before })
    }

    fn next(&self) -> Result<u8> {
        let mut key = [0];
        stdin().read_exact(&mut key)?;
        Ok(key[0])
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(stdin(), OptionalActions::Now, &self.before);
    }
}

fn introduce_cues(player: &Player) -> Result<()> {
    for cue in Cue::ALL {
        match cue {
            Cue::Listening => println!("GRUVE itself: high and held."),
            Cue::ErrorTranscribe => println!("\nErrors: count the buzzes."),
            Cue::Say(State::Received) => println!(
                "\nThe assistant: bells. Ending high, they wait for you. Ending low, they are done."
            ),
            _ => {}
        }
        println!("  {}", meaning(cue));
        player.play(cue)?;
        std::thread::sleep(std::time::Duration::from_millis(700));
    }
    Ok(())
}

/// Asks until there is an answer. `None` means that the person wants to stop.
fn ask(player: &Player, keys: &Keys, right: Cue) -> Result<Option<Cue>> {
    let answers = choose_answers(right);
    for (index, answer) in answers.iter().enumerate() {
        println!("  {} {}", index + 1, meaning(*answer));
    }

    player.play(right)?;
    loop {
        match keys.next()? {
            b' ' => player.play(right)?,
            b'q' | CONTROL_C => return Ok(None),
            key => {
                let index = usize::from(key.wrapping_sub(b'1'));
                if let Some(answer) = answers.get(index) {
                    return Ok(Some(*answer));
                }
            }
        }
    }
}

fn run_quiz(player: &Player) -> Result<()> {
    let keys = Keys::open()?;
    let mut questions = Cue::ALL;
    shuffle(&mut questions);
    let mut right_answers = 0;

    println!("\nQuiz. Press the number of what you hear, space to hear it again, q to stop.");
    for (index, &right) in questions[..QUESTIONS].iter().enumerate() {
        println!("\n{} of {QUESTIONS}", index + 1);
        let Some(answer) = ask(player, &keys, right)? else {
            return Ok(());
        };

        if answer == right {
            right_answers += 1;
            println!("Right.");
        } else {
            println!("No, that was: {}. Once more:", meaning(right));
            player.play(right)?;
        }
    }
    println!("\n{right_answers} of {QUESTIONS} right.");
    Ok(())
}

pub fn learn(pack: &Pack) -> Result<()> {
    let player = Player::open(pack)?;
    introduce_cues(&player)?;
    run_quiz(&player)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_offers_the_right_answer_once() {
        for right in Cue::ALL {
            let answers = choose_answers(right);
            assert_eq!(answers.len(), CHOICES);
            assert_eq!(answers.iter().filter(|&&answer| answer == right).count(), 1);
        }
    }

    #[test]
    fn no_two_cues_mean_the_same() {
        let mut meanings = Cue::ALL.map(meaning).to_vec();
        meanings.sort_unstable();
        meanings.dedup();
        assert_eq!(meanings.len(), Cue::ALL.len());
    }
}
