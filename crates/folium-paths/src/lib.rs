//! Where Folium keeps its files and programs on each system.
use anyhow::{Context, Result};
use std::{
    env::{self, consts::EXE_SUFFIX},
    path::{Path, PathBuf},
    process::Command,
};

/// Models, runtimes and the license issuer's key, installed by an administrator. The path never
/// comes from a variable, which the user could point at a key of their own.
pub fn shared() -> PathBuf {
    if cfg!(target_os = "macos") {
        return "/Library/Application Support/Folium".into();
    }
    if cfg!(windows) {
        // Beside the program, under Program Files.
        let program = env::current_exe().unwrap_or_default();
        return program.parent().unwrap_or(Path::new("")).join("data");
    }
    "/usr/share/folium".into()
}

/// The user's own data.
pub fn user() -> Result<PathBuf> {
    if cfg!(windows) {
        let data = env::var_os("LOCALAPPDATA").context("LOCALAPPDATA がありません")?;
        return Ok(PathBuf::from(data).join("Folium"));
    }
    let home = env::home_dir().context("ホームディレクトリがありません")?;
    Ok(home.join(if cfg!(target_os = "macos") {
        "Library/Application Support/Folium"
    } else {
        ".local/share/folium"
    }))
}

/// A program that sees none of the user's environment.
pub fn isolated(program: PathBuf) -> Command {
    let mut path = program.into_os_string();
    path.push(EXE_SUFFIX);
    let mut command = Command::new(path);
    command.env_clear();
    // Windows cannot load its own libraries without this one.
    if let Some(root) = env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        command.env("SystemRoot", root);
    }
    command
}
