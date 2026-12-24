//! A proxy that lets a program reach the public Internet and nothing else.
//!
//! A program that reads web pages can be sent to this PC or to a router by any page, with a link, a
//! redirect or a name that leads there. It cannot be if all of its connections go through here:
//! the gate finds out the address itself and connects to exactly that one.

mod public;
mod request;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::Context;
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream, lookup_host};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use public::{is_at_home, is_public};
use request::{Request, read_request};

pub use request::Target;

/// Programs send far less.
const LONGEST_HEAD: usize = 64 * 1024;
/// A program that opens a connection says at once what it wants.
const TO_ASK: Duration = Duration::from_secs(10);
const TO_CONNECT: Duration = Duration::from_secs(10);

const END_OF_HEAD: &[u8] = b"\r\n\r\n";

/// Open until it is dropped. That also ends every connection that goes through it.
pub struct Gate {
    address: SocketAddr,
    serving: JoinHandle<()>,
}

impl Gate {
    /// `admitted` can also be reached, although it is not public. It is for a model that runs on
    /// this PC or at home, and has to be written just as the program writes it.
    pub async fn open(admitted: Option<Target>) -> anyhow::Result<Gate> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let listener = listener.context("opening the gate for web pages")?;
        let address = listener.local_addr()?;
        let serving = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    // An error here is about one connection that is gone already, or about too many
                    // open files, which ends when others are done.
                    accepted = listener.accept() => match accepted {
                        Ok((program, _)) => {
                            connections.spawn(serve(program, admitted.clone()));
                        }
                        Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                    },
                    Some(_) = connections.join_next() => {}
                }
            }
        });
        Ok(Gate { address, serving })
    }

    /// Where the program finds its proxy.
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// Reads up to the empty line. Returns what came before it and what came behind it.
async fn read_head(program: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut read = Vec::new();
    while read.len() < LONGEST_HEAD {
        if program.read_buf(&mut read).await.ok()? == 0 {
            return None;
        }
        let end = read
            .windows(END_OF_HEAD.len())
            .position(|it| it == END_OF_HEAD);
        if let Some(end) = end {
            let rest = read.split_off(end + END_OF_HEAD.len());
            read.truncate(end);
            return Some((String::from_utf8(read).ok()?, rest));
        }
    }
    None
}

async fn connect(target: &Target, is_admitted: bool) -> Result<TcpStream, String> {
    let host = &target.host;
    let found = lookup_host((host.as_str(), target.port)).await;
    let found = found.map_err(|why| format!("{host} was not found: {why}"))?;
    let allowed = found.filter(|it| is_admitted || is_public(it.ip()));

    let mut why = format!("{host} is not on the public Internet");
    for address in allowed {
        let connected = timeout(TO_CONNECT, TcpStream::connect(address)).await;
        let connected = connected.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
        match connected {
            Ok(server) => {
                let own = server.local_addr();
                let is_outside = own.is_ok_and(|own| !is_at_home(own.ip(), address.ip()));
                if is_admitted || is_outside {
                    return Ok(server);
                }
            }
            Err(error) => why = format!("{host} does not answer: {error}"),
        }
    }
    Err(why)
}

async fn refuse(program: &mut TcpStream, status: &str, why: &str) -> io::Result<()> {
    let length = why.len();
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{why}"
    );
    program.write_all(answer.as_bytes()).await?;
    program.shutdown().await
}

async fn serve(mut program: TcpStream, admitted: Option<Target>) -> io::Result<()> {
    let head = timeout(TO_ASK, read_head(&mut program)).await;
    let Some((head, rest)) = head.ok().flatten() else {
        return Ok(());
    };
    let Some(request) = read_request(&head) else {
        return refuse(&mut program, "400 Bad Request", "This makes no sense.").await;
    };

    let target = request.target();
    let is_admitted = admitted.as_ref() == Some(target);
    let mut server = match connect(target, is_admitted).await {
        Ok(server) => server,
        Err(why) => return refuse(&mut program, "403 Forbidden", &why).await,
    };
    match &request {
        Request::Tunnel(_) => program.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?,
        Request::Plain { head, .. } => server.write_all(head.as_bytes()).await?,
    }
    server.write_all(&rest).await?;
    copy_bidirectional(&mut program, &mut server).await?;
    Ok(())
}
