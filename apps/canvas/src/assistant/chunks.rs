//! Frames that are too long for one line. NeoPi sends such a frame in pieces once that was agreed on (version 2 of its
//! protocol): `rpc_chunk` frames in a row, each with a part of the frame's text in base64. Without the agreement it
//! refuses to answer anything longer than a megabyte, and the list of models is longer.

use serde_json::Value;

/// More than NeoPi ever puts together.
const LIMIT: u64 = 64 << 20;

/// The pieces of one frame so far.
struct Pieces {
    id: String,
    count: u64,
    /// How long the frame's text is going to be.
    length: usize,
    text: Vec<u8>,
    next: u64,
}

/// Puts frames together that came in pieces.
#[derive(Default)]
pub struct Chunks(Option<Pieces>);

impl Chunks {
    /// Takes a frame as it came, and returns the frame that is complete with it, if any: itself, unless it is a piece.
    /// Pieces that do not fit are dropped with all of their frame. Whoever waits for that hears nothing, as if it had
    /// never been sent.
    pub fn take(&mut self, frame: Value) -> Option<Value> {
        if frame["type"] != "rpc_chunk" {
            // Pieces come in a row, so what was begun is broken.
            self.0 = None;
            return Some(frame);
        }
        let pieces = self.0.take();
        let [index, count, length] = ["index", "count", "byteLength"].map(|field| frame[field].as_u64());
        let (index, count, length) = (index?, count?, length.filter(|length| *length <= LIMIT)?);
        let id = frame["chunkId"].as_str()?;
        let mut pieces = match pieces {
            _ if index == 0 => Pieces { id: id.to_owned(), count, length: length as usize, text: vec![], next: 0 },
            Some(pieces) => pieces,
            None => return None,
        };
        if (pieces.id.as_str(), pieces.count, pieces.length as u64, pieces.next) != (id, count, length, index) {
            return None;
        }
        pieces.text.extend(decode(frame["data"].as_str()?)?);
        pieces.next += 1;
        if pieces.text.len() > pieces.length {
            return None;
        }
        if pieces.next < pieces.count {
            self.0 = Some(pieces);
            return None;
        }
        serde_json::from_slice(&pieces.text).ok().filter(|_| pieces.text.len() == pieces.length)
    }
}

/// Base64 with the usual alphabet. `None` if there is anything else in it.
fn decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut held) = (0u32, 0);
    for letter in text.bytes() {
        let six = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = (bits << 6 | u32::from(six)) & 0xffff;
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
pub mod tests {
    use serde_json::json;

    use super::*;

    fn encode(bytes: &[u8]) -> String {
        const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::new();
        for group in bytes.chunks(3) {
            let bits = group.iter().fold(0u32, |bits, byte| bits << 8 | u32::from(*byte)) << (8 * (3 - group.len()));
            for i in 0..4 {
                let letter = LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char;
                text.push(if i <= group.len() { letter } else { '=' });
            }
        }
        text
    }

    /// The frame in pieces of `size` bytes, as NeoPi sends one that is too long.
    pub fn pieces(frame: &Value, size: usize) -> Vec<Value> {
        let text = frame.to_string();
        let parts: Vec<_> = text.as_bytes().chunks(size).collect();
        let piece = |(index, part): (usize, &&[u8])| {
            json!({"type": "rpc_chunk", "chunkId": "rpc-1", "index": index, "count": parts.len(),
                "byteLength": text.len(), "data": encode(part)})
        };
        parts.iter().enumerate().map(piece).collect()
    }

    #[test]
    fn a_frame_in_pieces_comes_out_whole() {
        let frame =
            json!({"type": "response", "id": "command-1", "data": {"text": "Grüße, a longer text → with more in it"}});
        for size in [1, 2, 3, 7, 1000] {
            let mut chunks = Chunks::default();
            let whole: Vec<_> = pieces(&frame, size).into_iter().filter_map(|piece| chunks.take(piece)).collect();
            assert_eq!(whole, std::slice::from_ref(&frame), "in pieces of {size}");
        }
        assert_eq!(Chunks::default().take(frame.clone()), Some(frame));
    }

    #[test]
    fn pieces_that_do_not_fit_bring_nothing_and_harm_nothing_after_them() {
        let frame = json!({"type": "response", "id": "command-1", "data": "some text that takes a few pieces"});
        let plain = json!({"type": "turn_end"});
        let all = pieces(&frame, 10);
        let broken: [Vec<Value>; 5] = [
            // One is missing, one comes twice, another frame comes in between, it begins in the middle.
            all.iter().enumerate().filter(|(i, _)| *i != 2).map(|(_, piece)| piece.clone()).collect(),
            all.iter().flat_map(|piece| [piece.clone(), piece.clone()]).collect(),
            all.iter().flat_map(|piece| [piece.clone(), plain.clone()]).collect(),
            all[1..].to_vec(),
            // They do not say how many they are and how long.
            all.iter()
                .map(|piece| json!({"type": "rpc_chunk", "chunkId": "x", "index": piece["index"], "data": "!"}))
                .collect(),
        ];
        for sent in broken {
            let mut chunks = Chunks::default();
            let came: Vec<_> = sent.into_iter().filter_map(|piece| chunks.take(piece)).collect();
            assert!(came.iter().all(|frame| *frame == plain), "{came:?}");
            // The next one is whole again.
            let whole: Vec<_> = all.iter().filter_map(|piece| chunks.take(piece.clone())).collect();
            assert_eq!(whole, std::slice::from_ref(&frame));
        }
        // It is not as long as it says.
        let mut wrong = all.clone();
        wrong.iter_mut().for_each(|piece| piece["byteLength"] = json!(frame.to_string().len() + 1));
        let mut chunks = Chunks::default();
        assert!(wrong.into_iter().all(|piece| chunks.take(piece).is_none()));
    }
}
