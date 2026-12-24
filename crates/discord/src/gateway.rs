//! Discord gateway (WebSocket) connection with heartbeating, resume and
//! reconnect-with-backoff.
//!
//! IDENTIFY sends the web client's `capabilities`
//! ([`crate::fingerprint::CAPABILITIES`]): a set of switches, each asking for
//! a newer form of READY or of the events after it. What they change for
//! RustCord (names from the community's documentation; Discord publishes none):
//!
//! | bit | name | what changes |
//! |---|---|---|
//! | 0 | LAZY_USER_NOTES | READY has no `notes` (they are read per profile) |
//! | 2, 3 | VERSIONED_READ_STATES, VERSIONED_USER_GUILD_SETTINGS | `read_state` and `user_guild_settings` are `{version, partial, entries}` |
//! | 4 | DEDUPE_USER_OBJECTS | everyone is listed once in READY's `users` and named by ID elsewhere; your own members are in `merged_members`; a server's details are under `properties` |
//! | 5 | PRIORITIZED_READY_PAYLOAD | presences, voice states and other members follow in READY_SUPPLEMENTAL |
//! | 6 | MULTIPLE_GUILD_EXPERIMENT_POPULATIONS | (experiments aren't read) |
//! | 7 | NON_CHANNEL_READ_STATES | `read_state` has entries that aren't channels (`read_state_type`) |
//! | 8 | AUTH_TOKEN_REFRESH | READY may carry a new login token ([`GatewayEvent::TokenRefreshed`]) |
//! | 9 | USER_SETTINGS_PROTO | settings come as `user_settings_proto` only |
//! | 10 | CLIENT_STATE_V2 | IDENTIFY's `client_state` (nothing is kept between sessions: sent empty) |
//! | 12 | AUTO_CALL_CONNECT | CALL_CREATE for calls already going on, unasked |
//! | 13 | DEBOUNCE_MESSAGE_REACTIONS | MESSAGE_REACTION_ADD_MANY |
//! | 14 | PASSIVE_GUILD_UPDATE_V2 | PASSIVE_UPDATE_V2 for servers that aren't open |
//! | 15 | CHANNEL_OBFUSCATION | channels you can't see come without their names |
//! | 17, 19, 20 | (undocumented) | nothing seen to change |
//!
//! A READY that isn't in that form (Discord changed it) makes the session
//! start over without capabilities, for the classic READY, which is still read.
//!
//! Your presence goes out as Discord web's ConnectionStore sends it (see
//! [`PresenceSender`]); what it holds is the app's to say
//! ([`GatewayCommand::Presence`]).

use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;
use wreq::ws::message::Message as WsMessage;

pub const GATEWAY_URL: &str = "wss://gateway.discord.gg";

/// Commands queued while there's no live session (before READY, or during
/// a reconnect backoff) are sent once there is one; older ones are dropped.
const MAX_PENDING: usize = 64;

#[derive(Debug)]
pub enum GatewayEvent {
    Connecting,
    /// READY or RESUMED received.
    Connected,
    Dispatch { name: String, data: Value },
    /// READY brought a new login token: the old one is to be dropped, here
    /// (the gateway itself already uses the new one) and wherever it is kept.
    TokenRefreshed(String),
    Disconnected { reason: String },
    /// Close code 4004: the token is invalid. The loop stops.
    AuthFailed,
    /// Unrecoverable close code. The loop stops.
    Fatal(String),
}

#[derive(Debug)]
pub enum GatewayCommand {
    Send(Value),
    /// Your presence as the app has it now (Discord web's
    /// `SelfPresenceStore.getLocalPresence()`): `{status, since, activities,
    /// afk}`. IDENTIFY carries it; a live session sends it when it changed.
    Presence(Value),
    Shutdown,
}

enum SessionEnd {
    Reconnect(String),
    AuthFailed,
    Fatal(String),
    Shutdown,
}

/// Is this an address the login token may be sent to (RESUME carries it)?
/// Only Discord's own gateways, over TLS: `wss://` on discord.gg.
fn is_discord_gateway(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("wss://") else { return false };
    let host = rest.split(['/', '?', ':']).next().unwrap_or_default().to_ascii_lowercase();
    host == "discord.gg" || host.ends_with(".discord.gg")
}

/// A payload's text as Discord web writes it: `{"op":…,"d":…}`, with the
/// fields of what it sends in the order its code lists them. (serde_json
/// sorts an object's keys, which would put `"d"` before `"op"`: no web
/// client writes that.)
fn payload_text(op: u64, d: &Value) -> String {
    let first: &[&str] = match op {
        3 => PRESENCE_FIELDS,
        4 => &["guild_id", "channel_id", "self_mute", "self_deaf", "self_video", "flags"],
        6 => &["token", "session_id", "seq"],
        _ => &[],
    };
    serde_json::to_string(&Outgoing { op, d: Ordered(d, first) }).unwrap_or_default()
}

/// How long a session stays up before its 4003 counts as a first one again
/// (see the 4003 close in `session`).
const HEALTHY_SESSION: Duration = Duration::from_secs(60);

/// A presence's fields in web's order (its `presenceUpdate`).
const PRESENCE_FIELDS: &[&str] = &["status", "since", "activities", "afk"];

#[derive(serde::Serialize)]
struct Outgoing<D> {
    op: u64,
    d: D,
}

/// An object written with `first`'s keys in that order, the rest after them.
struct Ordered<'a>(&'a Value, &'a [&'a str]);

impl serde::Serialize for Ordered<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let Value::Object(map) = self.0 else { return self.0.serialize(s) };
        let mut out = s.serialize_map(Some(map.len()))?;
        for key in self.1 {
            if let Some(v) = map.get(*key) {
                out.serialize_entry(key, v)?;
            }
        }
        for (k, v) in map.iter().filter(|(k, _)| !self.1.contains(&k.as_str())) {
            out.serialize_entry(k, v)?;
        }
        out.end()
    }
}

/// Op 3s allowed per [`PRESENCE_WINDOW`], as Discord web limits itself.
const PRESENCE_LIMIT: usize = 5;
const PRESENCE_WINDOW: Duration = Duration::from_secs(20);

/// Op 3 as Discord web's ConnectionStore sends it: the app's presence goes
/// out when it differs from the last one sent, and only while a session is
/// up (READY or RESUMED in). The first comparison is with the presence web's
/// store starts from (online, nothing more), so an account that is plainly
/// online sends none after READY. At most 5 go out in 20 seconds; one over
/// the limit waits, and a newer one replaces it. After RESUMED, the last one
/// sent goes out again. Across sessions all of this carries on, as it does
/// in a web page.
struct PresenceSender {
    /// What the app has now; IDENTIFY carries it.
    local: Value,
    /// The last one sent.
    committed: Value,
    /// When each recent send stops counting against the limit.
    window: std::collections::VecDeque<Instant>,
    /// One the limit holds back, and when it may go.
    held: Option<(Instant, Value)>,
}

impl Default for PresenceSender {
    fn default() -> Self {
        Self {
            local: Value::Null,
            committed: json!({ "status": "online", "since": 0, "activities": [], "afk": false }),
            window: Default::default(),
            held: None,
        }
    }
}

impl PresenceSender {
    /// The app's presence is now `local`: the op 3 to send now, if any.
    fn update(&mut self, local: Value, live: bool, now: Instant) -> Option<Value> {
        self.local = local;
        if !live || self.local == self.committed {
            return None;
        }
        self.committed = self.local.clone();
        self.submit(self.committed.clone(), now)
    }

    /// After RESUMED: the last presence sent, again.
    fn resend(&mut self, now: Instant) -> Option<Value> {
        self.submit(self.committed.clone(), now)
    }

    /// The held-back one's time has come.
    fn release(&mut self, now: Instant) -> Option<Value> {
        let (_, presence) = self.held.take()?;
        self.submit(presence, now)
    }

    fn submit(&mut self, presence: Value, now: Instant) -> Option<Value> {
        self.held = None;
        while self.window.front().is_some_and(|t| *t <= now) {
            self.window.pop_front();
        }
        if self.window.len() < PRESENCE_LIMIT {
            self.window.push_back(now + PRESENCE_WINDOW);
            Some(json!({ "op": 3, "d": presence }))
        } else {
            self.held = Some((self.window[0], presence));
            None
        }
    }
}

#[derive(Default)]
struct SessionState {
    /// The login token (replaced when READY brings a new one).
    token: String,
    presence: PresenceSender,
    /// A READY asked for with capabilities couldn't be read: until the app
    /// restarts, sessions ask for the classic one.
    classic: bool,
    session_id: Option<String>,
    resume_url: Option<String>,
    seq: Option<u64>,
    backoff: u64,
    /// Sessions Discord closed as not authenticated (4003): each waits longer
    /// before the next IDENTIFY.
    unauthenticated: u32,
    /// When the current session came up (READY or RESUMED). One that stays
    /// up a while ends a run of 4003s, however it ends.
    up_since: Option<Instant>,
    /// Payloads to send as soon as a session is up (see [`MAX_PENDING`]).
    pending: Vec<Value>,
    /// What the app sent last (op, size, start of it), to name the culprit
    /// when Discord closes with 4002 "decode error". Never IDENTIFY/RESUME
    /// (they hold the token).
    recent: std::collections::VecDeque<(u64, usize, String)>,
}

/// Gateway payloads over this many bytes are refused with close code 4002.
const MAX_PAYLOAD: usize = 4096;

impl SessionState {
    /// Note an app payload going out; returns its text, or None (with a
    /// warning) if it's too big for Discord, which would end the session.
    fn outgoing(&mut self, v: &Value) -> Option<String> {
        let op = v["op"].as_u64().unwrap_or(0);
        let text = payload_text(op, &v["d"]);
        if text.len() > MAX_PAYLOAD {
            log::warn!("gateway: not sending op {op}: {} bytes is over Discord's {MAX_PAYLOAD}-byte limit", text.len());
            return None;
        }
        if self.recent.len() >= 6 {
            self.recent.pop_front();
        }
        let preview: String = text.chars().take(240).collect();
        self.recent.push_back((op, text.len(), preview));
        Some(text)
    }

    fn queue(&mut self, v: Value) {
        if self.pending.len() >= MAX_PENDING {
            self.pending.remove(0);
        }
        self.pending.push(v);
    }

    /// An op 3 from [`PresenceSender`] going out: its text. The log says
    /// what it holds, never the custom status's words.
    fn presence_out(&mut self, op3: &Value) -> Option<String> {
        let p = &op3["d"];
        let activities = p["activities"].as_array().map_or(0, Vec::len);
        log::info!(
            "gateway: presence sent ({}, {activities} activit{}{})",
            p["status"].as_str().unwrap_or("?"),
            if activities == 1 { "y" } else { "ies" },
            if p["afk"] == true { ", afk" } else { "" }
        );
        self.outgoing(op3)
    }
}

/// Run the gateway until `Shutdown`, an auth failure or a fatal close.
/// `presence` is the app's to begin with (see [`GatewayCommand::Presence`]).
pub async fn run<F>(token: String, presence: Value, mut cmds: UnboundedReceiver<GatewayCommand>, emit: F)
where
    F: Fn(GatewayEvent) + Send + Sync + 'static,
{
    let mut state = SessionState {
        token,
        backoff: 1,
        ..Default::default()
    };
    state.presence.local = presence;
    loop {
        emit(GatewayEvent::Connecting);
        let base = match (&state.session_id, &state.resume_url) {
            (Some(_), Some(url)) => url.clone(),
            _ => GATEWAY_URL.to_string(),
        };
        // As Discord's web client builds it in a browser (zstd-stream is only
        // for its desktop app): one deflate stream per connection.
        let url = format!("{}/?encoding=json&v=9&compress=zlib-stream", base.trim_end_matches('/'));

        match session(&url, &mut state, &mut cmds, &emit).await {
            SessionEnd::Shutdown => return,
            SessionEnd::AuthFailed => {
                emit(GatewayEvent::AuthFailed);
                return;
            }
            SessionEnd::Fatal(e) => {
                emit(GatewayEvent::Fatal(e));
                return;
            }
            SessionEnd::Reconnect(reason) => {
                log::info!("gateway disconnected: {reason}");
                emit(GatewayEvent::Disconnected { reason });
            }
        }

        // Back off, keeping whatever the app asks for meanwhile (member list
        // subscriptions, voice state…) for the next session.
        let deadline = Instant::now() + Duration::from_secs(state.backoff);
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                cmd = cmds.recv() => match cmd {
                    Some(GatewayCommand::Send(v)) => state.queue(v),
                    Some(GatewayCommand::Presence(p)) => {
                        state.presence.update(p, false, Instant::now());
                    }
                    Some(GatewayCommand::Shutdown) | None => return,
                },
            }
        }
        state.backoff = (state.backoff * 2).min(60);
    }
}

/// The `capabilities` IDENTIFY sends (0: none, the classic READY).
static CAPABILITIES: AtomicU64 = AtomicU64::new(crate::fingerprint::CAPABILITIES);

/// Developer override of the capabilities sent with IDENTIFY (`None`: none).
pub fn set_capabilities(capabilities: Option<u64>) {
    CAPABILITIES.store(capabilities.unwrap_or(0), Ordering::Relaxed);
}

/// The capabilities to identify with, if any.
fn capabilities(classic: bool) -> Option<u64> {
    let c = CAPABILITIES.load(Ordering::Relaxed);
    (!classic && c != 0).then_some(c)
}

/// IDENTIFY's fields, in the order Discord web's `_doIdentify` writes them.
#[derive(serde::Serialize)]
struct Identify<'a> {
    token: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    capabilities: Option<u64>,
    properties: crate::fingerprint::Properties,
    #[serde(skip_serializing_if = "Option::is_none")]
    presence: Option<Ordered<'a>>,
    compress: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_state: Option<Value>,
}

/// IDENTIFY like Discord's web client: same properties as the REST
/// X-Super-Properties, the app's presence (on a fresh start its status is
/// "unknown", and Discord keeps the account's own), and its capabilities
/// (see the module's table). Its text, as it goes out.
fn identify(token: &str, presence: &Value, capabilities: Option<u64>) -> String {
    let d = Identify {
        token,
        capabilities,
        properties: crate::fingerprint::properties(),
        presence: (!presence.is_null()).then_some(Ordered(presence, PRESENCE_FIELDS)),
        compress: false,
        // Nothing is kept from an earlier session: everything comes in full.
        client_state: capabilities.map(|_| json!({ "guild_versions": {} })),
    };
    serde_json::to_string(&Outgoing { op: 2, d }).unwrap_or_default()
}

/// Is this READY in the form the capabilities ask for: everyone listed once,
/// and a list of your own members for each server?
fn is_compact(ready: &Value) -> bool {
    let count = |key: &str| ready[key].as_array().map_or(0, Vec::len);
    ready["users"].is_array() && ready["guilds"].is_array() && count("guilds") == count("merged_members")
}

/// The new login token a READY carries, taken out of it (READY goes on to the
/// app, which keeps a copy on disk).
fn take_auth_token(ready: &mut Value) -> Option<String> {
    match ready.as_object_mut()?.remove("auth_token")? {
        Value::String(token) if !token.is_empty() => Some(token),
        _ => None,
    }
}

fn jitter(max_ms: u64) -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    nanos % max_ms.max(1)
}

/// Each zlib-stream message ends with an empty sync flush.
const ZLIB_SUFFIX: [u8; 4] = [0, 0, 0xff, 0xff];

/// Inflate one complete zlib-stream message (the context carries over).
fn inflate(z: &mut flate2::Decompress, input: &[u8]) -> Option<String> {
    // Room is made a piece at a time: `decompress_vec` zero-fills all the
    // room it is given, which put READY's whole estimate in RAM (15 MB of
    // pages touched for 8 MB of text).
    let piece = (input.len() * 2).clamp(16 << 10, 1 << 20);
    let mut out: Vec<u8> = Vec::with_capacity(input.len() * 8);
    let mut pos = 0;
    loop {
        let len = out.len();
        out.resize(len + piece, 0);
        let (before_in, before_out) = (z.total_in(), z.total_out());
        let status = z.decompress(&input[pos..], &mut out[len..], flate2::FlushDecompress::Sync).ok()?;
        pos += (z.total_in() - before_in) as usize;
        let written = (z.total_out() - before_out) as usize;
        out.truncate(len + written);
        if status == flate2::Status::StreamEnd || (pos >= input.len() && written < piece) {
            break;
        }
        if written == 0 && z.total_in() == before_in {
            return None; // (Stuck: input left that gives nothing.)
        }
    }
    String::from_utf8(out).ok()
}

/// Text of a gateway message: plain, or a finished zlib-stream chunk.
/// None while a compressed message is still arriving in pieces.
fn message_text(msg: WsMessage, z: &mut flate2::Decompress, buf: &mut Vec<u8>) -> Result<Option<String>, String> {
    match msg {
        WsMessage::Text(t) => Ok(Some(t.as_str().to_owned())),
        WsMessage::Binary(b) => {
            let text = if buf.is_empty() && b.ends_with(&ZLIB_SUFFIX) {
                // A whole message (nearly always): no copy of it.
                inflate(z, &b)
            } else {
                buf.extend_from_slice(&b);
                if !buf.ends_with(&ZLIB_SUFFIX) {
                    return Ok(None);
                }
                let text = inflate(z, buf);
                // (Not kept at the size of the biggest message, READY's MBs.)
                *buf = Vec::new();
                text
            };
            text.map(Some).ok_or_else(|| "couldn't decompress a gateway message".to_string())
        }
        _ => Ok(None),
    }
}

/// A gateway payload with `d` left unparsed, so READY can take the lean path.
#[derive(Deserialize)]
struct Envelope<'a> {
    op: u64,
    #[serde(default)]
    s: Option<u64>,
    #[serde(default)]
    t: Option<String>,
    #[serde(borrow, default)]
    d: Option<&'a RawValue>,
}

struct Payload {
    op: u64,
    seq: Option<u64>,
    name: Option<String>,
    data: Value,
}

/// Parse a payload. READY (tens of MB on a big account) keeps only the parts
/// RustCord reads; everything else is skipped without being built in memory.
fn parse_payload(text: &str) -> Result<Payload, serde_json::Error> {
    let env: Envelope = serde_json::from_str(text)?;
    let data = match env.d {
        None => Value::Null,
        Some(raw) if env.op == 0 && env.t.as_deref() == Some("READY") => ready_lite::parse(raw.get())?,
        Some(raw) => serde_json::from_str(raw.get())?,
    };
    Ok(Payload { op: env.op, seq: env.s, name: env.t, data })
}

/// READY's data, or the snapshot RustCord saved from it, with only the parts
/// RustCord reads (see `ready_lite`). Snapshots saved before 0.4.44 hold the
/// servers' channels as lists: read like this, they don't become a `Value`
/// tree either.
pub fn parse_ready(json: &str) -> Result<Value, serde_json::Error> {
    ready_lite::parse(json)
}

/// READY carries a lot a client never needs (experiments, notification
/// settings, tutorial state, analytics tokens…). Parsing it all into a
/// `Value` costs several times the JSON's size in RAM and a good part of
/// the time between connecting and seeing the account. This parses only an
/// allowlist of keys, skipping the rest in the deserializer (no allocation).
mod ready_lite {
    use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
    use serde_json::{value::RawValue, Map, Value};
    use std::fmt;

    /// Keys of an object to keep; `nested` keys hold arrays of objects that
    /// are filtered with their own `Keep`; `as_text` keys are kept as their
    /// JSON text (a string), not as a `Value` tree.
    pub struct Keep {
        keys: &'static [&'static str],
        nested: &'static [(&'static str, &'static Keep)],
        as_text: &'static [&'static str],
    }

    static GUILD: Keep = Keep {
        keys: &[
            "id", "name", "icon", "owner_id", "unavailable", "properties", "members", "presences", "voice_states",
            // Boost level / count and banner: top-level on user READY guilds
            // (the channel list header and Server Boosts page need them).
            "premium_subscription_count", "premium_tier", "banner", "features", "premium_progress_bar_enabled",
            // What the server spent Boosts on (Server Boosts page: "Spent").
            "premium_features",
            // The server's tag (server dropdown → Server Tag).
            "profile",
            // How many people are in it (Rencord's MemberCount).
            "member_count",
        ],
        nested: &[("guild_scheduled_events", &EVENT)],
        // Nine tenths of READY: thousands of small objects, each a map of
        // keys as a `Value` (~4 KB a channel), only ever read into
        // `model::Guild`, which takes the text as it is (`list_or_text`).
        as_text: &["channels", "roles", "emojis", "stickers"],
    };

    /// A server's scheduled events (the Events row, Happening Now, the Events
    /// popup), kept as Discord web keeps them from READY.
    static EVENT: Keep = Keep {
        keys: &[
            "id", "guild_id", "channel_id", "creator_id", "creator", "name", "description", "scheduled_start_time",
            "scheduled_end_time", "status", "entity_type", "entity_metadata", "image",
        ],
        nested: &[],
        as_text: &[],
    };

    pub static READY: Keep = Keep {
        keys: &[
            "user", "private_channels", "users", "relationships", "read_state", "user_guild_settings", "user_settings",
            "user_settings_proto", "merged_members", "merged_presences", "presences", "sessions", "session_id",
            "resume_gateway_url", "auth_token",
            // The account's experiment variants (what the Nitro Home shows).
            "apex_experiments",
        ],
        nested: &[("guilds", &GUILD)],
        as_text: &[],
    };

    pub fn parse(json: &str) -> Result<Value, serde_json::Error> {
        let mut de = serde_json::Deserializer::from_str(json);
        let v = (&READY).deserialize(&mut de)?;
        de.end()?;
        Ok(v)
    }

    impl<'de> DeserializeSeed<'de> for &'static Keep {
        type Value = Value;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
            d.deserialize_any(ObjectVisitor(self))
        }
    }

    struct ObjectVisitor(&'static Keep);

    impl<'de> Visitor<'de> for ObjectVisitor {
        type Value = Value;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an object")
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
            Ok(Value::Null)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
            let mut out = Map::new();
            while let Some(key) = map.next_key::<String>()? {
                if let Some((_, sub)) = self.0.nested.iter().find(|(k, _)| *k == key) {
                    out.insert(key, map.next_value_seed(ArrayOf(sub))?);
                } else if self.0.keys.contains(&key.as_str()) {
                    out.insert(key, map.next_value::<Value>()?);
                } else if self.0.as_text.contains(&key.as_str()) {
                    out.insert(key, map.next_value_seed(ListText)?);
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(Value::Object(out))
        }
    }

    /// A list kept as its JSON text: from Discord it comes as the list, from
    /// a saved snapshot as the text already (one pass over it either way).
    struct ListText;

    impl<'de> DeserializeSeed<'de> for ListText {
        type Value = Value;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
            d.deserialize_any(self)
        }
    }

    impl<'de> Visitor<'de> for ListText {
        type Value = Value;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a list, or its JSON text")
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
            Ok(Value::Null)
        }

        fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Value, E> {
            Ok(Value::String(text.to_owned()))
        }

        fn visit_string<E: serde::de::Error>(self, text: String) -> Result<Value, E> {
            Ok(Value::String(text))
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
            let mut text = String::from("[");
            while let Some(item) = seq.next_element::<&'de RawValue>()? {
                if text.len() > 1 {
                    text.push(',');
                }
                text.push_str(item.get());
            }
            text.push(']');
            Ok(Value::String(text))
        }
    }

    struct ArrayOf(&'static Keep);

    impl<'de> DeserializeSeed<'de> for ArrayOf {
        type Value = Value;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
            d.deserialize_any(ArrayVisitor(self.0))
        }
    }

    struct ArrayVisitor(&'static Keep);

    impl<'de> Visitor<'de> for ArrayVisitor {
        type Value = Value;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an array of objects")
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
            Ok(Value::Null)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
            let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(v) = seq.next_element_seed(self.0)? {
                out.push(v);
            }
            Ok(Value::Array(out))
        }
    }
}

async fn session<F>(
    url: &str,
    st: &mut SessionState,
    cmds: &mut UnboundedReceiver<GatewayCommand>,
    emit: &F,
) -> SessionEnd
where
    F: Fn(GatewayEvent) + Send + Sync,
{
    let end = run_session(url, st, cmds, emit).await;
    // (A 4003 has counted itself already, and taken `up_since`.)
    if st.up_since.take().is_some_and(|t| t.elapsed() >= HEALTHY_SESSION) {
        st.unauthenticated = 0;
    }
    end
}

async fn run_session<F>(
    url: &str,
    st: &mut SessionState,
    cmds: &mut UnboundedReceiver<GatewayCommand>,
    emit: &F,
) -> SessionEnd
where
    F: Fn(GatewayEvent) + Send + Sync,
{
    // Opened like the web client's socket: over the browser's TLS handshake,
    // with the same user agent and origin as every REST request, and with
    // the headers in the browser's order, not a bare handshake that no
    // browser makes.
    let client = match wreq::Client::builder().emulation(crate::fingerprint::browser_emulation()).build() {
        Ok(c) => c,
        Err(e) => return SessionEnd::Reconnect(format!("couldn't connect: {e}")),
    };
    // Big accounts get a READY of tens of MB without compression.
    let mut request = client.websocket(url).max_message_size(256 << 20).max_frame_size(256 << 20);
    for (name, value) in crate::fingerprint::websocket_headers() {
        request = request.header(name, value);
    }
    let mut order = wreq::header::OrigHeaderMap::with_capacity(crate::fingerprint::WEBSOCKET_HEADER_ORDER.len());
    for name in crate::fingerprint::WEBSOCKET_HEADER_ORDER {
        order.insert(name);
    }
    let request = request.orig_headers(order);
    let ws = match request.send().await {
        Ok(answer) => match answer.into_websocket().await {
            Ok(ws) => ws,
            Err(e) => return SessionEnd::Reconnect(format!("couldn't connect: {e}")),
        },
        Err(e) => return SessionEnd::Reconnect(format!("couldn't connect: {e}")),
    };
    let (mut tx, mut rx) = ws.split();
    let mut zlib = flate2::Decompress::new(true);
    let mut zbuf: Vec<u8> = Vec::new();

    // What the app asked for while this connected (IDENTIFY carries the
    // presence as it is now).
    while let Ok(cmd) = cmds.try_recv() {
        match cmd {
            GatewayCommand::Send(v) => st.queue(v),
            GatewayCommand::Presence(p) => {
                st.presence.update(p, false, Instant::now());
            }
            GatewayCommand::Shutdown => return SessionEnd::Shutdown,
        }
    }

    // IDENTIFY (or RESUME) goes out as soon as the socket is open, as Discord
    // web's socket sends it: web doesn't wait for the gateway's HELLO first,
    // the way bot libraries do.
    // (Set when this connection identifies with capabilities: its READY is checked.)
    let mut compact = false;
    let (hello_reply, resuming) = match (&st.session_id, st.seq) {
        (Some(sid), Some(seq)) => (payload_text(6, &json!({ "token": st.token, "session_id": sid, "seq": seq })), true),
        _ => {
            let capabilities = capabilities(st.classic);
            compact = capabilities.is_some();
            (identify(&st.token, &st.presence.local, capabilities), false)
        }
    };
    if tx.send(WsMessage::text(hello_reply)).await.is_err() {
        return SessionEnd::Reconnect("failed to identify".into());
    }
    // (When a login is refused, the log shows how long after this Discord answered.)
    log::info!("gateway: sent {}", if resuming { "RESUME" } else { "IDENTIFY" });

    // Heartbeats start with HELLO (op 10), which says how often to send
    // them. Until it comes, the heartbeat's time is the time to give up.
    let mut interval: Option<u64> = None;
    let mut next_heartbeat = Instant::now() + Duration::from_secs(20);
    let mut acked = true;
    // Nothing but heartbeats goes out before READY / RESUMED: the app's
    // requests wait in `st.pending` until the session is up.
    let mut connected = false;
    st.up_since = None;

    loop {
        let held = st.presence.held.as_ref().map(|(at, _)| *at);
        tokio::select! {
            _ = tokio::time::sleep_until(held.unwrap_or_else(Instant::now)), if held.is_some() => {
                match st.presence.release(Instant::now()) {
                    Some(op3) if connected => {
                        if let Some(text) = st.presence_out(&op3) {
                            let _ = tx.send(WsMessage::text(text)).await;
                        }
                    }
                    _ => {}
                }
            }

            _ = tokio::time::sleep_until(next_heartbeat) => {
                let Some(interval) = interval else {
                    return SessionEnd::Reconnect("no hello from gateway".into());
                };
                if !acked {
                    return SessionEnd::Reconnect("heartbeat not acknowledged".into());
                }
                acked = false;
                if tx.send(WsMessage::text(payload_text(1, &json!(st.seq)))).await.is_err() {
                    return SessionEnd::Reconnect("failed to send heartbeat".into());
                }
                next_heartbeat = Instant::now() + Duration::from_millis(interval);
            }

            msg = rx.next() => match msg {
                Some(Ok(m @ (WsMessage::Text(_) | WsMessage::Binary(_)))) => {
                    let text = match message_text(m, &mut zlib, &mut zbuf) {
                        Ok(Some(t)) => t,
                        Ok(None) => continue,
                        Err(e) => return SessionEnd::Reconnect(e),
                    };
                    crate::shape::note(&text);
                    let p = match parse_payload(&text) {
                        Ok(p) => p,
                        // (Before READY, the payload that can't be read is READY.)
                        Err(e) if compact && !connected => {
                            log::warn!("gateway: couldn't read READY ({e})");
                            let _ = tx.send(WsMessage::Close(None)).await;
                            return classic_instead(st);
                        }
                        Err(e) => {
                            log::warn!("bad gateway payload: {e}");
                            continue;
                        }
                    };
                    let size = text.len();
                    drop(text);
                    match p.op {
                        0 => {
                            if let Some(s) = p.seq {
                                st.seq = Some(s);
                            }
                            let name = p.name.unwrap_or_default();
                            let mut data = p.data;
                            if name == "READY" {
                                // First, even for a READY that is thrown away: once
                                // Discord has sent a new token, the old one is retired,
                                // and the next IDENTIFY must use the new one.
                                if let Some(token) = take_auth_token(&mut data) {
                                    log::info!("gateway: Discord replaced the login token");
                                    st.token = token.clone();
                                    emit(GatewayEvent::TokenRefreshed(token));
                                }
                                if compact && !is_compact(&data) {
                                    let _ = tx.send(WsMessage::Close(None)).await;
                                    return classic_instead(st);
                                }
                                log::info!("gateway: READY is {} KB ({})", size / 1024, if compact { "compact" } else { "classic" });
                                st.session_id = data["session_id"].as_str().map(String::from);
                                st.resume_url = data["resume_gateway_url"].as_str().filter(|u| is_discord_gateway(u)).map(String::from);
                            }
                            if name == "READY" || name == "RESUMED" {
                                st.backoff = 1;
                                connected = true;
                                st.up_since = Some(Instant::now());
                                emit(GatewayEvent::Connected);
                                // (After READY the app says what your presence is now.)
                                if name == "RESUMED" {
                                    if let Some(text) = st.presence.resend(Instant::now()).and_then(|op3| st.presence_out(&op3)) {
                                        let _ = tx.send(WsMessage::text(text)).await;
                                    }
                                }
                                for v in std::mem::take(&mut st.pending) {
                                    if let Some(text) = st.outgoing(&v) {
                                        let _ = tx.send(WsMessage::text(text)).await;
                                    }
                                }
                            }
                            emit(GatewayEvent::Dispatch { name, data });
                        }
                        1 => {
                            let _ = tx.send(WsMessage::text(payload_text(1, &json!(st.seq)))).await;
                        }
                        // HELLO: the first heartbeat goes at a random point of
                        // the first interval, as the gateway asks.
                        10 if interval.is_none() => {
                            let every = p.data["heartbeat_interval"].as_u64().unwrap_or(41_250);
                            interval = Some(every);
                            next_heartbeat = Instant::now() + Duration::from_millis(jitter(every));
                        }
                        7 => return SessionEnd::Reconnect("server asked to reconnect".into()),
                        9 => {
                            if !p.data.as_bool().unwrap_or(false) {
                                st.session_id = None;
                                st.seq = None;
                            }
                            tokio::time::sleep(Duration::from_millis(1500 + jitter(3000))).await;
                            return SessionEnd::Reconnect("invalid session".into());
                        }
                        11 => acked = true,
                        _ => {}
                    }
                }
                Some(Ok(WsMessage::Close(frame))) => {
                    let reason = frame.as_ref().map(|f| f.reason.to_string()).unwrap_or_default();
                    let code = frame.map(|f| u16::from(f.code)).unwrap_or(1000);
                    // Discord's reason says which check failed (as for 4004).
                    log::info!("gateway: Discord closed the connection: {code} {reason}");
                    if code == 4002 {
                        // Discord couldn't take something RustCord sent: say what.
                        log::warn!("gateway: last payloads sent before the 4002:");
                        // (The payloads themselves stay out of the log file:
                        // they can hold a custom status or a search.)
                        for (op, len, preview) in &st.recent {
                            log::warn!("  op {op}, {len} bytes");
                            log::debug!("    {preview}");
                        }
                    }
                    st.recent.clear();
                    return match code {
                        4004 => SessionEnd::AuthFailed,
                        // Not authenticated: Discord ended the session, as a
                        // rule along with its login (a session that is up has
                        // sent nothing out of turn). There is nothing to
                        // resume, and identifying again at once with a login
                        // that may be dead is what a token checker does: the
                        // next IDENTIFY waits 5 s, then longer each time. A
                        // request Discord refuses meanwhile ends the login
                        // before then (`Http::login_refused`, #153).
                        4003 => {
                            st.session_id = None;
                            st.seq = None;
                            st.resume_url = None;
                            if st.up_since.take().is_some_and(|t| t.elapsed() >= HEALTHY_SESSION) {
                                st.unauthenticated = 0;
                            }
                            st.backoff = (5u64 << st.unauthenticated.min(4)).min(60);
                            st.unauthenticated = st.unauthenticated.saturating_add(1);
                            SessionEnd::Reconnect("session not authenticated (4003)".into())
                        }
                        4010..=4014 => SessionEnd::Fatal(format!("gateway closed with code {code}")),
                        4007 | 4009 => {
                            st.session_id = None;
                            st.seq = None;
                            SessionEnd::Reconnect(format!("session expired ({code})"))
                        }
                        _ => SessionEnd::Reconnect(format!("gateway closed ({code})")),
                    };
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return SessionEnd::Reconnect(e.to_string()),
                None => return SessionEnd::Reconnect("connection closed".into()),
            },

            cmd = cmds.recv() => match cmd {
                Some(GatewayCommand::Send(v)) => {
                    if connected {
                        if let Some(text) = st.outgoing(&v) {
                            let _ = tx.send(WsMessage::text(text)).await;
                        }
                    } else {
                        st.queue(v);
                    }
                }
                Some(GatewayCommand::Presence(p)) => {
                    if let Some(text) = st.presence.update(p, connected, Instant::now()).and_then(|op3| st.presence_out(&op3)) {
                        let _ = tx.send(WsMessage::text(text)).await;
                    }
                }
                Some(GatewayCommand::Shutdown) | None => {
                    let _ = tx.send(WsMessage::Close(None)).await;
                    return SessionEnd::Shutdown;
                }
            },
        }
    }
}

/// READY came in a form RustCord can't read with capabilities on: start a
/// new session that asks for the classic one.
fn classic_instead(st: &mut SessionState) -> SessionEnd {
    log::warn!("gateway: READY isn't in the form the capabilities ask for; starting over for the classic one");
    st.classic = true;
    st.session_id = None;
    st.seq = None;
    SessionEnd::Reconnect("READY in an unknown form".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn identify_value(token: &str, presence: &Value, capabilities: Option<u64>) -> Value {
        serde_json::from_str(&identify(token, presence, capabilities)).unwrap()
    }

    #[test]
    fn identify_asks_for_the_compact_ready_unless_told_not_to() {
        let presence = json!({ "status": "online" });
        let with = identify_value("t", &presence, capabilities(false));
        assert_eq!(with["d"]["capabilities"], crate::fingerprint::CAPABILITIES);
        assert_eq!(with["d"]["client_state"], json!({ "guild_versions": {} }));
        // After a READY that couldn't be read: the classic one, with neither.
        let without = identify_value("t", &presence, capabilities(true));
        assert!(without["d"].get("capabilities").is_none() && without["d"].get("client_state").is_none());
        assert_eq!(without["d"]["token"], "t");
    }

    #[test]
    fn identify_carries_the_apps_presence() {
        let fresh = json!({ "status": "unknown", "since": 0, "activities": [], "afk": false });
        assert_eq!(identify_value("t", &fresh, None)["d"]["presence"], fresh);
        // None known yet: no presence at all, as web's fast connect sends.
        assert!(identify_value("t", &Value::Null, None)["d"].get("presence").is_none());
    }

    /// Where each of `keys` is in `text`, which must be in that order.
    fn in_order(text: &str, keys: &[&str]) {
        let at: Vec<usize> = keys.iter().map(|k| text.find(&format!("\"{k}\":")).unwrap_or_else(|| panic!("{k} missing in {text}"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{text}");
    }

    #[test]
    fn payloads_are_written_as_web_writes_them() {
        // `{"op":…,"d":…}`, not the sorted `{"d":…,"op":…}`.
        assert_eq!(payload_text(1, &json!(42)), r#"{"op":1,"d":42}"#);
        assert_eq!(payload_text(1, &Value::Null), r#"{"op":1,"d":null}"#);
        let fresh = json!({ "afk": false, "activities": [], "since": 0, "status": "unknown" });
        let text = identify("t", &fresh, capabilities(false));
        assert!(text.starts_with(r#"{"op":2,"d":{"token":"t","capabilities":"#), "{text}");
        // Web's _doIdentify order, the properties' own, and its presence's.
        in_order(&text, &["token", "capabilities", "properties", "os", "client_event_source", "presence", "status", "since", "activities", "afk", "compress", "client_state"]);
        in_order(&payload_text(3, &fresh), &["op", "d", "status", "since", "activities", "afk"]);
        let voice = json!({ "channel_id": null, "guild_id": null, "self_deaf": false, "self_mute": true, "self_video": false });
        in_order(&payload_text(4, &voice), &["guild_id", "channel_id", "self_mute", "self_deaf", "self_video"]);
        in_order(&payload_text(6, &json!({ "seq": 3, "session_id": "s", "token": "t" })), &["token", "session_id", "seq"]);
        // Fields web doesn't list come after, and nothing is lost.
        let extra: Value = serde_json::from_str(&payload_text(3, &json!({ "status": "idle", "broadcast": null }))).unwrap();
        assert_eq!(extra, json!({ "op": 3, "d": { "status": "idle", "broadcast": null } }));
    }

    /// A gateway on this PC: it waits for the client's first payload before
    /// it says HELLO (web's socket identifies without waiting for it), then
    /// sends READY and closes with `close`. What the client sent comes back.
    async fn local_gateway(close: u16) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame};
        use tokio_tungstenite::tungstenite::Message;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut sent = Vec::new();
            let first = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("the client waited for HELLO");
            sent.push(first.unwrap().unwrap().into_text().unwrap().to_string());
            ws.send(Message::text(r#"{"op":10,"d":{"heartbeat_interval":41250}}"#)).await.unwrap();
            let ready = r#"{"op":0,"t":"READY","s":1,"d":{"users":[],"guilds":[],"merged_members":[],"session_id":"s1","resume_gateway_url":"wss://gateway.discord.gg"}}"#;
            ws.send(Message::text(ready)).await.unwrap();
            let frame = CloseFrame { code: CloseCode::from(close), reason: "Not authenticated.".into() };
            ws.send(Message::Close(Some(frame))).await.unwrap();
            while let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_secs(2), ws.next()).await {
                if let Message::Text(t) = m {
                    sent.push(t.to_string());
                }
            }
            sent
        });
        (url, server)
    }

    #[tokio::test]
    async fn identifies_on_open_and_a_4003_is_not_resumed() {
        let (url, server) = local_gateway(4003).await;
        let mut st = SessionState { token: "tok".into(), backoff: 1, ..Default::default() };
        st.presence.local = presence("unknown");
        let (_keep, mut cmds) = tokio::sync::mpsc::unbounded_channel();
        let events = std::sync::Mutex::new(Vec::new());
        let emit = |e: GatewayEvent| events.lock().unwrap().push(format!("{e:?}"));
        let end = session(&url, &mut st, &mut cmds, &emit).await;
        let sent = server.await.unwrap();
        // IDENTIFY before any HELLO, written as web writes it.
        assert!(sent[0].starts_with(r#"{"op":2,"d":{"token":"tok","#), "{}", sent[0]);
        assert!(events.lock().unwrap().iter().any(|e| e == "Connected"));
        // The session can't be resumed, and the next IDENTIFY waits.
        assert!(matches!(end, SessionEnd::Reconnect(ref why) if why.contains("4003")));
        assert_eq!((&st.session_id, st.seq, &st.resume_url), (&None, None, &None));
        assert_eq!((st.backoff, st.unauthenticated), (5, 1));
        // Again, moments after READY: longer (one that stays up a minute
        // starts over).
        let (url, server) = local_gateway(4003).await;
        let _ = session(&url, &mut st, &mut cmds, &emit).await;
        server.await.unwrap();
        assert_eq!(st.backoff, 10);
    }

    #[tokio::test]
    async fn other_closes_keep_the_session_to_resume() {
        let (url, server) = local_gateway(4000).await;
        let mut st = SessionState { token: "tok".into(), backoff: 1, ..Default::default() };
        let (_keep, mut cmds) = tokio::sync::mpsc::unbounded_channel();
        let end = session(&url, &mut st, &mut cmds, &|_| {}).await;
        server.await.unwrap();
        assert!(matches!(end, SessionEnd::Reconnect(_)));
        assert_eq!((st.session_id.as_deref(), st.seq, st.backoff), (Some("s1"), Some(1), 1));
    }

    fn presence(status: &str) -> Value {
        json!({ "status": status, "since": 0, "activities": [], "afk": false })
    }

    #[test]
    fn presence_goes_out_only_when_it_changed_and_a_session_is_up() {
        let mut p = PresenceSender::default();
        let t = Instant::now();
        // Before READY: kept for IDENTIFY, not sent.
        assert!(p.update(presence("unknown"), false, t).is_none());
        assert_eq!(p.local, presence("unknown"));
        // Plainly online after READY is what web's store starts from: nothing to send.
        assert!(p.update(presence("online"), true, t).is_none());
        assert_eq!(p.update(presence("dnd"), true, t).unwrap(), json!({ "op": 3, "d": presence("dnd") }));
        assert!(p.update(presence("dnd"), true, t).is_none());
        // Changed while disconnected: sent with the next change after that.
        assert!(p.update(presence("idle"), false, t).is_none());
        assert_eq!(p.update(presence("idle"), true, t).unwrap()["d"]["status"], "idle");
        // RESUMED: the last one again.
        assert_eq!(p.resend(t).unwrap()["d"]["status"], "idle");
    }

    #[test]
    fn at_most_five_presences_in_twenty_seconds_and_the_newest_waits() {
        let mut p = PresenceSender::default();
        let t = Instant::now();
        for (i, s) in ["dnd", "idle", "dnd", "idle", "dnd"].into_iter().enumerate() {
            assert!(p.update(presence(s), true, t + Duration::from_secs(i as u64)).is_some());
        }
        // Over the limit: held back until the first send stops counting…
        assert!(p.update(presence("idle"), true, t + Duration::from_secs(5)).is_none());
        // …and a newer one replaces it.
        assert!(p.update(presence("invisible"), true, t + Duration::from_secs(6)).is_none());
        let (at, held) = p.held.clone().unwrap();
        assert_eq!((at, held["status"].as_str()), (t + PRESENCE_WINDOW, Some("invisible")));
        assert_eq!(p.release(at).unwrap()["d"]["status"], "invisible");
        assert!(p.held.is_none());
    }

    #[test]
    fn a_compact_ready_lists_everyone_once_and_our_members_per_server() {
        assert!(is_compact(&json!({ "users": [], "guilds": [{}, {}], "merged_members": [[], []] })));
        // An account in no server.
        assert!(is_compact(&json!({ "users": [], "guilds": [], "merged_members": [] })));
        assert!(is_compact(&json!({ "users": [], "guilds": [] })));
        // The classic READY, or one whose lists don't line up.
        assert!(!is_compact(&json!({ "guilds": [{ "members": [] }], "presences": [] })));
        assert!(!is_compact(&json!({ "users": [], "guilds": [{}, {}], "merged_members": [[]] })));
        assert!(!is_compact(&json!({ "users": [] })));
    }

    #[test]
    fn a_new_token_is_taken_out_of_ready() {
        let mut ready = json!({ "session_id": "s", "auth_token": "new" });
        assert_eq!(take_auth_token(&mut ready).as_deref(), Some("new"));
        assert_eq!(ready, json!({ "session_id": "s" }));
        assert_eq!(take_auth_token(&mut ready), None);
        // Null (no new token) is dropped too, and isn't a token.
        let mut ready = json!({ "auth_token": null });
        assert_eq!(take_auth_token(&mut ready), None);
        assert_eq!(ready, json!({}));
    }

    #[test]
    fn zlib_stream_messages_share_one_context() {
        // Like Discord: one deflate stream, each message ending in a sync flush.
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(br#"{"op":10,"d":{"heartbeat_interval":41250}}"#).unwrap();
        enc.flush().unwrap();
        let first = enc.get_ref().clone();
        enc.write_all(br#"{"op":0,"t":"READY","d":{}}"#).unwrap();
        enc.flush().unwrap();
        let second = enc.get_ref()[first.len()..].to_vec();

        let mut z = flate2::Decompress::new(true);
        let mut buf = Vec::new();
        let a = message_text(WsMessage::Binary(first.into()), &mut z, &mut buf).unwrap().unwrap();
        assert!(a.contains("heartbeat_interval"));
        // The second message split over two frames.
        let (p1, p2) = second.split_at(second.len() / 2);
        assert_eq!(message_text(WsMessage::Binary(p1.to_vec().into()), &mut z, &mut buf).unwrap(), None);
        let b = message_text(WsMessage::Binary(p2.to_vec().into()), &mut z, &mut buf).unwrap().unwrap();
        assert!(b.contains("READY"));
    }

    #[test]
    fn resume_only_goes_to_discords_gateways() {
        assert!(is_discord_gateway("wss://gateway-us-east1-b.discord.gg"));
        assert!(is_discord_gateway("wss://gateway.discord.gg/?encoding=json&v=9"));
        assert!(!is_discord_gateway("ws://gateway.discord.gg"));
        assert!(!is_discord_gateway("wss://discord.gg.evil.example"));
        assert!(!is_discord_gateway("wss://evil.example/discord.gg"));
        assert!(!is_discord_gateway("wss://notdiscord.gg"));
    }

    #[test]
    fn ready_keeps_only_what_is_read() {
        let text = r#"{"t":"READY","s":1,"op":0,"d":{
            "user":{"id":"1","username":"me"},
            "experiments":[[1,2,3],[4,5,6]],
            "apex_experiments":{"assignments":{"1":{"1":{"assignments":[[1066661833,1,2,3,1,null]]}}}},
            "guilds":[{"id":"10","name":"g","data_mode":"full","roles":[{"id":"10"}],"joined_at":"x","presences":[],"guild_scheduled_events":[{"id":"9","name":"Movie night","privacy_level":2}]}],
            "read_state":{"entries":[{"id":"5","mention_count":2}]},
            "notification_settings":{"flags":0},
            "session_id":"abc"
        }}"#;
        let p = parse_payload(text).unwrap();
        assert_eq!(p.op, 0);
        assert_eq!(p.seq, Some(1));
        assert_eq!(p.name.as_deref(), Some("READY"));
        assert_eq!(p.data["user"]["username"], "me");
        assert!(p.data.get("experiments").is_none());
        assert_eq!(p.data["apex_experiments"]["assignments"]["1"]["1"]["assignments"][0][0], 1066661833);
        assert!(p.data.get("notification_settings").is_none());
        assert_eq!(p.data["session_id"], "abc");
        assert_eq!(p.data["read_state"]["entries"][0]["mention_count"], 2);
        let g = &p.data["guilds"][0];
        assert_eq!(g["name"], "g");
        // The roles as their text, read as they are into the server's records.
        assert_eq!(g["roles"], r#"[{"id":"10"}]"#);
        let guild = crate::model::Guild::deserialize(g).unwrap();
        assert_eq!(guild.roles.len(), 1);
        assert_eq!(guild.roles[0].id.0, 10);
        assert!(g.get("data_mode").is_none());
        // Scheduled events stay, with only what is read of them.
        assert_eq!(g["guild_scheduled_events"][0]["name"], "Movie night");
        assert!(g["guild_scheduled_events"][0].get("privacy_level").is_none());
    }

    #[test]
    fn server_lists_read_the_same_from_text_or_lists() {
        use crate::model::Guild;
        let lists = json!({
            "id": "1", "name": "g",
            "channels": [{"id": "2", "name": "general", "type": 0, "permission_overwrites": [{"id": "3", "type": 0, "allow": "1024", "deny": "0"}]}],
            "roles": [{"id": "1", "name": "@everyone", "permissions": "104324673"}],
            "emojis": [{"id": "4", "name": "wave", "animated": true}],
            "stickers": null,
        });
        let mut text = lists.clone();
        for key in ["channels", "roles", "emojis"] {
            text[key] = Value::String(lists[key].to_string());
        }
        let (a, b) = (Guild::deserialize(&lists).unwrap(), Guild::deserialize(&text).unwrap());
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert_eq!((a.channels.len(), a.roles.len(), a.emojis.len(), a.stickers.len()), (1, 1, 1, 0));
        // A saved copy goes through text and back the same way.
        let again: Value = serde_json::from_str(&text.to_string()).unwrap();
        assert_eq!(format!("{:?}", Guild::deserialize(&again).unwrap()), format!("{a:?}"));
    }

    #[test]
    fn snapshots_of_either_shape_read_the_same() {
        use crate::model::Guild;
        // Saved before 0.4.44: the lists themselves; since: their text.
        let old = r#"{"user":{"id":"1"},"guilds":[{"id":"10","name":"g","channels":[{"id":"2","name":"general","type":0}],"roles":[{"id":"10"}],"stickers":null}]}"#;
        let a = parse_ready(old).unwrap();
        let b = parse_ready(&a.to_string()).unwrap();
        assert_eq!(a, b);
        assert_eq!(b["guilds"][0]["channels"], r#"[{"id":"2","name":"general","type":0}]"#);
        let guild = Guild::deserialize(&b["guilds"][0]).unwrap();
        assert_eq!((guild.channels.len(), guild.roles.len(), guild.stickers.len()), (1, 1, 0));
    }

    #[test]
    fn other_payloads_parse_whole() {
        let p = parse_payload(r#"{"op":11,"s":null,"t":null,"d":null}"#).unwrap();
        assert_eq!(p.op, 11);
        assert!(p.data.is_null());
        let p = parse_payload(r#"{"t":"MESSAGE_CREATE","s":7,"op":0,"d":{"id":"1","content":"hi","anything":[1]}}"#).unwrap();
        assert_eq!(p.data["anything"][0], 1);
        assert_eq!(p.seq, Some(7));
    }
}
