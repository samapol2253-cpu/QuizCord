//! RustCord's two folders: config (settings, saved accounts, the log) and
//! cache (account snapshots, pictures, sounds). Nothing else asks the system
//! where they are.
//!
//! Unit tests get neither: whatever a test reaches that would read or write
//! one finds none, so `cargo test` never touches the files of the RustCord in
//! use. (A test that needs a folder passes a temporary one.)
//!
//! A test window (started with `RUSTCORD_KEEP_OTHERS`, beside the RustCord in
//! use) gets a config folder of its own, so it never rewrites that
//! RustCord's settings.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn project() -> Option<directories::ProjectDirs> {
    if cfg!(test) {
        return None;
    }
    directories::ProjectDirs::from("dev", "RustCord", "RustCord")
}

/// `%APPDATA%\RustCord\RustCord\config` on Windows, `~/.config/rustcord` on
/// Linux, `~/Library/Application Support/dev.RustCord.RustCord` on macOS.
/// A test window's is beside it, with `-test` added (see [`test_window_config`]).
pub fn config_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let config = project()?.config_dir().to_path_buf();
        Some(if std::env::var_os("RUSTCORD_KEEP_OTHERS").is_some() { test_window_config(&config) } else { config })
    })
    .clone()
}

/// A test window's config folder: `config-test` beside `config`. The first
/// test window copies `config` into it, so test windows start with its
/// settings and saved accounts (the logins themselves stay in the OS
/// credential store) and keep their own changes from then on. Delete the
/// folder to start again from the current settings.
fn test_window_config(config: &Path) -> PathBuf {
    let name = config.file_name().map_or_else(|| "config".into(), |n| n.to_string_lossy().into_owned());
    let dir = config.with_file_name(format!("{name}-test"));
    if !dir.exists() {
        // Copied whole, then renamed into place: a crash, or two test windows
        // starting at once, never leave half a copy.
        let partial = dir.with_file_name(format!("{name}-test.{}.partial", std::process::id()));
        if copy_settings(config, &partial).is_err() || std::fs::rename(&partial, &dir).is_err() {
            let _ = std::fs::remove_dir_all(&partial);
        }
    }
    dir
}

/// Copy a config folder's settings: everything but the logs and the
/// `RUSTCORD_DUMP_API` hook's saved answers. A file the RustCord in use is
/// replacing at that moment is left out rather than failing the copy.
fn copy_settings(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        if path.is_dir() {
            if name != "api-dump" {
                copy_settings(&path, &to.join(&name))?;
            }
        } else if !path.extension().is_some_and(|x| x == "log") {
            let _ = std::fs::copy(&path, to.join(&name));
        }
    }
    Ok(())
}

/// `%LOCALAPPDATA%\RustCord\RustCord\cache` on Windows, `~/.cache/rustcord`
/// on Linux, `~/Library/Caches/dev.RustCord.RustCord` on macOS.
pub fn cache_dir() -> Option<PathBuf> {
    project().map(|d| d.cache_dir().to_path_buf())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// No folder for tests, and no other way to find the real ones: a module
    /// that asked `directories` itself would hand a test the user's files.
    #[test]
    fn tests_never_reach_the_real_folders() {
        assert_eq!((super::config_dir(), super::cache_dir()), (None, None));
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let this = src.join("paths.rs");
        let mut dirs = vec![src];
        let mut asking: Vec<PathBuf> = Vec::new();
        while let Some(dir) = dirs.pop() {
            for path in std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()) {
                if path.is_dir() {
                    dirs.push(path);
                } else if path != this && path.extension().is_some_and(|x| x == "rs") && std::fs::read_to_string(&path).unwrap().contains("ProjectDirs") {
                    asking.push(path);
                }
            }
        }
        assert!(asking.is_empty(), "these find RustCord's folders without crate::paths: {asking:?}");
    }

    /// A test window's folder starts as a copy of the settings, then stays
    /// its own: a second test window doesn't copy over what the first changed.
    #[test]
    fn a_test_window_gets_its_own_copy_of_the_settings() {
        let root = std::env::temp_dir().join(format!("rustcord-test-window-config-{}", std::process::id()));
        let config = root.join("config");
        std::fs::create_dir_all(config.join("accounts").join("1")).unwrap();
        std::fs::create_dir_all(config.join("api-dump")).unwrap();
        for (file, text) in [("prefs.json", "{}"), ("accounts.json", "[]"), ("accounts/1/nav.json", "{}"), ("rustcord.log", "log"), ("api-dump/0.json", "{}")] {
            std::fs::write(config.join(file), text).unwrap();
        }

        let dir = super::test_window_config(&config);
        assert_eq!(dir, root.join("config-test"));
        let copied = |file: &str| dir.join(file).exists();
        assert!(copied("prefs.json") && copied("accounts.json") && copied("accounts/1/nav.json"));
        assert!(!copied("rustcord.log") && !copied("api-dump"));

        std::fs::write(dir.join("prefs.json"), r#"{"zoom":1.5}"#).unwrap();
        assert_eq!(super::test_window_config(&config), dir);
        let prefs = std::fs::read_to_string(dir.join("prefs.json")).unwrap();
        let config_prefs = std::fs::read_to_string(config.join("prefs.json")).unwrap();
        let leftovers = std::fs::read_dir(&root).unwrap().count();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!((prefs.as_str(), config_prefs.as_str(), leftovers), (r#"{"zoom":1.5}"#, "{}", 2));
    }
}
