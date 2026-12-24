//! Port of Vencord's PlatformIndicators: shows which devices people are
//! online from (desktop, mobile, web, or console).

use crate::{Plugin, PluginMeta, SettingDef};

pub struct PlatformIndicators;

impl Plugin for PlatformIndicators {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "PlatformIndicators",
            name: "PlatformIndicators",
            description: "Shows which devices people are online from: desktop, mobile, web or console.",
            authors: &["RustCord", "p4han"],
            vencord_equivalent: Some("PlatformIndicators"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::bool(
                "list",
                "Show in member & DM lists",
                "Show platform icons next to names in the member list and DM list.",
                true,
            ),
            SettingDef::bool(
                "messages",
                "Show in message headers",
                "Show platform icons next to author names in chat.",
                true,
            ),
            SettingDef::bool(
                "colorMobileIndicator",
                "Color icons by status",
                "Tint device icons by their status (online, idle, dnd).",
                true,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PluginSettings;

    #[test]
    fn defaults_match_spec() {
        let meta = PlatformIndicators.meta();
        assert_eq!(meta.id, "PlatformIndicators");
        assert!(!meta.default_enabled);
        let settings = PluginSettings::new(PlatformIndicators.settings(), Default::default());
        assert!(settings.bool("list"));
        assert!(settings.bool("messages"));
        assert!(settings.bool("colorMobileIndicator"));
    }
}
