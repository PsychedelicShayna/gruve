//! This repository is public. Keeps audio files and private packs out of `sound/`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

const AUDIO_EXTENSIONS: [&str; 11] = [
    "wav", "mp3", "ogg", "oga", "opus", "flac", "m4a", "aac", "aif", "aiff", "wma",
];

fn has_audio_extension(path: &Path) -> bool {
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    AUDIO_EXTENSIONS.contains(&extension.as_str())
}

/// Recognises common audio files by their first bytes, whatever they are called.
fn starts_like_audio(path: &Path) -> bool {
    let mut start = Vec::new();
    fs::File::open(path)
        .unwrap()
        .take(12)
        .read_to_end(&mut start)
        .unwrap();

    let is_riff_wave = start.starts_with(b"RIFF") && start.ends_with(b"WAVE");
    let is_mp4_audio = start.get(4..11) == Some(b"ftypM4A");
    let is_bare_mp3 = start.len() > 1 && start[0] == 0xff && start[1] & 0xe0 == 0xe0;
    let known_starts: [&[u8]; 4] = [b"ID3", b"OggS", b"fLaC", b"FORM"];
    is_riff_wave
        || is_mp4_audio
        || is_bare_mp3
        || known_starts.iter().any(|known| start.starts_with(known))
}

fn is_private_pack(path: &Path) -> bool {
    if path.file_name().is_none_or(|name| name != "pack.toml") {
        return false;
    }
    let text = fs::read_to_string(path).unwrap();
    let pack: toml::Table = toml::from_str(&text).unwrap();
    pack.get("publishable").and_then(toml::Value::as_bool) != Some(true)
}

/// Every file that must not be published, below `folder`.
fn find_unpublishable(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| !path.ends_with("target"))
        .flat_map(|path| {
            if path.is_dir() {
                find_unpublishable(&path)
            } else if has_audio_extension(&path)
                || starts_like_audio(&path)
                || is_private_pack(&path)
            {
                vec![path]
            } else {
                Vec::new()
            }
        })
        .collect()
}

#[test]
fn this_folder_can_be_published() {
    let found = find_unpublishable(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(
        found.is_empty(),
        "must not be in a public repository: {found:?}"
    );
}

#[test]
fn audio_and_private_packs_are_found() {
    let folder = TempDir::new().unwrap();
    let write = |name: &str, content: &[u8]| {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    };
    write("fine/pack.toml", b"publishable = true");
    write("fine/notes.txt", b"D6:70");

    write("deep/down/chirp.WAV", b"");
    write("renamed.bin", b"ID3\x04");
    write("renamed-too", b"RIFF\0\0\0\0WAVE");
    write("private/pack.toml", b"publishable = false");
    write("undecided/pack.toml", b"format = 1");

    let mut found = find_unpublishable(folder.path());
    found.sort();
    let expected = [
        "deep/down/chirp.WAV",
        "private/pack.toml",
        "renamed-too",
        "renamed.bin",
        "undecided/pack.toml",
    ];
    assert_eq!(found, expected.map(|name| folder.path().join(name)));
}
