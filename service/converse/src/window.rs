//! Targeted i3 operations for orders about the window at the beginning of a turn.

use std::process::Command;

use anyhow::{Context, ensure};
use gruve_desk::X11Desk;
use serde_json::Value;

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Operation {
    Status,
    Fullscreen,
    Restore,
}

#[derive(Debug, PartialEq)]
struct Window {
    container: u64,
    fullscreen: bool,
}

fn find(tree: &Value, xid: u32) -> Option<Window> {
    if tree["window"].as_u64() == Some(xid.into()) {
        return Some(Window {
            container: tree["id"].as_u64()?,
            fullscreen: tree["fullscreen_mode"].as_u64()? != 0,
        });
    }
    ["nodes", "floating_nodes"]
        .into_iter()
        .filter_map(|name| tree[name].as_array())
        .flatten()
        .find_map(|child| find(child, xid))
}

fn i3(args: &[&str]) -> anyhow::Result<Value> {
    let output = Command::new("i3-msg")
        .arg("-r")
        .args(args)
        .output()
        .context("running i3-msg")?;
    ensure!(output.status.success(), "i3-msg failed ({})", output.status);
    serde_json::from_slice(&output.stdout).context("reading i3's reply")
}

fn inspect(xid: u32, pid: u32) -> anyhow::Result<Window> {
    let tree = i3(&["-t", "get_tree"])?;
    let window = find(&tree, xid).context("original window no longer in i3")?;
    let display = std::env::var("DISPLAY").context("no X11 display")?;
    ensure!(
        X11Desk::owner(&display, xid)? == Some(pid),
        "original window owner changed or unknown"
    );
    Ok(window)
}

pub fn apply(xid: u32, pid: u32, operation: Operation) -> anyhow::Result<()> {
    let before = inspect(xid, pid)?;
    let desired = match operation {
        Operation::Status => before.fullscreen,
        Operation::Fullscreen => true,
        Operation::Restore => false,
    };
    if before.fullscreen != desired {
        // Both ids must still match at the instant i3 performs the action.
        let change = if desired { "enable" } else { "disable" };
        let command = format!("[con_id={} id={xid}] fullscreen {change}", before.container);
        let reply = i3(&["-t", "command", &command])?;
        ensure!(reply[0]["success"] == true, "i3 refused the change");
        let after = inspect(xid, pid)?;
        ensure!(
            after.container == before.container && after.fullscreen == desired,
            "could not verify the change on the original window"
        );
    }
    println!("window {xid} owner {pid} fullscreen={desired}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_original_even_if_floating_and_focus_has_moved() {
        let tree = json!({"nodes": [{"window": 5, "id": 7, "fullscreen_mode": 0, "focused": true}],
            "floating_nodes": [{"nodes": [{"window": 8, "id": 9, "fullscreen_mode": 2}]}]});
        assert_eq!(
            find(&tree, 8),
            Some(Window {
                container: 9,
                fullscreen: true
            })
        );
        assert_eq!(
            find(&tree, 5),
            Some(Window {
                container: 7,
                fullscreen: false
            })
        );
        assert_eq!(find(&tree, 10), None);
        assert_eq!(find(&json!({"window":8,"id":9}), 8), None);
    }
}
