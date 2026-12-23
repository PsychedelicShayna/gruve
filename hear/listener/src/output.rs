use std::{
    fs::File,
    io::{BufWriter, Write},
    os::unix::net::UnixStream,
};

use anyhow::{Result, bail};

use crate::{
    paths,
    traits::{OutputSink as OutputSinkTrait, Segment},
};

#[derive(Debug, Clone, Copy)]
pub enum OutputFormat {
    Jsonl,
    Text,
}

impl OutputFormat {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "jsonl" => Ok(Self::Jsonl),
            "text" => Ok(Self::Text),
            other => bail!("unknown output format {other:?}; expected jsonl or text"),
        }
    }
}

pub fn open(
    spec: &str,
    format: OutputFormat,
    emit_nonspeech: bool,
) -> Result<Box<dyn OutputSinkTrait>> {
    if spec == "stdout" {
        return Ok(Box::new(WriterSink::stdout(format, emit_nonspeech)));
    }
    if let Some(path) = spec.strip_prefix("unix:") {
        let path = paths::expand_path(path);
        return Ok(Box::new(WriterSink::unix(&path, format, emit_nonspeech)?));
    }
    bail!("unknown --output {spec:?}; expected stdout or unix:/path.sock")
}

struct WriterSink {
    writer: Box<dyn Write>,
    format: OutputFormat,
    emit_nonspeech: bool,
}

impl WriterSink {
    fn stdout(format: OutputFormat, emit_nonspeech: bool) -> Self {
        Self {
            writer: Box::new(BufWriter::new(std::io::stdout())),
            format,
            emit_nonspeech,
        }
    }

    fn unix(path: &std::path::Path, format: OutputFormat, emit_nonspeech: bool) -> Result<Self> {
        let stream = UnixStream::connect(path)?;
        Ok(Self {
            writer: Box::new(BufWriter::new(stream)),
            format,
            emit_nonspeech,
        })
    }
}

impl OutputSinkTrait for WriterSink {
    fn emit(&mut self, segment: &Segment) -> Result<()> {
        if segment.label != crate::traits::Label::Speech && !self.emit_nonspeech {
            return Ok(());
        }
        match self.format {
            OutputFormat::Jsonl => {
                serde_json::to_writer(&mut self.writer, segment)?;
                self.writer.write_all(b"\n")?;
            }
            OutputFormat::Text => {
                if segment.label == crate::traits::Label::Speech {
                    self.writer.write_all(segment.text.as_bytes())?;
                    self.writer.write_all(b"\n")?;
                }
            }
        }
        self.writer.flush()?;
        Ok(())
    }
}

#[allow(dead_code)]
fn _assert_file_write(_: File) {}
