use std::{
    env,
    path::{Path, PathBuf},
};

pub fn data_dir() -> PathBuf {
    if let Some(path) = nonempty_env("GRUVE_LISTENER_HOME") {
        return path;
    }
    if let Some(path) = nonempty_env("XDG_DATA_HOME") {
        return path.join("gruve/listener");
    }
    home_dir().join(".local/share/gruve/listener")
}

pub fn default_config_path() -> PathBuf {
    data_dir().join("listener.toml")
}

pub fn default_models_dir() -> PathBuf {
    data_dir().join("models")
}

pub fn default_socket_path() -> PathBuf {
    data_dir().join("listener.sock")
}

pub fn default_output_sink() -> String {
    format!("unix:{}", default_socket_path().display())
}

pub fn expand_path(value: &str) -> PathBuf {
    let expanded = value.replace("{data}", &data_dir().display().to_string());
    if expanded == "~" {
        return home_dir();
    }
    if let Some(rest) = expanded.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(expanded)
}

pub fn expand_output_spec(spec: &str) -> String {
    if let Some(path) = spec.strip_prefix("unix:") {
        return format!("unix:{}", expand_path(path).display());
    }
    spec.to_string()
}

fn nonempty_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn home_dir() -> PathBuf {
    nonempty_env("HOME").unwrap_or_else(|| Path::new(".").to_path_buf())
}
