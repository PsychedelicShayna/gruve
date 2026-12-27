//! Writes a picture to disk, and makes a copy that is small enough for the model.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::{self, FilterType};
use image::{ImageError, RgbImage};

use crate::capture::Shot;
use crate::{DeskStop, Picture};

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
pub(crate) fn make_small_jpeg(pixels: &RgbImage) -> Result<(Vec<u8>, u32), ImageError> {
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

fn write_png(pixels: &RgbImage, file: File) -> Result<(), ImageError> {
    let mut writer = BufWriter::new(file);
    pixels.write_with_encoder(PngEncoder::new(&mut writer))?;
    Ok(writer.flush()?)
}

/// `files` gets the file as soon as it exists.
fn save(shot: &Shot, folder: &Path, files: &mut Vec<PathBuf>) -> Result<Picture, ImageError> {
    let pixels = shot.develop();
    let (jpeg, jpeg_shrunk) = make_small_jpeg(&pixels)?;
    let (png, file) = create_next_file(folder)?;
    files.push(png.clone());
    write_png(&pixels, file)?;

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

/// Deletes the files, because nobody else learns of them, and they can show anything that was on
/// the screen. The error names those that cannot be deleted.
fn roll_back(files: &[PathBuf], why: &ImageError) -> DeskStop {
    let is_still_there = |file: &&PathBuf| {
        let deleted = std::fs::remove_file(file);
        deleted.is_err_and(|it| it.kind() != ErrorKind::NotFound)
    };
    let left = files.iter().filter(is_still_there);
    let left: Vec<_> = left.map(|it| it.display().to_string()).collect();
    DeskStop::Failed(match left.is_empty() {
        true => why.to_string(),
        false => format!(
            "{why}. These pictures of the screen could not be deleted: {}",
            left.join(", ")
        ),
    })
}

/// Saves all of them or none.
pub(crate) fn save_all(shots: &[Shot], folder: &Path) -> Result<Vec<Picture>, DeskStop> {
    let mut files = Vec::new();
    let pictures = shots.iter().map(|shot| save(shot, folder, &mut files));
    let pictures: Result<Vec<_>, _> = pictures.collect();
    pictures.map_err(|why| roll_back(&files, &why))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A new empty folder that is gone at the end.
    struct Folder(PathBuf);

    impl Folder {
        fn create(name: &str) -> Folder {
            let name = format!("gruve-desk-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir(&path).unwrap();
            Folder(path)
        }

        fn count(&self) -> usize {
            std::fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn no_file_stays_if_a_later_picture_cannot_be_saved() {
        let folder = Folder::create("later");
        let good = || Shot::blank(4, 3);

        let pictures = save_all(&[good(), good()], &folder.0).unwrap();
        assert_eq!((pictures.len(), folder.count()), (2, 2));

        // No format can hold a picture without pixels.
        assert!(save_all(&[good(), good(), Shot::blank(0, 0)], &folder.0).is_err());
        assert_eq!(folder.count(), 2);
    }

    #[test]
    fn a_file_that_cannot_be_deleted_is_named() {
        let folder = Folder::create("locked");
        let allow = |mode| {
            let permissions = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&folder.0, permissions).unwrap();
        };
        let (kept, gone) = (folder.0.join("picture-1.png"), folder.0.join("gone.png"));
        std::fs::write(&kept, "half a pic").unwrap();
        let why = ImageError::IoError(ErrorKind::StorageFull.into());
        let files = [kept.clone(), gone];

        allow(0o500);
        let locked = roll_back(&files, &why).to_string();
        allow(0o700);
        let open = roll_back(&files, &why).to_string();

        let name = kept.display().to_string();
        assert!(
            locked.ends_with(&format!("could not be deleted: {name}")),
            "{locked}"
        );
        assert_eq!(open, why.to_string());
        assert_eq!(folder.count(), 0);
    }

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
