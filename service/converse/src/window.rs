//! Targeted i3 operations for orders about the window at the beginning of a turn.

use std::process::Command;

use anyhow::{Context, ensure};
use gruve_desk::X11Desk;
use serde_json::Value;

#[derive(Clone, Copy, clap::Subcommand)]
pub enum Operation {
    Status,
    Fullscreen,
    Restore,
    /// Move this window to a numbered i3 workspace without changing the view.
    Workspace {
        #[arg(value_parser = clap::value_parser!(u8).range(1..=99))]
        number: u8,
    },
}

#[derive(Debug, PartialEq)]
struct Window {
    container: u64,
    fullscreen: bool,
    workspace: Option<i64>,
}

fn find(tree: &Value, xid: u32) -> Option<Window> {
    visit(tree, xid, None)
}

fn visit(tree: &Value, xid: u32, workspace: Option<i64>) -> Option<Window> {
    let workspace = if tree["type"] == "workspace" {
        tree["num"].as_i64()
    } else {
        workspace
    };
    if tree["window"].as_u64() == Some(xid.into()) {
        return Some(Window {
            container: tree["id"].as_u64()?,
            fullscreen: tree["fullscreen_mode"].as_u64()? != 0,
            workspace,
        });
    }
    ["nodes", "floating_nodes"]
        .into_iter()
        .filter_map(|name| tree[name].as_array())
        .flatten()
        .find_map(|child| visit(child, xid, workspace))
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

fn change(xid: u32, pid: u32, before: &Window, action: &str) -> anyhow::Result<Window> {
    // Both ids must still match at the instant i3 performs the action.
    let command = format!("[con_id={} id={xid}] {action}", before.container);
    let reply = i3(&["-t", "command", &command])?;
    ensure!(reply[0]["success"] == true, "i3 refused the change");
    let after = inspect(xid, pid)?;
    ensure!(
        after.container == before.container,
        "the original container changed"
    );
    Ok(after)
}

pub fn apply(xid: u32, pid: u32, operation: Operation) -> anyhow::Result<()> {
    let before = inspect(xid, pid)?;
    let desired = match operation {
        Operation::Status => before.fullscreen,
        Operation::Fullscreen => true,
        Operation::Restore => false,
        Operation::Workspace { number } => {
            let target = Some(i64::from(number));
            if before.workspace != target {
                let action = format!("move container to workspace number {number}");
                let after = change(xid, pid, &before, &action)?;
                ensure!(
                    after.workspace == target,
                    "could not verify the destination workspace"
                );
            }
            println!("window {xid} owner {pid} workspace={number}");
            return Ok(());
        }
    };
    if before.fullscreen != desired {
        let action = if desired {
            "fullscreen enable"
        } else {
            "fullscreen disable"
        };
        let after = change(xid, pid, &before, action)?;
        ensure!(
            after.fullscreen == desired,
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
            "floating_nodes": [{"type":"workspace", "num":3, "nodes": [{"window": 8, "id": 9, "fullscreen_mode": 2}]}]});
        assert_eq!(
            find(&tree, 8),
            Some(Window {
                container: 9,
                fullscreen: true,
                workspace: Some(3)
            })
        );
        assert_eq!(
            find(&tree, 5),
            Some(Window {
                container: 7,
                fullscreen: false,
                workspace: None
            })
        );
        assert_eq!(find(&tree, 10), None);
        assert_eq!(find(&json!({"window":8,"id":9}), 8), None);
    }
}
