use std::path::PathBuf;

use clap::{
    Args as ClapArgs, CommandFactory, Parser, Subcommand, ValueEnum,
    builder::styling::{AnsiColor, Effects, Styles},
};
use clap_complete::Shell;

use crate::output::OutputFormat;

const LONG_ABOUT: &str = "\
gruve-listen is a local speech daemon.

It listens to a microphone, WAV file, or raw PCM stdin, rejects non-speech,
transcribes accepted speech spans, and emits finalized transcript segments.
Stdout is reserved for transcript output; diagnostics go to stderr/journal.

COMPLETIONS IS DOCUMENTATION. Use `gruve-listen completions fish` to teach your shell
the real command surface.";

const AFTER_HELP: &str = "\
Examples:
  gruve-listen --source mic
  gruve-listen --source mic --output stdout --format jsonl
  gruve-listen --source file:fixtures/known/jfk.wav --format jsonl
  gruve-listen run --source stdin --format text
  gruve-listen live --source file:fixtures/known/jfk.wav
  gruve-listen completions fish > ~/.config/fish/completions/gruve-listen.fish
  gruve-listen config
  gruve-listen config --output -
  gruve-listen systemd install --enable --start

Failure hints:
  microphone fails: run `arecord -L`, then set [capture].device in ~/.local/share/gruve/listener/listener.toml
  model files fail: check ~/.local/share/gruve/listener/models, or set GRUVE_LISTENER_MODELS
  unix socket fails: start the receiver first, for example with `gruve listen --start`; `gruve listen route --list` shows the routes";

#[derive(Debug, Parser)]
#[command(
    name = "gruve-listen",
    version,
    about = "Local VAD/AED/ASR speech daemon",
    long_about = LONG_ABOUT,
    after_long_help = AFTER_HELP,
    styles = styles(),
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<CliCommand>,

    #[command(flatten)]
    pub run: RunArgs,
}

impl Cli {
    pub fn parse() -> Self {
        <Self as Parser>::parse()
    }

    pub fn command() -> clap::Command {
        <Self as CommandFactory>::command()
    }
}

#[derive(Debug, Subcommand)]
pub enum CliCommand {
    /// Run the microphone/file/stdin speech daemon.
    Run(RunArgs),

    /// Publish speech as events on stdout: when it starts and ends, and its text.
    Live(LiveArgs),

    /// Generate shell completions. Fish is the good path; bash/zsh are available too.
    Completions {
        /// Shell to generate completions for.
        #[arg(value_enum, default_value_t = Shell::Fish)]
        shell: Shell,
    },

    /// Print or write a complete default listener.toml.
    Config(ConfigArgs),

    /// Install or control the systemd user unit.
    Systemd {
        #[command(subcommand)]
        action: SystemdCommand,
    },
}

#[derive(Debug, Clone, ClapArgs)]
pub struct RunArgs {
    /// Audio source: mic, stdin, or file:/path/to/input.wav.
    #[arg(long, default_value = "mic", value_name = "mic|stdin|file:PATH")]
    pub source: String,

    /// Output sink: stdout or unix:/path/to/socket. Start Unix socket receivers first.
    #[arg(long, value_name = "stdout|unix:/path.sock")]
    pub output: Option<String>,

    /// Transcript output format.
    #[arg(long, value_enum)]
    pub format: Option<OutputFormatArg>,

    /// TOML config file. Default: ~/.local/share/gruve/listener/listener.toml when it exists.
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Override model directory. Also honored via GRUVE_LISTENER_MODELS.
    #[arg(long, value_name = "PATH")]
    pub models_dir: Option<PathBuf>,

    /// Emit non-speech AED labels with empty text. Normally transcript consumers want this off.
    #[arg(long)]
    pub emit_nonspeech: bool,
}

#[derive(Debug, Clone, ClapArgs)]
pub struct LiveArgs {
    /// Audio source. A file is played at the pace of speech.
    #[arg(long, default_value = "mic", value_name = "mic|file:PATH")]
    pub source: String,

    /// Listen for requests on this Unix socket. The microphone then stays closed until one opens it.
    #[arg(long, value_name = "PATH")]
    pub control: Option<PathBuf>,

    /// TOML config file, for the device and the models. Default: as for `run`.
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Override model directory. Also honored via GRUVE_LISTENER_MODELS.
    #[arg(long, value_name = "PATH")]
    pub models_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, ClapArgs)]
pub struct ConfigArgs {
    /// Write config to this path. Use - for stdout. Default: ~/.local/share/gruve/listener/listener.toml.
    #[arg(short, long, value_name = "PATH")]
    pub output: Option<PathBuf>,

    /// Overwrite an existing output file.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Subcommand)]
pub enum SystemdCommand {
    /// Write ~/.config/systemd/user/gruve-listen.service if it does not exist.
    Install(SystemdInstallArgs),

    /// Remove the user unit and reload systemd.
    Uninstall(SystemdUnitArgs),

    /// Start the user unit.
    Start(SystemdUnitArgs),

    /// Stop the user unit.
    Stop(SystemdUnitArgs),

    /// Restart the user unit.
    Restart(SystemdUnitArgs),

    /// Show systemd status for the user unit.
    Status(SystemdUnitArgs),

    /// Print the unit that install would write.
    Print(SystemdInstallArgs),
}

#[derive(Debug, Clone, ClapArgs)]
pub struct SystemdUnitArgs {
    /// Unit name to control.
    #[arg(long, default_value = "gruve-listen.service")]
    pub unit: String,
}

#[derive(Debug, Clone, ClapArgs)]
pub struct SystemdInstallArgs {
    /// Unit name to install/control.
    #[arg(long, default_value = "gruve-listen.service")]
    pub unit: String,

    /// Explicit unit file path. Default: ~/.config/systemd/user/<unit>.
    #[arg(long, value_name = "PATH")]
    pub unit_path: Option<PathBuf>,

    /// Overwrite an existing unit file.
    #[arg(long)]
    pub force: bool,

    /// Enable the unit after installing it.
    #[arg(long)]
    pub enable: bool,

    /// Start the unit after installing it.
    #[arg(long)]
    pub start: bool,

    /// Config path for ExecStart. Default: none, so the listener looks for its settings file at each start.
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Model directory override for ExecStart.
    #[arg(long, value_name = "PATH")]
    pub models_dir: Option<PathBuf>,

    /// Source for the installed daemon.
    #[arg(long, default_value = "mic", value_name = "mic|stdin|file:PATH")]
    pub source: String,

    /// Output sink for the installed daemon.
    #[arg(long, value_name = "stdout|unix:/path.sock")]
    pub output: Option<String>,

    /// Output format for the installed daemon.
    #[arg(long, value_enum, default_value_t = OutputFormatArg::Jsonl)]
    pub format: OutputFormatArg,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum OutputFormatArg {
    Jsonl,
    Text,
}

impl From<OutputFormatArg> for OutputFormat {
    fn from(value: OutputFormatArg) -> Self {
        match value {
            OutputFormatArg::Jsonl => Self::Jsonl,
            OutputFormatArg::Text => Self::Text,
        }
    }
}

fn styles() -> Styles {
    Styles::styled()
        .header(AnsiColor::Green.on_default() | Effects::BOLD)
        .usage(AnsiColor::Green.on_default() | Effects::BOLD)
        .literal(AnsiColor::Cyan.on_default())
        .placeholder(AnsiColor::Yellow.on_default())
}
