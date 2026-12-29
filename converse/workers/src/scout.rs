//! The scout: a NeoPi of its own that can search the Internet and read pages, and nothing else.
//!
//! Three walls stand around it, because a page can say anything to it and it believes a lot. It has
//! only two tools. GRUVE decides every call. And it lives in a network of its own, whose only door
//! is a gate that lets nothing back to this PC or into the network at home.

use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use gruve_events::Outcome;
use gruve_gate::{Gate, Target};
use gruve_neopi::NeoPi;
use rustix::fs::{Access, access};
use tempfile::TempDir;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::rules::TOOLS;
use crate::talk::{Failure, Job, News, greet, work};

const INSTRUCTIONS: &str = include_str!("instructions.md");

/// It takes about three seconds.
const TO_START: Duration = Duration::from_secs(60);
/// A scout with nothing to do holds some hundred megabytes. It can start again when it is needed.
const IDLE: Duration = Duration::from_secs(10 * 60);

/// NeoPi asks before every call, although it is told to ask for nothing. Files are closed a second
/// time. NeoPi turns pages into text itself first. If that is too little, it asks others after all:
/// programs, which it does not find, and a service that reads pages.
const SETTINGS: &str = "\
tools:
  approval:
    read: prompt
    web_search: prompt
  restrictedFolders: ['/']
providers:
  fetch: native
";

const NO_NETWORK: &str = "it needs a network of its own, which this system may not allow";

/// How scouts are started.
#[derive(Clone, Debug)]
pub struct Setup {
    /// NeoPi.
    pub program: PathBuf,
    /// NeoPi's own default if absent.
    pub model: Option<String>,
    pub thinking: String,
    /// Voice role configuration only. Keep the scout in its own empty folder.
    pub role_config: Option<PathBuf>,
    /// Where the model is, if it runs on this PC or at home. A page can then send the scout there
    /// too.
    pub model_at_home: Option<Target>,
}

/// Works until it is dropped. The runtime has to go on for a moment after that, because it ends
/// NeoPi.
pub struct Scout {
    jobs: mpsc::UnboundedSender<Job>,
    working: JoinHandle<()>,
}

impl Scout {
    /// Needs a running Tokio. NeoPi is only started with the first job.
    pub fn new(setup: Setup, tell: impl Fn(News) + Send + Sync + 'static) -> Scout {
        let (jobs, given) = mpsc::unbounded_channel();
        let working = tokio::spawn(work_off(setup, given, tell));
        Scout { jobs, working }
    }

    /// Begins when the jobs before it are done, and knows what they found.
    pub fn give(&self, job: Job) {
        // It only stops listening when it is dropped.
        let _ = self.jobs.send(job);
    }
}

impl Drop for Scout {
    fn drop(&mut self) {
        self.working.abort();
    }
}

/// Ends when it is dropped, together with everything that it has open.
struct Running {
    neopi: NeoPi,
    _gate: Gate,
    /// Empty. A project's settings would count in any other folder.
    _folder: TempDir,
}

impl Running {
    async fn start(setup: &Setup) -> anyhow::Result<Running> {
        let folder = tempfile::tempdir().context("making an empty folder")?;
        let mut command = command(setup, &folder);
        let door = Gate::enclose(command.as_std_mut(), setup.model_at_home.clone())?;
        // NeoPi asks this one first, and would also fill it from the person's files.
        command.env("PI_PROXY", format!("http://{}", door.address()));
        let mut neopi = NeoPi::run(command, SETTINGS).map_err(|why| {
            let system = why.downcast_ref::<io::Error>().map(io::Error::kind);
            match system == Some(io::ErrorKind::NotFound) {
                true => why,
                false => why.context(NO_NETWORK),
            }
        })?;
        let gate = door.open().await?;
        greet(&mut neopi).await?;
        Ok(Running {
            neopi,
            _gate: gate,
            _folder: folder,
        })
    }
}

/// Where a program without a folder in its name is.
fn find_program(program: &Path) -> PathBuf {
    let folders = env::var_os("PATH").unwrap_or_default();
    let mut places = env::split_paths(&folders).map(|it| it.join(program));
    let is_program = |it: &PathBuf| it.is_file() && access(it, Access::EXEC_OK).is_ok();
    let found = places.find(is_program);
    found.unwrap_or_else(|| program.to_owned())
}

fn command(setup: &Setup, folder: &TempDir) -> Command {
    let mut command = Command::new(find_program(&setup.program));
    command.arg(format!("--tools={}", TOOLS.join(",")));
    command.args(["--approval-mode", "yolo", "--no-session"]);
    if let Some(config) = &setup.role_config {
        command.arg("--config").arg(config);
    }
    if let Some(model) = &setup.model {
        command.args(["--model", model]);
    }
    command.args(["--thinking", &setup.thinking]);
    command.args(["--system-prompt", INSTRUCTIONS]);
    command.current_dir(folder.path());

    // It finds no other program, so a page cannot make it start or install one.
    command.env("PATH", folder.path());
    // NeoPi fills what is empty from the person's files. With a real token it would sign in as the
    // person to read pages of GitHub.
    command.env("GITHUB_TOKEN", "none").env("GH_TOKEN", "none");
    command
}

async fn work_off(
    setup: Setup,
    mut given: mpsc::UnboundedReceiver<Job>,
    tell: impl Fn(News) + Send + Sync,
) {
    let mut running = None;
    // What a new process has to be told, because it was not there.
    let mut earlier = String::new();
    for number in 1.. {
        let next = match running {
            None => given.recv().await,
            Some(_) => match timeout(IDLE, given.recv()).await {
                Ok(next) => next,
                Err(_) => {
                    running = None;
                    continue;
                }
            },
        };
        let Some(mut job) = next else {
            return;
        };
        let task = job.task.clone();
        if running.is_none() && !earlier.is_empty() {
            job.task = format!("{earlier}\nYour new job:\n\n{task}");
        }

        let ended = match begin(&setup, &mut running).await {
            Ok(neopi) => work(neopi, number, &job, &tell).await,
            Err(why) => Err(why.into()),
        };
        let (outcome, report) = match ended {
            Ok(report) => (Outcome::Finished, report),
            Err(Failure { outcome, why }) => {
                // It may still be busy with this job, or gone.
                running = None;
                (outcome, why)
            }
        };
        earlier += &format!("An earlier job of yours:\n\n{task}\n\nYour report:\n\n{report}\n\n");
        tell(News::Ended { outcome, report });
    }
}

async fn begin<'a>(
    setup: &Setup,
    running: &'a mut Option<Running>,
) -> anyhow::Result<&'a mut NeoPi> {
    let started = match running.take() {
        Some(running) => running,
        None => timeout(TO_START, Running::start(setup))
            .await
            .context("NeoPi does not start")??,
    };
    Ok(&mut running.insert(started).neopi)
}
