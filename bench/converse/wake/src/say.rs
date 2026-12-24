//! Speaks the test phrases with public text-to-speech voices.

use std::{fs, path::Path};

use sherpa_onnx::{
    GeneratedAudio, GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig,
    OfflineTtsModelConfig, OfflineTtsVitsModelConfig,
};

/// Finds the only file in the folder with this ending.
fn find_model(folder: &str) -> String {
    fs::read_dir(folder)
        .expect("the folder of the voice")
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ending| ending == "onnx"))
        .map(|path| path.to_str().unwrap().to_string())
        .expect("a model in the folder of the voice")
}

fn load(kind: &str, folder: &str) -> OfflineTts {
    let file = |name: &str| Some(format!("{folder}/{name}"));
    let model = match kind {
        "piper" => OfflineTtsModelConfig {
            vits: OfflineTtsVitsModelConfig {
                model: Some(find_model(folder)),
                tokens: file("tokens.txt"),
                ..Default::default()
            },
            num_threads: 1,
            ..Default::default()
        },
        "kokoro" => OfflineTtsModelConfig {
            kokoro: OfflineTtsKokoroModelConfig {
                model: file("model.onnx"),
                voices: file("voices.bin"),
                tokens: file("tokens.txt"),
                ..Default::default()
            },
            num_threads: 1,
            ..Default::default()
        },
        _ => panic!("no kind of voice is called {kind}"),
    };
    OfflineTts::create(&OfflineTtsConfig {
        model,
        ..Default::default()
    })
    .expect("the voice")
}

/// `list` has one line per phrase: name, speaker, speed and phonemes. Writes one WAV file each.
pub fn write(kind: &str, voice: &str, list: &str, folder: &str) {
    let voice = load(kind, voice);
    fs::create_dir_all(folder).expect("the folder for the recordings");

    for line in fs::read_to_string(list).expect("the list").lines() {
        let [name, speaker, speed, phonemes] = line.split('\t').collect::<Vec<_>>()[..] else {
            panic!("not four columns: {line}");
        };
        let config = GenerationConfig {
            sid: speaker.parse().expect("a speaker"),
            speed: speed.parse().expect("a speed"),
            phoneme_codepoints: Some(vec![phonemes.chars().map(|sign| sign as i32).collect()]),
            ..Default::default()
        };
        let audio: GeneratedAudio = voice
            .generate_with_config("", &config, None::<fn(&[f32], f32) -> bool>)
            .unwrap_or_else(|| panic!("nothing was spoken for {name}"));
        let path = Path::new(folder).join(format!("{name}.wav"));
        assert!(audio.save(path.to_str().unwrap()), "{}", path.display());
    }
}
