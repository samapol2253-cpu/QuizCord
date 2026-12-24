//! Port of Vencord's NoReplyMention: replies start with the reply bar's "@"
//! off, so they don't ping the author unless you turn it back on.

use crate::{Cx, Plugin, PluginMeta, SettingDef};
use discord::model::Id;

pub struct NoReplyMention;

impl Plugin for NoReplyMention {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "NoReplyMention",
            name: "NoReplyMention",
            description: "Replies start with \"@\" off, so they don't ping the author unless you turn it on.",
            authors: &["RustCord", "DevModee"],
            vencord_equivalent: Some("NoReplyMention"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::text(
            "ignoreChannels",
            "Ignored channels",
            "Channel IDs where replies still start with \"@\" on, comma separated.",
            "123456789012345678, …",
            false,
        )]
    }

    fn reply_mention(&mut self, cx: &Cx, channel: Id, _author: Id) -> bool {
        let ch = channel.to_string();
        cx.settings.list("ignoreChannels").iter().any(|x| x == &ch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, Rencord, SettingValue};

    fn settings() -> PluginSettings {
        PluginSettings::new(NoReplyMention.settings(), Default::default())
    }

    #[test]
    fn metadata_matches_spec() {
        let meta = NoReplyMention.meta();
        assert_eq!(meta.id, "NoReplyMention");
        assert_eq!(meta.vencord_equivalent, Some("NoReplyMention"));
        assert!(!meta.default_enabled);
    }

    #[test]
    fn replies_start_without_the_ping() {
        let s = settings();
        let cx = Cx { me: None, settings: &s };
        assert!(!NoReplyMention.reply_mention(&cx, Id(10), Id(1)));
    }

    #[test]
    fn ignored_channels_keep_the_ping() {
        let mut s = settings();
        s.set("ignoreChannels", SettingValue::Text("10, 20".into()));
        let cx = Cx { me: None, settings: &s };
        assert!(NoReplyMention.reply_mention(&cx, Id(10), Id(1)));
        assert!(NoReplyMention.reply_mention(&cx, Id(20), Id(1)));
        assert!(!NoReplyMention.reply_mention(&cx, Id(30), Id(1)));
    }

    #[test]
    fn only_while_enabled() {
        let mut r = Rencord::load(None);
        let idx = r.entries().iter().position(|e| e.meta.id == "NoReplyMention").expect("NoReplyMention registered");
        assert!(!r.entries()[idx].enabled);
        assert!(r.reply_mention(Id(10), Id(1)));
        r.set_enabled(idx, true);
        assert!(!r.reply_mention(Id(10), Id(1)));
    }
}
