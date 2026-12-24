//! Port of Vencord's BetterFolders: an open folder's servers get a column of
//! their own beside the server list (see `ui::sidebar::folder_bar`), and there
//! are rules for which folders stay open as you move between servers and Home.
//!
//! The column is what the plugin is for; the rules below are the rest of it.
//! They are plain functions so they can be tested on their own.

use crate::{Plugin, PluginMeta, PluginSettings, SettingDef};
use std::collections::HashSet;

pub const ID: &str = "BetterFolders";

pub struct BetterFolders;

impl Plugin for BetterFolders {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: "BetterFolders",
            description: "Shows the servers of an open folder in a column of their own beside the server list, and adds rules for when folders open and close.",
            authors: &["RustCord", "illnoobis"],
            vencord_equivalent: Some("BetterFolders"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::bool(
                "sidebar",
                "Show open folders in a column of their own",
                "An open folder's servers move out of the server list into a column of their own beside it, as in Vencord's BetterFolders.",
                true,
            ),
            SettingDef::bool(
                "sidebarAnim",
                "Animate the folder column",
                "The column slides open and shut instead of appearing at once.",
                true,
            ),
            SettingDef::bool(
                "keepIcons",
                "Keep the servers in the server list too",
                "The open folder's servers stay in the server list as well as in the column.",
                false,
            ),
            SettingDef::select(
                "showFolderIcon",
                "Folder icon in the column",
                "Whether the column starts with the folder's own tile, above its servers.",
                "Always",
                &[
                    ("Never", "Never"),
                    ("Always", "Always"),
                    ("MoreThanOneFolderExpanded", "When more than one folder is open"),
                ],
            ),
            SettingDef::bool(
                "closeAllFolders",
                "Close all folders when picking a server outside one",
                "Selecting a server that isn't in a folder closes every open folder.",
                false,
            ),
            SettingDef::bool(
                "closeAllHomeButton",
                "Close all folders when clicking Home",
                "The Direct Messages button at the top of the server list closes every open folder.",
                false,
            ),
            SettingDef::bool(
                "closeOthers",
                "Close other folders when opening one",
                "Opening a folder closes the ones already open, so only one is ever open at a time.",
                false,
            ),
            SettingDef::bool(
                "closeServerFolder",
                "Close a folder when you pick a server in it",
                "Picking a server that's inside an open folder closes that folder.",
                false,
            ),
            SettingDef::bool(
                "forceOpen",
                "Open a folder when you switch to a server in it",
                "Switching to a server that's in a closed folder opens that folder.",
                false,
            ),
        ]
    }
}

/// Whether the column beside the server list is drawn at all.
pub fn shows_column(settings: &PluginSettings) -> bool {
    settings.bool("sidebar")
}

/// Whether the column slides open and shut.
pub fn animates(settings: &PluginSettings) -> bool {
    settings.bool("sidebarAnim")
}

/// Whether the open folder's servers stay in the server list as well.
pub fn keeps_icons(settings: &PluginSettings) -> bool {
    settings.bool("keepIcons")
}

/// Whether the column starts with a tile for the folder itself.
/// `open` is how many folders are open right now.
pub fn folder_icon_for(settings: &PluginSettings, open: usize) -> bool {
    match settings.text("showFolderIcon").as_str() {
        "Never" => false,
        "MoreThanOneFolderExpanded" => open > 1,
        _ => true,
    }
}

/// Switching to another server, however it happens (a click, Ctrl+K, a key, a
/// link): `folder` is the folder the server is in, `None` when it's in none.
/// Vencord runs these two rules on every channel switch to another server.
pub fn on_switch(settings: &PluginSettings, open: &mut HashSet<u64>, folder: Option<u64>) {
    match folder {
        Some(f) if settings.bool("forceOpen") => {
            open.insert(f);
        }
        None if settings.bool("closeAllFolders") => open.clear(),
        _ => {}
    }
}

/// A server clicked in the server list or the folder column (after `on_switch`):
/// `folder` is the folder it's in.
pub fn on_click(settings: &PluginSettings, open: &mut HashSet<u64>, folder: Option<u64>) {
    if let Some(f) = folder.filter(|_| settings.bool("closeServerFolder")) {
        open.remove(&f);
    }
}

/// A folder was just opened: close the other open ones, if asked to.
pub fn on_open(settings: &PluginSettings, open: &mut HashSet<u64>, folder: u64) {
    if settings.bool("closeOthers") {
        open.retain(|f| *f == folder);
    }
}

/// Whether clicking Home (the Direct Messages button) closes every folder.
pub fn closes_on_home(settings: &PluginSettings) -> bool {
    settings.bool("closeAllHomeButton")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, SettingValue};
    use std::collections::BTreeMap;

    fn with(keys: &[(&str, bool)]) -> PluginSettings {
        let mut values = BTreeMap::new();
        for (k, v) in keys {
            values.insert((*k).to_string(), SettingValue::Bool(*v));
        }
        PluginSettings::new(BetterFolders.settings(), values)
    }

    fn open(ids: &[u64]) -> HashSet<u64> {
        ids.iter().copied().collect()
    }

    #[test]
    fn defaults_match_spec() {
        let meta = BetterFolders.meta();
        assert_eq!(meta.id, "BetterFolders");
        assert!(!meta.default_enabled);
        assert_eq!(meta.vencord_equivalent, Some("BetterFolders"));
        let defaults = PluginSettings::new(BetterFolders.settings(), Default::default());
        for key in ["closeAllFolders", "closeAllHomeButton", "closeOthers", "closeServerFolder", "forceOpen"] {
            assert!(!defaults.bool(key), "{key} should start off, like Vencord's");
        }
        // The column itself is on, as in Vencord's; the plugin is off, so
        // nothing changes until it's switched on.
        assert!(defaults.bool("sidebar"), "the column should be on by default");
        assert!(defaults.bool("sidebarAnim"));
        assert!(!defaults.bool("keepIcons"), "the servers move out of the server list by default");
        assert_eq!(defaults.text("showFolderIcon"), "Always");
        assert!(shows_column(&defaults));
        assert!(animates(&defaults));
        assert!(!keeps_icons(&defaults));
    }

    #[test]
    fn the_folder_tile_follows_the_setting() {
        for (value, open, expected) in [
            ("Always", 1, true),
            ("Always", 2, true),
            ("Never", 1, false),
            ("Never", 2, false),
            ("MoreThanOneFolderExpanded", 1, false),
            ("MoreThanOneFolderExpanded", 2, true),
        ] {
            let mut values = BTreeMap::new();
            values.insert("showFolderIcon".to_string(), SettingValue::Text(value.into()));
            let s = PluginSettings::new(BetterFolders.settings(), values);
            assert_eq!(folder_icon_for(&s, open), expected, "{value} with {open} open");
        }
    }

    #[test]
    fn off_changes_nothing() {
        let s = PluginSettings::new(BetterFolders.settings(), Default::default());
        let mut folders = open(&[1, 2]);
        on_switch(&s, &mut folders, Some(1));
        on_switch(&s, &mut folders, None);
        on_click(&s, &mut folders, Some(1));
        on_open(&s, &mut folders, 2);
        assert_eq!(folders, open(&[1, 2]));
        assert!(!closes_on_home(&s));
    }

    #[test]
    fn force_open_opens_the_servers_folder() {
        let s = with(&[("forceOpen", true)]);
        let mut folders = open(&[2]);
        on_switch(&s, &mut folders, Some(7));
        assert_eq!(folders, open(&[2, 7]));
        // Clicking a server doesn't open its folder by itself.
        let mut folders = open(&[2]);
        on_click(&s, &mut folders, Some(7));
        assert_eq!(folders, open(&[2]));
    }

    #[test]
    fn close_server_folder_closes_only_that_one() {
        let s = with(&[("closeServerFolder", true)]);
        let mut folders = open(&[1, 2]);
        on_click(&s, &mut folders, Some(1));
        assert_eq!(folders, open(&[2]));
        // Switching to it some other way (Ctrl+K, a key) leaves it open.
        let mut folders = open(&[1, 2]);
        on_switch(&s, &mut folders, Some(1));
        assert_eq!(folders, open(&[1, 2]));
    }

    #[test]
    fn close_all_folders_only_for_servers_outside_a_folder() {
        let s = with(&[("closeAllFolders", true)]);
        let mut folders = open(&[1, 2]);
        on_switch(&s, &mut folders, Some(3));
        assert_eq!(folders, open(&[1, 2]), "a server in a folder must not close them");
        on_switch(&s, &mut folders, None);
        assert!(folders.is_empty());
    }

    #[test]
    fn close_others_keeps_the_one_just_opened() {
        let s = with(&[("closeOthers", true)]);
        let mut folders = open(&[1, 2, 3]);
        on_open(&s, &mut folders, 2);
        assert_eq!(folders, open(&[2]));
    }

    #[test]
    fn home_closes_only_when_asked() {
        assert!(!closes_on_home(&with(&[("closeAllFolders", true)])));
        assert!(closes_on_home(&with(&[("closeAllHomeButton", true)])));
    }
}
