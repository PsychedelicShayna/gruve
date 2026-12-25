//! A WAV file that is complete at every moment, because the machine can stop at any.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

use crate::files;

pub const SAMPLE_RATE: u32 = 16_000;

const HEADER_BYTES: u64 = 44;
const BYTES_PER_SAMPLE: u32 = 2;

/// Samples are written at least this often, so a crash loses no more than that.
const WRITE_EVERY: usize = SAMPLE_RATE as usize / 2;

/// What a complete file holds.
pub fn read_samples(path: &Path) -> io::Result<Vec<i16>> {
    let bytes = std::fs::read(path)?;
    let samples = bytes.get(HEADER_BYTES as usize..).unwrap_or_default();
    let (samples, _) = samples.as_chunks::<{ BYTES_PER_SAMPLE as usize }>();
    Ok(samples.iter().copied().map(i16::from_le_bytes).collect())
}

pub struct Recording {
    file: File,
    unwritten: Vec<u8>,
}

impl Recording {
    /// Starts a recording, or goes on with the one that is there.
    pub fn open(path: &Path) -> io::Result<Recording> {
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path)?;
        if file.metadata()?.len() < HEADER_BYTES {
            file.set_len(0)?;
            file.write_all(&header(0))?;
        }
        let mut recording = Recording {
            file,
            unwritten: Vec::new(),
        };
        recording.go_to_end()?;
        Ok(recording)
    }

    pub fn add(&mut self, samples: &[i16]) -> io::Result<()> {
        self.unwritten
            .extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        if self.unwritten.len() >= WRITE_EVERY * BYTES_PER_SAMPLE as usize {
            self.write_down()?;
        }
        Ok(())
    }

    /// Writes what is waiting, and corrects the length in the header.
    pub fn write_down(&mut self) -> io::Result<()> {
        if let Err(why) = self.file.write_all(&self.unwritten) {
            // Try the same samples again next time, from the same place.
            self.go_to_end_of_header()?;
            return Err(why);
        }
        self.unwritten.clear();

        let data_bytes = self.file.stream_position()? - HEADER_BYTES;
        self.file.write_all_at(&header(data_bytes as u32), 0)?;
        self.file.sync_data()
    }

    /// The end of the samples that the header vouches for.
    fn go_to_end_of_header(&mut self) -> io::Result<()> {
        let mut data_bytes = [0; 4];
        self.file.read_exact_at(&mut data_bytes, HEADER_BYTES - 4)?;
        let end = HEADER_BYTES + u64::from(u32::from_le_bytes(data_bytes));
        self.file.seek(SeekFrom::Start(end))?;
        Ok(())
    }

    /// The end of the last whole sample. A crash can leave samples that the header misses.
    fn go_to_end(&mut self) -> io::Result<()> {
        let data_bytes = self.file.metadata()?.len() - HEADER_BYTES;
        let whole = data_bytes - data_bytes % u64::from(BYTES_PER_SAMPLE);
        self.file.write_all_at(&header(whole as u32), 0)?;
        self.file.seek(SeekFrom::Start(HEADER_BYTES + whole))?;
        Ok(())
    }
}

/// Puts samples before everything that is in the file. After a crash they are all there, or none.
pub fn put_before(path: &Path, samples: &[i16]) -> io::Result<()> {
    let known = fs::read(path)?;
    let known = &known[HEADER_BYTES as usize..];
    let samples = samples.iter().flat_map(|sample| sample.to_le_bytes());
    let mut content = header((samples.clone().count() + known.len()) as u32).to_vec();
    content.extend(samples);
    content.extend(known);
    files::replace(path, &content)
}

/// The header of a 16-bit mono WAV file.
fn header(data_bytes: u32) -> [u8; HEADER_BYTES as usize] {
    let mut header = [0; HEADER_BYTES as usize];
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        header[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    put(b"RIFF");
    put(&(HEADER_BYTES as u32 - 8 + data_bytes).to_le_bytes());
    put(b"WAVEfmt ");
    put(&16u32.to_le_bytes());
    put(&1u16.to_le_bytes()); // PCM
    put(&1u16.to_le_bytes()); // mono
    put(&SAMPLE_RATE.to_le_bytes());
    put(&(SAMPLE_RATE * BYTES_PER_SAMPLE).to_le_bytes());
    put(&(BYTES_PER_SAMPLE as u16).to_le_bytes());
    put(&16u16.to_le_bytes());
    put(b"data");
    put(&data_bytes.to_le_bytes());
    header
}
