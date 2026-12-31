//! The command `gruve-converse`.

mod window;

use std::io::{ErrorKind, Write, stderr, stdout};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::bail;
use clap::{Parser, Subcommand};
use gruve_converse::{
    Client, EarlierOrder, Folders, Next, Status, Story, check_wake, read_line, run_with_tools,
};
use gruve_events::{Command, EarState, Event, KeptWhy, Problem, UttId};
use jiff::tz::TimeZone;

/// Longer than any sound lasts. After this much silence, everything has been heard.
const QUIET: Duration = Duration::from_secs(2);

const SWITCHED_OFF: &str = "Conversations were switched off.";

/// Talk with an assistant that answers in short sounds. You speak or type, and read what each
/// sound means.
#[derive(Parser)]
#[command(name = "gruve-converse", version)]
struct Arguments {
    /// Use a separate conversation and settings in gruve/converse/NAME.toml
    #[arg(long, value_name = "NAME")]
    profile: Option<String>,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Inspect or change this particular X11 window in i3
    Window {
        xid: u32,
        pid: u32,
        #[command(subcommand)]
        operation: window::Operation,
    },
    /// Switch conversations on, in this terminal, until Ctrl+C or `off`
    On {
        /// Allow native NeoPi tasks, peer coordination and desktop tools.
        #[arg(long)]
        operator: bool,
    },
    /// Listen only for the dictation phrase, without an assistant or chat session
    Dictate,
    /// Count wake names locally without starting an assistant or sending orders
    Check {
        /// Listening time after the microphone is ready
        #[arg(default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..=86400))]
        seconds: u64,
    },
    /// Switch them off
    Off,
    /// Show where things stand
    Status {
        /// Include the complete state in a single JSON object
        #[arg(long)]
        json: bool,
    },
    /// Stop the Number One order. Use live stop to hang up a call.
    Stop,
    /// Control GPT Live audio on its own persistent NeoPi session
    Live {
        #[arg(value_enum)]
        command: gruve_converse::LiveCommand,
    },
    /// Hang up Live, or silence Number One and listen for a follow-up
    Hush,
    /// Ask the conversation machine to begin a new NeoPi session
    Fresh,
    /// The talk key: begin to speak, or say that you are done
    Talk,
    /// Give an order, and follow it to its end
    Say {
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Print everything that happens, one JSON object per line
    Events {
        /// Begin with what happened after this number
        #[arg(long, value_name = "NUMBER")]
        after: Option<u64>,
        /// Include volatile call text for the overlay. Do not log this stream.
        #[arg(long, conflicts_with = "after")]
        live_preview: bool,
    },
    /// Orders that were not carried out
    Kept {
        #[command(subcommand)]
        action: Option<KeptAction>,
    },
}

#[derive(Subcommand)]
enum KeptAction {
    /// Show them. This is what `kept` does by itself
    List,
    /// Send one of them again
    Send { number: u64 },
    /// Give one of them up
    Drop { number: u64 },
}

fn describe_problem(problem: Problem) -> &'static str {
    match problem {
        Problem::NoMicrophone => "there was no microphone",
        Problem::SignIn => {
            "the model provider did not accept the sign-in, or does not know the model"
        }
        Problem::Usage => "the model provider was out of usage",
        Problem::Network => "the network failed",
        Problem::Recognition => "the words could not be recognised",
        Problem::Agent => "the assistant's program failed",
        Problem::Action => "an action on the desktop failed",
        Problem::Voice => "the voice failed",
        Problem::Disk => "the disk did not take it",
        Problem::Timeout => "the assistant did not answer in time",
        Problem::Unknown => "something failed",
    }
}

fn describe_reason(why: KeptWhy) -> String {
    match why {
        KeptWhy::Transcribe(problem) | KeptWhy::NotSent(problem) => {
            format!("not sent: {}", describe_problem(problem))
        }
        KeptWhy::MaybeSent => "maybe sent: the assistant never confirmed it".to_owned(),
        KeptWhy::MayHaveRun(problem) => {
            format!("begun, but not finished: {}", describe_problem(problem))
        }
        KeptWhy::TooLong => "not sent: it was too long".to_owned(),
        KeptWhy::MicLost => "not sent: the microphone was lost".to_owned(),
        KeptWhy::Restarted => "GRUVE ended before it was finished".to_owned(),
    }
}

fn describe_earlier(order: &EarlierOrder) -> String {
    let began = order.began_at.to_zoned_datetime(TimeZone::system());
    let began = began.strftime("%Y-%m-%d %H:%M");
    format!(
        "  {began}  {}\n      {}\n",
        order.text,
        describe_reason(order.why)
    )
}

fn describe_kept(status: &Status) -> String {
    let mut text = String::new();
    for order in &status.snapshot.kept {
        let number = order.utt.0;
        text += &format!(
            "{number:>3}  {}\n     {}\n",
            order.text,
            describe_reason(order.why)
        );
    }
    if !status.snapshot.kept.is_empty() {
        text += "\nUse `kept send <number>` in this profile to send an order.\n";
    }

    if !status.earlier.is_empty() {
        text += "\nFrom before the last start. These can only be typed again:\n\n";
        text.extend(status.earlier.iter().map(describe_earlier));
    }
    match text.is_empty() {
        true => "Nothing is kept.\n".to_owned(),
        false => text,
    }
}

fn describe_ear(ear: EarState) -> &'static str {
    match ear {
        EarState::Off => "GRUVE cannot hear you. Typed orders work.",
        EarState::Asleep => "The microphone is closed until you press the talk key.",
        _ => "The microphone is open.",
    }
}

fn describe_status(status: &Status) -> String {
    let snapshot = &status.snapshot;
    let mut lines = vec![format!(
        "Conversations are on. {}",
        status
            .listening
            .as_deref()
            .unwrap_or_else(|| describe_ear(snapshot.ear))
    )];

    let now = match &snapshot.held {
        _ if status.is_waiting => "The assistant is busy.".to_owned(),
        Some(held) => format!("The assistant waits for you: {}", held.note),
        None => "Nothing is going on.".to_owned(),
    };
    if let Some(live) = &status.live {
        lines.push(format!("Number One · {now}"));
        if !live.phase.active() {
            lines.push(live.describe());
        }
    } else {
        lines.push(now);
    }
    if let Some(problem) = snapshot.last_bad {
        lines.push(format!("The last error: {}.", describe_problem(problem)));
    }
    if status.is_disk_failing {
        lines.push("The disk does not take the newest order. It is not saved.".to_owned());
    }
    let kept = snapshot.kept.len() + status.earlier.len();
    if kept > 0 {
        lines.push(format!(
            "{kept} unfinished order(s). Use `kept` in this profile to see them."
        ));
    }
    lines.join("\n") + "\n"
}

/// Tells the service something, and prints what comes of it until nothing more does.
fn tell_story(folders: &Folders, asking: &mut Client, event: Event) -> anyhow::Result<()> {
    // It follows before it asks, so nothing can be missed in between.
    let mut following = Client::connect(&folders.socket())?;
    following.subscribe(None)?;
    let Next::Line(_snapshot) = following.read(None)? else {
        bail!(SWITCHED_OFF);
    };
    let mut story = Story::begun_by(asking.tell(event)?);

    loop {
        match following.read(Some(QUIET))? {
            Next::Line(line) => {
                if let Some(words) = story.follow(&read_line(&line)?) {
                    writeln!(stdout(), "{words}")?;
                }
            }
            Next::Quiet => {
                let status = asking.ask_status()?;
                // The answer may be about something that is still on its way here.
                if !status.is_waiting && story.has_reached(status.snapshot.seq) {
                    break;
                }
            }
            Next::Ended => bail!(SWITCHED_OFF),
        }
    }
    if let Some(words) = story.find_last_words() {
        writeln!(stdout(), "{words}")?;
    }
    Ok(())
}

fn say(folders: &Folders, client: &mut Client, text: String) -> anyhow::Result<()> {
    if text.trim().is_empty() {
        bail!("There is nothing to say.");
    }
    tell_story(folders, client, Event::Typed { text })
}

fn choose_kept(
    folders: &Folders,
    client: &mut Client,
    number: u64,
    send: bool,
) -> anyhow::Result<()> {
    let utt = UttId(number);
    tell_story(folders, client, Event::KeptChosen { utt, send })
}

fn print_events(client: &mut Client, after: Option<u64>, live_preview: bool) -> anyhow::Result<()> {
    if live_preview {
        client.preview()?;
    } else {
        client.subscribe(after)?;
    }
    while let Next::Line(line) = client.read(None)? {
        writeln!(stdout(), "{line}")?;
    }
    Ok(())
}

fn act(Arguments { action, profile }: Arguments) -> anyhow::Result<()> {
    if let Action::Window {
        xid,
        pid,
        operation,
    } = action
    {
        return window::apply(xid, pid, operation);
    }
    let mut folders = Folders::find()?;
    if let Some(name) = profile {
        folders = folders.profile(&name)?;
    }
    if matches!(
        action,
        Action::On { .. } | Action::Check { .. } | Action::Dictate
    ) {
        // Two, so that the assistant is still heard while the disk is slow.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        return match action {
            Action::Dictate => runtime.block_on(gruve_converse::dictate(&folders)),
            Action::Check { seconds } => {
                runtime.block_on(check_wake(&folders, Duration::from_secs(seconds)))
            }
            Action::On { operator } => runtime.block_on(run_with_tools(&folders, operator)),
            _ => unreachable!(),
        };
    }

    let mut client = Client::connect(&folders.socket())?;
    match action {
        Action::Live { command } => {
            client.live(command)?;
            writeln!(
                stdout(),
                "Live request accepted. Check status for the call state."
            )?;
        }
        Action::Check { .. } | Action::On { .. } | Action::Dictate | Action::Window { .. } => {
            unreachable!("handled above")
        }
        Action::Off => {
            client.end()?;
            writeln!(stdout(), "Conversations are off.")?;
        }
        Action::Stop => {
            let command = Command::Stop;
            client.tell(Event::User { command })?;
            writeln!(stdout(), "Stopped.")?;
        }
        Action::Hush => {
            client.tell(Event::User {
                command: Command::YieldVoice,
            })?;
            writeln!(
                stdout(),
                "Silenced. Check listening status for the microphone."
            )?;
        }
        Action::Fresh => {
            let seq = client.tell(Event::User {
                command: Command::Fresh,
            })?;
            writeln!(stdout(), "New session requested at event {seq}.")?;
        }
        Action::Talk => {
            client.tell(Event::KeyTalk { down: true })?;
        }
        Action::Status { json } => {
            let status = client.ask_status()?;
            if json {
                writeln!(stdout(), "{}", serde_json::to_string(&status)?)?;
            } else {
                write!(stdout(), "{}", describe_status(&status))?;
            }
        }
        Action::Say { text } => say(&folders, &mut client, text.join(" "))?,
        Action::Events {
            after,
            live_preview,
        } => print_events(&mut client, after, live_preview)?,
        Action::Kept { action } => match action.unwrap_or(KeptAction::List) {
            KeptAction::List => write!(stdout(), "{}", describe_kept(&client.ask_status()?))?,
            KeptAction::Send { number } => choose_kept(&folders, &mut client, number, true)?,
            KeptAction::Drop { number } => choose_kept(&folders, &mut client, number, false)?,
        },
    }
    Ok(())
}

fn main() -> ExitCode {
    match act(Arguments::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever read the output has seen enough, for example `head`.
        Err(why) if is_closed_pipe(&why) => ExitCode::SUCCESS,
        Err(why) => {
            let _ = writeln!(stderr(), "{why:#}");
            ExitCode::FAILURE
        }
    }
}

fn is_closed_pipe(why: &anyhow::Error) -> bool {
    why.downcast_ref::<std::io::Error>()
        .is_some_and(|why| why.kind() == ErrorKind::BrokenPipe)
}
