//! Port of Vencord's ReverseImageSearch: "Reverse Image Search" on a
//! message with a picture opens it in the search engine you pick.

use crate::{ActionOutcome, Cx, MessageAction, Plugin, PluginMeta, SettingDef};
use discord::model::Message;

pub struct ReverseImageSearch;

/// (setting value, label, search address the picture's address is appended to).
const ENGINES: &[(&str, &str, &str)] = &[
    ("google", "Google Lens", "https://lens.google.com/uploadbyurl?url="),
    ("yandex", "Yandex", "https://yandex.com/images/search?rpt=imageview&url="),
    ("tineye", "TinEye", "https://www.tineye.com/search?url="),
    ("bing", "Bing", "https://www.bing.com/images/search?view=detailv2&iss=sbi&form=SBIVSP&sbisrc=UrlPaste&q=imgurl:"),
    ("saucenao", "SauceNAO", "https://saucenao.com/search.php?url="),
    ("iqdb", "IQDB", "https://iqdb.org/?url="),
];

impl Plugin for ReverseImageSearch {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "ReverseImageSearch",
            name: "ReverseImageSearch",
            description: "Adds \"Reverse Image Search\" to the menu of messages with a picture: it opens the picture in Google Lens, Yandex, TinEye and others.",
            authors: &["RustCord", "MidnightKingg"],
            vencord_equivalent: Some("ReverseImageSearch"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::select(
            "engine",
            "Search engine",
            "Where the picture is searched.",
            "google",
            &[("google", "Google Lens"), ("yandex", "Yandex"), ("tineye", "TinEye"), ("bing", "Bing"), ("saucenao", "SauceNAO"), ("iqdb", "IQDB")],
        )]
    }

    fn message_actions(&self, cx: &Cx, msg: &Message) -> Vec<MessageAction> {
        if first_picture(msg).is_none() {
            return Vec::new();
        }
        let engine = engine(&cx.settings.text("engine"));
        vec![MessageAction { id: "search", label: format!("Reverse Image Search ({})", engine.1), danger: false, hover_bar: None }]
    }

    fn run_message_action(&mut self, cx: &Cx, action: &str, msg: &mut Message) -> ActionOutcome {
        match (action, first_picture(msg)) {
            ("search", Some(url)) => ActionOutcome::OpenUrl(search_url(&cx.settings.text("engine"), &url)),
            _ => ActionOutcome::Nothing,
        }
    }
}

fn engine(key: &str) -> &'static (&'static str, &'static str, &'static str) {
    ENGINES.iter().find(|e| e.0 == key).unwrap_or(&ENGINES[0])
}

/// The address that searches `picture` with `engine`.
fn search_url(engine_key: &str, picture: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(picture.as_bytes()).collect();
    format!("{}{encoded}", engine(engine_key).2)
}

/// The message's first picture: an image attachment, else an embed's image.
fn first_picture(msg: &Message) -> Option<String> {
    msg.attachments
        .iter()
        .find(|a| a.is_image())
        .map(|a| a.url.clone())
        .or_else(|| msg.embeds.iter().find_map(|e| e.image.as_ref().or(e.thumbnail.as_ref()).map(|i| i.url.clone())))
        .filter(|u| u.starts_with("https://"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_searched_with_the_chosen_engine() {
        let pic = "https://cdn.discordapp.com/attachments/1/2/cat photo.png?ex=1&is=2";
        assert_eq!(search_url("google", pic), "https://lens.google.com/uploadbyurl?url=https%3A%2F%2Fcdn.discordapp.com%2Fattachments%2F1%2F2%2Fcat+photo.png%3Fex%3D1%26is%3D2");
        assert!(search_url("tineye", pic).starts_with("https://www.tineye.com/search?url=https%3A"));
        assert!(search_url("unknown", pic).starts_with("https://lens.google.com/"), "an unknown engine falls back to Google Lens");
    }
}
