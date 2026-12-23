mod aed;
mod cli;
mod config;
mod live;
mod output;
mod paths;
mod pipeline;
mod ring;
mod signals;
mod source;
mod systemd;
mod traits;
mod vad;

use std::{fs, io::Write};

use anyhow::{Context, Result, bail};
use clap_complete::generate;

pub use traits::{Aed, Label, OutputSink, SampleSource, Segment, Vad, VadEvent};

pub fn run() -> Result<()> {
    let cli = cli::Cli::parse();
    match cli.command {
        Some(cli::CliCommand::Run(args)) => run_daemon(args),
        Some(cli::CliCommand::Live(args)) => live::run(args),
        Some(cli::CliCommand::Completions { shell }) => {
            let mut cmd = cli::Cli::command();
            let name = cmd.get_name().to_string();
            generate(shell, &mut cmd, name, &mut std::io::stdout());
            Ok(())
        }
        Some(cli::CliCommand::Config(args)) => write_default_config(args),
        Some(cli::CliCommand::Systemd { action }) => systemd::handle(action),
        None => run_daemon(cli.run),
    }
}

fn run_daemon(args: cli::RunArgs) -> Result<()> {
    let config =
        config::Config::load(args.config.as_deref())?.with_models_dir(args.models_dir.clone());
    let signals = signals::SignalsState::install()?;
    let source = source::open(&args.source, &config.capture, &signals).with_context(|| {
        format!(
            "opening audio source {:?}\n\nwhat to do:\n  mic: make sure `arecord` works and [capture].device is valid\n  file input: use --source file:/absolute/path.wav\n  stdin: pipe raw signed 16-bit little-endian mono PCM",
            args.source
        )
    })?;
    let output_spec = args.output.as_deref().unwrap_or_else(|| {
        if args.source.starts_with("file:") {
            "stdout"
        } else {
            &config.output.sink
        }
    });
    let output_spec = paths::expand_output_spec(output_spec);
    let format = match args.format {
        Some(format) => format.into(),
        None => output::OutputFormat::parse(&config.output.format)?,
    };
    let sink = output::open(
        &output_spec,
        format,
        args.emit_nonspeech || config.output.emit_nonspeech,
    )
    .with_context(|| {
        format!(
            "opening output sink {output_spec:?}\n\nwhat to do:\n  stdout: use --output stdout\n  unix sockets: start the receiver first, then use --output unix:/path.sock\n  default receiver: gruve listen --start\n  route picker: gruve listen route --list"
        )
    })?;
    let models_dir = config.resolve_models_dir();
    let mut pipeline = pipeline::Pipeline::new(config, models_dir.clone(), sink)
        .with_context(|| {
            format!(
                "initializing VAD/AED/ASR models from {}\n\nwhat to do:\n  verify model files exist under vad/ and parakeet/\n  set GRUVE_LISTENER_MODELS=/path/to/models, or use --models-dir /path/to/models\n  regenerate config with: gruve-listen config --force",
                models_dir.display()
            )
        })?;

    for chunk in source {
        pipeline.push(&chunk.pcm, chunk.muted)?;
    }
    pipeline.flush()?;
    Ok(())
}

fn write_default_config(args: cli::ConfigArgs) -> Result<()> {
    match args.output {
        Some(path) => {
            if path.as_os_str() == "-" {
                std::io::stdout()
                    .write_all(config::DEFAULT_CONFIG_TOML.as_bytes())
                    .context("writing default config to stdout")?;
                return Ok(());
            }
            if path.exists() && !args.force {
                bail!(
                    "not overwriting existing config {}\n\nwhat to do:\n  inspect it first\n  overwrite: gruve-listen config --output {} --force\n  print to stdout: gruve-listen config --output -",
                    path.display(),
                    path.display()
                );
            }
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating config directory {}", parent.display()))?;
            }
            fs::write(&path, config::DEFAULT_CONFIG_TOML)
                .with_context(|| format!("writing default config {}", path.display()))?;
            println!("wrote {}", path.display());
        }
        None => {
            let path = crate::paths::default_config_path();
            if path.exists() && !args.force {
                bail!(
                    "not overwriting existing config {}\n\nwhat to do:\n  inspect it first\n  overwrite: gruve-listen config --force\n  print to stdout: gruve-listen config --output -",
                    path.display()
                );
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating config directory {}", parent.display()))?;
            }
            fs::write(&path, config::DEFAULT_CONFIG_TOML)
                .with_context(|| format!("writing default config {}", path.display()))?;
            println!("wrote {}", path.display());
        }
    }
    Ok(())
}
