//! Your own presence, kept as Discord web keeps it (its SelfPresenceStore,
//! IdleStore and LocalActivityStore, read from web.js on 2026-12-07). When
//! it goes out is the gateway's part (`discord::gateway::PresenceSender`).
//!
//! - Until the first session opens, the status is "unknown" with no
//!   activities: IDENTIFY carries that, and Discord keeps the account's saved
//!   status. After that it is the status picked in the account's settings
//!   ("online" when none), "idle" while you're away from an Online status,
//!   with the custom status, the games' Rich Presence, the game detected
//!   running (`crate::games`) and Spotify (nothing while Invisible; one game
//!   at most).
//! - Being away is counted from the last click, wheel turn, typed character,
//!   window focus, channel switch or word said in a call, taken half a
//!   second after a burst of them ends (moving the pointer isn't using it).
//!   It's checked every 30 seconds, and as soon as you're back. After 10
//!   minutes you're idle (`since` = when you were last active); after the
//!   account's "Push Notification Inactive Timeout" (60 s unless set, 10
//!   minutes at most) the session is `afk`, which lets Discord notify your
//!   phone instead.
//! - A custom status that expires is dropped when it does, and the app
//!   clears it from the account's settings, as web does.

use discord::gateway::GatewayCommand;
use discord::model::{GuildEmoji, Id};
use discord::settings_proto::CustomStatus;
use eframe::egui;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::Notify;

/// Away this long: idle.
const IDLE_MS: u64 = 10 * 60 * 1000;
/// How often being away is checked.
const CHECK: Duration = Duration::from_secs(30);
/// Input counts this long after the last event of a burst.
const SETTLE_MS: u64 = 500;

pub type Shared = Arc<Mutex<SelfPresence>>;

/// What presence takes from the account's settings.
pub struct Settings {
    /// "online" | "idle" | "dnd" | "invisible"
    pub status: String,
    pub custom: Option<CustomStatus>,
    /// The custom status's emoji as presence carries it ([`status_emoji`]).
    pub emoji: Value,
    /// Seconds (see `UserSettings::afk_timeout`); `None` leaves it as it is.
    pub afk_timeout: Option<u32>,
}

pub struct SelfPresence {
    gateway: Option<UnboundedSender<GatewayCommand>>,
    /// Tells the app a custom status ran out.
    on_expired: Option<Box<dyn Fn() + Send>>,
    /// A session has opened since the login.
    opened: bool,
    status: String,
    custom: Option<CustomStatus>,
    emoji: Value,
    /// The games' Rich Presence, the game detected running, then what Spotify plays.
    games: Vec<Value>,
    detected: Option<Value>,
    spotify: Option<Value>,
    idle_since: Option<u64>,
    afk: bool,
    afk_timeout: u32,
}

impl Default for SelfPresence {
    fn default() -> Self {
        Self {
            gateway: None,
            on_expired: None,
            opened: false,
            status: String::new(),
            custom: None,
            emoji: Value::Null,
            games: Vec::new(),
            detected: None,
            spotify: None,
            idle_since: None,
            afk: false,
            afk_timeout: 60,
        }
    }
}

impl SelfPresence {
    /// A new login, like a fresh Discord web page (being away carries on).
    /// Returns the presence IDENTIFY starts with.
    pub fn start(&mut self, gateway: UnboundedSender<GatewayCommand>, on_expired: impl Fn() + Send + 'static) -> Value {
        let (idle_since, afk) = (self.idle_since, self.afk);
        *self = Self { gateway: Some(gateway), on_expired: Some(Box::new(on_expired)), idle_since, afk, ..Self::default() };
        self.local(crate::app::now_ms())
    }

    pub fn stop(&mut self) {
        self.gateway = None;
        self.on_expired = None;
    }

    /// READY: the session is open, with the account's settings as READY
    /// has them (`None` when they have to be asked for).
    pub fn opened(&mut self, settings: Option<Settings>) {
        self.opened = true;
        if let Some(s) = settings {
            self.apply(s);
        }
        self.push();
    }

    /// The account's status settings changed (here or on another device).
    pub fn set_settings(&mut self, s: Settings) {
        self.apply(s);
        self.push();
    }

    pub fn set_games(&mut self, games: Vec<Value>) {
        self.games = games;
        self.push();
    }

    pub fn set_detected(&mut self, game: Option<Value>) {
        self.detected = game;
        self.push();
    }

    pub fn set_spotify(&mut self, spotify: Option<Value>) {
        self.spotify = spotify;
        self.push();
    }

    fn apply(&mut self, s: Settings) {
        self.status = s.status;
        self.custom = s.custom;
        self.emoji = s.emoji;
        if let Some(t) = s.afk_timeout {
            self.afk_timeout = t;
        }
        // (The watch times the custom status's expiry anew.)
        changed().notify_one();
    }

    /// Your presence as Discord web's `getLocalPresence()` gives it.
    pub fn local(&self, now: u64) -> Value {
        let since = self.idle_since.unwrap_or(0);
        if !self.opened {
            return json!({ "status": "unknown", "since": since, "activities": [], "afk": self.afk });
        }
        let mut status = match self.status.as_str() {
            s @ ("online" | "idle" | "dnd" | "invisible") => s,
            _ => "online",
        };
        if status == "online" && since > 0 {
            status = "idle";
        }
        let activities = if status == "invisible" { Vec::new() } else { self.activities(now) };
        json!({ "status": status, "since": since, "activities": activities, "afk": self.afk })
    }

    fn activities(&self, now: u64) -> Vec<Value> {
        let mut all = Vec::new();
        if let Some(cs) = self.custom.as_ref().filter(|c| c.expires_at_ms.is_none_or(|e| e > now)) {
            all.push(custom_status_activity(cs, &self.emoji));
        }
        all.extend(self.games.iter().cloned());
        // (As Discord's app: not when a game's Rich Presence already has its name.)
        all.extend(self.detected.iter().filter(|d| !self.games.iter().any(|g| g["name"] == d["name"])).cloned());
        all.extend(self.spotify.clone());
        one_game(all)
    }

    fn push(&self) {
        if let Some(g) = &self.gateway {
            let _ = g.send(GatewayCommand::Presence(self.local(crate::app::now_ms())));
        }
    }

    /// The away check. Web changes idle, then afk, each on its own, and
    /// sends each: back from both, that is two presences a moment apart.
    fn check(&mut self, now: u64) {
        let (idle_since, afk) = away(now, active_at(now), self.afk_timeout);
        AWAY.store(idle_since.is_some() || afk, Relaxed);
        if idle_since != self.idle_since {
            self.idle_since = idle_since;
            self.push();
        }
        if afk != self.afk {
            self.afk = afk;
            self.push();
        }
    }

    fn expiry(&self) -> Option<u64> {
        self.custom.as_ref()?.expires_at_ms
    }

    /// The custom status ran out: gone from presence, and the app clears it.
    fn expire(&mut self, now: u64) {
        if self.expiry().is_some_and(|e| e <= now) {
            self.custom = None;
            self.emoji = Value::Null;
            self.push();
            if let Some(tell) = &self.on_expired {
                tell();
            }
        }
    }
}

/// The custom status as an activity, field for field as web builds it.
fn custom_status_activity(cs: &CustomStatus, emoji: &Value) -> Value {
    let mut a = json!({ "name": "Custom Status", "type": 4, "emoji": emoji, "metadata": {} });
    if !cs.text.is_empty() {
        a["state"] = json!(cs.text);
    }
    if let Some(end) = cs.expires_at_ms {
        a["timestamps"] = json!({ "end": end });
    }
    if let Some(label) = &cs.label {
        a["details"] = json!(label);
        a["metadata"]["label"] = json!(label);
    }
    a
}

/// The custom status's emoji as web puts it in presence: a custom emoji
/// from one of your servers that can be used, by its ID; else the Unicode
/// emoji its name names; else none (`null`).
pub fn status_emoji(cs: &CustomStatus, find: impl FnOnce(Id) -> Option<GuildEmoji>) -> Value {
    if let Some((id, e)) = cs.emoji_id.and_then(|id| find(id).map(|e| (id, e))).filter(|(_, e)| e.available != Some(false)) {
        return json!({ "id": id.to_string(), "name": e.name, "animated": e.animated });
    }
    match cs.emoji_name.as_deref().and_then(unicode_emoji) {
        Some(e) => json!({ "id": null, "name": e, "animated": false }),
        None => Value::Null,
    }
}

/// The Unicode emoji `name` names (a shortcode or the emoji itself), as
/// Discord spells it.
fn unicode_emoji(name: &str) -> Option<String> {
    if let Some(e) = crate::emoji::from_shortcode(name).or_else(|| crate::emoji::shortcode_of(name).and_then(crate::emoji::from_shortcode)) {
        return Some(e);
    }
    // In a skin tone (the table has each emoji once, untoned).
    let base: String = name.chars().filter(|c| !('\u{1F3FB}'..='\u{1F3FF}').contains(c)).collect();
    (base.len() < name.len() && crate::emoji::shortcode_of(&base).is_some()).then(|| name.to_string())
}

/// Web shows one game at most: with several, the first in Discord's order
/// goes with the rest, all in that order.
fn one_game(list: Vec<Value>) -> Vec<Value> {
    let playing = |a: &Value| a["type"] == 0;
    if list.iter().filter(|a| playing(a)).count() <= 1 {
        return list;
    }
    let (mut games, mut out): (Vec<Value>, Vec<Value>) = list.into_iter().partition(playing);
    games.sort_by(activity_order);
    out.push(games.swap_remove(0));
    out.sort_by(activity_order);
    out
}

/// Discord's order of activities: custom status, competing, streaming,
/// playing, the rest; then the ones with details first; then the newest.
fn activity_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    let rank = |v: &Value| match v["type"].as_u64() {
        Some(4) => 4,
        Some(5) => 3,
        Some(1) => 2,
        Some(0) => 1,
        _ => 0,
    };
    let rich = |v: &Value| {
        v["type"] != 4
            && (!v["details"].is_null() || !v["assets"]["large_image"].is_null() || !v["assets"]["small_text"].is_null() || !v["party"].is_null() || !v["secrets"].is_null() || !v["state"].is_null())
    };
    let created = |v: &Value| v["created_at"].as_u64().unwrap_or(0);
    rank(b).cmp(&rank(a)).then(rich(b).cmp(&rich(a))).then(created(b).cmp(&created(a)))
}

// ---- being away ----------------------------------------------------------------

static STARTED: OnceLock<u64> = OnceLock::new();
/// When RustCord was last used, as far as it has counted (ms since the
/// epoch; 0: not since the start).
static ACTIVE: AtomicU64 = AtomicU64::new(0);
/// The last click, wheel turn or key of a burst (ms since the epoch; 0:
/// none yet). It counts once the burst has stopped for half a second.
static TYPED: AtomicU64 = AtomicU64::new(0);
/// Idle or afk: input then needs a check at once.
static AWAY: AtomicBool = AtomicBool::new(false);

fn back() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

/// The settings changed (a custom status's expiry with them).
fn changed() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

/// A frame's input, counted as web counts it: a mouse button let go, the
/// wheel, a typed character or Enter count once they stop for half a
/// second (web debounces them); the window gaining or losing focus counts
/// at once.
pub fn note(events: &[egui::Event]) {
    use egui::Event;
    if events.iter().any(|e| matches!(e, Event::WindowFocused(_))) {
        active();
    }
    let typed = |e: &Event| {
        matches!(e, Event::PointerButton { pressed: false, .. } | Event::MouseWheel { .. } | Event::Text(_) | Event::Key { key: egui::Key::Enter, pressed: true, .. })
    };
    if events.iter().any(typed) {
        let now = crate::app::now_ms();
        let before = TYPED.swap(now, Relaxed);
        // (A burst that had stopped long enough has counted.)
        if before != 0 && now >= before + SETTLE_MS {
            ACTIVE.fetch_max(before + SETTLE_MS, Relaxed);
        }
        nudge();
    }
}

/// You used RustCord in a way that counts at once: another channel, a
/// voice channel joined or left, your own voice.
pub fn active() {
    ACTIVE.fetch_max(crate::app::now_ms(), Relaxed);
    nudge();
}

fn nudge() {
    if AWAY.load(Relaxed) {
        back().notify_one();
    }
}

/// When you last used RustCord, as web's IdleStore has it at `now`: a burst
/// of input counts from half a second after it stopped.
fn active_at(now: u64) -> u64 {
    last_used(*STARTED.get_or_init(crate::app::now_ms), ACTIVE.load(Relaxed), TYPED.load(Relaxed), now)
}

/// The latest of the start, what counted at once, and the last burst of
/// input from half a second after it stopped (nothing while it goes on).
fn last_used(start: u64, active: u64, typed: u64, now: u64) -> u64 {
    let settled = if typed != 0 && now >= typed + SETTLE_MS { typed + SETTLE_MS } else { 0 };
    start.max(active).max(settled)
}

/// Away at `now`: idle since when (if idle), and afk.
fn away(now: u64, active_at: u64, afk_timeout: u32) -> (Option<u64>, bool) {
    let quiet = now.saturating_sub(active_at);
    let idle_since = (quiet > IDLE_MS).then_some(active_at);
    let afk = afk_timeout == 0 || quiet > (u64::from(afk_timeout) * 1000).min(IDLE_MS);
    (idle_since, afk)
}

/// For the life of the app: the away check, and the custom status's expiry.
pub async fn watch(shared: Shared) {
    active_at(0);
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + CHECK, CHECK);
    loop {
        let expiry = shared.lock().ok().and_then(|p| p.expiry());
        let until_expiry = expiry.map(|e| Duration::from_millis(e.saturating_sub(crate::app::now_ms())));
        tokio::select! {
            _ = tick.tick() => {}
            _ = back().notified() => {
                // What counts at once is back at once; a burst once it stops.
                if let Ok(mut p) = shared.lock() {
                    p.check(crate::app::now_ms());
                }
                settle().await;
            }
            _ = changed().notified() => continue,
            _ = tokio::time::sleep(until_expiry.unwrap_or_default()), if until_expiry.is_some() => {
                if let Ok(mut p) = shared.lock() {
                    p.expire(crate::app::now_ms());
                }
                continue;
            }
        }
        if let Ok(mut p) = shared.lock() {
            p.check(crate::app::now_ms());
        }
    }
}

/// Until input has stopped for half a second.
async fn settle() {
    loop {
        let (due, now) = (TYPED.load(Relaxed) + SETTLE_MS, crate::app::now_ms());
        if now >= due {
            return;
        }
        tokio::time::sleep(Duration::from_millis(due - now)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(status: &str) -> SelfPresence {
        SelfPresence { opened: true, status: status.into(), ..Default::default() }
    }

    #[test]
    fn before_the_first_session_opens_the_status_is_unknown() {
        let p = SelfPresence { status: "dnd".into(), games: vec![json!({ "type": 0, "name": "Game" })], ..Default::default() };
        assert_eq!(p.local(0), json!({ "status": "unknown", "since": 0, "activities": [], "afk": false }));
    }

    #[test]
    fn online_turns_idle_while_away_and_the_rest_stay() {
        let mut p = opened("online");
        p.idle_since = Some(1_000);
        p.afk = true;
        assert_eq!(p.local(0), json!({ "status": "idle", "since": 1_000, "activities": [], "afk": true }));
        p.status = "dnd".into();
        assert_eq!(p.local(0)["status"], "dnd");
        assert_eq!(p.local(0)["since"], 1_000);
        // No status in the settings: online.
        assert_eq!(opened("").local(0)["status"], "online");
    }

    #[test]
    fn invisible_shows_no_activities() {
        let mut p = opened("invisible");
        p.custom = Some(CustomStatus { text: "hi".into(), ..Default::default() });
        p.games = vec![json!({ "type": 0, "name": "Game" })];
        p.spotify = Some(json!({ "type": 2, "name": "Spotify" }));
        assert_eq!(p.local(0)["activities"], json!([]));
        p.status = "online".into();
        let names: Vec<_> = p.local(0)["activities"].as_array().unwrap().iter().map(|a| a["name"].clone()).collect();
        assert_eq!(names, [json!("Custom Status"), json!("Game"), json!("Spotify")]);
    }

    #[test]
    fn the_custom_status_is_built_as_web_builds_it() {
        let cs = CustomStatus { text: "busy".into(), expires_at_ms: Some(5_000), ..Default::default() };
        let emoji = json!({ "id": null, "name": "🦀", "animated": false });
        assert_eq!(
            custom_status_activity(&cs, &emoji),
            json!({ "name": "Custom Status", "type": 4, "state": "busy", "timestamps": { "end": 5_000 }, "emoji": emoji, "metadata": {} })
        );
        let labelled = CustomStatus { label: Some("l".into()), ..Default::default() };
        assert_eq!(
            custom_status_activity(&labelled, &Value::Null),
            json!({ "name": "Custom Status", "type": 4, "emoji": null, "details": "l", "metadata": { "label": "l" } })
        );
        // Gone once it has expired.
        let mut p = opened("online");
        p.custom = Some(cs);
        assert_eq!(p.local(4_999)["activities"].as_array().unwrap().len(), 1);
        assert_eq!(p.local(5_000)["activities"], json!([]));
    }

    #[test]
    fn status_emoji_is_a_usable_custom_one_or_a_unicode_one() {
        let pepe = GuildEmoji { id: Some(Id(7)), name: Some("pepe".into()), animated: true, ..Default::default() };
        let cs = CustomStatus { emoji_id: Some(Id(7)), emoji_name: Some("pepe_old".into()), ..Default::default() };
        assert_eq!(status_emoji(&cs, |_| Some(pepe.clone())), json!({ "id": "7", "name": "pepe", "animated": true }));
        // Not in any of your servers (and not a Unicode name): none.
        assert_eq!(status_emoji(&cs, |_| None), Value::Null);
        let gone = GuildEmoji { available: Some(false), ..pepe };
        assert_eq!(status_emoji(&cs, |_| Some(gone)), Value::Null);
        let unicode = CustomStatus { emoji_name: Some("🦀".into()), ..Default::default() };
        assert_eq!(status_emoji(&unicode, |_| None), json!({ "id": null, "name": "🦀", "animated": false }));
        let toned = CustomStatus { emoji_name: Some("👍🏽".into()), ..Default::default() };
        assert_eq!(status_emoji(&toned, |_| None)["name"], "👍🏽");
    }

    #[test]
    fn one_game_at_most() {
        let plain = json!({ "type": 0, "name": "Plain" });
        let rich = json!({ "type": 0, "name": "Rich", "details": "level 3" });
        let song = json!({ "type": 2, "name": "Spotify" });
        let custom = json!({ "type": 4, "name": "Custom Status" });
        let one = one_game(vec![custom.clone(), plain.clone(), song.clone()]);
        assert_eq!(one, [custom.clone(), plain.clone(), song.clone()]);
        assert_eq!(one_game(vec![song.clone(), plain, rich.clone(), custom.clone()]), [custom, rich, song]);
    }

    /// A detected game goes out after the games' Rich Presence, and not at
    /// all when one of them is the same game.
    #[test]
    fn a_detected_game_gives_way_to_its_rich_presence() {
        let detected = json!({ "type": 0, "name": "Deep Game", "timestamps": { "start": 5 } });
        let mut p = SelfPresence { opened: true, status: "online".into(), detected: Some(detected.clone()), ..Default::default() };
        assert_eq!(p.local(10)["activities"], json!([detected]));
        let rich = json!({ "type": 0, "name": "Deep Game", "details": "level 3" });
        p.games = vec![rich.clone()];
        assert_eq!(p.local(10)["activities"], json!([rich]));
    }

    #[test]
    fn back_from_idle_and_afk_sends_two_presences_idle_first() {
        let (gateway, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let mut p = SelfPresence { gateway: Some(gateway), opened: true, status: "online".into(), idle_since: Some(1), afk: true, ..Default::default() };
        // (Just now used: neither idle nor afk.)
        p.check(active_at(crate::app::now_ms()));
        let next =|sent: &mut tokio::sync::mpsc::UnboundedReceiver<GatewayCommand>| match sent.try_recv() {
            Ok(GatewayCommand::Presence(v)) => v,
            _ => Value::Null,
        };
        assert_eq!(next(&mut sent), json!({ "status": "online", "since": 0, "activities": [], "afk": true }));
        assert_eq!(next(&mut sent), json!({ "status": "online", "since": 0, "activities": [], "afk": false }));
        assert!(sent.try_recv().is_err());
    }

    #[test]
    fn away_after_the_inactive_timeout_and_idle_after_ten_minutes() {
        let at = 1_000_000;
        assert_eq!(away(at + 30_000, at, 60), (None, false));
        assert_eq!(away(at + 61_000, at, 60), (None, true));
        assert_eq!(away(at + 61_000, at, 300), (None, false));
        // A timeout over ten minutes counts as ten; 0 is always afk.
        assert_eq!(away(at + IDLE_MS + 1, at, 3_600), (Some(at), true));
        assert_eq!(away(at, at, 0), (None, true));
        // Input still settling: not away.
        assert_eq!(away(at - 100, at, 0).0, None);
    }

    #[test]
    fn input_counts_half_a_second_after_it_stops_and_focus_at_once() {
        // Still typing: the last time before it.
        assert_eq!(last_used(1_000, 5_000, 9_800, 10_000), 5_000);
        // Stopped half a second ago: from then.
        assert_eq!(last_used(1_000, 5_000, 9_500, 10_000), 10_000);
        // A focus change after it counts from itself.
        assert_eq!(last_used(1_000, 12_000, 9_500, 20_000), 12_000);
        assert_eq!(last_used(1_000, 0, 0, 20_000), 1_000);
    }
}
