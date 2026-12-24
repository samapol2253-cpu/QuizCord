//! The words of the installer's and uninstaller's windows, in the language
//! Windows is shown in when RustCord has it (Discord's languages, as in the
//! app); in English otherwise.
//!
//! The translations, `i18n/<language>.json` (English → that language), come
//! in the program's archive, as the fonts do: a program carrying a lot of
//! data of its own looks packed to antivirus programs (see `set_fonts`).
//! `rustcord-pack` puts them in the installer's archive and in one of their
//! own appended to the uninstaller it packs.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

/// The chosen language's words (English → translation), and its name.
static WORDS: OnceLock<(String, HashMap<&'static str, &'static str>)> = OnceLock::new();

/// Where the translations are in an archive.
pub const FOLDER: &str = "i18n/";

/// Takes the translation for Windows' display language from the archive at
/// the end of `program` (the running program's own file). Once, before any
/// window opens; without one the words stay English.
pub fn load(program: &Path) {
    let entries = crate::archive::entries(program).unwrap_or_default();
    let have: Vec<&str> = entries.iter().filter_map(|e| e.name.strip_prefix(FOLDER)?.strip_suffix(".json")).collect();
    let Some(language) = pick(&preferred(), &have) else { return };
    let Some(entry) = entries.iter().find(|e| e.name == format!("{FOLDER}{language}.json")) else { return };
    let mut text = String::new();
    let read = crate::archive::Reader::open(program, entry).and_then(|mut r| std::io::Read::read_to_string(&mut r, &mut text));
    if read.is_ok() {
        use_words(&language, &text);
    }
}

/// A debug build shown without an archive (`RUSTCORD_SETUP_PREVIEW`) takes
/// the translations from the checkout.
#[cfg(debug_assertions)]
pub fn load_from_checkout() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n");
    let have: Vec<String> = std::fs::read_dir(&dir).map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(String::from)).collect()).unwrap_or_default();
    let have: Vec<&str> = have.iter().map(String::as_str).collect();
    if let Some(language) = pick(&preferred(), &have) {
        if let Ok(text) = std::fs::read_to_string(dir.join(format!("{language}.json"))) {
            use_words(&language, &text);
        }
    }
}

fn use_words(language: &str, text: &str) {
    let Some(pairs) = parse(text) else { return };
    // (Kept for the program's whole run: it is short.)
    let words = pairs.into_iter().map(|(k, v)| (&*Box::leak(k.into_boxed_str()), &*Box::leak(v.into_boxed_str()))).collect();
    let _ = WORDS.set((language.to_string(), words));
}

/// The language the words are in, for DirectWrite (which picks Chinese and
/// Japanese characters' shapes by it).
pub fn language() -> &'static str {
    WORDS.get().map_or("en-us", |(language, _)| language.as_str())
}

/// `english` in the chosen language.
pub fn tr(english: &'static str) -> &'static str {
    WORDS.get().and_then(|(_, words)| words.get(english).copied()).unwrap_or(english)
}

/// `english` in the chosen language, with each `{name}` in it filled in.
pub fn trf(english: &'static str, args: &[(&str, &str)]) -> String {
    fill(tr(english), args)
}

/// Fills in `{name}`s in one pass, so a value that holds braces itself (a
/// folder's name, an error) stays as it is.
fn fill(text: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}').and_then(|close| Some((close, args.iter().find(|(name, _)| *name == &after[..close])?.1))) {
            Some((close, value)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Windows' display languages, most wanted first ("de-DE", "zh-Hant-TW").
fn preferred() -> Vec<String> {
    #[cfg(debug_assertions)]
    if let Ok(language) = std::env::var("RUSTCORD_SETUP_LANG") {
        return vec![language];
    }
    use windows::core::PWSTR;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: the first call only measures; the second fills a buffer of that length.
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR::null(), &mut len).is_err() || len == 0 || len > 4096 {
            return Vec::new();
        }
        let mut buffer = vec![0u16; len as usize];
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR(buffer.as_mut_ptr()), &mut len).is_err() {
            return Vec::new();
        }
        buffer.split(|c| *c == 0).filter(|name| !name.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

/// The first of the `preferred` languages that one of the translations
/// (`have`, Discord's names) is in; `None` for English. A language without
/// its own country's version takes the nearest: Brazilian Portuguese for
/// Portugal, Latin American Spanish for any Spain doesn't speak, Bokmål for
/// Norwegian, Traditional Chinese for Taiwan, Hong Kong and Macao.
pub fn pick(preferred: &[String], have: &[&str]) -> Option<String> {
    for name in preferred {
        let name = name.replace('_', "-").to_ascii_lowercase();
        let mut parts = name.split('-');
        let primary = parts.next().unwrap_or_default();
        let rest: Vec<&str> = parts.collect();
        let wanted = match primary {
            // English is what the words are written in (British, as Discord's
            // en-GB); en-US only changes a few spellings.
            "en" => match rest.first() {
                Some(&"us") => "en-US".to_string(),
                _ => return None,
            },
            "es" if rest.first() == Some(&"es") => "es-ES".to_string(),
            "es" => "es-419".to_string(),
            "pt" => "pt-BR".to_string(),
            "sv" => "sv-SE".to_string(),
            "nb" | "nn" | "no" => "no".to_string(),
            "zh" if rest.iter().any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo")) => "zh-TW".to_string(),
            "zh" => "zh-CN".to_string(),
            other => other.to_string(),
        };
        if let Some(found) = have.iter().find(|h| h.eq_ignore_ascii_case(&wanted)) {
            return Some(found.to_string());
        }
    }
    None
}

/// Reads a translation file: one JSON object of strings.
pub fn parse(text: &str) -> Option<Vec<(String, String)>> {
    type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;
    fn skip_space(chars: &mut Chars) {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
    }
    /// The four hex digits of a `\u` escape.
    fn unit(chars: &mut Chars) -> Option<u32> {
        (0..4).try_fold(0u32, |n, _| Some(n * 16 + chars.next()?.to_digit(16)?))
    }
    fn string(chars: &mut Chars) -> Option<String> {
        if chars.next()? != '"' {
            return None;
        }
        let mut out = String::new();
        loop {
            match chars.next()? {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let first = unit(chars)?;
                        let code = if (0xd800..0xdc00).contains(&first) {
                            if chars.next()? != '\\' || chars.next()? != 'u' {
                                return None;
                            }
                            let second = unit(chars)?;
                            0x10000 + ((first - 0xd800) << 10) + second.checked_sub(0xdc00)?
                        } else {
                            first
                        };
                        out.push(char::from_u32(code)?);
                    }
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
    }
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut pairs = Vec::new();
    skip_space(&mut chars);
    if chars.next()? != '{' {
        return None;
    }
    loop {
        skip_space(&mut chars);
        if chars.peek() == Some(&'}') {
            chars.next();
            break;
        }
        let key = string(&mut chars)?;
        skip_space(&mut chars);
        if chars.next()? != ':' {
            return None;
        }
        skip_space(&mut chars);
        let value = string(&mut chars)?;
        pairs.push((key, value));
        skip_space(&mut chars);
        match chars.next()? {
            ',' => {}
            '}' => break,
            _ => return None,
        }
    }
    skip_space(&mut chars);
    chars.next().is_none().then_some(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAVE: &[&str] = &[
        "bg", "cs", "da", "de", "el", "en-US", "es-419", "es-ES", "fi", "fr", "hi", "hr", "hu", "id", "it", "ja", "ko", "lt", "nl", "no", "pl", "pt-BR", "ro", "ru", "sv-SE", "th", "tr", "uk", "vi", "zh-CN", "zh-TW",
    ];

    fn pick_one(name: &str) -> Option<String> {
        pick(&[name.to_string()], HAVE)
    }

    #[test]
    fn windows_languages_map_to_discords() {
        assert_eq!(pick_one("de-DE").as_deref(), Some("de"));
        assert_eq!(pick_one("de-AT").as_deref(), Some("de"));
        assert_eq!(pick_one("pt-PT").as_deref(), Some("pt-BR"));
        assert_eq!(pick_one("es-ES").as_deref(), Some("es-ES"));
        assert_eq!(pick_one("es-MX").as_deref(), Some("es-419"));
        assert_eq!(pick_one("zh-Hant-TW").as_deref(), Some("zh-TW"));
        assert_eq!(pick_one("zh-HK").as_deref(), Some("zh-TW"));
        assert_eq!(pick_one("zh-Hans-CN").as_deref(), Some("zh-CN"));
        assert_eq!(pick_one("nb-NO").as_deref(), Some("no"));
        assert_eq!(pick_one("sv-FI").as_deref(), Some("sv-SE"));
        assert_eq!(pick_one("en-US").as_deref(), Some("en-US"));
        assert_eq!(pick_one("en-GB"), None);
        assert_eq!(pick_one("en-AU"), None);
        // A language RustCord lacks gives way to the next one Windows lists.
        assert_eq!(pick(&["ca-ES".into(), "es-ES".into()], HAVE).as_deref(), Some("es-ES"));
        assert_eq!(pick(&["ar-SA".into()], HAVE), None);
    }

    #[test]
    fn placeholders_are_filled_once() {
        assert_eq!(fill("Couldn't write {path}: {e}", &[("path", r"C:\{e}"), ("e", "denied")]), r"Couldn't write C:\{e}: denied");
        assert_eq!(fill("{free} free on {drive}", &[("free", "2 GB"), ("drive", "C:")]), "2 GB free on C:");
        assert_eq!(fill("a {missing} b {", &[]), "a {missing} b {");
    }

    #[test]
    fn translation_files_are_read() {
        let pairs = parse("\u{feff}{\r\n  \"Close\": \"Schlie\\u00dfen\",\r\n  \"A \\\"b\\\"\": \"\\ud83d\\ude00\"\r\n}\r\n").unwrap();
        assert_eq!(pairs, vec![("Close".into(), "Schließen".into()), ("A \"b\"".into(), "😀".into())]);
        assert!(parse("{\"a\": \"b\"} x").is_none());
        assert!(parse("{\"a\": 1}").is_none());
    }

    /// Every word the windows show has its translation in every language,
    /// with the same `{name}`s, and nothing else is translated.
    #[test]
    fn every_language_has_every_word() {
        let sources = [include_str!("main.rs"), include_str!("ui.rs"), include_str!("lib.rs"), include_str!("bin/uninstall.rs")];
        let mut used = std::collections::BTreeSet::new();
        for source in sources {
            for call in ["tr(\"", "trf(\""] {
                for (at, _) in source.match_indices(call) {
                    let start = at + call.len();
                    let end = start + source[start..].find('"').unwrap();
                    used.insert(source[start..end].replace("\\u{2026}", "\u{2026}").replace("\\u{b7}", "\u{b7}"));
                }
            }
        }
        assert!(used.len() > 60, "{} words found", used.len());
        let names = |s: &str| {
            let mut n: Vec<String> = s.match_indices('{').filter_map(|(i, _)| Some(s[i + 1..i + 1 + s[i + 1..].find('}')?].to_string())).collect();
            n.sort();
            n
        };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n");
        let mut files = 0;
        for file in std::fs::read_dir(&dir).unwrap().flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            let words: HashMap<String, String> = parse(&std::fs::read_to_string(file.path()).unwrap()).unwrap_or_else(|| panic!("{name} isn't readable")).into_iter().collect();
            files += 1;
            for (english, text) in &words {
                assert!(used.contains(english), "{name}: \"{english}\" isn't shown anywhere");
                assert_eq!(names(english), names(text), "{name}: \"{english}\"");
                // (The window's title is what comes before it: "RustCord Setup".)
                assert_eq!(english.contains(" \u{b7} "), text.contains(" \u{b7} "), "{name}: \"{english}\"");
            }
            if name != "en-US.json" {
                for english in &used {
                    assert!(words.contains_key(english), "{name} lacks \"{english}\"");
                }
            }
        }
        assert_eq!(files, 31);
    }
}
