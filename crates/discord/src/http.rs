//! Discord REST client with 429 handling.
//!
//! Discord's API is reached over a connection shaped like the browser RustCord
//! names (see `fingerprint::browser_emulation`); everything else goes through
//! an ordinary client.

use crate::model::{Gif, GuildProfile, Id, Message, OutgoingMessage, ReactionEmoji, Upload, UploadData, User, UserProfile};
use crate::{guard, ratelimit, reqlog};
use anyhow::{anyhow, Result};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// The API version Discord's web client speaks (`GLOBAL_ENV.API_VERSION`).
/// v10 also refuses some of its calls (ringing: "Missing Permissions").
pub const API_BASE: &str = "https://discord.com/api/v9";
/// Discord's answer when a file is over what this account may upload here.
const FILE_TOO_LARGE: u64 = 40005;

/// Discord's answer to accepting a friend request from a stranger (no mutual
/// friends or small mutual servers): it wants that confirmed first
/// (RELATIONSHIP_INVALID_NO_CONFIRMATION).
pub const STRANGER_REQUEST_NEEDS_CONFIRMATION: u64 = 80013;

/// A request Discord refused. Shown as "Discord returned 400: why"; `code`
/// is Discord's JSON error code, for callers that act on a particular one.
#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub code: Option<u64>,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Discord returned {}: {}", self.status, self.message)
    }
}

impl std::error::Error for ApiError {}

impl ApiError {
    /// Discord's error code behind `e`, if Discord refused the request.
    pub fn code_of(e: &anyhow::Error) -> Option<u64> {
        e.downcast_ref::<ApiError>().and_then(|a| a.code)
    }
}

#[derive(Clone)]
pub struct Http {
    /// Talks to discord.com with the web client's headers, over the
    /// browser's TLS handshake and HTTP/2 settings.
    client: wreq::Client,
    /// Plain client for everything else (CDN downloads, themes): no Discord headers.
    plain: reqwest::Client,
    /// The login token, shared by every copy of this client: when Discord
    /// replaces it (READY's `auth_token`), the copies that tasks already hold
    /// send the new one too, never the one Discord has just retired.
    token: std::sync::Arc<std::sync::RwLock<Option<String>>>,
    /// Whether Discord still takes the login (see [`Http::login_refused`]).
    login: std::sync::Arc<LoginState>,
    /// Discord's token for your Spotify connection, kept a while (see `spotify`).
    pub(crate) spotify: std::sync::Arc<crate::spotify::TokenCache>,
}

/// What a client knows about its login, shared by its copies.
#[derive(Default)]
struct LoginState {
    /// The gateway session is up (READY or RESUMED, and not dropped since):
    /// any new login token Discord had for it has been taken by then.
    live: std::sync::atomic::AtomicBool,
    /// Discord refused the login: nothing more is sent with it.
    refused: std::sync::atomic::AtomicBool,
    /// Told once, when that happens.
    on_refused: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// Discord's answer to a login it no longer takes: 401 with error code 0
/// (`{"message": "401: Unauthorized", "code": 0}`). Other 401s ask for
/// something first (a 2FA code: 60003) and leave the login as it is.
fn is_dead_login(status: StatusCode, code: Option<u64>) -> bool {
    status == StatusCode::UNAUTHORIZED && code == Some(0)
}

/// Percent-encode a query-string value.
/// A message search, as Discord web's search box sends it: the words, then
/// what its filters (`from:`, `has:`, `before:`, ...) turned into.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub content: String,
    /// `from:`
    pub author_id: Vec<Id>,
    /// `mentions:`
    pub mentions: Vec<Id>,
    /// `has:`, by the API's names (`forward` is `snapshot`).
    pub has: Vec<String>,
    /// `in:`
    pub channel_id: Vec<Id>,
    /// `before:` / `during:` / `after:`, as message IDs at local midnights.
    pub max_id: Option<Id>,
    pub min_id: Option<Id>,
    /// `pinned:`
    pub pinned: Option<bool>,
    /// `authorType:` (user, bot, webhook)
    pub author_type: Vec<String>,
    /// File types (Mod View's Media: Discord's list of picture, video and
    /// sound extensions).
    pub attachment_extension: Vec<String>,
    /// The results' order (Discord's Sort menu).
    pub sort: SearchSort,
    /// How many results come before this page (pages of [`SEARCH_PAGE`]).
    pub offset: u32,
}

/// Results a search page holds, as on Discord web.
pub const SEARCH_PAGE: u32 = 25;

/// Discord's search orders: Newest (its default), Oldest, Most Relevant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchSort {
    #[default]
    Newest,
    Oldest,
    Relevant,
}

impl SearchSort {
    /// `sort_by` and `sort_order`, as Discord web sends them.
    pub const fn api(self) -> (&'static str, &'static str) {
        match self {
            SearchSort::Newest => ("timestamp", "desc"),
            SearchSort::Oldest => ("timestamp", "asc"),
            SearchSort::Relevant => ("relevance", "desc"),
        }
    }
}

impl SearchQuery {
    /// The URL query, in the order Discord web writes it (read from its
    /// requests, 2026-12-04), ending in the order and the page.
    pub fn to_query_string(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        if !self.content.is_empty() {
            out.push(format!("content={}", url_encode(&self.content)));
        }
        out.extend(self.author_id.iter().map(|id| format!("author_id={id}")));
        out.extend(self.mentions.iter().map(|id| format!("mentions={id}")));
        out.extend(self.has.iter().map(|h| format!("has={}", url_encode(h))));
        out.extend(self.attachment_extension.iter().map(|e| format!("attachment_extension={}", url_encode(e))));
        out.extend(self.channel_id.iter().map(|id| format!("channel_id={id}")));
        out.extend(self.max_id.map(|id| format!("max_id={id}")));
        out.extend(self.min_id.map(|id| format!("min_id={id}")));
        out.extend(self.pinned.map(|p| format!("pinned={p}")));
        out.extend(self.author_type.iter().map(|t| format!("author_type={}", url_encode(t))));
        let (by, order) = self.sort.api();
        out.push(format!("sort_by={by}&sort_order={order}&offset={}", self.offset));
        out.join("&")
    }

    /// The body of a search across all your DMs, as Discord web sends it to
    /// `/users/@me/messages/search/tabs`: its "messages" tab, a page of 25
    /// results in the chosen order, with an exact total. `in:` goes in
    /// `channel_ids`.
    pub fn to_dm_tabs_body(&self) -> Value {
        let ids = |v: &[Id]| Value::from(v.iter().map(|i| i.to_string()).collect::<Vec<_>>());
        let mut tab = serde_json::Map::new();
        let (by, order) = self.sort.api();
        tab.insert("sort_by".into(), json!(by));
        tab.insert("sort_order".into(), json!(order));
        if !self.content.is_empty() {
            tab.insert("content".into(), json!(self.content));
        }
        if !self.author_id.is_empty() {
            tab.insert("author_id".into(), ids(&self.author_id));
        }
        if !self.mentions.is_empty() {
            tab.insert("mentions".into(), ids(&self.mentions));
        }
        if !self.has.is_empty() {
            tab.insert("has".into(), json!(self.has));
        }
        if let Some(id) = self.max_id {
            tab.insert("max_id".into(), json!(id.to_string()));
        }
        if let Some(id) = self.min_id {
            tab.insert("min_id".into(), json!(id.to_string()));
        }
        if let Some(p) = self.pinned {
            tab.insert("pinned".into(), json!(p));
        }
        if !self.author_type.is_empty() {
            tab.insert("author_type".into(), json!(self.author_type));
        }
        tab.insert("offset".into(), json!(self.offset));
        tab.insert("limit".into(), json!(SEARCH_PAGE));
        let mut body = serde_json::Map::new();
        if !self.channel_id.is_empty() {
            body.insert("channel_ids".into(), ids(&self.channel_id));
        }
        body.insert("tabs".into(), json!({ "messages": tab }));
        body.insert("track_exact_total_hits".into(), json!(true));
        Value::Object(body)
    }
}

/// A search response's total and hits: each result is a group of messages
/// (the hit and, from older APIs, its neighbours) or the hit alone.
fn search_hits(v: &Value) -> (u64, Vec<Message>) {
    let total = v["total_results"].as_u64().unwrap_or(0);
    let hits = v["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|group| match group.as_array() {
            Some(arr) => arr.iter().find(|m| m["hit"].as_bool() == Some(true)).or_else(|| arr.first()),
            None => Some(group),
        })
        .filter_map(|m| serde_json::from_value::<Message>(m.clone()).ok())
        .collect();
    (total, hits)
}

/// JavaScript's `encodeURIComponent`, which Discord web's query values go
/// through: `!*'()` stay as they are. (In a query, the URL parser then turns
/// `'` into `%27`, in a browser and in reqwest alike.)
pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'!' | b'*' | b'\'' | b'(' | b')' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The clip format RustCord asks the GIF picker for. Discord web asks for
/// `webm` (its Linux app for `tinywebp`); RustCord decodes MP4 with Windows'
/// own decoder and has no WebM (VP9) decoder.
const GIF_FORMAT: &str = "mp4";

/// The GIF picker's first page, the way Discord web asks for it when the
/// picker opens: its categories, and in `gifs[0]` the clip on the "Trending
/// GIFs" tile.
pub fn gif_categories_path() -> String {
    gif_path(GifList::FirstPage, &gif_locale())
}

/// The lists the GIF picker asks Discord for.
enum GifList<'a> {
    /// Categories and the "Trending GIFs" tile's clip.
    FirstPage,
    /// The "Trending GIFs" page.
    Trending,
    /// A search, or a category (its name is the query).
    Search(&'a str),
}

/// A GIF list's request, path and parameter order as Discord web's (read
/// 2026-12-06). No `provider`: Discord picks it (Klipy now).
fn gif_path(list: GifList, locale: &str) -> String {
    let locale = url_encode(locale);
    match list {
        GifList::FirstPage => format!("/gifs/trending?locale={locale}&media_format={GIF_FORMAT}"),
        GifList::Trending => format!("/gifs/trending-gifs?media_format={GIF_FORMAT}&locale={locale}"),
        GifList::Search(q) => format!("/gifs/search?q={}&media_format={GIF_FORMAT}&locale={locale}", url_encode(q)),
    }
}

/// The language GIF results come in: the account's, as in Discord web.
fn gif_locale() -> String {
    account_locale().unwrap_or_else(|| crate::fingerprint::discord_locale().into())
}

/// A path as it may be logged: without its query string (search text, IDs).
fn log_path(path: &str) -> &str {
    path.split('?').next().unwrap_or(path)
}

/// A path as the log names it: no query string, IDs as ":id", and anything
/// that isn't a route's own word (lower case, as Discord names its routes,
/// or a small number such as a settings type) as "…": invite and gift
/// codes, tickets, keys. What follows a word that a code follows is "…"
/// even when it looks like a word (a vanity invite).
fn path_shape(path: &str) -> String {
    const BEFORE_A_CODE: [&str; 5] = ["invites", "invite", "gift-codes", "gifts", "templates"];
    fn part(p: &str) -> &str {
        let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        let word = p.len() <= 32 && p.bytes().enumerate().all(|(i, b)| b.is_ascii_lowercase() || (i > 0 && (b.is_ascii_digit() || b == b'-' || b == b'_')) || (i == 0 && b == b'@'));
        if digits && p.len() > 6 {
            ":id"
        } else if digits || word {
            p
        } else {
            "…"
        }
    }
    let mut code_next = false;
    let mut out = Vec::new();
    for p in log_path(path).split('/') {
        out.push(if code_next && !p.is_empty() { "…" } else { part(p) });
        code_next = BEFORE_A_CODE.contains(&p);
    }
    out.join("/")
}

/// Log the first few 401s of a run: which request Discord refused the login
/// on, and when (a login Discord ends shows here first). The line is written
/// when the answer comes, so it says how long before that the request went
/// out: whether it left before or after the gateway was closed. IDs are left out.
fn note_unauthorized(method: &Method, path: &str, message: &str, sent: Instant) {
    static LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 5 {
        log::warn!("http: Discord refused the login on {method} {}: {message} (sent {} ms earlier)", path_shape(path), sent.elapsed().as_millis());
    }
}

/// Endpoint path for closing a DM or leaving a group DM.
pub fn leave_group_path(channel: Id, silent: bool) -> String {
    format!("/channels/{channel}?silent={silent}")
}

/// A file on disk as a request body, read a piece at a time while it is sent.
fn file_body(path: std::path::PathBuf) -> reqwest::Body {
    use tokio::io::AsyncReadExt;
    let pieces = futures_util::stream::try_unfold(None::<tokio::fs::File>, move |file| {
        let path = path.clone();
        async move {
            let mut file = match file {
                Some(f) => f,
                None => tokio::fs::File::open(&path).await?,
            };
            let mut buf = vec![0u8; 256 * 1024];
            let n = file.read(&mut buf).await?;
            if n == 0 {
                return Ok::<_, std::io::Error>(None);
            }
            buf.truncate(n);
            Ok(Some((bytes::Bytes::from(buf), Some(file))))
        }
    });
    reqwest::Body::wrap_stream(pieces)
}

/// A failed request as text: "error sending request: operation timed out"
/// instead of just the first line, and without the address it went to (which
/// can carry a query string or a signed upload link).
fn net_error(e: reqwest::Error) -> String {
    error_chain(&e.without_url())
}

/// [`net_error`] for a request to Discord's API.
fn api_error(e: wreq::Error) -> String {
    error_chain(&e.without_uri())
}

fn error_chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        out.push_str(": ");
        out.push_str(&s.to_string());
        source = s.source();
    }
    out
}

/// The field messages in an error's `errors` tree
/// (`{"name": {"_errors": [{"message": "…"}]}}` → "name: …").
fn form_errors(v: &Value, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(map) = v.as_object() else { return out };
    for e in map.get("_errors").and_then(Value::as_array).into_iter().flatten() {
        if let Some(m) = e.get("message").and_then(Value::as_str) {
            out.push(if path.is_empty() { m.to_string() } else { format!("{path}: {m}") });
        }
    }
    for (k, child) in map.iter().filter(|(k, _)| k.as_str() != "_errors") {
        let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
        out.extend(form_errors(child, &p));
    }
    out
}

/// Your account's language ("en-GB"): Discord's web client sends it as
/// `X-Discord-Locale` on every request, and the API answers in it (badge
/// labels like "Subscriber since 03/09/2025" are formatted server-side).
static ACCOUNT_LOCALE: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Use the account's language for API requests (from READY's user object or
/// a changed Language setting). Ignores anything that isn't a locale tag.
pub fn set_account_locale(locale: &str) {
    let ok = (2..=10).contains(&locale.len()) && locale.chars().all(|c| c.is_ascii_alphabetic() || c == '-');
    if ok {
        if let Ok(mut l) = ACCOUNT_LOCALE.write() {
            *l = Some(locale.to_string());
        }
    }
}

/// `X-Context-Properties`: Discord's client sends `{"location": …}` (as
/// base64 JSON) with every friend request it accepts, sends, declines or
/// removes, naming the part of the app the click came from. Relationship
/// writes without it look like a script to Discord's anti-spam.
pub fn context_header(location: &str) -> (&'static str, String) {
    use base64::Engine;
    let json = json!({ "location": location }).to_string();
    ("X-Context-Properties", base64::engine::general_purpose::STANDARD.encode(json))
}

/// A captcha the person solved goes back the way Discord's client sends it:
/// as headers on the same request, sent again.
fn captcha_headers(captcha: Option<&crate::model::CaptchaAnswer>) -> Vec<(&'static str, String)> {
    let Some(c) = captcha else { return Vec::new() };
    let mut h = vec![("X-Captcha-Key", c.key.clone())];
    if let Some(token) = &c.rqtoken {
        h.push(("X-Captcha-Rqtoken", token.clone()));
    }
    if let Some(session) = &c.session_id {
        h.push(("X-Captcha-Session-Id", session.clone()));
    }
    h
}

/// The code in an invite as typed: "hTKzmak", "discord.gg/hTKzmak",
/// "https://discord.com/invite/hTKzmak?event=1". `None` unless it is only
/// the characters a code is made of (it goes into the request's path).
pub fn invite_code(input: &str) -> Option<String> {
    let s = input.trim();
    let s = s.split(['?', '#']).next().unwrap_or(s).trim_end_matches('/');
    let code = s.rsplit('/').next().unwrap_or(s);
    let ok = !code.is_empty() && code.len() <= 64 && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then(|| code.to_string())
}

/// What a lookup for a message's invite card came to.
#[derive(Debug)]
pub enum InviteLookup {
    /// Discord's answer, whatever its status (429 included).
    Answered { status: u16, body: Value },
    /// Not sent: its route (or the whole API) is held after a 429, for this
    /// long. Discord web's resolver doesn't send one then either
    /// (`failImmediatelyWhenRateLimited`).
    Held(Duration),
}

/// `{"a":1,"b":2}` with the keys in this order, as JavaScript's
/// `JSON.stringify` writes an object (a field it would leave out, being
/// `undefined`, is left out of `fields`).
pub fn ordered_json(fields: &[(&str, Value)]) -> String {
    let mut out = String::from("{");
    for (k, v) in fields {
        if out.len() > 1 {
            out.push(',');
        }
        out.push_str(&Value::from(*k).to_string());
        out.push(':');
        out.push_str(&v.to_string());
    }
    out.push('}');
    out
}

/// The lookup Discord web sends for an invite in a message (its
/// `resolveInvite`): the code, then the event, channel and message the link
/// named. `None` unless `code` is only the characters a code is made of.
pub fn invite_lookup_path(code: &str, event: Option<Id>, channel: Option<Id>, message: Option<Id>) -> Option<String> {
    let ok = !code.is_empty() && code.len() <= 64 && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !ok {
        return None;
    }
    let mut path = format!("/invites/{code}?with_counts=true&with_expiration=true");
    for (name, id) in [("guild_scheduled_event_id", event), ("target_channel_id", channel), ("target_message_id", message)] {
        if let Some(id) = id {
            path.push_str(&format!("&{name}={id}"));
        }
    }
    path.push_str("&with_permissions=true");
    Some(path)
}

/// A snowflake sent as a JSON string.
fn id_field(v: &Value) -> Option<Id> {
    v.as_str()?.parse().ok().map(Id)
}

/// How many times Discord has answered "slow down" (429) since start. The
/// friend-request queue watches it to back off further.
static RATE_LIMITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn rate_limit_count() -> u64 {
    RATE_LIMITED.load(std::sync::atomic::Ordering::Relaxed)
}

/// A 429: count it, and hold its route (or, for Discord's global limit, every
/// request) for as long as Discord asks; the caller then tries again. Says
/// what Discord asked for.
async fn rate_limited(route: &str, resp: wreq::Response) -> String {
    let header = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|s| s.trim().parse::<f64>().ok());
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    // A 429 without Discord's JSON comes from the network in front of it
    // (Cloudflare), which limits by address: everything waits, and without a
    // `Retry-After` for a good while, since pressing on is what gets banned.
    let from_discord = v.get("retry_after").is_some();
    let secs = v.get("retry_after").and_then(Value::as_f64).or(header).unwrap_or(if from_discord { 1.0 } else { 30.0 });
    let global = v.get("global").and_then(Value::as_bool).unwrap_or(!from_discord);
    RATE_LIMITED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    guard::rate_limited();
    log::warn!("rate limited{} on {route}, retrying in {secs}s", if global { " (global)" } else { "" });
    ratelimit::limited(route, secs, global);
    format!("rate limited{}: retry in {secs:.1} s", if global { " (everything)" } else { "" })
}

/// Send `req` and read its answer, noting both in the Request Log. A 429
/// holds the route and gives `None`: send it again.
async fn answer(req: wreq::RequestBuilder, route: &str, trace: &mut Option<Sent>) -> Result<Option<(StatusCode, String)>> {
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let e = api_error(e);
            Sent::done(trace, None, 0, Some(e.clone()));
            return Err(anyhow!("couldn't reach Discord ({e})"));
        }
    };
    let status = resp.status();
    ratelimit::update(route, resp.headers());
    if status == StatusCode::TOO_MANY_REQUESTS {
        let wait = rate_limited(route, resp).await;
        Sent::done(trace, Some(429), 0, Some(wait));
        return Ok(None);
    }
    match resp.text().await {
        Ok(text) => {
            Sent::done(trace, Some(status.as_u16()), text.len(), None);
            Ok(Some((status, text)))
        }
        Err(e) => {
            let e = api_error(e);
            Sent::done(trace, Some(status.as_u16()), 0, Some(e.clone()));
            Err(anyhow!("couldn't read Discord's answer ({e})"))
        }
    }
}

/// An API request on its way, for the Request Log (`None` while it's off).
struct Sent {
    entry: reqlog::Entry,
}

impl Sent {
    fn start(method: &Method, path: &str, held: Duration) -> Option<Self> {
        if !reqlog::enabled() {
            return None;
        }
        let target = path.to_string();
        Some(Self {
            entry: reqlog::Entry {
                seq: 0,
                kind: reqlog::Kind::Api,
                at: std::time::SystemTime::now(),
                sent: Instant::now(),
                method: method.to_string(),
                target,
                status: None,
                took: Duration::ZERO,
                held,
                bytes: 0,
                note: None,
            },
        })
    }

    /// The answer came (or didn't): record it, once.
    fn done(trace: &mut Option<Self>, status: Option<u16>, bytes: usize, note: Option<String>) {
        let Some(Sent { mut entry }) = trace.take() else { return };
        entry.status = status;
        entry.took = entry.sent.elapsed();
        entry.bytes = bytes as u64;
        entry.note = note;
        reqlog::record(entry);
    }
}

/// The account's language as last set ("en-GB"), for dates and spellings.
pub fn account_locale() -> Option<String> {
    ACCOUNT_LOCALE.read().ok().and_then(|l| l.clone())
}

/// Redirects for clients that fetch addresses from elsewhere (images, theme
/// files, uploads): those are checked to be https before the request, so a
/// redirect may not lead to plain http either. Otherwise reqwest's usual limit
/// of 10.
pub fn https_only_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.url().scheme() != "https" {
            attempt.error("redirected to an address that isn't https")
        } else if attempt.previous().len() > 10 {
            attempt.error("too many redirects")
        } else {
            attempt.follow()
        }
    })
}

fn discord_headers() -> reqwest::header::HeaderMap {
    use reqwest::header::{HeaderMap, HeaderValue};
    let mut h = HeaderMap::new();
    let mut put = |name: &'static str, value: String| {
        if let Ok(v) = HeaderValue::from_str(&value) {
            h.insert(name, v);
        }
    };
    put("x-super-properties", crate::fingerprint::super_properties());
    // The account's language once it is known; until then the one web picks
    // for the browser's.
    put("x-discord-locale", account_locale().unwrap_or_else(|| crate::fingerprint::discord_locale().into()));
    if let Some(zone) = crate::fingerprint::timezone() {
        put("x-discord-timezone", zone);
    }
    put("x-debug-options", crate::fingerprint::DEBUG_OPTIONS.into());
    put("accept", "*/*".into());
    put("accept-language", crate::fingerprint::accept_language());
    // What the browser asks for (and the client unpacks).
    put("accept-encoding", crate::fingerprint::accept_encoding().into());
    put("referer", "https://discord.com/channels/@me".into());
    // What the browser adds to a page's own API calls (the web client's are
    // XMLHttpRequests from discord.com to discord.com).
    for (name, value) in crate::fingerprint::client_hints().into_iter().flatten() {
        put(name, value);
    }
    put("sec-fetch-dest", "empty".into());
    put("sec-fetch-mode", "cors".into());
    put("sec-fetch-site", "same-origin".into());
    if !cfg!(target_os = "macos") {
        put("priority", "u=1, i".into());
    }
    h
}

/// Log, once per run, which HTTP version Discord's API answers over (HTTP/2
/// when the connection offered it, as a browser's does).
fn note_http_version(version: reqwest::Version) {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::info!("http: Discord's API answers over {version:?}");
    }
}

/// A browser names the page's origin on same-origin requests that change
/// something, not on reads.
fn sends_origin(method: &Method) -> bool {
    *method != Method::GET && *method != Method::HEAD
}

/// A request on `client` with `headers` (the identity's, and whatever the
/// caller adds), the user agent and, for a write, the origin.
fn identified(client: &wreq::Client, method: Method, url: &str, headers: reqwest::header::HeaderMap) -> wreq::RequestBuilder {
    let origin = sends_origin(&method);
    let req = client.request(method, url).headers(headers).header("user-agent", crate::fingerprint::user_agent());
    if origin {
        req.header("origin", "https://discord.com")
    } else {
        req
    }
}

/// The connection to discord.com: one for the whole run, as a browser tab
/// has one. Every session's requests and the login page's (see
/// [`page_request`]) go out on it, and with its cookies, which it keeps the
/// way a browser does for the site (in memory: none outlive the run). So the
/// login Discord hands out and the client that uses it are one and the same
/// (#153). The headers are added to each request, because the identity is
/// only complete once the login page has said what it reports.
pub(crate) fn discord_client() -> wreq::Client {
    static CLIENT: std::sync::OnceLock<wreq::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            wreq::Client::builder()
                .emulation(crate::fingerprint::browser_emulation())
                .cookie_store(true)
                // (As before: a request that is redirected isn't followed.)
                .redirect(wreq::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .expect("failed to build HTTP client")
        })
        .clone()
}

/// A request Discord's login page makes to Discord's API (RustCord's login
/// page passes them on: see `login-handoff.js` in the app).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PageRequest {
    pub method: String,
    pub url: String,
    /// The headers the page set, in its order.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: Option<String>,
    /// The page's address (the `Referer` a browser sends with it).
    #[serde(default)]
    pub referrer: Option<String>,
}

/// Discord's answer to a [`PageRequest`], as the page reads it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PageAnswer {
    pub status: u16,
    #[serde(rename = "statusText")]
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    /// The body as text, or base64 when it isn't UTF-8.
    pub body: String,
    pub base64: bool,
}

/// The login a sign-in answer hands out, and what comes with it.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLogin {
    pub token: String,
    /// The account's language, which its requests carry from then on.
    pub locale: Option<String>,
    /// What Discord wants done before the account is used normally (such as
    /// `UPDATE_PASSWORD`): names only.
    pub required_actions: Vec<String>,
}

impl PageAnswer {
    /// The login in Discord's answer to the page's request to `url`, if it is
    /// a sign-in (password, 2FA, passkey, registration) and carries one. (A
    /// suspended account's answer, and a QR code's encrypted one, don't.)
    pub fn login(&self, url: &str) -> Option<PageLogin> {
        if !sign_in_route(url) || !(200..300).contains(&self.status) || self.base64 {
            return None;
        }
        let v = browser_json(&self.body)?;
        let token = v["token"].as_str().filter(|t| (16..=2048).contains(&t.len()) && !t.contains(char::is_whitespace))?;
        let names = v["required_actions"].as_array().into_iter().flatten().filter_map(Value::as_str);
        Some(PageLogin {
            token: token.to_string(),
            locale: v["user_settings"]["locale"].as_str().map(String::from),
            required_actions: names.filter(|a| a.len() <= 48 && a.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')).map(String::from).collect(),
        })
    }

    /// The answer as the page may have it, when [`PageAnswer::login`] found
    /// no login in it: a login one carries anyway (a refusal, or one RustCord
    /// wouldn't take) is taken out, so the page never holds one. A body on a
    /// sign-in route that RustCord can't read reaches the page empty (its
    /// status stays): what it can't read, it can't check.
    pub fn for_page(mut self, url: &str) -> Self {
        if !sign_in_route(url) || self.body.trim().is_empty() {
            return self;
        }
        match (self.base64, browser_json(&self.body)) {
            (false, Some(Value::Object(mut fields))) => {
                if fields.remove("token").is_some() {
                    self.body = Value::Object(fields).to_string();
                }
            }
            (false, Some(_)) => {}
            _ => {
                self.body.clear();
                self.base64 = false;
            }
        }
        self
    }
}

/// A body as JSON, read as a browser reads it: a leading byte order mark
/// is skipped.
fn browser_json(body: &str) -> Option<Value> {
    serde_json::from_str(body.strip_prefix('\u{feff}').unwrap_or(body)).ok()
}

/// Discord's sign-in routes, whose answers can carry a login: password, 2FA,
/// passkey, one-time login, sign-up and the QR code's ticket.
fn sign_in_route(url: &str) -> bool {
    let Some(u) = api_url(url) else { return false };
    let route = u.path().strip_prefix("/api/v").unwrap_or("");
    let route = route.find('/').map_or("", |at| &route[at..]);
    route.starts_with("/auth/") || route.starts_with("/users/@me/remote-auth/login")
}

/// The biggest answer a page's request may get (Discord's experiments, the
/// biggest the login page asks for, are a few hundred KB).
const MAX_PAGE_ANSWER: usize = 8 << 20;

/// An address of Discord's API (`https://discord.com/api/v9/…`), and no other.
fn api_url(url: &str) -> Option<reqwest::Url> {
    let u = reqwest::Url::parse(url).ok()?;
    let version = u.path().strip_prefix("/api/v")?;
    let digits = version.find('/')?;
    let plain = u.scheme() == "https" && u.host_str() == Some("discord.com") && u.port().is_none() && u.username().is_empty() && u.password().is_none();
    (plain && digits > 0 && version[..digits].bytes().all(|b| b.is_ascii_digit())).then_some(u)
}

/// Whether a page's header goes along: not those a browser sets itself (the
/// forbidden header names: the user agent, cookies, the connection's own,
/// `Sec-*`), nor the client's identity, which is RustCord's own here as on
/// every other request.
fn page_may_set(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let browsers = matches!(
        n.as_str(),
        "host" | "connection" | "content-length" | "cookie" | "cookie2" | "user-agent" | "origin" | "referer" | "accept-encoding" | "accept-language" | "accept-charset" | "te" | "trailer"
            | "transfer-encoding" | "upgrade" | "via" | "keep-alive" | "expect" | "date" | "dnt" | "priority" | "access-control-request-headers" | "access-control-request-method"
    );
    let overrides = matches!(n.as_str(), "x-http-method-override" | "x-http-method" | "x-method-override");
    !(browsers || overrides || n.starts_with("sec-") || n.starts_with("proxy-") || n == "x-super-properties")
}

/// The headers a page's request goes out with: the identity's, the page's
/// own on top (its language and time zone are the ones RustCord reports
/// anyway; the rest is what the request is about: the login form's
/// fingerprint, a captcha's answer, the content type), the page as referer,
/// and the content type a browser gives a text body.
fn page_headers(req: &PageRequest, mut headers: reqwest::header::HeaderMap) -> reqwest::header::HeaderMap {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE, REFERER};
    if let Some(page) = req.referrer.as_deref().filter(|r| r.starts_with("https://discord.com/")) {
        if let Ok(v) = HeaderValue::from_str(page) {
            headers.insert(REFERER, v);
        }
    }
    let mut own = HeaderMap::new();
    for (name, value) in req.headers.iter().filter(|(n, _)| page_may_set(n)) {
        if let (Ok(n), Ok(v)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(value)) {
            own.append(n, v);
        }
    }
    for name in own.keys() {
        headers.remove(name);
    }
    if req.body.is_some() && !own.contains_key(CONTENT_TYPE) {
        own.insert(CONTENT_TYPE, HeaderValue::from_static("text/plain;charset=UTF-8"));
    }
    for (name, value) in own.iter() {
        headers.append(name.clone(), value.clone());
    }
    headers
}

/// Make a request of RustCord's login page (Discord's own page) from
/// RustCord's own connection, as RustCord, and give the page Discord's
/// answer as it came.
///
/// Discord watches which client uses a login once it exists. A login the
/// page's browser engine made and RustCord's client used a second later is
/// a login changing hands: another TLS handshake, other cookies, and another
/// browser in its properties (the page's code names its engine by its client
/// hints and vendor: "Edge" in WebView2, "Safari" in WebKitGTK, where RustCord
/// says Chrome). Discord ended such logins moments after they started
/// (#153). Made here, a login is RustCord's from its first request: one
/// connection, one set of cookies and one identity sign in and then use it,
/// as in a browser tab. Nothing is retried or paced: the page does that, as
/// it would in a browser. The page never has a login to send (the one it
/// signs in with goes to RustCord), so a request carrying one is refused.
pub async fn page_request(req: &PageRequest) -> Result<PageAnswer> {
    let url = api_url(&req.url).ok_or_else(|| anyhow!("not an address of Discord's API"))?;
    let method = Method::from_bytes(req.method.to_ascii_uppercase().as_bytes())?;
    if !matches!(method, Method::GET | Method::HEAD | Method::POST | Method::PUT | Method::PATCH | Method::DELETE | Method::OPTIONS) {
        return Err(anyhow!("a page can't send {method}"));
    }
    if req.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("authorization")) {
        return Err(anyhow!("the page sent a login of its own"));
    }
    let path = url.path().to_string();
    let mut trace = Sent::start(&method, &path_shape(&path), Duration::ZERO);
    let started = Instant::now();
    let mut builder = identified(&discord_client(), method.clone(), url.as_str(), page_headers(req, discord_headers()));
    if let Some(body) = &req.body {
        builder = builder.body(body.clone());
    }
    let resp = match builder.send().await {
        Ok(r) => r,
        Err(e) => {
            let e = api_error(e);
            Sent::done(&mut trace, None, 0, Some(e.clone()));
            log::info!("login page: {method} {} couldn't reach Discord ({e})", path_shape(&path));
            return Err(anyhow!("couldn't reach Discord ({e})"));
        }
    };
    let status = resp.status();
    // Over HTTP/2 there is no reason phrase, and a browser's statusText is "".
    let status_text = if resp.version() == reqwest::Version::HTTP_2 { "" } else { status.canonical_reason().unwrap_or("") };
    let headers = resp
        .headers()
        .iter()
        // (A page never sees the cookies an answer sets, and it gets the body
        // unpacked already.)
        .filter(|(name, _)| !matches!(name.as_str(), "set-cookie" | "set-cookie2" | "content-encoding" | "content-length" | "transfer-encoding"))
        .filter_map(|(name, value)| value.to_str().ok().map(|v| (name.as_str().to_string(), v.to_string())))
        .collect();
    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
        let problem = match chunk {
            Ok(c) if bytes.len() + c.len() <= MAX_PAGE_ANSWER => {
                bytes.extend_from_slice(&c);
                continue;
            }
            Ok(_) => format!("over {} MB", MAX_PAGE_ANSWER >> 20),
            Err(e) => api_error(e),
        };
        Sent::done(&mut trace, Some(status.as_u16()), bytes.len(), Some(problem.clone()));
        log::info!("login page: {method} {}: couldn't read Discord's answer ({problem})", path_shape(&path));
        return Err(anyhow!("couldn't read Discord's answer ({problem})"));
    }
    Sent::done(&mut trace, Some(status.as_u16()), bytes.len(), None);
    log::info!("login page: {method} {} answered {} ({} ms)", path_shape(&path), status.as_u16(), started.elapsed().as_millis());
    let (body, base64) = match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(e) => {
            use base64::Engine;
            (base64::engine::general_purpose::STANDARD.encode(e.as_bytes()), true)
        }
    };
    Ok(PageAnswer { status: status.as_u16(), status_text: status_text.to_string(), headers, body, base64 })
}

impl Http {
    pub fn new(token: Option<String>) -> Self {
        let client = discord_client();
        let plain = reqwest::Client::builder()
            .user_agent(concat!("RustCord/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(60))
            .redirect(https_only_redirects())
            .build()
            .expect("failed to build HTTP client");
        Self { client, plain, token: std::sync::Arc::new(std::sync::RwLock::new(token)), login: Default::default(), spotify: Default::default() }
    }

    /// Discord replaced the login token (see the gateway's `TokenRefreshed`):
    /// this client and every copy of it send the new one from now on.
    pub fn set_token(&self, token: String) {
        *self.token.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(token);
    }

    fn token(&self) -> Option<String> {
        self.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The gateway session went up (READY, RESUMED) or down. Only a refusal
    /// of a request sent while it was up counts: until READY, a 401 can just
    /// mean Discord has retired the token READY is bringing a new one for.
    pub fn set_session_live(&self, live: bool) {
        self.login.live.store(live, std::sync::atomic::Ordering::Relaxed);
    }

    /// `f` runs once, when Discord refuses this client's login.
    pub fn on_login_refused(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.login.on_refused.set(Box::new(f));
    }

    /// Discord refused the login on a request (a plain 401): it has ended
    /// the session, as it does after a logout elsewhere or a password
    /// change. Discord web takes such a 401 the same way (its gateway closes
    /// as on 4004). From then on this client sends nothing more with it:
    /// requests fail at once, the way Discord would have answered them.
    pub fn login_refused(&self) -> bool {
        self.login.refused.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The `Authorization` value for a request about to be sent, and whether
    /// the session was live then (see [`Http::set_session_live`]).
    fn authorization(&self) -> Result<(Option<String>, bool)> {
        if self.login_refused() {
            return Err(ApiError { status: 401, code: Some(0), message: "401: Unauthorized".into() }.into());
        }
        Ok((self.token(), self.login.live.load(std::sync::atomic::Ordering::Relaxed)))
    }

    /// A request sent with `sent` (while the session was `live`) got Discord's
    /// "401: Unauthorized". The login is over if it is still the one in use.
    fn refused_with(&self, sent: Option<&str>, live: bool) {
        use std::sync::atomic::Ordering::Relaxed;
        if !live || sent.is_none() || self.token().as_deref() != sent {
            return;
        }
        if !self.login.refused.swap(true, Relaxed) {
            log::warn!("http: Discord no longer takes this login; nothing more is sent with it");
            if let Some(f) = self.login.on_refused.get() {
                f();
            }
        }
    }

    /// Client for non-Discord requests (themes, CDN files). Sends no token
    /// and none of the Discord headers: the only client that may be pointed
    /// at an address that came from someone else.
    pub fn plain_client(&self) -> &reqwest::Client {
        &self.plain
    }

    /// A request to Discord's API, with the web client's headers and those a
    /// browser adds for it.
    fn discord_request(&self, method: Method, url: &str) -> wreq::RequestBuilder {
        identified(&self.client, method, url, discord_headers())
    }

    pub async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        self.request_with(method, path, body, &[]).await
    }

    /// A request Discord challenged, sent again with the solved captcha.
    pub async fn request_solved(&self, method: Method, path: &str, body: Value, captcha: &crate::model::CaptchaAnswer) -> Result<Value> {
        self.request_with(method, path, Some(body), &captcha_headers(Some(captcha))).await
    }

    /// `request` with extra headers (a solved captcha's answer).
    pub async fn request_with(&self, method: Method, path: &str, body: Option<Value>, extra: &[(&str, String)]) -> Result<Value> {
        self.send_json(method, path, body, extra, Duration::ZERO).await
    }

    /// The request behind `request_with`; `held` is how long the caller
    /// already waited before it (history pacing), for the Request Log.
    async fn send_json(&self, method: Method, path: &str, body: Option<Value>, extra: &[(&str, String)], held: Duration) -> Result<Value> {
        let url = format!("{API_BASE}{path}");
        let route = ratelimit::route_key(&method, path);
        guard::note(&method, path, body.as_ref());
        let mut held = held;
        for attempt in 0..5 {
            let waiting = Instant::now();
            ratelimit::acquire(&route).await;
            let (token, live) = self.authorization()?;
            let mut trace = Sent::start(&method, path, held + waiting.elapsed());
            held = Duration::ZERO;
            let mut req = self.discord_request(method.clone(), &url);
            if let Some(token) = &token {
                req = req.header("Authorization", token);
            }
            for (name, value) in extra {
                req = req.header(*name, value);
            }
            if let Some(body) = &body {
                req = req.json(body);
            } else if method == Method::PUT || method == Method::POST {
                // Discord wants an explicit Content-Length: 0 on bodyless writes.
                req = req.body(Vec::<u8>::new());
            }
            let sent = Instant::now();
            let resp = match req.send().await {
                Ok(r) => r,
                // Connection hiccup: retry reads once or twice, report writes.
                Err(e) if method == Method::GET && attempt < 2 => {
                    let e = api_error(e);
                    Sent::done(&mut trace, None, 0, Some(e.clone()));
                    log::warn!("GET {} failed ({e}), retrying", log_path(path));
                    tokio::time::sleep(Duration::from_millis(500 * (attempt as u64 + 1))).await;
                    continue;
                }
                Err(e) => {
                    let e = api_error(e);
                    Sent::done(&mut trace, None, 0, Some(e.clone()));
                    return Err(anyhow!("couldn't reach Discord ({e})"));
                }
            };
            let status = resp.status();
            note_http_version(resp.version());
            ratelimit::update(&route, resp.headers());

            if status == StatusCode::TOO_MANY_REQUESTS {
                let wait = rate_limited(&route, resp).await;
                Sent::done(&mut trace, Some(429), 0, Some(wait));
                continue;
            }
            if status == StatusCode::NO_CONTENT {
                Sent::done(&mut trace, Some(204), 0, None);
                return Ok(Value::Null);
            }

            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    let e = api_error(e);
                    Sent::done(&mut trace, Some(status.as_u16()), 0, Some(e.clone()));
                    return Err(anyhow!("couldn't read Discord's answer ({e})"));
                }
            };
            Sent::done(&mut trace, Some(status.as_u16()), text.len(), None);
            if !status.is_success() {
                let parsed = serde_json::from_str::<Value>(&text).ok();
                let mut message = parsed
                    .as_ref()
                    .and_then(|v| v.get("message").and_then(Value::as_str).map(String::from))
                    .unwrap_or(text);
                // "Invalid Form Body": say which fields and why.
                let fields = parsed.as_ref().map(|v| form_errors(&v["errors"], "")).unwrap_or_default();
                if !fields.is_empty() {
                    message = format!("{message} ({})", fields.join("; "));
                }
                let code = parsed.as_ref().and_then(|v| v["code"].as_u64());
                if status == StatusCode::UNAUTHORIZED {
                    note_unauthorized(&method, path, &message, sent);
                }
                if is_dead_login(status, code) {
                    self.refused_with(token.as_deref(), live);
                }
                return Err(ApiError { status: status.as_u16(), code, message }.into());
            }
            return Ok(if text.is_empty() {
                Value::Null
            } else {
                serde_json::from_str(&text)?
            });
        }
        Err(anyhow!("rate limited too many times on {}", log_path(path)))
    }

    /// A multipart form POST (sticker and soundboard uploads): text `fields`
    /// plus one file part named `file`.
    pub async fn upload_form(&self, path: &str, fields: &[(String, String)], file: (String, Vec<u8>, String)) -> Result<Value> {
        use wreq::multipart::{Form, Part};
        let url = format!("{API_BASE}{path}");
        let route = ratelimit::route_key(&Method::POST, path);
        guard::note(&Method::POST, path, None);
        for _ in 0..3 {
            let waiting = Instant::now();
            ratelimit::acquire(&route).await;
            let mut trace = Sent::start(&Method::POST, path, waiting.elapsed());
            let mut form = Form::new();
            for (k, v) in fields {
                form = form.text(k.clone(), v.clone());
            }
            let (name, bytes, mime) = &file;
            form = form.part("file", Part::bytes(bytes.clone()).file_name(name.clone()).mime_str(mime)?);
            let (token, live) = self.authorization()?;
            let mut req = self.discord_request(Method::POST, &url).multipart(form).timeout(Duration::from_secs(120));
            if let Some(token) = &token {
                req = req.header("Authorization", token);
            }
            let (status, text) = match answer(req, &route, &mut trace).await? {
                Some(answer) => answer,
                None => continue,
            };
            if !status.is_success() {
                let parsed = serde_json::from_str::<Value>(&text).ok();
                let mut message = parsed.as_ref().and_then(|v| v.get("message").and_then(Value::as_str).map(String::from)).unwrap_or(text);
                let fields = parsed.as_ref().map(|v| form_errors(&v["errors"], "")).unwrap_or_default();
                if !fields.is_empty() {
                    message = format!("{message} ({})", fields.join("; "));
                }
                let code = parsed.as_ref().and_then(|v| v["code"].as_u64());
                if is_dead_login(status, code) {
                    self.refused_with(token.as_deref(), live);
                }
                return Err(ApiError { status: status.as_u16(), code, message }.into());
            }
            return Ok(if text.is_empty() { Value::Null } else { serde_json::from_str(&text)? });
        }
        Err(anyhow!("rate limited too many times while uploading"))
    }

    /// One request, no retries, answered whatever the status: (status, body).
    /// For account changes, where a 401 can be "verify it's you first".
    pub async fn request_raw(&self, method: Method, path: &str, body: Option<Value>, extra: &[(&str, String)]) -> Result<(u16, Value)> {
        let (token, live) = self.authorization()?;
        let mut req = self.discord_request(method.clone(), &format!("{API_BASE}{path}"));
        if let Some(token) = &token {
            req = req.header("Authorization", token);
        }
        for (name, value) in extra {
            req = req.header(*name, value);
        }
        if let Some(body) = &body {
            req = req.json(body);
        } else if method == Method::PUT || method == Method::POST {
            req = req.body(Vec::<u8>::new());
        }
        let route = ratelimit::route_key(&method, path);
        guard::note(&method, path, body.as_ref());
        let mut trace = Sent::start(&method, path, Duration::ZERO);
        match answer(req, &route, &mut trace).await? {
            Some((status, text)) => {
                let body = serde_json::from_str(&text).unwrap_or(Value::Null);
                if is_dead_login(status, body["code"].as_u64()) {
                    self.refused_with(token.as_deref(), live);
                }
                Ok((status.as_u16(), body))
            }
            None => Ok((429, json!({ "message": "You are being rate limited." }))),
        }
    }

    /// What an error body says, with the fields it complains about.
    pub fn error_message(body: &Value) -> String {
        let mut message = body.get("message").and_then(Value::as_str).unwrap_or("Discord refused that.").to_string();
        let fields = form_errors(&body["errors"], "");
        if !fields.is_empty() {
            message = format!("{message} ({})", fields.join("; "));
        }
        message
    }

    pub async fn current_user(&self) -> Result<User> {
        Ok(serde_json::from_value(
            self.request(Method::GET, "/users/@me", None).await?,
        )?)
    }

    /// Newest-first page of messages, like the API returns. Older pages
    /// (`before`) wait their turn (see `ratelimit::history_page`).
    pub async fn messages(&self, channel: Id, before: Option<Id>, limit: u8) -> Result<Vec<Message>> {
        let mut path = format!("/channels/{channel}/messages?limit={limit}");
        let mut held = Duration::ZERO;
        if let Some(before) = before {
            held = ratelimit::history_page().await;
            path.push_str(&format!("&before={before}"));
        }
        Ok(serde_json::from_value(self.send_json(Method::GET, &path, None, &[], held).await?)?)
    }

    /// A page of messages around `around` (the Inbox's unread previews, which
    /// Discord web loads around your last read message), paced like history.
    /// A page of messages after `after` (newer than the history a jump
    /// loaded), paced like history.
    pub async fn messages_after(&self, channel: Id, after: Id, limit: u8) -> Result<Vec<Message>> {
        let held = ratelimit::history_page().await;
        Ok(serde_json::from_value(self.send_json(Method::GET, &format!("/channels/{channel}/messages?limit={limit}&after={after}"), None, &[], held).await?)?)
    }

    pub async fn messages_around(&self, channel: Id, around: Id, limit: u8) -> Result<Value> {
        let held = ratelimit::history_page().await;
        self.send_json(Method::GET, &format!("/channels/{channel}/messages?limit={limit}&around={around}"), None, &[], held).await
    }

    pub async fn send_message(&self, msg: &OutgoingMessage) -> Result<Message> {
        let body = serde_json::to_value(msg)?;
        let path = format!("/channels/{}/messages", msg.channel_id);
        // Files go the way the official client sends them: straight to
        // Discord's storage, then the message names them.
        if !msg.uploads.is_empty() {
            return self.send_with_stored_files(&path, body, msg).await;
        }
        let extra = captcha_headers(msg.captcha.as_ref());
        Ok(serde_json::from_value(
            self.request_with(Method::POST, &path, Some(body), &extra).await?,
        )?)
    }

    /// Send a message whose files go to Discord's storage first.
    async fn send_with_stored_files(&self, path: &str, mut payload: Value, msg: &OutgoingMessage) -> Result<Message> {
        payload["attachments"] = Value::Array(self.store_files(msg.channel_id, &msg.uploads).await?);
        Ok(serde_json::from_value(self.request(Method::POST, path, Some(payload)).await?)?)
    }

    /// Ask for an upload address per file (`/attachments`) and PUT each file
    /// there: the `attachments` entries naming the stored files, in order
    /// (ids "0", "1", …), for a message or a bot form. Discord checks the
    /// sizes against this account's limit in this channel when it hands out
    /// the addresses, before any file is sent.
    pub async fn store_files(&self, channel: Id, uploads: &[Upload]) -> Result<Vec<Value>> {
        let mut sizes = Vec::with_capacity(uploads.len());
        for u in uploads {
            sizes.push(match &u.data {
                UploadData::Memory(b) => b.len() as u64,
                UploadData::Disk(p) => std::fs::metadata(p).map_err(|e| anyhow!("couldn't read {}: {e}", u.filename))?.len(),
            });
        }
        let files: Vec<Value> = uploads
            .iter()
            .zip(&sizes)
            .enumerate()
            .map(|(i, (u, size))| json!({ "filename": u.filename, "file_size": size, "id": i.to_string(), "is_clip": false }))
            .collect();
        let slots = match self.request(Method::POST, &format!("/channels/{channel}/attachments"), Some(json!({ "files": files }))).await {
            Ok(v) => v,
            Err(e) if ApiError::code_of(&e) == Some(FILE_TOO_LARGE) => {
                let said = e.downcast_ref::<ApiError>().map(|a| a.message.clone()).unwrap_or_default();
                return Err(anyhow!("Discord won't take a file this big from you here ({said})"));
            }
            Err(e) => return Err(e),
        };
        let slots = slots["attachments"].as_array().cloned().unwrap_or_default();
        if slots.len() != uploads.len() {
            return Err(anyhow!("Discord didn't accept the upload"));
        }
        let mut attachments = Vec::new();
        for (i, ((u, slot), size)) in uploads.iter().zip(&slots).zip(&sizes).enumerate() {
            let (Some(url), Some(stored)) = (slot["upload_url"].as_str(), slot["upload_filename"].as_str()) else {
                return Err(anyhow!("Discord didn't say where to upload {}", u.filename));
            };
            if !url.starts_with("https://") {
                return Err(anyhow!("Discord's upload address for {} isn't secure (https)", u.filename));
            }
            // (No token: this goes to the storage service, not to Discord's API.
            // The address is a signed link, so it stays out of the error.)
            let sent = Instant::now();
            // The file is streamed (never all in memory); the length is the
            // size Discord was told, so the storage service knows when it's done.
            let body = match &u.data {
                UploadData::Memory(b) => reqwest::Body::from(bytes::Bytes::from_owner(b.clone())),
                UploadData::Disk(p) => file_body(p.clone()),
            };
            let resp = self
                .plain
                .put(url)
                .header("Content-Type", "application/octet-stream")
                .header("Content-Length", size.to_string())
                .body(body)
                .timeout(Duration::from_secs(1800))
                .send()
                .await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    let e = net_error(e);
                    reqlog::record_media("PUT", url, sent, None, 0, Some(e.clone()));
                    return Err(anyhow!("uploading {} failed ({e})", u.filename));
                }
            };
            reqlog::record_media("PUT", url, sent, Some(resp.status().as_u16()), 0, Some(format!("{:.1} MB sent", *size as f64 / 1_048_576.0)));
            if !resp.status().is_success() {
                return Err(anyhow!("uploading {} failed ({})", u.filename, resp.status().as_u16()));
            }
            attachments.push(stored_attachment(i, u, stored));
        }
        Ok(attachments)
    }

    pub async fn user_profile(&self, user: Id, guild: Option<Id>) -> Result<UserProfile> {
        let mut path = format!("/users/{user}/profile?with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=true");
        if let Some(g) = guild {
            path.push_str(&format!("&guild_id={g}"));
        }
        let v = self.request(Method::GET, &path, None).await?;
        // Once per run: which profile sections Discord sends (names only).
        static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let keys = |o: &Value| o.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>().join(",")).unwrap_or_default();
            log::debug!("profile sections: [{}] user_profile: [{}]", keys(&v), keys(&v["user_profile"]));
        }
        Ok(serde_json::from_value(v)?)
    }

    /// Open (or fetch) the DM channel with a user. Returns the channel object.
    pub async fn open_dm(&self, user: Id) -> Result<Value> {
        self.request(Method::POST, "/users/@me/channels", Some(json!({ "recipients": [user] })))
            .await
    }

    /// A page of pinned messages, newest pin first, as Discord web asks for
    /// them: 25 at a time (`/messages/pins`, `{items: [{message, pinned_at}],
    /// has_more}`), the next page `before` the last one's `pinned_at`. A first
    /// page falls back to the older `/pins` list (all of them, no more pages).
    pub async fn pins(&self, channel: Id, before: Option<&str>) -> Result<PinsPage> {
        let mut path = format!("/channels/{channel}/messages/pins?limit=25");
        if let Some(b) = before {
            path.push_str("&before=");
            path.push_str(&js_iso(b).replace(':', "%3A"));
        }
        match self.request(Method::GET, &path, None).await {
            Ok(v) if v["items"].is_array() => {
                let items = v["items"].as_array().map(Vec::as_slice).unwrap_or_default();
                Ok(PinsPage {
                    messages: items.iter().filter_map(|i| serde_json::from_value::<Message>(i["message"].clone()).ok()).collect(),
                    last_pinned_at: items.last().and_then(|i| i["pinned_at"].as_str()).map(str::to_string),
                    has_more: v["has_more"].as_bool().unwrap_or(false),
                })
            }
            Err(e) if before.is_some() => Err(e),
            _ => Ok(PinsPage { messages: serde_json::from_value(self.request(Method::GET, &format!("/channels/{channel}/pins"), None).await?)?, last_pinned_at: None, has_more: false }),
        }
    }

    /// Give (`add`) or take away a role.
    pub async fn set_member_role(&self, guild: Id, user: Id, role: Id, add: bool) -> Result<()> {
        let path = format!("/guilds/{guild}/members/{user}/roles/{role}");
        self.request(if add { Method::PUT } else { Method::DELETE }, &path, None).await?;
        Ok(())
    }

    /// Edit a channel (name, topic, slowmode, NSFW…).
    pub async fn edit_channel(&self, channel: Id, patch: Value) -> Result<()> {
        self.request(Method::PATCH, &format!("/channels/{channel}"), Some(patch)).await?;
        Ok(())
    }

    pub async fn delete_channel(&self, channel: Id) -> Result<()> {
        self.request(Method::DELETE, &format!("/channels/{channel}"), None).await?;
        Ok(())
    }

    /// Close a DM or leave a group DM (`silent`: suppress the leave system message).
    pub async fn leave_group(&self, channel: Id, silent: bool) -> Result<()> {
        self.request(Method::DELETE, &leave_group_path(channel, silent), None).await?;
        Ok(())
    }

    /// Create a channel or category (`kind` 0 text, 2 voice, 4 category).
    pub async fn create_channel(&self, guild: Id, body: Value) -> Result<Value> {
        self.request(Method::POST, &format!("/guilds/{guild}/channels"), Some(body)).await
    }

    /// Invite link for a channel (7 days, unlimited uses — Discord's default).
    /// A new invite to `channel` (Discord's invite modal defaults: 30 days,
    /// no use limit, not temporary).
    pub async fn create_invite(&self, channel: Id, max_age: u32, max_uses: u32, temporary: bool) -> Result<String> {
        let v = self
            .request(Method::POST, &format!("/channels/{channel}/invites"), Some(json!({ "max_age": max_age, "max_uses": max_uses, "temporary": temporary })))
            .await?;
        v["code"].as_str().map(|c| format!("https://discord.gg/{c}")).ok_or_else(|| anyhow!("Discord didn't return an invite code"))
    }

    /// Accept (`true`) or ignore a message request.
    pub async fn answer_message_request(&self, channel: Id, accept: bool) -> Result<()> {
        let path = format!("/channels/{channel}/recipients/@me");
        if accept {
            self.request(Method::PUT, &path, Some(json!({ "consent_status": 2 }))).await?;
        } else {
            self.request(Method::DELETE, &path, None).await?;
        }
        Ok(())
    }

    /// The message that started each request (up to 25 channels).
    pub async fn message_request_previews(&self, channels: &[Id]) -> Result<Vec<(Id, Message)>> {
        let q: Vec<String> = channels.iter().take(25).map(|c| format!("channel_ids={c}")).collect();
        let v = self.request(Method::GET, &format!("/users/@me/message-requests/supplemental-data?{}", q.join("&")), None).await?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| Some((Id::from_value(&e["channel_id"])?, serde_json::from_value(e["message_preview"].clone()).ok()?)))
            .collect())
    }

    /// Friend request by username (the Add Friend box), with the answer to a
    /// captcha Discord demanded for it: the same request again with the
    /// answer's headers, as Discord's client retries any captcha-challenged one.
    /// Add Friend by username, with the optional note Discord web sends
    /// (left out when there's none, as web leaves it).
    pub async fn send_friend_request(&self, username: &str, note: Option<&str>, captcha: Option<&crate::model::CaptchaAnswer>) -> Result<()> {
        let mut body = json!({ "username": username, "discriminator": null });
        if let Some(note) = note {
            body["note"] = json!(note);
        }
        let mut extra = vec![context_header("Add Friend")];
        extra.extend(captcha_headers(captcha));
        self.request_with(Method::POST, "/users/@me/relationships", Some(body), &extra).await?;
        Ok(())
    }

    pub async fn leave_guild(&self, guild: Id) -> Result<()> {
        self.request(Method::DELETE, &format!("/users/@me/guilds/{guild}"), Some(json!({ "lurking": false }))).await?;
        Ok(())
    }

    /// Your own settings for servers (mutes, notifications, folded
    /// categories…): `guilds` maps server ids to changes. One request for
    /// all of them, as Discord's web client sends even a single change.
    pub async fn guild_settings(&self, guilds: Value) -> Result<()> {
        self.request(Method::PATCH, "/users/@me/guilds/settings", Some(json!({ "guilds": guilds }))).await?;
        Ok(())
    }

    /// Names and icons of games (applications), for Game Collection.
    pub async fn apps_public(&self, ids: &[Id]) -> Result<Vec<crate::model::AppInfo>> {
        let q: Vec<String> = ids.iter().take(25).map(|i| format!("application_ids={i}")).collect();
        let v = self.request(Method::GET, &format!("/applications/public?{}", q.join("&")), None).await?;
        Ok(v.as_array().into_iter().flatten().filter_map(|a| serde_json::from_value(a.clone()).ok()).collect())
    }

    /// Ignore someone, or stop: Discord's `PUT` / `DELETE
    /// /users/@me/relationships/{id}/ignore`, with where it was clicked as
    /// the context, like its client.
    pub async fn set_ignored(&self, user: Id, on: bool, location: &str) -> Result<()> {
        let method = if on { Method::PUT } else { Method::DELETE };
        self.request_with(method, &format!("/users/@me/relationships/{user}/ignore"), None, &[context_header(location)]).await?;
        Ok(())
    }

    /// Discord's game database entries for these ids (box art for the Board):
    /// `GET /games?game_ids=…`, twenty at a time like the web client.
    pub async fn games(&self, ids: &[Id]) -> Result<Vec<crate::model::AppInfo>> {
        let q: Vec<String> = ids.iter().take(20).map(|i| format!("game_ids={i}")).collect();
        let v = self.request(Method::GET, &format!("/games?{}", q.join("&")), None).await?;
        Ok(v.as_array().into_iter().flatten().filter_map(crate::model::AppInfo::from_game).collect())
    }

    /// The server card behind a server tag.
    pub async fn guild_profile(&self, guild: Id) -> Result<GuildProfile> {
        let v = self.request(Method::GET, &format!("/guilds/{guild}/profile"), None).await?;
        log::debug!("guild profile {guild}: traits {} features {}", v["traits"], v["features"]);
        Ok(serde_json::from_value(v)?)
    }

    /// Recent mentions (the inbox), newest first: 25 before `before`, in
    /// one server or all of them, with or without @role and @everyone ones,
    /// asked in the order Discord web asks.
    pub async fn mentions(&self, before: Option<Id>, guild: Option<Id>, roles: bool, everyone: bool) -> Result<Vec<Message>> {
        let mut path = String::from("/users/@me/mentions?");
        if let Some(b) = before {
            path.push_str(&format!("before={b}&"));
        }
        path.push_str("limit=25");
        if let Some(g) = guild {
            path.push_str(&format!("&guild_id={g}"));
        }
        path.push_str(&format!("&roles={roles}&everyone={everyone}"));
        Ok(serde_json::from_value(self.request(Method::GET, &path, None).await?)?)
    }

    /// "Mark As Read" on a mention in the Inbox: it leaves the list.
    pub async fn delete_mention(&self, message: Id) -> Result<()> {
        self.request(Method::DELETE, &format!("/users/@me/mentions/{message}"), None).await?;
        Ok(())
    }

    /// Click a bot's button or pick from its select menu (`values`), the way
    /// the official client does: an interaction of type 3.
    #[allow(clippy::too_many_arguments)]
    pub async fn component_interaction(
        &self,
        application: Id,
        guild: Option<Id>,
        channel: Id,
        message: Id,
        message_flags: u64,
        session_id: &str,
        component_type: u8,
        custom_id: &str,
        values: Option<Vec<String>>,
    ) -> Result<()> {
        let mut data = json!({ "component_type": component_type, "custom_id": custom_id });
        if let Some(v) = values {
            data["type"] = json!(component_type);
            data["values"] = json!(v);
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let nonce = crate::model::Id::from_timestamp_ms(now).0.to_string();
        let body = json!({
            "type": 3,
            "nonce": nonce,
            "guild_id": guild.map(|g| g.to_string()),
            "channel_id": channel.to_string(),
            "message_flags": message_flags,
            "message_id": message.to_string(),
            "application_id": application.to_string(),
            "session_id": session_id,
            "data": data,
        });
        self.request(Method::POST, "/interactions", Some(body)).await?;
        Ok(())
    }

    // ---- Quests, Shop, Nitro ------------------------------------------------

    pub async fn quests(&self) -> Result<crate::commerce::QuestList> {
        let v = self.request(Method::GET, "/quests/@me", None).await?;
        Ok(serde_json::from_value(v)?)
    }

    /// Your Orbs (Discord's quest currency).
    pub async fn orb_balance(&self) -> Result<u64> {
        let v = self.request(Method::GET, "/users/@me/virtual-currency/balance", None).await?;
        Ok(v["balance"].as_u64().unwrap_or(0))
    }

    /// "Accept Quest", as from the desktop Quests page.
    pub async fn enroll_quest(&self, quest: Id, traffic_sealed: Option<&str>) -> Result<()> {
        let body = json!({
            "location": 11,
            "is_targeted": false,
            "metadata_raw": null,
            "metadata_sealed": null,
            "traffic_metadata_raw": null,
            "traffic_metadata_sealed": traffic_sealed,
        });
        self.request(Method::POST, &format!("/quests/{quest}/enroll"), Some(body)).await?;
        Ok(())
    }

    /// The collectibles Shop's home tab (featured categories and products).
    pub async fn collectibles_shop(&self) -> Result<crate::commerce::Shop> {
        let path = "/collectibles-shop?tab=home&include_bundles=true&include_dynamic_blocks=true&variants_return_style=2&skip_num_categories=0";
        let v = self.request(Method::GET, path, None).await?;
        Ok(serde_json::from_value(v)?)
    }

    /// A GIF search, or the "Trending GIFs" page (no query), as MP4 clips
    /// (`src` and `preview`): Discord's own picker asks for video too (webm).
    /// A clip is a fraction of the GIF file's size, and Windows decodes it on
    /// the GPU.
    pub async fn gifs(&self, query: Option<&str>) -> Result<Vec<Gif>> {
        let list = query.map_or(GifList::Trending, GifList::Search);
        let v = self.request(Method::GET, &gif_path(list, &gif_locale()), None).await?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| serde_json::from_value::<Gif>(g.clone()).ok())
            .filter(|g| !g.url.is_empty() && !g.src.is_empty())
            .collect())
    }

    /// Message search in a server (or a DM channel). Returns (total, hits).
    pub async fn search(&self, guild: Option<Id>, channel: Id, query: &SearchQuery) -> Result<(u64, Vec<Message>)> {
        let q = query.to_query_string();
        let path = match guild {
            Some(g) => format!("/guilds/{g}/messages/search?{q}"),
            None => format!("/channels/{channel}/messages/search?{q}"),
        };
        let v = self.request(Method::GET, &path, None).await?;
        if v.get("messages").is_none() {
            // 202: Discord is still indexing this server.
            return Err(anyhow!("Discord is still indexing this server's messages. Try again in a few seconds."));
        }
        Ok(search_hits(&v))
    }

    /// Message search across all your DMs (Discord's "Search all DMs").
    /// Returns (total, hits).
    pub async fn search_dms(&self, query: &SearchQuery) -> Result<(u64, Vec<Message>)> {
        let v = self.request(Method::POST, "/users/@me/messages/search/tabs", Some(query.to_dm_tabs_body())).await?;
        let tab = &v["tabs"]["messages"];
        if tab.get("messages").is_none() {
            // 202: Discord is still indexing your messages.
            return Err(anyhow!("Before searching, Discord needs to index your messages. Try again in a few seconds."));
        }
        Ok(search_hits(tab))
    }

    /// Mark a channel read up to `message`. Returns the ack token to send next time.
    pub async fn ack(&self, channel: Id, message: Id, token: Option<String>) -> Result<Option<String>> {
        let path = format!("/channels/{channel}/messages/{message}/ack");
        let v = self.request(Method::POST, &path, Some(json!({ "token": token, "manual": false }))).await?;
        Ok(v.get("token").and_then(Value::as_str).map(String::from))
    }

    /// "Mark Unread": move the read marker back to just before `message`.
    pub async fn ack_manual(&self, channel: Id, message: Id, mention_count: u32) -> Result<()> {
        let path = format!("/channels/{channel}/messages/{message}/ack");
        self.request(Method::POST, &path, Some(json!({ "manual": true, "mention_count": mention_count }))).await?;
        Ok(())
    }

    pub async fn settings_proto(&self) -> Result<crate::settings_proto::UserSettings> {
        let v = self.request(Method::GET, "/users/@me/settings-proto/1", None).await?;
        let b64 = v.get("settings").and_then(Value::as_str).unwrap_or_default();
        Ok(crate::settings_proto::decode(b64)?)
    }

    /// Persist status / custom status (re-reads settings first for the data version).
    pub async fn save_status(&self, status: &str, custom: Option<&crate::settings_proto::CustomStatus>) -> Result<()> {
        let current = self.settings_proto().await?;
        let patch = crate::settings_proto::encode_status_patch(&current, status, custom)?;
        self.request(
            Method::PATCH,
            "/users/@me/settings-proto/1",
            Some(json!({ "settings": patch, "required_data_version": current.version })),
        )
        .await?;
        Ok(())
    }

    /// Accept a friend request (or send one) by user id. `location`: where in
    /// the client it was clicked, as Discord's own client names it ("Friends",
    /// "User Profile", "DM Channel", "Context Menu"); see [`context_header`].
    pub async fn add_friend(&self, user: Id, location: &str) -> Result<()> {
        self.add_friend_with(user, None, false, location).await
    }

    /// `add_friend`, with the answer to a captcha Discord demanded for it, and
    /// `stranger` once you've confirmed accepting a request from someone you
    /// share no friends or small servers with (Discord's "Accept friend request?").
    pub async fn add_friend_with(&self, user: Id, captcha: Option<&crate::model::CaptchaAnswer>, stranger: bool, location: &str) -> Result<()> {
        let mut extra = vec![context_header(location)];
        extra.extend(captcha_headers(captcha));
        let body = if stranger { json!({ "confirm_stranger_request": true }) } else { json!({}) };
        self.request_with(Method::PUT, &format!("/users/@me/relationships/{user}"), Some(body), &extra).await?;
        Ok(())
    }

    /// Send a friend request to someone from Friends → Suggestions, marked
    /// as such like Discord's client does.
    pub async fn add_suggested_friend(&self, user: Id, location: &str) -> Result<()> {
        self.request_with(Method::PUT, &format!("/users/@me/relationships/{user}"), Some(json!({ "from_friend_suggestion": true })), &[context_header(location)]).await?;
        Ok(())
    }

    /// Remove a friend / decline or cancel a request (`location` as in [`Http::add_friend`]).
    pub async fn remove_relationship(&self, user: Id, location: &str) -> Result<()> {
        self.request_with(Method::DELETE, &format!("/users/@me/relationships/{user}"), None, &[context_header(location)]).await?;
        Ok(())
    }

    /// "Create Your Server": `body` is Discord's (name, icon, the template's
    /// channels, `guild_template_code`). Returns the new server's ID; the
    /// server itself arrives over the gateway (GUILD_CREATE).
    pub async fn create_guild(&self, body: &Value, captcha: Option<&crate::model::CaptchaAnswer>) -> Result<Id> {
        let v = self.request_with(Method::POST, "/guilds", Some(body.clone()), &captcha_headers(captcha)).await?;
        id_field(&v["id"]).ok_or_else(|| anyhow!("Discord didn't say which server it made"))
    }

    /// "Join a Server": look the invite up, then accept it the way Discord's
    /// client does (gateway `session` in the body, "Join Guild" as the
    /// context). `input` is what was typed; Discord sends it along. Returns
    /// the server's ID.
    pub async fn join_invite(&self, code: &str, input: &str, session: Option<&str>, captcha: Option<&crate::model::CaptchaAnswer>) -> Result<Id> {
        let lookup = format!("/invites/{code}?inputValue={}&with_counts=true&with_expiration=true&with_permissions=true", url_encode(input));
        let invite = match self.request(Method::GET, &lookup, None).await {
            Ok(v) => v,
            Err(e) if e.downcast_ref::<ApiError>().is_some_and(|a| a.status == 404) => {
                return Err(anyhow!("The invite is invalid or has expired."));
            }
            Err(e) => return Err(e),
        };
        let guild = id_field(&invite["guild"]["id"]).or_else(|| id_field(&invite["guild_id"])).ok_or_else(|| anyhow!("That invite isn't to a server."))?;
        let context = json!({
            "location": "Join Guild",
            "location_guild_id": guild.to_string(),
            "location_channel_id": invite["channel"]["id"],
            "location_channel_type": invite["channel"]["type"],
        });
        let mut extra = vec![("X-Context-Properties", {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(context.to_string())
        })];
        extra.extend(captcha_headers(captcha));
        let body = match session {
            Some(s) => json!({ "session_id": s }),
            None => json!({}),
        };
        self.request_with(Method::POST, &format!("/invites/{code}"), Some(body), &extra).await?;
        Ok(guild)
    }

    /// Look an invite up (`path` from [`invite_lookup_path`]), once: the
    /// caller paces and retries the way Discord web's resolver does. For a
    /// message's card (`card`) it isn't sent at all while its route is held
    /// after a 429, as web's isn't (`failImmediatelyWhenRateLimited`); a
    /// clicked link's waits its turn. A 429's body says how long the route is
    /// held (`retry_after`, seconds).
    pub async fn lookup_invite(&self, path: &str, card: bool) -> Result<InviteLookup> {
        let route = ratelimit::route_key(&Method::GET, path);
        if card {
            if let Err(wait) = ratelimit::try_acquire(&route) {
                return Ok(InviteLookup::Held(wait));
            }
        } else {
            ratelimit::acquire(&route).await;
        }
        let (status, mut body) = self.request_raw(Method::GET, path, None, &[]).await?;
        if let Some(answer) = body.as_object_mut().filter(|a| status == 429 && !a.contains_key("retry_after")) {
            answer.insert("retry_after".into(), json!(ratelimit::held(&route).as_secs_f64()));
        }
        Ok(InviteLookup::Answered { status, body })
    }

    /// Accept an invite the way Discord web does from a message's invite
    /// card or its invite window: `POST /invites/{code}` with the gateway
    /// session (and the card's `invite_instance_id`) in the body, and where
    /// the click came from (`context`, Discord's field order) as
    /// `X-Context-Properties`. Returns Discord's answer: the invite, with
    /// its `guild` and `channel`.
    pub async fn accept_invite(&self, code: &str, session: Option<&str>, instance: Option<&str>, context: &[(&str, Value)], captcha: Option<&crate::model::CaptchaAnswer>) -> Result<Value> {
        let code = invite_code(code).ok_or_else(|| anyhow!("That isn't an invite."))?;
        let mut extra = vec![("X-Context-Properties", {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(ordered_json(context))
        })];
        extra.extend(captcha_headers(captcha));
        let mut body = serde_json::Map::new();
        if let Some(s) = session {
            body.insert("session_id".into(), s.into());
        }
        if let Some(i) = instance {
            body.insert("invite_instance_id".into(), i.into());
        }
        self.request_with(Method::POST, &format!("/invites/{code}"), Some(Value::Object(body)), &extra).await
    }

    pub async fn set_pinned(&self, channel: Id, id: Id, pinned: bool) -> Result<()> {
        let path = format!("/channels/{channel}/pins/{id}");
        let method = if pinned { Method::PUT } else { Method::DELETE };
        self.request(method, &path, None).await?;
        Ok(())
    }

    pub async fn edit_message(&self, channel: Id, id: Id, content: &str) -> Result<Message> {
        let path = format!("/channels/{channel}/messages/{id}");
        Ok(serde_json::from_value(
            self.request(Method::PATCH, &path, Some(json!({ "content": content })))
                .await?,
        )?)
    }

    pub async fn delete_message(&self, channel: Id, id: Id) -> Result<()> {
        let path = format!("/channels/{channel}/messages/{id}");
        self.request(Method::DELETE, &path, None).await?;
        Ok(())
    }

    pub async fn trigger_typing(&self, channel: Id) -> Result<()> {
        let path = format!("/channels/{channel}/typing");
        self.request(Method::POST, &path, None).await?;
        Ok(())
    }

    /// Add (`add = true`) or remove your reaction, or (`burst`) your Super
    /// Reaction, as Discord web asks: with where it was clicked
    /// (`location`, e.g. "Message Inline Button") and its type.
    pub async fn react(&self, channel: Id, message: Id, emoji: &ReactionEmoji, add: bool, burst: bool, location: &str) -> Result<()> {
        let (e, loc, kind) = (emoji.api_path(), url_encode(location), u8::from(burst));
        let path = if add {
            format!("/channels/{channel}/messages/{message}/reactions/{e}/@me?location={loc}&type={kind}")
        } else {
            format!("/channels/{channel}/messages/{message}/reactions/{e}/{kind}/@me?location={loc}&burst={burst}")
        };
        let method = if add { Method::PUT } else { Method::DELETE };
        self.request(method, &path, None).await?;
        Ok(())
    }

    /// End this session at Discord, the way its own client logs out: the token
    /// stops working everywhere. Nothing to do without a token.
    pub async fn logout(&self) -> Result<()> {
        // (A login Discord refused is over already.)
        if self.token().is_none() || self.login_refused() {
            return Ok(());
        }
        self.request(Method::POST, "/auth/logout", Some(json!({ "provider": null, "voip_provider": null }))).await?;
        Ok(())
    }
}

fn stored_attachment(index: usize, upload: &Upload, stored: &str) -> Value {
    let mut entry = json!({ "id": index.to_string(), "filename": upload.filename, "uploaded_filename": stored });
    if let Some(description) = &upload.description {
        entry["description"] = json!(description);
    }
    if upload.filename.starts_with("SPOILER_") {
        entry["is_spoiler"] = json!(true);
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dm_search_body_is_discord_webs() {
        let q = SearchQuery { content: "hi".into(), author_id: vec![Id(5)], channel_id: vec![Id(9)], pinned: Some(true), ..Default::default() };
        let body = q.to_dm_tabs_body();
        assert_eq!(body, json!({
            "channel_ids": ["9"],
            "tabs": { "messages": { "sort_by": "timestamp", "sort_order": "desc", "content": "hi", "author_id": ["5"], "pinned": true, "offset": 0, "limit": 25 } },
            "track_exact_total_hits": true,
        }));
        // Without in:, no channel_ids at all.
        assert!(SearchQuery::default().to_dm_tabs_body().get("channel_ids").is_none());
        // Discord web's Oldest, page 3.
        let q = SearchQuery { content: "hi".into(), sort: SearchSort::Oldest, offset: 50, ..Default::default() };
        assert_eq!(q.to_dm_tabs_body()["tabs"]["messages"], json!({ "sort_by": "timestamp", "sort_order": "asc", "content": "hi", "offset": 50, "limit": 25 }));
    }

    #[test]
    fn search_orders_and_pages_are_discord_webs() {
        let q = |sort, offset| SearchQuery { content: "crab".into(), sort, offset, ..Default::default() }.to_query_string();
        assert_eq!(q(SearchSort::Newest, 0), "content=crab&sort_by=timestamp&sort_order=desc&offset=0");
        assert_eq!(q(SearchSort::Oldest, 25), "content=crab&sort_by=timestamp&sort_order=asc&offset=25");
        assert_eq!(q(SearchSort::Relevant, 9975), "content=crab&sort_by=relevance&sort_order=desc&offset=9975");
    }

    #[test]
    fn search_hits_take_groups_or_messages() {
        let m = |id: u64, hit: bool| json!({"id": id.to_string(), "channel_id": "1", "content": "", "timestamp": "2026-12-14T00:00:00+00:00", "author": {"id": "2", "username": "a"}, "hit": hit});
        let (total, hits) = search_hits(&json!({"total_results": 3, "messages": [[m(7, false), m(8, true)], m(9, false)]}));
        assert_eq!(total, 3);
        assert_eq!(hits.iter().map(|h| h.id.0).collect::<Vec<_>>(), vec![8, 9]);
    }

    #[test]
    fn stored_attachments_include_only_supplied_metadata() {
        let mut file = Upload {
            filename: "cat.png".into(), description: None,
            data: UploadData::Disk("original.png".into()),
        };
        assert_eq!(stored_attachment(0, &file, "cloud/key"), json!({
            "id": "0", "filename": "cat.png", "uploaded_filename": "cloud/key"
        }));
        file.filename = "SPOILER_cat.png".into();
        file.description = Some("A sleeping cat".into());
        assert_eq!(stored_attachment(1, &file, "cloud/key"), json!({
            "id": "1", "filename": "SPOILER_cat.png", "uploaded_filename": "cloud/key",
            "description": "A sleeping cat", "is_spoiler": true
        }));
    }

    /// Requests carry what a browser adds to a page's own API calls, and the
    /// origin only on writes.
    #[test]
    fn requests_carry_a_browsers_headers() {
        let h = discord_headers();
        let get = |name: &str| h.get(name).and_then(|v| v.to_str().ok()).map(String::from);
        assert_eq!(get("sec-fetch-site").as_deref(), Some("same-origin"));
        assert_eq!(get("sec-fetch-mode").as_deref(), Some("cors"));
        assert_eq!(get("sec-fetch-dest").as_deref(), Some("empty"));
        assert!(get("origin").is_none());
        if cfg!(windows) {
            assert_eq!(get("sec-ch-ua-platform").as_deref(), Some("\"Windows\""));
            assert_eq!(get("sec-ch-ua-mobile").as_deref(), Some("?0"));
            assert!(get("sec-ch-ua").is_some_and(|v| v.contains("\"Google Chrome\";v=\"")));
            assert_eq!(get("priority").as_deref(), Some("u=1, i"));
        }
        assert!(sends_origin(&Method::POST) && sends_origin(&Method::PATCH) && sends_origin(&Method::DELETE));
        assert!(!sends_origin(&Method::GET) && !sends_origin(&Method::HEAD));
    }

    /// The login page may only reach Discord's API, over https and by name.
    #[test]
    fn the_login_page_reaches_only_discords_api() {
        assert!(api_url("https://discord.com/api/v9/auth/login").is_some());
        assert!(api_url("https://discord.com/api/v10/experiments?with_guild_experiments=true").is_some());
        for wrong in [
            "http://discord.com/api/v9/auth/login",
            "https://discord.com.evil.example/api/v9/auth/login",
            "https://evil.example/api/v9/auth/login",
            "https://discord.com:8443/api/v9/auth/login",
            "https://user@discord.com/api/v9/auth/login",
            "https://discord.com/api/auth/login",
            "https://discord.com/api/v/auth/login",
            "https://discord.com/apiv9/auth/login",
            "https://discord.com/login",
            "https://cdn.discordapp.com/api/v9/x",
            "not a url",
        ] {
            assert!(api_url(wrong).is_none(), "{wrong} was let through");
        }
    }

    /// The page says what its request is about; who sends it, from where and
    /// over what is RustCord's to say, as a browser's is the browser's.
    #[test]
    fn the_login_pages_headers_are_its_own_but_not_the_identity() {
        let _turn = crate::fingerprint::identity_turn();
        let page = PageRequest {
            method: "POST".into(),
            url: "https://discord.com/api/v9/auth/login".into(),
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("X-Fingerprint".into(), "123.abc".into()),
                ("X-Captcha-Key".into(), "answer".into()),
                ("X-Super-Properties".into(), "the page's".into()),
                ("X-Discord-Locale".into(), "de".into()),
                ("User-Agent".into(), "the page's".into()),
                ("Cookie".into(), "a=b".into()),
                ("Sec-Ch-Ua".into(), "the page's".into()),
                ("Accept-Language".into(), "xx".into()),
                ("Host".into(), "evil.example".into()),
                ("X-HTTP-Method-Override".into(), "DELETE".into()),
            ],
            body: Some("{}".into()),
            referrer: Some("https://discord.com/login".into()),
        };
        let h = page_headers(&page, discord_headers());
        let all = |name: &str| h.get_all(name).iter().map(|v| v.to_str().unwrap_or_default().to_string()).collect::<Vec<_>>();
        assert_eq!(all("content-type"), ["application/json"]);
        assert_eq!(all("x-fingerprint"), ["123.abc"]);
        assert_eq!(all("x-captcha-key"), ["answer"]);
        // The page's language is the one RustCord reports from then on anyway,
        // and it is sent once.
        assert_eq!(all("x-discord-locale"), ["de"]);
        assert_eq!(all("x-super-properties"), [crate::fingerprint::super_properties()]);
        assert_eq!(all("accept-language"), [crate::fingerprint::accept_language()]);
        assert_eq!(all("referer"), ["https://discord.com/login"]);
        for theirs in ["user-agent", "cookie", "host", "x-http-method-override"] {
            assert!(h.get(theirs).is_none(), "the page set {theirs}");
        }
        assert!(all("sec-ch-ua").iter().all(|v| v != "the page's"));

        // A text body without a type goes out as a browser types it; an
        // address elsewhere is no referer.
        let bare = PageRequest { headers: vec![], referrer: Some("https://evil.example/".into()), ..page };
        let h = page_headers(&bare, discord_headers());
        assert_eq!(h.get("content-type").and_then(|v| v.to_str().ok()), Some("text/plain;charset=UTF-8"));
        assert_eq!(h.get("referer").and_then(|v| v.to_str().ok()), Some("https://discord.com/channels/@me"));
        assert!(page_headers(&PageRequest { body: None, ..bare }, discord_headers()).get("content-type").is_none());
    }

    /// Paths in the log leave out what could tell an account or a code.
    #[test]
    fn logged_paths_name_no_ids_or_codes() {
        assert_eq!(path_shape("/api/v9/users/123456789012345678/profile?with_mutual_guilds=true"), "/api/v9/users/:id/profile");
        assert_eq!(path_shape("/api/v9/users/@me/remote-auth/login"), "/api/v9/users/@me/remote-auth/login");
        assert_eq!(path_shape("/api/v9/users/@me/settings-proto/1"), "/api/v9/users/@me/settings-proto/1");
        assert_eq!(path_shape("/api/v9/auth/verify/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), "/api/v9/auth/verify/…");
        assert_eq!(path_shape("/api/v9/invites/TgKP2PYwc8"), "/api/v9/invites/…");
        assert_eq!(path_shape("/api/v9/entitlements/gift-codes/Ab3dEf"), "/api/v9/entitlements/gift-codes/…");
        // Codes that look like route words.
        assert_eq!(path_shape("/api/v9/invites/friends123?with_counts=true"), "/api/v9/invites/…");
        assert_eq!(path_shape("/api/v9/guilds/templates/hangout"), "/api/v9/guilds/templates/…");
        assert_eq!(path_shape("/api/v9/channels/123456789012345678/invites"), "/api/v9/channels/:id/invites");
    }

    /// A sign-in's login is taken from Discord's answer, and nothing else is.
    #[test]
    fn the_login_is_read_from_sign_in_answers_only() {
        let answer = |status: u16, body: &str| PageAnswer { status, status_text: String::new(), headers: vec![], body: body.into(), base64: false };
        let signed_in = answer(200, r#"{"user_id":"1","token":"mfa.aaaaaaaaaaaaaaaaaaaa","user_settings":{"locale":"pt-BR","theme":"dark"},"required_actions":["UPDATE_PASSWORD","<b>"]}"#);
        let login = signed_in.login("https://discord.com/api/v9/auth/login").unwrap();
        assert_eq!(login.token, "mfa.aaaaaaaaaaaaaaaaaaaa");
        assert_eq!(login.locale.as_deref(), Some("pt-BR"));
        assert_eq!(login.required_actions, ["UPDATE_PASSWORD"]);
        assert!(signed_in.login("https://discord.com/api/v9/auth/mfa/totp").is_some());
        // Not a sign-in, not a success, or no login in it.
        assert!(signed_in.login("https://discord.com/api/v9/users/@me").is_none());
        assert!(signed_in.login("https://evil.example/api/v9/auth/login").is_none());
        assert!(answer(400, r#"{"token":"mfa.aaaaaaaaaaaaaaaaaaaa"}"#).login("https://discord.com/api/v9/auth/login").is_none());
        assert!(answer(200, r#"{"suspended_user_token":"aaaaaaaaaaaaaaaaaaaaaa"}"#).login("https://discord.com/api/v9/auth/login").is_none());
        assert!(answer(200, r#"{"encrypted_token":"aaaaaaaaaaaaaaaaaaaaaa"}"#).login("https://discord.com/api/v9/users/@me/remote-auth/login").is_none());
        assert!(answer(200, r#"{"mfa":true,"ticket":"t"}"#).login("https://discord.com/api/v9/auth/login").is_none());
        assert!(answer(200, r#"{"token":"short"}"#).login("https://discord.com/api/v9/auth/login").is_none());
    }

    /// What the page gets of a sign-in route's answer never holds a login.
    #[test]
    fn a_login_in_an_answer_that_doesnt_sign_in_is_taken_out() {
        let answer = |status: u16, body: &str| PageAnswer { status, status_text: String::new(), headers: vec![], body: body.into(), base64: false };
        let login = "https://discord.com/api/v9/auth/login";
        let refused = answer(400, r#"{"message":"x","token":"aaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#).for_page(login);
        let body: Value = serde_json::from_str(&refused.body).unwrap();
        assert_eq!(body, json!({ "message": "x" }));
        // Nothing else changes: other routes, and answers without one.
        let captcha = r#"{"captcha_key":["captcha-required"],"captcha_rqtoken":"r"}"#;
        assert_eq!(answer(400, captcha).for_page(login).body, captcha);
        let elsewhere = r#"{"token":"aaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
        assert_eq!(answer(200, elsewhere).for_page("https://discord.com/api/v9/experiments").body, elsewhere);
        // Read as a browser reads it: past a byte order mark.
        let marked = answer(200, "\u{feff}{\"token\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}");
        assert_eq!(marked.login(login).map(|l| l.token).as_deref(), Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        assert_eq!(answer(401, "\u{feff}{\"token\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"code\":0}").for_page(login).body, r#"{"code":0}"#);
        // What can't be read can't be checked: it reaches the page empty.
        let unreadable = answer(503, "<html>token aaaaaaaaaaaaaaaaaaaaaaaaaaaa</html>").for_page(login);
        assert_eq!((unreadable.status, unreadable.body.as_str()), (503, ""));
        let mut binary = answer(200, "AAEC");
        binary.base64 = true;
        let binary = binary.for_page(login);
        assert!(binary.body.is_empty() && !binary.base64);
        assert_eq!(answer(204, "").for_page(login).body, "");
    }

    /// The page has no login of its own to send, and RustCord's is never added.
    #[tokio::test]
    async fn a_page_request_with_a_login_is_refused() {
        let req = PageRequest {
            method: "GET".into(),
            url: "https://discord.com/api/v9/users/@me".into(),
            headers: vec![("authorization".into(), "someone's".into())],
            body: None,
            referrer: None,
        };
        assert!(page_request(&req).await.unwrap_err().to_string().contains("login of its own"));
        let elsewhere = PageRequest { url: "https://example.com/api/v9/users/@me".into(), headers: vec![], ..req };
        assert!(page_request(&elsewhere).await.is_err());
    }

    /// A token Discord replaced reaches the copies tasks already hold.
    #[test]
    fn replaced_token_reaches_every_copy() {
        let http = Http::new(Some("old".into()));
        let held = http.clone();
        http.set_token("new".into());
        assert_eq!(held.token().as_deref(), Some("new"));
        // Another session's client keeps its own.
        assert_eq!(Http::new(Some("other".into())).token().as_deref(), Some("other"));
    }

    /// Discord's plain 401 ends the login once the session is up, and from
    /// then on nothing is sent with it (#153).
    #[test]
    fn a_refused_login_is_not_used_again() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let http = Http::new(Some("tok".into()));
        let told = std::sync::Arc::new(AtomicU32::new(0));
        let count = told.clone();
        http.on_login_refused(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        // Before READY: a retired token READY may be replacing. Not acted on.
        let (sent, live) = http.authorization().unwrap();
        http.refused_with(sent.as_deref(), live);
        assert!(!http.login_refused());
        // Sent with a token that has since been replaced: not this login's.
        http.set_session_live(true);
        http.refused_with(Some("older"), true);
        assert!(!http.login_refused());
        // Sent with this login while the session was up: it's over, once.
        let (sent, live) = http.clone().authorization().unwrap();
        http.refused_with(sent.as_deref(), live);
        http.refused_with(sent.as_deref(), live);
        assert!(http.login_refused() && http.clone().login_refused());
        assert_eq!(told.load(Ordering::Relaxed), 1);
        let e = http.authorization().unwrap_err();
        assert_eq!(e.downcast_ref::<ApiError>().map(|a| (a.status, a.code)), Some((401, Some(0))));
        // Only the plain 401 counts: a 2FA prompt leaves the login alone.
        assert!(is_dead_login(StatusCode::UNAUTHORIZED, Some(0)));
        assert!(!is_dead_login(StatusCode::UNAUTHORIZED, Some(60003)) && !is_dead_login(StatusCode::UNAUTHORIZED, None));
        assert!(!is_dead_login(StatusCode::FORBIDDEN, Some(0)));
    }

    /// The request Discord web made for `hello has:forward has:sound
    /// before:2026-12-01 after:2026-11-01 during:2026-11-15 pinned:false
    /// authorType:bot` (2026-12-04).
    #[test]
    fn a_search_asks_like_discord_web() {
        let q = SearchQuery {
            content: "hello".into(),
            has: vec!["snapshot".into(), "sound".into()],
            max_id: Some(Id(1571676173107200000)),
            min_id: Some(Id(1571313785241600000)),
            pinned: Some(false),
            author_type: vec!["bot".into()],
            ..Default::default()
        };
        assert_eq!(
            q.to_query_string(),
            "content=hello&has=snapshot&has=sound&max_id=1571676173107200000&min_id=1571313785241600000&pinned=false&author_type=bot&sort_by=timestamp&sort_order=desc&offset=0"
        );
    }

    /// Discord web's GIF picker requests (2026-12-06), apart from the clip
    /// format (`webm` there).
    #[test]
    fn gif_requests_ask_like_discord_web() {
        assert_eq!(gif_path(GifList::FirstPage, "en-US"), "/gifs/trending?locale=en-US&media_format=mp4");
        assert_eq!(gif_path(GifList::Trending, "en-GB"), "/gifs/trending-gifs?media_format=mp4&locale=en-GB");
        assert_eq!(gif_path(GifList::Search("hello"), "en-US"), "/gifs/search?q=hello&media_format=mp4&locale=en-US");
        // What web put on the wire for `it's ok!*()~é`.
        let path = gif_path(GifList::Search("it's ok!*()~é"), "en-US");
        let url = reqwest::Url::parse(&format!("{API_BASE}{path}")).unwrap();
        assert_eq!(url.query(), Some("q=it%27s%20ok!*()~%C3%A9&media_format=mp4&locale=en-US"));
    }

    /// A file from disk goes out whole, with the length given up front
    /// (storage upload links want Content-Length, not chunks).
    #[test]
    fn a_file_on_disk_is_sent_whole_with_its_length() {
        use std::io::{Read, Write};
        let data: Vec<u8> = (0..700_000u32).map(|i| (i * 31 % 251) as u8).collect();
        let path = std::env::temp_dir().join(format!("rustcord-upload-test-{}.bin", std::process::id()));
        std::fs::write(&path, &data).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 65536];
            let body_at = loop {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
            };
            let head = String::from_utf8_lossy(&got[..body_at]).to_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length: ")).unwrap().trim().parse().unwrap();
            while got.len() < body_at + len {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").unwrap();
            (head, got[body_at..].to_vec())
        });
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let status = rt.block_on(async {
            reqwest::Client::new()
                .put(format!("http://127.0.0.1:{port}/upload"))
                .header("Content-Length", data.len().to_string())
                .body(file_body(path.clone()))
                .send()
                .await
                .unwrap()
                .status()
        });
        let (head, body) = server.join().unwrap();
        std::fs::remove_file(&path).ok();
        assert!(status.is_success());
        assert!(!head.contains("transfer-encoding"), "sent in chunks: {head}");
        assert!(body == data, "the file arrived changed");
    }

    #[test]
    fn invite_codes_from_what_people_paste() {
        assert_eq!(invite_code("hTKzmak").as_deref(), Some("hTKzmak"));
        assert_eq!(invite_code(" https://discord.gg/hTKzmak ").as_deref(), Some("hTKzmak"));
        assert_eq!(invite_code("https://discord.com/invite/wumpus-friends?event=1").as_deref(), Some("wumpus-friends"));
        assert_eq!(invite_code("discord.gg/abc/").as_deref(), Some("abc"));
        assert_eq!(invite_code("../../users/@me"), None);
        assert_eq!(invite_code(""), None);
    }

    #[test]
    fn logged_paths_have_no_query() {
        assert_eq!(log_path("/guilds/1/messages/search?content=private%20words"), "/guilds/1/messages/search");
        assert_eq!(log_path("/users/@me"), "/users/@me");
    }

    #[test]
    fn leave_group_path_formats_silent_flag() {
        assert_eq!(leave_group_path(Id(42), false), "/channels/42?silent=false");
        assert_eq!(leave_group_path(Id(42), true), "/channels/42?silent=true");
    }

    #[test]
    fn invite_lookups_are_web_shaped() {
        assert_eq!(invite_lookup_path("rust", None, None, None).as_deref(), Some("/invites/rust?with_counts=true&with_expiration=true&with_permissions=true"));
        assert_eq!(
            invite_lookup_path("a-B9", Some(Id(1)), Some(Id(2)), Some(Id(3))).as_deref(),
            Some("/invites/a-B9?with_counts=true&with_expiration=true&guild_scheduled_event_id=1&target_channel_id=2&target_message_id=3&with_permissions=true")
        );
        assert_eq!(invite_lookup_path("../users/@me", None, None, None), None);
        assert_eq!(invite_lookup_path("", None, None, None), None);
    }

    #[test]
    fn ordered_json_keeps_the_order() {
        let s = ordered_json(&[("location", json!("Invite Button Embed")), ("location_guild_id", Value::Null), ("location_channel_id", json!("5")), ("location_channel_type", json!(1))]);
        assert_eq!(s, r#"{"location":"Invite Button Embed","location_guild_id":null,"location_channel_id":"5","location_channel_type":1}"#);
        assert_eq!(ordered_json(&[]), "{}");
    }

    #[test]
    fn api_errors_keep_their_text_and_code() {
        let e: anyhow::Error = ApiError { status: 400, code: Some(STRANGER_REQUEST_NEEDS_CONFIRMATION), message: "Confirm it".into() }.into();
        assert_eq!(ApiError::code_of(&e), Some(80013));
        assert_eq!(format!("{e:#}"), "Discord returned 400: Confirm it");
        // Through added context too.
        let e = e.context("adding a friend");
        assert_eq!(ApiError::code_of(&e), Some(80013));
        assert_eq!(ApiError::code_of(&anyhow!("couldn't reach Discord")), None);
    }
}

/// One page of a channel's pins (see [`Http::pins`]).
#[derive(Debug, Clone, Default)]
pub struct PinsPage {
    pub messages: Vec<Message>,
    /// The page's last pin time: where the next page starts.
    pub last_pinned_at: Option<String>,
    pub has_more: bool,
}

/// Discord's `pinned_at` (`2026-12-14T18:48:00.123456+00:00`) as JavaScript's
/// `Date.toISOString()` writes it, which is how Discord web sends `before`:
/// milliseconds and a `Z`. Other shapes are kept as they are.
fn js_iso(ts: &str) -> String {
    let Some(base) = ts.strip_suffix("+00:00").or_else(|| ts.strip_suffix('Z')) else { return ts.to_string() };
    let (secs, frac) = base.split_once('.').unwrap_or((base, ""));
    let ms: String = frac.chars().chain(std::iter::repeat('0')).take(3).collect();
    format!("{secs}.{ms}Z")
}

#[test]
fn pin_times_read_like_javascript() {
    assert_eq!(js_iso("2026-12-14T18:48:00.123456+00:00"), "2026-12-14T18:48:00.123Z");
    assert_eq!(js_iso("2026-12-14T18:48:00+00:00"), "2026-12-14T18:48:00.000Z");
    assert_eq!(js_iso("2026-12-14T18:48:00.5Z"), "2026-12-14T18:48:00.500Z");
    assert_eq!(js_iso("2026-12-14T19:48:00+01:00"), "2026-12-14T19:48:00+01:00");
}

