//! The first of the local checks: a small model that listens all the time and notices when
//! something sounds like a wake phrase. It is tuned to notice too much rather than too little.

use std::{collections::HashSet, error, fmt, fs, path::Path};

use gruve_events::Phrase;
use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, OnlineStream, OnlineTransducerModelConfig,
};

use crate::SAMPLE_RATE;

/// The spotter takes this many samples at a time, 32 ms. So it knows where it noticed something, no
/// matter how much it is given at once.
const PIECE: usize = 512;

/// Something that sounded like a wake phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spotted<Label = Phrase> {
    pub phrase: Label,
    /// Where the spotter was in the sound when it noticed it, at most 512 samples late. The phrase
    /// ended shortly before.
    pub noticed_at: u64,
}

/// The files of the model are missing, or are not those of the model this crate expects.
#[derive(Debug)]
pub struct CannotLoad;

impl fmt::Display for CannotLoad {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "the wake word model could not be loaded")
    }
}

impl error::Error for CannotLoad {}

/// One way to say a wake phrase, in the units that a model knows.
#[derive(Clone, Debug)]
pub struct Sound<Label = Phrase> {
    pub phrase: Label,
    /// Units from the model's `tokens.txt`, separated by spaces.
    pub units: String,
    /// How sure the model must be on average, from 0 to 1.
    pub threshold: f32,
}

/// Which files make up a model, and how it is told what to notice.
#[derive(Clone, Debug)]
pub struct Model<Label = Phrase> {
    pub encoder: String,
    pub decoder: String,
    pub joiner: String,
    pub sounds: Vec<Sound<Label>>,
    /// Above 1, the model prefers to follow a wake phrase over anything else it might hear.
    pub eagerness: f32,
    /// How many ways to understand the sound it follows at the same time.
    pub paths: u8,
    /// How many steps of 40 ms without a new sound must follow the phrase, less one.
    pub pause: u8,
}

/// Each phrase as people in different places say it, in the units of the chosen model: with a soft
/// "t" as in America, and with the vowels and the silent "r" of England.
const PRONUNCIATIONS: [(Phrase, &str); 10] = [
    (Phrase::Computer, "K AH0 M P Y UW1 T ER0"),
    (Phrase::Computer, "K AH0 M P Y UW1 T AH0"),
    (Phrase::Computer, "K AH0 M P Y UW1 D ER0"),
    (Phrase::Computer, "K AH1 M P Y UW1 T ER0"),
    (Phrase::Computer, "K AH0 M P UW1 T ER0"),
    (Phrase::NumberOne, "N AH1 M B ER0 W AH1 N"),
    (Phrase::NumberOne, "N AH1 M B AH0 W AH1 N"),
    (Phrase::NumberOne, "N AH1 M B ER0 W AA1 N"),
    (Phrase::NumberOne, "N AH1 M B AH0 W AA1 N"),
    (Phrase::NumberOne, "N AH1 M B ER0 W AO1 N"),
];

impl Default for Model {
    /// The model and the settings that were measured in `bench/converse/wake`. The README says
    /// where the files come from.
    fn default() -> Self {
        Self {
            encoder: "encoder-epoch-13-avg-2-chunk-16-left-64.int8.onnx".into(),
            decoder: "decoder-epoch-13-avg-2-chunk-16-left-64.onnx".into(),
            joiner: "joiner-epoch-13-avg-2-chunk-16-left-64.int8.onnx".into(),
            sounds: PRONUNCIATIONS
                .iter()
                .map(|(phrase, units)| Sound {
                    phrase: *phrase,
                    units: units.to_string(),
                    threshold: 0.02,
                })
                .collect(),
            eagerness: 1.5,
            paths: 32,
            pause: 0,
        }
    }
}

/// The list as sherpa-onnx reads it, one line per sound. Each is named by its place in the list.
fn build_keyword_list<Label>(sounds: &[Sound<Label>]) -> String {
    sounds
        .iter()
        .enumerate()
        .map(|(place, sound)| format!("{} #{} @{place}", sound.units, sound.threshold))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `tokens.txt` is whole and has every unit of these sounds. sherpa-onnx ends the whole
/// program over one bad line, even if nobody uses its unit.
fn knows_all_units<Label>(tokens: &str, sounds: &[Sound<Label>]) -> bool {
    // Every line is a unit and its number, counted from 0.
    let units: Option<HashSet<&str>> = tokens
        .lines()
        .enumerate()
        .map(|(place, line)| {
            let (unit, number) = line.split_once(' ')?;
            let is_whole = !unit.is_empty() && !unit.contains(char::is_whitespace);
            (is_whole && number == place.to_string()).then_some(unit)
        })
        .collect();
    let Some(units) = units else { return false };

    let mut wanted = sounds.iter().flat_map(|sound| sound.units.split(' '));
    wanted.all(|unit| units.contains(unit))
}

/// Listens to one continuous stream of samples.
pub struct Spotter<Label = Phrase> {
    /// The phrase of each sound in the list.
    phrases: Vec<Label>,
    spotter: KeywordSpotter,
    stream: OnlineStream,
    /// The sample that is expected next.
    position: u64,
}

impl<Label: Copy> Spotter<Label> {
    /// `folder` holds the unpacked model.
    pub fn load(folder: &Path, model: &Model<Label>) -> Result<Self, CannotLoad> {
        let find_file = |name: &str| {
            let path = folder.join(name);
            // sherpa-onnx ends the whole program when a file is missing.
            path.is_file()
                .then(|| path.to_str().map(String::from))
                .flatten()
                .ok_or(CannotLoad)
        };

        let mut config = KeywordSpotterConfig {
            keywords_buf: Some(build_keyword_list(&model.sounds)),
            keywords_score: model.eagerness,
            max_active_paths: i32::from(model.paths),
            num_trailing_blanks: i32::from(model.pause),
            ..Default::default()
        };
        config.model_config.transducer = OnlineTransducerModelConfig {
            encoder: Some(find_file(&model.encoder)?),
            decoder: Some(find_file(&model.decoder)?),
            joiner: Some(find_file(&model.joiner)?),
        };
        let tokens = find_file("tokens.txt")?;
        let units = fs::read_to_string(&tokens).map_err(|_| CannotLoad)?;
        if !knows_all_units(&units, &model.sounds) {
            return Err(CannotLoad);
        }
        config.model_config.tokens = Some(tokens);
        config.model_config.num_threads = 1;

        let spotter = KeywordSpotter::create(&config).ok_or(CannotLoad)?;
        let stream = spotter.create_stream();
        Ok(Self {
            phrases: model.sounds.iter().map(|sound| sound.phrase).collect(),
            spotter,
            stream,
            position: 0,
        })
    }

    /// Hears the next samples and tells what sounded like a wake phrase. `from` is the position
    /// of the first of them. If it is not where the last ones ended, the sound in between is
    /// missing, and listening starts afresh.
    pub fn hear(&mut self, from: u64, samples: &[i16]) -> Vec<Spotted<Label>> {
        if from != self.position {
            self.stream = self.spotter.create_stream();
        }
        self.position = from;

        let mut spotted = Vec::new();
        for piece in samples.chunks(PIECE) {
            self.hear_piece(piece, &mut spotted);
        }
        spotted
    }

    fn hear_piece(&mut self, piece: &[i16], spotted: &mut Vec<Spotted<Label>>) {
        self.position = self.position.saturating_add(piece.len() as u64);
        let piece: Vec<f32> = piece
            .iter()
            .map(|sample| f32::from(*sample) / 32_768.0)
            .collect();
        self.stream.accept_waveform(SAMPLE_RATE as i32, &piece);

        while self.spotter.is_ready(&self.stream) {
            self.spotter.decode(&self.stream);
            let phrase = self
                .spotter
                .get_result(&self.stream)
                .and_then(|result| result.keyword.parse::<usize>().ok())
                .map(|place| self.phrases[place]);

            if let Some(phrase) = phrase {
                spotted.push(Spotted {
                    phrase,
                    noticed_at: self.position,
                });
                // Otherwise the same words would be noticed again.
                self.spotter.reset(&self.stream);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, os::unix::fs::symlink, path::PathBuf, process};

    use super::*;

    #[test]
    fn a_missing_model_is_an_error() {
        let answer = Spotter::load(Path::new("/nowhere"), &Model::default());
        assert!(answer.is_err());
    }

    /// Without the check, sherpa-onnx ends this test program here. It only gets that far with the
    /// real model.
    #[test]
    #[ignore = "GRUVE_WAKE_MODEL has to name the folder of the model"]
    fn the_real_model_needs_its_own_tokens() {
        let real = PathBuf::from(env::var("GRUVE_WAKE_MODEL").unwrap());
        let model = Model::default();
        let mut spotter = Spotter::load(&real, &model).unwrap();
        assert_eq!(spotter.hear(0, &[0; 16_000]), []);

        let folder = env::temp_dir().join(format!("gruve-wake-tokens-{}", process::id()));
        fs::create_dir(&folder).unwrap();
        for name in [&model.encoder, &model.decoder, &model.joiner] {
            symlink(real.join(name), folder.join(name)).unwrap();
        }
        let tokens = fs::read_to_string(real.join("tokens.txt")).unwrap();
        let damaged = [
            String::new(),
            // Every unit that is needed, and then a line without its number.
            tokens.split_inclusive("Y ").next().unwrap().to_string(),
            tokens.replace("\nY 69\n", "\nY bad\n"),
            tokens.replace("\nY 69\n", "\n"),
        ];
        for damaged in damaged {
            assert_ne!(damaged, tokens);
            fs::write(folder.join("tokens.txt"), &damaged).unwrap();
            assert!(Spotter::load(&folder, &model).is_err(), "{damaged}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_model_has_to_know_every_unit() {
        let sounds = Model::default().sounds;
        let units = sounds.iter().flat_map(|sound| sound.units.split(' '));
        let mut units: Vec<&str> = units.collect::<HashSet<_>>().into_iter().collect();
        units.push("last");
        let lines = units.iter().enumerate();
        let tokens: String = lines.map(|(n, unit)| format!("{unit} {n}\n")).collect();
        assert!(knows_all_units(&tokens, &sounds));

        let first = format!("{} 0\n", units[0]);
        assert!(!knows_all_units(
            &tokens.replace(&first, "other 0\n"),
            &sounds
        ));

        // One bad line is enough, also if nothing needs its unit.
        let last = format!("last {}\n", units.len() - 1);
        for bad in [
            "last", "last ", "last bad", "last -1", "last 1", "la st 1", " 1", "\n",
        ] {
            assert!(!knows_all_units(&tokens.replace(&last, bad), &sounds));
        }
    }
}
