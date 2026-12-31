//! Where GRUVE and a pre-migration installation keep their settings.
//! This is compiled into the bar, Number One and OpenRouter. Match core/paths.py.
use std::path::{Path, PathBuf};

pub fn settings(home: &Path) -> std::io::Result<PathBuf> {
    let old = home.join("bnuuy-stt");
    let current = home.join("gruve");
    if !old.is_dir() || (current.is_dir() && old.canonicalize()? == current.canonicalize()?) {
        return Ok(current);
    }
    let populated = |root: &Path| {
        [
            "keys",
            "presets",
            "config.toml",
            "active-preset",
            "input-methods",
        ]
        .iter()
        .any(|name| root.join(name).symlink_metadata().is_ok())
    };
    match (populated(&old), populated(&current)) {
        (true, true) => Err(std::io::Error::other(
            "two dictation settings folders found, run gruve migrate to check for conflicts",
        )),
        (false, true) => Ok(current),
        _ => Ok(old),
    }
}
