//! Built-in Rencord plugins. To add one: implement [`crate::Plugin`] in a new
//! module and register it in [`builtin`].

mod always_trust;
mod anonymise_file_names;
pub mod better_folders;
pub mod better_gif_picker;
mod better_nsfw_tag;
mod clear_urls;
pub mod fake_nitro;
mod game_activity_toggle;
mod member_count;
mod message_logger;
pub mod message_select;
mod no_blocked_messages;
pub mod no_pending_count;
mod no_reply_mention;
mod platform_indicators;
mod reverse_image_search;
mod send_timestamps;
mod show_hidden_channels;
mod silent_message_toggle;
mod silent_typing;
mod text_replace;
pub mod translate;
pub mod ui_plugins;
mod unindent;

pub use always_trust::AlwaysTrust;
pub use anonymise_file_names::AnonymiseFileNames;
pub use better_folders::BetterFolders;
pub use better_gif_picker::BetterGifPicker;
pub use better_nsfw_tag::BetterNsfwTag;
pub use clear_urls::ClearUrls;
pub use fake_nitro::FakeNitro;
pub use game_activity_toggle::GameActivityToggle;
pub use member_count::MemberCount;
pub use message_logger::MessageLogger;
pub use message_select::MessageSelect;
pub use no_blocked_messages::NoBlockedMessages;
pub use no_pending_count::NoPendingCount;
pub use no_reply_mention::NoReplyMention;
pub use platform_indicators::PlatformIndicators;
pub use reverse_image_search::ReverseImageSearch;
pub use send_timestamps::SendTimestamps;
pub use show_hidden_channels::ShowHiddenChannels;
pub use silent_message_toggle::SilentMessageToggle;
pub use silent_typing::SilentTyping;
pub use text_replace::TextReplace;
pub use translate::Translate;
pub use ui_plugins::{CallTimer, Dock, ReadAllNotificationsButton, ShowMeYourName, TypingIndicator};
pub use unindent::Unindent;

use crate::Plugin;

pub fn builtin() -> Vec<Box<dyn Plugin>> {
    vec![
        Box::new(MessageLogger),
        Box::new(ClearUrls),
        Box::new(MessageSelect),
        Box::new(SilentTyping),
        Box::new(NoReplyMention),
        Box::new(TextReplace),
        Box::new(SendTimestamps),
        Box::new(MemberCount),
        Box::new(PlatformIndicators),
        Box::new(AnonymiseFileNames),
        Box::new(Unindent),
        Box::new(ReverseImageSearch),
        Box::new(Translate),
        Box::new(SilentMessageToggle),
        Box::new(ReadAllNotificationsButton),
        Box::new(ShowMeYourName),
        Box::new(TypingIndicator),
        Box::new(CallTimer),
        Box::new(Dock),
        Box::new(AlwaysTrust),
        Box::new(NoBlockedMessages),
        Box::new(BetterNsfwTag),
        Box::new(GameActivityToggle),
        Box::new(BetterFolders),
        Box::new(NoPendingCount),
        Box::new(BetterGifPicker),
        Box::new(ShowHiddenChannels),
        Box::new(FakeNitro),
    ]
}
