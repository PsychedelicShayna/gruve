//! VPRT v2 receive state for one source. The host owns UDP and playback.
//! Use a receive buffer larger than [MAX_PACKET] to detect oversized datagrams.
use crate::phones::Permit;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const HEADER: usize = 32;
const TAG: usize = 16;
const MAX_PCM: usize = 1920;
pub const MAX_PACKET: usize = HEADER + MAX_PCM + TAG;
const LIFETIME: Duration = Duration::from_secs(600);
const SENDER_HOLD: Duration = Duration::from_secs(2);

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum AudioError {
    Format,
    Version,
    Unauthorized,
    Replay,
    Capacity,
    Unavailable,
}

/// Authenticated, borrowed PCM. Keep a single receive loop per source.
/// Consult the sender gate before delivery and call `pcm` at the sink.
pub struct Frame<'a> {
    source: IpAddr,
    session: [u8; 16],
    seq: u32,
    late: bool,
    permit: Permit,
    data: &'a [u8],
}

impl Frame<'_> {
    pub fn sequence(&self) -> u32 {
        self.seq
    }
    pub fn session_id(&self) -> [u8; 16] {
        self.session
    }
    /// An authenticated packet below this session's highest seen sequence.
    /// Useful for late counters even when another sender was foreground.
    pub fn is_late(&self) -> bool {
        self.late
    }
    pub fn pcm(&self) -> Option<&[u8]> {
        self.permit.is_valid().then_some(self.data)
    }
}

/// Non-wrapping 32-bit sequence numbers. Calculate the candidate window
/// without updating the session until the entire packet authenticates.
#[derive(Clone, Copy)]
struct Window {
    highest: u32,
    seen: u64,
}

impl Window {
    fn next(current: Option<Self>, seq: u32) -> Result<Self, AudioError> {
        let Some(Self { highest, seen }) = current else {
            return Ok(Self {
                highest: seq,
                seen: 1,
            });
        };
        if seq > highest {
            return Ok(Self {
                highest: seq,
                seen: seen.checked_shl(seq - highest).unwrap_or(0) | 1,
            });
        }
        let bit = 1u64.checked_shl(highest - seq).ok_or(AudioError::Replay)?;
        if seen & bit != 0 {
            return Err(AudioError::Replay);
        }
        Ok(Self {
            highest,
            seen: seen | bit,
        })
    }
}

struct Session {
    peer: IpAddr,
    permit: Permit,
    id: [u8; 16],
    prefix: [u8; 8],
    key: LessSafeKey,
    expires: Instant,
    window: Option<Window>,
}

impl Session {
    fn belongs(&self, peer: IpAddr, permit: &Permit) -> bool {
        self.peer == peer && self.permit.same_generation(permit)
    }
    fn valid(&self, now: Instant) -> bool {
        self.permit.is_valid() && now < self.expires
    }
}

type Slots = [Option<Session>; 8];

/// Share this bounded table between the TLS handler and one UDP receiver.
pub struct Sessions {
    rate: u32,
    channels: u8,
    slots: Mutex<Slots>,
}

impl Sessions {
    pub fn new(rate: u32, channels: u8) -> Result<Self, AudioError> {
        if !(8000..=192000).contains(&rate) || !matches!(channels, 1 | 2) {
            return Err(AudioError::Format);
        }
        Ok(Self {
            rate,
            channels,
            slots: Mutex::default(),
        })
    }

    /// Purge on a host maintenance timer. Invalid slots also stop working
    /// immediately on receive and are reclaimed before new grants.
    pub fn purge(&self, now: Instant) {
        Self::clear_stale(&mut self.slots.lock().unwrap(), now)
    }

    fn clear_stale(slots: &mut Slots, now: Instant) {
        for slot in slots {
            if slot.as_ref().is_some_and(|s| !s.valid(now)) {
                *slot = None;
            }
        }
    }

    /// Only the authenticated audio control handler may issue keys.
    pub(crate) fn grant(
        &self,
        peer: IpAddr,
        permit: &Permit,
        now: Instant,
    ) -> Result<Grant, AudioError> {
        let peer = peer.to_canonical();
        let mut slots = self.slots.lock().unwrap();
        Self::clear_stale(&mut slots, now);
        if !permit.is_valid() {
            return Err(AudioError::Unauthorized);
        }
        // A pending replacement must reuse its existing slot even if an
        // earlier hole exists. Keep the active key until first verified use.
        let index = slots
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|s| s.belongs(peer, permit) && s.window.is_none())
            })
            .or_else(|| slots.iter().position(Option::is_none))
            .ok_or(AudioError::Capacity)?;
        let rng = SystemRandom::new();
        let mut key = Zeroizing::new([0u8; 32]);
        let mut id = [0; 16];
        let mut prefix = [0; 8];
        for buf in [&mut key[..], &mut id[..], &mut prefix[..]] {
            rng.fill(buf).map_err(|_| AudioError::Unavailable)?;
        }
        if slots.iter().flatten().any(|s| s.id == id) {
            return Err(AudioError::Unavailable);
        }
        let aead = UnboundKey::new(&AES_256_GCM, &key[..]).map_err(|_| AudioError::Unavailable)?;
        slots[index] = Some(Session {
            peer,
            permit: permit.clone(),
            id,
            prefix,
            key: LessSafeKey::new(aead),
            expires: now + LIFETIME,
            window: None,
        });
        Ok(Grant {
            id,
            prefix,
            key,
            rate: self.rate,
            channels: self.channels,
        })
    }

    /// Verify the header and open PCM in the original receive buffer.
    /// Discard the entire datagram on any failure, even if bytes changed.
    pub fn open<'a>(
        &self,
        peer: IpAddr,
        packet: &'a mut [u8],
        now: Instant,
    ) -> Result<Frame<'a>, AudioError> {
        let stride = 2 * usize::from(self.channels);
        if !(HEADER + TAG + stride..=MAX_PACKET).contains(&packet.len()) {
            return Err(AudioError::Format);
        }
        let (header, ciphertext) = packet.split_at_mut(HEADER);
        if &header[..5] != b"VPRT\x02" {
            return Err(AudioError::Version);
        }
        if header[5..8] != [self.channels, 0, 0]
            || header[8..12] != self.rate.to_be_bytes()
            || !(ciphertext.len() - TAG).is_multiple_of(stride)
        {
            return Err(AudioError::Format);
        }
        let peer = peer.to_canonical();
        let seq = u32::from_be_bytes(header[12..16].try_into().unwrap());
        let id: [u8; 16] = header[16..].try_into().unwrap();
        let mut slots = self.slots.lock().unwrap();
        let index = slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|s| s.peer == peer && s.id == id))
            .ok_or(AudioError::Unauthorized)?;
        let s = slots[index].as_mut().unwrap();
        if !s.valid(now) {
            slots[index] = None;
            return Err(AudioError::Unauthorized);
        }
        let next = Window::next(s.window, seq)?;
        let mut nonce = [0; 12];
        nonce[..8].copy_from_slice(&s.prefix);
        nonce[8..].copy_from_slice(&header[12..16]);
        let data = s
            .key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(header),
                ciphertext,
            )
            .map_err(|_| AudioError::Unauthorized)?;
        let permit = s.permit.clone();
        let activated = s.window.replace(next).is_none();
        if activated {
            // There is exactly one pending key per owner/address. Only its
            // activation retires the previous key. Old frames cannot do so.
            for (i, slot) in slots.iter_mut().enumerate() {
                if i != index
                    && slot
                        .as_ref()
                        .is_some_and(|other| other.belongs(peer, &permit))
                {
                    *slot = None;
                }
            }
        }
        Ok(Frame {
            source: peer,
            session: id,
            seq,
            late: seq < next.highest,
            permit,
            data,
        })
    }
}

pub(crate) struct Grant {
    id: [u8; 16],
    prefix: [u8; 8],
    key: Zeroizing<[u8; 32]>,
    rate: u32,
    channels: u8,
}

impl Grant {
    pub(crate) fn body(&self) -> Zeroizing<String> {
        use std::fmt::Write;
        let mut s = Zeroizing::new(String::with_capacity(320));
        // Only fixed field names, hex bytes and bounded integers. Avoid
        // materializing bearer strings in a JSON value tree or logs.
        for (name, bytes) in [
            ("session_id", &self.id[..]),
            ("key", &self.key[..]),
            ("nonce_prefix", &self.prefix[..]),
        ] {
            let sep = if s.is_empty() { '{' } else { ',' };
            s.push(sep);
            write!(s, "\"{name}\":\"").unwrap();
            for byte in bytes {
                write!(s, "{byte:02x}").unwrap();
            }
            s.push('"');
        }
        write!(
            s,
            ",\"expires_in_ms\":{},\"rate\":{},\"channels\":{},\"max_pcm\":{MAX_PCM}}}",
            LIFETIME.as_millis(),
            self.rate,
            self.channels
        )
        .unwrap();
        s
    }
}

struct Sender {
    addr: SocketAddr,
    permit: Permit,
    session: [u8; 16],
    seq: u32,
    seen: Instant,
}

/// One foreground sender per source. A removed owner's lease ends
/// immediately. Unseen reordered packets authenticate but are never played.
#[derive(Default)]
pub struct SenderGate(Option<Sender>);

impl SenderGate {
    pub fn admit(&mut self, peer: SocketAddr, frame: &Frame<'_>, now: Instant) -> bool {
        let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
        if frame.is_late() || peer.ip() != frame.source || !frame.permit.is_valid() {
            return false;
        }
        if let Some(last) = &self.0 {
            if (peer != last.addr || !last.permit.same_generation(&frame.permit))
                && last.permit.is_valid()
                && now.saturating_duration_since(last.seen) < SENDER_HOLD
            {
                return false;
            }
            if last.session == frame.session && frame.seq <= last.seq {
                return false;
            }
        }
        self.0 = Some(Sender {
            addr: peer,
            permit: frame.permit.clone(),
            session: frame.session,
            seq: frame.seq,
            seen: now,
        });
        true
    }
}

#[cfg(test)]
mod tests;

pub mod output;
