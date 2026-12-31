//! Runs the service in the foreground until it is switched off.

use std::fs::{self, File, TryLockError};
use std::io::{ErrorKind, Write, stdout};
use std::os::unix::fs::FileTypeExt;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, anyhow, bail};
use gruve_aloud::LocalVoice;
use gruve_desk::{Desk, X11Desk};
use gruve_journal::Journal;
use gruve_neopi::{Assistant, Conversation as Session, Launch, NeoPi};
use gruve_openrouter::Key;
use gruve_sound::Pack;
use gruve_spoken_order::{Service, Shaper};
use gruve_steps::OpenDesk;
use gruve_workers::Setup;
use jiff::Timestamp;
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};

use crate::complain::complain;
use crate::dictation::follow_dictation;
use crate::earlier::read_earlier_orders;
use crate::folders::Folders;
use crate::programs::find_program;
use crate::settings::{Model, load};
use crate::{
    Conversation, Conversations, Handle, Helpers, Launcher, Repairer, Speaker, follow_players,
    launch_listener, launch_scouts, repair_with, serve,
};

/// Also what the person types to open a session in a terminal.
pub(crate) const PROGRAM: &str = "npi-nightly";
const VOICE_PROGRAM: &str = "gruve-phonon";
const WELCOME: &str = "Conversations are on. Speak an order after this, in another terminal:

    gruve-converse talk

Or type one:

    gruve-converse say \"what can you do?\"

Ctrl+C here ends it, and so does: gruve-converse off";

/// The service goes on when nobody reads what it says.
fn announce(words: &str) {
    let _ = writeln!(stdout(), "{words}");
}

/// Fails if another service has it. The lock ends with the process, whatever ends it.
pub(crate) fn take_lock(folders: &Folders) -> anyhow::Result<File> {
    let path = folders.lock();
    let file = File::options()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!("Conversations are already on."),
        Err(TryLockError::Error(why)) => Err(why).context("locking"),
    }
}

/// Only the holder of the lock may call this, because it replaces the socket of a service that
/// ended without removing it.
fn listen(path: PathBuf) -> anyhow::Result<UnixListener> {
    match fs::symlink_metadata(&path) {
        Ok(found) if found.file_type().is_socket() => {
            fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
        Ok(_) => bail!("{} is in the way: it is not a socket.", path.display()),
        Err(why) if why.kind() == ErrorKind::NotFound => {}
        Err(why) => return Err(why).with_context(|| format!("looking at {}", path.display())),
    }
    UnixListener::bind(&path).with_context(|| format!("listening on {}", path.display()))
}

/// How the assistant is started each time the machine asks for it.
pub fn launch_neopi(launch: Launch) -> Launcher {
    Box::new(move |cause| {
        let launch = launch.clone();
        Box::pin(async move { Assistant::launch(&launch, cause).await })
    })
}

fn describe_launch(model: Model, session: Session, folders: &Folders) -> Launch {
    Launch {
        program: PROGRAM.into(),
        model: Some(model.name),
        thinking: model.thinking,
        instructions: gruve_orders::INSTRUCTIONS.to_owned(),
        working_folder: folders.empty(),
        conversation: Some(session),
    }
}

/// Fails if the person wants repairs and they cannot work, because they would never learn why
/// their orders stay as they were heard.
fn prepare_repairs(model: String) -> anyhow::Result<Repairer> {
    let key = Key::load().context("repair_model needs OpenRouter")?;
    let shaper = Shaper::new(Service::new(model, key));
    let shaper = shaper.map_err(|_| anyhow!("The connection to OpenRouter cannot be set up."))?;
    Ok(repair_with(shaper))
}

/// Fails if the person wants a voice and there is none, because they would only learn it when the
/// first words are to be read.
fn prepare_voice(model: PathBuf) -> anyhow::Result<LocalVoice> {
    if !model.is_dir() {
        bail!(
            "voice_model is \"{}\", but there is no such folder.",
            model.display()
        );
    }
    let program = find_program(VOICE_PROGRAM);
    let program = program.with_context(|| format!("voice_model needs {VOICE_PROGRAM}"))?;
    Ok(LocalVoice::new(program, model))
}

/// The desktop on which the service was started, if there is one.
pub(crate) fn find_desktop(folders: &Folders) -> Option<OpenDesk> {
    let display = std::env::var("DISPLAY").ok().filter(|it| !it.is_empty())?;
    let pictures = folders.pictures();
    let open = move || {
        let desk = X11Desk::open(&display, pictures.clone())?;
        Ok(Box::new(desk) as Box<dyn Desk>)
    };
    Some(Arc::new(open))
}

/// Ctrl+C and the end of a systemd unit are the same as switching it off.
async fn end_on_signal(handle: Handle) -> anyhow::Result<()> {
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
    }
    handle.end().await;
    Ok(())
}

pub async fn run(folders: &Folders) -> anyhow::Result<()> {
    run_with_tools(folders, false).await
}

/// Keep the ordinary assistant unchanged unless the operator switch is explicit.
pub async fn run_with_tools(folders: &Folders, operator: bool) -> anyhow::Result<()> {
    let settings = folders.settings()?;
    let choices = load(&settings)?;
    let mut controls = crate::wake::Controls::read(&settings)?;
    let live = if operator && choices.wake_words {
        crate::live::read(&settings, &mut controls)?
    } else {
        None
    };
    let greeting = controls.label();
    // A named operator can carry its own NeoPi project beside its TOML file.
    // Keep normal sign-ins and the existing session, never borrow the shell's cwd.
    let profile = settings.with_extension("");
    let role_config = profile.join(".omp/config.yml");
    let use_profile = operator && role_config.is_file();
    let repairer = choices.repair_model.map(prepare_repairs).transpose()?;
    let voice = choices.voice_model.map(prepare_voice).transpose()?;
    folders.create()?;
    let _lock = take_lock(folders)?;
    folders.clear_pictures()?;

    let start = folders.open_conversation()?;
    let earlier = read_earlier_orders(folders).context("reading earlier orders")?;
    let mut journal =
        Journal::open(&start.disk, &start.undecided).context("opening the journal")?;
    if let Err(why) = journal.tidy(Timestamp::now()) {
        // The disk can be full. Whatever is there still counts.
        complain("tidying the journal", why);
    }
    let session = Session::in_folder(start.disk.join("session"))?;
    let use_scout_role = use_profile && choices.scout_model.is_none();
    let scouts = launch_scouts(Setup {
        program: PROGRAM.into(),
        model: if use_scout_role {
            Some("@scout".to_owned())
        } else {
            Some(
                choices
                    .scout_model
                    .unwrap_or_else(|| choices.model.name.clone()),
            )
        },
        thinking: if use_scout_role {
            "auto".to_owned()
        } else {
            choices.model.thinking.clone()
        },
        role_config: use_scout_role.then_some(role_config),
        model_at_home: choices.scout_model_at,
    });
    let sessions = session.clone();
    let mut launch = describe_launch(choices.model, session, folders);
    let launcher: Launcher = if operator {
        launch.instructions = gruve_orders::VOICE_INSTRUCTIONS.to_owned();
        launch.instructions.push_str(include_str!("../operator.md"));
        if use_profile {
            folders.connect_profile(&profile)?;
            launch.working_folder = profile.clone();
            let guide = launch.working_folder.join("task-tool.md");
            if guide.try_exists()? {
                launch.instructions.push_str("\n\n");
                launch.instructions.push_str(
                    &fs::read_to_string(&guide)
                        .with_context(|| format!("reading {}", guide.display()))?,
                );
            }
        }
        Box::new(move |cause| {
            let launch = launch.clone();
            Box::pin(async move {
                let agent = NeoPi::launch_with_tools(&launch, true)?;
                Assistant::start(agent, launch.conversation, cause).await
            })
        })
    } else {
        launch_neopi(launch)
    };
    let microphone = launch_listener(folders.listener(), Vec::new());
    let speaker = Speaker::aloud(Pack::built_in());
    let speaker = match voice {
        Some(voice) => speaker.with_voice(Box::new(voice)),
        None => speaker,
    };
    let meter_active = Arc::default();
    let phone = controls
        .phone_during_playback
        .then(gruve_media::PhoneRoute::default);
    let players = if choices.wake_words {
        crate::players::for_wake(
            choices.pause_media,
            Arc::clone(&meter_active),
            phone.clone(),
        )
    } else {
        follow_players(choices.pause_media)
    };
    let helpers = Helpers {
        desktop: find_desktop(folders),
        scouts: Some(scouts),
        players: Some(players),
    };
    let (mut conversation, handle) = Conversation::new(
        journal, launcher, microphone, repairer, helpers, speaker, earlier,
    )
    .context("reading the journal")?;

    conversation.keep_conversations(Conversations::read(&start.disk), sessions);
    conversation.set_wake_words(choices.wake_words);
    if let Some(live) = live {
        let backend = live.launch(folders, &start, &profile, PROGRAM)?;
        conversation.prepare_live(live, backend);
    }
    if controls.hush_key && !std::env::var("DISPLAY").is_ok_and(|d| handle.register_hush(&d)) {
        controls.hush_key = false;
        announce("Super+End is unavailable. Use Hush in the Number One menu.");
    }
    conversation.controls(controls, folders.dictation());
    conversation.phone = phone;
    if choices.wake_words {
        conversation.set_desktop(std::env::var("DISPLAY").ok(), meter_active);
        let reports = handle.clone();
        let initial = gruve_session::watch(move |screen| reports.screen_changed(screen))
            .unwrap_or_else(|why| {
                complain("monitoring the desktop session", why);
                gruve_session::Screen::Unavailable
            });
        conversation.set_screen(initial);
    }
    let listener = listen(folders.socket())?;
    tokio::spawn(serve(listener, handle.clone()));
    follow_dictation(&folders.dictation(), handle.clone()).context("following the dictation")?;
    tokio::spawn(end_on_signal(handle));

    if choices.wake_words {
        announce(&format!("Conversations are on. {greeting} Ctrl+C ends it."));
    } else {
        announce(WELCOME);
    }
    conversation.run().await;

    fs::remove_file(folders.socket()).context("removing the socket")?;
    announce("Conversations are off.");
    Ok(())
}
