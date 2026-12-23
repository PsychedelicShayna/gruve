//! Runs the service in the foreground until it is switched off.

use std::fs::{self, File, TryLockError};
use std::path::PathBuf;

use anyhow::{Context, bail};
use gruve_journal::Journal;
use gruve_neopi::{Assistant, Conversation as Session, Launch};
use gruve_sound::Pack;
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};

use crate::earlier::read_earlier_orders;
use crate::folders::Folders;
use crate::settings::{Model, load};
use crate::{Conversation, Handle, Launcher, Speaker, serve};

const PROGRAM: &str = "npi-nightly";

/// Fails if another service has it. The lock ends with the process, whatever ends it.
fn take_lock(folders: &Folders) -> anyhow::Result<File> {
    let path = folders.lock();
    let file = File::create(&path).with_context(|| format!("creating {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!("Conversations are already on."),
        Err(TryLockError::Error(why)) => Err(why).context("locking"),
    }
}

/// Returns once no service runs any more, so that another one can start.
pub fn wait_until_gone(folders: &Folders) -> anyhow::Result<()> {
    Ok(File::open(folders.lock())?.lock()?)
}

/// Only the holder of the lock may call this, because it replaces the socket of a service that
/// ended without removing it.
fn listen(path: PathBuf) -> anyhow::Result<UnixListener> {
    if path.exists() {
        fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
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
    let model = load(&folders.settings)?;
    folders.create()?;
    let _lock = take_lock(folders)?;

    let earlier = read_earlier_orders(folders).context("reading earlier orders")?;
    let start = folders.begin_start()?;
    let journal = Journal::open(&start, &folders.undecided()).context("opening the journal")?;
    let session = Session::in_folder(start.join("session"))?;
    let launcher = launch_neopi(describe_launch(model, session, folders));
    let speaker = Speaker::aloud(Pack::built_in());
    let (conversation, handle) = Conversation::new(journal, launcher, speaker, earlier);

    let listener = listen(folders.socket())?;
    tokio::spawn(serve(listener, handle.clone()));
    tokio::spawn(end_on_signal(handle));

    println!("Conversations are on. Type an order in another terminal:\n");
    println!("    gruve-converse say \"what can you do?\"\n");
    println!("Ctrl+C here ends it, and so does: gruve-converse off");
    conversation.run().await;

    fs::remove_file(folders.socket()).context("removing the socket")?;
    println!("Conversations are off.");
    Ok(())
}
