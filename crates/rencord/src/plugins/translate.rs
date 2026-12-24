//! Translate: Vencord's Translate, done on this PC. "Translate" on a
//! message's menu or hover bar shows its text in your language, in place of
//! the original (or, with a setting, under it as Vencord does). RustCord
//! runs the translation itself, with Firefox's offline translation models:
//! no message is sent to a translation service, and each language's model
//! is downloaded once.

use crate::{ActionIcon, ActionOutcome, Cx, MessageAction, Plugin, PluginMeta, SettingDef};
use discord::model::Message;

pub struct Translate;

/// Every language there are models for: its tag and English name (from
/// `Intl.DisplayNames`), by name.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("af", "Afrikaans"),
    ("sq", "Albanian"),
    ("ar", "Arabic"),
    ("az", "Azerbaijani"),
    ("bn", "Bangla"),
    ("eu", "Basque"),
    ("be", "Belarusian"),
    ("bs", "Bosnian"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("zh-Hans", "Chinese, Simplified"),
    ("zh-Hant", "Chinese, Traditional"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("et", "Estonian"),
    ("tl", "Filipino"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("gl", "Galician"),
    ("de", "German"),
    ("el", "Greek"),
    ("gu", "Gujarati"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("is", "Icelandic"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("kn", "Kannada"),
    ("ko", "Korean"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("ms", "Malay"),
    ("ml", "Malayalam"),
    ("mr", "Marathi"),
    ("nb", "Norwegian Bokmål"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sr", "Serbian"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("es", "Spanish"),
    ("sv", "Swedish"),
    ("ta", "Tamil"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("ug", "Uyghur"),
    ("vi", "Vietnamese"),
];

/// The "Translate into" choices: RustCord's language, then every language.
static TARGETS: [(&str, &str); LANGUAGES.len() + 1] = with_first(("auto", "RustCord's language"));
/// The "Translate from" choices: whatever the message is in, then every language.
static SOURCES: [(&str, &str); LANGUAGES.len() + 1] = with_first(("auto", "Detect the language"));

const fn with_first(first: (&'static str, &'static str)) -> [(&'static str, &'static str); LANGUAGES.len() + 1] {
    let mut out = [first; LANGUAGES.len() + 1];
    let mut i = 0;
    while i < LANGUAGES.len() {
        out[i + 1] = LANGUAGES[i];
        i += 1;
    }
    out
}

/// A setting's language: one of [`LANGUAGES`], `None` for "auto" (and for
/// anything else, like an old free-text setting that isn't a tag).
fn language(setting: &str) -> Option<String> {
    let setting = setting.trim();
    LANGUAGES.iter().find(|(tag, _)| tag.eq_ignore_ascii_case(setting)).map(|(tag, _)| tag.to_string())
}

impl Plugin for Translate {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "Translate",
            name: "Translate",
            description: "Adds \"Translate\" to messages: their text, in your language, in place of the original (or under it). It's translated on this PC with Firefox's offline models, so no message is sent anywhere; each language is downloaded once (about 25 MB).",
            authors: &["RustCord", "MidnightKingg"],
            vencord_equivalent: Some("Translate"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::select("target", "Translate into", "The language messages are translated into.", "auto", &TARGETS),
            SettingDef::select("source", "Translate from", "The language messages are in. Detecting it can mistake a very short message for another language.", "auto", &SOURCES),
            SettingDef::bool(
                "below",
                "Show the translation under the message",
                "Keep the original text and show the translation under it, as Vencord does. Off, the translation takes the text's place, marked as translated, until you show the original again.",
                false,
            ),
        ]
    }

    fn message_actions(&self, _cx: &Cx, msg: &Message) -> Vec<MessageAction> {
        if msg.content.trim().is_empty() {
            return Vec::new();
        }
        vec![MessageAction { id: "translate", label: "Translate".into(), danger: false, hover_bar: Some(ActionIcon::Translate) }]
    }

    fn run_message_action(&mut self, cx: &Cx, action: &str, msg: &mut Message) -> ActionOutcome {
        if action != "translate" || msg.content.trim().is_empty() {
            return ActionOutcome::Nothing;
        }
        ActionOutcome::Translate {
            from: language(&cx.settings.text("source")),
            to: language(&cx.settings.text("target")),
            below: cx.settings.bool("below"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_name_a_language_or_auto() {
        assert_eq!(language("pt"), Some("pt".into()));
        assert_eq!(language(" ZH-hant "), Some("zh-Hant".into()), "the tag as the models spell it");
        assert_eq!(language("auto"), None);
        assert_eq!(language("en&x=1"), None, "an old free-text setting that isn't a tag");
        assert_eq!(TARGETS[0].0, "auto");
        assert_eq!(&TARGETS[1..], LANGUAGES);
    }
}
