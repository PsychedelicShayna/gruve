//! A proxy that lets a program reach the public Internet and nothing else.
//!
//! A program that reads web pages can be sent to this PC or to a router by any page, with a link, a
//! redirect or a name that leads there. It cannot be if all of its connections go through here:
//! the gate finds out the address itself and connects to exactly that one. So that nothing goes
//! around it, the program gets a network of its own with no other way out.

mod apart;
mod public;
mod relay;
mod request;

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::Command;
use std::time::Duration;

use anyhow::Context;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream, UdpSocket, lookup_host};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use apart::{DOOR, Handover};
use public::{is_at_home, is_public};
use relay::{read_head, relay};
use request::{Request, encode, read_request};

pub use request::Target;

/// A program that opens a connection says at once what it wants.
const TO_ASK: Duration = Duration::from_secs(10);
/// One address of a server. The other ones may still answer.
const TO_CONNECT: Duration = Duration::from_secs(10);
/// All of them, and finding out which there are.
const TO_FIND: Duration = Duration::from_secs(30);

/// Many programs show their person only the status, so it tells the two apart.
const CLOSED: &str = "403 Forbidden";
const UNREACHABLE: &str = "502 Bad Gateway";

/// Open until it is dropped. That also ends every connection that goes through it.
pub struct Gate {
    address: SocketAddr,
    serving: JoinHandle<()>,
}

impl Gate {
    /// `admitted` can also be reached, although it is not public. It is for a model that runs on
    /// this PC or at home, and has to be written just as the program writes it. A name means every
    /// address that it has.
    pub async fn open(admitted: Option<Target>) -> anyhow::Result<Gate> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let listener = listener.context("opening the gate for web pages")?;
        let address = listener.local_addr()?;
        let serving = tokio::spawn(serve_all(listener, admitted));
        Ok(Gate { address, serving })
    }

    /// Puts a program into a network of its own, in which there is nothing but this gate. That also
    /// holds for every program that it starts. The command must be started once, and fails to start
    /// where the system allows no such network. After that, the door has to be opened.
    pub fn enclose(command: &mut Command, admitted: Option<Target>) -> anyhow::Result<Door> {
        let listener = apart::put_apart(command).context("making a network of its own")?;
        let proxy = format!("http://{DOOR}");
        // Some programs only read them in capitals, and others only in small letters.
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            command.env(name, &proxy);
            command.env(name.to_lowercase(), &proxy);
        }
        // An empty one could be filled again from a file of the person's.
        for name in ["NO_PROXY", "no_proxy"] {
            command.env(name, "nobody.invalid");
        }
        Ok(Door { listener, admitted })
    }

    /// Where the program finds it.
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

/// The way out of a network that begins with its program.
pub struct Door {
    listener: Handover,
    admitted: Option<Target>,
}

impl Door {
    /// Where the program will find it.
    pub fn address(&self) -> SocketAddr {
        DOOR
    }

    /// To be called once the program has started. What it asks for before that waits. If it did not
    /// start, this can still succeed, but nobody will come through.
    pub async fn open(self) -> anyhow::Result<Gate> {
        let listener = self.listener.receive().await;
        let listener = listener.context("opening the only way out of a network")?;
        Ok(Gate {
            address: DOOR,
            serving: tokio::spawn(serve_all(listener, self.admitted)),
        })
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// The address from which this PC would reach that one. Nothing is sent for this.
async fn find_own(address: IpAddr) -> io::Result<IpAddr> {
    let any: IpAddr = match address {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = UdpSocket::bind((any, 0)).await?;
    // Any port will do.
    socket.connect((address, 9)).await?;
    Ok(socket.local_addr()?.ip())
}

/// Whether the address is on the public Internet. If this PC has no way there at all, nobody can tell.
async fn is_outside(address: IpAddr) -> io::Result<bool> {
    Ok(is_public(address) && !is_at_home(find_own(address).await?, address))
}

/// Otherwise returns the status and the reason for the program.
async fn connect(target: &Target, is_admitted: bool) -> Result<TcpStream, (&'static str, String)> {
    let host = &target.host;
    let found = lookup_host((host.as_str(), target.port)).await;
    let found = found.map_err(|why| (UNREACHABLE, format!("{host} was not found: {why}")))?;

    let mut why = (CLOSED, format!("{host} is not on the public Internet"));
    for address in found {
        if !is_admitted {
            match is_outside(address.ip()).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    why = (UNREACHABLE, format!("There is no way to {host}: {error}"));
                    continue;
                }
            }
        }
        match timeout(TO_CONNECT, TcpStream::connect(address)).await {
            Ok(Ok(server)) => return Ok(server),
            Ok(Err(error)) => why = (UNREACHABLE, format!("{host} does not answer: {error}")),
            Err(_) => why = (UNREACHABLE, format!("{host} does not answer")),
        }
    }
    Err(why)
}

async fn serve_all(listener: TcpListener, admitted: Option<Target>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            // An error here is about one connection that is gone already, or about too many open
            // files, which ends when others are done.
            accepted = listener.accept() => match accepted {
                Ok((program, _)) => {
                    connections.spawn(serve(program, admitted.clone()));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
            Some(_) = connections.join_next() => {}
        }
    }
}

async fn refuse(
    program: &mut (impl AsyncWriteExt + Unpin),
    status: &str,
    why: &str,
) -> io::Result<()> {
    let length = why.len();
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{why}"
    );
    program.write_all(answer.as_bytes()).await?;
    program.shutdown().await
}

async fn serve(mut program: TcpStream, admitted: Option<Target>) -> io::Result<()> {
    let head = timeout(TO_ASK, read_head(&mut program, Vec::new())).await;
    let Some((head, rest)) = head.ok().flatten() else {
        return Ok(());
    };
    let Some(request) = read_request(&head) else {
        return refuse(&mut program, "400 Bad Request", "This makes no sense.").await;
    };

    let target = request.target();
    let is_admitted = admitted.as_ref() == Some(target);
    let connected = timeout(TO_FIND, connect(target, is_admitted)).await;
    let connected =
        connected.unwrap_or_else(|_| Err((UNREACHABLE, format!("{} takes too long", target.host))));
    let mut server = match connected {
        Ok(server) => server,
        Err((status, why)) => return refuse(&mut program, status, &why).await,
    };
    match &request {
        Request::Tunnel(_) => program.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?,
        Request::Plain { head, .. } => server.write_all(&encode(head)).await?,
    }
    server.write_all(&rest).await?;
    let is_tunnel = matches!(request, Request::Tunnel(_));
    relay(&mut program, &mut server, is_tunnel).await
}
