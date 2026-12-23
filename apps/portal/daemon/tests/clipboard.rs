use voiceportald::Token;
use voiceportald::clipboard::{PasteMethod, Rejection, read_request};

mod common;
use common::decode;

fn frame(body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 44];
    bytes[..6].copy_from_slice(b"VPCL\x01\x01");
    bytes[8..12].copy_from_slice(&(body.len() as u32).to_be_bytes());
    bytes[12..15].copy_from_slice(b"tok");
    bytes.extend(body);
    bytes
}

#[test]
fn decodes_shared_android_and_go_vectors() {
    let mut methods = [false; 7];
    for line in include_str!("../../testdata/clipboard-vectors.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let fields: Vec<_> = line.split('|').collect();
        let method: usize = fields[1].parse().unwrap();
        let mut bytes = decode(fields[4]);
        let token = if fields[2].is_empty() {
            // The encoder fixture permits an empty token. The TLS listener
            // requires a configured secret, even for empty clipboard text.
            let token = Token::new(b"tok").unwrap();
            assert_eq!(
                read_request(&mut &bytes[..], &token, true).err(),
                Some(Rejection::Auth)
            );
            bytes[12..15].copy_from_slice(b"tok");
            token
        } else {
            Token::new(fields[2].as_bytes()).unwrap()
        };
        let mut input = &bytes[..];
        let request = read_request(&mut input, &token, true).unwrap();
        assert!(input.is_empty());
        assert_eq!(request.method as usize, method);
        assert_eq!(request.text.as_bytes(), decode(fields[3]));
        methods[method] = true;
    }
    assert!(methods.into_iter().all(|covered| covered));
}

fn rejects(bytes: &[u8], enabled: bool, status: Rejection, consumed: usize) {
    let mut input = bytes;
    let result = read_request(&mut input, &Token::new(b"tok").unwrap(), enabled);
    assert_eq!(result.err(), Some(status));
    assert_eq!(bytes.len() - input.len(), consumed);
}

#[test]
fn header_errors_leave_the_payload_unread() {
    use Rejection::*;
    for (offset, value) in [(0, 0), (4, 2), (5, 2), (6, 7), (7, 1)] {
        let mut bytes = frame(b"unread");
        bytes[offset] = value;
        rejects(&bytes, true, Malformed, 44);
    }
    let mut bytes = frame(b"unread");
    rejects(&bytes, false, Disabled, 44);
    bytes[43] = 1;
    rejects(&bytes, false, Auth, 44);
    rejects(&bytes, true, Auth, 44);
    for len in [(1u32 << 20) + 1, u32::MAX] {
        bytes[8..12].copy_from_slice(&len.to_be_bytes());
        rejects(&bytes, false, TooLarge, 44);
    }
}

#[test]
fn rejects_partial_frames_invalid_utf8_and_nul() {
    let bytes = frame(b"example");
    for end in 0..bytes.len() {
        rejects(&bytes[..end], true, Rejection::Malformed, end);
    }
    for data in [&b"ab\0cd"[..], &[0xff], &[0xc3]] {
        let bytes = frame(data);
        rejects(&bytes, true, Rejection::Malformed, bytes.len());
    }
}

#[test]
fn accepts_exactly_one_mebibyte_in_utf8() {
    let text = "é".repeat(1 << 19);
    let bytes = frame(text.as_bytes());
    let request = read_request(&mut &bytes[..], &Token::new(b"tok").unwrap(), true).unwrap();
    assert_eq!(request.method, PasteMethod::Default);
    assert!(request.text == text);
}
