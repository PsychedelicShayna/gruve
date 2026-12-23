//! A private network in which provider names resolve to the stand-in.
//!
//! The engines run unmodified: they look up the real host name, connect to port 443 and verify
//! a certificate. The namespace has no route out, so a benchmark can never reach a provider.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::Result;

/// Prefix that re-runs this program with its own users, network and mounts.
pub fn isolated(program: &Path) -> Command {
    let mut command = Command::new("unshare");
    command.args(["--map-root-user", "--net", "--mount"]).arg(program);
    command
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let output = Command::new(program).args(args).stdin(Stdio::null()).output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(format!("{program} {}: {}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim()).into());
    }
    Ok(())
}

/// Shape loopback so that TCP itself pays for distance: handshakes, slow start and round trips.
pub fn shape(host: &str, rtt_ms: f64, mbit: u32, scratch: &Path) -> Result<()> {
    run("ip", &["link", "set", "lo", "up", "mtu", "1500"])?;
    let delay = format!("{:.3}ms", rtt_ms / 2.0);
    let rate = format!("{mbit}mbit");
    run("tc", &["qdisc", "add", "dev", "lo", "root", "netem", "limit", "100000", "delay", &delay, "rate", &rate])?;

    let hosts = scratch.join("hosts");
    fs::write(&hosts, format!("127.0.0.1 localhost {host}\n"))?;
    run("mount", &["--bind", hosts.to_str().ok_or("scratch path is not UTF-8")?, "/etc/hosts"])?;
    // These name services would answer from outside the namespace.
    for service in ["/var/run/nscd", "/run/systemd/resolve"] {
        if Path::new(service).exists() {
            run("mount", &["-t", "tmpfs", "tmpfs", service])?;
        }
    }
    Ok(())
}
