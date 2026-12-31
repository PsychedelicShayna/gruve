//! The other end of the socket, for the command line.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use gruve_events::{Event, Line, Subscribe};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::net::sockopt::socket_peercred;
use rustix::process::{PidfdFlags, pidfd_open};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::status::Status;

/// What a waiting reader gets.
pub enum Next {
    Line(String),
    /// Nothing happened for that long.
    Quiet,
    Ended,
}

pub struct Client {
    input: BufReader<UnixStream>,
    /// The beginning of a line that has not arrived completely.
    unfinished: Vec<u8>,
}

impl Client {
    pub fn connect(socket: &Path) -> anyhow::Result<Client> {
        match UnixStream::connect(socket) {
            Ok(stream) => Ok(Client {
                input: BufReader::new(stream),
                unfinished: Vec::new(),
            }),
            Err(why)
                if matches!(
                    why.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused
                ) =>
            {
                bail!("Conversations are off.")
            }
            Err(why) => Err(why).with_context(|| format!("connecting to {}", socket.display())),
        }
    }

    fn write(&mut self, request: &impl Serialize) -> anyhow::Result<()> {
        let line = serde_json::to_string(request)?;
        writeln!(self.input.get_mut(), "{line}")
            .map_err(|_| anyhow!("The service ended before it answered."))
    }

    /// The next line. Without a limit it waits for as long as it takes.
    pub fn read(&mut self, limit: Option<Duration>) -> anyhow::Result<Next> {
        self.input.get_ref().set_read_timeout(limit)?;
        match self.input.read_until(b'\n', &mut self.unfinished) {
            Ok(_) if self.unfinished.last() != Some(&b'\n') => Ok(Next::Ended),
            Ok(_) => {
                let line = String::from_utf8(std::mem::take(&mut self.unfinished))?;
                Ok(Next::Line(line.trim_end().to_owned()))
            }
            Err(why) if matches!(why.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                Ok(Next::Quiet)
            }
            Err(why) if why.kind() == ErrorKind::ConnectionReset => Ok(Next::Ended),
            Err(why) => Err(why.into()),
        }
    }

    fn ask<T: DeserializeOwned>(
        &mut self,
        request: &impl Serialize,
        wanted: &str,
    ) -> anyhow::Result<T> {
        self.write(request)?;
        let Next::Line(line) = self.read(None)? else {
            bail!("The service ended before it answered.")
        };
        let mut answer: Value = serde_json::from_str(&line)?;
        if let Some(refusal) = answer["error"].as_str() {
            bail!("The service refused: {refusal}");
        }
        Ok(serde_json::from_value(answer[wanted].take())?)
    }

    /// Hands over an event and returns its number.
    pub fn tell(&mut self, event: Event) -> anyhow::Result<u64> {
        self.ask(&json!({"event": event}), "seq")
    }

    pub fn ask_status(&mut self) -> anyhow::Result<Status> {
        self.ask(&json!({"status": true}), "status")
    }

    pub fn list_conversations(&mut self) -> anyhow::Result<Vec<crate::Listed>> {
        self.ask(&json!({"conversations": true}), "conversations")
    }

    /// Opens, begins or renames a conversation. `change` is as the socket takes it.
    pub fn change_conversation(&mut self, change: Value) -> anyhow::Result<Value> {
        self.ask(&json!({"conversation": change}), "result")
    }

    pub fn live(&mut self, command: crate::LiveCommand) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.ask::<bool>(&json!({"live":command}), "accepted")?,
            "Request declined"
        );
        Ok(())
    }

    /// Ends the service, and returns once its process is gone. Another one can start then.
    pub fn end(&mut self) -> anyhow::Result<()> {
        let service = socket_peercred(self.input.get_ref())?.pid;
        let service = pidfd_open(service, PidfdFlags::empty())?;
        self.write(&json!({"end": true}))?;
        while poll(&mut [PollFd::new(&service, PollFlags::IN)], None)? == 0 {}
        Ok(())
    }

    /// From here on, [`Client::read`] returns what happens.
    pub fn subscribe(&mut self, after: Option<u64>) -> anyhow::Result<()> {
        self.write(&Subscribe {
            subscribe: true,
            after,
        })
    }

    /// Like subscribe, with the current Live preview and no earlier events.
    pub fn preview(&mut self) -> anyhow::Result<()> {
        self.write(&json!({"live_preview":"overlay"}))
    }
}

pub fn read_line(line: &str) -> anyhow::Result<Line> {
    serde_json::from_str(line).with_context(|| format!("not a line of the conversation: {line}"))
}
