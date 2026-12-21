//! Where a run's files go: never inside the source code (Python: `edots/core/paths.py`).
//!
//! `EDOTS_OUTPUT` when set (GitHub's runner: `scripts/github/ci_run.sh` points it at the checkout's `output/`, which
//! it encrypts), else the user's data folder: `%LOCALAPPDATA%\eDots\output` on Windows, `~/.local/share/eDots/output`
//! on Linux, `~/Library/Application Support/eDots/output` on a Mac.

use std::path::PathBuf;

use anyhow::Result;

pub fn output_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("EDOTS_OUTPUT").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    let new = data_dir().join("eDots").join("output");
    // the folder's name before 21 Dec 2026: its output moves over once, the first time a run needs it
    let old = data_dir().join("Ultron").join("output");
    if !new.exists() && old.is_dir() {
        let _ = std::fs::create_dir_all(data_dir().join("eDots"));
        if std::fs::rename(&old, &new).is_err() {
            return old;
        }
    }
    new
}

fn data_dir() -> PathBuf {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        var("LOCALAPPDATA").unwrap_or_else(|| PathBuf::from("."))
    } else if cfg!(target_os = "macos") {
        var("HOME")
            .map(|h| h.join("Library/Application Support"))
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|h| h.join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// `output/<bot>/`, made on demand.
pub fn output_dir(bot: &str) -> Result<PathBuf> {
    let dir = output_root().join(bot);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
