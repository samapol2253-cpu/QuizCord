//! Port of Vencord's FakeNitro. Custom emoji and stickers you can't use where
//! you are go out as links to their pictures on Discord's CDN, named after
//! them; an animated (APNG) sticker goes out as a GIF made on your PC.
//! Links like these, from anyone, are drawn as the emoji or sticker again,
//! and their link previews are hidden. Every Go Live resolution and frame
//! rate can be picked.
//!
//! RustCord does the work in the client (the pickers, sending, drawing, the
//! Go Live window); this file holds the settings and the parts that are
//! plain text, so they can be tested on their own. Everyone else sees a
//! link (or a GIF file): nothing here pretends to Discord that you have Nitro.

use crate::{Plugin, PluginMeta, PluginSettings, SettingDef, SettingKind};
use discord::model::Id;
use regex::Regex;
use std::sync::OnceLock;

pub const ID: &str = "FakeNitro";

/// Vencord's sizes for sent emoji and stickers.
const SIZES: &[(&str, &str)] = &[
    ("16", "16px"),
    ("32", "32px"),
    ("48", "48px"),
    ("56", "56px"),
    ("64", "64px"),
    ("96", "96px"),
    ("128", "128px"),
    ("160", "160px"),
    ("256", "256px"),
    ("512", "512px"),
    ("1024", "1024px"),
];
const DEFAULT_EMOJI_SIZE: u32 = 48;
const DEFAULT_STICKER_SIZE: u32 = 160;
const NAME: &str = "{{NAME}}";

/// Where Discord keeps emoji and sticker pictures: links elsewhere are left
/// alone, whatever their path looks like.
const CDN_HOSTS: [&str; 2] = ["cdn.discordapp.com", "media.discordapp.net"];

pub struct FakeNitro;

impl Plugin for FakeNitro {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: "FakeNitro",
            description: "Allows you to send fake emojis/stickers and stream in nitro quality. Other people see the fake ones as links; the plugin shows such links as the real thing.",
            authors: &["RustCord"],
            vencord_equivalent: Some("FakeNitro"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef::bool(
                "enableEmojiBypass",
                "Emoji bypass",
                "Allows sending fake emojis (also bypasses missing permission to use custom emojis)",
                true,
            ),
            SettingDef::select("emojiSize", "Emoji size", "Size of the emojis when sending", "48", SIZES),
            SettingDef::bool("transformEmojis", "Transform emojis", "Whether to transform fake emojis into real ones", true),
            SettingDef::bool(
                "enableStickerBypass",
                "Sticker bypass",
                "Allows sending fake stickers (also bypasses missing permission to use stickers). Animated (APNG) stickers are sent as a GIF file; Lottie stickers can't be faked.",
                true,
            ),
            SettingDef::select("stickerSize", "Sticker size", "Size of the stickers when sending", "160", SIZES),
            SettingDef::bool("transformStickers", "Transform stickers", "Whether to transform fake stickers into real ones", true),
            SettingDef::bool(
                "transformCompoundSentence",
                "Transform compound sentences",
                "Whether to transform fake stickers and emojis in compound sentences (sentences with more content than just the fake emoji or sticker link)",
                false,
            ),
            SettingDef::bool(
                "enableStreamQualityBypass",
                "Stream quality bypass",
                "Allow streaming in nitro quality: every Go Live resolution and frame rate can be picked. Discord still sets the bitrate.",
                true,
            ),
            SettingDef::bool("useHyperLinks", "Use hyperlinks", "Whether to use hyperlinks when sending fake emojis and stickers", true),
            SettingDef {
                key: "hyperLinkText",
                label: "Hyperlink text",
                description: "What text the hyperlink should use. {{NAME}} will be replaced with the emoji/sticker name.",
                kind: SettingKind::Text { default: NAME, multiline: false, placeholder: NAME },
            },
            SettingDef::bool(
                "disableEmbedPermissionCheck",
                "Disable embed permission check",
                "Whether to disable the embed permission check when sending fake emojis and stickers",
                false,
            ),
        ]
    }
}

/// The plugin's settings, read once.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub emoji_bypass: bool,
    pub emoji_size: u32,
    pub transform_emojis: bool,
    pub sticker_bypass: bool,
    pub sticker_size: u32,
    pub transform_stickers: bool,
    pub compound: bool,
    pub stream_quality: bool,
    pub hyperlinks: bool,
    pub link_text: String,
    pub skip_embed_check: bool,
}

impl Default for Options {
    /// Vencord's defaults.
    fn default() -> Self {
        Self {
            emoji_bypass: true,
            emoji_size: DEFAULT_EMOJI_SIZE,
            transform_emojis: true,
            sticker_bypass: true,
            sticker_size: DEFAULT_STICKER_SIZE,
            transform_stickers: true,
            compound: false,
            stream_quality: true,
            hyperlinks: true,
            link_text: NAME.to_string(),
            skip_embed_check: false,
        }
    }
}

impl Options {
    pub fn new(s: &PluginSettings) -> Self {
        let size = |key: &str, default: u32| match s.number(key) {
            n if n >= 1.0 => n as u32,
            _ => default,
        };
        Self {
            emoji_bypass: s.bool("enableEmojiBypass"),
            emoji_size: size("emojiSize", DEFAULT_EMOJI_SIZE),
            transform_emojis: s.bool("transformEmojis"),
            sticker_bypass: s.bool("enableStickerBypass"),
            sticker_size: size("stickerSize", DEFAULT_STICKER_SIZE),
            transform_stickers: s.bool("transformStickers"),
            compound: s.bool("transformCompoundSentence"),
            stream_quality: s.bool("enableStreamQualityBypass"),
            hyperlinks: s.bool("useHyperLinks"),
            link_text: s.text("hyperLinkText"),
            skip_embed_check: s.bool("disableEmbedPermissionCheck"),
        }
    }

    /// Links are drawn as emoji or stickers.
    pub fn transforms(&self) -> bool {
        self.transform_emojis || self.transform_stickers
    }

    /// A custom emoji's picture, as Discord web's `getEmojiURL` names it
    /// (RustCord's `emoji_url`), with Vencord's `name` and `lossless`.
    pub fn emoji_url(&self, id: Id, name: &str, animated: bool) -> String {
        format!("https://cdn.discordapp.com/emojis/{id}.{}?size={}&name={}&lossless=true", if animated { "gif" } else { "png" }, self.emoji_size, encode(name))
    }

    /// A sticker's picture from Discord's media proxy (Vencord's `getStickerLink`).
    pub fn sticker_url(&self, id: Id, name: &str, gif: bool) -> String {
        format!("https://media.discordapp.net/stickers/{id}.{}?size={}&name={}&lossless=true", if gif { "gif" } else { "png" }, self.sticker_size, encode(name))
    }

    /// `url` as it goes in the message: `[name](url)`, or bare.
    pub fn markup(&self, url: &str, name: &str) -> String {
        if !self.hyperlinks {
            return url.to_string();
        }
        // (An emptied setting would leave a link with nothing to click.)
        let text = if self.link_text.trim().is_empty() { NAME } else { self.link_text.as_str() };
        format!("[{}]({url})", text.replace(NAME, name))
    }

    /// The message with each custom emoji `fake` names (given its id: its
    /// name and whether it's animated) swapped for a link to its picture,
    /// set apart by spaces from the words around it. Escaped emoji (`\<:a:1>`)
    /// and ones in code stay as they are. None when nothing changed.
    pub fn fake_emojis(&self, content: &str, mut fake: impl FnMut(Id) -> Option<(String, bool)>) -> Option<String> {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"<a?:\w+:(\d+)>").expect("valid regex"));
        let code = code_spans(content);
        let mut out = String::with_capacity(content.len());
        let mut last = 0;
        let mut changed = false;
        for m in re.captures_iter(content) {
            let whole = m.get(0).expect("match");
            let (start, end) = (whole.start(), whole.end());
            if content[..start].ends_with('\\') || code.iter().any(|r| r.contains(&start)) {
                continue;
            }
            let Some(id) = m[1].parse().ok().map(Id) else { continue };
            let Some((name, animated)) = fake(id) else { continue };
            out.push_str(&content[last..start]);
            // (Before it: what the message has become so far, as Vencord's
            // replacements see it one after another.)
            out.push_str(space_after(out.chars().next_back()));
            out.push_str(&self.markup(&self.emoji_url(id, &name, animated), &name));
            out.push_str(space_after(content[end..].chars().next()));
            last = end;
            changed = true;
        }
        changed.then(|| {
            out.push_str(&content[last..]);
            out
        })
    }

    /// The message a PNG or GIF sticker goes out as (Discord's sticker
    /// formats 1 and 4). None for APNG (2), which goes as a GIF file, and
    /// Lottie (3), which has no picture to link to.
    pub fn sticker_message(&self, id: Id, name: &str, format: u8) -> Option<String> {
        match format {
            1 | 4 => Some(self.markup(&self.sticker_url(id, name, format == 4), name)),
            _ => None,
        }
    }

    /// Whether an image embed of `content` only previews a fake emoji or
    /// sticker it shows itself (Vencord's `shouldIgnoreEmbed`).
    /// `gif_sticker` tells a GIF upload that is a sticker you know.
    pub fn hides_embed(&self, content: &str, embed_url: &str, gif_sticker: impl Fn(Id) -> bool) -> bool {
        let words: Vec<&str> = content.split(char::is_whitespace).collect();
        let only_link = hyperlink_only(content);
        if words.len() > 1 && !self.compound && !only_link {
            return false;
        }
        if !self.compound && !only_link && !words.iter().any(|w| *w == embed_url || hyperlink_target(w) == Some(embed_url)) {
            return false;
        }
        (self.transform_emojis && fake_emoji(embed_url).is_some())
            || (self.transform_stickers && (fake_sticker(embed_url).is_some() || gif_sticker_id(embed_url).is_some_and(&gif_sticker)))
    }

    /// The words of `content` that may be drawn as stickers (Vencord's
    /// `getStickerContentItems`): the whole message when it's one link,
    /// every word with compound sentences on. Links in `<>` (no preview)
    /// stay links.
    pub fn sticker_words<'a>(&self, content: &'a str) -> Vec<&'a str> {
        let words: Vec<&str> = content.split(char::is_whitespace).collect();
        let items = if self.compound || words.len() == 1 {
            words
        } else if hyperlink_only(content) {
            vec![content]
        } else {
            Vec::new()
        };
        items.into_iter().filter(|w| !w.contains("<http") && (self.compound || w.starts_with("http") || hyperlink_target(w).is_some())).collect()
    }
}

/// `content` links to a custom emoji's picture somewhere.
pub fn links_emoji(content: &str) -> bool {
    content.match_indices("http").any(|(i, _)| {
        let rest = &content[i..];
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | '<' | '>' | '|' | '*' | '~' | '`')).unwrap_or(rest.len());
        fake_emoji(&rest[..end]).is_some()
    })
}

/// A fake emoji's link: the emoji, whether it moves, and the name it was sent with.
#[derive(Clone, Debug, PartialEq)]
pub struct FakeEmoji {
    pub id: Id,
    pub animated: bool,
    pub name: Option<String>,
}

/// `url` is a custom emoji's picture on Discord's CDN (Vencord's
/// `/emojis/<id>.(png|webp|gif)`).
pub fn fake_emoji(url: &str) -> Option<FakeEmoji> {
    let u = cdn_url(url)?;
    let file = u.path().strip_prefix("/emojis/")?;
    let (id, ext) = file.split_once('.')?;
    if !matches!(ext, "png" | "webp" | "gif") {
        return None;
    }
    let animated = ext == "gif" || param(&u, "animated").as_deref() == Some("true");
    Some(FakeEmoji { id: digits(id)?, animated, name: param(&u, "name") })
}

/// `url` is a sticker's picture on Discord's CDN: the sticker, and the name it was sent with.
pub fn fake_sticker(url: &str) -> Option<(Id, Option<String>)> {
    let u = cdn_url(url)?;
    let (id, _) = u.path().strip_prefix("/stickers/")?.split_once('.')?;
    Some((digits(id)?, param(&u, "name")))
}

/// `url` is an uploaded `<number>.gif`, as an animated sticker is sent:
/// that number (a sticker's id if it's one you know).
pub fn gif_sticker_id(url: &str) -> Option<Id> {
    let u = cdn_url(url)?;
    let mut parts = u.path().strip_prefix("/attachments/")?.split('/');
    let (channel, attachment, file) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || digits(channel).is_none() || digits(attachment).is_none() {
        return None;
    }
    digits(file.strip_suffix(".gif")?)
}

/// The link in a `[text](https://…)` word or message.
pub fn hyperlink_target(s: &str) -> Option<&str> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\[.+?\]\((https?://.+?)\)").expect("valid regex"));
    re.captures(s).and_then(|c| c.get(1)).map(|m| m.as_str())
}

/// The whole message is one `[text](https://…)` link.
pub fn hyperlink_only(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^\[.+?\]\((https?://.+?)\)$").expect("valid regex"));
    re.is_match(s)
}

/// The link a word holds: its target if it's `[text](…)`, else the word.
pub fn word_url(word: &str) -> &str {
    hyperlink_target(word).unwrap_or(word)
}

/// Vencord's `getWordBoundary`: a space unless `next` is whitespace or nothing.
fn space_after(next: Option<char>) -> &'static str {
    match next {
        Some(c) if !c.is_whitespace() => " ",
        _ => "",
    }
}

/// Byte ranges inside backticks (inline code and code blocks), where
/// Discord doesn't read emoji.
fn code_spans(s: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    let mut open = None;
    for (i, c) in s.char_indices() {
        if c == '`' {
            match open.take() {
                Some(start) => spans.push(start..i),
                None => open = Some(i),
            }
        }
    }
    spans
}

/// URLSearchParams' encoding (what Vencord sends): letters, digits and
/// `*-._` as they are, spaces as `+`, the rest as %XX.
fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn cdn_url(url: &str) -> Option<url::Url> {
    let u = url::Url::parse(url).ok()?;
    CDN_HOSTS.contains(&u.host_str()?).then_some(u)
}

fn param(u: &url::Url, key: &str) -> Option<String> {
    u.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty())
}

fn digits(s: &str) -> Option<Id> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().map(Id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_off_with_vencords_defaults() {
        let p = FakeNitro;
        assert!(!p.meta().default_enabled, "every ported plugin starts off");
        let s = PluginSettings::new(p.settings(), Default::default());
        assert_eq!(Options::new(&s), Options::default());
    }

    #[test]
    fn emoji_and_sticker_links_name_the_picture() {
        let o = Options::default();
        assert_eq!(o.emoji_url(Id(123), "blob", false), "https://cdn.discordapp.com/emojis/123.png?size=48&name=blob&lossless=true");
        assert_eq!(o.emoji_url(Id(123), "blob", true), "https://cdn.discordapp.com/emojis/123.gif?size=48&name=blob&lossless=true");
        assert_eq!(o.sticker_url(Id(9), "Dog Champ!", false), "https://media.discordapp.net/stickers/9.png?size=160&name=Dog+Champ%21&lossless=true");
        assert_eq!(o.sticker_message(Id(9), "Wave", 4).as_deref(), Some("[Wave](https://media.discordapp.net/stickers/9.gif?size=160&name=Wave&lossless=true)"));
        assert_eq!(o.sticker_message(Id(9), "Wave", 2), None, "APNG goes as a file");
        assert_eq!(o.sticker_message(Id(9), "Wave", 3), None, "Lottie can't be faked");
        let bare = Options { hyperlinks: false, emoji_size: 64, ..Options::default() };
        assert_eq!(bare.markup("https://x", "a"), "https://x");
        let custom = Options { link_text: ":{{NAME}}:".into(), ..Options::default() };
        assert_eq!(custom.markup("https://x", "a"), "[:a:](https://x)");
        let empty = Options { link_text: " ".into(), ..Options::default() };
        assert_eq!(empty.markup("https://x", "a"), "[a](https://x)");
    }

    #[test]
    fn only_unusable_emoji_become_links_with_spaces_around_them() {
        let o = Options::default();
        let fake = |id: Id| (id == Id(2)).then(|| ("kekw".to_string(), false));
        let link = "[kekw](https://cdn.discordapp.com/emojis/2.png?size=48&name=kekw&lossless=true)";
        assert_eq!(o.fake_emojis("hi <:ok:1> <:kekw:2>", fake).as_deref(), Some(format!("hi <:ok:1> {link}").as_str()));
        assert_eq!(o.fake_emojis("a<:kekw:2>b", fake), Some(format!("a {link} b")));
        assert_eq!(o.fake_emojis("<:kekw:2><:kekw:2>", fake), Some(format!("{link} {link}")));
        assert_eq!(o.fake_emojis("<:ok:1>", fake), None);
        assert_eq!(o.fake_emojis(r"\<:kekw:2>", fake), None, "escaped");
        assert_eq!(o.fake_emojis("`<:kekw:2>`", fake), None, "in code");
        let animated = |_: Id| Some(("party".to_string(), true));
        assert_eq!(o.fake_emojis("<a:party:5>", animated).as_deref(), Some("[party](https://cdn.discordapp.com/emojis/5.gif?size=48&name=party&lossless=true)"));
    }

    #[test]
    fn links_are_read_back_as_emoji_and_stickers() {
        let e = fake_emoji("https://cdn.discordapp.com/emojis/2.webp?size=48&animated=true&name=kekw&quality=lossless").expect("emoji");
        assert_eq!(e, FakeEmoji { id: Id(2), animated: true, name: Some("kekw".into()) });
        assert_eq!(fake_emoji("https://cdn.discordapp.com/emojis/2.png").map(|e| (e.animated, e.name)), Some((false, None)));
        assert!(fake_emoji("https://example.com/emojis/2.png").is_none(), "only Discord's CDN");
        assert!(fake_emoji("https://cdn.discordapp.com/emojis/2.jpg").is_none());
        assert!(links_emoji("look [kekw](https://cdn.discordapp.com/emojis/2.png?size=48&name=kekw) ok"));
        assert!(links_emoji("||https://cdn.discordapp.com/emojis/2.gif||"));
        assert!(!links_emoji("https://cdn.discordapp.com/attachments/1/2/cat.png"));
        assert_eq!(fake_sticker("https://media.discordapp.net/stickers/9.png?size=160&name=Dog+Champ%21"), Some((Id(9), Some("Dog Champ!".into()))));
        assert_eq!(gif_sticker_id("https://cdn.discordapp.com/attachments/1/2/865264423663697941.gif?ex=1"), Some(Id(865264423663697941)));
        assert_eq!(gif_sticker_id("https://cdn.discordapp.com/attachments/1/2/cat.gif"), None);
    }

    #[test]
    fn sticker_words_and_hidden_previews_follow_compound_sentences() {
        let o = Options::default();
        let url = "https://media.discordapp.net/stickers/9.png?size=160&name=Wave&lossless=true";
        let link = format!("[Wave]({url})");
        assert_eq!(o.sticker_words(&link), vec![link.as_str()]);
        assert_eq!(o.sticker_words(&format!("[Big Wave]({url})")).len(), 1);
        assert!(o.sticker_words(&format!("look {link}")).is_empty());
        assert!(o.sticker_words(&format!("<{url}>")).is_empty(), "no preview asked for");
        let compound = Options { compound: true, ..Options::default() };
        assert_eq!(compound.sticker_words(&format!("look {link}")), vec!["look", link.as_str()]);

        let no = |_: Id| false;
        assert!(o.hides_embed(&link, url, no));
        assert!(o.hides_embed(url, url, no));
        assert!(!o.hides_embed(&format!("look {link}"), url, no));
        assert!(compound.hides_embed(&format!("look {link}"), url, no));
        assert!(!Options { transform_stickers: false, ..Options::default() }.hides_embed(&link, url, no));
        let gif = "https://cdn.discordapp.com/attachments/1/2/9.gif";
        assert!(o.hides_embed(gif, gif, |id| id == Id(9)));
        assert!(!o.hides_embed(gif, gif, no));
    }
}
