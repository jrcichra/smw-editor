//! Drives the real settings code paths without the GUI.
//!
//! `Project::add_to_recent` is exactly what File > Open ROM calls, so this
//! covers the whole chain the editor uses: read the existing list, drop
//! entries whose file has gone away, dedupe, cap it, write it back —
//! including creating the config dir, which did not happen before
//! `config_path::write_store` and made every first save fail.
//!
//! Own test binary on purpose: it sets XDG_CONFIG_HOME, which is
//! process-global and would race the unit tests.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use smw_editor::project::Project;

/// `XDG_CONFIG_HOME` is process-global, so tests that redirect it must not run
/// at the same time as each other.
fn env_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// A directory holding `count` real ROM files, plus the config dir pointed at
/// a fresh temporary one. `load_recent_files` drops entries whose file is
/// missing, so the paths have to exist for the list to survive a round trip.
fn with_fresh_config_dir<R>(tag: &str, count: usize, body: impl FnOnce(&Path, &[PathBuf]) -> R) -> R {
    // Held across the whole body: the env var below is process-global, so this
    // must not overlap another test that redirects it.
    let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("smwe-recent-test-{}-{tag}", std::process::id()));
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(&root).unwrap();
    std::env::set_var("XDG_CONFIG_HOME", &root);
    std::env::remove_var("HOME");

    let roms: Vec<PathBuf> = (0..count)
        .map(|i| {
            let p = root.join(format!("rom{i:02}.smc"));
            std::fs::write(&p, []).unwrap();
            p
        })
        .collect();

    let result = body(&root, &roms);
    std::fs::remove_dir_all(&root).ok();
    result
}

fn read_store(root: &Path) -> Vec<String> {
    let store = root.join("smwe").join(".smw-editor-recent.json");
    serde_json::from_str(&std::fs::read_to_string(&store).expect("store should exist")).unwrap()
}

#[test]
fn opening_a_rom_persists_it_and_creates_the_config_dir() {
    with_fresh_config_dir("persist", 3, |root, roms| {
        let store = root.join("smwe").join(".smw-editor-recent.json");
        assert!(!store.exists(), "precondition: nothing saved yet");

        Project::add_to_recent(&roms[0]);
        Project::add_to_recent(&roms[1]);

        // The directory did not exist before; the first save must have made it.
        assert!(store.exists(), "the first save must create the config dir");
        assert_eq!(read_store(root), vec![roms[1].display().to_string(), roms[0].display().to_string()]);

        // Re-opening the older one moves it to the front rather than duplicating it.
        Project::add_to_recent(&roms[0]);
        let written = read_store(root);
        assert_eq!(written[0], roms[0].display().to_string());
        assert_eq!(written.len(), 2, "no duplicate entry");
    });
}

#[test]
fn the_recent_list_is_capped_and_drops_missing_files() {
    with_fresh_config_dir("cap", 30, |_root, roms| {
        for rom in roms.iter().take(20) {
            Project::add_to_recent(rom);
        }
        assert_eq!(read_store(_root).len(), 10, "the list is capped at 10 entries");

        // Deleting a ROM removes it from the list on the next open.
        std::fs::remove_file(&roms[19]).unwrap();
        Project::add_to_recent(&roms[20]);
        let written = read_store(_root);
        assert!(!written.contains(&roms[19].display().to_string()), "a deleted ROM should drop out");
        assert_eq!(written[0], roms[20].display().to_string(), "the newest entry stays first");
    });
}
