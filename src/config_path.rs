//! Where the editor keeps its per-user settings.
//!
//! One place for the platform rule, so the six settings stores cannot drift
//! apart: `%APPDATA%\smwe` on Windows, `~/Library/Application Support/smwe` on
//! macOS, `$XDG_CONFIG_HOME/smwe` (else `~/.config/smwe`) elsewhere. Reading
//! `$HOME` alone writes to a relative path on Windows, where `HOME` is unset.
//!
//! Older builds kept four of those stores in `$HOME` directly. [`read_path`]
//! still finds them there, so upgrading does not reset the user's settings.

use std::path::{Path, PathBuf};

/// Per-user config directory for editor settings.
pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    #[cfg(target_os = "macos")]
    let base = {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        home.join("Library").join("Application Support")
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        home.join(".config")
    });
    base.join("smwe")
}

/// Full path of a settings file inside [`config_dir`]. Always used for writes,
/// so saving migrates a legacy store out of `$HOME` by itself.
pub fn store_path(filename: &str) -> PathBuf {
    config_dir().join(filename)
}

/// Path to read a settings file from: [`store_path`] when it exists, else the
/// `$HOME/<filename>` older builds wrote, else [`store_path`] — so a store that
/// exists nowhere still reports the new location.
pub fn read_path(filename: &str) -> PathBuf {
    let current = store_path(filename);
    let legacy = legacy_home().map(|home| home.join(filename));
    select_existing(&current, legacy.as_deref())
}

/// `$HOME`, where builds before the config dir kept their stores. `None` on
/// Windows: `HOME` is unset there, so those builds wrote a bare relative
/// filename into the working directory and there is no stable place to read.
#[cfg(not(target_os = "windows"))]
fn legacy_home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from)
}

#[cfg(target_os = "windows")]
fn legacy_home() -> Option<PathBuf> {
    None
}

/// Write a settings file, creating the config dir first. The directory does not
/// exist on a fresh install and `std::fs::write` will not create it, so every
/// store must go through here or its first save silently fails.
pub fn write_store(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, contents)
}

/// Pick whichever of the two candidate locations already exists, preferring the
/// current one. Kept separate from [`read_path`] so the choice can be tested
/// without touching the process environment.
fn select_existing(current: &Path, legacy: Option<&Path>) -> PathBuf {
    if current.exists() {
        return current.to_path_buf();
    }
    match legacy {
        Some(legacy) if legacy.exists() => legacy.to_path_buf(),
        _ => current.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_path_is_absolute_and_under_the_config_dir() {
        let path = store_path("settings.json");
        assert!(path.is_absolute(), "store path must not depend on the working directory: {path:?}");
        assert!(path.starts_with(config_dir()), "{path:?} is not under {:?}", config_dir());
        assert_eq!(path.file_name().unwrap(), "settings.json");
    }

    /// A fresh install has no config dir, and the first save has to create it.
    #[test]
    fn write_store_creates_a_missing_config_dir() {
        let dir = std::env::temp_dir().join("smwe-test-write-store");
        std::fs::remove_dir_all(&dir).ok();
        let path = dir.join("nested").join("settings.json");
        assert!(!path.exists());

        write_store(&path, "{}").expect("write must create the parent directories");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// An upgrade must keep reading the settings an older build wrote into
    /// `$HOME`, and must start preferring the config dir once both exist.
    #[test]
    fn read_path_falls_back_to_the_legacy_home_store() {
        let dir = std::env::temp_dir();
        let current = dir.join("smwe-test-current.json");
        let legacy = dir.join("smwe-test-legacy.json");
        std::fs::write(&legacy, b"legacy").unwrap();

        // Only the legacy store exists: read it, so nothing resets on upgrade.
        assert_eq!(select_existing(&current, Some(&legacy)), legacy);

        // Both exist: the config dir wins.
        std::fs::write(&current, b"current").unwrap();
        assert_eq!(select_existing(&current, Some(&legacy)), current);

        // Neither exists: report the new location so the first save creates it.
        std::fs::remove_file(&current).ok();
        std::fs::remove_file(&legacy).ok();
        assert_eq!(select_existing(&current, Some(&legacy)), current);

        // No legacy store at all (Windows, or a fresh install).
        assert_eq!(select_existing(&current, None), current);
    }
}
