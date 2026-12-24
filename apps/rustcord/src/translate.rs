//! Translating messages on this PC, for the Translate plugin (Vencord's,
//! without its translation services). Firefox Translations' models
//! (Bergamot/Marian, MPL-2.0) run here through fxtranslate, so a message's
//! text never leaves the PC. The only thing fetched is a language's model,
//! once, from the list built into RustCord (`assets/translate/models.tsv`),
//! and a file is used only if its SHA-256 matches that list.
//!
//! One worker thread, started by the first translation, holds at most two
//! models (a pivot through English needs both), memory-mapped, and lets
//! them go after two idle minutes: the ~40 MB they take is only in use
//! while you translate.

use discord::model::Id;
use eframe::egui;
use fxtranslate::engine::Engine;
use rencord::plugins::translate::LANGUAGES;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// The model files: language pair, kind, file name, attachment name,
/// packed and unpacked size, unpacked SHA-256 (made by `update_models.py`).
const MODELS: &str = include_str!("../assets/translate/models.tsv");

/// Where the model files come from (their attachment name follows): the
/// Firefox Translations models' own home.
const MODEL_HOST: &str = "https://firefox-settings-attachments.cdn.mozilla.net/main-workspace/translations-models-v2/";

/// How long loaded models stay after the last translation.
const IDLE: Duration = Duration::from_secs(120);

/// A message's translation, as far as it has got.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Queued or being translated.
    Working,
    /// Fetching a language's model, the first time it's needed.
    Downloading { language: &'static str, done: u64, total: u64 },
    Done { text: String, from: &'static str },
    /// It's already in the language it would be translated into.
    Same(&'static str),
    Failed(String),
}

struct Job {
    msg: Id,
    text: String,
    from: Option<&'static str>,
    to: &'static str,
}

pub struct Translator {
    jobs: Option<Sender<Job>>,
    sender: Sender<(Id, State)>,
    updates: Receiver<(Id, State)>,
    shown: HashMap<Id, Shown>,
}

/// A message's translation and how it shows.
struct Shown {
    /// What the translated text was, hashed: an edit drops the translation.
    source: u64,
    /// Under the message (Vencord's way) rather than in its text's place.
    below: bool,
    state: State,
}

impl Default for Translator {
    fn default() -> Self {
        let (sender, updates) = mpsc::channel();
        Self { jobs: None, sender, updates, shown: HashMap::new() }
    }
}

impl Translator {
    /// Translate `text` (message `msg`'s) from `from` (detected if `None`)
    /// into `to` (RustCord's language if `None`), to show in the text's
    /// place or, with `below`, under it. On a message showing its
    /// translation, it goes back to the original instead.
    pub fn translate(&mut self, ctx: &egui::Context, msg: Id, text: &str, from: Option<&str>, to: Option<&str>, below: bool) {
        if self.get(msg, text).is_some_and(|(state, _)| matches!(state, State::Done { .. } | State::Same(_))) {
            self.shown.remove(&msg);
            return;
        }
        let to = to.and_then(tag).unwrap_or_else(interface_language);
        let job = Job { msg, text: text.to_string(), from: from.and_then(tag), to };
        let jobs = self.jobs.get_or_insert_with(|| spawn(self.sender.clone(), ctx.clone()));
        let state = if jobs.send(job).is_ok() {
            State::Working
        } else {
            self.jobs = None;
            State::Failed(crate::i18n::tr("The translator stopped").to_string())
        };
        self.shown.insert(msg, Shown { source: fingerprint(text), below, state });
    }

    /// Hide a message's translation.
    pub fn dismiss(&mut self, msg: Id) {
        self.shown.remove(&msg);
    }

    /// Message `msg`'s translation, while its text is still `content`, and
    /// whether it shows under the text.
    pub fn get(&self, msg: Id, content: &str) -> Option<(&State, bool)> {
        self.shown.get(&msg).filter(|s| s.source == fingerprint(content)).map(|s| (&s.state, s.below))
    }

    /// Take in what the worker has done (each frame; cheap when it's nothing).
    pub fn poll(&mut self) {
        while let Ok((msg, state)) = self.updates.try_recv() {
            // (Not for a translation dismissed while it was on its way.)
            if let Some(shown) = self.shown.get_mut(&msg) {
                shown.state = state;
            }
        }
    }
}

fn fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn spawn(updates: Sender<(Id, State)>, ctx: egui::Context) -> Sender<Job> {
    let (jobs, inbox) = mpsc::channel();
    let started = std::thread::Builder::new().name("rustcord-translate".into()).spawn(move || work(&inbox, &updates, &ctx));
    if let Err(e) = started {
        log::warn!("translate: couldn't start the worker: {e}");
    }
    jobs
}

/// A model, loaded, for one language pair.
struct Loaded {
    pair: (&'static str, &'static str),
    engine: Engine,
}

fn work(inbox: &Receiver<Job>, updates: &Sender<(Id, State)>, ctx: &egui::Context) {
    let mut loaded: Vec<Loaded> = Vec::new();
    let mut net: Option<(tokio::runtime::Runtime, reqwest::Client)> = None;
    loop {
        let job = match inbox.recv_timeout(IDLE) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                // Idle: the models and the network go, and RAM goes back.
                loaded.clear();
                net = None;
                crate::diagnostics::release_this_threads_memory();
                match inbox.recv() {
                    Ok(job) => job,
                    Err(_) => return,
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let send = |state: State| {
            let _ = updates.send((job.msg, state));
            ctx.request_repaint();
        };
        let state = translate(&job, &mut loaded, &mut net, &send).unwrap_or_else(State::Failed);
        send(state);
    }
}

fn translate(job: &Job, loaded: &mut Vec<Loaded>, net: &mut Option<(tokio::runtime::Runtime, reqwest::Client)>, send: &dyn Fn(State)) -> Result<State, String> {
    let pieces = pieces(&job.text);
    if !pieces.iter().any(|p| p.translate) {
        return Err(crate::i18n::tr("There's nothing to translate in this message").to_string());
    }
    let prose: String = pieces.iter().filter(|p| p.translate).map(|p| p.text).collect::<Vec<_>>().join(" ");
    let Some(from) = job.from.or_else(|| detect(&prose)) else {
        return Err(crate::i18n::tr("Couldn't tell which language this is in").to_string());
    };
    if from == job.to {
        return Ok(State::Same(from));
    }
    let legs: Vec<(&'static str, &'static str)> = if from == "en" || job.to == "en" { vec![(from, job.to)] } else { vec![(from, "en"), ("en", job.to)] };
    for &(a, b) in &legs {
        if files(a, b).is_empty() {
            let language = if b == "en" { a } else { b };
            return Err(crate::i18n::trf("There's no model for {language}", &[("language", &crate::i18n::tr(name(language)))]));
        }
    }
    for &pair in &legs {
        if !loaded.iter().any(|l| l.pair == pair) {
            let dir = fetch(pair, net, send)?;
            let engine = load(&dir, pair)?;
            // Two at most: a pivot's legs.
            if loaded.len() >= 2 {
                loaded.remove(0);
            }
            loaded.push(Loaded { pair, engine });
        }
    }
    send(State::Working);
    let engines: Vec<&Engine> = legs.iter().filter_map(|pair| loaded.iter().find(|l| l.pair == *pair).map(|l| &l.engine)).collect();
    let mut out = String::with_capacity(job.text.len());
    for piece in &pieces {
        if !piece.translate {
            out.push_str(piece.text);
            continue;
        }
        let core = piece.text.trim();
        let (lead, trail) = (&piece.text[..piece.text.len() - piece.text.trim_start().len()], &piece.text[piece.text.trim_end().len()..]);
        let mut text = core.to_string();
        for engine in &engines {
            text = engine.translate_long(&text);
        }
        out.push_str(lead);
        out.push_str(&text);
        out.push_str(trail);
    }
    Ok(State::Done { text: out, from })
}

/// A run of a message's text: to translate, or to keep as it is (code,
/// mentions, emoji, links and markdown's marks).
#[derive(Debug, PartialEq)]
struct Piece<'a> {
    text: &'a str,
    translate: bool,
}

/// `text` in runs, line by line: a line's markdown start (quote, heading,
/// list) and code blocks are kept, and so, inside lines, are inline code,
/// `<…>` tokens (mentions, channels, custom emoji, timestamps, commands),
/// links, @everyone/@here, bold/underline/strike/spoiler marks and emoji.
fn pieces(text: &str) -> Vec<Piece<'_>> {
    fn push<'a>(out: &mut Vec<Piece<'a>>, text: &'a str, translate: bool) {
        // (A run with no letters in it stays as it is.)
        if !text.is_empty() {
            out.push(Piece { text, translate: translate && text.chars().any(char::is_alphabetic) });
        }
    }
    let mut out = Vec::new();
    let mut in_code = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches('\n');
        if body.trim_start().starts_with("```") {
            push(&mut out, body, false);
            if body.matches("```").count() % 2 == 1 {
                in_code = !in_code;
            }
        } else if in_code {
            push(&mut out, body, false);
        } else {
            let start = markdown_start(body);
            push(&mut out, &body[..start], false);
            inline_pieces(&body[start..], &mut |t, translate| push(&mut out, t, translate));
        }
        push(&mut out, &line[body.len()..], false);
    }
    out
}

/// The length of a line's markdown start: `> `, `>>> `, `#`–`###` and `-#`
/// headings, `- `/`* ` and `1. ` list marks (and the spaces before them).
fn markdown_start(line: &str) -> usize {
    let mut i = line.len() - line.trim_start().len();
    loop {
        let rest = &line[i..];
        let mark = ["> ", ">>> ", "### ", "## ", "# ", "-# ", "- ", "* "].iter().find(|m| rest.starts_with(**m)).map(|m| m.len()).or_else(|| {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0 && rest[digits..].starts_with(". ")).then_some(digits + 2)
        });
        match mark {
            Some(n) => i += n,
            None => return i,
        }
    }
}

fn inline_pieces<'a>(line: &'a str, push: &mut dyn FnMut(&'a str, bool)) {
    let mut text_start = 0;
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        let keep = kept_token(rest);
        if keep > 0 {
            push(&line[text_start..i], true);
            push(&line[i..i + keep], false);
            i += keep;
            text_start = i;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    push(&line[text_start..], true);
}

/// How long the token `rest` starts with is, if it's one that stays as it is.
fn kept_token(rest: &str) -> usize {
    let b = rest.as_bytes();
    if b[0] == b'`' {
        let ticks = rest.bytes().take_while(|&c| c == b'`').count();
        let fence = &rest[..ticks];
        if let Some(end) = rest[ticks..].find(fence) {
            return ticks + end + ticks;
        }
        return 0;
    }
    if b[0] == b'<' {
        let end = rest.find('>').unwrap_or(0);
        let inner = &rest[1..end.max(1)];
        let token = end > 1 && !inner.contains(char::is_whitespace) && (inner.starts_with(['@', '#', ':', '/']) || inner.starts_with("a:") || inner.starts_with("t:") || inner.starts_with("id:") || inner.starts_with("http"));
        return if token { end + 1 } else { 0 };
    }
    if rest.starts_with("https://") || rest.starts_with("http://") {
        return rest.find(char::is_whitespace).unwrap_or(rest.len());
    }
    for mark in ["@everyone", "@here", "**", "__", "~~", "||"] {
        if rest.starts_with(mark) {
            return mark.len();
        }
    }
    rest.char_indices().find(|&(_, c)| !is_emoji(c)).map_or(rest.len(), |(i, _)| i)
}

/// Emoji and the joiners and modifiers inside them.
fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF | 0xFE0F | 0x200D | 0x20E3 | 0xE0020..=0xE007F)
}

/// The language `text` is in, of those there are models for.
fn detect(text: &str) -> Option<&'static str> {
    use whatlang::Lang;
    // whatlang's languages with models (Basque, Bosnian, Galician,
    // Icelandic, Malay, Albanian and Uyghur it doesn't know).
    const KNOWN: &[(Lang, &str)] = &[
        (Lang::Afr, "af"), (Lang::Ara, "ar"), (Lang::Aze, "az"), (Lang::Bel, "be"), (Lang::Bul, "bg"), (Lang::Ben, "bn"),
        (Lang::Cat, "ca"), (Lang::Ces, "cs"), (Lang::Dan, "da"), (Lang::Deu, "de"), (Lang::Ell, "el"), (Lang::Eng, "en"),
        (Lang::Spa, "es"), (Lang::Est, "et"), (Lang::Pes, "fa"), (Lang::Fin, "fi"), (Lang::Fra, "fr"), (Lang::Guj, "gu"),
        (Lang::Heb, "he"), (Lang::Hin, "hi"), (Lang::Hrv, "hr"), (Lang::Hun, "hu"), (Lang::Ind, "id"), (Lang::Ita, "it"),
        (Lang::Jpn, "ja"), (Lang::Kan, "kn"), (Lang::Kor, "ko"), (Lang::Lit, "lt"), (Lang::Lav, "lv"), (Lang::Mal, "ml"),
        (Lang::Mar, "mr"), (Lang::Nob, "nb"), (Lang::Nld, "nl"), (Lang::Pol, "pl"), (Lang::Por, "pt"), (Lang::Ron, "ro"),
        (Lang::Rus, "ru"), (Lang::Slk, "sk"), (Lang::Slv, "sl"), (Lang::Srp, "sr"), (Lang::Swe, "sv"), (Lang::Tam, "ta"),
        (Lang::Tel, "te"), (Lang::Tha, "th"), (Lang::Tgl, "tl"), (Lang::Tur, "tr"), (Lang::Ukr, "uk"), (Lang::Urd, "ur"),
        (Lang::Vie, "vi"), (Lang::Cmn, "zh"),
    ];
    let detector = whatlang::Detector::with_allowlist(KNOWN.iter().map(|(lang, _)| *lang).collect());
    let lang = detector.detect_lang(text)?;
    let tag = KNOWN.iter().find(|(l, _)| *l == lang)?.1;
    Some(if tag == "zh" { chinese_script(text) } else { tag })
}

/// Simplified or Traditional Chinese, by the common characters that differ.
fn chinese_script(text: &str) -> &'static str {
    const SIMPLIFIED: &str = "们这个说时国会对来过还没为么经发后问实现给关见长东车门马鸟鱼书语话读写买卖钱银铁电脑网";
    const TRADITIONAL: &str = "們這個說時國會對來過還沒為麼經發後問實現給關見長東車門馬鳥魚書語話讀寫買賣錢銀鐵電腦網";
    let count = |set: &str| text.chars().filter(|c| set.contains(*c)).count();
    if count(TRADITIONAL) > count(SIMPLIFIED) {
        "zh-Hant"
    } else {
        "zh-Hans"
    }
}

/// One of the languages there are models for, as the models spell it.
fn tag(language: &str) -> Option<&'static str> {
    LANGUAGES.iter().find(|(t, _)| t.eq_ignore_ascii_case(language.trim())).map(|(t, _)| *t)
}

/// A language's English name.
pub fn name(tag: &str) -> &'static str {
    LANGUAGES.iter().find(|(t, _)| *t == tag).map_or("Unknown", |(_, n)| *n)
}

/// RustCord's language (Discord's locale), as a model language; English
/// when there's no model for it.
fn interface_language() -> &'static str {
    match crate::i18n::locale() {
        "zh-CN" => "zh-Hans",
        "zh-TW" => "zh-Hant",
        "no" => "nb",
        locale => tag(locale.split('-').next().unwrap_or(locale)).unwrap_or("en"),
    }
}

/// A model file, as the built-in list has it.
#[derive(Clone, Copy, Debug)]
struct ModelFile {
    kind: &'static str,
    name: &'static str,
    attachment: &'static str,
    size: u64,
    unpacked: u64,
    sha256: &'static str,
}

/// The files of the model that translates `from` into `to`.
fn files(from: &str, to: &str) -> Vec<ModelFile> {
    MODELS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let f: Vec<&'static str> = line.split('\t').collect();
            let [src, trg, kind, name, attachment, size, unpacked, sha256] = f[..] else { return None };
            (src == from && trg == to).then_some(())?;
            Some(ModelFile { kind, name, attachment, size: size.parse().ok()?, unpacked: unpacked.parse().ok()?, sha256 })
        })
        .collect()
}

fn models_dir() -> Result<PathBuf, String> {
    crate::paths::cache_dir().map(|d| d.join("translate")).ok_or_else(|| crate::i18n::tr("There's no folder to keep the language in").to_string())
}

/// The folder with `pair`'s model, downloading what isn't there yet.
fn fetch(pair: (&'static str, &'static str), net: &mut Option<(tokio::runtime::Runtime, reqwest::Client)>, send: &dyn Fn(State)) -> Result<PathBuf, String> {
    let dir = models_dir()?.join(format!("{}-{}", pair.0, pair.1));
    let files = files(pair.0, pair.1);
    // (A file is only ever there whole and checked: see `download`.)
    let missing: Vec<ModelFile> = files.iter().copied().filter(|f| std::fs::metadata(dir.join(f.name)).map_or(true, |m| m.len() != f.unpacked)).collect();
    if missing.is_empty() {
        return Ok(dir);
    }
    let couldnt = |e: std::io::Error| crate::i18n::trf("Couldn't save the language ({e})", &[("e", &e)]);
    std::fs::create_dir_all(&dir).map_err(couldnt)?;
    let language = if pair.1 == "en" { pair.0 } else { pair.1 };
    let total: u64 = missing.iter().map(|f| f.size).sum();
    log::info!("translate: downloading the {}-{} model ({} files, {} KB)", pair.0, pair.1, missing.len(), total / 1024);
    if net.is_none() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(couldnt)?;
        let client = reqwest::Client::builder().timeout(Duration::from_secs(10 * 60)).user_agent("RustCord").build().map_err(|e| e.to_string())?;
        *net = Some((runtime, client));
    }
    let (runtime, client) = net.as_ref().expect("made above");
    let mut done = 0;
    for file in &missing {
        runtime.block_on(download(client, &dir, file, &mut |got| send(State::Downloading { language, done: done + got, total })))?;
        done += file.size;
    }
    Ok(dir)
}

/// Download one model file, unpack it, and keep it only if it is the file
/// the built-in list names (size and SHA-256).
async fn download(client: &reqwest::Client, dir: &Path, file: &ModelFile, progress: &mut dyn FnMut(u64)) -> Result<(), String> {
    use sha2::Digest;
    let failed = |e: &dyn std::fmt::Display| crate::i18n::trf("Couldn't download the language ({e})", &[("e", e)]);
    let couldnt = |e: std::io::Error| crate::i18n::trf("Couldn't save the language ({e})", &[("e", &e)]);
    let packed = dir.join(format!("{}.zst.part", file.name));
    let unpacked = dir.join(format!("{}.part", file.name));
    let result = async {
        let mut response = client.get(format!("{MODEL_HOST}{}", file.attachment)).send().await.and_then(|r| r.error_for_status()).map_err(|e| failed(&e))?;
        let mut out = std::fs::File::create(&packed).map_err(couldnt)?;
        let mut got = 0u64;
        let mut shown = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(|e| failed(&e))? {
            got += chunk.len() as u64;
            if got > file.size {
                return Err(failed(&"too big"));
            }
            out.write_all(&chunk).map_err(couldnt)?;
            // (A redraw for every 256 KB, not every packet.)
            if got - shown >= 256 * 1024 {
                shown = got;
                progress(got);
            }
        }
        out.flush().map_err(couldnt)?;
        drop(out);
        if got != file.size {
            return Err(failed(&"cut short"));
        }
        // Unpacked and checked as it's written; at most the listed size.
        let mut input = zstd::stream::read::Decoder::new(std::fs::File::open(&packed).map_err(couldnt)?).map_err(couldnt)?;
        let mut out = std::fs::File::create(&unpacked).map_err(couldnt)?;
        let mut hash = sha2::Sha256::new();
        let mut written = 0u64;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = input.read(&mut buf).map_err(|e| failed(&e))?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > file.unpacked {
                return Err(failed(&"too big"));
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(couldnt)?;
        }
        out.flush().map_err(couldnt)?;
        drop(out);
        let sha256: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if written != file.unpacked || sha256 != file.sha256 {
            return Err(crate::i18n::tr("The language's download was damaged (its checksum doesn't match)").to_string());
        }
        std::fs::rename(&unpacked, dir.join(file.name)).map_err(couldnt)
    }
    .await;
    let _ = std::fs::remove_file(&packed);
    if result.is_err() {
        let _ = std::fs::remove_file(&unpacked);
    }
    result
}

fn load(dir: &Path, pair: (&'static str, &'static str)) -> Result<Engine, String> {
    let files = files(pair.0, pair.1);
    let path = |kind: &str| files.iter().find(|f| f.kind == kind).map(|f| dir.join(f.name));
    let model = path("model").ok_or("no model file")?;
    let (src_vocab, trg_vocab) = match path("vocab") {
        Some(vocab) => (vocab.clone(), vocab),
        None => (path("srcvocab").ok_or("no vocabulary")?, path("trgvocab").ok_or("no vocabulary")?),
    };
    let broken = |e: String| crate::i18n::trf("Couldn't load the language ({e})", &[("e", &e)]);
    let engine = Engine::load_mmapped(&model, &src_vocab, &trg_vocab).map_err(broken)?;
    Ok(match path("lex") {
        Some(lex) => engine.with_shortlist_bytes(&std::fs::read(lex).map_err(|e| broken(e.to_string()))?),
        None => engine,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(text: &str) -> Vec<(&str, bool)> {
        pieces(text).into_iter().map(|p| (p.text, p.translate)).collect()
    }

    #[test]
    fn every_language_has_both_models() {
        for (tag, _) in LANGUAGES.iter().filter(|(t, _)| *t != "en") {
            for (from, to) in [(*tag, "en"), ("en", *tag)] {
                let files = files(from, to);
                assert!(files.iter().any(|f| f.kind == "model"), "{from}-{to}: a model");
                assert!(files.iter().any(|f| f.kind == "vocab") || files.iter().filter(|f| f.kind.ends_with("vocab")).count() == 2, "{from}-{to}: its vocabulary");
                assert!(files.iter().all(|f| f.sha256.len() == 64 && f.size > 0 && f.unpacked > 0));
            }
        }
    }

    #[test]
    fn code_mentions_links_and_marks_stay_as_they_are() {
        assert_eq!(kept("oi mano, tudo bem?"), [("oi mano, tudo bem?", true)]);
        assert_eq!(kept("<@123> olha isso https://x.com/a 😀"), [("<@123>", false), (" olha isso ", true), ("https://x.com/a", false), (" ", false), ("😀", false)]);
        assert_eq!(kept("> **muito** bom\n```rs\nlet x = 1;\n```\nfim"), [
            ("> ", false), ("**", false), ("muito", true), ("**", false), (" bom", true), ("\n", false),
            ("```rs", false), ("\n", false), ("let x = 1;", false), ("\n", false), ("```", false), ("\n", false),
            ("fim", true),
        ]);
        assert_eq!(kept("usa `cargo build` e <:ok:42>"), [("usa ", true), ("`cargo build`", false), (" e ", true), ("<:ok:42>", false)]);
        assert_eq!(kept("1. primeiro"), [("1. ", false), ("primeiro", true)]);
        assert_eq!(kept("a < b > c"), [("a < b > c", true)], "not a token: a comparison");
    }

    #[test]
    fn languages_are_detected_among_those_with_models() {
        assert_eq!(detect("Amanhã vou jogar com vocês à noite, se der tempo."), Some("pt"));
        assert_eq!(detect("Ich habe heute keine Zeit, aber morgen gerne."), Some("de"));
        assert_eq!(detect("我们今天去哪里吃饭？这个地方很好。"), Some("zh-Hans"));
        assert_eq!(detect("我們今天去哪裡吃飯？這個地方很好。"), Some("zh-Hant"));
    }

    #[test]
    fn rustcords_language_picks_the_target() {
        assert_eq!(tag("PT"), Some("pt"));
        assert_eq!(tag("xx"), None);
        assert_eq!(name("pt"), "Portuguese");
    }
}
