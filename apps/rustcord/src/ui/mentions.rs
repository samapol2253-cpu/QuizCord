//! "@" and "#" in the message box: Discord's member / role list and its
//! channel list above the composer (arrows move, Enter / Tab / a click
//! pick), which put "@username " or "#channel " in the box. On send those
//! names become real mentions (`<@id>`, `<@&id>`, `<#id>`), as do ones typed
//! out by hand.
//!
//! ":" works the same way for emoji: from two letters on, Discord's "Emoji
//! matching :sm" list, which puts the emoji itself in the box.
//!
//! "@time" and "@game" are in the "@" list too, as on Discord: what's typed
//! after "@time " is read as a time (`crate::time_query`) and offered in each
//! `<t:…>` style; after "@game ", Discord's game search (`game_mentions`).

use super::game_mentions::{self, Hit};
use super::paint_avatar;
use crate::app::RustCord;
use crate::features::MentionQuery;
use crate::store::ListItem;
use discord::model::{channel_kind, Id, User};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Order, Rect, Sense, Stroke};
use std::collections::HashSet;

const MENTION_EVERYONE: u64 = 1 << 17;
/// Discord lists at most this many members, then the roles.
const MAX_MEMBERS: usize = 10;
const MAX_ROLES: usize = 5;
/// Likewise the "#" list (text channels and threads).
const MAX_TEXT: usize = 10;
/// Discord's ":" list: 10 emoji, or 50 when stickers aren't offered with
/// them (Settings > Chat > "Show stickers in autocomplete results").
const MAX_EMOJI: usize = 10;
const MAX_EMOJI_ALONE: usize = 50;
// Discord web's autocomplete, measured 2026-11-17: the box is 8 px in from
// the composer's left edge and 16 px from its right, 8 px above it, with 5 px
// corners and 8 px of padding at the bottom. A title block is 42.7 px (14 px
// medium text, sentence case); a member row 40 px (24 px avatar), any other
// row 36 px, an emoji row 31 px (20 px picture); groups are split by a 17 px
// gap with a line through it. Names are 16 px regular, the text on the right
// 12 px.
const ROW_MEMBER: f32 = 40.0;
const ROW: f32 = 36.0;
const ROW_EMOJI: f32 = 31.0;
/// A sticker row: the 40 px sticker and 4 px above and below.
const ROW_STICKER: f32 = 48.0;
/// The list stops at 490 px (and 120 px short of the window's top above
/// the message box), then scrolls.
const MAX_HEIGHT: f32 = 490.0;
const TITLE: f32 = 42.7;
const DIVIDER: f32 = 17.0;
const PAD_BOTTOM: f32 = 8.0;

/// The "@word" or "#word" ending at the caret (a character index), if the
/// caret is in one: the sigil, its index and the word. The sigil has to
/// start a word, so an e-mail address isn't one.
pub fn query_at(text: &str, caret: usize) -> Option<(char, usize, String)> {
    let chars: Vec<char> = text.chars().take(caret).collect();
    if chars.len() < caret {
        return None;
    }
    let at = chars.iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
    let sigil = *chars.get(at).filter(|c| matches!(c, '@' | '#' | ':'))?;
    if caret - at > 33 {
        return None;
    }
    let query: String = chars[at + 1..].iter().collect();
    // An emoji name: two letters at least, and nothing a smiley has (":-)").
    if sigil == ':' && (query.chars().count() < 2 || !query.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '+')) {
        return None;
    }
    Some((sigil, at, query))
}

/// "+:word" from the very start of the message box up to the caret
/// (Discord's "+:" reaction shortcut): 'R', 0 and the word.
pub fn reaction_at(text: &str, caret: usize) -> Option<(char, usize, String)> {
    let chars: Vec<char> = text.chars().take(caret).collect();
    if chars.len() < caret || chars.len() < 2 || chars[0] != '+' || chars[1] != ':' {
        return None;
    }
    let word: String = chars[2..].iter().collect();
    (word.chars().count() <= 32 && !word.contains(|c: char| c.is_whitespace() || c == ':')).then_some(('R', 0, word))
}

/// The words after "@time " or "@game " up to the caret, if the caret is
/// in them: 'T' or 'G', the "@"'s index and the words (at most 100
/// characters, on one line). The "@" nearest the caret that starts a word
/// has to be that one.
pub fn inline_at(text: &str, caret: usize) -> Option<(char, usize, String)> {
    let chars: Vec<char> = text.chars().take(caret).collect();
    if chars.len() < caret {
        return None;
    }
    let line = chars.iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
    let at = (line..chars.len()).rev().find(|&i| chars[i] == '@' && (i == line || chars[i - 1].is_whitespace()))?;
    let word: String = chars.get(at + 1..at + 6)?.iter().collect::<String>().to_lowercase();
    let sigil = match word.as_str() {
        "time " => 'T',
        "game " => 'G',
        _ => return None,
    };
    let words = &chars[at + 6..];
    (words.len() <= 100).then(|| (sigil, at, words.iter().collect()))
}

/// Is `query` a whole word of `name` (Discord's `(^|_|[A-Z])query s?([A-Z]|_|$)`):
/// after its start, an underscore or a capital, and before its end, an
/// underscore or a capital (a plural "s" allowed)?
fn whole_word(name: &str, query: &str) -> bool {
    if query.is_empty() {
        return false;
    }
    let ends = |rest: &str| rest.is_empty() || rest.starts_with('_') || rest.starts_with(|c: char| c.is_ascii_uppercase());
    name.match_indices(query).any(|(i, _)| {
        let before = name[..i].chars().next_back();
        let rest = &name[i + query.len()..];
        (before.is_none() || before == Some('_') || before.is_some_and(|c| c.is_ascii_uppercase())) && (ends(rest) || rest.strip_prefix('s').is_some_and(ends))
    })
}

/// Discord's weeks start on Sunday in these languages, Monday in the rest.
fn sunday_first() -> bool {
    matches!(crate::i18n::locale(), "en-US" | "hi" | "ja" | "ko" | "pt-BR" | "th")
}

/// Are `needle`'s characters all in `hay`, in that order?
fn in_order(hay: &str, needle: &str) -> bool {
    let mut rest = hay.chars();
    needle.chars().all(|n| rest.any(|h| h == n))
}

/// What a user is typed as in the box: the username (with the old #tag where
/// an account still has one, as bots do).
pub(crate) fn user_tag(u: &User) -> String {
    match u.discriminator.as_deref().filter(|d| !d.is_empty() && d.chars().any(|c| c != '0')) {
        Some(d) => format!("{}#{d}", u.username),
        None => u.username.clone(),
    }
}

enum Entry {
    User { user: User, nick: Option<String> },
    Role { name: String, color: u32 },
    Everyone,
    Here,
    Channel { name: String, kind: u8, category: Option<String> },
    /// `text` is what goes in the box: the emoji, or `<:name:id>`.
    Emoji { name: String, url: String, text: String, unicode: bool, from: Option<String> },
    /// Picking one sends it straight away.
    Sticker(super::expression::StickerHit),
    /// "@game" and "@time", which start those searches.
    GameSearch,
    TimeSearch,
    /// A time in one `<t:…>` style (`group`: its block in the list).
    Stamp { unix: i64, style: char, note: Option<&'static str>, group: u8 },
    Game(Hit),
}

impl Entry {
    /// The text that goes into the message box.
    fn insert(&self) -> String {
        match self {
            Entry::User { user, .. } => format!("@{} ", user_tag(user)),
            Entry::Role { name, .. } => format!("@{name} "),
            Entry::Everyone => "@everyone ".into(),
            Entry::Here => "@here ".into(),
            Entry::Channel { name, .. } => format!("#{name} "),
            Entry::Emoji { text, .. } => format!("{text} "),
            Entry::GameSearch => "@game ".into(),
            Entry::TimeSearch => "@time ".into(),
            Entry::Stamp { unix, style, .. } => format!("<t:{unix}:{style}> "),
            Entry::Game(g) => format!("@{} ", g.name),
            // (The ":query" goes; the sticker is sent.)
            Entry::Sticker(_) => String::new(),
        }
    }
}

/// `text` with each "@name" (or "#name": `sigil`) from `names` (name →
/// mention) made a real mention. The longest name wins ("@Mod Team" over "@Mod"), it has to be a
/// whole word, and code spans are left alone.
fn replace_names(text: &str, sigil: char, names: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut code = false;
    let mut prev: Option<char> = None;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '`' {
            code = !code;
        }
        if c == sigil && !code && prev.map_or(true, char::is_whitespace) {
            let after = &rest[1..];
            let hit = names
                .iter()
                .filter(|(name, _)| {
                    !name.is_empty()
                        && after.get(..name.len()).is_some_and(|s| s.eq_ignore_ascii_case(name))
                        && !after[name.len()..].chars().next().is_some_and(|n| n.is_alphanumeric() || n == '_' || (sigil == '#' && n == '-'))
                })
                .max_by_key(|(name, _)| name.len());
            if let Some((name, mention)) = hit {
                out.push_str(mention);
                prev = name.chars().last();
                rest = &after[name.len()..];
                continue;
            }
        }
        out.push(c);
        prev = Some(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

impl RustCord {
    /// Everyone RustCord knows who can be mentioned in a channel, most recent
    /// speakers first: (user, server nickname).
    pub(super) fn mention_pool(&self, ch: Id) -> Vec<(User, Option<String>)> {
        let Some(channel) = self.store.channels.get(&ch) else { return Vec::new() };
        let mut seen: HashSet<Id> = HashSet::new();
        let mut out: Vec<(User, Option<String>)> = Vec::new();
        let Some(guild) = channel.guild_id else {
            for u in channel.recipients.iter().chain(self.store.me.as_ref()) {
                if seen.insert(u.id) {
                    out.push((u.clone(), None));
                }
            }
            return out;
        };
        let nick = |id: Id| self.store.members.get(&(guild, id)).and_then(|m| m.nick.clone());
        if let Some(cm) = self.store.messages.get(&ch) {
            // (Webhooks post under made-up users: nobody to mention.)
            for m in cm.list.iter().rev().filter(|m| m.webhook_id.is_none()) {
                if seen.insert(m.author.id) {
                    let n = nick(m.author.id).or_else(|| m.member.as_ref().and_then(|p| p.nick.clone()));
                    out.push((m.author.clone(), n));
                }
            }
        }
        if let Some(list) = self.store.list_id_for(ch).and_then(|key| self.store.member_lists.get(&key)) {
            for item in list.items.iter().flatten() {
                if let ListItem::Member { user, nick, .. } = item {
                    if seen.insert(user.id) {
                        out.push((user.clone(), nick.clone()));
                    }
                }
            }
        }
        for ((g, uid), info) in &self.store.members {
            if *g == guild && !seen.contains(uid) {
                if let Some(u) = self.store.users.get(uid) {
                    seen.insert(*uid);
                    out.push((u.clone(), info.nick.clone()));
                }
            }
        }
        out
    }

    /// The server's channels "#" can name: the text-like ones you can see (in
    /// sidebar order), then its threads. Discord's list has no voice channels.
    pub(super) fn channel_pool(&self, ch: Id) -> Vec<&discord::model::Channel> {
        let Some(guild) = self.store.channels.get(&ch).and_then(|c| c.guild_id) else { return Vec::new() };
        let mut out: Vec<&discord::model::Channel> = self
            .store
            .channels
            .values()
            .filter(|c| c.guild_id == Some(guild) && c.kind != channel_kind::GUILD_CATEGORY && !channel_kind::is_voice(c.kind))
            .filter(|c| c.name.as_deref().is_some_and(|n| !n.is_empty()))
            .filter(|c| match (channel_kind::is_thread(c.kind), c.parent_id.and_then(|p| self.store.channels.get(&p))) {
                // A thread is seen by whoever sees its channel.
                (true, Some(parent)) => self.store.can_view(parent),
                (true, None) => false,
                (false, _) => self.store.can_view(c),
            })
            .collect();
        let cat_pos = |c: &discord::model::Channel| c.parent_id.and_then(|p| self.store.channels.get(&p)).map_or(-1, |p| p.position);
        out.sort_by_key(|c| (channel_kind::is_thread(c.kind), cat_pos(c), c.position, c.id));
        out
    }

    /// The list for "#query": names starting with it, then containing it,
    /// then merely having its letters in order ("#te" finds "thesis"), as
    /// Discord's does.
    fn channel_entries(&self, ch: Id, query: &str) -> Vec<Entry> {
        let q = query.to_lowercase();
        let mut hits: Vec<(u8, &discord::model::Channel)> = self
            .channel_pool(ch)
            .into_iter()
            .filter_map(|c| {
                let name = c.name.as_deref()?.to_lowercase();
                let rank = if name.starts_with(&q) {
                    0
                } else if name.contains(&q) {
                    1
                } else if in_order(&name, &q) {
                    2
                } else {
                    return None;
                };
                Some((rank, c))
            })
            .collect();
        // (A stable sort: sidebar order survives within a rank.)
        hits.sort_by_key(|(rank, _)| *rank);
        hits.into_iter()
            .take(MAX_TEXT)
            .map(|(_, c)| Entry::Channel {
                name: c.name.clone().unwrap_or_default(),
                kind: c.kind,
                // (A thread's channel, or a channel's category.)
                category: c.parent_id.and_then(|p| self.store.channels.get(&p)).and_then(|p| p.name.clone()),
            })
            .collect()
    }

    /// The list for ":query", ranked as Discord's emoji search ranks: a
    /// name with the text in it (underscores aside) or, for a standard
    /// emoji, a word that describes it; 1 point, 4 more for the name itself,
    /// 2 for a whole word of it, 1 for its start, times how much you use
    /// it (its frecency ÷ 100, when over 1); then by name. Emoji you can't
    /// use here (Nitro-locked, or other servers' where the channel forbids
    /// them) aren't offered, unless FakeNitro sends them as links.
    fn emoji_entries(&self, ch: Id, query: &str) -> Vec<Entry> {
        let hits = self.emoji_hits(ch, query, false).into_iter();
        // Discord's: with stickers, 4 at least (8 less one per emoji found,
        // of 10) and 6 emoji at least; without, up to 50 emoji.
        if !self.account_proto.bool(&[6, 28]).unwrap_or(false) {
            return hits.take(MAX_EMOJI_ALONE).collect();
        }
        let hits: Vec<Entry> = hits.take(MAX_EMOJI).collect();
        let found = hits.len();
        let stickers: Vec<Entry> = self.sticker_matches(ch, query).into_iter().take(4.max(8_usize.saturating_sub(found))).map(Entry::Sticker).collect();
        let mut list: Vec<Entry> = hits.into_iter().take(6.max(MAX_EMOJI.saturating_sub(stickers.len()))).collect();
        list.extend(stickers);
        list
    }

    /// Every emoji matching `query`, best first (see [`Self::emoji_entries`]).
    /// For a reaction (`reacting`), FakeNitro can't help, and how often you
    /// react with one counts instead of how often you send it.
    fn emoji_hits(&self, ch: Id, query: &str, reacting: bool) -> Vec<Entry> {
        let rules = if reacting { self.emoji_rules(Some(ch)) } else { self.message_emoji_rules(Some(ch)) };
        let q = query.to_lowercase();
        let squeezed: String = q.chars().filter(|c| !matches!(c, ' ' | '_')).collect();
        let has = |name: &str| name.to_lowercase().replace('_', "").contains(&squeezed);
        let now = crate::app::now_ms();
        let uses = self.compose.frecency.as_ref().map(|f| if reacting { &f.reaction_emoji } else { &f.emoji });
        let score = |name: &str, key: &str| -> f64 {
            let low = name.to_lowercase();
            let points = 1 + 4 * u8::from(low == q) + 2 * u8::from(whole_word(&low, &q) || whole_word(name, &q)) + u8::from(low.starts_with(&q));
            let used = uses.and_then(|u| u.get(key)).map_or(0.0, |u| u.frecency(now));
            f64::from(points) * (used / 100.0).max(1.0)
        };
        let here = rules.here;
        let mut hits: Vec<(f64, String, Entry)> = Vec::new();
        for gid in here.iter().chain(self.store.guild_order.iter().filter(|g| Some(**g) != here)) {
            let Some(g) = self.store.guilds.get(gid) else { continue };
            let usable = |e: &&discord::model::GuildEmoji| rules.access(*gid, e.animated, e.managed) == crate::features::EmojiAccess::Usable;
            for e in g.guild.emojis.iter().filter(|e| e.available != Some(false) || rules.fake).filter(usable) {
                let (Some(id), Some(name)) = (e.id, e.name.as_ref()) else { continue };
                if !has(name) {
                    continue;
                }
                let text = format!("<{}:{name}:{id}>", if e.animated { "a" } else { "" });
                let entry = Entry::Emoji { name: name.clone(), url: discord::model::emoji_url(id, false, 48), text, unicode: false, from: Some(g.guild.name.clone()) };
                hits.push((score(name, &id.to_string()), name.clone(), entry));
            }
        }
        for (emoji, name) in crate::emoji_data::CATEGORIES.iter().flat_map(|(_, items)| items.iter()) {
            if has(name) || crate::emoji::described_by(emoji, &q) {
                let toned = crate::emoji::in_chosen_tone(emoji);
                let entry = Entry::Emoji { name: name.to_string(), url: crate::emoji::twemoji_url(&toned), text: toned.to_string(), unicode: true, from: None };
                hits.push((score(name, name), name.to_string(), entry));
            }
        }
        hits.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        hits.into_iter().map(|(_, _, e)| e).collect()
    }

    /// The list for "@query": matching members (names starting with it
    /// first), then @everyone / @here and the roles you may mention.
    fn mention_entries(&self, ch: Id, sigil: char, query: &str) -> Vec<Entry> {
        if sigil == '#' {
            return self.channel_entries(ch, query);
        }
        if sigil == ':' {
            return self.emoji_entries(ch, query);
        }
        // "+:": the emoji to react to the last message with, where you may
        // add reactions (as Discord asks: Add Reactions, or a DM).
        if sigil == 'R' {
            let allowed = self.store.channels.get(&ch).is_some_and(|c| {
                c.guild_id.is_none() || self.store.channel_perms(c).is_none_or(|p| p & discord::model::permissions::ADD_REACTIONS != 0)
            });
            return if allowed { self.emoji_hits(ch, query, true).into_iter().take(MAX_EMOJI_ALONE).collect() } else { Vec::new() };
        }
        if sigil == 'T' {
            let mut group = 0;
            let rows = crate::time_query::suggestions(query, chrono::Local::now(), sunday_first());
            return rows
                .into_iter()
                .filter_map(|r| match r {
                    crate::time_query::Row::Stamp { unix, style, note } => Some(Entry::Stamp { unix, style, note, group }),
                    crate::time_query::Row::Divider => {
                        group += 1;
                        None
                    }
                })
                .collect();
        }
        if sigil == 'G' {
            return self.compose.games.shown(query).into_iter().map(Entry::Game).collect();
        }
        let Some(channel) = self.store.channels.get(&ch) else { return Vec::new() };
        let q = query.to_lowercase();
        let rank = |names: &[&str]| -> Option<u8> {
            let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
            if lower.iter().any(|n| n.starts_with(&q)) {
                Some(0)
            } else if lower.iter().any(|n| n.contains(&q)) {
                Some(1)
            } else {
                None
            }
        };
        let mut users: Vec<(u8, User, Option<String>)> = self
            .mention_pool(ch)
            .into_iter()
            .filter_map(|(u, nick)| {
                let r = rank(&[u.username.as_str(), u.global_name.as_deref().unwrap_or(""), nick.as_deref().unwrap_or("")])?;
                Some((r, u, nick))
            })
            .collect();
        users.sort_by_key(|(r, _, _)| *r);
        let mut out: Vec<Entry> = users.into_iter().take(MAX_MEMBERS).map(|(_, user, nick)| Entry::User { user, nick }).collect();

        let everyone = match channel.guild_id {
            Some(_) => self.store.channel_perms(channel).map_or(true, |p| p & MENTION_EVERYONE != 0),
            None => channel.kind == channel_kind::GROUP_DM,
        };
        // (Discord matches these loosely: "@ti" finds "@time".)
        if everyone {
            if in_order("everyone", &q) {
                out.push(Entry::Everyone);
            }
            if in_order("here", &q) {
                out.push(Entry::Here);
            }
        }
        // Settings → Chat → "Show games in autocomplete results".
        if self.account_proto.bool(&[6, 39]).unwrap_or(true) && in_order("game", &q) {
            out.push(Entry::GameSearch);
        }
        if in_order("time", &q) {
            out.push(Entry::TimeSearch);
        }
        if let Some(g) = channel.guild_id.and_then(|g| self.store.guilds.get(&g)) {
            let mut roles: Vec<(u8, &discord::model::Role)> = g
                .guild
                .roles
                .iter()
                .filter(|r| r.id != g.guild.id && (r.mentionable || everyone))
                .filter_map(|r| Some((rank(&[r.name.as_str()])?, r)))
                .collect();
            roles.sort_by_key(|(rank, r)| (*rank, -r.position));
            out.extend(roles.into_iter().take(MAX_ROLES).map(|(_, r)| Entry::Role { name: r.name.clone(), color: r.color }));
        }
        out
    }

    /// The text about to be sent, with its "@username", "@Role" and
    /// "#channel" turned into mentions Discord delivers (`<@id>`, `<@&id>`,
    /// `<#id>`).
    pub fn resolve_mentions(&self, text: &str, ch: Id) -> String {
        let text = if text.contains('#') {
            let names: Vec<(String, String)> =
                self.channel_pool(ch).iter().map(|c| (c.name.clone().unwrap_or_default(), format!("<#{}>", c.id))).collect();
            replace_names(text, '#', &names)
        } else {
            text.to_string()
        };
        let text = text.as_str();
        if !text.contains('@') {
            return text.to_string();
        }
        let mut names: Vec<(String, String)> = self.mention_pool(ch).iter().map(|(u, _)| (user_tag(u), format!("<@{}>", u.id))).collect();
        let guild = self.store.channels.get(&ch).and_then(|c| c.guild_id).and_then(|g| self.store.guilds.get(&g));
        if let Some(g) = guild {
            names.extend(g.guild.roles.iter().filter(|r| r.id != g.guild.id).map(|r| (r.name.clone(), format!("<@&{}>", r.id))));
        }
        // (These two already are what Discord wants; listed so "@everyone"
        // never matches a role or user called "every".)
        names.push(("everyone".into(), "@everyone".into()));
        names.push(("here".into(), "@here".into()));
        // Games picked from "@game": Discord's `<@$id>`. (Last: a game
        // picked wins over a name as long.)
        names.extend(self.compose.games.picked.iter().map(|(name, id)| (name.clone(), format!("<@${id}>"))));
        replace_names(text, '@', &names)
    }

    /// Arrows / Enter / Tab / Escape for the list, taken before the message
    /// box sees them. True while the list has them.
    pub(super) fn mention_keys(&mut self, ui: &egui::Ui, ch: Id) -> bool {
        let Some(m) = self.compose.mention.as_ref().filter(|m| m.channel == ch) else { return false };
        if self.compose.mention_rows == 0 {
            return false;
        }
        let start = m.start;
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
                self.compose.mention_nav += 1;
                self.compose.mention_follow = true;
            }
            if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
                self.compose.mention_nav -= 1;
                self.compose.mention_follow = true;
            }
            if i.consume_key(egui::Modifiers::NONE, Key::Tab) || i.consume_key(egui::Modifiers::NONE, Key::Enter) {
                self.compose.mention_pick = true;
            }
            if i.consume_key(egui::Modifiers::NONE, Key::Escape) {
                self.compose.mention_dismissed = Some((ch, start));
            }
        });
        true
    }

    /// Note the "@word" / "#word" at the message box's caret (once it has drawn).
    pub(super) fn track_mention(&mut self, ctx: &egui::Context, ch: Id, id: egui::Id, draft: &str) {
        let caret = egui::TextEdit::load_state(ctx, id)
            .and_then(|s| s.cursor.char_range())
            .filter(|r| r.primary.index == r.secondary.index)
            .map(|r| r.primary.index);
        let now = caret.and_then(|c| reaction_at(draft, c).or_else(|| query_at(draft, c)).or_else(|| inline_at(draft, c)).map(|(sigil, start, query)| MentionQuery { channel: ch, sigil, start, end: c, query }));
        // A different word: the highlight goes back to the first match.
        if now != self.compose.mention {
            self.compose.mention_sel = 0;
            self.compose.mention_follow = true;
        }
        self.compose.mention = now;
    }

    pub(super) fn mention_list_ui(&mut self, ctx: &egui::Context) {
        let query = match (self.compose.composer_rect, self.compose.mention.clone()) {
            // (Not while the emoji, sticker or GIF picker is open, as on Discord.)
            (Some((ch, rect)), Some(m)) if m.channel == ch && Some(ch) == self.current_channel && self.compose.command.is_none() && self.compose.expression.is_none() => Some((rect, m)),
            _ => None,
        };
        let Some((composer, m)) = query else {
            self.compose.mention_dismissed = None;
            self.compose.mention_rows = 0;
            self.compose.mention_pick = false;
            return;
        };
        let ch = m.channel;
        if self.compose.mention_dismissed == Some((ch, m.start)) {
            self.compose.mention_rows = 0;
            self.compose.mention_pick = false;
            return;
        }
        self.compose.mention_dismissed = None;
        let guild = self.store.channels.get(&ch).and_then(|c| c.guild_id);
        // Members RustCord hasn't met yet: ask Discord for ones matching the text
        // (they arrive as a member chunk and show up on a later frame).
        if let Some(g) = guild.filter(|_| m.sigil == '@' && !m.query.is_empty()) {
            let key = (g, m.query.clone());
            if self.compose.mention_searched.as_ref() != Some(&key) {
                self.backend.send(crate::backend::Command::SearchMembers { guild: g, query: m.query.clone() });
                self.compose.mention_searched = Some(key);
            }
        }
        // "@game": Discord's search, asked as its web app asks.
        if m.sigil == 'G' {
            let (ask, waiting) = self.compose.games.tick(&m.query, std::time::Instant::now());
            if let Some(words) = ask {
                self.api(&format!("{}{words}", game_mentions::TAG), reqwest::Method::GET, game_mentions::path(&words), None);
            }
            if waiting {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
        // Stickers in the ":" list: Discord's own packs are asked for then, as
        // its web app asks.
        if m.sigil == ':' && self.account_proto.bool(&[6, 28]).unwrap_or(false) {
            self.ask_sticker_packs();
        }
        let entries = self.mention_entries(ch, m.sigil, &m.query);
        self.compose.mention_rows = entries.len();
        if entries.is_empty() {
            self.compose.mention_pick = false;
            return;
        }
        let t = self.theme.clone();
        let n = entries.len() as i64;
        let sel = (self.compose.mention_sel as i64 + self.compose.mention_nav as i64).rem_euclid(n) as usize;
        self.compose.mention_sel = sel;
        self.compose.mention_nav = 0;
        let mut chosen = std::mem::take(&mut self.compose.mention_pick).then_some(sel);

        // What the box holds, top to bottom: a title, the rows, and a line
        // between the groups of "@" (members / @everyone and @here / roles).
        enum Item {
            Title(String),
            Divider,
            Row(usize, f32),
        }
        let group = |e: &Entry| match e {
            Entry::User { .. } => 0,
            Entry::Everyone | Entry::Here | Entry::GameSearch | Entry::TimeSearch => 1,
            Entry::Role { .. } => 2,
            Entry::Channel { .. } | Entry::Emoji { .. } | Entry::Game(_) => 3,
            Entry::Sticker(_) => 4,
            Entry::Stamp { group, .. } => 3 + *group,
        };
        let title = match (m.sigil, m.query.is_empty()) {
            ('#', true) => Some(crate::i18n::tr("Text Channels").to_string()),
            ('#', false) => Some(crate::i18n::trf("Text channels matching #{query}", &[("query", &m.query)])),
            (':', _) => matches!(entries.first(), Some(Entry::Emoji { .. })).then(|| crate::i18n::trf("Emoji matching :{query}", &[("query", &m.query)])),
            ('R', true) => Some(crate::i18n::tr("Emoji").to_string()),
            ('R', false) => Some(crate::i18n::trf("Add reaction {query}", &[("query", &format!("+:{}", m.query))])),
            ('T', true) => Some(crate::i18n::tr("Time formats").to_string()),
            ('T', false) => Some(crate::i18n::trf("Time formats for {query}", &[("query", &m.query)])),
            ('G', true) => Some(crate::i18n::tr("Games").to_string()),
            ('G', false) => Some(crate::i18n::trf("Games matching {prefix}", &[("prefix", &format!("@{}", m.query))])),
            (_, true) => entries.iter().any(|e| group(e) == 0).then(|| crate::i18n::tr("Members").to_string()),
            (_, false) => entries.iter().any(|e| group(e) == 0).then(|| crate::i18n::trf("Members matching @{query}", &[("query", &m.query)])),
        };
        let mut items: Vec<Item> = title.into_iter().map(Item::Title).collect();
        for (i, e) in entries.iter().enumerate() {
            if i > 0 && group(e) != group(&entries[i - 1]) {
                items.push(Item::Divider);
            }
            // (The stickers have a title of their own.)
            if matches!(e, Entry::Sticker(_)) && (i == 0 || !matches!(entries[i - 1], Entry::Sticker(_))) {
                items.push(Item::Title(crate::i18n::trf("Stickers matching {query}", &[("query", &m.query)])));
            }
            let h = match e {
                Entry::User { .. } => ROW_MEMBER,
                Entry::Emoji { .. } => ROW_EMOJI,
                Entry::Sticker(_) => ROW_STICKER,
                _ => ROW,
            };
            items.push(Item::Row(i, h));
        }
        let height: f32 = items
            .iter()
            .map(|it| match it {
                Item::Title(_) => TITLE,
                Item::Divider => DIVIDER,
                Item::Row(_, h) => *h,
            })
            .sum::<f32>()
            + PAD_BOTTOM
            + if matches!(items.first(), Some(Item::Title(_))) { 0.0 } else { 8.0 };
        // Discord's: at most 490 px, and 120 px short of the window's top.
        let view = height.min(MAX_HEIGHT.min(ctx.screen_rect().height() - 120.0 - composer.height())).max(height.min(ROW));
        let rect = Rect::from_min_max(pos2(composer.left() + 8.0, composer.top() - 8.0 - view), pos2(composer.right() - 16.0, composer.top() - 8.0));
        let small = FontId::proportional(12.0);
        // (Arrows and a new query bring the highlighted row into sight.)
        let follow = std::mem::take(&mut self.compose.mention_follow);
        egui::Area::new(egui::Id::new("mention_list")).order(Order::Foreground).fixed_pos(rect.min).show(ctx, |ui| {
            ui.expand_to_include_rect(rect);
            let outer = ui.painter().clone();
            // Discord: a 1 px ring of white at 8 % and a soft shadow below.
            outer.add(egui::epaint::Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(61) }.as_shape(rect, 5.0));
            outer.rect_filled(rect, 5.0, t.surface_high);
            outer.rect_stroke(rect.expand(0.5), 5.5, Stroke::new(1.0_f32, crate::style::rgba(255, 255, 255, 20)));
            // (A click on the list itself isn't a click "elsewhere" for the chat.)
            ui.interact(rect, egui::Id::new("mention_list_bg"), Sense::click());
            let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            lui.set_clip_rect(rect.shrink(1.0));
            egui::ScrollArea::vertical().id_salt("mention_scroll").max_height(rect.height()).auto_shrink([false, false]).show(&mut lui, |ui| {
                let rect = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover()).0;
                let p = ui.painter().clone();
                let mut y = rect.top() + if matches!(items.first(), Some(Item::Title(_))) { 0.0 } else { 8.0 };
                for item in &items {
                    let (i, h) = match item {
                        Item::Title(text) => {
                            p.with_clip_rect(rect).text(pos2(rect.left() + 8.0, y + 21.3), Align2::LEFT_CENTER, text, crate::style::medium(14.0), t.header_secondary);
                            y += TITLE;
                            continue;
                        }
                        Item::Divider => {
                            p.hline(rect.left()..=rect.right(), (y + 8.0).round() + 0.5, Stroke::new(1.0_f32, t.border_subtle));
                            y += DIVIDER;
                            continue;
                        }
                        Item::Row(i, h) => (*i, *h),
                    };
                    let e = &entries[i];
                    let row = Rect::from_min_size(pos2(rect.left() + 8.0, y), vec2(rect.width() - 16.0, h));
                    y += h;
                    let resp = ui.interact(row, egui::Id::new(("mention_row", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
                        self.compose.mention_sel = i;
                    }
                    if i == self.compose.mention_sel {
                        p.rect_filled(row, 3.0, t.bg_hover);
                        if follow {
                            ui.scroll_to_rect(row, None);
                        }
                    }
                    let rp = p.with_clip_rect(row);
                    let mid = row.center().y;
                    // A time and a game are laid out as Discord lays them out.
                    match e {
                        Entry::Stamp { unix, style, note, .. } => {
                            // The time as a message shows it (a pill, 2 px padding,
                            // 3 px corners); its note 16 px after it, 106 px in at least.
                            let galley = rp.layout_no_wrap(super::format_unix(*unix, *style).to_string(), FontId::proportional(16.0), t.header_primary);
                            let pill = Rect::from_min_size(pos2(row.left() + 8.0, mid - galley.size().y / 2.0), vec2(galley.size().x + 4.0, galley.size().y));
                            rp.rect_filled(pill, 3.0, crate::style::rgba(151, 151, 159, 41));
                            rp.galley(pos2(pill.left() + 2.0, pill.top()), galley, t.header_primary);
                            if let Some(note) = note {
                                let x = (pill.right() + 16.0).max(row.left() + 106.0);
                                rp.text(pos2(x, mid), Align2::LEFT_CENTER, crate::i18n::tr(note), small.clone(), t.header_secondary);
                            }
                        }
                        Entry::Game(g) => {
                            // Its 16 px icon, the name 8 px on, and on the right the
                            // platforms it's on (desktop, mobile, console, Roblox).
                            let ic = Rect::from_min_size(pos2(row.left() + 8.0, mid - 8.0), vec2(16.0, 16.0));
                            rp.rect_filled(ic, 0.0, Color32::from_rgb(125, 126, 135));
                            if let Some(url) = g.icon_url() {
                                egui::Image::new(url).show_loading_spinner(false).paint_at(ui, ic);
                            }
                            let name_clip = Rect::from_min_max(row.min, pos2(row.right() - 110.0, row.bottom()));
                            p.with_clip_rect(name_clip).text(pos2(ic.right() + 8.0, mid), Align2::LEFT_CENTER, &g.name, FontId::proportional(16.0), t.header_primary);
                            use crate::style::icon;
                            let mut right = row.right() - 18.0;
                            for (bit, glyph) in [(game_mentions::ROBLOX, icon::ROBLOX), (game_mentions::CONSOLE, icon::GAME_CONTROLLER), (game_mentions::MOBILE, icon::MOBILE), (game_mentions::DESKTOP, icon::DESKTOP)] {
                                if g.platforms & bit != 0 {
                                    super::paint_icon(&rp, Rect::from_min_size(pos2(right - 16.0, mid - 8.0), vec2(16.0, 16.0)), glyph, t.text_muted);
                                    right -= 24.0;
                                }
                            }
                        }
                        Entry::Sticker(s) => {
                            // Discord's: the 40 px sticker (playing while
                            // highlighted), its name and what it matched,
                            // and its server or pack on the right.
                            let pic = Rect::from_min_size(pos2(row.left() + 8.0, mid - 20.0), vec2(40.0, 40.0));
                            let play = i == self.compose.mention_sel && super::sticker_animation() != 2;
                            super::expression::paint_sticker(ui, pic, s.id, s.format, play, None);
                            let x = pic.right() + 8.0;
                            let from = rp.layout_no_wrap(s.from.clone(), small.clone(), t.interactive_normal);
                            let name_clip = Rect::from_min_max(row.min, pos2((row.right() - 8.0 - from.size().x - 16.0).max(x + 40.0), row.bottom()));
                            let np = p.with_clip_rect(name_clip);
                            match &s.similar {
                                Some(similar) => {
                                    np.text(pos2(x, mid - 7.0), Align2::LEFT_CENTER, &s.name, FontId::proportional(16.0), t.header_primary);
                                    np.text(pos2(x, mid + 11.0), Align2::LEFT_CENTER, crate::i18n::trf("Similar to: {queryMatch}", &[("queryMatch", similar)]), small.clone(), t.interactive_normal);
                                }
                                None => {
                                    np.text(pos2(x, mid), Align2::LEFT_CENTER, &s.name, FontId::proportional(16.0), t.header_primary);
                                }
                            }
                            rp.galley(pos2(row.right() - 8.0 - from.size().x, mid - from.size().y / 2.0), from, t.interactive_normal);
                        }
                        _ => {}
                    }
                    if matches!(e, Entry::Stamp { .. } | Entry::Game(_) | Entry::Sticker(_)) {
                        if resp.clicked() {
                            chosen = Some(i);
                        }
                        continue;
                    }
                    let dot = |s: &str| s.replace(['\u{30FB}', '\u{FF65}'], " · ");
                    // The muted text on the right gives way to the name.
                    let (name_x, name, name_color, detail) = match e {
                        Entry::User { user, nick } => {
                            let av = Rect::from_min_size(pos2(row.left() + 8.0, mid - 12.0), vec2(24.0, 24.0));
                            let shown = nick.as_deref().filter(|n| !n.is_empty()).unwrap_or_else(|| user.display_name());
                            paint_avatar(ui, av, user.avatar_url(64), shown);
                            (av.right() + 8.0, shown.to_string(), t.header_primary, user_tag(user))
                        }
                        Entry::Role { name, color } => {
                            let c = if *color == 0 { t.header_primary } else { Color32::from_rgb((*color >> 16) as u8, (*color >> 8) as u8, *color as u8) };
                            (row.left() + 8.0, format!("@{name}"), c, crate::i18n::tr("Notify users with this role who have permission to view this channel.").to_string())
                        }
                        Entry::Everyone => (row.left() + 8.0, "@everyone".to_string(), t.header_primary, crate::i18n::tr("Notify everyone who has permission to view this channel.").to_string()),
                        Entry::Here => (row.left() + 8.0, "@here".to_string(), t.header_primary, crate::i18n::tr("Notify everyone online who has permission to view this channel.").to_string()),
                        Entry::GameSearch => (row.left() + 8.0, "@game".to_string(), t.header_primary, crate::i18n::tr("Mention a game").to_string()),
                        Entry::TimeSearch => (row.left() + 8.0, "@time".to_string(), t.header_primary, crate::i18n::tr("Refer to a time dynamically in the viewer's time zone").to_string()),
                        // (Drawn above.)
                        Entry::Stamp { .. } | Entry::Game(_) | Entry::Sticker(_) => continue,
                        Entry::Channel { name, kind, category } => {
                            let ic = Rect::from_min_size(pos2(row.left() + 8.0, mid - 8.0), vec2(16.0, 16.0));
                            super::paint_icon(&rp, ic, super::channel_icon(*kind), t.header_secondary);
                            // (A channel outside any category says "Text channels".)
                            let place = category.as_deref().map(dot).unwrap_or_else(|| crate::i18n::tr("Text channels").to_string());
                            (ic.right() + 8.0, dot(name), t.header_primary, place)
                        }
                        Entry::Emoji { name, url, from, .. } => {
                            let ic = Rect::from_min_size(pos2(row.left() + 8.0, mid - 10.0), vec2(20.0, 20.0));
                            egui::Image::new(url.as_str()).show_loading_spinner(false).paint_at(ui, ic);
                            (ic.right() + 8.0, format!(":{name}:"), t.header_primary, from.clone().unwrap_or_default())
                        }
                    };
                    let name_r = rp.text(pos2(name_x, mid), Align2::LEFT_CENTER, name, FontId::proportional(16.0), name_color);
                    let detail_clip = Rect::from_min_max(pos2(name_r.right() + 16.0, row.top()), row.max);
                    p.with_clip_rect(detail_clip).text(pos2(row.right() - 8.0, mid), Align2::RIGHT_CENTER, detail, small.clone(), t.header_secondary);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        chosen = Some(i);
                    }
                }
            });
        });

        let Some(entry) = chosen.and_then(|i| entries.get(i)) else { return };
        // A "+:" pick reacts at once, as if "+:name:" had been sent.
        if m.sigil == 'R' {
            let Entry::Emoji { name, .. } = entry else { return };
            let typed = format!("+:{name}:");
            self.drafts.entry(ch).or_default().clear();
            self.compose.mention = None;
            self.compose.mention_rows = 0;
            self.compose.mention_sel = 0;
            self.compose.focus_composer = true;
            if !self.typed_shortcut(ch, &typed) {
                self.send_message(ch, typed);
            }
            ctx.request_repaint();
            return;
        }
        // (A standard emoji picked here counts towards Frequently Used.)
        let used = match entry {
            Entry::Emoji { text, unicode: true, .. } => Some(text.clone()),
            _ => None,
        };
        // A game picked: its name becomes `<@$id>` when the message goes.
        if let Entry::Game(g) = entry {
            self.compose.games.picked(&g.name, g.id);
        }
        let sticker = match entry {
            Entry::Sticker(s) => Some(s.id),
            _ => None,
        };
        let draft = self.drafts.entry(ch).or_default();
        let chars: Vec<char> = draft.chars().collect();
        let sigil = if matches!(m.sigil, 'T' | 'G') { '@' } else { m.sigil };
        if m.end > chars.len() || chars.get(m.start) != Some(&sigil) {
            return;
        }
        let mut text: String = chars[..m.start].iter().collect();
        text.push_str(&entry.insert());
        let caret = text.chars().count();
        // (No second space when one already follows the word.)
        let tail = &chars[m.end..];
        text.extend(tail.iter().skip(usize::from(tail.first() == Some(&' '))));
        *draft = text;
        let id = egui::Id::new(("composer", ch.0));
        let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(caret))));
        st.store(ctx, id);
        self.compose.mention = None;
        self.compose.mention_rows = 0;
        self.compose.mention_sel = 0;
        self.compose.focus_composer = true;
        if let Some(e) = used {
            self.use_emoji(&e);
        }
        if let Some(id) = sticker {
            self.send_sticker(ch, id);
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::{inline_at, query_at, reaction_at, replace_names, whole_word};

    #[test]
    fn plus_colon_at_the_start_asks_for_a_reaction() {
        assert_eq!(reaction_at("+:", 2), Some(('R', 0, String::new())));
        assert_eq!(reaction_at("+:smi", 5), Some(('R', 0, "smi".into())));
        // Only at the very start, one word, and not once the name is closed.
        assert_eq!(reaction_at("hi +:smi", 8), None);
        assert_eq!(reaction_at("+:smi le", 8), None);
        assert_eq!(reaction_at("+:smile:", 8), None);
        assert_eq!(reaction_at("+", 1), None);
    }

    #[test]
    fn a_whole_word_is_one_between_underscores_or_capitals() {
        assert!(whole_word("flag_sm", "sm"));
        assert!(whole_word("smile", "smile"));
        assert!(whole_word("thumbs_up", "thumb"));
        // (A capital before it counts, as in Discord's pattern.)
        assert!(whole_word("PepeLaugh", "augh"));
        assert!(whole_word("catJAM", "cat"));
        assert!(!whole_word("small_blue_diamond", "sm"));
        assert!(!whole_word("airplane_small", "sm"));
    }

    #[test]
    fn the_word_after_an_at_is_the_query() {
        assert_eq!(query_at("@", 1), Some(('@', 0, String::new())));
        assert_eq!(query_at("hi @fer", 7), Some(('@', 3, "fer".into())));
        assert_eq!(query_at("hi @fer", 5), Some(('@', 3, "f".into())));
        assert_eq!(query_at("see #gen", 8), Some(('#', 4, "gen".into())));
        assert_eq!(query_at("#", 1), Some(('#', 0, String::new())));
        // A heading ("# Title") isn't a channel query; an old-style tag stays an "@" one.
        assert_eq!(query_at("# Title", 7), None);
        // Emoji names from two letters on; smileys and times aren't ones.
        assert_eq!(query_at("nice :sm", 8), Some((':', 5, "sm".into())));
        assert_eq!(query_at(":s", 2), None);
        assert_eq!(query_at(":-)", 3), None);
        assert_eq!(query_at("at 12:30", 8), None);
        assert_eq!(query_at("@bot#1234", 9), Some(('@', 0, "bot#1234".into())));
        // Past the word, in an e-mail address, or with no "@" at all.
        assert_eq!(query_at("hi @fer there", 13), None);
        assert_eq!(query_at("mail me@example.com", 19), None);
        assert_eq!(query_at("hello", 5), None);
        assert_eq!(query_at("a\n@é", 4), Some(('@', 2, "é".into())));
    }

    #[test]
    fn words_after_at_time_or_at_game_are_searched() {
        assert_eq!(inline_at("@time ", 6), Some(('T', 0, String::new())));
        assert_eq!(inline_at("see you @time tomorrow 5pm", 26), Some(('T', 8, "tomorrow 5pm".into())));
        assert_eq!(inline_at("@game minec", 11), Some(('G', 0, "minec".into())));
        // Not inside another word, nor once another "@" or a new line came.
        assert_eq!(inline_at("a@time 5pm", 10), None);
        assert_eq!(inline_at("@time 5pm @fer x", 16), None);
        assert_eq!(inline_at("@time 5pm\nlater", 15), None);
        assert_eq!(inline_at("@timer", 6), None);
    }

    #[test]
    fn typed_names_become_mentions() {
        let names = vec![
            ("ferris".to_string(), "<@1>".to_string()),
            ("fer".to_string(), "<@2>".to_string()),
            ("Mod Team".to_string(), "<@&3>".to_string()),
            ("Mod".to_string(), "<@&4>".to_string()),
            ("everyone".to_string(), "@everyone".to_string()),
        ];
        assert_eq!(replace_names("hey @ferris, look", '@', &names), "hey <@1>, look");
        assert_eq!(replace_names("@fer @Ferris", '@', &names), "<@2> <@1>");
        assert_eq!(replace_names("ping @Mod Team now and @Mod", '@', &names), "ping <@&3> now and <@&4>");
        // Not whole words, not at a word's start, or inside code: left alone.
        assert_eq!(replace_names("@ferrissa me@fer `@fer`", '@', &names), "@ferrissa me@fer `@fer`");
        assert_eq!(replace_names("<@1> @everyone @nobody", '@', &names), "<@1> @everyone @nobody");
        let channels = vec![("general".to_string(), "<#7>".to_string()), ("general-chat".to_string(), "<#8>".to_string())];
        assert_eq!(replace_names("go to #general or #general-chat, not a#general", '#', &channels), "go to <#7> or <#8>, not a#general");
    }
}
