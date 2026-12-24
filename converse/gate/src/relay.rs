//! Passes everything on between a program and its server, until nobody needs it any more.

use std::io;
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::net::tcp::{ReadHalf, WriteHalf};
use tokio::time::{Instant, sleep};

use crate::refuse;
use crate::request::{encode, read_answer};

/// The head of a request or an answer. Programs and servers send far less.
const LONGEST_HEAD: usize = 64 * 1024;

/// A model can think for minutes before it says something.
const QUIET: Duration = Duration::from_secs(15 * 60);
/// The same once one side has hung up. What is on its way may still arrive. Without it, a server that never hangs up would
/// keep its connection when the program is long gone.
const QUIET_AT_THE_END: Duration = Duration::from_secs(30);

/// Where the empty line is that ends a head: the place before it and the one behind it.
fn find_end(read: &[u8]) -> Option<(usize, usize)> {
    let mut breaks = (0..read.len()).filter(|it| read[*it] == b'\n');
    breaks.find_map(|at| match &read[at + 1..] {
        [b'\n', ..] => Some((at, at + 2)),
        [b'\r', b'\n', ..] => Some((at, at + 3)),
        _ => None,
    })
}

/// Reads up to the empty line. `read` is what has arrived already. Returns what came before the line
/// and what came behind it.
pub async fn read_head(
    from: &mut (impl AsyncReadExt + Unpin),
    mut read: Vec<u8>,
) -> Option<(String, Vec<u8>)> {
    loop {
        if let Some((end, begin)) = find_end(&read) {
            let rest = read.split_off(begin);
            read.truncate(end);
            // Every byte is one letter here, whatever it means, so nothing gets lost.
            return Some((read.into_iter().map(char::from).collect(), rest));
        }
        if read.len() >= LONGEST_HEAD || from.read_buf(&mut read).await.ok()? == 0 {
            return None;
        }
    }
}

/// When something last went through, and how long nothing may.
struct Watch(Mutex<(Instant, Duration)>);

impl Watch {
    fn note(&self) {
        self.0.lock().expect("nobody panics with it").0 = Instant::now();
    }

    fn note_end(&self) {
        *self.0.lock().expect("nobody panics with it") = (Instant::now(), QUIET_AT_THE_END);
    }

    async fn wait(&self) {
        loop {
            let (last, quiet) = *self.0.lock().expect("nobody panics with it");
            let left = quiet.saturating_sub(last.elapsed());
            if left.is_zero() {
                return;
            }
            // The limit can become shorter meanwhile.
            sleep(left.min(QUIET_AT_THE_END)).await;
        }
    }
}

async fn copy(from: &mut ReadHalf<'_>, to: &mut WriteHalf<'_>, watch: &Watch) -> io::Result<()> {
    let mut piece = vec![0; 16 * 1024];
    loop {
        let length = from.read(&mut piece).await?;
        if length == 0 {
            watch.note_end();
            return to.shutdown().await;
        }
        to.write_all(&piece[..length]).await?;
        watch.note();
    }
}

/// A server can keep the connection open although it was asked not to. The program would then send
/// its next request here as well, also one for somebody else.
async fn answer_once(
    from: &mut ReadHalf<'_>,
    to: &mut WriteHalf<'_>,
    watch: &Watch,
) -> io::Result<()> {
    let mut early = Vec::new();
    loop {
        let head = read_head(from, early).await;
        let answer = head.and_then(|(head, rest)| Some((read_answer(&head)?, rest)));
        let Some(((head, is_last), rest)) = answer else {
            return refuse(to, "502 Bad Gateway", "The server's answer makes no sense.").await;
        };
        to.write_all(&encode(&head)).await?;
        watch.note();
        if is_last {
            return to.write_all(&rest).await;
        }
        early = rest;
    }
}

/// `is_tunnel` if nobody can or should look at what goes through.
pub async fn relay(
    program: &mut TcpStream,
    server: &mut TcpStream,
    is_tunnel: bool,
) -> io::Result<()> {
    let (mut from_program, mut to_program) = program.split();
    let (mut from_server, mut to_server) = server.split();
    let watch = Watch(Mutex::new((Instant::now(), QUIET)));

    let answer = async {
        if !is_tunnel {
            answer_once(&mut from_server, &mut to_program, &watch).await?;
        }
        copy(&mut from_server, &mut to_program, &watch).await
    };
    let ask = copy(&mut from_program, &mut to_server, &watch);
    tokio::select! {
        both = async { tokio::try_join!(ask, answer) } => both.map(|_| ()),
        () = watch.wait() => Ok(()),
    }
}
