//! Port of Vencord's NoPendingCount: no count of incoming friend requests or
//! message requests on Home, Friends and Message Requests (the requests
//! themselves stay where they are).

use crate::{Plugin, PluginMeta, SettingDef};

pub const ID: &str = "NoPendingCount";
pub const HIDE_FRIEND_REQUESTS: &str = "hideFriendRequestsCount";
pub const HIDE_MESSAGE_REQUESTS: &str = "hideMessageRequestsCount";

pub struct NoPendingCount;

impl Plugin for NoPendingCount {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: "NoPendingCount",
            description: "Removes the ping count of incoming friend requests and message requests.",
            authors: &["RustCord", "zFoudaz"],
            vencord_equivalent: Some("NoPendingCount"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::bool(HIDE_FRIEND_REQUESTS, "Hide incoming friend requests count", "", true),
            SettingDef::bool(HIDE_MESSAGE_REQUESTS, "Hide message requests count", "", true),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PluginSettings;

    #[test]
    fn defaults_match_spec() {
        let meta = NoPendingCount.meta();
        assert_eq!(meta.id, ID);
        assert!(!meta.default_enabled);
        let settings = PluginSettings::new(NoPendingCount.settings(), Default::default());
        assert!(settings.bool(HIDE_FRIEND_REQUESTS));
        assert!(settings.bool(HIDE_MESSAGE_REQUESTS));
    }
}
