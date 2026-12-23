use super::*;
use crate::{
    Token,
    phones::{Registry, Scope},
};
use std::net::Ipv4Addr;
use std::sync::Barrier;

const IP: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
fn owner() -> (Registry, Permit) {
    let r = Registry::legacy();
    let field = [1; 32];
    let p = r
        .authorize(Scope::Audio, &field, &Token::new(&field).unwrap())
        .unwrap();
    (r, p)
}

fn seal(grant: &Grant, seq: u32, data: &[u8]) -> Vec<u8> {
    let mut header = [0; HEADER];
    header[..5].copy_from_slice(b"VPRT\x02");
    header[5] = grant.channels;
    header[8..12].copy_from_slice(&grant.rate.to_be_bytes());
    header[12..16].copy_from_slice(&seq.to_be_bytes());
    header[16..].copy_from_slice(&grant.id);
    let mut nonce = [0; 12];
    nonce[..8].copy_from_slice(&grant.prefix);
    nonce[8..].copy_from_slice(&seq.to_be_bytes());
    let mut payload = data.to_vec();
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &grant.key[..]).unwrap());
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::from(header),
        &mut payload,
    )
    .unwrap();
    [header.as_slice(), &payload].concat()
}

fn decode(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn opens_shared_go_and_android_vectors_in_place() {
    let (_r, p) = owner();
    let now = Instant::now();
    let mut count = 0;
    for line in include_str!("../../../testdata/audio-vectors.txt")
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let v: Vec<_> = line.split('|').collect();
        let table = Sessions::new(48000, 1).unwrap();
        let id: [u8; 16] = decode(v[0]).try_into().unwrap();
        table.slots.lock().unwrap()[0] = Some(Session {
            peer: IP,
            permit: p.clone(),
            id,
            prefix: decode(v[2]).try_into().unwrap(),
            key: LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &decode(v[1])).unwrap()),
            expires: now + LIFETIME,
            window: None,
        });
        let mut packet = decode(v[5]);
        let pcm_addr = packet[HEADER..].as_ptr();
        let frame = table.open(IP, &mut packet, now).unwrap();
        assert_eq!(frame.sequence(), u32::from_str_radix(v[3], 16).unwrap());
        assert_eq!(frame.session_id(), id);
        assert_eq!(frame.pcm().unwrap(), decode(v[4]));
        assert_eq!(frame.pcm().unwrap().as_ptr(), pcm_addr);
        count += 1;
    }
    assert_eq!(count, 2);
}

#[test]
fn malformed_packets_leave_the_window_and_pending_key_untouched() {
    let (_r, p) = owner();
    let now = Instant::now();
    let table = Sessions::new(48000, 1).unwrap();
    let old = table.grant(IP, &p, now).unwrap();
    table.open(IP, &mut seal(&old, 1, &[0; 2]), now).unwrap();
    let next = table.grant(IP, &p, now).unwrap();
    let pkt = seal(&next, 10, &[0; MAX_PCM]);
    for offset in [0, 4, 5, 6, 7, 8, 12, 16, 32, MAX_PACKET - 1] {
        let mut bad = pkt.clone();
        bad[offset] ^= 1;
        assert!(table.open(IP, &mut bad, now).is_err());
    }
    assert!(
        table
            .open(
                IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)),
                &mut pkt.clone(),
                now
            )
            .is_err()
    );
    assert!(table.open(IP, &mut [0; MAX_PACKET + 1], now).is_err());
    assert!(table.open(IP, &mut seal(&next, 11, &[0; 3]), now).is_err());
    assert!(table.open(IP, &mut seal(&old, 2, &[0; 2]), now).is_ok());
    let mapped = IpAddr::V6(Ipv4Addr::LOCALHOST.to_ipv6_mapped());
    table.open(mapped, &mut pkt.clone(), now).unwrap();
    assert_eq!(
        table.open(IP, &mut pkt.clone(), now).err(),
        Some(AudioError::Replay)
    );
    assert!(table.open(IP, &mut seal(&old, 3, &[0; 2]), now).is_err());
    assert!(
        table
            .open(IP, &mut seal(&next, 12, &[0; 2]), now + LIFETIME)
            .is_err()
    );
}

#[test]
fn only_one_concurrent_open_consumes_a_sequence() {
    let (_r, p) = owner();
    let table = Sessions::new(48000, 1).unwrap();
    let now = Instant::now();
    let grant = table.grant(IP, &p, now).unwrap();
    let packet = seal(&grant, u32::MAX, &[0; 2]);
    let barrier = Barrier::new(8);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let mut bytes = packet.clone();
                    barrier.wait();
                    table.open(IP, &mut bytes, now).is_ok()
                })
            })
            .collect();
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|ok| *ok)
                .count(),
            1
        );
    });
    for (delta, accept) in [
        (64, false),
        (63, true),
        (63, false),
        (1, true),
        (u32::MAX, false),
    ] {
        let seq = u32::MAX - delta;
        let result = table.open(IP, &mut seal(&grant, seq, &[0; 2]), now).is_ok();
        assert_eq!(result, accept);
    }
}

#[test]
fn capacity_expiry_and_pending_replacement_are_bounded() {
    let (_r, p) = owner();
    let table = Sessions::new(48000, 1).unwrap();
    let now = Instant::now();
    for n in 1..=8 {
        table
            .grant(IpAddr::V4(Ipv4Addr::new(127, 0, 0, n)), &p, now)
            .unwrap();
    }
    let extra = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 9));
    assert_eq!(
        table.grant(extra, &p, now).err(),
        Some(AudioError::Capacity)
    );
    let old = table.grant(IP, &p, now).unwrap();
    let new = table.grant(IP, &p, now).unwrap();
    assert!(table.open(IP, &mut seal(&old, 0, &[0; 2]), now).is_err());
    table.open(IP, &mut seal(&new, 0, &[0; 2]), now).unwrap();
    assert_eq!(table.grant(IP, &p, now).err(), Some(AudioError::Capacity));
    table.grant(extra, &p, now + LIFETIME).unwrap();
}

#[test]
fn revocation_releases_sender_and_blocks_borrowed_pcm() {
    let (r1, a) = owner();
    let (_r2, b) = owner();
    let table = Sessions::new(48000, 1).unwrap();
    let mut gate = SenderGate::default();
    let now = Instant::now();
    let from = SocketAddr::new(IP, 50200);
    let other = SocketAddr::new(IP, 50201);
    let first = table.grant(IP, &a, now).unwrap();
    let second = table.grant(IP, &b, now).unwrap();
    let mut bytes = seal(&first, 10, &[1, 2]);
    let live = table.open(IP, &mut bytes, now).unwrap();
    assert!(gate.admit(from, &live, now));
    let mut blocked = seal(&second, 0, &[1, 2]);
    let pending = table.open(IP, &mut blocked, now).unwrap();
    assert!(!gate.admit(from, &pending, now));
    assert!(!gate.admit(other, &pending, now));
    drop(r1);
    assert!(live.pcm().is_none());
    assert!(!gate.admit(from, &live, now));
    assert!(table.open(IP, &mut seal(&first, 11, &[0; 2]), now).is_err());
    let mut current = seal(&second, 2, &[1, 2]);
    assert!(gate.admit(other, &table.open(IP, &mut current, now).unwrap(), now));
    let mut reordered = seal(&second, 1, &[1, 2]);
    assert!(!gate.admit(other, &table.open(IP, &mut reordered, now).unwrap(), now));
    let mut later = seal(&second, 3, &[1, 2]);
    let frame = table.open(IP, &mut later, now).unwrap();
    assert!(!gate.admit(from, &frame, now + SENDER_HOLD - Duration::from_nanos(1)));
    assert!(gate.admit(from, &frame, now + SENDER_HOLD));
}

#[test]
fn format_and_grant_fields_match_the_android_client() {
    for (rate, channels) in [(7999, 1), (48000, 0), (48000, 3), (192001, 2)] {
        assert!(Sessions::new(rate, channels).is_err());
    }
    let (_r, p) = owner();
    let table = Sessions::new(48000, 1).unwrap();
    let grant = table.grant(IP, &p, Instant::now()).unwrap();
    let body: serde_json::Value = serde_json::from_str(&grant.body()).unwrap();
    for (field, len) in [("key", 64), ("session_id", 32), ("nonce_prefix", 16)] {
        let s = body[field].as_str().unwrap();
        assert!(
            s.len() == len
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }
    assert_eq!(body["expires_in_ms"], 600000);
    assert_eq!(body["rate"], 48000);
    assert_eq!(body["channels"], 1);
    assert_eq!(body["max_pcm"], 1920);
}

#[test]
fn fifo_delivery_respects_demand_and_latency_and_never_replays_after_reconnect() {
    use super::output::{Delivery, PcmOutput, PipeWireFifo, Receiver};
    use rustix::fs::{CWD, Mode, OFlags, mkfifoat, open};
    use std::cell::Cell;
    use std::io::{self, Read};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.fifo");
    mkfifoat(CWD, &path, Mode::RUSR | Mode::WUSR).unwrap();
    let reader = || {
        std::fs::File::from(
            open(
                &path,
                OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .unwrap(),
        )
    };
    let demand = Cell::new(Some(false));
    let connect = || {
        PipeWireFifo::open(&path, || {
            demand.get().ok_or(io::ErrorKind::BrokenPipe.into())
        })
    };
    assert!(connect().is_err());
    let read = reader();
    let mut sink = connect().unwrap();
    let sessions = Sessions::new(48000, 1).unwrap();
    let now = Instant::now();
    let (_reg, p) = owner();
    let grant = sessions.grant(IP, &p, now).unwrap();
    let mut rx = Receiver::new(&sessions, Duration::from_millis(20)).unwrap();
    let data = [42; 1920];
    let accepted = Cell::new(None);
    let mut send = |seq, sink: &mut dyn PcmOutput| {
        rx.receive_observed(
            SocketAddr::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(), 54321),
            &mut seal(&grant, seq, &data),
            now,
            sink,
            |peer, seq, pcm| {
                assert_eq!(peer, SocketAddr::new(IP, 54321));
                assert!(pcm == data);
                accepted.set(Some(seq));
            },
        )
    };
    assert_eq!(send(0, &mut sink).unwrap(), Delivery::Idle);
    assert_eq!(accepted.get(), Some(0));
    assert_eq!(sink.queued_bytes().unwrap(), 0);
    demand.set(Some(true));
    assert_eq!(
        send(1, &mut sink).unwrap(),
        Delivery::Written {
            sequence: 1,
            bytes: 1920
        }
    );
    assert_eq!(send(2, &mut sink).unwrap(), Delivery::Dropped);
    assert_eq!(accepted.get(), Some(2));
    assert_eq!(sink.queued_bytes().unwrap(), 1920);
    demand.set(None);
    assert_eq!(send(3, &mut sink).unwrap_err().kind(), io::ErrorKind::Other);
    demand.set(Some(true));
    let mut first = [0; 1920];
    (&read).read_exact(&mut first).unwrap();
    assert!(first == data);
    drop(read);
    assert_eq!(
        send(4, &mut sink).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    drop(sink);
    let _read = reader();
    let mut replacement = connect().unwrap();
    assert_eq!(
        send(4, &mut replacement).unwrap(),
        Delivery::Rejected(AudioError::Replay)
    );
    assert_eq!(replacement.queued_bytes().unwrap(), 0);
    assert_eq!(
        send(5, &mut replacement).unwrap(),
        Delivery::Written {
            sequence: 5,
            bytes: 1920
        }
    );
    // Undrained bytes remain visible after the last reader disappears.
    drop(_read);
    assert_eq!(replacement.queued_bytes().unwrap(), 1920);
    assert_eq!(
        send(7, &mut replacement).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(accepted.get(), Some(7));
    assert_eq!(send(6, &mut replacement).unwrap(), Delivery::Late);
    assert_eq!(accepted.get(), Some(7));
}

#[test]
fn fifo_will_not_replace_or_write_regular_files_or_follow_symlinks() {
    use super::output::PipeWireFifo;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture");
    std::fs::write(&path, b"unchanged").unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    for p in [&path, &link] {
        assert!(PipeWireFifo::open(p, || Ok(true)).is_err());
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"unchanged");
}

#[test]
fn output_drops_on_would_block_and_rechecks_revocation_after_queue_probe() {
    use super::output::{Delivery, PcmOutput, Receiver};
    use std::{cell::RefCell, io};
    struct SlowOutput {
        registry: RefCell<Option<Registry>>,
        attempts: usize,
    }
    impl PcmOutput for SlowOutput {
        fn demanded(&self) -> io::Result<bool> {
            Ok(true)
        }
        fn queued_bytes(&self) -> io::Result<u64> {
            if self.attempts > 0 {
                self.registry.borrow_mut().take();
            }
            Ok(0)
        }
        fn write_frame(&mut self, _: &[u8]) -> io::Result<()> {
            self.attempts += 1;
            Err(io::ErrorKind::WouldBlock.into())
        }
    }
    let (registry, permit) = owner();
    let mut output = SlowOutput {
        registry: RefCell::new(Some(registry)),
        attempts: 0,
    };
    let table = Sessions::new(48000, 1).unwrap();
    let mut rx = Receiver::new(&table, Duration::from_millis(150)).unwrap();
    let now = Instant::now();
    let grant = table.grant(IP, &permit, now).unwrap();
    let mut send = |seq| {
        rx.receive(
            SocketAddr::new(IP, 54321),
            &mut seal(&grant, seq, &[7; 960]),
            now,
            &mut output,
        )
        .unwrap()
    };
    assert_eq!(send(0), Delivery::Dropped);
    assert_eq!(send(1), Delivery::Skipped);
    assert_eq!(output.attempts, 1);
    assert!(!permit.is_valid());
}

#[test]
fn takeover_cannot_play_a_frame_older_than_a_blocked_one() {
    let (_r1, a) = owner();
    let (_r2, b) = owner();
    let table = Sessions::new(48000, 1).unwrap();
    let mut gate = SenderGate::default();
    let now = Instant::now();
    let peer = SocketAddr::new(IP, 50200);
    let first = table.grant(IP, &a, now).unwrap();
    let second = table.grant(IP, &b, now).unwrap();
    for (grant, seq, when, late, admit) in [
        (&first, 1, now, false, true),
        (&second, 10, now, false, false),
        (&second, 9, now + SENDER_HOLD, true, false),
        (&second, 11, now + SENDER_HOLD, false, true),
        (&first, 0, now + 2 * SENDER_HOLD, true, false),
    ] {
        let mut bytes = seal(grant, seq, &[0, 1]);
        let frame = table.open(IP, &mut bytes, when).unwrap();
        assert_eq!(frame.is_late(), late);
        assert_eq!(gate.admit(peer, &frame, when), admit);
    }
}

#[test]
fn stereo_requires_complete_interleaved_sample_pairs() {
    let (_r, p) = owner();
    let table = Sessions::new(44100, 2).unwrap();
    let now = Instant::now();
    let grant = table.grant(IP, &p, now).unwrap();
    for (seq, size) in [0, 2, 6, MAX_PCM - 2, MAX_PCM + 4].into_iter().enumerate() {
        let mut bytes = seal(&grant, seq as u32, &vec![0; size]);
        assert_eq!(
            table.open(IP, &mut bytes, now).err(),
            Some(AudioError::Format)
        );
    }
    for (seq, size) in [(5, 4), (6, MAX_PCM)] {
        let pcm = [1, 2, 3, 4].repeat(size / 4);
        let mut bytes = seal(&grant, seq, &pcm);
        assert_eq!(
            table.open(IP, &mut bytes, now).unwrap().pcm(),
            Some(&pcm[..])
        );
    }
}
