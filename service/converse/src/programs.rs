//! Finds the other programs of GRUVE.

use std::env;
use std::path::PathBuf;

/// The one beside this program, so that both are from the same build. Otherwise the one in `PATH`.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let beside = env::current_exe().map(|own| own.with_file_name(name)).ok();
    let path = env::var_os("PATH").unwrap_or_default();
    let in_path = env::split_paths(&path).map(|folder| folder.join(name));
    beside.into_iter().chain(in_path).find(|it| it.is_file())
}
