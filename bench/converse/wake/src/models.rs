//! The spotting models that are compared.

use gruve_wake::{Model, Sound};

/// A model, and the words in its own units.
struct Candidate {
    name: &'static str,
    folder: &'static str,
    encoder: &'static str,
    decoder: &'static str,
    joiner: &'static str,
    /// Lists of phrases and units.
    sounds: &'static [&'static [(&'static str, &'static str)]],
}

/// With the soft "t" of American English, and the vowels of British English.
const ZH_EN: &[(&str, &str)] = &[
    ("Computer", "K AH0 M P Y UW1 T ER0"),
    ("Computer", "K AH0 M P Y UW1 T AH0"),
    ("Computer", "K AH0 M P Y UW1 D ER0"),
    ("Computer", "K AH1 M P Y UW1 T ER0"),
    ("Computer", "K AH0 M P UW1 T ER0"),
    ("NumberOne", "N AH1 M B ER0 W AH1 N"),
    ("NumberOne", "N AH1 M B AH0 W AH1 N"),
    ("NumberOne", "N AH1 M B ER0 W AA1 N"),
    ("NumberOne", "N AH1 M B AH0 W AA1 N"),
    ("NumberOne", "N AH1 M B ER0 W AO1 N"),
];

const CANDIDATES: &[Candidate] = &[
    Candidate {
        name: "gigaspeech",
        folder: "gigaspeech",
        encoder: "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        decoder: "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        joiner: "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        sounds: &[&[("Computer", "▁COMP U TER"), ("NumberOne", "▁NUMBER ▁ONE")]],
    },
    Candidate {
        name: "zh-en",
        folder: "zh-en",
        encoder: "encoder-epoch-13-avg-2-chunk-16-left-64.int8.onnx",
        decoder: "decoder-epoch-13-avg-2-chunk-16-left-64.onnx",
        joiner: "joiner-epoch-13-avg-2-chunk-16-left-64.int8.onnx",
        sounds: &[ZH_EN],
    },
    Candidate {
        name: "zh-en-commands",
        folder: "zh-en",
        encoder: "encoder-epoch-13-avg-2-chunk-16-left-64.int8.onnx",
        decoder: "decoder-epoch-13-avg-2-chunk-16-left-64.onnx",
        joiner: "joiner-epoch-13-avg-2-chunk-16-left-64.int8.onnx",
        sounds: &[
            ZH_EN,
            &[
                ("Stop", "S T AA1 P"),
                ("Stop", "S T AO1 P"),
                ("Over", "OW1 V ER0"),
                ("Over", "OW1 V AH0"),
            ],
        ],
    },
    Candidate {
        name: "kroko",
        folder: "kroko",
        encoder: "encoder.onnx",
        decoder: "decoder.onnx",
        joiner: "joiner.onnx",
        sounds: &[&[
            ("Computer", "▁comp u ter"),
            ("Computer", "▁C om p u ter"),
            ("NumberOne", "▁number ▁one"),
            ("NumberOne", "▁N um b er ▁one"),
        ]],
    },
    Candidate {
        name: "libri-large",
        folder: "libri-large",
        encoder: "encoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
        decoder: "decoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
        joiner: "joiner-epoch-99-avg-1-chunk-16-left-128.int8.onnx",
        sounds: &[&[
            ("Computer", "▁COMP U TER"),
            ("NumberOne", "▁ N UM B ER ▁ONE"),
        ]],
    },
];

/// `settings` are the name, threshold, eagerness, paths and pause, as in
/// `gigaspeech:0.1:2:4:0`. Returns the folder of the model below the folder of all models, and
/// the model.
pub fn find(settings: &str) -> (&'static str, Model<&'static str>) {
    let [name, threshold, eagerness, paths, pause] = settings.split(':').collect::<Vec<_>>()[..]
    else {
        panic!("not five settings: {settings}");
    };
    let threshold = threshold.parse().expect("a threshold");
    let candidate = CANDIDATES
        .iter()
        .find(|candidate| candidate.name == name)
        .unwrap_or_else(|| panic!("no model is called {name}"));

    let model = Model {
        encoder: candidate.encoder.into(),
        decoder: candidate.decoder.into(),
        joiner: candidate.joiner.into(),
        sounds: candidate
            .sounds
            .iter()
            .copied()
            .flatten()
            .map(|(phrase, units)| Sound {
                phrase: *phrase,
                units: units.to_string(),
                threshold,
            })
            .collect(),
        eagerness: eagerness.parse().expect("an eagerness"),
        paths: paths.parse().expect("a number of paths"),
        pause: pause.parse().expect("a pause"),
    };
    (candidate.folder, model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crate_uses_what_was_measured() {
        let (_, measured) = find("zh-en:0.02:1.5:32:0");
        let used = Model::default();
        assert_eq!(
            (measured.encoder, measured.decoder, measured.joiner),
            (used.encoder, used.decoder, used.joiner)
        );
        assert_eq!(
            (measured.eagerness, measured.paths, measured.pause),
            (used.eagerness, used.paths, used.pause)
        );

        let describe =
            |phrase: String, units: &str, threshold: f32| format!("{phrase}: {units} {threshold}");
        let measured = measured.sounds.iter();
        let used = used.sounds.iter();
        assert!(
            measured
                .map(|sound| describe(sound.phrase.to_string(), &sound.units, sound.threshold))
                .eq(used.map(|sound| describe(
                    format!("{:?}", sound.phrase),
                    &sound.units,
                    sound.threshold
                )))
        );
    }
}
