use std::io::{self, Write};
use voiceportald::clipboard::{self, Rejection, Reply};
use voiceportald::control::{self, Status};

#[test]
fn control_echoes_the_raw_opcode_and_default_object() {
    use Status::*;
    for (code, status) in [
        Success,
        Malformed,
        Auth,
        Disabled,
        TooLarge,
        OperationFailed,
        Unsupported,
        Busy,
        NotOpen,
    ]
    .into_iter()
    .enumerate()
    {
        let mut bytes = Vec::new();
        control::write_reply(&mut bytes, 0xff, status, None).unwrap();
        assert_eq!(&bytes[..6], b"VPCR\x01\xff");
        assert_eq!(bytes[6], code as u8);
        assert_eq!(&bytes[7..], b"\0\0\0\0\x02{}");
    }
}

#[test]
fn control_caps_encoded_bytes_before_writing() {
    let body = format!(r#"{{"note":"{}"}}"#, "é".repeat(8186) + "!");
    assert_eq!(body.len(), 16384);
    let mut bytes = Vec::new();
    control::write_reply(&mut bytes, 1, Status::Success, Some(&body)).unwrap();
    assert_eq!(&bytes[..12], b"VPCR\x01\x01\0\0\0\0\x40\0");
    assert_eq!(&bytes[12..], body.as_bytes());
    bytes.clear();
    let oversized = body.replace('!', "é");
    control::write_reply(&mut bytes, 1, Status::Success, Some(&oversized)).unwrap();
    assert_eq!(&bytes[..12], b"VPCR\x01\x01\x04\0\0\0\0\x20");
    assert_eq!(&bytes[12..], br#"{"message":"response too large"}"#);
    bytes.clear();
    for short in ["", "0"] {
        assert!(control::write_reply(&mut bytes, 1, Status::Success, Some(short)).is_err());
        assert!(bytes.is_empty());
    }
}

#[test]
fn clipboard_replies_are_exactly_one_byte_each() {
    use Reply::*;
    let mut bytes = Vec::new();
    for reply in [
        Success,
        Rejected(Rejection::Malformed),
        Rejected(Rejection::Auth),
        Rejected(Rejection::Disabled),
        Rejected(Rejection::TooLarge),
        SetFailed,
        PasteFailed,
        Busy,
    ] {
        clipboard::write_reply(&mut bytes, reply).unwrap();
    }
    assert_eq!(bytes, [0, 1, 2, 3, 4, 5, 6, 7]);
}

struct Fragmented(Vec<u8>);

impl Write for Fragmented {
    fn write(&mut self, src: &[u8]) -> io::Result<usize> {
        self.0.push(src[0]);
        Ok(1)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn control_completes_partial_writes_and_propagates_failures() {
    let mut output = Fragmented(Vec::new());
    control::write_reply(&mut output, 0, Status::Malformed, None).unwrap();
    assert_eq!(output.0, b"VPCR\x01\0\x01\0\0\0\0\x02{}");
    for stop in 0..output.0.len() {
        let mut buf = vec![0; stop];
        let err = control::write_reply(&mut &mut buf[..], 0, Status::Malformed, None).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WriteZero);
        assert_eq!(buf, &output.0[..stop]);
    }
    assert!(clipboard::write_reply(&mut &mut [][..], Reply::Busy).is_err());
}
