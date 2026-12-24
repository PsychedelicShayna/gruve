//! The socket through which another program opens and closes the microphone, and reads what it
//! hears.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{CurrentRecording, Input, is_gone, recording::Stretch};

/// A reader that takes nothing for this long is given up, and with it the recording it holds. A
/// piece that was sent in part gets this long twice.
const LONGEST_READER_PAUSE: Duration = Duration::from_secs(3);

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
    Error(String),
}

pub fn serve(socket: &Path, inputs: Sender<Input>, recording: CurrentRecording) -> Result<()> {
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
                let _ = thread::Builder::new()
                    .name("control".into())
                    // An error here means that the other side has gone.
                    .spawn(move || answer(connection, &inputs, &recording));
            }
        })?;
    Ok(())
}

fn answer(
    mut connection: UnixStream,
    inputs: &Sender<Input>,
    recording: &CurrentRecording,
) -> Result<()> {
    connection.set_write_timeout(Some(LONGEST_READER_PAUSE))?;
    let requests = BufReader::new(connection.try_clone()?);
    for line in requests.lines() {
        let answered = match serde_json::from_str(&line?) {
            Ok(Request::Microphone(switch)) => turn(switch, inputs).map(|()| Answer::Done),
            Ok(Request::Samples { from, to }) => match find_samples(from, to, recording) {
                Ok(samples) => return send_samples(connection, from, samples),
                Err(err) => Err(err),
            },
            Err(err) => Err(err.into()),
        };
        let answered = answered.unwrap_or_else(|err| Answer::Error(format!("{err:#}")));
        write_line(&mut connection, &answered)?;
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

fn write_line(connection: &mut UnixStream, answer: &Answer) -> Result<()> {
    let mut line = serde_json::to_vec(answer)?;
    line.push(b'\n');
    Ok(connection.write_all(&line)?)
}
