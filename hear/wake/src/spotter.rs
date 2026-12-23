//! The first of the local checks: a small model that listens all the time and notices when
//! something sounds like a wake phrase. It is tuned to notice too much rather than too little.

use std::{error, fmt, path::Path};

use gruve_events::Phrase;
use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, OnlineStream, OnlineTransducerModelConfig,
};

use crate::SAMPLE_RATE;

/// Something that sounded like a wake phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spotted<Label = Phrase> {
    pub phrase: Label,
    /// The sample after the last one that was needed to notice it. The phrase ended shortly
    /// before.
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

/// The list as sherpa-onnx reads it, one line per sound. Each is named by its place in the list.
fn build_keyword_list<Label>(sounds: &[Sound<Label>]) -> String {
    sounds
        .iter()
        .enumerate()
        .map(|(place, sound)| format!("{} #{} @{place}", sound.units, sound.threshold))
        .collect::<Vec<_>>()
        .join("\n")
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
        config.model_config.tokens = Some(find_file("tokens.txt")?);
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
        self.position = from + samples.len() as u64;

        let samples: Vec<f32> = samples
            .iter()
            .map(|sample| f32::from(*sample) / 32_768.0)
            .collect();
        self.stream.accept_waveform(SAMPLE_RATE as i32, &samples);

        let mut spotted = Vec::new();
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
        spotted
    }
}
