//! The socket through which another program opens and closes the microphone, reads what it hears,
//! and has recordings recognised.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    ops::Range,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{
    CurrentRecording, Input, is_gone, recogniser::Piece, recording::Stretch,
    speech_detector::find_speech,
};

/// A reader that takes nothing for this long is given up, and with it the recording it holds. A
/// piece that was sent in part gets this long twice.
const LONGEST_READER_PAUSE: Duration = Duration::from_secs(3);

/// A recording that was announced and does not go on for this long is given up.
const LONGEST_SENDER_PAUSE: Duration = Duration::from_secs(3);

/// How long somebody who left can go unnoticed.
const PRESENCE_CHECK: Duration = Duration::from_millis(100);

/// An hour, 115 MB.
const LONGEST_RECORDING: u64 = 60 * 60 * 16_000;

/// 21 s, as long as live speech can get: 20 s, the 0.1 s before it and the 0.75 s after it. Whatever
/// is longer is cut where nobody speaks, or after 20 s if somebody speaks without a pause.
const LONGEST_PIECE: usize = 21 * 16_000;

/// One line from the other program.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    Microphone(Switch),
    /// Answered with the samples themselves, after which the connection closes.
    Samples {
        from: u64,
        /// Without it, they go on until the microphone closes or the reader does.
        to: Option<u64>,
    },
    /// So many samples follow this line.
    Recognise {
        samples: u64,
    },
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    Open,
    Close,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Done,
    /// Signed 16-bit little-endian samples follow this line.
    SamplesFrom(u64),
    Text(String),
    Error(String),
}

/// `detector` is the folder with the speech detector's model.
pub fn serve(
    socket: &Path,
    inputs: Sender<Input>,
    recording: CurrentRecording,
    detector: PathBuf,
) -> Result<()> {
    if UnixStream::connect(socket).is_ok() {
        bail!("another listener already answers at {}", socket.display());
    }
    // What is left is the socket of a listener that is gone.
    let is_socket = fs::symlink_metadata(socket)
        .is_ok_and(|found| std::os::unix::fs::FileTypeExt::is_socket(&found.file_type()));
    if is_socket {
        fs::remove_file(socket)?;
    }
    let listener = UnixListener::bind(socket)
        .with_context(|| format!("opening the control socket {}", socket.display()))?;
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
    thread::Builder::new()
        .name("accept-control".into())
        .spawn(move || {
            for connection in listener.incoming().flatten() {
                let (inputs, recording) = (inputs.clone(), recording.clone());
                let detector = detector.clone();
                let _ = thread::Builder::new()
                    .name("control".into())
                    // An error here means that the other side has gone.
                    .spawn(move || answer(connection, &inputs, &recording, &detector));
            }
        })?;
    Ok(())
}

fn answer(
    mut connection: UnixStream,
    inputs: &Sender<Input>,
    recording: &CurrentRecording,
    detector: &Path,
) -> Result<()> {
    connection.set_write_timeout(Some(LONGEST_READER_PAUSE))?;
    let mut requests = BufReader::new(connection.try_clone()?);
    let mut line = String::new();
    while requests.read_line(&mut line)? > 0 {
        let answered = match serde_json::from_str(&line) {
            Ok(Request::Microphone(switch)) => turn(switch, inputs).map(|()| Answer::Done),
            Ok(Request::Samples { from, to }) => match find_samples(from, to, recording) {
                Ok(samples) => return send_samples(connection, from, samples),
                Err(err) => Err(err),
            },
            // What follows could not be told from the next request, so the connection closes.
            Ok(Request::Recognise { samples }) if samples > LONGEST_RECORDING => {
                let why = format!("more than {LONGEST_RECORDING} samples");
                return write_line(&mut connection, &Answer::Error(why));
            }
            Ok(Request::Recognise { samples }) => {
                connection.set_read_timeout(Some(LONGEST_SENDER_PAUSE))?;
                let pcm = match read_samples(&mut requests, samples) {
                    Ok(pcm) => pcm,
                    // Nobody knows where the next request would begin.
                    Err(err) => {
                        return write_line(&mut connection, &Answer::Error(format!("{err:#}")));
                    }
                };
                connection.set_read_timeout(None)?;
                recognise(&pcm, inputs, detector, &connection).map(Answer::Text)
            }
            Err(err) => Err(err.into()),
        };
        let answered = answered.unwrap_or_else(|err| Answer::Error(format!("{err:#}")));
        write_line(&mut connection, &answered)?;
        line.clear();
    }
    Ok(())
}

/// Returns once the microphone is open, or closed and everything it heard is on its way.
fn turn(switch: Switch, inputs: &Sender<Input>) -> Result<()> {
    let (done, answer) = mpsc::channel();
    inputs.send(Input::Turn(switch, done))?;
    answer.recv()?
}

fn find_samples(from: u64, to: Option<u64>, recording: &CurrentRecording) -> Result<Stretch> {
    let current = recording.lock().unwrap_or_else(|e| e.into_inner());
    current
        .as_ref()
        .context("the microphone is closed")?
        .stretch(from, to)
}

fn send_samples(mut connection: UnixStream, from: u64, samples: Stretch) -> Result<()> {
    write_line(&mut connection, &Answer::SamplesFrom(from))?;
    for pcm in samples {
        if is_gone(&connection) {
            break;
        }
        let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        connection.write_all(&bytes)?;
    }
    Ok(())
}

fn read_samples(requests: &mut impl Read, count: u64) -> Result<Vec<i16>> {
    let mut bytes = Vec::new();
    let read = requests
        .take(2 * count)
        .read_to_end(&mut bytes)
        .context("the recording stopped arriving")?;
    if read as u64 != 2 * count {
        bail!("the recording ended early");
    }
    let samples = bytes.as_chunks().0.iter();
    Ok(samples.map(|bytes| i16::from_le_bytes(*bytes)).collect())
}

/// One piece after the other, so that live speech has to wait for one at most. If one fails, there is
/// no text. One without words, like a cough, adds nothing.
fn recognise(
    pcm: &[i16],
    inputs: &Sender<Input>,
    detector: &Path,
    asker: &UnixStream,
) -> Result<String> {
    let everything = 0..pcm.len();
    let pieces = if pcm.len() > LONGEST_PIECE {
        join_neighbours(find_speech(detector, pcm)?)
    } else {
        vec![everything]
    };
    let mut texts = Vec::new();
    for piece in pieces {
        let pcm = pcm[piece].to_vec();
        let (answer, answered) = mpsc::channel();
        let wanting = Arc::new(());
        let wanted = Arc::downgrade(&wanting);
        inputs.send(Input::Recognise(Piece {
            pcm,
            answer,
            wanted,
        }))?;
        let text = loop {
            match answered.recv_timeout(PRESENCE_CHECK) {
                Err(RecvTimeoutError::Timeout) if is_gone(asker) => bail!("nobody waits for it"),
                Err(RecvTimeoutError::Timeout) => {}
                answer => break answer.context("the listener has stopped")??,
            }
        };
        texts.extend(Some(text).filter(|text| !text.is_empty()));
    }
    Ok(texts.join(" "))
}

/// The more of a sentence the recogniser hears at once, the better it does.
fn join_neighbours(stretches: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut pieces: Vec<Range<usize>> = Vec::new();
    for stretch in stretches {
        match pieces.last_mut() {
            Some(piece) if stretch.end - piece.start <= LONGEST_PIECE => piece.end = stretch.end,
            _ => pieces.push(stretch),
        }
    }
    pieces
}

fn write_line(connection: &mut UnixStream, answer: &Answer) -> Result<()> {
    let mut line = serde_json::to_vec(answer)?;
    line.push(b'\n');
    Ok(connection.write_all(&line)?)
}
