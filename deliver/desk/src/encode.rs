//! Writes a picture to disk, and makes a copy that is small enough for the model.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::{self, FilterType};
use image::{ImageError, RgbImage};

use crate::Picture;
use crate::capture::Shot;

/// A message to the assistant's process has to stay under 1 MiB, and base64 adds a third.
const LARGEST_JPEG: usize = 700_000;

/// Below this, small text is no longer readable, and fewer pixels are the better loss.
const QUALITIES: [u8; 4] = [85, 70, 55, 40];

/// Creates the next `picture-<number>.png` that does not exist yet, readable by the person only.
fn create_next_file(folder: &Path) -> std::io::Result<(PathBuf, File)> {
    let mut number = 1;
    loop {
        let path = folder.join(format!("picture-{number}.png"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            opened => return Ok((path, opened?)),
        }
    }
}

/// The best JPEG that is small enough, and by how much its sides were divided.
fn make_small_jpeg(pixels: &RgbImage) -> Result<(Vec<u8>, u32), ImageError> {
    let (width, height) = pixels.dimensions();
    let mut shrunk = 1;

    loop {
        let smaller = (shrunk > 1).then(|| {
            let size = (width.div_ceil(shrunk), height.div_ceil(shrunk));
            imageops::resize(pixels, size.0, size.1, FilterType::Triangle)
        });

        for quality in QUALITIES {
            let mut jpeg = Vec::new();
            JpegEncoder::new_with_quality(&mut jpeg, quality)
                .encode_image(smaller.as_ref().unwrap_or(pixels))?;
            if jpeg.len() <= LARGEST_JPEG {
                return Ok((jpeg, shrunk));
            }
        }
        shrunk += 1;
    }
}

pub(crate) fn save(shot: &Shot, folder: &Path) -> Result<Picture, ImageError> {
    let pixels = shot.develop();
    let (jpeg, jpeg_shrunk) = make_small_jpeg(&pixels)?;
    let (png, file) = create_next_file(folder)?;
    let mut writer = BufWriter::new(file);
    pixels.write_with_encoder(PngEncoder::new(&mut writer))?;
    writer.flush()?;

    let (width, height) = pixels.dimensions();
    Ok(Picture {
        png,
        jpeg,
        width,
        height,
        jpeg_shrunk,
        complete: shot.is_complete(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise is the worst case: it compresses worse than anything on a real screen.
    #[test]
    fn even_a_large_picture_of_noise_is_small_enough() {
        let mut state = 1u32;
        let noise = RgbImage::from_fn(1920, 1080, |_, _| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgb([(state >> 8) as u8, (state >> 16) as u8, (state >> 24) as u8])
        });

        let (jpeg, shrunk) = make_small_jpeg(&noise).unwrap();

        assert!(jpeg.len() <= LARGEST_JPEG);
        assert!(shrunk > 1);
        let small = image::load_from_memory(&jpeg).unwrap();
        assert_eq!(small.width(), 1920u32.div_ceil(shrunk));
        assert_eq!(small.height(), 1080u32.div_ceil(shrunk));
    }
}
