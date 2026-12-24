//! Invites in messages, as Discord web shows and follows them.
//!
//! Finding them: a message's invites are the links Discord web's coded-link
//! parser finds in its text (module 780788): `discord.gg/<code>`,
//! `discord.com/invite/<code>` and `discordapp.com/invite/<code>` (also on
//! canary. and ptb., with or without "www."), not inside code, ten at most,
//! with the event, channel and message a link names kept with its code.
//! Each message is read once, and again only after an edit.
//!
//! Looking them up: only for the loaded messages of the open channel and the
//! thread open beside it, by Discord web's rules for message invites
//! (modules 916988 and 254160): five lookups at once, ten started per two
//! seconds, none while Discord has said "slow down", none once 100 failed
//! within the hour (kept across restarts, as web keeps them in
//! `MessageInviteFailedLookups`), and a code Discord called unknown or
//! banned left alone for an hour. Whatever Discord answered is kept for the
//! session; a card never asks again.
//!
//! Following them: a click on an invite link opens the server when you're in
//! it, else the invite window, as web's "Markdown Link" handler (module
//! 697794) does. The cards and the window are drawn by `ui::invite_card`.

use discord::model::{GuildProfile, GuildTrait, Id, Message, User};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Discord's error code for "you are banned from this server".
pub const USER_BANNED: u64 = 40007;
/// "Maximum number of servers reached".
pub const TOO_MANY_USER_GUILDS: u64 = 30001;
/// "This server is at capacity".
pub const GUILD_AT_CAPACITY: u64 = 30019;

// ---- finding invites in text ------------------------------------------------

/// Message types whose text isn't read for links (Discord web's
/// NON_PARSED_MESSAGE_TYPES: channel renamed, channel followed, thread
/// created, stage started / ended / topic changed).
const NOT_PARSED: [u8; 6] = [4, 12, 18, 27, 28, 31];

/// Most links of a message that become cards (web: `.slice(0, 10)`).
const MOST_PER_MESSAGE: usize = 10;

/// Hosts a bare mention ("discord.gg/abc" at the start or after a space)
/// becomes a link for (web's INVITE_HOST, GUILD_TEMPLATE_HOST,
/// WEBAPP_ENDPOINT, discordapp.com, discord.com).
const BARE_HOSTS: [&str; 4] = ["discord.gg", "discord.new", "discord.com", "discordapp.com"];

/// Discord's own app hosts, where `/invite/<code>` is an invite.
const APP_HOSTS: [&str; 4] = ["discord.com", "canary.discord.com", "ptb.discord.com", "discordapp.com"];

/// The invites in a message's text, as Discord web's parser finds them:
/// each a key `code[?event=E&channel=C&message=M]`, in order, without
/// repeats, ten at most.
pub fn invite_keys(text: &str) -> Vec<String> {
    // Every host an invite can be on says "discord": most messages stop here.
    if !contains_ignore_case(text, "discord") {
        return Vec::new();
    }
    let text = without_code(&add_scheme(text));
    let chars: Vec<char> = text.chars().collect();
    let mut keys: Vec<String> = Vec::new();
    let mut p = 0;
    while p < chars.len() {
        let Some(end) = url_at(&chars, p) else {
            p += 1;
            continue;
        };
        let mut url: String = chars[p..end].iter().collect();
        p = end;
        while url.ends_with(['.', ',', ';', ':', '?', '\'', '*', '_', '~', '|']) {
            url.pop();
        }
        if let Some(key) = invite_of_url(&url) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        if keys.len() >= MOST_PER_MESSAGE {
            break;
        }
    }
    keys
}

/// The invite a link (a clicked one) goes to, if it is one: the first
/// coded link Discord web finds in it, when that is an invite.
pub fn invite_of_link(url: &str) -> Option<String> {
    invite_keys(url).into_iter().next()
}

/// The code of an invite key, without what follows "?".
pub fn base_code(key: &str) -> &str {
    key.split('?').next().unwrap_or(key)
}

/// What an invite key names: (code, event, channel, message).
pub fn key_parts(key: &str) -> (&str, Option<Id>, Option<Id>, Option<Id>) {
    let (base, query) = key.split_once('?').unwrap_or((key, ""));
    let mut parts = (base, None, None, None);
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let id = v.parse::<u64>().ok().map(Id);
        match k {
            "event" => parts.1 = id,
            "channel" => parts.2 = id,
            "message" => parts.3 = id,
            _ => {}
        }
    }
    parts
}

/// Discord's `invite_instance_id`: the message an invite was clicked or
/// accepted from, and its code.
pub fn instance_id(key: &str, message: Id) -> String {
    format!("{message}:{}", base_code(key))
}

/// The lookup Discord web sends for an invite key.
pub fn lookup_path(key: &str) -> Option<String> {
    let (base, event, channel, message) = key_parts(key);
    discord::http::invite_lookup_path(base, event, channel, message)
}

fn contains_ignore_case(hay: &str, needle: &str) -> bool {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// JavaScript's `\s`.
fn js_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// Web's first step: "http://" before a Discord host that starts the text or
/// follows white space, unless it is already part of an http(s) link (up to
/// the next space).
fn add_scheme(text: &str) -> String {
    let host_at = |s: &str| BARE_HOSTS.iter().find(|h| s.starts_with(**h)).map(|h| h.len());
    let mut out = String::with_capacity(text.len() + 16);
    let mut p = 0;
    while p < text.len() {
        let rest = &text[p..];
        // An http(s) link: through the last host in it before a space.
        let scheme = ["https://", "http://"].iter().find(|s| rest.starts_with(**s)).map(|s| s.len());
        if let Some(scheme) = scheme {
            let run = rest.find(' ').unwrap_or(rest.len());
            let last = (scheme..run).rev().filter(|i| rest.is_char_boundary(*i)).find_map(|i| host_at(&rest[i..]).map(|n| i + n));
            if let Some(end) = last {
                out.push_str(&rest[..end]);
                p += end;
                continue;
            }
        }
        if p == 0 {
            if let Some(n) = host_at(rest) {
                out.push_str("http://");
                out.push_str(&rest[..n]);
                p += n;
                continue;
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        if js_space(c) {
            if let Some(n) = host_at(&rest[c.len_utf8()..]) {
                out.push(c);
                out.push_str("http://");
                out.push_str(&rest[c.len_utf8()..c.len_utf8() + n]);
                p += c.len_utf8() + n;
                continue;
            }
        }
        out.push(c);
        p += c.len_utf8();
    }
    out
}

/// Web's second step: code blocks and inline code become a space.
fn without_code(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let ticks = |i: usize| c[i..].iter().take_while(|&&x| x == '`').count();
    let mut out = String::with_capacity(text.len());
    let mut p = 0;
    while p < c.len() {
        let run = ticks(p);
        if run >= 3 {
            // A block: to the next three backticks (all of them), or the end.
            let mut q = p + run;
            while q < c.len() && !(c[q] == '`' && ticks(q) >= 3) {
                q += 1;
            }
            p = if q < c.len() { q + ticks(q) } else { c.len() };
            out.push(' ');
            continue;
        }
        if run >= 1 {
            // Inline code: one or two backticks, text, the same again, not
            // followed by another.
            let open = run;
            let mut q = p + open;
            let body = c[q..].iter().take_while(|&&x| x != '`').count();
            q += body;
            if body > 0 && q < c.len() && ticks(q) == open {
                p = q + open;
                out.push(' ');
                continue;
            }
        }
        out.push(c[p]);
        p += 1;
    }
    out
}

/// Characters of a host name's labels (web's `[a-z¡-￿0-9-_]`,
/// any case).
fn label_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c >= '\u{a1}'
}

/// A top-level domain's characters (`[a-z¡-￿]`).
fn tld_char(c: char) -> bool {
    c.is_ascii_alphabetic() || c >= '\u{a1}'
}

fn starts_with_ci(c: &[char], p: usize, s: &str) -> bool {
    let n = s.chars().count();
    p + n <= c.len() && c[p..p + n].iter().zip(s.chars()).all(|(a, b)| a.eq_ignore_ascii_case(&b))
}

/// Where the link Discord web's URL pattern finds at `p` ends, if one
/// starts there (`(https?:)?//` or `www.`, an optional `user:pass@`, a host,
/// a port, then a path).
fn url_at(c: &[char], p: usize) -> Option<usize> {
    for prefix in ["https://", "http://", "//", "www."] {
        if !starts_with_ci(c, p, prefix) {
            continue;
        }
        let q = p + prefix.len();
        if let Some(e) = userinfo_end(c, q).and_then(|u| host_rest(c, u)) {
            return Some(e);
        }
        if let Some(e) = host_rest(c, q) {
            return Some(e);
        }
    }
    None
}

/// `[^\s:@]+(?::[^\s@]*)?@`: where a `user:pass@` starting at `q` ends.
fn userinfo_end(c: &[char], q: usize) -> Option<usize> {
    let mut i = q;
    while i < c.len() && !js_space(c[i]) && c[i] != ':' && c[i] != '@' {
        i += 1;
    }
    if i == q {
        return None;
    }
    if c.get(i) == Some(&'@') {
        return Some(i + 1);
    }
    if c.get(i) == Some(&':') {
        let mut j = i + 1;
        while j < c.len() && !js_space(c[j]) && c[j] != '@' {
            j += 1;
        }
        if c.get(j) == Some(&'@') {
            return Some(j + 1);
        }
    }
    None
}

/// The host at `q`, then a port and a path: where the link ends.
fn host_rest(c: &[char], q: usize) -> Option<usize> {
    let mut e = if starts_with_ci(c, q, "localhost") { Some(q + 9) } else { None };
    e = e.or_else(|| ipv4_end(c, q, 0)).or_else(|| domain_end(c, q));
    let mut e = e?;
    // A port: ":" and two to five digits.
    if c.get(e) == Some(&':') {
        let digits = c[e + 1..].iter().take_while(|d| d.is_ascii_digit()).count();
        if digits >= 2 {
            e += 1 + digits.min(5);
        }
    }
    // A path, query or fragment.
    if matches!(c.get(e), Some('/' | '?' | '#')) {
        e += 1;
        while e < c.len() && !js_space(c[e]) && !matches!(c[e], '"' | '(' | ')' | '[' | ']' | '<' | '>') {
            e += 1;
        }
    }
    Some(e)
}

/// An IPv4 address's `octet`-th part onward from `q` (ip-regex's pattern,
/// tried in its order).
fn ipv4_end(c: &[char], q: usize, octet: u8) -> Option<usize> {
    let d = |i: usize| c.get(i).copied().filter(char::is_ascii_digit);
    let candidates: [Option<usize>; 5] = [
        // 25[0-5]
        (c.get(q) == Some(&'2') && c.get(q + 1) == Some(&'5') && matches!(c.get(q + 2), Some('0'..='5'))).then_some(q + 3),
        // 2[0-4]\d
        (c.get(q) == Some(&'2') && matches!(c.get(q + 1), Some('0'..='4')) && d(q + 2).is_some()).then_some(q + 3),
        // 1\d\d
        (c.get(q) == Some(&'1') && d(q + 1).is_some() && d(q + 2).is_some()).then_some(q + 3),
        // [1-9]\d
        (matches!(c.get(q), Some('1'..='9')) && d(q + 1).is_some()).then_some(q + 2),
        // \d
        d(q).map(|_| q + 1),
    ];
    for end in candidates.into_iter().flatten() {
        if octet == 3 {
            return Some(end);
        }
        if c.get(end) == Some(&'.') {
            if let Some(e) = ipv4_end(c, end + 1, octet + 1) {
                return Some(e);
            }
        }
    }
    None
}

/// `(label.)+tld`: as many labels as there are, each ending in a dot, then
/// two or more letters; with fewer labels when the last can't end it.
fn domain_end(c: &[char], q: usize) -> Option<usize> {
    let mut label_starts = Vec::new();
    let mut i = q;
    loop {
        let n = c[i..].iter().take_while(|x| label_char(**x)).count();
        if n == 0 || c.get(i + n) != Some(&'.') {
            break;
        }
        i += n + 1;
        label_starts.push(i);
    }
    label_starts.iter().rev().find_map(|&at| {
        let n = c[at..].iter().take_while(|x| tld_char(**x)).count();
        (n >= 2).then_some(at + n)
    })
}

/// The invite a link found in text is, if it's one (web's `et` and the
/// INVITE cases of its coded-link loop).
fn invite_of_url(url: &str) -> Option<String> {
    // (Web skips invite links with a backslash.)
    if url.contains('\\') {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    // Node's url.parse: the authority ends at "/", "?" or "#"; a login
    // before the last "@" in it is dropped; the host ends at the first
    // character a host can't have.
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let after_login = rest[..auth_end].rfind('@').map_or(0, |a| a + 1);
    let rest = &rest[after_login..];
    let host_end = rest.find(|c: char| "%/?;#{}|\\^`<>\" \r\n\t'".contains(c)).unwrap_or(rest.len());
    let mut host = rest[..host_end].to_ascii_lowercase();
    if host.ends_with(':') {
        host.pop();
    }
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let rest = &rest[host_end..];
    let rest = rest.split('#').next().unwrap_or(rest);
    let (path, search) = rest.split_once('?').map_or((rest, None), |(p, s)| (p, Some(s)));
    let path = if path.is_empty() { "/" } else { path };
    let code_ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let code = if host == "discord.gg" {
        let code = path.strip_prefix('/')?;
        code_ok(code).then_some(code)?
    } else if APP_HOSTS.contains(&host) {
        // `^/(invite|template)/([a-zA-Z0-9-]+)/?\.?$`, the invite case.
        let rest = path.strip_prefix("/invite/")?;
        let rest = rest.strip_suffix('.').unwrap_or(rest);
        let code = rest.strip_suffix('/').unwrap_or(rest);
        code_ok(code).then_some(code)?
    } else {
        return None;
    };
    Some(with_query(code, search))
}

/// Web's `fB`: the code, then the event, channel and message the link's
/// query names (`?event=E&channel=C&message=M`). A channel or message
/// counts when it's a snowflake, a message only with its channel; an event
/// is kept only when it is a number.
fn with_query(code: &str, search: Option<&str>) -> String {
    let Some(search) = search else { return code.to_string() };
    let first = |name: &str| {
        search.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k) == name).then(|| percent_decode(v))
        })
    };
    let snowflake = |s: &String| (17..=19).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u64>().is_ok();
    let event = first("event").filter(|e| !e.is_empty() && e.len() <= 20 && e.parse::<u64>().is_ok());
    let channel = first("channel").filter(snowflake);
    let message = channel.as_ref().and(first("message").filter(snowflake));
    let mut query = Vec::new();
    if let Some(e) = event {
        query.push(format!("event={e}"));
    }
    if let Some(c) = channel {
        query.push(format!("channel={c}"));
    }
    if let Some(m) = message {
        query.push(format!("message={m}"));
    }
    if query.is_empty() {
        code.to_string()
    } else {
        format!("{code}?{}", query.join("&"))
    }
}

/// A query string part as Node's `querystring.parse` reads it: "+" is a
/// space, `%XX` a byte (left as it is when it isn't one).
fn percent_decode(s: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- what Discord said about an invite ---------------------------------------

/// An invite as Discord answered a lookup: what the cards and the window show.
#[derive(Clone, Debug, Default)]
pub struct Invite {
    /// 0 a server's, 1 a group DM's, 2 a friend link.
    pub kind: u8,
    pub guild: Option<InviteGuild>,
    pub channel: Option<InviteChannel>,
    pub inviter: Option<User>,
    pub members: Option<u64>,
    pub online: Option<u64>,
    /// The server's public card (Discord's newer invite card shows it).
    pub profile: Option<GuildProfile>,
    /// Roles the invite gives.
    pub roles: Vec<Id>,
    /// 1 a stream, 2 an activity.
    pub target_type: Option<u8>,
    /// The event the invite is for.
    pub event: Option<Id>,
}

#[derive(Clone, Debug, Default)]
pub struct InviteGuild {
    pub id: Id,
    pub name: String,
    pub icon: Option<String>,
    pub splash: Option<String>,
    pub description: Option<String>,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct InviteChannel {
    pub id: Id,
    pub name: Option<String>,
    pub kind: u8,
    /// A group DM's people (their names).
    pub recipients: Vec<String>,
    pub icon: Option<String>,
}

fn id_of(v: &Value) -> Option<Id> {
    v.as_str().and_then(|s| s.parse().ok()).or_else(|| v.as_u64()).map(Id)
}

fn text_of(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

impl Invite {
    /// From Discord's answer to a lookup (or to accepting one).
    pub fn from_json(v: &Value) -> Option<Self> {
        // (An answer without a code isn't an invite.)
        v["code"].as_str()?;
        let guild = v.get("guild").filter(|g| g.is_object()).and_then(|g| {
            Some(InviteGuild {
                id: id_of(&g["id"])?,
                name: text_of(&g["name"]).unwrap_or_default(),
                icon: text_of(&g["icon"]),
                splash: text_of(&g["splash"]),
                description: text_of(&g["description"]),
                features: g["features"].as_array().map(|a| a.iter().filter_map(|f| f.as_str().map(String::from)).collect()).unwrap_or_default(),
            })
        });
        let channel = v.get("channel").filter(|c| c.is_object()).and_then(|c| {
            Some(InviteChannel {
                id: id_of(&c["id"])?,
                name: text_of(&c["name"]),
                kind: c["type"].as_u64().unwrap_or(0) as u8,
                recipients: c["recipients"].as_array().map(|a| a.iter().filter_map(|r| text_of(&r["username"])).collect()).unwrap_or_default(),
                icon: text_of(&c["icon"]),
            })
        });
        let profile = v.get("profile").filter(|p| p.is_object()).and_then(profile_of);
        Some(Invite {
            kind: v["type"].as_u64().unwrap_or(0) as u8,
            guild,
            channel,
            inviter: v.get("inviter").filter(|u| u.is_object()).and_then(|u| serde_json::from_value(u.clone()).ok()),
            members: v["approximate_member_count"].as_u64(),
            online: v["approximate_presence_count"].as_u64(),
            profile,
            roles: v["roles"].as_array().map(|a| a.iter().filter_map(|r| id_of(&r["id"]).or_else(|| id_of(r))).collect()).unwrap_or_default(),
            target_type: v["target_type"].as_u64().map(|t| t as u8),
            event: id_of(&v["guild_scheduled_event"]["id"]),
        })
    }

    /// The server's card as Discord's newer invite card shows it: its public
    /// profile, else what the invite says about the server (web's `oO`).
    pub fn card_profile(&self) -> Option<GuildProfile> {
        if let Some(p) = &self.profile {
            return Some(p.clone());
        }
        let g = self.guild.as_ref()?;
        Some(GuildProfile {
            id: g.id,
            name: g.name.clone(),
            icon_hash: g.icon.clone(),
            member_count: self.members.unwrap_or(0),
            online_count: self.online.unwrap_or(0),
            description: g.description.clone().unwrap_or_default(),
            custom_banner_hash: None,
            ..Default::default()
        })
    }

    /// A guild's invite drawn as Discord's newer card (web's `107123.v`): a
    /// server that isn't a Hub, to a channel that isn't voice or a thread.
    pub fn newer_card(&self) -> bool {
        let Some(g) = &self.guild else { return false };
        !g.features.iter().any(|f| f == "HUB") && !self.channel.as_ref().is_some_and(|c| matches!(c.kind, 2 | 13 | 10 | 11 | 12))
    }
}

fn profile_of(p: &Value) -> Option<GuildProfile> {
    let mut traits: Vec<(i64, GuildTrait)> = p["traits"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|t| {
                    let tr = GuildTrait {
                        emoji_id: id_of(&t["emoji_id"]),
                        emoji_name: text_of(&t["emoji_name"]),
                        emoji_animated: t["emoji_animated"].as_bool().unwrap_or(false),
                        label: text_of(&t["label"]).unwrap_or_default(),
                    };
                    (t["position"].as_i64().unwrap_or(0), tr)
                })
                .collect()
        })
        .unwrap_or_default();
    traits.sort_by_key(|(pos, _)| *pos);
    Some(GuildProfile {
        id: id_of(&p["id"])?,
        name: text_of(&p["name"]).unwrap_or_default(),
        icon_hash: text_of(&p["icon_hash"]),
        member_count: p["member_count"].as_u64().unwrap_or(0),
        online_count: p["online_count"].as_u64().unwrap_or(0),
        description: text_of(&p["description"]).unwrap_or_default(),
        brand_color_primary: text_of(&p["brand_color_primary"]),
        tag: text_of(&p["tag"]),
        badge_hash: text_of(&p["badge_hash"]),
        custom_banner_hash: text_of(&p["custom_banner_hash"]),
        traits: traits.into_iter().map(|(_, t)| t).collect(),
    })
}

/// Where an invite stands (web's InviteStore states).
#[derive(Clone, Debug)]
pub enum State {
    /// Being looked up.
    Resolving,
    Resolved(Box<Invite>),
    /// Unknown, used up or expired.
    Expired,
    /// You are banned from its server.
    Banned,
    /// Looking it up or joining failed. `transient` (no answer, 429, 5xx):
    /// its card shows nothing.
    Error { transient: bool, code: Option<u64>, message: String },
}

/// Discord web's "transient" failure: no answer, 429, or a server error.
fn transient(status: Option<u16>) -> bool {
    status.is_none_or(|s| s == 0 || s == 429 || s >= 500)
}

/// What a lookup came to.
#[derive(Clone, Debug)]
pub enum Answer {
    /// Discord answered: its status, body and (for a 429) how long to wait.
    Status { status: u16, body: Value, retry_after: Option<f64> },
    /// Not sent: RustCord holds that route after a 429.
    Held,
    /// No answer (the network).
    Failed(String),
}

impl Answer {
    /// The state it leaves the invite in (web's INVITE_RESOLVE_SUCCESS /
    /// FAILURE).
    pub fn state(&self) -> State {
        match self {
            Answer::Status { status: 200..=299, body, .. } => match Invite::from_json(body) {
                Some(i) => State::Resolved(Box::new(i)),
                None => State::Error { transient: false, code: None, message: "Discord's answer had no invite in it".into() },
            },
            Answer::Status { status, body, .. } => {
                let code = body["code"].as_u64();
                let message = body["message"].as_str().unwrap_or_default().to_string();
                if code == Some(USER_BANNED) {
                    State::Banned
                } else if transient(Some(*status)) {
                    State::Error { transient: true, code, message }
                } else {
                    State::Expired
                }
            }
            Answer::Held => State::Error { transient: true, code: None, message: String::new() },
            Answer::Failed(e) => State::Error { transient: true, code: None, message: e.clone() },
        }
    }
}

// ---- looking invites up, at web's pace -----------------------------------------

/// Lookups for cards at once (web's queue: concurrency 5).
const AT_ONCE: usize = 5;
/// Lookups started per window (web's queue: intervalCap 10 per 2000 ms).
const PER_WINDOW: u32 = 10;
const WINDOW: Duration = Duration::from_secs(2);
/// Failed lookups allowed within the hour (web: 100).
const MOST_FAILED: usize = 100;
const HOUR_MS: i64 = 3_600_000;
const HOUR: Duration = Duration::from_secs(3600);

/// The invites RustCord knows, and the cards' lookups waiting their turn.
#[derive(Default)]
pub struct Resolver {
    known: HashMap<String, State>,
    /// Lookups on their way, by code: (key, for a card).
    in_flight: HashMap<String, (String, bool)>,
    /// Keys the open channel's cards want, in order, not looked up yet.
    queue: Vec<String>,
    /// When the current two-second window started, and how many started in it.
    window: Option<(Instant, u32)>,
    /// When card lookups failed (Unix ms), oldest first.
    pub failed: Vec<i64>,
    /// Codes not looked up again until then (404, banned).
    blocked: HashMap<String, Instant>,
    /// No card lookups until then (Discord said "slow down").
    paused_until: Option<Instant>,
}

impl Resolver {
    pub fn with_failures(failed: Vec<i64>, wall_ms: i64) -> Self {
        let mut r = Resolver { failed, ..Default::default() };
        r.failed.retain(|t| *t > wall_ms - HOUR_MS && *t <= wall_ms + HOUR_MS);
        r.failed.sort_unstable();
        r
    }

    pub fn state(&self, key: &str) -> Option<&State> {
        self.known.get(key)
    }

    pub fn set_state(&mut self, key: &str, state: State) {
        self.known.insert(key.to_string(), state);
    }

    /// Being looked up right now.
    pub fn pending(&self, key: &str) -> bool {
        self.in_flight.get(base_code(key)).is_some_and(|(k, _)| k == key)
    }

    /// The cards on screen want these invites (the open channel's, in
    /// order): queue the ones not known yet; drop queued ones no longer wanted.
    pub fn want(&mut self, keys: &[String]) {
        let wanted: HashSet<&String> = keys.iter().collect();
        self.queue.retain(|k| wanted.contains(k));
        for k in keys {
            if !self.known.contains_key(k) && !self.pending(k) && !self.queue.contains(k) {
                self.queue.push(k.clone());
            }
        }
    }

    /// Card lookups that may start now, as Discord web's queue lets them
    /// go (each marked as being looked up), and when to ask again if some
    /// are still waiting.
    pub fn due(&mut self, now: Instant, wall_ms: i64) -> (Vec<String>, Option<Duration>) {
        self.failed.retain(|t| *t > wall_ms - HOUR_MS);
        self.blocked.retain(|_, until| *until > now);
        let mut start = Vec::new();
        if self.queue.is_empty() {
            return (start, None);
        }
        if let Some(until) = self.paused_until.filter(|u| *u > now) {
            return (start, Some(until - now));
        }
        self.paused_until = None;
        let mut wake = None;
        let mut i = 0;
        while i < self.queue.len() {
            let key = self.queue[i].clone();
            let base = base_code(&key).to_string();
            if self.known.contains_key(&key) || self.blocked.contains_key(&base) {
                self.queue.remove(i);
                continue;
            }
            if self.failed.len() >= MOST_FAILED {
                // Until the oldest failure is an hour old.
                let oldest = self.failed[0] + HOUR_MS - wall_ms;
                wake = Some(Duration::from_millis(oldest.max(0) as u64));
                break;
            }
            let cards_in_flight = self.in_flight.values().filter(|(_, card)| *card).count();
            if self.failed.len() + cards_in_flight >= MOST_FAILED || cards_in_flight >= AT_ONCE {
                // (A lookup finishing makes room.)
                break;
            }
            if self.in_flight.contains_key(&base) {
                // The same code is on its way: this one waits for it.
                i += 1;
                continue;
            }
            match self.window {
                Some((at, n)) if now.duration_since(at) < WINDOW && n >= PER_WINDOW => {
                    wake = Some(WINDOW - now.duration_since(at));
                    break;
                }
                Some((at, n)) if now.duration_since(at) < WINDOW => self.window = Some((at, n + 1)),
                _ => self.window = Some((now, 1)),
            }
            self.queue.remove(i);
            self.in_flight.insert(base, (key.clone(), true));
            self.known.insert(key.clone(), State::Resolving);
            start.push(key);
        }
        (start, wake)
    }

    /// A lookup outside the cards' queue (a clicked link): marked as on its
    /// way unless the same code already is. True: send it.
    pub fn start_direct(&mut self, key: &str) -> bool {
        let base = base_code(key).to_string();
        if self.in_flight.contains_key(&base) {
            return false;
        }
        self.in_flight.insert(base, (key.to_string(), false));
        self.known.insert(key.to_string(), State::Resolving);
        true
    }

    /// Discord's answer to a lookup. True when it counted as a failed card
    /// lookup (the list to keep has changed).
    pub fn answered(&mut self, key: &str, answer: &Answer, now: Instant, wall_ms: i64) -> bool {
        let base = base_code(key).to_string();
        let card = match self.in_flight.get(&base) {
            Some((k, card)) if k == key => {
                let card = *card;
                self.in_flight.remove(&base);
                card
            }
            _ => false,
        };
        let state = answer.state();
        let mut counted = false;
        if card {
            if let Answer::Status { status, .. } = answer {
                if !(200..=299).contains(status) && *status != 0 {
                    self.failed.push(wall_ms);
                    counted = true;
                    if *status == 404 || matches!(state, State::Banned) {
                        self.blocked.insert(base, now + HOUR);
                    }
                }
            }
        }
        // Discord said "slow down": no lookups for as long as it asked.
        if let Answer::Status { status: 429, retry_after: Some(secs), .. } = answer {
            if secs.is_finite() && *secs > 0.0 {
                let until = now + Duration::from_secs_f64(secs.min(3600.0));
                self.paused_until = Some(self.paused_until.map_or(until, |u| u.max(until)));
            }
        }
        self.known.insert(key.to_string(), state);
        counted
    }
}

// ---- following a clicked invite ----------------------------------------------

/// What a click on an invite link does (Discord web's "Markdown Link").
#[derive(Debug, PartialEq, Eq)]
pub enum Click {
    /// Look it up first, then decide.
    LookUp,
    /// Go to its server / channel (you're there already).
    GoThere,
    /// The invite window: join, or see why it doesn't work.
    Window,
    /// Nothing to show.
    Nothing,
}

/// What a click on invite `state` does. `looked_up`: the lookup the click
/// started has answered. `member(guild)`: you're in that server (not just
/// previewing it); `lacks_roles(guild, roles)`: the invite gives roles you
/// don't have there; `in_channel(channel)`: a group DM you're in.
pub fn click(state: Option<&State>, looked_up: bool, member: impl Fn(Id) -> bool, lacks_roles: impl Fn(Id, &[Id]) -> bool, in_channel: impl Fn(Id) -> bool) -> Click {
    match state {
        None | Some(State::Resolving) | Some(State::Error { .. }) if !looked_up => Click::LookUp,
        None | Some(State::Resolving) => Click::Nothing,
        Some(State::Expired | State::Banned | State::Error { .. }) => Click::Window,
        Some(State::Resolved(i)) => {
            if let Some(g) = &i.guild {
                if member(g.id) && !lacks_roles(g.id, &i.roles) {
                    return Click::GoThere;
                }
            } else if i.kind == 1 && i.channel.as_ref().is_some_and(|c| in_channel(c.id)) {
                return Click::GoThere;
            }
            Click::Window
        }
    }
}

// ---- per message ---------------------------------------------------------------

/// Invite codes found in one place (none: `None`).
type Codes = Option<Rc<[String]>>;

/// A message's invites, read once.
struct Parsed {
    /// What the text was when read (an edit changes these).
    len: usize,
    edited: Option<String>,
    own: Codes,
    forwarded: Codes,
}

/// Messages read at most before the reading is started over (search
/// results, pins and the like read messages from elsewhere too).
const MOST_PARSED: usize = 4096;

/// Everything about invites in messages: what they are, which are wanted, the
/// invite window and a click waiting for its lookup.
#[derive(Default)]
pub struct Invites {
    pub resolver: Resolver,
    parsed: RefCell<HashMap<Id, Parsed>>,
    /// The channels whose cards were last asked for (the open one, the
    /// thread beside it).
    watching: (Option<Id>, Option<Id>),
    /// Something arrived that may have changed their messages.
    pub dirty: bool,
    /// The invite window, when open.
    pub window: Option<Window>,
    /// A clicked invite waiting for its lookup: (key, the message it was in).
    pub click: Option<(String, Option<Id>)>,
    /// Joins on their way, by key.
    pub joining: HashSet<String>,
    /// Joined: open this server (at this channel) once it arrives.
    pub open_when_joined: Option<(Id, Option<Id>)>,
}

/// The invite window (Discord's invite modal).
#[derive(Clone, Debug)]
pub struct Window {
    pub key: String,
    /// The message it was opened from, as Discord's `invite_instance_id`.
    pub instance: Option<String>,
    /// Joining failed: what Discord said.
    pub error: Option<String>,
    /// When it opened (for its fade-in).
    pub opened: f64,
}

impl Invites {
    pub fn new(failed: Vec<i64>, wall_ms: i64) -> Self {
        Invites { resolver: Resolver::with_failures(failed, wall_ms), dirty: true, ..Default::default() }
    }

    /// The invites in a message's text and in what it forwards (each read
    /// once, again after an edit).
    pub fn of(&self, m: &Message) -> (Codes, Codes) {
        let mut parsed = self.parsed.borrow_mut();
        if let Some(p) = parsed.get(&m.id).filter(|p| p.len == m.content.len() && p.edited == m.edited_timestamp) {
            return (p.own.clone(), p.forwarded.clone());
        }
        if parsed.len() >= MOST_PARSED {
            parsed.clear();
        }
        let own = if NOT_PARSED.contains(&m.kind) { Vec::new() } else { invite_keys(&m.content) };
        let mut forwarded: Vec<String> = Vec::new();
        for s in &m.message_snapshots {
            for k in invite_keys(&s.message.content) {
                if !forwarded.contains(&k) {
                    forwarded.push(k);
                }
            }
        }
        let rc = |v: Vec<String>| (!v.is_empty()).then(|| Rc::from(v));
        let p = Parsed { len: m.content.len(), edited: m.edited_timestamp.clone(), own: rc(own), forwarded: rc(forwarded) };
        let out = (p.own.clone(), p.forwarded.clone());
        parsed.insert(m.id, p);
        out
    }

    /// Ask for the invites of these channels' loaded messages, when they or
    /// their messages changed.
    pub fn watch<'a>(&mut self, channels: (Option<Id>, Option<Id>), messages: impl Iterator<Item = &'a Message>) {
        if !self.dirty && channels == self.watching {
            return;
        }
        self.dirty = false;
        self.watching = channels;
        let mut keys: Vec<String> = Vec::new();
        for m in messages {
            let (own, forwarded) = self.of(m);
            for k in own.iter().chain(forwarded.iter()).flat_map(|v| v.iter()) {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
        }
        self.resolver.want(&keys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_invites_like_discord_web() {
        assert_eq!(invite_keys("join https://discord.gg/rust now"), ["rust"]);
        assert_eq!(invite_keys("discord.gg/abc"), ["abc"]);
        assert_eq!(invite_keys("see discord.com/invite/Ab-9"), ["Ab-9"]);
        assert_eq!(invite_keys("https://discordapp.com/invite/xyz/"), ["xyz"]);
        assert_eq!(invite_keys("https://canary.discord.com/invite/xyz."), ["xyz"]);
        assert_eq!(invite_keys("https://www.Discord.GG/CaseKept"), ["CaseKept"]);
        assert_eq!(invite_keys("<https://discord.gg/abc>"), ["abc"]);
        // Trailing punctuation isn't part of it.
        assert_eq!(invite_keys("come: https://discord.gg/abc!? or https://discord.gg/def."), ["def"]);
        assert_eq!(invite_keys("(https://discord.gg/abc)"), ["abc"]);
        // Repeats count once; order kept.
        assert_eq!(invite_keys("discord.gg/b https://discord.gg/a https://discord.gg/b"), ["b", "a"]);
    }

    #[test]
    fn skips_what_web_skips() {
        // Inside code.
        assert!(invite_keys("`https://discord.gg/abc`").is_empty());
        assert!(invite_keys("```\nhttps://discord.gg/abc\n```").is_empty());
        assert!(invite_keys("``https://discord.gg/abc``").is_empty());
        assert_eq!(invite_keys("`code` https://discord.gg/abc"), ["abc"]);
        // A bare host only at the start or after white space.
        assert!(invite_keys("xdiscord.gg/abc").is_empty());
        assert!(invite_keys("Discord.gg/abc").is_empty());
        // Other paths and hosts.
        assert!(invite_keys("https://discord.gg/abc/def").is_empty());
        assert!(invite_keys("https://discord.com/channels/1/2").is_empty());
        assert!(invite_keys("https://discord.com/template/abc").is_empty());
        assert!(invite_keys("https://notdiscord.gg/abc").is_empty());
        assert!(invite_keys("https://discord.gg.evil.example/abc").is_empty());
        assert!(invite_keys("https://discord.gg:8080/abc").is_empty());
        assert!(invite_keys("https://example.com/https://discord.gg/abc").is_empty());
        assert!(invite_keys("https://discord.gg/a\\b").is_empty());
        assert!(invite_keys("ftp://discord.gg/abc").is_empty());
        assert!(invite_keys("www.discord.gg/abc").is_empty());
        assert!(invite_keys("no links here").is_empty());
    }

    #[test]
    fn keeps_the_event_channel_and_message() {
        let c = "123456789012345678";
        let m = "223456789012345678";
        assert_eq!(invite_keys(&format!("https://discord.gg/abc?event=5&channel={c}&message={m}")), [format!("abc?event=5&channel={c}&message={m}")]);
        // A message only with its channel; ids must look like snowflakes.
        assert_eq!(invite_keys(&format!("https://discord.gg/abc?message={m}")), ["abc"]);
        assert_eq!(invite_keys("https://discord.gg/abc?channel=12"), ["abc"]);
        assert_eq!(invite_keys(&format!("https://discord.com/invite/abc?channel={c}&utm=x")), [format!("abc?channel={c}")]);
        assert_eq!(key_parts(&format!("abc?event=5&channel={c}")), ("abc", Some(Id(5)), Some(Id(c.parse().unwrap())), None));
        assert_eq!(base_code("abc?event=5"), "abc");
        assert_eq!(instance_id("abc?event=5", Id(9)), "9:abc");
        assert_eq!(lookup_path("abc?event=5").as_deref(), Some("/invites/abc?with_counts=true&with_expiration=true&guild_scheduled_event_id=5&with_permissions=true"));
    }

    #[test]
    fn ten_at_most() {
        let text: Vec<String> = (0..14).map(|i| format!("https://discord.gg/c{i}")).collect();
        let keys = invite_keys(&text.join(" "));
        assert_eq!(keys.len(), 10);
        assert_eq!(keys[9], "c9");
    }

    fn ok(code: &str, guild: u64) -> Answer {
        Answer::Status { status: 200, body: serde_json::json!({"code": code, "type": 0, "guild": {"id": guild.to_string(), "name": "G"}}), retry_after: None }
    }

    fn status(s: u16) -> Answer {
        Answer::Status { status: s, body: serde_json::json!({"message": "x", "code": 10006}), retry_after: None }
    }

    #[test]
    fn five_at_once_and_ten_per_two_seconds() {
        let mut r = Resolver::default();
        let keys: Vec<String> = (0..25).map(|i| format!("k{i}")).collect();
        r.want(&keys);
        let t0 = Instant::now();
        let (go, _) = r.due(t0, 0);
        assert_eq!(go.len(), 5);
        assert!(r.pending("k0"));
        // Nothing more until one answers.
        assert!(r.due(t0, 0).0.is_empty());
        for k in &go {
            r.answered(k, &ok(k, 1), t0, 0);
        }
        // Five more: ten started in this window, so the next wait for it.
        let (go2, _) = r.due(t0, 0);
        assert_eq!(go2.len(), 5);
        for k in &go2 {
            r.answered(k, &ok(k, 1), t0, 0);
        }
        let (none, wake) = r.due(t0 + Duration::from_millis(500), 0);
        assert!(none.is_empty());
        assert_eq!(wake, Some(Duration::from_millis(1500)));
        assert_eq!(r.due(t0 + WINDOW, 0).0.len(), 5);
        // Answered ones are never asked again.
        r.want(&keys);
        assert!(!r.queue.contains(&"k0".to_string()));
    }

    #[test]
    fn a_hundred_failures_an_hour_stop_lookups() {
        let t0 = Instant::now();
        let wall = 10 * HOUR_MS;
        let mut r = Resolver::with_failures((0..99).map(|i| wall - 1000 + i).collect(), wall);
        r.want(&["a".to_string(), "b".to_string()]);
        // 99 failed + 1 on its way = 100: only one goes.
        let (go, _) = r.due(t0, wall);
        assert_eq!(go, ["a"]);
        assert!(r.answered("a", &status(404), t0, wall));
        let (none, wake) = r.due(t0, wall);
        assert!(none.is_empty());
        // The oldest failure is an hour old in a little under an hour.
        assert!(wake.is_some_and(|w| w > Duration::from_secs(3590) && w <= HOUR));
        // Old ones fall away (and stale ones are dropped when loaded).
        assert_eq!(r.due(t0, wall + HOUR_MS).0, ["b"]);
        assert!(Resolver::with_failures(vec![0, wall - 10], wall).failed == vec![wall - 10]);
    }

    #[test]
    fn unknown_codes_wait_an_hour_and_429_pauses() {
        let t0 = Instant::now();
        let mut r = Resolver::default();
        r.want(&["gone".to_string()]);
        assert_eq!(r.due(t0, 0).0, ["gone"]);
        r.answered("gone", &status(404), t0, 0);
        assert!(matches!(r.state("gone"), Some(State::Expired)));
        // Another link with the same code waits an hour (asked for again
        // when the channel's messages next change).
        r.want(&["gone?event=1".to_string()]);
        assert!(r.due(t0, 0).0.is_empty());
        r.want(&["gone?event=1".to_string()]);
        assert_eq!(r.due(t0 + HOUR, 0).0, ["gone?event=1"]);

        let mut r = Resolver::default();
        r.want(&["a".to_string(), "b".to_string()]);
        let go = r.due(t0, 0).0;
        assert_eq!(go.len(), 2);
        r.answered("a", &Answer::Status { status: 429, body: serde_json::json!({}), retry_after: Some(3.0) }, t0, 0);
        assert!(matches!(r.state("a"), Some(State::Error { transient: true, .. })));
        r.want(&["a".to_string(), "b".to_string(), "c".to_string()]);
        let (none, wake) = r.due(t0, 0);
        assert!(none.is_empty());
        assert_eq!(wake, Some(Duration::from_secs(3)));
        // Held by RustCord after a 429: not a failure, nothing shown.
        assert!(!r.answered("b", &Answer::Held, t0, 0));
        assert!(matches!(r.state("b"), Some(State::Error { transient: true, .. })));
    }

    #[test]
    fn banned_and_expired_states() {
        let banned = Answer::Status { status: 403, body: serde_json::json!({"code": USER_BANNED}), retry_after: None };
        assert!(matches!(banned.state(), State::Banned));
        assert!(matches!(status(404).state(), State::Expired));
        assert!(matches!(status(502).state(), State::Error { transient: true, .. }));
        assert!(matches!(Answer::Failed("net".into()).state(), State::Error { transient: true, .. }));
        match ok("abc", 7).state() {
            State::Resolved(i) => assert_eq!(i.guild.map(|g| g.id), Some(Id(7))),
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn a_click_goes_where_web_goes() {
        let yes = |_: Id| true;
        let no = |_: Id| false;
        let none = |_: Id, _: &[Id]| false;
        let lacks = |_: Id, r: &[Id]| !r.is_empty();
        // Unknown, still resolving or failed before: look it up.
        assert_eq!(click(None, false, yes, none, no), Click::LookUp);
        assert_eq!(click(Some(&State::Error { transient: true, code: None, message: String::new() }), false, yes, none, no), Click::LookUp);
        // Invalid after the lookup: the window says so.
        assert_eq!(click(Some(&State::Expired), true, yes, none, no), Click::Window);
        assert_eq!(click(Some(&State::Banned), false, yes, none, no), Click::Window);
        let State::Resolved(inv) = ok("abc", 7).state() else { panic!() };
        let resolved = State::Resolved(inv.clone());
        // In the server: go there. Not in it: the window.
        assert_eq!(click(Some(&resolved), false, yes, none, no), Click::GoThere);
        assert_eq!(click(Some(&resolved), false, no, none, no), Click::Window);
        // In it, but the invite gives roles you lack: the window ("Accept").
        let mut with_roles = inv.clone();
        with_roles.roles = vec![Id(3)];
        assert_eq!(click(Some(&State::Resolved(with_roles)), false, yes, lacks, no), Click::Window);
        // A group DM you're in: go there.
        let gdm = Invite { kind: 1, channel: Some(InviteChannel { id: Id(4), ..Default::default() }), ..Default::default() };
        assert_eq!(click(Some(&State::Resolved(Box::new(gdm.clone()))), false, no, none, yes), Click::GoThere);
        assert_eq!(click(Some(&State::Resolved(Box::new(gdm))), false, no, none, no), Click::Window);
        assert_eq!(click(None, true, yes, none, no), Click::Nothing);
    }

    #[test]
    fn messages_are_read_once() {
        let inv = Invites::default();
        let mut m = Message { id: Id(1), content: "https://discord.gg/abc".into(), ..Default::default() };
        let (own, fwd) = inv.of(&m);
        assert_eq!(own.as_deref(), Some(&["abc".to_string()][..]));
        assert!(fwd.is_none());
        // An edit is read again.
        m.content = "https://discord.gg/xyz".into();
        m.edited_timestamp = Some("2026-12-11T10:00:00Z".into());
        assert_eq!(inv.of(&m).0.as_deref(), Some(&["xyz".to_string()][..]));
        // Channel renames and the like aren't read.
        let renamed = Message { id: Id(2), kind: 4, content: "discord.gg/abc".into(), ..Default::default() };
        assert!(inv.of(&renamed).0.is_none());
    }
}
