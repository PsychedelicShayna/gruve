//! The command `gruve-converse`.

use std::io::{ErrorKind, Write, stdout};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::bail;
use clap::{Parser, Subcommand};
use gruve_converse::{
    Client, EarlierOrder, Folders, Next, Status, Story, read_line, run, wait_until_gone,
};
use gruve_events::{Command, Event, KeptWhy, Problem, UttId};
use jiff::tz::TimeZone;

/// Longer than any sound lasts. After this much silence, an order that is over is really over.
const QUIET: Duration = Duration::from_secs(2);

/// Talk with an assistant that answers in short sounds. So far you type, and read what each
/// sound means.
#[derive(Parser)]
#[command(name = "gruve-converse", version)]
struct Arguments {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Switch conversations on, in this terminal, until Ctrl+C or `off`
    On,
    /// Switch them off
    Off,
    /// Show where things stand
    Status,
    /// Stop everything that is going on
    Stop,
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
        Problem::SignIn => "the model provider did not accept the sign-in",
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
        text += "\nSend one with: gruve-converse kept send <number>\n";
    }

    if !status.earlier.is_empty() {
        text += "\nFrom before the last start. These can only be typed again:\n\n";
        text.extend(status.earlier.iter().map(describe_earlier));
    }
    match text.is_empty() {
        true => "Nothing is kept. Every order was carried out.\n".to_owned(),
        false => text,
    }
}

fn describe_status(status: &Status) -> String {
    let snapshot = &status.snapshot;
    let mut lines = vec!["Conversations are on. The microphone is not used yet.".to_owned()];

    if let Some(held) = &snapshot.held {
        lines.push(format!("The assistant waits for you: {}", held.note));
    } else if snapshot.run_open || !snapshot.utterances.is_empty() {
        lines.push("The assistant is busy.".to_owned());
    } else {
        lines.push("Nothing is going on.".to_owned());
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
            "Orders not carried out: {kept}. See: gruve-converse kept"
        ));
    }
    lines.join("\n") + "\n"
}

/// Prints what happens until the story is over.
fn tell_story(client: &mut Client, after: u64, mut story: Story) -> anyhow::Result<()> {
    client.subscribe(Some(after))?;
    loop {
        match client.read(Some(QUIET))? {
            Next::Line(line) => {
                if let Some(words) = story.follow(&read_line(&line)?) {
                    writeln!(stdout(), "{words}")?;
                }
            }
            Next::Quiet if story.is_over() => break,
            Next::Quiet => {}
            Next::Ended => bail!("Conversations were switched off."),
        }
    }
    if let Some(words) = story.find_last_words() {
        writeln!(stdout(), "{words}")?;
    }
    Ok(())
}

fn say(client: &mut Client, text: String) -> anyhow::Result<()> {
    if text.trim().is_empty() {
        bail!("There is nothing to say.");
    }
    let seq = client.tell(Event::Typed { text })?;
    tell_story(client, seq - 1, Story::of_typed(seq))
}

fn choose_kept(client: &mut Client, number: u64, send: bool) -> anyhow::Result<()> {
    let utt = UttId(number);
    let seq = client.tell(Event::KeptChosen { utt, send })?;
    tell_story(client, seq - 1, Story::of_kept(utt))
}

fn print_events(client: &mut Client, after: Option<u64>) -> anyhow::Result<()> {
    client.subscribe(after)?;
    while let Next::Line(line) = client.read(None)? {
        writeln!(stdout(), "{line}")?;
    }
    Ok(())
}

fn act(action: Action) -> anyhow::Result<()> {
    let folders = Folders::find()?;
    if let Action::On = action {
        // Two, so that the assistant is still heard while the disk is slow.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        return runtime.block_on(run(&folders));
    }

    let mut client = Client::connect(&folders.socket())?;
    match action {
        Action::On => unreachable!("handled above"),
        Action::Off => {
            client.end()?;
            wait_until_gone(&folders)?;
            println!("Conversations are off.");
        }
        Action::Stop => {
            let command = Command::Stop;
            client.tell(Event::User { command })?;
            println!("Stopped.");
        }
        Action::Status => print!("{}", describe_status(&client.ask_status()?)),
        Action::Say { text } => say(&mut client, text.join(" "))?,
        Action::Events { after } => print_events(&mut client, after)?,
        Action::Kept { action } => match action.unwrap_or(KeptAction::List) {
            KeptAction::List => print!("{}", describe_kept(&client.ask_status()?)),
            KeptAction::Send { number } => choose_kept(&mut client, number, true)?,
            KeptAction::Drop { number } => choose_kept(&mut client, number, false)?,
        },
    }
    Ok(())
}

fn main() -> ExitCode {
    match act(Arguments::parse().action) {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever read the output has seen enough, for example `head`.
        Err(why) if is_closed_pipe(&why) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why:#}");
            ExitCode::FAILURE
        }
    }
}

fn is_closed_pipe(why: &anyhow::Error) -> bool {
    why.downcast_ref::<std::io::Error>()
        .is_some_and(|why| why.kind() == ErrorKind::BrokenPipe)
}
