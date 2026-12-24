//! Vencord plugins that change what RustCord draws. Like MessageSelect,
//! the client does the work (it looks each up by its `*_ID`); the plugin
//! carries the switch, the settings and the small rules below.

use crate::{Plugin, PluginMeta, SettingDef};

pub const READ_ALL_ID: &str = "ReadAllNotificationsButton";
pub const SHOW_ME_YOUR_NAME_ID: &str = "ShowMeYourName";
pub const TYPING_INDICATOR_ID: &str = "TypingIndicator";
pub const CALL_TIMER_ID: &str = "CallTimer";
pub const DOCK_ID: &str = "Dock";

fn meta(id: &'static str, description: &'static str) -> PluginMeta {
    PluginMeta { id, name: id, description, authors: &["RustCord", "MidnightKingg"], vencord_equivalent: Some(id), default_enabled: false }
}

/// Vencord's ReadAllNotificationsButton: "Read All" under Home in the server
/// list, marking every server read at once.
pub struct ReadAllNotificationsButton;

impl Plugin for ReadAllNotificationsButton {
    fn meta(&self) -> PluginMeta {
        meta(READ_ALL_ID, "Adds a \"Read All\" button under Home in the server list: it marks every server as read at once.")
    }
}

/// Vencord's ShowMeYourName: a member's username beside their nickname in chat.
pub struct ShowMeYourName;

impl Plugin for ShowMeYourName {
    fn meta(&self) -> PluginMeta {
        meta(SHOW_ME_YOUR_NAME_ID, "Shows people's usernames in chat beside (or instead of) their nicknames.")
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::select(
            "mode",
            "Show",
            "Which names a message's author shows.",
            "user-nick",
            &[("user-nick", "Username (Nickname)"), ("nick-user", "Nickname (Username)"), ("user", "Username only")],
        )]
    }
}

/// The name a message shows and the one in brackets after it, for `mode`
/// ("user-nick", "nick-user" or "user"). The same name twice shows once.
pub fn shown_names(mode: &str, nick: &str, username: &str) -> (String, Option<String>) {
    if username.is_empty() || nick.eq_ignore_ascii_case(username) {
        return (nick.to_string(), None);
    }
    match mode {
        "nick-user" => (nick.to_string(), Some(username.to_string())),
        "user" => (username.to_string(), None),
        _ => (username.to_string(), Some(nick.to_string())),
    }
}

/// Vencord's TypingIndicator: dots beside a channel in the list while
/// someone types in it.
pub struct TypingIndicator;

impl Plugin for TypingIndicator {
    fn meta(&self) -> PluginMeta {
        meta(TYPING_INDICATOR_ID, "Shows typing dots beside a channel in the channel list while someone is typing in it.")
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::bool("includeMutedChannels", "Muted channels too", "Show the dots on channels you've muted.", false),
            SettingDef::bool("includeCurrentChannel", "The open channel too", "Show the dots on the channel you're looking at.", true),
        ]
    }
}

/// Vencord's CallTimer: "Connected for 1:02:03" under the channel in the
/// Voice Connected panel.
pub struct CallTimer;

impl Plugin for CallTimer {
    fn meta(&self) -> PluginMeta {
        meta(CALL_TIMER_ID, "Shows how long you've been in the call, under the channel in the Voice Connected panel.")
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::select("format", "Format", "How the time reads.", "stopwatch", &[("stopwatch", "Stopwatch (1:02:03)"), ("human", "Words (1h 2m 3s)")])]
    }
}

/// The macOS UI theme's Dock on its own: the server list magnifies under
/// the pointer whatever the UI theme. RustCord's own, no Vencord plugin.
pub struct Dock;

impl Plugin for Dock {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: DOCK_ID,
            name: DOCK_ID,
            description: "Magnifies the server list under the pointer like macOS's Dock, in any UI theme. The macOS UI theme has it on already.",
            authors: &["RustCord"],
            vencord_equivalent: None,
            default_enabled: false,
        }
    }
}

/// A call's length for CallTimer, as a stopwatch or in words.
pub fn call_time(secs: u64, words: bool) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    match (words, h) {
        (true, 0) if m == 0 => format!("{s}s"),
        (true, 0) => format!("{m}m {s}s"),
        (true, _) => format!("{h}h {m}m {s}s"),
        (false, 0) => format!("{m}:{s:02}"),
        (false, _) => format!("{h}:{m:02}:{s:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_me_your_name_picks_the_names_like_vencord() {
        assert_eq!(shown_names("user-nick", "Boss", "deadlyskull"), ("deadlyskull".into(), Some("Boss".into())));
        assert_eq!(shown_names("nick-user", "Boss", "deadlyskull"), ("Boss".into(), Some("deadlyskull".into())));
        assert_eq!(shown_names("user", "Boss", "deadlyskull"), ("deadlyskull".into(), None));
        assert_eq!(shown_names("user-nick", "Deadlyskull", "deadlyskull"), ("Deadlyskull".into(), None), "the same name shows once");
    }

    #[test]
    fn the_call_timer_reads_as_a_stopwatch_or_in_words() {
        assert_eq!(call_time(65, false), "1:05");
        assert_eq!(call_time(3723, false), "1:02:03");
        assert_eq!(call_time(42, true), "42s");
        assert_eq!(call_time(3723, true), "1h 2m 3s");
    }
}
