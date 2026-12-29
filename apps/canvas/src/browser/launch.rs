//! Starts the browser program with the pipe as its only door.
//!
//! A browser started with `--remote-debugging-pipe` reads commands from descriptor 3 and writes to descriptor 4. The
//! standard library hands a child only 0, 1 and 2, so a shell line moves them: what this process writes becomes 3, what
//! it reads becomes 4, and whatever the program or a wrapper around it prints goes nowhere: it cannot be taken for the
//! protocol, and a browser's own chatter, which may name the addresses it visits, is in no output of the canvas.

use std::path::Path;
use std::process::Stdio;

use anyhow::Context;
use tokio::process::{Child, Command};

use super::cdp::Session;
use super::{DENSITY, SIZE, keep};

/// Moves the pipe to where the browser expects it, and then becomes the browser, so that its process is this child.
const HAND_OVER: &str = r#"exec "$@" 3<&0 4>&1 0</dev/null 1>&2"#;

/// What the browser is started with: nothing kept, nothing shown, nothing heard, and no question to the person.
pub fn arguments(profile: &Path) -> Vec<String> {
    let mut arguments = vec![
        "--remote-debugging-pipe".to_owned(),
        format!("--user-data-dir={}", profile.display()),
        "--headless=new".to_owned(),
        "--mute-audio".to_owned(),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        "--password-store=basic".to_owned(),
        format!("--window-size={},{}", SIZE[0], SIZE[1]),
        // The live pictures of a page in hands are as large as the browser draws, whatever the page is laid out as.
        // Without this they are one pixel per point, and soft when the page fills a window.
        format!("--force-device-scale-factor={DENSITY}"),
    ];
    arguments.extend(keep::flags());
    arguments.push("about:blank".to_owned());
    arguments
}

/// Starts the browser on a profile folder that exists.
pub fn start(program: &Path, profile: &Path) -> anyhow::Result<(Session, Child)> {
    spawn(program, &arguments(profile))
}

/// Starts any program that speaks the protocol on descriptors 3 and 4. It ends when this end of the pipe closes, and is
/// killed if the child is dropped before that.
pub fn spawn(program: &Path, arguments: &[String]) -> anyhow::Result<(Session, Child)> {
    let mut child = Command::new("sh")
        .args(["-c", HAND_OVER, "sh"])
        .arg(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start {}", program.display()))?;
    let to = child.stdin.take().context("no way to the browser")?;
    let from = child.stdout.take().context("no way back from the browser")?;
    Ok((Session::over(from, to), child))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Prints where a wrapper would, reads the one command a test sends, answers it where a browser does, and stays
    /// until the pipe closes.
    const STAND_IN: &str = r#"echo "A wrapper says hello"; dd bs=1 count=$1 <&3 >/dev/null 2>&1; printf '{"id":1,"result":{"product":"Stand-in"}}\000' >&4; cat <&3 >/dev/null"#;

    #[tokio::test]
    async fn what_the_program_prints_is_not_taken_for_the_protocol() {
        let asked = json!({"id": 1, "method": "Browser.getVersion", "params": {}}).to_string().len() + 1;
        let arguments = ["-c".to_owned(), STAND_IN.to_owned(), "sh".to_owned(), asked.to_string()];
        let (session, mut child) = spawn(Path::new("sh"), &arguments).unwrap();
        let version = session.call("Browser.getVersion", json!({})).await.unwrap();
        assert_eq!(version["product"], "Stand-in");
        // It leaves by itself when nothing is written to it any more.
        session.close();
        let left = tokio::time::timeout(super::super::cdp::PATIENCE, child.wait()).await;
        assert!(left.unwrap().unwrap().success());
    }

    #[test]
    fn the_browser_gets_no_port_and_no_folder_of_the_person() {
        let arguments = arguments(Path::new("/tmp/fresh"));
        assert!(arguments.contains(&"--remote-debugging-pipe".to_owned()));
        assert!(arguments.contains(&"--user-data-dir=/tmp/fresh".to_owned()));
        assert!(arguments.iter().all(|a| !a.starts_with("--remote-debugging-port")));
        assert!(arguments.contains(&"--force-device-scale-factor=2".to_owned()));
        assert_eq!(arguments.last().map(String::as_str), Some("about:blank"));
    }
}
