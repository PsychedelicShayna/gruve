//! GRUVE Canvas: a viewport a voice assistant can paint on while you talk to it.

mod assets;
mod assistant;
mod embed;
mod geometry;
mod hub;
mod interact;
mod laser;
mod library;
mod modules;
mod names;
mod news;
mod path;
mod permissions;
mod scene;
mod schema;
mod server;
mod settings;
mod stage;
mod text;
mod viewport;
mod voice;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, bail};
use serde_json::{Value, json};

use assistant::early::{Eager, Early};
use assistant::{Assistant, Launch};
use permissions::{Authority, Decision, Kind};
use settings::{Settings, Values};
use voice::Voice;

const USAGE: &str = "\
gruve-canvas: a viewport a voice assistant can paint on while you talk to it

usage: gruve-canvas [options]

  --port N             listen on 127.0.0.1:N (default 8790)
  --file PATH          keep the canvas here (default $XDG_DATA_HOME/gruve/canvas.json), its pictures in PATH.assets;
                       further canvases are kept in the folder `canvases` beside it
  --no-file            do not save anything, and have one canvas only
  --assistant PROGRAM  NeoPi or OMP (default: the first of npi-nightly, npi, neopi and omp on PATH)
  --no-assistant       start without one; the canvas can still be used by hand
  --model NAME         the assistant's model (default: the one NeoPi is set to)
  --thinking LEVEL     how long it may think before it answers (default low)
  --grant KIND=LEVEL   what the assistant may do: allow, ask or deny for paint, canvases, external, shell and messages
                       (default: it paints on this canvas and nothing else). Kept in
                       $XDG_CONFIG_HOME/gruve/canvas-permissions.json, and nowhere with --no-file
  --voice ENGINE       say aloud what the assistant says: `phonon`, or a program and its arguments, or `off`
  --eager MODE         an experiment: `measure` counts how dictated words come and how long answers take (see
                       /early), `ready` also prepares the answer while they wait to be sent (default off). With
                       `ready`, dictated words go to the assistant a moment after they stop coming, also if they are
                       changed or erased before they are sent, and an answer that is dropped still uses quota
  --web DIR            serve the viewport's files from DIR, to work on them without rebuilding

The page's settings show these, except --eager. What is changed there for the next start is kept in
$XDG_CONFIG_HOME/gruve/canvas-settings.json, and an option given here comes before it for this run.
With --no-file that file is neither read nor written.
";

/// Where the canvas listens when nothing says otherwise.
const DEFAULT_PORT: u16 = 8790;

/// Takes every `--grant KIND=LEVEL` out of the command line. These are no settings: the policy keeps them itself.
fn grants(args: &mut Vec<String>) -> anyhow::Result<Vec<(Kind, Decision)>> {
    let mut grants = vec![];
    while let Some(i) = args.iter().position(|arg| arg == "--grant") {
        let value = args.get(i + 1).context("--grant needs a value")?;
        grants.push(permissions::grant(value)?);
        args.drain(i..i + 2);
    }
    Ok(grants)
}

/// Takes `--eager MODE` out of the command line. An experiment is no setting: it holds for this run and is not kept.
fn eager(args: &mut Vec<String>) -> anyhow::Result<Eager> {
    let mut eager = Eager::Off;
    while let Some(i) = args.iter().position(|arg| arg == "--eager") {
        eager = args.get(i + 1).context("--eager needs a value")?.parse()?;
        args.drain(i..i + 2);
    }
    Ok(eager)
}

/// What the command line sets, by the names the settings have. `None` when help was asked for.
fn options(mut args: impl Iterator<Item = String>) -> anyhow::Result<Option<Values>> {
    let mut given = Values::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        let (key, value) = match arg.as_str() {
            "--port" => ("port", json!(value()?.parse::<u16>().context("--port needs a number")?)),
            "--file" => ("file", json!(value()?)),
            "--no-file" => ("file", Value::Null),
            "--assistant" => ("assistant", json!(value()?)),
            "--no-assistant" => ("assistant", Value::Null),
            "--model" => ("model", json!(value()?)),
            "--thinking" => ("thinking", json!(value()?)),
            "--voice" => ("voice", json!(value()?)),
            "--web" => ("web", json!(value()?)),
            "-h" | "--help" => return Ok(None),
            _ => bail!("unknown option {arg}\n\n{USAGE}"),
        };
        given.insert(key.into(), value);
    }
    Ok(Some(given))
}

/// The engine that says the assistant's words aloud, if one is set. One that the command line names has to be there. A
/// saved one that is gone must not keep the canvas from starting.
fn voice_command(settings: &Settings, given: &Values) -> anyhow::Result<Option<Vec<String>>> {
    let name = settings.get("voice");
    let name = name.as_str().unwrap_or("off");
    if name == "off" {
        return Ok(None);
    }
    match voice::command(name) {
        Ok(command) => Ok(Some(command)),
        Err(problem) if given.contains_key("voice") => Err(problem),
        Err(problem) => {
            eprintln!("The saved voice `{name}` is not used: {problem:#}");
            settings.runs("voice", json!("off"));
            Ok(None)
        }
    }
}

fn default_file() -> Option<PathBuf> {
    Some(data_dir()?.join("gruve/canvas.json"))
}

/// Where programs keep their data for this person.
fn data_dir() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share")))
}

/// Where programs keep this person's settings.
fn config_dir() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let grants = grants(&mut args)?;
    let eager = eager(&mut args)?;
    let Some(given) = options(args.into_iter())? else {
        print!("{USAGE}");
        return Ok(());
    };
    let path = |value: Value| value.as_str().map(PathBuf::from);
    // Where the canvas is kept is known before any setting is read: with `--no-file` not even those are.
    let file = given.get("file").map_or_else(default_file, |file| path(file.clone()));
    // `--file` was given, so that file is the canvas to begin with.
    let named = given.get("file").is_some_and(|file| !file.is_null());
    let kept = file.as_ref().and_then(|_| settings::default_path());
    // Before the canvas is opened, so that a canvas file that is in the way of the policy is not even read.
    let permissions = permissions::place(file.as_deref(), config_dir())?;
    let library = Arc::new(library::Library::beside(file)?.named(named));
    // The file that was named, or else the canvas that was changed last. Home offers the others.
    let opened = library.resume()?;
    let hub = Arc::new(hub::Hub::with(library, opened));
    // Pictures are kept beside the file of the canvas that is open, whichever that comes to be.
    hub.keeps_pictures(assets::store());
    let settings = Arc::new(Settings::open(hub.clone(), kept, &given));
    let authority = Authority::open(permissions, hub.clone());
    let port = settings.get("port").as_u64().and_then(|port| u16::try_from(port).ok()).unwrap_or(DEFAULT_PORT);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let listener = match tokio::net::TcpListener::bind(address).await {
        Ok(listener) => listener,
        // A saved port that cannot be had must not keep the canvas from starting: the sheet is where it is changed.
        Err(problem) if !given.contains_key("port") && port != DEFAULT_PORT => {
            eprintln!(
                "The saved port {port} is not used ({problem}). This run listens on {DEFAULT_PORT}; --port N sets another."
            );
            settings.runs("port", json!(DEFAULT_PORT));
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, DEFAULT_PORT));
            tokio::net::TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?
        }
        Err(problem) => return Err(problem).with_context(|| format!("cannot listen on {address}")),
    };
    // Only now, because these are kept: a canvas that could not start must not have changed what is allowed.
    grants.into_iter().for_each(|(kind, level)| authority.set(kind, level));
    let instructions = assistant::instructions();
    let launch = path(settings.get("assistant")).map(|program| Launch {
        program,
        model: settings.get("model").as_str().map(str::to_owned),
        thinking: settings.get("thinking").as_str().unwrap_or("low").to_owned(),
        instructions,
    });
    let voice = voice_command(&settings, &given)?.map(|command| Arc::new(Voice::start(hub.clone(), command)));
    let early = Arc::new(Early::new(eager));
    let start = |launch| Assistant::start(hub.clone(), voice.clone(), authority.clone(), launch, early.clone());
    let assistant = launch.map(start);
    assistant::models::start(hub.clone(), settings.clone(), assistant.clone());
    let web = path(settings.get("web"));
    let pages = server::Pages::default();
    let app = Arc::new(server::App { hub, assistant, voice, authority, web, settings, pages, early });
    println!("GRUVE Canvas: http://{}", listener.local_addr()?);
    let stop = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    // Open viewports keep their connection forever, so stop without waiting for them.
    tokio::select! {
        result = axum::serve(listener, server::router(app)) => result.context("the server stopped"),
        () = stop => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_remembered_as_what_was_given() {
        let args = ["--port", "9100", "--no-file", "--voice", "speak --fast", "--thinking", "high"];
        let given = options(args.into_iter().map(str::to_owned)).unwrap().unwrap();
        assert_eq!(
            Value::Object(given),
            json!({"port": 9100, "file": null, "voice": "speak --fast", "thinking": "high"})
        );
        // What was not given is not there, so that what is saved or the default can take its place.
        assert!(options(std::iter::empty()).unwrap().unwrap().is_empty());
        assert!(options(["--port".to_owned(), "many".to_owned()].into_iter()).is_err());
        assert!(options(["--help".to_owned()].into_iter()).unwrap().is_none());
    }

    #[test]
    fn grants_are_taken_out_of_the_command_line_before_the_settings_are_read() {
        let mut args = ["--grant", "paint=ask", "--port", "9100", "--grant", "shell=deny"].map(str::to_owned).to_vec();
        let grants = grants(&mut args).unwrap();
        assert_eq!(grants, [(Kind::Paint, Decision::Ask), (Kind::Shell, Decision::Deny)]);
        assert_eq!(args, ["--port", "9100"]);
        assert!(super::grants(&mut vec!["--grant".to_owned()]).is_err());
        assert!(super::grants(&mut vec!["--grant".to_owned(), "paint=perhaps".to_owned()]).is_err());
    }

    #[test]
    fn the_experiment_is_taken_out_of_the_command_line_and_is_off_without_it() {
        let mut args = ["--eager", "measure", "--port", "9100", "--eager", "ready"].map(str::to_owned).to_vec();
        assert_eq!(eager(&mut args).unwrap(), Eager::Ready);
        assert_eq!(args, ["--port", "9100"]);
        assert_eq!(eager(&mut vec![]).unwrap(), Eager::Off);
        assert!(eager(&mut vec!["--eager".to_owned()]).is_err());
        assert!(eager(&mut vec!["--eager".to_owned(), "always".to_owned()]).is_err());
    }
}
