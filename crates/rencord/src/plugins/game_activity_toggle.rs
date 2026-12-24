//! Port of Vencord's GameActivityToggle: a button in the user panel, beside
//! Mute, Deafen and Settings, that turns "Share my activity" (Discord's
//! show_current_game setting) on and off.

use crate::{Plugin, PluginMeta};

pub struct GameActivityToggle;

impl Plugin for GameActivityToggle {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "GameActivityToggle",
            name: "GameActivityToggle",
            description: "Adds a button in the user panel to quickly toggle sharing your game activity.",
            authors: &["RustCord", "p4han"],
            vencord_equivalent: Some("GameActivityToggle"),
            default_enabled: false,
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_matches_spec() {
        let meta = GameActivityToggle.meta();
        assert_eq!(meta.id, "GameActivityToggle");
        assert!(!meta.default_enabled);
    }
}
