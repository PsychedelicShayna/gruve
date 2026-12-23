//! Disposable loopback fixture with no desktop adapter. Use synthetic data only.
use rustix::event::{PollFd, PollFlags, poll};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::io::{self, BufRead, IsTerminal, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::Arc;
use std::thread;
use voiceportald::{
    Token,
    input::{Event, Holds, Service, Sink, SinkError},
    phones::Registry,
    tls::Endpoint,
};

struct Fake;
impl Sink for Fake {
    fn dispatch(&mut self, _: Event<'_>) -> Result<(), SinkError> {
        Ok(())
    }
    fn allows_action(&self, name: &str) -> bool {
        name == "fixture"
    }
    fn release(&mut self, holds: &Holds) -> Result<(), SinkError> {
        // Counts only. Never expose typed text, names, keys or coordinates.
        let mut out = io::stdout().lock();
        writeln!(
            out,
            "released {} {}",
            holds.keys().count(),
            holds.buttons().count()
        )
        .and_then(|_| out.flush())
        .map_err(|_| SinkError::Failed)
    }
}

fn run() -> Option<()> {
    let [cert, key, path] = &std::env::args_os().skip(1).collect::<Vec<_>>()[..] else {
        return None;
    };
    if io::stdin().is_terminal() || io::stdout().is_terminal() {
        return None;
    }
    let mut lines = io::stdin().lock().lines();
    let line = lines.next()?.ok()?;
    let input = Token::new(line.as_bytes())?;
    let registry = Registry::open(path).ok()?;
    let _watch = registry.watch().ok()?;
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let endpoint = Endpoint::new(
        provider,
        vec![CertificateDer::from_pem_file(cert).ok()?],
        PrivateKeyDer::from_pem_file(key).ok()?,
    )
    .ok()?;
    let listener = loop {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        if !(47225..=47230).contains(&listener.local_addr().ok()?.port()) {
            break listener;
        }
    };
    let port = listener.local_addr().ok()?.port();
    let service = Arc::new(Service::new(
        registry,
        input,
        |peer| peer.ip() == Ipv4Addr::LOCALHOST,
        || Ok(Box::new(Fake)),
    ));
    listener.set_nonblocking(true).ok()?;
    writeln!(io::stdout(), "ready {port}").ok()?;
    io::stdout().flush().ok()?;
    let mut workers = Vec::<thread::JoinHandle<()>>::new();
    let stdin = io::stdin();
    let mut fds = [
        PollFd::new(&stdin, PollFlags::IN),
        PollFd::new(&listener, PollFlags::IN),
    ];
    let success = loop {
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => break false,
            Ok(_) if !fds[0].revents().is_empty() => break true,
            Ok(_) => {}
        }
        let socket = match listener.accept() {
            Ok((socket, _)) => socket,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(_) => break false,
        };
        workers.retain(|w| !w.is_finished());
        if workers.len() >= 8 {
            continue;
        }
        let server = Arc::clone(&service);
        let endpoint = endpoint.clone();
        workers.push(thread::spawn(move || {
            let _ = endpoint.serve_input(socket, &server);
        }));
    };
    service.stop();
    for worker in workers {
        worker.join().ok()?;
    }
    success.then_some(())
}
fn main() {
    if run().is_none() {
        eprintln!("fixture initialization failed");
        std::process::exit(1);
    }
}
