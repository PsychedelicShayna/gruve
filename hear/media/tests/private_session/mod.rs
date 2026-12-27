//! A D-Bus, and if needed a PipeWire, that belong to one test. The program under test only gets
//! to know these, so no test can touch the players or the sound of the person who runs it.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=SOCKET</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#;

/// A PipeWire with one output that leads nowhere.
const PIPEWIRE_CONFIG: &str = r#"
context.properties = { core.daemon = true core.name = pipewire-0 }
context.spa-libs = {
  audio.convert.* = audioconvert/libspa-audioconvert
  support.* = support/libspa-support
}
context.modules = [
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-metadata }
  { name = libpipewire-module-spa-node-factory }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-access }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-link-factory }
  { name = libpipewire-module-session-manager }
]
context.objects = [
  {
    factory = adapter
    args = {
      factory.name = support.null-audio-sink
      node.name = nowhere
      media.class = Audio/Sink
      audio.position = [ FL FR ]
      object.linger = true
    }
  }
]"#;

/// Keeps WirePlumber away from the devices of the computer.
const WIREPLUMBER_CONFIG: &str = "wireplumber.profiles = { main = {
  hardware.audio = disabled
  hardware.bluetooth = disabled
  hardware.video-capture = disabled
  support.dbus = disabled
  support.reserve-device = disabled
} }";

/// Kills its process when the test is over, however it ends.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn wait_for(what: &str, mut is_there: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_there() {
        assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

pub struct Session {
    pub folder: TempDir,
}

#[allow(dead_code)]
impl Session {
    pub fn new() -> Session {
        let folder = tempfile::tempdir().unwrap();
        Session { folder }
    }

    /// A command that knows no bus, display or PipeWire but those of this test.
    pub fn command(&self, program: &str) -> Command {
        let folder = self.folder.path();
        let mut command = Command::new(program);
        command
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("PIPEWIRE_REMOTE")
            .env("PIPEWIRE_DEBUG", "0")
            .env("WIREPLUMBER_DEBUG", "0")
            .env("DBUS_SESSION_BUS_ADDRESS", self.bus_address())
            .env("PIPEWIRE_RUNTIME_DIR", folder)
            .env("XDG_RUNTIME_DIR", folder)
            .env("XDG_CONFIG_HOME", folder.join("config"))
            .env("XDG_STATE_HOME", folder.join("state"));
        command
    }

    /// Its input stays open, because an older `pw-cat` ends with its input.
    pub fn start(&self, mut command: Command) -> Running {
        Running(command.stdin(Stdio::piped()).spawn().unwrap())
    }

    fn bus_socket(&self) -> String {
        self.path("bus").to_str().unwrap().to_owned()
    }

    pub fn path(&self, name: &str) -> std::path::PathBuf {
        Path::new(self.folder.path()).join(name)
    }

    pub fn bus_address(&self) -> String {
        format!("unix:path={}", self.bus_socket())
    }

    pub fn start_bus(&self) -> Running {
        let config = self.path("bus.conf");
        fs::write(&config, BUS_CONFIG.replace("SOCKET", &self.bus_socket())).unwrap();

        let mut command = self.command("dbus-daemon");
        command.arg("--nofork").arg("--config-file").arg(config);
        let bus = self.start(command);
        wait_for("bus", || self.path("bus").exists());
        bus
    }

    /// PipeWire, and WirePlumber, which connects streams to the output.
    pub fn start_pipewire(&self) -> [Running; 2] {
        let config = self.path("pipewire.conf");
        fs::write(&config, PIPEWIRE_CONFIG).unwrap();
        let fragments = self.path("config/wireplumber/wireplumber.conf.d");
        fs::create_dir_all(&fragments).unwrap();
        fs::write(fragments.join("no-devices.conf"), WIREPLUMBER_CONFIG).unwrap();

        // One that was killed leaves its socket behind, and nobody listens there.
        let _ = fs::remove_file(self.path("pipewire-0"));
        let mut command = self.command("pipewire");
        command.arg("-c").arg(config);
        let pipewire = self.start(command);
        wait_for("PipeWire", || self.path("pipewire-0").exists());
        [self.start(self.command("wireplumber")), pipewire]
    }

    pub fn start_media(&self) -> Program {
        self.media_with_args(&[])
    }

    pub fn media_with_args(&self, args: &[&str]) -> Program {
        let mut child = self
            .command(env!("CARGO_BIN_EXE_gruve-media"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (sender, events) = channel();
        thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        Program {
            input,
            events,
            child: Running(child),
        }
    }
}

/// The trial program of the crate.
#[allow(dead_code)]
pub struct Program {
    input: Option<ChildStdin>,
    pub events: Receiver<String>,
    child: Running,
}

#[allow(dead_code)]
impl Program {
    pub fn tell(&self, order: &str) {
        writeln!(self.input.as_ref().unwrap(), "{order}").unwrap();
    }

    /// Lets it end by itself, and returns how long that took.
    pub fn end(mut self) -> Duration {
        let start = Instant::now();
        self.input = None;
        assert!(self.child.0.wait().unwrap().success());
        start.elapsed()
    }
}
