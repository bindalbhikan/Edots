//! Settings shared by every bot (Python: `ultron/workings/core/config.py`).
//!
//! Every setting is read from the environment: a GitHub secret or variable on the runner, the project's `.env`
//! locally ([`load_dotenv`] fills in what the environment does not already have). A blank value counts as unset,
//! because GitHub passes an unset repository variable as an empty string.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

const TRUE: [&str; 4] = ["1", "true", "yes", "on"];
const FALSE: [&str; 4] = ["0", "false", "no", "off"];

/// The project folder `.env` is read from: `ULTRON_ROOT`, else the nearest folder from the current one up that
/// holds `agent.toml`, else the current folder.
pub fn project_root() -> PathBuf {
    if let Some(root) = std::env::var_os("ULTRON_ROOT").filter(|v| !v.is_empty()) {
        let root = PathBuf::from(root);
        return root.canonicalize().unwrap_or(root);
    }
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    root_from(&here)
}

/// The nearest folder from `start` up that holds `agent.toml`, else `start`.
pub fn root_from(start: &Path) -> PathBuf {
    start
        .ancestors()
        .find(|dir| dir.join("agent.toml").is_file())
        .unwrap_or(start)
        .to_path_buf()
}

/// Loads `<root>/.env` without overriding variables already set. A missing file is fine.
pub fn load_dotenv(root: &Path) {
    let _ = dotenvy::from_path(root.join(".env"));
}

/// The setting, or `default` when it is missing or blank.
pub fn env(name: &str, default: &str) -> String {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => default.to_string(),
    }
}

/// A setting the run cannot go on without, such as a Drive id (never in this public repo).
pub fn required(name: &str) -> Result<String> {
    let value = env(name, "");
    if value.is_empty() {
        bail!("Setting {name} is missing: set it as a GitHub variable or in .env");
    }
    Ok(value)
}

/// The Drive folder AGENT WORK.
pub fn agent_work_id() -> Result<String> {
    required("AGENT_WORK_FOLDER_ID")
}

/// A yes/no setting. Anything that is not clearly yes or no keeps the default.
pub fn flag(name: &str, default: bool) -> bool {
    let value = env(name, "").to_lowercase();
    if TRUE.contains(&value.as_str()) {
        true
    } else if FALSE.contains(&value.as_str()) {
        false
    } else {
        default
    }
}

/// A whole number setting; a value that is not a number keeps the default.
pub fn num(name: &str, default: i64) -> i64 {
    env(name, "").parse().unwrap_or(default)
}

/// A comma-separated list, blanks dropped.
pub fn csv_list(name: &str, default: &str) -> Vec<String> {
    env(name, default)
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // each test uses its own variable names: tests run in parallel and share the process environment
    #[allow(unsafe_code)]
    fn set(name: &str, value: &str) {
        // SAFETY: test-only; every test touches only its own variable names
        unsafe { std::env::set_var(name, value) }
    }

    #[test]
    fn blank_is_unset() {
        set("ULTRON_T_BLANK", "   ");
        assert_eq!(env("ULTRON_T_BLANK", "x"), "x");
        assert!(required("ULTRON_T_BLANK").is_err());
    }

    #[test]
    fn flags_and_numbers() {
        set("ULTRON_T_FLAG", "Yes");
        set("ULTRON_T_ODD", "maybe");
        set("ULTRON_T_NUM", "12");
        set("ULTRON_T_BAD", "12a");
        assert!(flag("ULTRON_T_FLAG", false));
        assert!(flag("ULTRON_T_ODD", true));
        assert_eq!(num("ULTRON_T_NUM", 3), 12);
        assert_eq!(num("ULTRON_T_BAD", 3), 3);
    }

    #[test]
    fn lists() {
        set("ULTRON_T_LIST", " a, ,b ,c");
        assert_eq!(csv_list("ULTRON_T_LIST", ""), ["a", "b", "c"]);
        assert_eq!(csv_list("ULTRON_T_NONE", "x,y"), ["x", "y"]);
    }

    #[test]
    fn root_is_found_upwards() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("agent.toml"), "").expect("write");
        let deep = dir.path().join("a/b");
        std::fs::create_dir_all(&deep).expect("mkdir");
        assert_eq!(root_from(&deep), dir.path());
    }
}
