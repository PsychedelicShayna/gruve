//! Disposable loopback fixture. Emit a digest of each synthetic frame, never PCM.
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use sha2::{Digest, Sha256};
use std::io::{self, BufRead, IsTerminal, Write};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use voiceportald::{
    Token,
    audio::{
        MAX_PACKET, Sessions,
        output::{Delivery, PcmOutput, Receiver},
    },
    phones::Registry,
    tls::Endpoint,
};

fn sockets() -> io::Result<(TcpListener, UdpSocket)> {
    for _ in 0..20 {
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = tcp.local_addr()?;
        if (47225..=47230).contains(&addr.port()) {
            continue;
        }
        match UdpSocket::bind(addr) {
            Ok(udp) => return Ok((tcp, udp)),
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AddrInUse.into())
}

struct DigestOutput(String);
impl PcmOutput for DigestOutput {
    fn demanded(&self) -> io::Result<bool> {
        Ok(true)
    }
    fn queued_bytes(&self) -> io::Result<u64> {
        Ok(0)
    }
    fn write_frame(&mut self, pcm: &[u8]) -> io::Result<()> {
        self.0 = format!("{:x}", Sha256::digest(pcm));
        Ok(())
    }
}

fn sink(udp: UdpSocket, sessions: Arc<Sessions>) -> io::Result<()> {
    let mut rx = Receiver::new(&sessions, Duration::from_millis(150))?;
    let mut digest = DigestOutput(String::new());
    let mut buf = [0; MAX_PACKET + 1];
    let mut out = io::stdout().lock();
    loop {
        let (n, peer) = udp.recv_from(&mut buf)?;
        match rx.receive(peer, &mut buf[..n], Instant::now(), &mut digest)? {
            Delivery::Written { sequence, bytes } => {
                writeln!(out, "ok {sequence} {bytes} {}", digest.0)?
            }
            _ => writeln!(out, "rejected")?,
        }
        out.flush()?;
    }
}

fn run() -> Option<()> {
    let [cert, key, path] = &std::env::args_os().skip(1).collect::<Vec<_>>()[..] else {
        return None;
    };
    if io::stdin().is_terminal() || io::stdout().is_terminal() {
        return None;
    }
    let mut input = io::stdin().lock().lines();
    let line = input.next()?.ok()?;
    if line.len() > 64
        || !line.len().is_multiple_of(2)
        || !line.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    let bytes: Vec<u8> = (0..line.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&line[i..i + 2], 16).ok())
        .collect::<Option<_>>()?;
    let shared = Token::new(&bytes)?;
    let registry = if path == "-" {
        Registry::legacy()
    } else {
        Registry::open(path).ok()?
    };
    let _watch = if path == "-" {
        None
    } else {
        Some(registry.watch().ok()?)
    };
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let endpoint = Endpoint::new(
        provider,
        vec![CertificateDer::from_pem_file(cert).ok()?],
        PrivateKeyDer::from_pem_file(key).ok()?,
    )
    .ok()?;
    let (tcp, udp) = sockets().ok()?;
    let port = tcp.local_addr().ok()?.port();
    let sessions = Arc::new(Sessions::new(48000, 1).ok()?);
    let control = Arc::clone(&sessions);
    thread::spawn(move || {
        for socket in tcp.incoming().map_while(Result::ok) {
            let _ = endpoint.serve_control_with_audio(socket, &registry, &shared, None, &control);
        }
    });
    writeln!(io::stdout(), "ready {port}").ok()?;
    io::stdout().flush().ok()?;
    thread::spawn(move || {
        let _ = sink(udp, sessions);
    });
    let _ = input.next();
    Some(())
}

fn main() {
    if run().is_none() {
        eprintln!("fixture initialization failed");
        std::process::exit(1)
    }
}
