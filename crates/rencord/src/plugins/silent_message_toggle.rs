//! SilentMessageToggle: while it's on, your messages go out silently, like
//! starting them with Discord's "@silent": they arrive without a
//! notification sound or push. (Vencord's has a chat bar button; here the
//! plugin's switch is the toggle.)

use crate::{Cx, Plugin, PluginMeta};
use discord::model::OutgoingMessage;

pub struct SilentMessageToggle;

/// Discord's SUPPRESS_NOTIFICATIONS message flag (what "@silent" sets).
const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;

impl Plugin for SilentMessageToggle {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "SilentMessageToggle",
            name: "SilentMessageToggle",
            description: "While on, your messages are sent silently, like \"@silent\": no notification sound or push for anyone.",
            authors: &["RustCord", "MidnightKingg"],
            vencord_equivalent: Some("SilentMessageToggle"),
            default_enabled: false,
        }
    }

    fn before_send(&mut self, _cx: &Cx, msg: &mut OutgoingMessage) -> bool {
        msg.flags |= SUPPRESS_NOTIFICATIONS;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, Plugin};

    #[test]
    fn messages_go_out_silently() {
        let settings = PluginSettings::default();
        let cx = Cx { me: None, settings: &settings };
        let mut msg = OutgoingMessage { content: "hi".into(), flags: 4, ..Default::default() };
        assert!(SilentMessageToggle.before_send(&cx, &mut msg));
        assert_eq!(msg.flags, 4 | SUPPRESS_NOTIFICATIONS, "other flags stay");
    }
}
