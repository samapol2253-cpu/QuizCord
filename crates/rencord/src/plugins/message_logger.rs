//! Port of Vencord's MessageLogger: keeps deleted messages (drawn in red) and
//! the edit history of messages visible.

use crate::{ActionOutcome, Cx, DeleteAction, MessageAction, Plugin, PluginMeta, SettingDef};
use discord::model::{DeletedStyle, Id, Message, PastEdit};

pub struct MessageLogger;

const DELETE_STYLES: &[(&str, &str)] = &[("text", "Red text"), ("overlay", "Red overlay")];

impl MessageLogger {
    fn ignored(cx: &Cx, msg: &Message) -> bool {
        let s = cx.settings;
        if s.bool("ignoreBots") && msg.author.bot {
            return true;
        }
        if s.bool("ignoreSelf") && Some(msg.author.id) == cx.me {
            return true;
        }
        let listed = |key: &str, id: Option<Id>| {
            id.is_some_and(|id| s.list(key).iter().any(|x| *x == id.to_string()))
        };
        listed("ignoreUsers", Some(msg.author.id))
            || listed("ignoreChannels", Some(msg.channel_id))
            || listed("ignoreGuilds", msg.guild_id)
    }
}

impl Plugin for MessageLogger {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "MessageLogger",
            name: "MessageLogger",
            description: "Keeps deleted messages visible (in red) and logs the edit history of messages.",
            authors: &["RustCord"],
            vencord_equivalent: Some("MessageLogger"),
            default_enabled: true,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::select("deleteStyle", "Deleted message style", "How deleted messages are shown.", "text", DELETE_STYLES),
            SettingDef::bool("logDeletes", "Log deleted messages", "Keep messages after they're deleted.", true),
            SettingDef::bool("logEdits", "Log edits", "Remember the previous versions of edited messages.", true),
            SettingDef::bool("inlineEdits", "Show edits inline", "Show old versions above the message. When off, hover \"(edited)\" to see them.", true),
            SettingDef::bool("ignoreBots", "Ignore bots", "Don't log messages from bots.", false),
            SettingDef::bool("ignoreSelf", "Ignore yourself", "Don't log your own messages.", false),
            SettingDef::text("ignoreUsers", "Ignored users", "User IDs to ignore, comma separated.", "123456789012345678, …", false),
            SettingDef::text("ignoreChannels", "Ignored channels", "Channel IDs to ignore, comma separated.", "", false),
            SettingDef::text("ignoreGuilds", "Ignored servers", "Server IDs to ignore, comma separated.", "", false),
        ]
    }

    fn message_delete(&mut self, cx: &Cx, msg: &mut Message) -> DeleteAction {
        if !cx.settings.bool("logDeletes") || msg.meta.pending || Self::ignored(cx, msg) {
            return DeleteAction::Remove;
        }
        msg.meta.deleted = true;
        msg.meta.deleted_style = if cx.settings.text("deleteStyle") == "overlay" {
            DeletedStyle::Overlay
        } else {
            DeletedStyle::Text
        };
        DeleteAction::Keep
    }

    fn message_update(&mut self, cx: &Cx, old: &Message, new: &mut Message) {
        new.meta.edits_inline = cx.settings.bool("inlineEdits");
        if !cx.settings.bool("logEdits") || Self::ignored(cx, old) || old.content == new.content {
            return;
        }
        new.meta.edit_history.push(PastEdit {
            content: old.content.clone(),
            timestamp: old.edited_timestamp.clone().or_else(|| Some(old.timestamp.clone())),
        });
    }

    fn message_actions(&self, _cx: &Cx, msg: &Message) -> Vec<MessageAction> {
        let mut actions = Vec::new();
        if msg.meta.deleted {
            actions.push(MessageAction { id: "remove", label: "Remove deleted message".into(), danger: true, hover_bar: None });
        }
        if !msg.meta.edit_history.is_empty() {
            actions.push(MessageAction { id: "clear-history", label: "Clear edit history".into(), danger: false, hover_bar: None });
        }
        actions
    }

    fn run_message_action(&mut self, _cx: &Cx, action: &str, msg: &mut Message) -> ActionOutcome {
        match action {
            "remove" => ActionOutcome::RemoveMessage,
            "clear-history" => {
                msg.meta.edit_history.clear();
                ActionOutcome::Nothing
            }
            _ => ActionOutcome::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, SettingValue};

    fn msg(author: u64, content: &str) -> Message {
        let mut m = Message { id: Id(1), channel_id: Id(2), content: content.into(), ..Default::default() };
        m.author.id = Id(author);
        m
    }

    fn settings() -> PluginSettings {
        PluginSettings::new(MessageLogger.settings(), Default::default())
    }

    #[test]
    fn keeps_deleted_messages() {
        let s = settings();
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let mut m = msg(5, "hello");
        assert_eq!(MessageLogger.message_delete(&cx, &mut m), DeleteAction::Keep);
        assert!(m.meta.deleted);
    }

    #[test]
    fn records_edit_history() {
        let s = settings();
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let old = msg(5, "teh");
        let mut new = old.clone();
        new.content = "the".into();
        MessageLogger.message_update(&cx, &old, &mut new);
        assert_eq!(new.meta.edit_history.len(), 1);
        assert_eq!(new.meta.edit_history[0].content, "teh");
    }

    #[test]
    fn respects_ignore_lists() {
        let mut s = settings();
        s.set("ignoreUsers", SettingValue::Text("5, 6".into()));
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let mut m = msg(5, "hello");
        assert_eq!(MessageLogger.message_delete(&cx, &mut m), DeleteAction::Remove);

        s.set("ignoreUsers", SettingValue::Text(String::new()));
        s.set("ignoreSelf", SettingValue::Bool(true));
        let cx = Cx { me: Some(Id(5)), settings: &s };
        assert_eq!(MessageLogger.message_delete(&cx, &mut m), DeleteAction::Remove);
    }

    #[test]
    fn pending_local_messages_are_removed() {
        let s = settings();
        let cx = Cx { me: None, settings: &s };
        let mut m = msg(5, "sending");
        m.meta.pending = true;
        assert_eq!(MessageLogger.message_delete(&cx, &mut m), DeleteAction::Remove);
    }
}
