//! Where GRUVE and a pre-migration installation keep their settings.
//! This is compiled into the bar, Number One and OpenRouter. Match core/paths.py.
use std::path::{Path, PathBuf};

pub fn settings(home: &Path) -> PathBuf {
    let old = home.join("bnuuy-stt");
    let current = home.join("gruve");
    if !old.is_dir() || (old.is_symlink() && old.canonicalize().ok() == current.canonicalize().ok()) {
        return current;
    }
    let populated = |root: &Path| {
        ["keys", "presets", "config.toml", "active-preset", "input-methods"]
            .iter()
            .any(|name| root.join(name).symlink_metadata().is_ok())
    };
    if populated(&current) && !populated(&old) {
        current
    } else {
        old
    }
}
