//! The real command in a home of its own, where neither NeoPi nor PipeWire exists.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use tempfile::TempDir;

const SETTINGS: &str = "[converse]\nenabled = true\nmodel = \"some/model\"\nthinking = \"low\"\n";

struct Home {
    folder: TempDir,
}

impl Home {
    fn new() -> Home {
        let folder = tempfile::tempdir().unwrap();
        for name in ["config/gruve", "run"] {
            fs::create_dir_all(folder.path().join(name)).unwrap();
        }
        Home { folder }
    }

    fn with_settings() -> Home {
        let home = Home::new();
        let path = home.folder.path().join("config/gruve/config.toml");
        fs::write(path, SETTINGS).unwrap();
        home
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_gruve-converse"));
        command
            .args(arguments)
            .env_clear()
            .env("HOME", self.folder.path())
            .env("PATH", self.folder.path())
            .env("XDG_CONFIG_HOME", self.folder.path().join("config"))
            .env("XDG_STATE_HOME", self.folder.path().join("state"))
            .env("XDG_RUNTIME_DIR", self.folder.path().join("run"));
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    fn read(&self, arguments: &[&str]) -> String {
        let output = self.run(arguments);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn complaint(&self, arguments: &[&str]) -> String {
        let output = self.run(arguments);
        assert!(!output.status.success(), "{arguments:?}: {output:?}");
        String::from_utf8(output.stderr).unwrap()
    }

    /// Returns once orders can be given.
    fn switch_on(&self) -> Service {
        self.start(&["on"])
    }

    fn start(&self, args: &[&str]) -> Service {
        let mut child = self
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut first = String::new();
        output.read_line(&mut first).unwrap();
        assert!(first.starts_with("Conversations are on."), "{first}");
        Service {
            child,
            _output: output,
        }
    }
}

struct Service {
    child: Child,
    /// Kept open, because the service still writes to it.
    _output: BufReader<std::process::ChildStdout>,
}

impl Service {
    fn wait(mut self) {
        assert!(self.child.wait().unwrap().success());
    }
}

/// A failed test must not leave its service behind.
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn nothing_runs_until_it_is_set_up() {
    let home = Home::new();
    let why = home.complaint(&["on"]);
    assert!(why.contains("model = "), "{why}");
    assert!(!home.folder.path().join("state").exists());

    let why = home.complaint(&["status"]);
    assert!(why.contains("Conversations are off."), "{why}");
}

#[test]
fn a_settings_conflict_never_disables_stop() {
    let home = Home::with_settings();
    let service = home.switch_on();
    let other = home.folder.path().join("config/bnuuy-stt");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("config.toml"), SETTINGS).unwrap();
    home.read(&["status"]);
    home.read(&["stop"]);
    home.read(&["off"]);
    service.wait();
    assert!(home.complaint(&["on"]).contains("two dictation settings"));
}

#[test]
fn only_one_service_runs() {
    let home = Home::with_settings();
    let service = home.switch_on();
    let why = home.complaint(&["on"]);
    assert!(why.contains("already on"), "{why}");

    // The first one is unharmed.
    let status = home.read(&["status"]);
    assert!(status.contains("Nothing is going on."), "{status}");
    home.read(&["off"]);
    service.wait();
}

#[test]
fn profiles_have_private_controls_and_history_but_share_the_lock() {
    let home = Home::with_settings();
    assert!(
        home.complaint(&["--profile", "../elsewhere", "on"])
            .contains("profile must")
    );
    assert!(
        home.complaint(&["--profile", "trial", "on"])
            .contains("model = ")
    );
    let config = home.folder.path().join("config/gruve/converse");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("trial.toml"), SETTINGS).unwrap();

    let trial = home.start(&["--profile", "trial", "on"]);
    assert!(home.complaint(&["off"]).contains("Conversations are off"));
    assert!(home.complaint(&["on"]).contains("already on"));
    assert!(home.complaint(&["check", "5"]).contains("already on"));
    assert!(
        home.read(&["--profile", "trial", "status"])
            .contains("Nothing is going on")
    );
    assert!(
        home.folder
            .path()
            .join("state/gruve/converse/profiles/trial/starts")
            .is_dir()
    );
    assert_eq!(
        fs::read_dir(home.folder.path().join("state/gruve/converse/starts"))
            .unwrap()
            .count(),
        0
    );
    home.read(&["--profile", "trial", "off"]);
    trial.wait();

    let default = home.switch_on();
    assert!(
        home.complaint(&["--profile", "trial", "off"])
            .contains("Conversations are off")
    );
    assert!(
        home.complaint(&["--profile", "trial", "on"])
            .contains("already on")
    );
    assert!(home.read(&["status"]).contains("Nothing is going on"));
    home.read(&["off"]);
    default.wait();
}

#[test]
fn a_file_in_the_place_of_the_socket_is_left_alone() {
    let home = Home::with_settings();
    let place = home.folder.path().join("run/gruve/converse.sock");
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    fs::write(&place, "mine").unwrap();
    let why = home.complaint(&["on"]);
    assert!(why.contains("not a socket"), "{why}");
    assert_eq!(fs::read(&place).unwrap(), b"mine");
}

#[test]
fn an_order_that_fails_is_kept_even_after_a_restart() {
    let home = Home::with_settings();
    let service = home.switch_on();
    let story = home.read(&["say", "Is", "the", "library", "open?"]);
    assert!(story.contains("Kept as order 1."), "{story}");
    assert!(story.contains("You could not hear this sound"), "{story}");
    let kept = home.read(&["kept"]);
    assert!(kept.contains("  1  Is the library open?"), "{kept}");
    home.read(&["off"]);
    // Another one can start at once.
    let next = home.switch_on();
    service.wait();
    assert_eq!(home.read(&["kept", "list"]), kept);

    // Dropping it kills the service without a warning.
    drop(next);
    let last = home.switch_on();
    assert_eq!(home.read(&["kept"]), kept);
    let story = home.read(&["say", "And the museum?"]);
    assert!(story.contains("Kept as order 2."), "{story}");
    home.read(&["kept", "drop", "1"]);
    let kept = home.read(&["kept"]);
    assert!(!kept.contains("library"), "{kept}");
    assert!(kept.contains("  2  And the museum?"), "{kept}");
    home.read(&["off"]);
    last.wait();
}

#[test]
fn without_a_listener_the_talk_key_changes_nothing() {
    let home = Home::with_settings();
    let service = home.switch_on();
    assert_eq!(home.read(&["talk"]), "");
    let status = home.read(&["status"]);
    assert!(status.contains("GRUVE cannot hear you."), "{status}");
    home.read(&["off"]);
    service.wait();
}

#[test]
fn a_kept_order_can_be_given_up() {
    let home = Home::with_settings();
    let service = home.switch_on();
    home.read(&["say", "Is the library open?"]);
    home.read(&["kept", "drop", "1"]);
    assert_eq!(home.read(&["kept"]), "Nothing is kept.\n");
    for choice in ["drop", "send"] {
        let why = home.complaint(&["kept", choice, "1"]);
        assert!(why.contains("order 1"), "{why}");
    }
    home.read(&["off"]);
    service.wait();
}

#[test]
fn the_conversation_knows_when_somebody_dictates() {
    const LIMIT: Duration = Duration::from_secs(8);
    let home = Home::with_settings();
    let folder = home.folder.path().join("run/bnuuy-stt");
    fs::create_dir_all(&folder).unwrap();
    let dictation = UnixListener::bind(folder.join("control.sock")).unwrap();
    let service = home.switch_on();

    let (subscriptions, connections) = mpsc::channel();
    let listener = thread::spawn(move || {
        for _ in 0..2 {
            let (connection, _) = dictation.accept().unwrap();
            connection.set_read_timeout(Some(LIMIT)).unwrap();
            let mut asked = String::new();
            BufReader::new(&connection).read_line(&mut asked).unwrap();
            assert_eq!(asked, "{\"command\":\"subscribe\"}\n");
            subscriptions.send(connection).unwrap();
        }
    });
    let mut connection = connections.recv_timeout(LIMIT).unwrap();

    let mut events = home
        .command(&["events"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(events.stdout.take().unwrap()).lines();
    lines.next().unwrap().unwrap();
    let (updates, activity) = mpsc::channel();
    let subscriber = thread::spawn(move || {
        for line in lines {
            let line = line.unwrap();
            if line.contains("\"type\":\"dictation\"") {
                updates.send(line).unwrap();
            }
        }
    });
    let wait_for = |active: bool| {
        let wanted = format!("\"type\":\"dictation\",\"active\":{active}");
        let next = activity.recv_timeout(LIMIT).unwrap();
        assert!(next.contains(&wanted), "{next}");
    };

    let mut publish = |state: &str| {
        let status = format!("{{\"state\":\"{state}\",\"pipeline\":\"idle\",\"error\":null}}\n");
        connection.write_all(status.as_bytes()).unwrap();
    };
    publish("idle");
    publish("recording");
    wait_for(true);
    publish("idle");
    wait_for(false);
    publish("recording");
    wait_for(true);

    // Losing the subscription does not mean dictation stopped. The microphone
    // must stay paused until the replacement service explicitly reports idle.
    drop(connection);
    let mut replacement = connections.recv_timeout(LIMIT).unwrap();
    listener.join().unwrap();
    assert!(activity.try_recv().is_err());
    replacement
        .write_all(b"{\"state\":\"idle\",\"pipeline\":\"idle\",\"error\":null}\n")
        .unwrap();
    wait_for(false);

    home.read(&["off"]);
    service.wait();
    events.wait().unwrap();
    subscriber.join().unwrap();
}

/// Sessions as a profile has them today, before any index was written.
fn leave_sessions(home: &Home) -> std::path::PathBuf {
    let start = home
        .folder
        .path()
        .join("state/gruve/converse/starts/2026-12-28T02-15-31");
    let sessions = start.join("session");
    fs::create_dir_all(&sessions).unwrap();
    let order = "[gruve order 1]\\nbegan: typed\\nwords: required\\n\\nWhere is the tax form?\\n\\nAs heard: x\\n";
    let entry = format!(
        "{{\"type\":\"message\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"{order}\"}}]}}}}\n"
    );
    let first = sessions.join("2026-12-28T02-15-33-518Z_0000-first.jsonl");
    fs::write(&first, entry).unwrap();
    let second = sessions.join("2026-12-30T20-30-51-002Z_0000-second.jsonl");
    fs::write(&second, "").unwrap();
    fs::write(sessions.join("current"), second.to_str().unwrap()).unwrap();
    start
}

#[test]
fn conversations_are_listed_with_a_terminal_command_even_while_the_service_is_off() {
    let home = Home::with_settings();
    assert!(
        home.read(&["conversations"])
            .contains("There is no conversation yet.")
    );
    let start = leave_sessions(&home);

    let list = home.read(&["conversations"]);
    assert!(list.contains("The voice service is off."), "{list}");
    assert!(list.contains("Where is the tax form?"), "{list}");
    assert!(list.contains("Number One  0000-first"), "{list}");
    let command = format!(
        "npi-nightly --resume '{}'",
        start
            .join("session/2026-12-28T02-15-33-518Z_0000-first.jsonl")
            .display()
    );
    assert!(list.contains(&command), "{list}");
    // Listing writes nothing.
    assert!(!start.join("conversations.json").exists());

    let json: serde_json::Value =
        serde_json::from_str(&home.read(&["conversations", "--json"])).unwrap();
    assert_eq!(json[0]["open"], true);
    assert_eq!(json[0]["number_one"]["id"], "0000-second");
    assert_eq!(json[1]["title"], "Where is the tax form?");

    let why = home.complaint(&["conversations", "open", "tax"]);
    assert!(why.contains("The voice service is off."), "{why}");
}

#[test]
fn a_conversation_is_renamed_and_opened_from_the_command_line() {
    let home = Home::with_settings();
    leave_sessions(&home);
    let service = home.switch_on();

    let list = home.read(&["conversations"]);
    assert!(list.contains("● is the open conversation."), "{list}");
    assert!(list.contains("The voice service has it open."), "{list}");
    let renamed = home.read(&["conversations", "rename", "tax", "Taxes", "2026"]);
    assert!(renamed.contains("is called “Taxes 2026” now."), "{renamed}");
    let why = home.complaint(&["conversations", "open", "nothing like it"]);
    assert!(
        why.contains("No conversation has “nothing like it”"),
        "{why}"
    );

    let opened = home.read(&["conversations", "open", "taxes"]);
    assert!(opened.contains("“Taxes 2026” is open."), "{opened}");
    let status = home.read(&["status"]);
    assert!(status.contains("· Taxes 2026"), "{status}");
    let json: serde_json::Value =
        serde_json::from_str(&home.read(&["conversations", "--json"])).unwrap();
    assert_eq!(json[0]["title"], "Taxes 2026");
    assert_eq!(json[0]["open"], true);

    // "Fresh" leaves it for a new one, and it stays in the list.
    home.read(&["fresh"]);
    let json: serde_json::Value =
        serde_json::from_str(&home.read(&["conversations", "--json"])).unwrap();
    assert_eq!(json[0]["open"], true);
    assert_ne!(json[0]["title"], "Taxes 2026");
    assert!(
        json.as_array()
            .unwrap()
            .iter()
            .any(|it| it["title"] == "Taxes 2026")
    );

    home.read(&["off"]);
    service.wait();
    // After the service has ended, the one that was open last is still marked.
    let json: serde_json::Value =
        serde_json::from_str(&home.read(&["conversations", "--json"])).unwrap();
    assert_eq!(json[0]["open"], true);
    assert_ne!(json[0]["title"], "Taxes 2026");
}
