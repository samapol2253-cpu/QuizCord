//! Platform logos for profile connections (Steam, Spotify, X…), from Simple
//! Icons (CC0 1.0, https://simpleicons.org): single-colour SVGs, filled with
//! each brand's colour here. YouTube, Twitch and Steam carry their own
//! two-tone fills (white play button, white Twitch bubble, Steam's blue in
//! the cut-outs) so they don't read as holes on the dark theme.

use eframe::egui::{self, load::Bytes};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// (Discord connection type, SVG, brand colour; black logos are white on
/// the dark theme, as in Discord).
const ICONS: &[(&str, &[u8], u32)] = &[
    ("roblox", include_bytes!("../../assets/connections/roblox.svg"), 0xFFFFFF),
    ("spotify", include_bytes!("../../assets/connections/spotify.svg"), 0x1DB954),
    ("steam", include_bytes!("../../assets/connections/steam.svg"), 0xFFFFFF),
    ("twitch", include_bytes!("../../assets/connections/twitch.svg"), 0x9146FF),
    ("twitter", include_bytes!("../../assets/connections/x.svg"), 0xFFFFFF),
    ("x", include_bytes!("../../assets/connections/x.svg"), 0xFFFFFF),
    ("youtube", include_bytes!("../../assets/connections/youtube.svg"), 0xFF0000),
    ("github", include_bytes!("../../assets/connections/github.svg"), 0xFFFFFF),
    ("reddit", include_bytes!("../../assets/connections/reddit.svg"), 0xFF4500),
    ("tiktok", include_bytes!("../../assets/connections/tiktok.svg"), 0xFFFFFF),
    ("instagram", include_bytes!("../../assets/connections/instagram.svg"), 0xE4405F),
    ("battlenet", include_bytes!("../../assets/connections/battledotnet.svg"), 0x148EFF),
    ("playstation", include_bytes!("../../assets/connections/playstation.svg"), 0x0070D1),
    ("epicgames", include_bytes!("../../assets/connections/epicgames.svg"), 0xFFFFFF),
    ("riotgames", include_bytes!("../../assets/connections/riotgames.svg"), 0xEB0029),
    ("leagueoflegends", include_bytes!("../../assets/connections/leagueoflegends.svg"), 0xC28F2C),
    ("bluesky", include_bytes!("../../assets/connections/bluesky.svg"), 0x0285FF),
    ("crunchyroll", include_bytes!("../../assets/connections/crunchyroll.svg"), 0xFF5E00),
    ("paypal", include_bytes!("../../assets/connections/paypal.svg"), 0x002991),
    ("ebay", include_bytes!("../../assets/connections/ebay.svg"), 0xE53238),
    ("facebook", include_bytes!("../../assets/connections/facebook.svg"), 0x0866FF),
];

const DISCORD: &[u8] = include_bytes!("../../assets/connections/discord.svg");

fn coloured(key: &str, svg: &[u8], rgb: u32) -> Arc<[u8]> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<[u8]>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(b) = cache.lock().ok().and_then(|c| c.get(key).cloned()) {
        return b;
    }
    let text = String::from_utf8_lossy(svg).replacen("<svg ", &format!("<svg fill=\"#{rgb:06X}\" "), 1);
    let bytes: Arc<[u8]> = Arc::from(text.into_bytes());
    if let Ok(mut c) = cache.lock() {
        c.insert(key.to_string(), bytes.clone());
    }
    bytes
}

/// The logo for a connection type, in its brand colour.
pub fn connection(kind: &str) -> Option<egui::ImageSource<'static>> {
    let (_, svg, rgb) = ICONS.iter().find(|(k, _, _)| *k == kind)?;
    let bytes = coloured(kind, svg, *rgb);
    Some(egui::ImageSource::Bytes { uri: format!("bytes://conn-{kind}.svg").into(), bytes: Bytes::Shared(bytes) })
}

/// Discord's own logos for a profile's Connections (each platform's
/// `icon.lightPNG`, drawn on a white tile), cut down to 54 px.
const TILES: &[(&str, &[u8])] = &[
    ("amazon-music", include_bytes!("../../assets/connections/tile/amazon-music.png")),
    ("battlenet", include_bytes!("../../assets/connections/tile/battlenet.png")),
    ("bluesky", include_bytes!("../../assets/connections/tile/bluesky.png")),
    ("bungie", include_bytes!("../../assets/connections/tile/bungie.png")),
    ("crunchyroll", include_bytes!("../../assets/connections/tile/crunchyroll.png")),
    ("domain", include_bytes!("../../assets/connections/tile/domain.png")),
    ("ebay", include_bytes!("../../assets/connections/tile/ebay.png")),
    ("epicgames", include_bytes!("../../assets/connections/tile/epicgames.png")),
    ("facebook", include_bytes!("../../assets/connections/tile/facebook.png")),
    ("github", include_bytes!("../../assets/connections/tile/github.png")),
    ("instagram", include_bytes!("../../assets/connections/tile/instagram.png")),
    ("leagueoflegends", include_bytes!("../../assets/connections/tile/leagueoflegends.png")),
    ("letterboxd", include_bytes!("../../assets/connections/tile/letterboxd.png")),
    ("mastodon", include_bytes!("../../assets/connections/tile/mastodon.png")),
    ("paypal", include_bytes!("../../assets/connections/tile/paypal.png")),
    ("playstation", include_bytes!("../../assets/connections/tile/playstation.png")),
    ("reddit", include_bytes!("../../assets/connections/tile/reddit.png")),
    ("riotgames", include_bytes!("../../assets/connections/tile/riotgames.png")),
    ("roblox", include_bytes!("../../assets/connections/tile/roblox.png")),
    ("spotify", include_bytes!("../../assets/connections/tile/spotify.png")),
    ("steam", include_bytes!("../../assets/connections/tile/steam.png")),
    ("tiktok", include_bytes!("../../assets/connections/tile/tiktok.png")),
    ("twitch", include_bytes!("../../assets/connections/tile/twitch.png")),
    ("twitter", include_bytes!("../../assets/connections/tile/twitter.png")),
    ("xbox", include_bytes!("../../assets/connections/tile/xbox.png")),
    ("youtube", include_bytes!("../../assets/connections/tile/youtube.png")),
    // Steam's item counts.
    ("dota2", include_bytes!("../../assets/connections/tile/dota2.png")),
    ("tf2", include_bytes!("../../assets/connections/tile/tf2.png")),
];

/// Discord's logo for a connection in a profile (or a Steam game's icon:
/// "dota2", "tf2").
pub fn tile(kind: &str) -> Option<egui::ImageSource<'static>> {
    let (_, png) = TILES.iter().find(|(k, _)| *k == kind)?;
    Some(egui::ImageSource::Bytes { uri: format!("bytes://conn-tile-{kind}.png").into(), bytes: Bytes::Static(png) })
}

/// Discord's LinkExternalSmallIcon (the ↗ after a connection's name), white:
/// tint it to the text colour.
pub fn link_external() -> egui::ImageSource<'static> {
    const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#FFFFFF" d="M8 5a1 1 0 0 0 0 2h7.59L5.29 17.3a1 1 0 1 0 1.42 1.4L17 8.42V16a1 1 0 1 0 2 0V6a1 1 0 0 0-1-1H8Z"/></svg>"##;
    egui::ImageSource::Bytes { uri: "bytes://link-external.svg".into(), bytes: Bytes::Static(SVG) }
}

/// One fact a profile shows under a connection (Discord's "vanity metadata").
#[derive(Debug, PartialEq)]
pub enum Fact {
    /// "254 Posts": the number, then the rest.
    Count(String, String),
    /// Steam: a game's icon and "10 items".
    Item { icon: &'static str, count: String, label: &'static str },
    /// A pill: "Gold", "Top Rated Seller"; `positive` is PayPal's green one.
    Tag { label: &'static str, positive: bool },
}

/// Discord's number style here: grouped, then "1.2M" from a million.
fn count(n: i64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else {
        super::popups::group_digits(n.max(0) as u64)
    }
}

/// What a profile shows under a connection, per platform, in Discord's order
/// (web module 169869): counts below zero mean "not shared" and are left out.
pub fn facts(kind: &str, meta: Option<&serde_json::Value>) -> Vec<Fact> {
    let Some(m) = meta else { return Vec::new() };
    let num = |k: &str| m.get(k).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(-1);
    let flag = |k: &str| m.get(k).and_then(|v| v.as_str()) == Some("1");
    let mut out = Vec::new();
    fn counted(out: &mut Vec<Fact>, n: i64, one: &str, many: &str) {
        if n >= 0 {
            out.push(Fact::Count(count(n), (if n == 1 { one } else { many }).to_string()));
        }
    }
    let o = &mut out;
    match kind {
        "reddit" => {
            counted(o, num("total_karma"), "Karma", "Karma");
            if flag("gold") {
                o.push(Fact::Tag { label: "Gold", positive: false });
            }
            if flag("mod") {
                o.push(Fact::Tag { label: "Mod", positive: false });
            }
        }
        "steam" => {
            counted(o, num("game_count"), "Game", "Games");
            for (key, icon) in [("item_count_dota2", "dota2"), ("item_count_tf2", "tf2")] {
                let n = num(key);
                if n >= 0 {
                    o.push(Fact::Item { icon, count: count(n), label: if n == 1 { "item" } else { "items" } });
                }
            }
        }
        "letterboxd" => {
            counted(o, num("watches"), "Film Watched", "Films Watched");
            counted(o, num("films_in_diary_this_year"), "Film Logged This Year", "Films Logged This Year");
        }
        "bluesky" | "mastodon" | "twitter" => {
            counted(o, num("statuses_count"), "Post", "Posts");
            counted(o, num("followers_count"), "Follower", "Followers");
        }
        "paypal" => {
            if flag("verified") {
                o.push(Fact::Tag { label: "Verified Bank Account", positive: true });
            }
        }
        "ebay" => {
            let p = num("positive_feedback_percentage");
            if p > 0 {
                o.push(Fact::Count(format!("{}%", count(p)), "Positive Ratings".into()));
            }
            if flag("top_rated_seller") {
                o.push(Fact::Tag { label: "Top Rated Seller", positive: false });
            }
        }
        "tiktok" => {
            counted(o, num("follower_count"), "Follower", "Followers");
            counted(o, num("following_count"), "Following", "Following");
            counted(o, num("likes_count"), "Like", "Likes");
            if flag("verified") {
                o.push(Fact::Tag { label: "Verified", positive: false });
            }
        }
        _ => {}
    }
    out
}

/// Discord's logo in `rgb` (the "Member Since" line).
pub fn discord_logo(rgb: u32) -> egui::ImageSource<'static> {
    let key = format!("discord-{rgb:06x}");
    let bytes = coloured(&key, DISCORD, rgb);
    egui::ImageSource::Bytes { uri: format!("bytes://{key}.svg").into(), bytes: Bytes::Shared(bytes) }
}

/// The platform's name as Discord writes it.
pub fn platform_name(kind: &str) -> String {
    match kind {
        "amazon-music" => "Amazon Music",
        "battlenet" => "Battle.net",
        "bluesky" => "Bluesky",
        "bungie" => "Bungie.net",
        "crunchyroll" => "Crunchyroll",
        "domain" => "Domain",
        "ebay" => "eBay",
        "epicgames" => "Epic Games",
        "facebook" => "Facebook",
        "github" => "GitHub",
        "instagram" => "Instagram",
        "leagueoflegends" => "League of Legends",
        "letterboxd" => "Letterboxd",
        "paypal" => "PayPal",
        "playstation" => "PlayStation Network",
        "reddit" => "Reddit",
        "riotgames" => "Riot Games",
        "roblox" => "Roblox",
        "spotify" => "Spotify",
        "steam" => "Steam",
        "tiktok" => "TikTok",
        "twitch" => "Twitch",
        "twitter" | "x" => "X",
        "xbox" => "Xbox",
        "youtube" => "YouTube",
        other => return other.to_string(),
    }
    .to_string()
}

/// What Discord shows under a connection: "Member since Apr 26, 2020", then
/// counts such as "12 Games" or "254 Posts  61 Followers".
pub fn metadata_lines(meta: Option<&serde_json::Value>) -> Vec<String> {
    let Some(m) = meta else { return Vec::new() };
    let num = |k: &str| m.get(k).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
    let mut lines = Vec::new();
    if let Some(s) = m.get("created_at").and_then(|v| v.as_str()) {
        let date = chrono::DateTime::parse_from_rfc3339(s)
            .map(|d| d.date_naive())
            .ok()
            .or_else(|| chrono::NaiveDate::parse_from_str(s.get(..10).unwrap_or(s), "%Y-%m-%d").ok());
        if let Some(d) = date {
            let date = crate::dates::format(&d.and_time(chrono::NaiveTime::MIN), crate::dates::Format::ShortMonthDate);
            lines.push(crate::i18n::trf("Member since {date}", &[("date", &date)]));
        }
    }
    let mut stats = Vec::new();
    for (key, one, many) in [
        ("game_count", "Game", "Games"),
        ("item_count_dota2", "Dota 2 Item", "Dota 2 Items"),
        ("item_count_tf2", "TF2 Item", "TF2 Items"),
        ("statuses_count", "Post", "Posts"),
        ("followers_count", "Follower", "Followers"),
        ("follower_count", "Follower", "Followers"),
        ("following_count", "Following", "Following"),
        ("likes_count", "Like", "Likes"),
        ("total_karma", "Karma", "Karma"),
        ("unique_positive_feedback_count", "Positive Review", "Positive Reviews"),
    ] {
        if let Some(n) = num(key) {
            stats.push(format!("{} {}", super::popups::group_digits(n), if n == 1 { one } else { many }));
        }
    }
    if !stats.is_empty() {
        lines.push(stats.join("   "));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_stats_read_like_discord() {
        let meta = serde_json::json!({ "created_at": "2018-10-03T12:00:00+00:00", "statuses_count": "254", "followers_count": 61 });
        assert_eq!(metadata_lines(Some(&meta)), vec!["Member since Oct 3, 2018".to_string(), "254 Posts   61 Followers".to_string()]);
        let steam = serde_json::json!({ "created_at": "2020-04-26T00:00:00", "game_count": "1", "item_count_dota2": "1200" });
        assert_eq!(metadata_lines(Some(&steam)), vec!["Member since Apr 26, 2020".to_string(), "1 Game   1,200 Dota 2 Items".to_string()]);
        assert!(metadata_lines(None).is_empty());
    }

    #[test]
    fn profile_facts_follow_discord() {
        // A real Steam account's metadata: TF2 "-1" means not shared.
        let steam = serde_json::json!({ "game_count": "12", "item_count_dota2": "10", "item_count_tf2": "-1" });
        assert_eq!(facts("steam", Some(&steam)), vec![Fact::Count("12".into(), "Games".into()), Fact::Item { icon: "dota2", count: "10".into(), label: "items" }]);
        let x = serde_json::json!({ "statuses_count": "254", "followers_count": "1500000", "verified": "0" });
        assert_eq!(facts("twitter", Some(&x)), vec![Fact::Count("254".into(), "Posts".into()), Fact::Count("1.5M".into(), "Followers".into())]);
        assert!(tile("roblox").is_some() && tile("dota2").is_some());
    }
}
