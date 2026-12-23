//! Local HTTPS servers that answer like the transcription providers and note when things happened.

use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{HandshakeKind, ServerConfig, ServerConnection, StreamOwned};
use serde_json::json;

use crate::profile::Profile;
use crate::{Result, clip, profile};

pub const TRANSCRIPT: &str = "The stand-in heard every word.";
const MAX_BODY: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Connection {
    pub accepted: Instant,
    /// End of the TLS handshake. A connection may then sit unused.
    pub secured: Option<Instant>,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub first_byte: Instant,
    pub body_end: Instant,
    pub replied: Instant,
    pub bytes: usize,
    pub audio: bool,
    /// The text to speak, if this was a request for speech.
    pub text: Option<String>,
}

/// Recognition the client has to wait for.
#[derive(Clone, Debug)]
pub struct Job {
    pub created: Instant,
    pub done: Instant,
    /// Arrival of the first request that saw the job finished; absent if the reply itself carried the text.
    pub noticed: Option<Instant>,
}

#[derive(Default, Clone, Debug)]
pub struct Log {
    pub connections: Vec<Connection>,
    pub requests: Vec<Request>,
    pub jobs: Vec<Job>,
}

#[derive(Default)]
struct State {
    log: Log,
    position: f64,
    /// Length of the audio uploaded for this sample.
    uploaded: Option<f64>,
    sockets: Vec<TcpStream>,
}

pub struct StandIn {
    profile: &'static Profile,
    state: Mutex<State>,
}

struct Reply {
    status: u16,
    body: serde_json::Value,
    at: Instant,
    /// Speech instead of the JSON body.
    sound: Option<Vec<u8>>,
}

impl StandIn {
    /// Listens on 443 and writes the certificate clients must trust to `authority`.
    pub fn start(profile: &'static Profile, authority: &Path) -> Result<Arc<Self>> {
        let config = Arc::new(tls(profile.host, authority)?);
        let listener = TcpListener::bind("127.0.0.1:443")?;
        let server = Arc::new(Self { profile, state: Mutex::default() });
        let accepting = server.clone();
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let accepted = Instant::now();
                let (server, config) = (accepting.clone(), config.clone());
                thread::spawn(move || {
                    // A client may leave at any time; the driver reports a dictation that did not finish.
                    let _ = server.converse(socket, accepted, config);
                });
            }
        });
        Ok(server)
    }

    /// Forget the previous sample.
    pub fn begin(&self, position: f64) {
        let mut state = self.state.lock().unwrap();
        state.log = Log::default();
        state.position = position;
        state.uploaded = None;
    }

    pub fn log(&self) -> Log {
        self.state.lock().unwrap().log.clone()
    }

    /// People pause between dictations for longer than servers keep idle connections. Samples do not,
    /// so end every connection here; otherwise reuse across samples would look free.
    pub fn hang_up(&self) {
        for socket in self.state.lock().unwrap().sockets.drain(..) {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    fn converse(&self, mut socket: TcpStream, accepted: Instant, config: Arc<ServerConfig>) -> Result<()> {
        socket.set_nodelay(true)?;
        let index = {
            let mut state = self.state.lock().unwrap();
            state.sockets.push(socket.try_clone()?);
            state.log.connections.push(Connection { accepted, secured: None });
            state.log.connections.len() - 1
        };
        let mut session = ServerConnection::new(config)?;
        while session.is_handshaking() {
            session.complete_io(&mut socket)?;
        }
        if session.handshake_kind() == Some(HandshakeKind::FullWithHelloRetryRequest) {
            eprintln!("a handshake took an extra round trip, which the providers do not need");
            socket.shutdown(Shutdown::Both)?;
            return Err("handshake was retried".into());
        }
        self.state.lock().unwrap().log.connections.get_mut(index)
            .ok_or("the sample ended during the handshake")?.secured = Some(Instant::now());
        let mut stream = BufReader::new(StreamOwned::new(session, socket));
        while !stream.fill_buf()?.is_empty() {
            let first_byte = Instant::now();
            let (line, body, close) = read_request(&mut stream)?;
            let body_end = Instant::now();
            let audio = body.windows(4).take(4096).any(|w| w == b"RIFF" || w == b"fLaC");
            let reply = self.answer(&line, &body, first_byte, body_end);
            thread::sleep(reply.at.saturating_duration_since(Instant::now()));
            let text = if reply.status == 204 { String::new() } else { reply.body.to_string() };
            let replied = Instant::now();
            self.state.lock().unwrap().log.requests.push(Request {
                first_byte, body_end, replied, bytes: body.len(), audio, text: speech_text(&line, &body),
            });
            let out = stream.get_mut();
            if let Some(sound) = reply.sound {
                // Like xAI: the length is not declared, and the connection ends with the sound.
                out.write_all(b"HTTP/1.1 200 Stand-in\r\nContent-Type: audio/wav\r\nConnection: close\r\n\r\n")?;
                out.write_all(&clip::endless_wav_header(profile::VOICE_RATE))?;
                out.write_all(&sound)?;
                out.conn.send_close_notify();
                out.flush()?;
                break;
            }
            let head = format!("HTTP/1.1 {} Stand-in\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                               reply.status, text.len());
            out.write_all((head + &text).as_bytes())?;
            out.flush()?;
            if close {
                break;
            }
        }
        Ok(())
    }

    fn answer(&self, line: &str, body: &[u8], first_byte: Instant, now: Instant) -> Reply {
        let served = now + Duration::from_secs_f64(self.profile.serve_ms / 1000.0);
        let ok = |body| Reply { status: 200, body, at: served, sound: None };
        let mut state = self.state.lock().unwrap();
        let mut words = line.split(' ');
        let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        match (self.profile.provider, method, path) {
            ("soniox", "POST", "/v1/files") | ("assemblyai", "POST", "/v2/upload") => {
                let Some(seconds) = audio_seconds(body) else { return refuse(served, "unreadable audio") };
                state.uploaded = Some(seconds);
                ok(json!({"id": "file", "upload_url": format!("https://{}/file", self.profile.host)}))
            }
            ("soniox", "POST", "/v1/transcriptions") | ("assemblyai", "POST", "/v2/transcript") => {
                let Some(seconds) = state.uploaded else { return refuse(served, "nothing was uploaded") };
                let done = now + self.profile.processing(seconds, state.position);
                state.log.jobs.push(Job { created: now, done, noticed: None });
                ok(json!({"id": "job", "status": "queued"}))
            }
            ("soniox", "GET", "/v1/transcriptions/job") | ("assemblyai", "GET", "/v2/transcript/job") => {
                let Some(job) = state.log.jobs.last_mut() else { return refuse(served, "no such job") };
                if now < job.done {
                    return ok(json!({"id": "job", "status": "processing"}));
                }
                job.noticed.get_or_insert(first_byte);
                // Soniox gives the text only in the request after this one.
                let text = if self.profile.provider == "assemblyai" { json!(TRANSCRIPT) } else { json!(null) };
                ok(json!({"id": "job", "status": "completed", "text": text}))
            }
            ("soniox", "GET", "/v1/transcriptions/job/transcript") => {
                if state.log.jobs.last().is_none_or(|job| now < job.done) {
                    return refuse(served, "the job is not finished");
                }
                ok(json!({"id": "job", "text": TRANSCRIPT}))
            }
            ("soniox" | "assemblyai", "DELETE", _) => Reply { status: 204, body: json!(null), at: served, sound: None },
            ("openai", "POST", "/v1/audio/transcriptions") | ("xai", "POST", "/v1/stt") => {
                let Some(seconds) = audio_seconds(body) else { return refuse(served, "unreadable audio") };
                let done = now + self.profile.processing(seconds, state.position);
                state.log.jobs.push(Job { created: now, done, noticed: None });
                Reply { status: 200, body: json!({"text": TRANSCRIPT}), at: done, sound: None }
            }
            ("xai", "POST", "/v1/tts") => {
                let Some(text) = speech_text(line, body) else { return refuse(served, "no text to speak, or in another format than the stand-in has") };
                let wait = profile::VOICE_WAIT_MS + profile::VOICE_WAIT_PER_CHARACTER_MS * text.chars().count() as f64;
                Reply { status: 200, body: json!(null), at: now + Duration::from_secs_f64(wait / 1000.0),
                        sound: Some(profile::sound(&text)) }
            }
            _ => refuse(served, "the stand-in does not know this request"),
        }
    }
}

fn refuse(at: Instant, why: &str) -> Reply {
    eprintln!("stand-in refused a request: {why}");
    Reply { status: 400, body: json!({"error": why}), at, sound: None }
}

/// The text of a request for speech, in the only format the stand-in can answer with.
fn speech_text(line: &str, body: &[u8]) -> Option<String> {
    let request: serde_json::Value = line.starts_with("POST /v1/tts ").then(|| serde_json::from_slice(body).ok())??;
    if request.get("output_format")? != &json!({"codec": "wav", "sample_rate": profile::VOICE_RATE}) {
        return None;
    }
    Some(request.get("text")?.as_str()?.to_owned())
}

/// Length of the WAV or FLAC audio inside a plain or multipart body.
fn audio_seconds(body: &[u8]) -> Option<f64> {
    let head = &body[..body.len().min(4096)];
    if let Some(at) = head.windows(4).position(|w| w == b"RIFF") {
        // The multipart trailer follows the data, so the WAV reader finds its own end.
        return Some(clip::pcm(&body[at..]).ok()?.len() as f64 / (clip::RATE * 2) as f64);
    }
    let at = head.windows(4).position(|w| w == b"fLaC")?;
    // STREAMINFO comes first: block sizes, frame sizes, 20 bits of sample rate at byte 10, channels
    // and sample size, and 36 bits of sample count that end at byte 18.
    let (header, info) = (body.get(at + 4..at + 8)?, body.get(at + 8..at + 42)?);
    let number = |bytes: &[u8]| bytes.iter().fold(0, |n, b| n << 8 | u64::from(*b));
    let (rate, count) = (number(&info[10..13]) >> 4, number(&info[13..18]) & 0xf_ffff_ffff);
    let mono_16_bit = info[12] & 15 == 0 && info[13] >> 4 == 15;
    if header[0] & 0x7f != 0 || number(&header[1..]) != 34 || rate != clip::RATE as u64 || !mono_16_bit || count == 0 {
        return None;
    }
    // The top bit marks the last block before the sound.
    let mut next = at + 4;
    loop {
        let block = body.get(next..next + 4)?;
        next += 4 + number(&block[1..]) as usize;
        if block[0] & 0x80 != 0 {
            break;
        }
    }
    // An upload that lost its sound would look fast. Without decoding, the least it can take is known.
    let frames = count.div_ceil(number(&info[2..4]).max(1));
    let least = frames * number(&info[4..7]).max(2);
    let sound = body.get(next..)?;
    (matches!(sound, [0xff, 0xf8 | 0xf9, ..]) && sound.len() as u64 >= least).then(|| count as f64 / rate as f64)
}

fn read_request(stream: &mut impl BufRead) -> Result<(String, Vec<u8>, bool)> {
    let mut line = String::new();
    stream.read_line(&mut line)?;
    let (mut length, mut close) = (0, false);
    loop {
        let mut header = String::new();
        if stream.read_line(&mut header)? == 0 {
            return Err("request ended inside its headers".into());
        }
        let Some((name, value)) = header.trim_end().split_once(':') else { break };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse()?,
            "connection" => close = value.trim().eq_ignore_ascii_case("close"),
            "transfer-encoding" => return Err("chunked bodies are not supported yet".into()),
            _ => {}
        }
    }
    if length > MAX_BODY {
        return Err("request body is too large".into());
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    Ok((line.trim_end().to_owned(), body, close))
}

/// A throwaway authority, and a certificate it signs for `host`.
fn tls(host: &str, authority: &Path) -> Result<ServerConfig> {
    let ca_key = rcgen::KeyPair::generate()?;
    let mut ca = rcgen::CertificateParams::new(Vec::new())?;
    ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign, rcgen::KeyUsagePurpose::DigitalSignature];
    ca.distinguished_name.push(rcgen::DnType::CommonName, "gruve-bench throwaway authority");
    let ca = ca.self_signed(&ca_key)?;
    // Beside the usual authorities, because loading those is part of what a connection costs.
    let system = env::var("SSL_CERT_FILE").unwrap_or_else(|_| "/etc/ssl/certs/ca-certificates.crt".into());
    let usual = fs::read_to_string(&system).map_err(|e| format!("{system}: {e}"))?;
    fs::write(authority, format!("{usual}\n{}", ca.pem()))?;

    let key = rcgen::KeyPair::generate()?;
    let mut leaf = rcgen::CertificateParams::new(vec![host.to_owned()])?;
    leaf.use_authority_key_identifier_extension = true;
    let leaf = leaf.signed_by(&key, &ca, &ca_key)?;
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    // Deprecated for lacking post-quantum key exchange, which a loopback server does not need.
    #[allow(deprecated)]
    let mut crypto = rustls::crypto::ring::default_provider();
    // Clients send a key for this group at once. Preferring another costs a round trip that providers do not.
    crypto.kx_groups = vec![rustls::crypto::ring::kx_group::X25519];
    Ok(ServerConfig::builder_with_provider(Arc::new(crypto))
        .with_safe_default_protocol_versions()?.with_no_client_auth().with_single_cert(vec![leaf.der().clone()], key)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_needs_an_upload_in_the_same_sample() {
        let profile = crate::profile::profile("soniox");
        let server = StandIn { profile, state: Mutex::default() };
        let wav = include_bytes!("../clips/short.wav");
        let send = |line, body| server.answer(line, body, Instant::now(), Instant::now()).status;
        let submit = || send("POST /v1/transcriptions HTTP/1.1", b"{}");
        assert_eq!(submit(), 400);
        assert_eq!(send("POST /v1/files HTTP/1.1", wav), 200);
        assert_eq!(submit(), 200);
        server.begin(0.5);
        assert_eq!(submit(), 400, "the previous sample's upload does not count");
    }

    #[test]
    fn flac_length_comes_from_its_header() {
        // Inside a multipart body: blocks of 4096 samples, frames of at least 16 bytes, 16 kHz, mono,
        // 16 bits, 24000 samples, which make 6 frames.
        let mut body = b"--x\r\nContent-Type: audio/flac\r\n\r\nfLaC\0\0\0\x22\x10\0\x10\0\0\0\x10\0\0\0".to_vec();
        body.extend([0x03, 0xe8, 0x00, 0xf0, 0x00, 0x00, 0x5d, 0xc0]);
        body.extend([0; 16]);
        body.extend(b"\x81\0\0\x02\0\0");
        assert_eq!(audio_seconds(&body), None, "headers without sound");
        body.extend([0xff, 0xf8]);
        assert_eq!(audio_seconds(&body), None, "hardly any sound");
        body.extend([0; 94]);
        assert_eq!(audio_seconds(&body), Some(1.5));
        assert_eq!(audio_seconds(b"neither format"), None);
    }
}
