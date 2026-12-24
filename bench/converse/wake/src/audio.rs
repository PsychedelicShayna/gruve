//! Reads audio files: signed 16-bit little-endian samples, one channel, 16 kHz, no header.

use std::fs;

pub fn read(path: &str) -> Vec<i16> {
    fs::read(path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect()
}
