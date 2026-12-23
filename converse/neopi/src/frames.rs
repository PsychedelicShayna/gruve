//! Reads NeoPi's output: one JSON object per line. An object that is too large for one line
//! arrives as a run of `rpc_chunk` lines, which are put together here.

use std::pin::Pin;

use anyhow::{Context, bail, ensure};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

/// The largest object that NeoPi sends in chunks.
const MOST_BYTES: u64 = 64 * 1024 * 1024;

/// An object of which some chunks are still missing.
struct Unfinished {
    chunk_id: String,
    count: u64,
    byte_length: u64,
    next_index: u64,
    bytes: Vec<u8>,
}

impl Unfinished {
    fn begin(chunk: &Value) -> anyhow::Result<Self> {
        let chunk_id = chunk["chunkId"]
            .as_str()
            .context("a chunk without a name")?;
        let count = chunk["count"].as_u64().context("a chunk without a count")?;
        let byte_length = chunk["byteLength"]
            .as_u64()
            .context("a chunk without a length")?;
        ensure!(!chunk_id.is_empty(), "a chunk without a name");
        ensure!(count > 1, "an object of {count} chunks");
        ensure!(
            byte_length <= MOST_BYTES,
            "an object of {byte_length} bytes is too large"
        );

        Ok(Self {
            chunk_id: chunk_id.to_owned(),
            count,
            byte_length,
            next_index: 0,
            bytes: vec![],
        })
    }

    fn add(&mut self, chunk: &Value) -> anyhow::Result<()> {
        let is_next = chunk["chunkId"] == self.chunk_id
            && chunk["index"] == self.next_index
            && chunk["count"] == self.count
            && chunk["byteLength"] == self.byte_length;
        ensure!(is_next, "a chunk is missing or belongs to another object");

        let data = chunk["data"].as_str().context("a chunk without data")?;
        self.bytes.extend(BASE64_STANDARD.decode(data)?);
        self.next_index += 1;
        ensure!(
            self.bytes.len() as u64 <= self.byte_length,
            "the chunks are too long"
        );
        Ok(())
    }

    fn is_complete(&self) -> bool {
        self.next_index == self.count
    }

    fn finish(self) -> anyhow::Result<Value> {
        ensure!(
            self.bytes.len() as u64 == self.byte_length,
            "the chunks are too short"
        );
        Ok(serde_json::from_slice(&self.bytes)?)
    }
}

pub struct Frames {
    output: Pin<Box<dyn AsyncBufRead + Send>>,
    /// The part of the current line that has arrived.
    line: Vec<u8>,
    unfinished: Option<Unfinished>,
}

impl Frames {
    pub fn new(output: impl AsyncBufRead + Send + 'static) -> Self {
        Self {
            output: Box::pin(output),
            line: vec![],
            unfinished: None,
        }
    }

    /// The next whole object. Fails once the output ends or makes no sense any more.
    ///
    /// Dropped halfway by `select!`, this loses nothing: `self` keeps an unfinished line and an
    /// unfinished object.
    pub async fn next(&mut self) -> anyhow::Result<Value> {
        loop {
            self.output.read_until(b'\n', &mut self.line).await?;
            let line = std::mem::take(&mut self.line);
            ensure!(!line.is_empty(), "the output ended");

            // Anything that is not a JSON object is stray output of some library.
            let Some(frame) = serde_json::from_slice(&line).ok().filter(Value::is_object) else {
                continue;
            };

            if let Some(frame) = self.put_together(frame)? {
                return Ok(frame);
            }
        }
    }

    fn put_together(&mut self, frame: Value) -> anyhow::Result<Option<Value>> {
        if frame["type"] != "rpc_chunk" {
            if self.unfinished.is_some() {
                bail!("an object ended before its last chunk");
            }
            return Ok(Some(frame));
        }

        let mut unfinished = match self.unfinished.take() {
            Some(unfinished) => unfinished,
            None => Unfinished::begin(&frame)?,
        };
        unfinished.add(&frame)?;

        if unfinished.is_complete() {
            return unfinished.finish().map(Some);
        }
        self.unfinished = Some(unfinished);
        Ok(None)
    }
}
