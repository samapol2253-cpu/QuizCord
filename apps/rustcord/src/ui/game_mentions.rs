//! "@game" in the message box: Discord's game search for the words after it
//! (`GET /games/autocomplete`), asked as Discord web asks: at the first key,
//! then once typing pauses for 200 ms (at least every 500 ms), never twice
//! for the same words within an hour, and not at all for longer words once
//! a shorter start of them found nothing. The game picked goes in the box as
//! "@Name" and is sent as Discord's `<@$id>`.
//!
//! (Discord web also reports each search and pick; RustCord doesn't.)

use discord::model::Id;
use serde_json::Value;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// The tag the answers come back under (the words follow it).
pub const TAG: &str = "games:ac:";
/// How long an answer is used again, how many are kept.
const KEPT_FOR: Duration = Duration::from_secs(3600);
const KEPT: usize = 100;
/// Discord web's pause before asking, and the longest it waits.
const PAUSE: Duration = Duration::from_millis(200);
const MAX_WAIT: Duration = Duration::from_millis(500);
/// Games picked in this session: their names become mentions when sent.
const PICKED: usize = 20;

/// Platforms (bits), in the order Discord lists their icons.
pub const DESKTOP: u8 = 1;
pub const MOBILE: u8 = 2;
pub const CONSOLE: u8 = 4;
pub const ROBLOX: u8 = 8;

/// Apps Discord never offers here (from its web client's list).
const NOT_GAMES: [u64; 77] = [
    484425151631589378, 1124351896166076496, 1124351975702679583, 1124353289857810612, 1124353460880556183, 1124353599590379552, 1124354036020297778, 1124354174310699169,
    1124354219374297238, 1124354724301393940, 1124355292591829002, 1124355334593593364, 1124355447323906128, 1124355979383943238, 1124356108509786252, 1124356199043846164,
    1124357045823488140, 1124357133526384761, 1124357256008450188, 1124357277042888804, 1124357563014725652, 1124357621219086427, 1124357688621551638, 1124358061314818138,
    1124358311232426086, 1124358369315139704, 1124358585397293186, 1124358634739093554, 1124358645010935888, 1124358853446873148, 1124359047932555324, 1124359276488573050,
    1124359293873963008, 1124359312932884551, 1124359434689335407, 1124359758556708915, 1124360177634791564, 1124360363962552450, 1124360393519804557, 1124360545580093551,
    1124360662131425361, 1124360678858309652, 1129504691517136927, 1129504937424986152, 1129505486010589265, 1130001171172561006, 1131042996108927056, 1132690430694264872,
    1138683327470108773, 1185733153193725952, 1201723489271431208, 1202901407431266324, 1216022702519746742, 1222062501890625598, 1251038428578189345, 1262015762298830888,
    1264748775877120030, 1294962893057429605, 1297635514555306004, 1328800843922804786, 1340125468736618546, 1345440503465906216, 1366277825207861270, 1370943538572824626,
    1373812493151113266, 1381135699486445642, 1384291534962430072, 1428188279433597048, 1429242833394729142, 1441988763529117706, 1445221962757701702, 1445976787174686730,
    1447467809293733930, 1447664345839571158, 1455772568979116103, 1458671686131122269, 1459562537145077832,
];

/// A game the search found.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: Id,
    pub name: String,
    pub icon: Option<String>,
    pub platforms: u8,
}

impl Hit {
    pub fn icon_url(&self) -> Option<String> {
        self.icon.as_ref().map(|h| format!("https://cdn.discordapp.com/app-icons/{}/{h}.png?size=32&keep_aspect_ratio=false", self.id))
    }
}

#[derive(Default)]
pub struct GameSearch {
    /// Answers by words, oldest first.
    answers: Vec<(String, Instant, Vec<Hit>)>,
    /// Words asked about, the answer not in yet.
    asked: HashSet<String>,
    /// The words last typed and when they changed.
    typed: Option<(String, Instant)>,
    /// Since the last question: Some(when it went), and whether newer words
    /// wait for the pause.
    window: Option<(Instant, bool)>,
    /// Games put in the box ("@Name"), newest last.
    pub picked: Vec<(String, Id)>,
}

/// The words as Discord asks for them: trimmed, lower case, "_" as spaces,
/// at most 100 characters.
pub fn normalise(words: &str) -> Option<String> {
    let w: String = words.trim().to_lowercase().replace('_', " ").chars().take(100).collect();
    (!w.is_empty()).then_some(w)
}

/// The request for `words` (already normalised).
pub fn path(words: &str) -> String {
    // (encodeURIComponent: spaces as %20.)
    let mut q = String::with_capacity(words.len() * 3);
    for b in words.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            q.push(b as char);
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    format!("/games/autocomplete?q={q}&filter_group=default")
}

impl GameSearch {
    /// Called each frame the list is up with the words typed after "@game":
    /// the words to ask Discord about now, if any. `waiting` says whether
    /// to look again shortly.
    pub fn tick(&mut self, words: &str, now: Instant) -> (Option<String>, bool) {
        let Some(w) = normalise(words) else {
            self.typed = None;
            return (None, false);
        };
        if self.typed.as_ref().map(|(t, _)| t) != Some(&w) {
            self.typed = Some((w.clone(), now));
            match &mut self.window {
                // The first key since a pause: asked at once.
                None => {
                    self.window = Some((now, false));
                    return (self.ask(&w, now), true);
                }
                Some((_, waiting)) => *waiting = true,
            }
        }
        let changed = self.typed.as_ref().map_or(now, |(_, at)| *at);
        match self.window {
            Some((sent, true)) if now - changed >= PAUSE || now - sent >= MAX_WAIT => {
                self.window = Some((now, false));
                (self.ask(&w, now), true)
            }
            Some((sent, false)) if now - sent >= PAUSE && now - changed >= PAUSE => {
                self.window = None;
                (None, false)
            }
            _ => (None, true),
        }
    }

    /// `w` if Discord should be asked about it.
    fn ask(&mut self, w: &str, now: Instant) -> Option<String> {
        if self.asked.contains(w) || self.answer_for(w, now).is_some() {
            return None;
        }
        if self.suppressed(w, now) {
            self.keep(w.to_string(), now, Vec::new());
            return None;
        }
        self.asked.insert(w.to_string());
        Some(w.to_string())
    }

    fn answer_for(&self, w: &str, now: Instant) -> Option<&Vec<Hit>> {
        self.answers.iter().rev().find(|(q, at, _)| q == w && now - *at < KEPT_FOR).map(|(_, _, hits)| hits)
    }

    /// Discord's guess that longer words won't find anything either: the
    /// longest start of them it asked about found nothing, and was 7
    /// characters or more.
    fn suppressed(&self, w: &str, now: Instant) -> bool {
        let starts: Vec<usize> = w.char_indices().map(|(i, _)| i).skip(1).collect();
        for &end in starts.iter().rev() {
            if let Some(hits) = self.answer_for(&w[..end], now) {
                return hits.is_empty() && w[..end].chars().count() >= 7;
            }
        }
        false
    }

    fn keep(&mut self, w: String, now: Instant, hits: Vec<Hit>) {
        self.answers.retain(|(q, at, _)| *q != w && now - *at < KEPT_FOR);
        if self.answers.len() >= KEPT {
            self.answers.remove(0);
        }
        self.answers.push((w, now, hits));
    }

    /// Discord's answer for `w`.
    pub fn answer(&mut self, w: &str, result: Result<Value, String>) -> Vec<Hit> {
        self.asked.remove(w);
        let hits: Vec<Hit> = match result {
            Ok(v) => v.as_array().map(|list| list.iter().filter_map(hit).collect()).unwrap_or_default(),
            Err(e) => {
                log::warn!("game search: {e}");
                return Vec::new();
            }
        };
        self.keep(w.to_string(), Instant::now(), hits.clone());
        hits
    }

    /// What to show for `words`: the answer for them, or for the longest
    /// start of them answered so far.
    pub fn shown(&self, words: &str) -> Vec<Hit> {
        let Some(w) = normalise(words) else { return Vec::new() };
        let now = Instant::now();
        let ends: Vec<usize> = w.char_indices().map(|(i, _)| i).skip(1).chain([w.len()]).collect();
        let hits = ends.iter().rev().find_map(|&end| self.answer_for(&w[..end], now));
        hits.map(|h| h.iter().filter(|g| NOT_GAMES.binary_search(&g.id.0).is_err()).cloned().collect()).unwrap_or_default()
    }

    /// The game picked was put in the box as "@name".
    pub fn picked(&mut self, name: &str, id: Id) {
        self.picked.retain(|(n, _)| n != name);
        if self.picked.len() >= PICKED {
            self.picked.remove(0);
        }
        self.picked.push((name.to_string(), id));
    }
}

fn hit(v: &Value) -> Option<Hit> {
    let id = match &v["id"] {
        Value::String(s) => s.parse().ok()?,
        n => n.as_u64()?,
    };
    let platforms = v["platform_availability"].as_array().map_or(0, |list| {
        list.iter().fold(0, |bits, p| {
            bits | match p.as_str() {
                Some("desktop") => DESKTOP,
                Some("mobile") => MOBILE,
                Some("console") => CONSOLE,
                Some("roblox") => ROBLOX,
                _ => 0,
            }
        })
    });
    Some(Hit { id: Id(id), name: v["name"].as_str()?.to_string(), icon: v["icon"].as_str().map(str::to_string), platforms })
}

#[cfg(test)]
mod tests {
    use super::{normalise, path, GameSearch, Hit, NOT_GAMES};
    use discord::model::Id;
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[test]
    fn words_are_asked_for_as_discord_asks() {
        assert_eq!(normalise("  Minecraft_Dungeons "), Some("minecraft dungeons".into()));
        assert_eq!(normalise("   "), None);
        assert_eq!(path("half life 2"), "/games/autocomplete?q=half%20life%202&filter_group=default");
        assert!(NOT_GAMES.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn typing_asks_at_the_first_key_then_after_a_pause() {
        let mut s = GameSearch::default();
        let t = Instant::now();
        assert_eq!(s.tick("m", t).0, Some("m".into()));
        // Keys in quick succession wait…
        assert_eq!(s.tick("mi", t + Duration::from_millis(50)).0, None);
        assert_eq!(s.tick("min", t + Duration::from_millis(100)).0, None);
        // …for 200 ms of quiet.
        assert_eq!(s.tick("min", t + Duration::from_millis(310)).0, Some("min".into()));
        // Asked already: not again.
        s.answer("min", Ok(json!([{ "id": "1402418491272986635", "name": "Minecraft", "icon": "166f", "platform_availability": ["desktop", "console"] }])));
        assert_eq!(s.tick("mi", t + Duration::from_millis(400)).0, None);
        assert_eq!(s.tick("min", t + Duration::from_millis(700)).0, None);
        assert_eq!(
            s.shown("minec"),
            vec![Hit { id: Id(1402418491272986635), name: "Minecraft".into(), icon: Some("166f".into()), platforms: super::DESKTOP | super::CONSOLE }]
        );
    }

    #[test]
    fn longer_words_after_nothing_found_are_not_asked() {
        let mut s = GameSearch::default();
        let t = Instant::now();
        s.tick("qwertyui", t);
        s.answer("qwertyui", Ok(json!([])));
        assert_eq!(s.tick("qwertyuio", t + Duration::from_secs(1)).0, None);
        // (A short start that found nothing doesn't stop longer words.)
        let mut s = GameSearch::default();
        s.tick("zz", t);
        s.answer("zz", Ok(json!([])));
        assert_eq!(s.tick("zzz", t + Duration::from_secs(1)).0, Some("zzz".into()));
    }
}
