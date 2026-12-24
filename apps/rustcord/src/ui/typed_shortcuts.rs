//! Discord web's typed shortcuts, run when a message is sent from the box:
//! "+:name:" reacts to the channel's last message with that emoji, and
//! "s/old/new/" (with "g" on the end: every time) changes your last message,
//! or deletes it when nothing would be left. Neither is sent as a message.

use crate::app::{EditState, RustCord};
use discord::model::{Id, ReactionEmoji};

/// The emoji name in "+:name:" (spaces may follow; Discord's
/// `/^\+:(.+?): *$/`).
pub fn reaction_name(text: &str) -> Option<&str> {
    let name = text.strip_prefix("+:")?.trim_end_matches(' ').strip_suffix(':')?;
    (!name.is_empty() && !name.contains(['\n', '\r'])).then_some(name)
}

/// What "s/old/new/" asks for: the text to find, what goes in its place,
/// and whether every one is replaced ("g").
#[derive(Debug, PartialEq)]
pub struct Replace {
    pub old: String,
    pub new: String,
    pub all: bool,
}

/// Discord's `/^s\/([^\/\\]*(?:\\.[^\/\\]*)*)\/([^\/\\]*(?:\\.[^\/\\]*)*)(?:\/([g]*))?$/`:
/// two parts between slashes (a backslash keeps the next character in
/// one), then an optional slash and g's. In each part `\*`, `\?`, `\+` and
/// `\/` stand for the character itself; other backslashes stay.
pub fn replace_parts(text: &str) -> Option<Replace> {
    let mut rest = text.strip_prefix("s/")?.chars();
    let (old, closed) = part(&mut rest)?;
    if !closed {
        return None;
    }
    let (new, _) = part(&mut rest)?;
    let flags: String = rest.collect();
    if !flags.chars().all(|c| c == 'g') {
        return None;
    }
    Some(Replace { old, new, all: !flags.is_empty() })
}

/// One part, up to the slash that ends it (true) or the end of the text.
fn part(rest: &mut std::str::Chars) -> Option<(String, bool)> {
    let mut out = String::new();
    while let Some(c) = rest.next() {
        match c {
            '/' => return Some((out, true)),
            '\\' => {
                let c = rest.next().filter(|c| !matches!(c, '\n' | '\r'))?;
                if !matches!(c, '*' | '?' | '+' | '/') {
                    out.push('\\');
                }
                out.push(c);
            }
            c => out.push(c),
        }
    }
    Some((out, false))
}

/// `content` with `r` applied as JavaScript's `replace` / `replaceAll` with
/// a text pattern apply it: in the new text `$$` is a dollar, `$&` what was
/// found, `` $` `` what comes before it and `$'` what comes after.
pub fn apply(content: &str, r: &Replace) -> String {
    // (An empty pattern is found before every character and at the end.)
    let found: Vec<usize> = if r.old.is_empty() { content.char_indices().map(|(i, _)| i).chain(std::iter::once(content.len())).collect() } else { content.match_indices(&r.old).map(|(i, _)| i).collect() };
    let mut out = String::with_capacity(content.len());
    let mut last = 0;
    for i in found.into_iter().take(if r.all { usize::MAX } else { 1 }) {
        let end = i + r.old.len();
        out.push_str(&content[last..i]);
        let mut chars = r.new.chars().peekable();
        while let Some(c) = chars.next() {
            let swap = match (c, chars.peek()) {
                ('$', Some('$')) => Some("$"),
                ('$', Some('&')) => Some(r.old.as_str()),
                ('$', Some('`')) => Some(&content[..i]),
                ('$', Some('\'')) => Some(&content[end..]),
                _ => None,
            };
            match swap {
                Some(text) => {
                    out.push_str(text);
                    chars.next();
                }
                None => out.push(c),
            }
        }
        last = end;
    }
    out.push_str(&content[last..]);
    out
}

impl RustCord {
    /// The typed shortcuts for a message about to be sent: true when it was
    /// one (and nothing should be sent).
    pub fn typed_shortcut(&mut self, channel: Id, typed: &str) -> bool {
        // (With files waiting, it's a message with files.)
        if self.uploads.get(&channel).is_some_and(|u| !u.is_empty()) {
            return false;
        }
        if let Some(name) = reaction_name(typed) {
            return self.react_by_name(channel, name);
        }
        let Some(r) = replace_parts(typed) else { return false };
        // Your last message Discord lets you edit.
        let me = self.store.me_id();
        let last = self.store.messages.get(&channel).and_then(|cm| {
            cm.list.iter().rev().find(|m| Some(m.author.id) == me && matches!(m.kind, 0 | 19) && !m.meta.failed && !m.meta.pending && !m.meta.deleted).map(|m| (m.id, m.content.clone(), m.attachments.is_empty()))
        });
        if let Some((msg, content, bare)) = last {
            let text = apply(&content, &r);
            if text.trim().is_empty() && bare {
                self.delete_message(channel, msg);
            } else if text != content {
                self.submit_edit(EditState { channel, msg, text, focus: false });
            }
        }
        true
    }

    /// "+:name:": react to the channel's last message with the emoji of that
    /// name (this server's, a standard one, then another server's you may
    /// use). False when there's no such emoji or no message, so the text is
    /// sent as it is, as on Discord.
    fn react_by_name(&mut self, channel: Id, name: &str) -> bool {
        let Some(msg) = self.store.messages.get(&channel).and_then(|cm| cm.list.last()).map(|m| m.id) else { return false };
        let rules = self.emoji_rules(Some(channel));
        let usable = |g: Id, e: &discord::model::GuildEmoji| e.available != Some(false) && rules.access(g, e.animated, e.managed) == crate::features::EmojiAccess::Usable;
        let custom = |g: Id| {
            let e = self.store.guilds.get(&g)?.guild.emojis.iter().find(|e| e.name.as_deref() == Some(name) && usable(g, e))?;
            e.id.map(|id| ReactionEmoji { id: Some(id), name: e.name.clone(), animated: e.animated })
        };
        let here = rules.here;
        let emoji = here
            .and_then(custom)
            .or_else(|| crate::emoji::by_any_name(name).map(|e| ReactionEmoji { id: None, name: Some(e.to_string()), animated: false }))
            .or_else(|| self.store.guild_order.iter().filter(|g| Some(**g) != here).find_map(|g| custom(*g)));
        let Some(emoji) = emoji else { return false };
        // (Discord only adds: one you've already given stays.)
        if !self.my_reactions_with(channel, msg, &emoji, false).0 && self.toggle_reaction(channel, msg, emoji.clone(), false, crate::backend::react_from::MESSAGE) && emoji.id.is_none() {
            if let Some(e) = &emoji.name {
                self.use_emoji(e);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{apply, reaction_name, replace_parts, Replace};

    #[test]
    fn a_plus_and_an_emoji_name_is_a_reaction() {
        assert_eq!(reaction_name("+:thumbsup:"), Some("thumbsup"));
        assert_eq!(reaction_name("+:ferris:  "), Some("ferris"));
        assert_eq!(reaction_name("+::"), None);
        assert_eq!(reaction_name("+:thumbsup"), None);
        assert_eq!(reaction_name("hi +:thumbsup:"), None);
    }

    #[test]
    fn s_slash_replaces_in_the_last_message() {
        let r = |old: &str, new: &str, all| Replace { old: old.into(), new: new.into(), all };
        assert_eq!(replace_parts("s/teh/the"), Some(r("teh", "the", false)));
        assert_eq!(replace_parts("s/teh/the/"), Some(r("teh", "the", false)));
        assert_eq!(replace_parts("s/a/b/g"), Some(r("a", "b", true)));
        assert_eq!(replace_parts(r"s/1\/2/half/"), Some(r("1/2", "half", false)));
        assert_eq!(replace_parts(r"s/a\.b/c/"), Some(r(r"a\.b", "c", false)));
        assert_eq!(replace_parts("s/a/b/x"), None);
        assert_eq!(replace_parts("s/only"), None);
        assert_eq!(apply("teh cat teh", &r("teh", "the", false)), "the cat teh");
        assert_eq!(apply("teh cat teh", &r("teh", "the", true)), "the cat the");
        assert_eq!(apply("ab", &r("", "-", true)), "-a-b-");
        assert_eq!(apply("cost 5", &r("5", "$$5 ($&)", false)), "cost $5 (5)");
        assert_eq!(apply("hello", &r("hello", "", false)), "");
    }
}
