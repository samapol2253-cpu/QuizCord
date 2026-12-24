//! Client identity presented to Discord over REST and the gateway.
//!
//! Adapted from Serein (crates/client-core/src/fingerprint.rs),
//! Copyright (c) Serein contributors, MIT OR Apache-2.0.
//!
//! Discord's anti-spam classifies user sessions by their client fingerprint. A
//! custom user agent with no super-properties reads as an automated tool and can
//! get the account restricted, so RustCord presents the same browser-shaped
//! identity as Discord's web client, consistently on every transport. Nothing
//! here carries account data, and of the PC only what a browser tells every
//! site: its language and time zone (see below).
//!
//! What this is not: a disguise. It names the client the way the web client
//! names itself and nothing more. The web client's integrity fields
//! (`has_client_mods`, `launch_signature`, its launch ID) and its telemetry
//! (the analytics `client_heartbeat_session_id`, and `client_app_state`:
//! whether the window is focused) are deliberately not imitated. Keep it that
//! way: the values below are read from the live web client, never invented.
//!
//! What a browser adds to every request on its own is sent too, because
//! requests without it read as a script borrowing a browser's name: the
//! client hints ([`client_hints`], which only restate the user agent's
//! browser and version), the fetch metadata of a page calling its own API,
//! and HTTP/2, which browsers use wherever the server offers it.
//!
//! So is the connection itself, for Discord's API: the TLS handshake and
//! HTTP/2 settings of the browser named ([`browser_emulation`]). Fresh logins
//! were ended about half a second after RustCord's first API request, even
//! with all of the above (#153, #301), while the connection was still the
//! system's (SChannel on Windows, OpenSSL on Linux) under a Chrome user agent:
//! the one thing left that a browser's requests never look like. (The
//! maintainer's decision, 2026-12-10; until then the connection was left as
//! the system makes it.)
//!
//! A stale identity stands out too: Discord ships a new web build every day
//! or two, and a client still claiming last month's build is a custom one.
//! So the build number is looked up from discord.com now and then
//! ([`fetch_client_build_number`], kept between runs by the app), and on
//! Windows the Chrome version follows the PC's own WebView2, which updates
//! along with Chrome. The constants below are only the floor.
//!
//! Language and time zone are the PC's, as a browser on it reports them
//! ([`set_languages`], [`set_timezone`]), because Discord's own login page
//! sends exactly those. A login that says pt-BR and America/Sao_Paulo at
//! sign-in and en-US and UTC a second later looks like a login changing
//! hands, and Discord ended such logins at once on every non-English PC that
//! reported it (#153). Until the app sets them: en-US, no zone.
//!
//! The login itself comes from RustCord's own connection: what Discord's
//! login page asks of the API, RustCord asks for it, with this identity
//! ([`crate::http::page_request`]). Before that, the page's browser engine
//! signed in and RustCord used the login a second later: another connection,
//! other cookies, and in the properties another browser (the page's code
//! names its engine: "Edge" in WebView2, "Safari" in WebKitGTK). Fresh
//! logins kept being ended right after the hand-over (#153), while saved
//! ones, never handed over, never were. Now one connection, with one cookie
//! jar kept in memory as a browser tab keeps it, signs in and then uses the
//! login, and [`properties`] are written in the web client's order.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::RwLock;

/// Chrome version advertised on Windows and Linux when the PC's own isn't
/// known (stable on 2026-11-22).
const CHROME_MAJOR: u32 = 156;
/// Safari version advertised on macOS (and whose handshake
/// [`browser_emulation`] uses there: change both together).
const SAFARI_VERSION: &str = "18.5";
/// Build number of the official web client when no newer one has been
/// looked up (the stable web client's on 2026-12-15).
pub const CLIENT_BUILD_NUMBER: u64 = 695_694;
/// What IDENTIFY says this client can read (`capabilities`), as the web
/// client sends it (2026-11-27). What each bit asks for, and what RustCord
/// does with it, is listed in [`crate::gateway`].
pub const CAPABILITIES: u64 = 1_767_421;
/// `X-Debug-Options`: the web client's developer options that are on, and
/// out of the box that is only the bug reporter (2026-12-03).
pub const DEBUG_OPTIONS: &str = "bugReporterEnabled";

/// Newer values found at startup (0: use the constants).
static LIVE_CHROME: AtomicU32 = AtomicU32::new(0);
static LIVE_BUILD: AtomicU64 = AtomicU64::new(0);

/// The browser's `navigator.languages` (empty: en-US, en) and its time zone
/// (`Intl.DateTimeFormat().resolvedOptions().timeZone`).
static LANGUAGES: RwLock<Vec<String>> = RwLock::new(Vec::new());
static ZONE: RwLock<Option<String>> = RwLock::new(None);

/// Discord's interface languages, in the order of web's language list (its
/// `languages.json`, 2026-12-06): the order decides "es-MX" → es-419.
const DISCORD_LOCALES: &[&str] = &[
    "en-US", "en-GB", "zh-CN", "zh-TW", "cs", "da", "nl", "fr", "de", "el", "hu", "it", "ja", "ko", "pl", "pt-BR", "ru", "es-419", "es-ES", "sv-SE", "tr", "bg", "uk", "fi", "no",
    "hr", "ro", "lt", "th", "vi", "hi",
];

/// A language tag as browsers write them ("pt-BR", "zh-Hant-TW", "es-419").
fn language_tag(tag: &str) -> bool {
    (2..=35).contains(&tag.len()) && tag.split('-').all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Use the browser's languages, most wanted first (`navigator.languages`).
/// Anything that isn't a list of language tags is ignored. Call before the
/// session's first request: the identity must not change mid-session.
pub fn set_languages(languages: &[String]) -> bool {
    let ok = !languages.is_empty() && languages.len() <= 16 && languages.iter().all(|l| language_tag(l));
    if ok {
        *LANGUAGES.write().unwrap_or_else(std::sync::PoisonError::into_inner) = languages.to_vec();
    }
    ok
}

pub fn languages() -> Vec<String> {
    let l = LANGUAGES.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.is_empty() {
        vec!["en-US".into(), "en".into()]
    } else {
        l.clone()
    }
}

/// `system_locale`: web's `navigator.languages[0]`.
pub fn system_locale() -> String {
    languages().swap_remove(0)
}

/// The `Accept-Language` a Chromium browser sends for [`languages`]:
/// "pt-BR,pt;q=0.9,en-US;q=0.8,en;q=0.7".
pub fn accept_language() -> String {
    languages()
        .iter()
        .enumerate()
        .map(|(i, l)| if i == 0 { l.clone() } else { format!("{l};q=0.{}", 10usize.saturating_sub(i).max(1)) })
        .collect::<Vec<_>>()
        .join(",")
}

/// Use the PC's time zone, an IANA name ("America/Sao_Paulo").
pub fn set_timezone(zone: &str) -> bool {
    let ok = (1..=64).contains(&zone.len()) && zone.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_-+".contains(&b));
    if ok {
        *ZONE.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(zone.to_owned());
    }
    ok
}

/// `X-Discord-Timezone`; web leaves the header out when it has no zone.
pub fn timezone() -> Option<String> {
    ZONE.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// `X-Discord-Locale` until the account's own language is known: the
/// Discord language web picks for the browser's (its `getLocale` match:
/// the tag itself, its language, "es" → es-ES, "nb"/"nn" → no, Traditional
/// Chinese → zh-TW, else the first with the same language; en-US failing all).
pub fn discord_locale() -> &'static str {
    discord_locale_for(&system_locale())
}

fn discord_locale_for(tag: &str) -> &'static str {
    let known = |t: &str| DISCORD_LOCALES.iter().copied().find(|l| l.eq_ignore_ascii_case(t));
    let parts: Vec<&str> = tag.split('-').collect();
    let alias = match (parts.len(), parts[0]) {
        (1, "es") => Some("es-ES"),
        (1, "nb" | "nn") => Some("no"),
        _ => None,
    };
    known(tag)
        .or_else(|| known(parts[0]))
        .or_else(|| alias.and_then(known))
        .or_else(|| (parts[0] == "zh" && parts.get(1) == Some(&"Hant")).then_some("zh-TW"))
        .or_else(|| DISCORD_LOCALES.iter().copied().find(|l| l.split('-').next() == Some(parts[0])))
        .unwrap_or("en-US")
}

/// Use the Chromium version this PC has (`158.0.4370.33`, WebView2's on
/// Windows) when it's newer than [`CHROME_MAJOR`]. Call at startup, before
/// the first request: the identity must not change mid-session.
pub fn set_chrome_version(version: &str) {
    let major = version.split('.').next().and_then(|m| m.parse::<u32>().ok()).unwrap_or(0);
    // A major version every 4 weeks; anything far ahead is garbage.
    if major > CHROME_MAJOR && major < CHROME_MAJOR + 40 {
        LIVE_CHROME.store(major, Ordering::Relaxed);
    }
}

/// Use a newer web client build number (see [`fetch_client_build_number`]).
/// Call at startup, before the first request.
pub fn set_client_build_number(build: u64) {
    if plausible_build(build) {
        LIVE_BUILD.store(build, Ordering::Relaxed);
    }
}

/// A build web could be on: the built-in one (web hasn't moved on since this
/// release) or a newer one, within reason.
fn plausible_build(build: u64) -> bool {
    build >= CLIENT_BUILD_NUMBER && build < CLIENT_BUILD_NUMBER + 1_000_000
}

pub fn client_build_number() -> u64 {
    CLIENT_BUILD_NUMBER.max(LIVE_BUILD.load(Ordering::Relaxed))
}

fn chrome_major() -> u32 {
    CHROME_MAJOR.max(LIVE_CHROME.load(Ordering::Relaxed))
}

pub fn os_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "Mac OS X",
        "windows" => "Windows",
        _ => "Linux",
    }
}

fn platform_token() -> &'static str {
    match std::env::consts::OS {
        "macos" => "Macintosh; Intel Mac OS X 10_15_7",
        "windows" => "Windows NT 10.0; Win64; x64",
        _ => "X11; Linux x86_64",
    }
}

/// The OS version as the web client reads it out of the user agent.
fn os_version() -> &'static str {
    match std::env::consts::OS {
        "macos" => "10.15.7",
        "windows" => "10",
        _ => "",
    }
}

pub fn browser() -> &'static str {
    if cfg!(target_os = "macos") {
        "Safari"
    } else {
        "Chrome"
    }
}

pub fn browser_version() -> String {
    if cfg!(target_os = "macos") {
        SAFARI_VERSION.to_owned()
    } else {
        format!("{}.0.0.0", chrome_major())
    }
}

/// `User-Agent` shared by REST and the login webview.
pub fn user_agent() -> String {
    if cfg!(target_os = "macos") {
        format!(
            "Mozilla/5.0 ({}) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{SAFARI_VERSION} Safari/605.1.15",
            platform_token()
        )
    } else {
        format!(
            "Mozilla/5.0 ({}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{} Safari/537.36",
            platform_token(),
            browser_version()
        )
    }
}

/// The client hints Chrome attaches to every request (`Sec-CH-UA`,
/// `-Mobile`, `-Platform`), for the version [`user_agent`] names. None on
/// macOS, where RustCord says it is Safari, which sends none.
pub fn client_hints() -> Option<[(&'static str, String); 3]> {
    if cfg!(target_os = "macos") {
        return None;
    }
    let platform = match std::env::consts::OS {
        "windows" => "\"Windows\"",
        _ => "\"Linux\"",
    };
    Some([("sec-ch-ua", chrome_brands(chrome_major())), ("sec-ch-ua-mobile", "?0".into()), ("sec-ch-ua-platform", platform.into())])
}

/// `Sec-CH-UA` for Chrome `major`, as Chromium builds it
/// (components/embedder_support/user_agent_utils.cc): Chromium, Google Chrome
/// and a made-up "GREASE" brand, whose name, version and place in the list
/// all follow from the major version.
fn chrome_brands(major: u32) -> String {
    const CHARS: [&str; 11] = [" ", "(", ":", "-", ".", "/", ")", ";", "=", "?", "_"];
    const VERSIONS: [&str; 3] = ["8", "99", "24"];
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let seed = major as usize;
    let grease = format!("\"Not{}A{}Brand\";v=\"{}\"", CHARS[seed % 11], CHARS[(seed + 1) % 11], VERSIONS[seed % 3]);
    let order = ORDERS[seed % 6];
    let mut brands = [String::new(), String::new(), String::new()];
    brands[order[0]] = grease;
    brands[order[1]] = format!("\"Chromium\";v=\"{major}\"");
    brands[order[2]] = format!("\"Google Chrome\";v=\"{major}\"");
    brands.join(", ")
}

/// Gateway `identify.d.properties`, and the decoded `X-Super-Properties`.
///
/// The fields are written in the web client's order, the order its code
/// builds the object in (the device, the browser, where the page was opened
/// from, then the build). JSON keys sorted any other way, as a map would
/// write them, make a header no web client sends.
#[derive(serde::Serialize, Debug, Clone, PartialEq)]
pub struct Properties {
    os: &'static str,
    browser: &'static str,
    device: &'static str,
    device_model_name: &'static str,
    system_locale: String,
    browser_user_agent: String,
    browser_version: String,
    os_version: &'static str,
    referrer: &'static str,
    referring_domain: &'static str,
    referrer_current: &'static str,
    referring_domain_current: &'static str,
    release_channel: &'static str,
    client_build_number: u64,
    client_event_source: Option<&'static str>,
}

/// The identity as it is now (see [`Properties`]).
pub fn properties() -> Properties {
    Properties {
        os: os_name(),
        browser: browser(),
        device: "",
        device_model_name: "",
        system_locale: system_locale(),
        browser_user_agent: user_agent(),
        browser_version: browser_version(),
        os_version: os_version(),
        referrer: "",
        referring_domain: "",
        referrer_current: "",
        referring_domain_current: "",
        release_channel: "stable",
        client_build_number: client_build_number(),
        client_event_source: None,
    }
}

/// `X-Super-Properties` header value: standard base64 of [`properties`].
pub fn super_properties() -> String {
    STANDARD.encode(serde_json::to_string(&properties()).unwrap_or_default())
}

/// The `Accept-Encoding` of the browser [`user_agent`] names: Safari has no
/// zstd.
pub fn accept_encoding() -> &'static str {
    if cfg!(target_os = "macos") {
        "gzip, deflate, br"
    } else {
        "gzip, deflate, br, zstd"
    }
}

/// Headers a browser sends when it opens the gateway's WebSocket from
/// discord.com (besides the handshake's own).
pub fn websocket_headers() -> [(&'static str, String); 6] {
    [
        ("Pragma", "no-cache".into()),
        ("Cache-Control", "no-cache".into()),
        ("User-Agent", user_agent()),
        ("Origin", "https://discord.com".into()),
        ("Accept-Encoding", accept_encoding().into()),
        ("Accept-Language", accept_language()),
    ]
}

/// The order and spelling of the gateway handshake's headers, as Chrome
/// writes them over HTTP/1.1, the handshake's own included. Cloudflare in
/// front of the gateway answers 403 to a handshake from origin discord.com
/// whose headers come in another order (Host last, as the HTTP library
/// writes them by default), whatever the TLS handshake.
pub const WEBSOCKET_HEADER_ORDER: [&str; 11] = [
    "Host",
    "Connection",
    "Pragma",
    "Cache-Control",
    "User-Agent",
    "Upgrade",
    "Origin",
    "Sec-WebSocket-Version",
    "Accept-Encoding",
    "Accept-Language",
    "Sec-WebSocket-Key",
];

/// The TLS handshake and HTTP/2 settings of the browser [`user_agent`]
/// names, for connections to discord.com: Chrome's on Windows and Linux,
/// Safari's on macOS. The profile's own headers are left out: RustCord sends
/// the web client's, with the version it names.
///
/// Chrome 131 avoids `alps_use_new_codepoint(true)` (introduced in Chrome 132+
/// profiles in wreq-util), which Discord's edge currently rejects with 403
/// (`code: 40333`, "internal network error") over HTTP/2. It keeps the same
/// curves (`X25519MLKEM768`), ECH grease, PSK, extension permutation and H2
/// settings as the newer Chrome profiles.
pub(crate) fn browser_emulation() -> wreq_util::Emulation {
    use wreq_util::{Emulation, Platform, Profile};
    let (profile, platform) = if cfg!(target_os = "macos") {
        (Profile::Safari18_5, Platform::MacOS)
    } else if cfg!(target_os = "linux") {
        (Profile::Chrome131, Platform::Linux)
    } else {
        (Profile::Chrome131, Platform::Windows)
    };
    Emulation::builder().profile(profile).platform(platform).headers(false).build()
}

/// The current stable web client's build number, read the way a browser
/// loading Discord gets it: the app page names its scripts, and the small
/// error-reporting one carries the build number. No token, nothing about
/// the account; about 80 KB. On the run's one connection to discord.com, as
/// a browser loads the page in the tab it then uses.
pub async fn fetch_client_build_number() -> anyhow::Result<u64> {
    let client = crate::http::discord_client();
    let get = |url: String| {
        let req = client
            .get(url)
            .header("user-agent", user_agent())
            .header("accept-language", accept_language())
            .timeout(std::time::Duration::from_secs(20));
        async move { anyhow::Ok(req.send().await?.error_for_status()?.text().await?) }
    };
    let html = get("https://discord.com/app".into()).await?;
    let script = asset_path(&html, "sentry.").ok_or_else(|| anyhow::anyhow!("the app page names no build-info script"))?;
    let js = get(format!("https://discord.com{script}")).await?;
    build_number_in(&js).filter(|b| plausible_build(*b)).ok_or_else(|| anyhow::anyhow!("no build number in {script}"))
}

/// `/assets/<prefix><hash>.js` as the app page names it.
fn asset_path<'a>(html: &'a str, prefix: &str) -> Option<&'a str> {
    let start = html.find(&format!("\"/assets/{prefix}"))? + 1;
    let len = html[start..].find('"')?;
    let path = &html[start..start + len];
    let clean = path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b));
    (clean && path.ends_with(".js")).then_some(path)
}

/// The number in `"buildNumber","681625"`.
fn build_number_in(js: &str) -> Option<u64> {
    const KEY: &str = "\"buildNumber\",\"";
    let start = js.find(KEY)? + KEY.len();
    let len = js[start..].find('"')?;
    js[start..start + len].parse().ok()
}

/// The identity's languages and zone are process-wide, and tests run in
/// parallel: those that change them or compare two snapshots of the
/// identity (here and in other modules) take turns.
#[cfg(test)]
pub(crate) fn identity_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_connection_is_the_named_browsers() {
        // browser_emulation picks wreq-util's Safari 18.5 profile on macOS.
        assert_eq!(SAFARI_VERSION, "18.5", "browser_emulation's Safari profile names another version");
    }

    #[test]
    fn the_gateway_handshake_has_every_header_in_the_browsers_order() {
        // A header left out of the order would be written after Host and the
        // rest, in the library's own place.
        assert_eq!(WEBSOCKET_HEADER_ORDER[0], "Host");
        for (name, _) in websocket_headers() {
            assert!(WEBSOCKET_HEADER_ORDER.contains(&name), "{name} has no place in the handshake's order");
        }
    }

    #[test]
    fn the_identity_is_consistent_with_itself() {
        let _turn = identity_turn();
        let p = serde_json::to_value(properties()).unwrap();
        // One user agent everywhere, and the version in it is the version claimed.
        assert_eq!(p["browser_user_agent"], user_agent());
        assert!(user_agent().contains(&browser_version()));
        assert_eq!(p["client_build_number"], client_build_number());
        // The header is the same object, base64.
        let decoded: serde_json::Value = serde_json::from_slice(&STANDARD.decode(super_properties()).unwrap()).unwrap();
        assert_eq!(decoded, p);
        // Integrity fields are the web client's to send, not RustCord's to make up.
        for forged in ["has_client_mods", "launch_signature", "client_launch_id"] {
            assert!(p.get(forged).is_none(), "{forged}");
        }
    }

    #[test]
    fn the_properties_are_written_in_the_web_clients_order() {
        let _turn = identity_turn();
        let header = String::from_utf8(STANDARD.decode(super_properties()).unwrap()).unwrap();
        // The order web's code builds them in (web build 693686, 2026-12-13).
        let order = [
            "os", "browser", "device", "device_model_name", "system_locale", "browser_user_agent", "browser_version", "os_version", "referrer", "referring_domain",
            "referrer_current", "referring_domain_current", "release_channel", "client_build_number", "client_event_source",
        ];
        let at: Vec<usize> = order.iter().map(|k| header.find(&format!("\"{k}\":")).unwrap_or_else(|| panic!("{k} missing"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{header}");
        assert!(header.starts_with("{\"os\":") && header.ends_with("\"client_event_source\":null}"));
    }

    #[test]
    fn the_build_number_is_read_from_the_app_page() {
        let html = r#"<script src="/assets/fast-connect.2acbe61f.js"></script><script defer src="/assets/sentry.f0c1db4720a1a128.js"></script>"#;
        assert_eq!(asset_path(html, "sentry."), Some("/assets/sentry.f0c1db4720a1a128.js"));
        assert_eq!(asset_path(r#"src="/assets/sentry.x.js?a=<b>""#, "sentry."), None);
        let js = r#"allowUrls:[/discord\.com/,/betterdiscord:\/\//]}),a.NA("buildNumber","685495"),a.NA("builtAt",String("1796285950288"#;
        assert_eq!(build_number_in(js), Some(685_495));
        assert!(plausible_build(CLIENT_BUILD_NUMBER) && plausible_build(CLIENT_BUILD_NUMBER + 1));
        assert!(!plausible_build(CLIENT_BUILD_NUMBER - 1) && !plausible_build(1) && !plausible_build(u64::MAX));
    }

    #[test]
    fn only_newer_versions_are_taken() {
        set_chrome_version("12.0.1");
        set_chrome_version("not a version");
        assert_eq!(chrome_major(), CHROME_MAJOR);
        set_client_build_number(5);
        assert_eq!(client_build_number(), CLIENT_BUILD_NUMBER);
    }

    #[test]
    fn language_and_zone_are_the_browsers() {
        let _turn = identity_turn();
        // Until the app sets them: en-US, and no zone (as web without one).
        assert_eq!(accept_language(), "en-US,en;q=0.9");
        assert_eq!((discord_locale(), timezone()), ("en-US", None));
        assert!(!set_languages(&[]) && !set_languages(&["pt BR".into()]) && !set_timezone("Europe/../x y"));
        let langs: Vec<String> = ["pt-BR", "pt", "en-US", "en"].map(String::from).to_vec();
        assert!(set_languages(&langs) && set_timezone("America/Sao_Paulo"));
        assert_eq!(accept_language(), "pt-BR,pt;q=0.9,en-US;q=0.8,en;q=0.7");
        assert_eq!(properties().system_locale, "pt-BR");
        assert_eq!((discord_locale(), timezone().as_deref()), ("pt-BR", Some("America/Sao_Paulo")));
        // Back to the defaults for the other tests.
        LANGUAGES.write().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        *ZONE.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    #[test]
    fn discord_language_is_picked_like_web() {
        for (tag, want) in [
            ("pt-BR", "pt-BR"),
            ("fr-FR", "fr"),
            ("ru", "ru"),
            ("es-MX", "es-419"),
            ("es", "es-ES"),
            ("pt-PT", "pt-BR"),
            ("en-AU", "en-US"),
            ("en-GB", "en-GB"),
            ("nb", "no"),
            ("zh-Hant-HK", "zh-TW"),
            ("zh-HK", "zh-CN"),
            ("he", "en-US"),
        ] {
            assert_eq!(discord_locale_for(tag), want, "{tag}");
        }
    }

    #[test]
    fn client_hint_brands_are_chromes() {
        // What Chrome 120, 124 and 131 sent, and the GREASE brand Chromium 156
        // names (read from the browser pane, 2026-12-07).
        assert_eq!(chrome_brands(120), r#""Not_A Brand";v="8", "Chromium";v="120", "Google Chrome";v="120""#);
        assert_eq!(chrome_brands(124), r#""Chromium";v="124", "Google Chrome";v="124", "Not-A.Brand";v="99""#);
        assert_eq!(chrome_brands(131), r#""Google Chrome";v="131", "Chromium";v="131", "Not_A Brand";v="24""#);
        assert_eq!(chrome_brands(156), r#""Not:A-Brand";v="8", "Chromium";v="156", "Google Chrome";v="156""#);
    }
}
