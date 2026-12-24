//! The RustCord user registry: who uses RustCord, since when, and whether
//! they're on it right now. It's what the RustCord badge on profiles reads.
//!
//! A small service (see `server/` at the repository root) keeps one row per
//! user in a private database: a key, the day they first showed up, and when
//! they were last seen. The key is a SHA-256 of the Discord user ID: the
//! service stores no ID, though anyone who already has an ID can work out its
//! key (that is how lookups work). Its rows can't be listed: a client can
//! only ask about users whose IDs it already has.
//!
//! While you're logged in, RustCord says hello every few minutes (that both
//! registers you and marks you as online). When a profile is drawn it asks
//! whether that user is on RustCord (`lookup`), and remembers the answer for
//! a few minutes. With "Show that I use RustCord" off it asks the service to
//! hide your row instead of saying hello.
//!
//! Hellos and byes carry a secret of this RustCord's ([`secret`]): the first
//! one the service sees claims your row, and from then on nobody else can say
//! hello for it or hide it.

use crate::backend::{Emitter, Event};
use discord::model::Id;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// The service's address, given when RustCord is built: the
/// `RUSTCORD_REGISTRY_URL` environment variable (`server/README.md`). A build
/// without one has no registry, and nobody gets a badge in it.
const BUILT_IN_URL: Option<&str> = option_env!("RUSTCORD_REGISTRY_URL");

/// How often RustCord says hello, and how long after the last hello someone still
/// counts as "using RustCord right now" (two missed hellos).
const HELLO_EVERY: Duration = Duration::from_secs(300);
pub const ONLINE_FOR_SECS: u64 = 660;
/// How long an answer about someone is kept before asking again.
pub const ANSWER_FRESH_FOR: Duration = Duration::from_secs(300);
/// Most users one lookup asks about (the service's limit).
pub const MAX_LOOKUP: usize = 50;

/// Where the registry lives: `RUSTCORD_REGISTRY_URL` when running (to try a
/// registry of your own), else the address RustCord was built with. None =
/// off. Only https, or http on this PC (`node server/dev.mjs`).
pub fn url() -> Option<String> {
    let url = std::env::var("RUSTCORD_REGISTRY_URL").ok().or_else(|| BUILT_IN_URL.map(String::from))?;
    let url = url.trim().trim_end_matches('/');
    allowed(url).then(|| url.to_string())
}

/// Whether `url` may be the registry: https, or http only when the host is
/// exactly this PC, and never with a user name or password in it
/// (`http://127.0.0.1:1@host.example` goes to host.example).
fn allowed(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else { return false };
    if !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    match u.scheme() {
        "https" => u.host().is_some(),
        "http" => matches!(u.host_str(), Some("127.0.0.1" | "localhost")),
        _ => false,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A user's row key: the hex SHA-256 of "rustcord-user:<id>".
pub fn key(user: Id) -> String {
    hex(&Sha256::digest(format!("rustcord-user:{user}").as_bytes()))
}

/// This account's secret for its row (see `server/registry.mjs`): worked out
/// from one random secret per install, `registry-secret` in the config
/// folder, so it outlives logging out and back in, and two accounts on one
/// PC send secrets that can't be matched up. None without a config folder
/// (unit tests): then none is sent, as by RustCord versions before secrets.
fn secret(me: Id) -> Option<String> {
    let install = install_secret(&crate::paths::config_dir()?.join("registry-secret"))?;
    Some(account_secret(&install, me))
}

fn account_secret(install: &[u8; 32], me: Id) -> String {
    hex(&Sha256::new().chain_update(b"rustcord-registry-secret:").chain_update(install).chain_update(me.to_string()).finalize())
}

/// The install's secret, made the first time it's needed.
fn install_secret(path: &Path) -> Option<[u8; 32]> {
    use rand::RngCore;
    use std::io::Write;
    let read = || -> Option<[u8; 32]> {
        let text = std::fs::read_to_string(path).ok()?;
        let text = text.trim();
        let mut bytes = [0u8; 32];
        if text.len() != 64 {
            return None;
        }
        for (b, pair) in bytes.iter_mut().zip(text.as_bytes().chunks(2)) {
            *b = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(bytes)
    };
    if let Some(bytes) = read() {
        return Some(bytes);
    }
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let _ = std::fs::create_dir_all(path.parent()?);
    // Never over an existing one (two RustCords starting at once keep the same).
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(hex(&bytes).as_bytes()).ok().map(|()| bytes),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read(),
        Err(e) => {
            log::warn!("registry: couldn't keep its secret: {e}");
            None
        }
    }
}

/// The service's answer about some users.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    /// The service's clock when it answered (Unix seconds).
    pub now: u64,
    /// Everyone asked about: Some((joined, last seen)) for RustCord users.
    pub users: Vec<(Id, Option<(u64, u64)>)>,
}

impl Answer {
    /// Read the service's reply for the users it was asked about.
    pub fn parse(v: &Value, asked: &[Id]) -> Option<Answer> {
        let rows: HashMap<&str, (u64, u64)> =
            v["users"].as_object()?.iter().filter_map(|(k, e)| Some((k.as_str(), (e.get(0)?.as_u64()?, e.get(1)?.as_u64()?)))).collect();
        let users = asked.iter().map(|id| (*id, rows.get(key(*id).as_str()).copied())).collect();
        Some(Answer { now: v["now"].as_u64()?, users })
    }
}

/// What a profile shows for one user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Membership {
    /// Unix seconds.
    pub joined: u64,
    pub online: bool,
}

/// The longest answer that is read. 50 keys answer in about 5 KB, so anything
/// near this isn't the registry's.
const MAX_ANSWER: usize = 64 * 1024;

fn client() -> Result<reqwest::Client, String> {
    // The registry never redirects; following one could send the request to
    // another host, or over plain http.
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("RustCord")
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}

async fn post(client: &reqwest::Client, url: String, body: Value, asked: &[Id]) -> Result<Answer, String> {
    let mut resp = client.post(url).json(&body).send().await.map_err(|e| e.to_string())?;
    if resp.status() == reqwest::StatusCode::FORBIDDEN {
        return Err("another RustCord (a reinstall, or another PC) has claimed this account's row; \
                    it's free again 30 days after that one's last hello"
            .to_string());
    }
    if !resp.status().is_success() {
        return Err(format!("the registry answered {}", resp.status()));
    }
    let too_long = || "the registry's answer is too long".to_string();
    if resp.content_length().is_some_and(|n| n > MAX_ANSWER as u64) {
        return Err(too_long());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > MAX_ANSWER {
            return Err(too_long());
        }
        bytes.extend_from_slice(&chunk);
    }
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    Answer::parse(&v, asked).ok_or_else(|| "the registry sent something unreadable".to_string())
}

/// Say hello (`share`) or ask to be hidden; the answer is about you.
async fn hello(client: &reqwest::Client, base: &str, me: Id, secret: Option<&str>, share: bool) -> Result<Answer, String> {
    let path = if share { "hello" } else { "bye" };
    let mut body = json!({ "key": key(me) });
    if let Some(secret) = secret {
        body["secret"] = json!(secret);
    }
    post(client, format!("{base}/v1/{path}"), body, &[me]).await
}

/// Ask whether these users are on RustCord.
async fn lookup(client: &reqwest::Client, base: &str, users: &[Id]) -> Result<Answer, String> {
    let mut answer = Answer::default();
    for chunk in users.chunks(MAX_LOOKUP) {
        let keys: Vec<String> = chunk.iter().map(|u| key(*u)).collect();
        let part = post(client, format!("{base}/v1/lookup"), json!({ "keys": keys }), chunk).await?;
        answer.now = part.now;
        answer.users.extend(part.users);
    }
    Ok(answer)
}

/// Runs for as long as you're logged in (the backend aborts it on logout or
/// when the setting changes).
pub async fn run(em: Emitter, me: Id, share: bool) {
    let Some(base) = url() else { return };
    let client = match client() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("registry: no HTTP client: {e}");
            return;
        }
    };
    let secret = secret(me);
    let mut failures = 0u32;
    loop {
        match hello(&client, &base, me, secret.as_deref(), share).await {
            Ok(a) => {
                failures = 0;
                em.emit(Event::Registry(a));
            }
            Err(e) => {
                failures += 1;
                // Once per outage is enough in the log.
                if failures == 1 {
                    log::warn!("registry: {e}");
                }
            }
        }
        // With the setting off there's nothing to keep fresh.
        if !share && failures == 0 {
            return;
        }
        // A failed hello is retried sooner, but never hammered.
        let wait = if failures == 0 { HELLO_EVERY } else { Duration::from_secs(60).saturating_mul(failures.min(10)) };
        tokio::time::sleep(wait).await;
    }
}

/// One lookup for the profiles being drawn. A failure answers nothing, so
/// they're asked about again once the app's own wait is over.
pub async fn ask(em: Emitter, users: Vec<Id>) {
    let Some(base) = url() else { return };
    let result = match client() {
        Ok(c) => lookup(&c, &base, &users).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(a) => em.emit(Event::Registry(a)),
        Err(e) => log::warn!("registry: lookup failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_hide_the_id_and_stay_stable() {
        let k = key(Id(1000));
        assert_eq!(k.len(), 64);
        assert!(!k.contains("1000"));
        assert_eq!(k, key(Id(1000)));
        assert_ne!(k, key(Id(1001)));
        assert!(k.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn only_https_or_http_on_this_pc() {
        for ok in ["https://registry.example", "http://127.0.0.1:8787", "http://localhost:8787"] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in [
            "http://127.0.0.1:1@host.example",
            "http://localhost.evil.example",
            "http://example.com",
            "https://user:pw@registry.example",
            "ftp://registry.example",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    /// Against a running registry (`node server/dev.mjs`, then
    /// `RUSTCORD_REGISTRY_URL=http://127.0.0.1:8787 cargo test -- --ignored registry`).
    #[tokio::test]
    #[ignore]
    async fn talks_to_a_running_registry() {
        let base = url().expect("set RUSTCORD_REGISTRY_URL");
        let client = client().unwrap();
        // Fresh IDs each run, so a registry that keeps its rows works too.
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        let (a, b, nobody) = (Id(seed), Id(seed + 1), Id(seed + 2));
        let (mine, theirs) = (account_secret(&[1; 32], a), account_secret(&[2; 32], a));
        let first = hello(&client, &base, a, Some(&mine), true).await.unwrap();
        let joined = first.users[0].1.expect("hello answers about yourself").0;
        assert!(joined <= first.now);
        hello(&client, &base, b, Some(&account_secret(&[1; 32], b)), true).await.unwrap();
        // Asking about three people answers about exactly those three.
        let seen = lookup(&client, &base, &[a, b, nobody]).await.unwrap();
        assert_eq!(seen.users.len(), 3);
        assert_eq!(seen.users[0].1.map(|r| r.0), Some(joined));
        assert!(seen.users[1].1.is_some());
        assert_eq!(seen.users[2], (nobody, None));
        // Another RustCord can't take the row, or take it down.
        assert!(hello(&client, &base, a, Some(&theirs), true).await.is_err());
        assert!(hello(&client, &base, a, Some(&theirs), false).await.is_err());
        // The setting off: hidden for everyone.
        assert_eq!(hello(&client, &base, a, Some(&mine), false).await.unwrap().users[0].1, None);
        assert_eq!(lookup(&client, &base, &[a]).await.unwrap().users[0].1, None);
        // And back on, with the same join date.
        assert_eq!(hello(&client, &base, a, Some(&mine), true).await.unwrap().users[0].1.map(|r| r.0), Some(joined));
    }

    #[test]
    fn each_install_and_account_has_its_own_secret() {
        let dir = std::env::temp_dir().join(format!("rustcord-registry-secret-{}", std::process::id()));
        let path = dir.join("registry-secret");
        let _ = std::fs::remove_dir_all(&dir);
        let made = install_secret(&path).expect("made");
        assert_eq!(install_secret(&path), Some(made), "kept, not made again");
        let mine = account_secret(&made, Id(1));
        assert_eq!(mine.len(), 64);
        assert!(mine.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(mine, account_secret(&made, Id(2)));
        assert_ne!(mine, account_secret(&[0; 32], Id(1)));
        assert!(!mine.contains(&hex(&made)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn answers_cover_everyone_asked() {
        let (a, b) = (Id(1), Id(2));
        let v = json!({ "now": 1_800_000_000u64, "users": { key(a): [1_700_000_000u64, 1_799_999_900u64], "junk": ["x"] } });
        let s = Answer::parse(&v, &[a, b]).unwrap();
        assert_eq!(s.now, 1_800_000_000);
        assert_eq!(s.users, vec![(a, Some((1_700_000_000, 1_799_999_900))), (b, None)]);
    }
}
