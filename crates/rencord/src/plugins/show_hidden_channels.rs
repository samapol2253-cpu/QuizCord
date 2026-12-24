//! ShowHiddenChannels: channels you can't see stay in the channel list,
//! locked, as Vencord's plugin of that name shows them. Only what Discord
//! already sent is used: opening one shows a lock screen and fetches nothing.

use crate::{Plugin, PluginMeta};

pub struct ShowHiddenChannels;

impl Plugin for ShowHiddenChannels {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "ShowHiddenChannels",
            name: "ShowHiddenChannels",
            description: "Channels you can't see stay in the channel list with a lock. Opening one shows a lock screen; nothing is fetched.",
            authors: &["aliorg11", "krppd"],
            vencord_equivalent: Some("ShowHiddenChannels"),
            default_enabled: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default() {
        let meta = ShowHiddenChannels.meta();
        assert_eq!(meta.id, "ShowHiddenChannels");
        assert!(!meta.default_enabled);
    }
}
