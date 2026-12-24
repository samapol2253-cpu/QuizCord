//! Port of Vencord's SilentTyping: stops sending typing indicators when you
//! compose messages.

use crate::{Cx, Plugin, PluginMeta, SettingDef};
use discord::model::Id;

pub struct SilentTyping;

impl Plugin for SilentTyping {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "SilentTyping",
            name: "SilentTyping",
            description: "Prevents sending typing indicators so others don't see when you're typing.",
            authors: &["RustCord", "DevModee"],
            vencord_equivalent: Some("SilentTyping"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::text(
            "ignoreChannels",
            "Ignored channels",
            "Channel IDs to still send typing indicators in, comma separated.",
            "123456789012345678, …",
            false,
        )]
    }

    fn typing(&mut self, cx: &Cx, channel: Id) -> bool {
        let ch = channel.to_string();
        cx.settings.list("ignoreChannels").iter().any(|x| x == &ch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, Rencord, SettingValue};

    fn settings() -> PluginSettings {
        PluginSettings::new(SilentTyping.settings(), Default::default())
    }

    #[test]
    fn metadata_matches_spec() {
        let meta = SilentTyping.meta();
        assert_eq!(meta.id, "SilentTyping");
        assert_eq!(meta.name, "SilentTyping");
        assert_eq!(meta.vencord_equivalent, Some("SilentTyping"));
        assert!(!meta.default_enabled);
    }

    #[test]
    fn suppresses_typing_by_default() {
        let s = settings();
        let cx = Cx { me: None, settings: &s };
        assert!(!SilentTyping.typing(&cx, Id(123456)));
    }

    #[test]
    fn allows_typing_in_ignored_channels() {
        let mut s = settings();
        s.set("ignoreChannels", SettingValue::Text("111, 222\n333".into()));
        let cx = Cx { me: None, settings: &s };
        assert!(SilentTyping.typing(&cx, Id(111)));
        assert!(SilentTyping.typing(&cx, Id(222)));
        assert!(SilentTyping.typing(&cx, Id(333)));
        assert!(!SilentTyping.typing(&cx, Id(444)));
    }

    #[test]
    fn works_through_rencord_manager() {
        let mut r = Rencord::load(None);
        let idx = r
            .entries()
            .iter()
            .position(|e| e.meta.id == "SilentTyping")
            .expect("SilentTyping registered");
        assert!(!r.entries()[idx].enabled);
        assert!(r.typing(Id(99)));

        r.set_enabled(idx, true);
        assert!(!r.typing(Id(99)));

        r.set_setting(idx, "ignoreChannels", SettingValue::Text("99".into()));
        assert!(r.typing(Id(99)));
        assert!(!r.typing(Id(100)));
    }
}
