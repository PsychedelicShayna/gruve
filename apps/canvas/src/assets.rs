//! Pictures: image files that things on the canvas show.
//!
//! The bytes of a picture never enter the drawing. They are kept as a file named by the SHA-256 of its content, in a
//! folder beside the drawing file, or in memory when nothing is saved. A thing names its picture by that hash, so the
//! drawing, its history and what the assistant reads stay small, and the same picture is kept once however often it is
//! shown.
//!
//! Only what is recognised by its bytes as PNG, JPEG, WebP or GIF is taken, whatever it calls itself. SVG is refused
//! with everything else, because it can carry script.

use std::collections::HashMap;
use std::fmt;
use std::fs::{DirBuilder, File};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as Named};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::json;

/// The largest picture that is taken. A photo from a phone fits, a film does not.
pub const MAX_BYTES: usize = 12 * 1024 * 1024;
/// How much is kept at most when the pictures are only in memory.
const MAX_MEMORY: usize = 256 * 1024 * 1024;
/// More pixels than this are a risk to the browser that has to unpack them.
const MAX_PIXELS: u64 = 64_000_000;
/// As much of a file as is read to learn what it is. The size of a JPEG can come after a long description.
const HEAD: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    WebP,
    Gif,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpeg",
            Format::WebP => "webp",
            Format::Gif => "gif",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Format::Png => "image/png",
            Format::Jpeg => "image/jpeg",
            Format::WebP => "image/webp",
            Format::Gif => "image/gif",
        }
    }
}

/// What is known about a picture without its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub hash: String,
    pub format: Format,
    /// Width and height in its own pixels.
    pub size: [u32; 2],
}

/// Why a picture was not taken.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    TooBig,
    NotAPicture,
    NoRoom,
    Disk(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::TooBig => write!(f, "That picture is too big. A picture can have {} MB.", MAX_BYTES >> 20),
            Refused::NotAPicture => {
                f.write_str("That is not a picture the canvas can show. It shows PNG, JPEG, WebP and GIF.")
            }
            Refused::NoRoom => f.write_str("There is no room for more pictures while the canvas is not saved."),
            Refused::Disk(problem) => write!(f, "The picture could not be saved: {problem}"),
        }
    }
}

/// What kind of picture these bytes begin, and how large it is as a browser shows it. `None` for anything else, also
/// for a picture whose size cannot be read or is not sensible.
pub fn inspect(bytes: &[u8]) -> Option<(Format, [u32; 2])> {
    let be16 = |at: usize| Some(u32::from(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?)));
    let le16 = |at: usize| Some(u32::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)));
    let be32 = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let le24 = |at: usize| Some(le16(at)? | u32::from(*bytes.get(at + 2)?) << 16);
    let found = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
        (Format::Png, [be32(16)?, be32(20)?])
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        (Format::Gif, [le16(6)?, le16(8)?])
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let size = match bytes.get(12..16)? {
            b"VP8 " if bytes.get(23..26) == Some(&[0x9d, 0x01, 0x2a]) => [le16(26)? & 0x3fff, le16(28)? & 0x3fff],
            b"VP8L" if bytes.get(20) == Some(&0x2f) => {
                let bits = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
                [(bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1]
            }
            b"VP8X" => [le24(24)? + 1, le24(27)? + 1],
            _ => return None,
        };
        (Format::WebP, size)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        // A chain of segments. One of the frame headers says the size.
        let mut at = 2;
        let mut turned = false;
        loop {
            if *bytes.get(at)? != 0xff {
                return None;
            }
            let marker = *bytes.get(at + 1)?;
            match marker {
                // Padding, and markers that stand alone.
                0xff => at += 1,
                0x01 | 0xd0..=0xd8 => at += 2,
                // The picture itself begins, or the file ends, without a size.
                0xd9 | 0xda => return None,
                0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                    let (wide, high) = (be16(at + 7)?, be16(at + 5)?);
                    break (Format::Jpeg, if turned { [high, wide] } else { [wide, high] });
                }
                _ => {
                    let next = at + 2 + be16(at + 2)? as usize;
                    // A camera held upright stores the picture lying down and says so. A browser shows it upright.
                    if marker == 0xe1 && bytes.get(at + 4..at + 10) == Some(b"Exif\0\0") {
                        let within = bytes.get(at + 10..next.min(bytes.len())).unwrap_or_default();
                        turned = matches!(orientation(within), Some(5..=8));
                    }
                    at = next;
                }
            }
        }
    } else {
        return None;
    };
    let [wide, high] = found.1;
    (wide > 0 && high > 0 && u64::from(wide) * u64::from(high) <= MAX_PIXELS).then_some(found)
}

/// Which way up a picture is, according to the description a camera wrote into it: 1 to 8, as EXIF counts them.
fn orientation(tiff: &[u8]) -> Option<u16> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let two: [u8; 2] = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(two) } else { u16::from_be_bytes(two) })
    };
    // Offsets beyond 64 KB cannot be in a segment, so the high half of one has to be nothing.
    let long = |at: usize| {
        let (low, high) = if little { (short(at)?, short(at + 2)?) } else { (short(at + 2)?, short(at)?) };
        (high == 0).then_some(usize::from(low))
    };
    let list = long(4)?;
    let mut entries = (0..usize::from(short(list)?)).map(|i| list + 2 + i * 12);
    short(entries.find(|&entry| short(entry) == Some(0x0112))? + 8)
}

/// Whether a text can be the name of a picture. Names become file names, so nothing else may get through.
pub fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The pictures of one canvas.
#[derive(Default)]
pub struct Assets {
    /// Where the files are, if there are files. It changes when another canvas is opened.
    folder: Mutex<Option<PathBuf>>,
    known: Mutex<HashMap<String, Kept>>,
    /// Where the pictures of the other canvases are, as far as someone listed them: see [`Assets::shown`].
    listed: Mutex<Vec<PathBuf>>,
}

struct Kept {
    picture: Picture,
    /// The bytes, if there is no folder for them.
    bytes: Option<Arc<[u8]>>,
}

impl Assets {
    /// The pictures in `folder`, which need not exist yet, or pictures that are only in memory.
    #[cfg(test)]
    pub fn open(folder: Option<PathBuf>) -> Self {
        let assets = Self::default();
        assets.turn_to(folder);
        assets
    }

    fn folder(&self) -> Option<PathBuf> {
        self.folder.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Goes on with the pictures in `folder`, which need not exist yet: those of another canvas. The files that were
    /// known belong to the canvas that was open before, so they are forgotten. Pictures that are only in memory have
    /// no canvas file to belong to and stay.
    pub fn turn_to(&self, folder: Option<PathBuf>) {
        {
            let mut known = self.known();
            let mut held = self.folder.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if *held == folder {
                return;
            }
            known.retain(|_, kept| kept.bytes.is_some());
            *held = folder;
        }
        // What is there is known from the start, so that a thing can be given a picture that an earlier canvas took.
        let names = self.folder().and_then(|folder| std::fs::read_dir(folder).ok());
        for name in names.into_iter().flatten().filter_map(|entry| entry.ok()?.file_name().into_string().ok()) {
            self.picture(&name);
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<String, Kept>> {
        self.known.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Keeps a picture and says what it is called from now on. Keeping the same one again changes nothing.
    pub fn put(&self, bytes: &[u8]) -> Result<Picture, Refused> {
        if bytes.len() > MAX_BYTES {
            return Err(Refused::TooBig);
        }
        let (format, size) = inspect(bytes).ok_or(Refused::NotAPicture)?;
        let picture = Picture { hash: sha256(bytes), format, size };
        let folder = self.folder();
        let mut known = self.known();
        // A file that was taken away since comes back with its picture.
        if known.contains_key(&picture.hash) && folder.as_ref().is_none_or(|f| f.join(&picture.hash).is_file()) {
            return Ok(picture);
        }
        let bytes = match &folder {
            Some(folder) => {
                write(folder, &picture.hash, bytes).map_err(|error| Refused::Disk(error.to_string()))?;
                None
            }
            None => {
                let held: usize = known.values().filter_map(|kept| Some(kept.bytes.as_ref()?.len())).sum();
                if held + bytes.len() > MAX_MEMORY {
                    return Err(Refused::NoRoom);
                }
                Some(bytes.into())
            }
        };
        known.insert(picture.hash.clone(), Kept { picture: picture.clone(), bytes });
        Ok(picture)
    }

    /// What is known about a picture, if it is there.
    pub fn picture(&self, hash: &str) -> Option<Picture> {
        if !is_hash(hash) {
            return None;
        }
        let folder = self.folder();
        let mut known = self.known();
        if let Some(kept) = known.get(hash) {
            return Some(kept.picture.clone());
        }
        // A file that came into the folder by other means, such as a copy of a canvas.
        let mut file = File::open(folder?.join(hash)).ok()?;
        let mut head = Vec::new();
        Read::by_ref(&mut file).take(HEAD).read_to_end(&mut head).ok()?;
        let (format, size) = match inspect(&head) {
            Some(found) => found,
            // What was taken was looked at as a whole, so the rest is read before it is given up.
            None => {
                file.take(MAX_BYTES.saturating_sub(head.len()) as u64).read_to_end(&mut head).ok()?;
                inspect(&head)?
            }
        };
        let picture = Picture { hash: hash.to_owned(), format, size };
        known.insert(hash.to_owned(), Kept { picture: picture.clone(), bytes: None });
        Some(picture)
    }

    /// Whether the pictures are files. If not, they are meant to be gone with the canvas.
    pub fn saved(&self) -> bool {
        self.folder().is_some()
    }

    /// A picture's bytes, and what they are according to themselves.
    pub fn get(&self, hash: &str) -> Option<(Format, Arc<[u8]>)> {
        if !is_hash(hash) {
            return None;
        }
        let held = self.known().get(hash).and_then(|kept| kept.bytes.clone());
        let bytes = match held {
            Some(bytes) => bytes,
            None => std::fs::read(self.folder()?.join(hash)).ok()?.into(),
        };
        Some((inspect(&bytes)?.0, bytes))
    }

    /// Says where the pictures of the canvases are that Home lists, the open one or not.
    pub fn lists(&self, folders: Vec<PathBuf>) {
        *self.listed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = folders;
    }

    /// A picture's bytes for a page that shows it, also if it belongs to a listed canvas that is not open: Home draws
    /// every canvas small, with its pictures. Only showing reads these. A thing of the open canvas still names none but
    /// that canvas's own pictures, and nothing is written anywhere else.
    pub fn shown(&self, hash: &str) -> Option<(Format, Arc<[u8]>)> {
        if !is_hash(hash) {
            return None;
        }
        self.get(hash).or_else(|| {
            let folders = self.listed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
            folders.iter().find_map(|folder| {
                let bytes: Arc<[u8]> = std::fs::read(folder.join(hash)).ok()?.into();
                Some((inspect(&bytes)?.0, bytes))
            })
        })
    }
}

/// Writes beside the file and renames, so that a picture is there completely or not at all. Pictures are as private as
/// the drawing they belong to.
fn write(folder: &Path, hash: &str, bytes: &[u8]) -> std::io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    let (partial, path) = (folder.join(format!("{hash}.partial")), folder.join(hash));
    let mut file = File::options().create(true).truncate(true).write(true).mode(0o600).open(&partial)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&partial, &path)
}

/// Where the pictures of a drawing file are: a folder beside it, called like it.
pub fn folder_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".assets");
    name.into()
}

static STORE: OnceLock<Assets> = OnceLock::new();

/// The pictures of the canvas that is open, in memory until the hub says beside which file they are kept
/// (`Hub::keeps_pictures`). One canvas is open at a time in a process, and what a hash names never changes, so modules
/// can ask here how large a picture is without being handed the store.
pub fn store() -> &'static Assets {
    STORE.get_or_init(Assets::default)
}

/// `POST /assets` takes the bytes of a picture and answers with its hash. `GET /assets/HASH` gives them back, and those
/// of a picture that a listed canvas shows.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/assets", post(upload).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/assets/{hash}", get(download))
}

async fn upload(bytes: Bytes) -> Response {
    match store().put(&bytes) {
        Ok(Picture { hash, format, size }) => {
            // `size` is how large it is shown unless a size is asked for, so that a page can make room for it.
            let shown = crate::modules::picture::fitting(size);
            let about =
                json!({"asset": hash, "format": format.name(), "width": size[0], "height": size[1], "size": shown});
            axum::Json(about).into_response()
        }
        Err(refused) => {
            let status = match refused {
                Refused::TooBig => StatusCode::PAYLOAD_TOO_LARGE,
                Refused::NotAPicture => StatusCode::UNSUPPORTED_MEDIA_TYPE,
                Refused::NoRoom | Refused::Disk(_) => StatusCode::INSUFFICIENT_STORAGE,
            };
            (status, refused.to_string()).into_response()
        }
    }
}

async fn download(Named(hash): Named<String>) -> Response {
    let Some((format, bytes)) = store().shown(&hash) else { return StatusCode::NOT_FOUND.into_response() };
    let headers = [
        (header::CONTENT_TYPE, format.mime()),
        // The bytes behind a hash never change, so a browser can keep them, unless nothing of this canvas is to be kept.
        // It must also not take them for anything but a picture.
        (header::CACHE_CONTROL, if store().saved() { "private, max-age=31536000, immutable" } else { "no-store" }),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'"),
    ];
    (headers, Bytes::from_owner(bytes)).into_response()
}

/// SHA-256 as lowercase hex. Written out here because the canvas has no dependency that offers it.
pub fn sha256(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    // The message, a single one bit, zeros up to the end of a block less eight bytes, and the length in bits.
    let mut tail = bytes[bytes.len() / 64 * 64..].to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend((bytes.len() as u64 * 8).to_be_bytes());
    for block in bytes.as_chunks::<64>().0.iter().chain(tail.as_chunks::<64>().0) {
        let mut w = [0u32; 64];
        for (word, four) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*four);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let one = h.wrapping_add(s1).wrapping_add(choice).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let two = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(one), c, b, a, one.wrapping_add(two));
        }
        for (sum, part) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *sum = sum.wrapping_add(part);
        }
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}

/// Small pictures for tests, made by hand: each begins like a real file of its kind and says its size.
#[cfg(test)]
pub mod samples {
    pub fn png(wide: u32, high: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend(wide.to_be_bytes());
        bytes.extend(high.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes
    }

    pub fn gif(wide: u16, high: u16) -> Vec<u8> {
        [&b"GIF89a"[..], &wide.to_le_bytes(), &high.to_le_bytes()].concat()
    }

    /// With a segment before the frame header, as a camera writes it.
    pub fn jpeg(wide: u16, high: u16) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, b'J', b'F', 0xff, 0xc2, 0, 11, 8];
        bytes.extend(high.to_be_bytes());
        bytes.extend(wide.to_be_bytes());
        bytes
    }

    /// As a camera writes it that was held another way up: `orientation` is what EXIF calls it, 1 to 8.
    pub fn jpeg_turned(wide: u16, high: u16, orientation: u8, little: bool) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe1, 0, 34];
        bytes.extend(b"Exif\0\0");
        if little {
            bytes.extend(b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0");
            bytes.extend([orientation, 0, 0, 0]);
        } else {
            bytes.extend(b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
            bytes.extend([0, orientation, 0, 0]);
        }
        bytes.extend([0, 0, 0, 0, 0xff, 0xc0, 0, 11, 8]);
        bytes.extend(high.to_be_bytes());
        bytes.extend(wide.to_be_bytes());
        bytes
    }

    pub fn webp(wide: u32, high: u32) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        bytes.extend(&(wide - 1).to_le_bytes()[..3]);
        bytes.extend(&(high - 1).to_le_bytes()[..3]);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_the_sha_256_of_the_bytes() {
        let hash = |text: &str| sha256(text.as_bytes());
        assert_eq!(hash(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hash("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            hash("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // Around the lengths at which the padding needs a block of its own.
        assert_eq!(hash(&"a".repeat(55)), "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318");
        assert_eq!(hash(&"a".repeat(56)), "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a");
        assert_eq!(hash(&"a".repeat(64)), "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb");
        assert_eq!(hash(&"a".repeat(1000)), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    #[test]
    fn pictures_are_known_by_their_bytes_and_say_their_size() {
        assert_eq!(inspect(&samples::png(640, 480)), Some((Format::Png, [640, 480])));
        assert_eq!(inspect(&samples::gif(32, 16)), Some((Format::Gif, [32, 16])));
        assert_eq!(inspect(&samples::jpeg(4000, 3000)), Some((Format::Jpeg, [4000, 3000])));
        assert_eq!(inspect(&samples::webp(1200, 800)), Some((Format::WebP, [1200, 800])));
    }

    #[test]
    fn a_photo_that_was_taken_upright_is_as_large_as_it_is_shown() {
        for little in [false, true] {
            for upright in 5..=8 {
                assert_eq!(inspect(&samples::jpeg_turned(4000, 3000, upright, little)).unwrap().1, [3000, 4000]);
            }
            for lying in 1..=4 {
                assert_eq!(inspect(&samples::jpeg_turned(4000, 3000, lying, little)).unwrap().1, [4000, 3000]);
            }
        }
        // A description that is cut off or says nonsense changes nothing.
        let mut odd = samples::jpeg_turned(4000, 3000, 6, false);
        odd[16..20].copy_from_slice(&[0xff; 4]);
        assert_eq!(inspect(&odd).unwrap().1, [4000, 3000]);
    }

    #[test]
    fn what_is_not_one_of_the_four_kinds_is_refused() {
        let assets = Assets::default();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
        let cut_off = &samples::png(10, 10)[..14];
        let without_size = samples::png(0, 10);
        let unpacks_to_too_much = samples::png(60_000, 60_000);
        for bytes in [&svg[..], b"<html>", b"", b"GIF89a", cut_off, &without_size, &unpacks_to_too_much] {
            assert_eq!(assets.put(bytes), Err(Refused::NotAPicture), "{}", String::from_utf8_lossy(bytes));
        }
        let mut large = samples::png(10, 10);
        large.resize(MAX_BYTES + 1, 0);
        assert_eq!(assets.put(&large), Err(Refused::TooBig));
    }

    #[test]
    fn a_picture_in_memory_comes_back_as_it_went_in() {
        let (assets, bytes) = (Assets::default(), samples::gif(3, 2));
        let picture = assets.put(&bytes).unwrap();
        assert_eq!((picture.format, picture.size, &picture.hash), (Format::Gif, [3, 2], &sha256(&bytes)));
        assert_eq!(assets.put(&bytes).unwrap(), picture);
        assert_eq!(assets.picture(&picture.hash), Some(picture.clone()));
        let (format, back) = assets.get(&picture.hash).unwrap();
        assert_eq!((format, &back[..]), (Format::Gif, &bytes[..]));
        assert!(assets.get(&sha256(b"another")).is_none());
    }

    #[test]
    fn pictures_are_files_named_by_their_hash_beside_the_drawing() {
        let drawing = std::env::temp_dir().join(format!("gruve-canvas-assets-{}/canvas.json", std::process::id()));
        let folder = folder_of(&drawing);
        assert_eq!(folder.file_name().unwrap(), "canvas.json.assets");
        let _ = std::fs::remove_dir_all(drawing.parent().unwrap());
        let bytes = samples::jpeg(800, 600);
        let picture = Assets::open(Some(folder.clone())).put(&bytes).unwrap();
        assert_eq!(std::fs::read(folder.join(&picture.hash)).unwrap(), bytes);
        let names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, [picture.hash.as_str()]);
        // The next canvas that opens the drawing knows them.
        let again = Assets::open(Some(folder.clone()));
        assert_eq!(again.picture(&picture.hash), Some(picture.clone()));
        assert_eq!(&again.get(&picture.hash).unwrap().1[..], &bytes[..]);
        // One whose size comes after a long description is still known, as it was when it was taken.
        let mut long = vec![0xff, 0xd8];
        for _ in 0..20 {
            long.extend([0xff, 0xe2, 0xff, 0xff]);
            long.resize(long.len() + 0xfffd, 0);
        }
        long.extend(&samples::jpeg(30, 20)[2..]);
        let late = again.put(&long).unwrap();
        assert_eq!(Assets::open(Some(folder.clone())).picture(&late.hash), Some(late.clone()));
        // A file that was taken away comes back when the same picture is given again.
        std::fs::remove_file(folder.join(&late.hash)).unwrap();
        assert!(again.get(&late.hash).is_none());
        again.put(&long).unwrap();
        assert!(again.get(&late.hash).is_some());
        std::fs::remove_file(folder.join(&late.hash)).unwrap();
        // A name is never a way out of the folder.
        std::fs::write(folder.join("../outside"), &bytes).unwrap();
        for name in ["../outside", "..", "", &picture.hash.to_uppercase(), &format!("{}/", picture.hash)] {
            assert!(again.get(name).is_none() && again.picture(name).is_none(), "{name}");
        }
        std::fs::remove_dir_all(drawing.parent().unwrap()).unwrap();
    }
}
