//! Settings → Themes' folder, like Vencord's: the theme files (.css) in it
//! are listed there, and one of them can be switched on. A file picked with
//! "Add a Theme File…" or dropped onto the page is copied in.

use std::io::Read;
use std::path::{Path, PathBuf};

/// A theme file in the folder.
#[derive(Clone, Debug)]
pub struct LocalTheme {
    pub path: PathBuf,
    /// Its file name, as shown when the theme names itself nothing.
    pub file: String,
    pub meta: rencord::theme::Meta,
}

impl LocalTheme {
    /// The theme's own name, else its file name without `.css`
    /// (BetterDiscord's are named `X.theme.css`).
    pub fn name(&self) -> &str {
        match &self.meta.name {
            Some(name) => name,
            None => self.file.strip_suffix(".css").map(|f| f.strip_suffix(".theme").unwrap_or(f)).unwrap_or(&self.file),
        }
    }
}

/// The most files listed: a folder of thousands isn't a themes folder.
const MAX_LISTED: usize = 200;
/// A theme file over this size isn't one (the same limit as a theme's link).
pub const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// How much of each file is read for its header.
const HEADER_BYTES: u64 = 8192;

/// `themes` in RustCord's config folder.
pub fn dir() -> Option<PathBuf> {
    crate::paths::config_dir().map(|d| d.join("themes"))
}

/// The folder, made if it isn't there yet.
pub fn ensure_dir() -> std::io::Result<PathBuf> {
    let dir = dir().ok_or_else(|| std::io::Error::other("RustCord has no config folder"))?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Whether `path` names a .css file.
pub fn is_css(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("css"))
}

/// The theme files in the folder, by name. Reads only each file's first few
/// KB (for its `@name`, `@author`, …).
pub fn list() -> Vec<LocalTheme> {
    let Some(entries) = dir().and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
    let mut themes: Vec<LocalTheme> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()) && is_css(&e.path()))
        .take(MAX_LISTED)
        .map(|e| {
            let path = e.path();
            LocalTheme { meta: header(&path), file: e.file_name().to_string_lossy().into_owned(), path }
        })
        .collect();
    themes.sort_by_cached_key(|t| t.name().to_lowercase());
    themes
}

fn header(path: &Path) -> rencord::theme::Meta {
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(HEADER_BYTES).read_to_end(&mut start));
    match read {
        Ok(_) => rencord::theme::meta(&String::from_utf8_lossy(&start)),
        Err(_) => rencord::theme::Meta::default(),
    }
}

/// Copy a theme file into the folder (over one of the same name: a newer
/// copy of the same theme). Where it is now.
pub fn add(from: &Path) -> Result<PathBuf, String> {
    if !is_css(from) {
        return Err(crate::i18n::tr("Only .css files are themes.").into());
    }
    let size = std::fs::metadata(from).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(crate::i18n::trf("The file is over {mb} MB, too big for a theme.", &[("mb", &(MAX_BYTES / (1024 * 1024)))]));
    }
    let dir = ensure_dir().map_err(|e| e.to_string())?;
    let name = from.file_name().ok_or_else(|| crate::i18n::tr("That isn't a file.").to_string())?;
    let to = dir.join(name);
    // (Already in the folder: nothing to copy.)
    let same = matches!((std::fs::canonicalize(from), std::fs::canonicalize(&to)), (Ok(a), Ok(b)) if a == b);
    if !same {
        std::fs::copy(from, &to).map_err(|e| e.to_string())?;
    }
    Ok(to)
}

/// What was typed or pasted into the theme box, as a link or a path: the
/// quotes Windows' "Copy as path" adds go, and a `file:///` link becomes
/// its path.
pub fn normalize_source(typed: &str) -> String {
    let s = typed.trim();
    let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s).trim();
    match s.strip_prefix("file:///") {
        Some(path) => percent_decode(if cfg!(windows) { path } else { &s["file://".len()..] }),
        None => s.to_string(),
    }
}

/// `%20` and the like back into the characters they stand for (only whole,
/// valid UTF-8 sequences; anything else stays as written).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).and_then(|b| hex(*b)), bytes.get(i + 2).and_then(|b| hex(*b))) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_paths_and_links() {
        assert_eq!(normalize_source(r#"  "C:\Users\a\Downloads\Clear Vision.theme.css"  "#), r"C:\Users\a\Downloads\Clear Vision.theme.css");
        assert_eq!(normalize_source("https://example.com/a.css"), "https://example.com/a.css");
        assert_eq!(normalize_source("\"\""), "");
        if cfg!(windows) {
            assert_eq!(normalize_source("file:///C:/Users/a/My%20Theme.css"), "C:/Users/a/My Theme.css");
        } else {
            assert_eq!(normalize_source("file:///home/a/My%20Theme.css"), "/home/a/My Theme.css");
        }
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%C3%A9%zz"), "é%zz");
        assert_eq!(percent_decode("%FF"), "%FF");
    }

    #[test]
    fn names_without_a_header() {
        let theme = |file: &str, name: Option<&str>| LocalTheme { path: PathBuf::new(), file: file.into(), meta: rencord::theme::Meta { name: name.map(String::from), ..Default::default() } };
        assert_eq!(theme("ClearVision.theme.css", None).name(), "ClearVision");
        assert_eq!(theme("midnight.css", None).name(), "midnight");
        assert_eq!(theme("x.css", Some("Frosted Glass")).name(), "Frosted Glass");
        assert!(is_css(Path::new("a.CSS")) && !is_css(Path::new("a.css.exe")));
    }
}
