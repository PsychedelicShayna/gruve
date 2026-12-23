use std::io::{Cursor, Read};

use voiceportald::control::{Rejection, Request, Status, Token, read_request};

fn frame(op: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 44];
    bytes[..6].copy_from_slice(&[b'V', b'P', b'C', b'T', 1, op]);
    bytes[8..12].copy_from_slice(&(data.len() as u32).to_be_bytes());
    bytes[12..15].copy_from_slice(b"tok");
    bytes.extend(data);
    bytes
}

mod common;
use common::decode;

#[test]
fn reads_android_and_go_vectors() {
    use Request::*;
    let vectors = include_str!("../../testdata/portal-vectors.txt");
    let mut count = 0;
    for line in vectors
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let fields: Vec<_> = line.split('|').collect();
        let token = Token::new(fields[2].as_bytes()).unwrap();
        let bytes = decode(fields[4]);
        let mut input = &bytes[..];
        let expected = match fields[0] {
            "health" => Health {
                port: 12345,
                sequence: Some(u32::MAX),
                levels: true,
            },
            "open" => Open,
            "move" => Move { x: -17, y: 250 },
            "left-down" => Button {
                button: 1,
                action: 1,
            },
            "super-menu" => Key {
                key: 64,
                modifiers: 8,
                action: 0,
            },
            "period" | "slash" | "bar" => Key {
                key: decode(fields[3])[1] as u16,
                modifiers: 0,
                action: 0,
            },
            "heartbeat" => Heartbeat,
            "close" => Close,
            "audio-key" => Audio,
            "unicode-text" => Text("café\n\t\"$HOME\"".into()),
            "named-action" => Action("stt".into()),
            other => panic!("add an expectation for {other}"),
        };
        assert!(
            read_request(&mut input, &token) == Ok(expected),
            "{}",
            fields[0]
        );
        assert!(input.is_empty());
        count += 1;
    }
    assert_eq!(count, 13);
}

fn rejects(bytes: &[u8], op: u8, status: Status, consumed: usize) {
    let mut input = Cursor::new(bytes);
    let rejection = read_request(&mut input, &Token::new(b"tok").unwrap()).err();
    assert_eq!(rejection, Some(Rejection { op, status }));
    assert_eq!(input.position(), consumed as u64);
}

#[test]
fn rejects_from_header_before_body() {
    use Status::*;
    for (offset, byte, status) in [
        (0, 0, Malformed),
        (4, 2, Unsupported),
        (6, 1, Malformed),
        (7, 1, Malformed),
        (8, 0x40, TooLarge),
        (11, 4, Malformed),
        (12, 0, Auth),
        (43, 1, Auth),
    ] {
        let mut bytes = frame(1, &[0; 8]);
        bytes[offset] = byte;
        rejects(&bytes, 1, status, 44);
    }
    for (op, len, status) in [
        (99, u32::MAX, Unsupported),
        (17, 9, TooLarge),
        (20, 1, Malformed),
        (23, 65, TooLarge),
        (22, (1 << 20) + 1, TooLarge),
    ] {
        let mut bytes = frame(op, b"unread");
        bytes[8..12].copy_from_slice(&len.to_be_bytes());
        rejects(&bytes, op, status, 44);
        bytes[43] = 1;
        rejects(&bytes, op, Auth, 44);
    }
}

#[test]
fn bounds_text_and_action_in_bytes() {
    for (op, data) in [
        (22, vec![0xff]),
        (22, b"a\0b".to_vec()),
        (23, vec![]),
        (23, b"a b".to_vec()),
        (23, "é".as_bytes().to_vec()),
    ] {
        let bytes = frame(op, &data);
        rejects(&bytes, op, Status::Malformed, bytes.len());
    }
    let token = Token::new(b"tok").unwrap();
    let mut stream = frame(22, &[]);
    stream.extend(frame(22, &vec![b'x'; 1 << 20]));
    stream.extend(frame(23, &b"-_aZ09ab".repeat(8)));
    stream.extend(frame(21, &[]));
    // Fragment the headers and both variable bodies at arbitrary boundaries.
    struct Fragments<'a>(&'a [u8]);
    impl Read for Fragments<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let size = buf.len().min(7);
            self.0.read(&mut buf[..size])
        }
    }
    let mut input = Fragments(&stream);
    assert!(matches!(read_request(&mut input, &token), Ok(Request::Text(t)) if t.is_empty()));
    assert!(matches!(read_request(&mut input, &token), Ok(Request::Text(t)) if t.len() == 1 << 20));
    assert!(matches!(read_request(&mut input, &token), Ok(Request::Action(t)) if t.len() == 64));
    assert!(matches!(
        read_request(&mut input, &token),
        Ok(Request::Close)
    ));
}

#[test]
fn checks_health_flags_and_optional_attribution() {
    for (flags, reserved) in [(4, 0), (0, 1), (1, 0)] {
        let data = [0, 0, flags, reserved, 0, 0, 0, 0];
        rejects(&frame(1, &data), 1, Status::Malformed, 52);
    }
    let bytes = frame(1, &[0; 8]);
    assert!(matches!(
        read_request(&mut &bytes[..], &Token::new(b"tok").unwrap()),
        Ok(Request::Health {
            port: 0,
            sequence: None,
            levels: false
        })
    ));
}

#[test]
fn reports_truncation_without_exposing_data() {
    for (op, body) in [(19, &[0, 1, 2, 0][..]), (22, b"example")] {
        let bytes = frame(op, body);
        for end in 0..bytes.len() {
            rejects(
                &bytes[..end],
                if end < 44 { 0 } else { op },
                Status::Malformed,
                end,
            );
        }
    }
    assert!(Token::new(b"").is_none());
    assert!(Token::new(&[1; 33]).is_none());
}

#[test]
fn distinguishes_health_flags_and_input_fields() {
    use Request::*;
    let token = Token::new(b"tok").unwrap();
    let decode = |op, data: &[u8]| read_request(&mut &frame(op, data)[..], &token).unwrap();
    for (flags, sequence, levels) in [(1, Some(0x1234_5678), false), (2, None, true)] {
        assert!(
            decode(1, &[0x12, 0x34, flags, 0, 0x12, 0x34, 0x56, 0x78])
                == Health {
                    port: 0x1234,
                    sequence,
                    levels
                }
        );
    }
    assert!(
        decode(18, &[3, 2])
            == Button {
                button: 3,
                action: 2
            }
    );
    // The decoder preserves both key bytes. The input handler checks the catalog.
    assert!(
        decode(19, &[1, 2, 4, 1])
            == Key {
                key: 0x0102,
                modifiers: 4,
                action: 1
            }
    );
}
