//! One synthetic transaction per private pipe command. No system clipboard.
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::io::{self, IsTerminal, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, Mutex};
use voiceportald::{
    Token,
    clipboard::{Backend, Failed, PasteMethod, Service},
    phones::Registry,
    tls::Endpoint,
};

#[derive(Default)]
struct Counts {
    copies: usize,
    pastes: usize,
    method: u8,
    bytes: usize,
}
struct Fake {
    counts: Arc<Mutex<Counts>>,
    registry: Registry,
    fail_paste: bool,
}

fn line() -> Option<String> {
    let mut line = String::new();
    if io::stdin().read_line(&mut line).ok()? == 0 {
        return None;
    }
    Some(line.strip_suffix('\n')?.to_owned())
}
impl Backend for Fake {
    fn copy(&mut self, text: &str) -> Result<(), Failed> {
        self.counts.lock().unwrap().copies += 1;
        self.fail_paste = text == "fail-paste";
        if text == "pause-copy" {
            writeln!(io::stdout(), "copied")
                .and_then(|_| io::stdout().flush())
                .map_err(|_| Failed)?;
            if line().as_deref() != Some("resume") {
                return Err(Failed);
            }
            self.registry.reload().map_err(|_| Failed)?;
        }
        if text == "fail-copy" {
            Err(Failed)
        } else {
            Ok(())
        }
    }
    fn paste(&mut self, method: PasteMethod, text: Option<&str>) -> Result<(), Failed> {
        let mut counts = self.counts.lock().unwrap();
        counts.pastes += 1;
        counts.method = method as u8;
        counts.bytes += text.map_or(0, str::len);
        if self.fail_paste { Err(Failed) } else { Ok(()) }
    }
}

fn run() -> Option<()> {
    let [cert, key, path] = &std::env::args_os().skip(1).collect::<Vec<_>>()[..] else {
        return None;
    };
    if io::stdin().is_terminal() || io::stdout().is_terminal() {
        return None;
    }
    let shared = Token::new(line()?.as_bytes())?;
    let registry = Registry::open(path).ok()?;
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
    let counts = Arc::new(Mutex::new(Counts::default()));
    let clipboard = Service::new(
        PasteMethod::CtrlShiftV,
        Fake {
            counts: Arc::clone(&counts),
            registry: registry.clone(),
            fail_paste: false,
        },
    )?;
    writeln!(io::stdout(), "ready {}", listener.local_addr().ok()?.port()).ok()?;
    io::stdout().flush().ok()?;
    while let Some(cmd) = line() {
        let (socket, _) = listener.accept().ok()?;
        match cmd.as_str() {
            "run" => endpoint
                .serve_control_with_clipboard(socket, &registry, &shared, None, None, &clipboard),
            "disabled" => endpoint.serve_control(socket, &registry, &shared, None),
            _ => return None,
        }
        .ok()?;
        let c = std::mem::take(&mut *counts.lock().unwrap());
        writeln!(
            io::stdout(),
            "counts {} {} {} {}",
            c.copies,
            c.pastes,
            c.method,
            c.bytes
        )
        .ok()?;
        io::stdout().flush().ok()?;
    }
    Some(())
}
fn main() {
    if run().is_none() {
        eprintln!("fixture initialization failed");
        std::process::exit(1);
    }
}
