use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};

use crate::{
    cli::{OutputFormatArg, SystemdCommand, SystemdInstallArgs, SystemdUnitArgs},
    paths,
};

pub fn handle(action: SystemdCommand) -> Result<()> {
    match action {
        SystemdCommand::Install(args) => install(args),
        SystemdCommand::Uninstall(args) => uninstall(args),
        SystemdCommand::Start(args) => systemctl("start", &args.unit),
        SystemdCommand::Stop(args) => systemctl("stop", &args.unit),
        SystemdCommand::Restart(args) => systemctl("restart", &args.unit),
        SystemdCommand::Status(args) => systemctl("status", &args.unit),
        SystemdCommand::Print(args) => {
            print!("{}", unit_text(&args)?);
            Ok(())
        }
    }
}

fn install(args: SystemdInstallArgs) -> Result<()> {
    let path = unit_path(&args.unit, args.unit_path.as_deref())?;
    if path.exists() && !args.force {
        bail!(
            "not overwriting existing unit {}\n\nwhat happened:\n  systemd unit already exists\n\nwhat to do:\n  inspect it: systemctl --user cat {}\n  replace it: gruve-listen systemd install --force\n  use another path: gruve-listen systemd install --unit-path /tmp/gruve-listen.service",
            path.display(),
            args.unit
        );
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!("creating systemd user unit directory {}", parent.display())
        })?;
    }
    fs::create_dir_all(paths::data_dir()).with_context(|| {
        format!(
            "creating gruve-listen data directory {}",
            paths::data_dir().display()
        )
    })?;
    fs::write(&path, unit_text(&args)?)
        .with_context(|| format!("writing systemd user unit {}", path.display()))?;
    println!("installed {}", path.display());
    systemctl("daemon-reload", "")?;
    if args.enable {
        systemctl("enable", &args.unit)?;
    }
    if args.start {
        systemctl("start", &args.unit)?;
    }
    Ok(())
}

fn uninstall(args: SystemdUnitArgs) -> Result<()> {
    let path = unit_path(&args.unit, None)?;
    if !path.exists() {
        bail!(
            "unit file not found: {}\n\nwhat to do:\n  install it: gruve-listen systemd install\n  check status anyway: gruve-listen systemd status",
            path.display()
        );
    }
    fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    println!("removed {}", path.display());
    systemctl("daemon-reload", "")?;
    Ok(())
}

fn unit_text(args: &SystemdInstallArgs) -> Result<String> {
    let exe = env::current_exe().context("resolving current gruve-listen executable path")?;
    let cwd = absolute(&paths::expand_path(&paths::data_dir().to_string_lossy()))?;

    let mut argv = vec![
        exe.display().to_string(),
        "run".to_string(),
        "--source".to_string(),
        args.source.clone(),
        "--format".to_string(),
        match args.format {
            OutputFormatArg::Jsonl => "jsonl".to_string(),
            OutputFormatArg::Text => "text".to_string(),
        },
    ];
    // Without it the listener looks for its settings file itself, and does without one if there is none.
    if let Some(config) = &args.config {
        argv.push("--config".to_string());
        argv.push(absolute(config)?);
    }
    if let Some(models_dir) = &args.models_dir {
        argv.push("--models-dir".to_string());
        argv.push(absolute(models_dir)?);
    }
    if let Some(output) = &args.output {
        argv.push("--output".to_string());
        argv.push(output.clone());
    }

    let exec_start = argv
        .iter()
        .map(|arg| systemd_quote(arg))
        .collect::<Vec<_>>()
        .join(" ");

    // The service does not get these from the shell, and would look in another folder without them.
    let models = args.models_dir.is_none().then_some("GRUVE_LISTENER_MODELS");
    let environment = ["GRUVE_LISTENER_HOME", "XDG_DATA_HOME"]
        .into_iter()
        .chain(models)
        .filter_map(|name| Some((name, env::var(name).ok().filter(|value| !value.is_empty())?)))
        .map(|(name, value)| {
            let value = absolute(&paths::expand_path(&value))?;
            Ok(format!(
                "Environment={}\n",
                systemd_quote(&format!("{name}={value}"))
            ))
        })
        .collect::<Result<String>>()?;

    Ok(format!(
        "\
[Unit]
Description=gruve-listen local speech transcription daemon
After=graphical-session.target sound.target

[Service]
Type=simple
{environment}WorkingDirectory={cwd}
ExecStart={exec_start}
Restart=on-failure
RestartSec=2
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=default.target
",
        cwd = cwd, // systemd takes the rest of the line, and would keep quotes.
    ))
}

/// The service starts in another folder than this command.
fn absolute(path: &Path) -> Result<String> {
    let path =
        std::path::absolute(path).with_context(|| format!("resolving {}", path.display()))?;
    Ok(path.display().to_string())
}

fn unit_path(unit: &str, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    Ok(home_dir()?.join(".config/systemd/user").join(unit))
}

fn home_dir() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| anyhow::anyhow!("HOME is not set; cannot locate ~/.config/systemd/user"))
}

fn systemctl(action: &str, unit: &str) -> Result<()> {
    let mut cmd = Command::new("systemctl");
    cmd.arg("--user").arg(action);
    if !unit.is_empty() {
        cmd.arg(unit);
    }
    let status = cmd
        .status()
        .with_context(|| format!("running systemctl --user {action} {unit}"))?;
    if !status.success() {
        bail!(
            "systemctl --user {action} {unit} failed with status {status}\n\nwhat to do:\n  see logs: journalctl --user -u {unit} -e\n  reload units: systemctl --user daemon-reload\n  inspect unit: systemctl --user cat {unit}",
        );
    }
    Ok(())
}

fn systemd_quote(arg: &str) -> String {
    if arg
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || "/._:@%+=,-".contains(ch))
    {
        return arg.to_string();
    }
    format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Install {
        #[command(flatten)]
        args: SystemdInstallArgs,
    }

    fn unit(options: &[&str]) -> String {
        let install = Install::parse_from([&["install"], options].concat());
        unit_text(&install.args).unwrap()
    }

    #[test]
    fn names_a_settings_file_only_when_one_was_given() {
        // The listener fails when a file that it was told to read is missing.
        assert!(!unit(&[]).contains("--config"));
        assert!(unit(&["--config", "/a/b.toml"]).contains(" --config /a/b.toml"));
        let here = env::current_dir().unwrap().join("b.toml");
        let named = format!("--config {}", systemd_quote(&here.display().to_string()));
        assert!(unit(&["--config", "b.toml"]).contains(&named));
    }
}
