//! Vencord / BetterDiscord theme translator.
//!
//! Discord themes are CSS, and most of what they change is a set of CSS custom
//! properties (`--background-primary`, `--text-normal`, …). RustCord has no
//! CSS engine, but it can read those variables, resolve `var()`, `calc()`,
//! `hsl()` and friends, and map the results onto its native palette. The
//! font a theme names is read too (`font-family`, `--font-primary`) and
//! looked up among the PC's fonts by the app, and so is the wallpaper
//! (`--background-image`), which the app lays behind see-through panels.
//! Layout rules (sizes, positions) can't be translated.

use std::collections::{BTreeMap, HashMap};

pub type Rgba = [u8; 4];

/// (slot, human label, CSS variables in priority order). Discord's own
/// variables come first; after them, what ClearVision names its colours
/// (`--main-color`, `--normal-text`, …), as most of its look is set through
/// Discord's class names, which RustCord doesn't have.
pub const SLOTS: &[(&str, &str, &[&str])] = &[
    ("bg_primary", "Chat background", &["--background-primary", "--background-base-lower", "--bg-base-primary"]),
    ("bg_secondary", "Channel list", &["--background-secondary", "--background-base-lowest", "--bg-base-secondary"]),
    ("bg_secondary_alt", "User panel", &["--background-secondary-alt", "--bg-base-tertiary"]),
    ("bg_tertiary", "Server list", &["--background-tertiary", "--background-base-lowest", "--bg-base-tertiary"]),
    ("bg_floating", "Menus & popups", &["--background-floating", "--background-surface-high", "--bg-surface-overlay"]),
    ("bg_hover", "Hovered item", &["--background-modifier-hover", "--bg-mod-faint"]),
    ("bg_selected", "Selected item", &["--background-modifier-selected", "--bg-mod-strong"]),
    ("bg_message_hover", "Hovered message", &["--background-message-hover"]),
    ("bg_mentioned", "Mentioned message", &["--background-mentioned"]),
    ("input_bg", "Message box", &["--channeltextarea-background", "--input-background", "--bg-base-secondary"]),
    ("text_normal", "Text", &["--text-normal", "--text-default", "--normal-text"]),
    ("text_muted", "Muted text", &["--text-muted", "--muted-text"]),
    ("header_primary", "Headings", &["--header-primary", "--text-strong"]),
    ("header_secondary", "Subheadings", &["--header-secondary", "--text-subtle"]),
    ("interactive_normal", "Channel names", &["--interactive-normal", "--interactive-icon-default"]),
    ("interactive_hover", "Hovered channel", &["--interactive-hover", "--interactive-icon-hover"]),
    ("interactive_active", "Selected channel", &["--interactive-active", "--interactive-icon-active"]),
    ("interactive_muted", "Muted channel", &["--interactive-muted"]),
    ("text_link", "Links", &["--text-link", "--main-color"]),
    ("accent", "Accent", &["--brand-experiment", "--brand-500", "--bg-brand", "--brand-experiment-500", "--main-color"]),
    ("danger", "Danger", &["--status-danger", "--text-danger", "--red-400", "--danger-color"]),
];

#[derive(Clone, Debug, Default)]
pub struct Palette(pub BTreeMap<&'static str, Rgba>);

impl Palette {
    pub fn get(&self, slot: &str) -> Option<Rgba> {
        self.0.get(slot).copied()
    }
}

#[derive(Clone, Debug)]
pub struct Mapped {
    pub slot: &'static str,
    pub label: &'static str,
    pub variable: String,
    pub color: Rgba,
}

#[derive(Clone, Debug, Default)]
pub struct Translation {
    pub palette: Palette,
    pub mapped: Vec<Mapped>,
    pub variables_found: usize,
    pub warnings: Vec<String>,
    pub fonts: Fonts,
    /// The picture the theme lays behind everything (an https:// link).
    pub wallpaper: Option<String>,
}

/// What a BetterDiscord theme's opening comment says about it (`@name`,
/// `@author`, `@description`, `@version`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub name: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub version: Option<String>,
}

/// How far into a file its header is looked for, and how long one of its
/// values may be.
const META_BYTES: usize = 8192;
const META_VALUE_CHARS: usize = 300;

/// The theme's header, from the comment the file opens with. Empty for a file
/// without one (QuickCSS, most Vencord themes).
pub fn meta(css: &str) -> Meta {
    let mut m = Meta::default();
    let head = css.trim_start_matches('\u{feff}').trim_start();
    let Some(body) = head.strip_prefix("/*") else { return m };
    let mut cut = body.find("*/").unwrap_or(body.len()).min(META_BYTES);
    while !body.is_char_boundary(cut) {
        cut -= 1;
    }
    for line in body[..cut].lines() {
        let Some(rest) = line.trim().trim_start_matches('*').trim().strip_prefix('@') else { continue };
        let (key, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let value: String = value.trim().chars().take(META_VALUE_CHARS).collect();
        if value.is_empty() {
            continue;
        }
        let slot = match key {
            "name" => &mut m.name,
            "author" => &mut m.author,
            "description" => &mut m.description,
            "version" => &mut m.version,
            _ => continue,
        };
        slot.get_or_insert(value);
    }
    m
}

/// The theme's wallpaper: `--background-image: url(https://…)`, as
/// ClearVision and the "glass" themes name it. Only https:// pictures.
fn wallpaper(vars: &HashMap<String, String>) -> Option<String> {
    let value = resolve(vars.get("--background-image")?, vars, 0);
    let start = value.find("url(")? + 4;
    let end = matching_paren(&value, start)?;
    let url = value[start..end].trim().trim_matches(['"', '\'']).trim();
    (url.starts_with("https://") && url.len() <= 2048 && !url.contains(char::is_whitespace)).then(|| url.to_string())
}

/// URLs from `@import` rules, for the client to fetch and prepend.
pub fn extract_imports(css: &str) -> Vec<String> {
    let css = strip_comments(css);
    let mut out = Vec::new();
    for part in css.split("@import").skip(1) {
        let part = part.trim_start();
        let rest = part.strip_prefix("url(").unwrap_or(part).trim_start();
        let quote = rest.chars().next();
        let url: String = match quote {
            Some(q @ ('"' | '\'')) => rest[1..].chars().take_while(|c| *c != q).collect(),
            _ => rest.chars().take_while(|c| !matches!(c, ')' | ';' | ' ')).collect(),
        };
        // https only: a plain-http theme could be swapped by anyone on the network.
        if url.starts_with("https://") {
            out.push(url);
        }
    }
    out
}

/// [`translate_for`] RustCord's default base theme, Dark.
pub fn translate(css: &str) -> Translation {
    translate_for(css, "dark")
}

/// The theme's colours over `base`, RustCord's base theme ("dark", "ash",
/// "onyx" or "light"): where a theme gives each of Discord's themes colours
/// of their own, the base's are used.
pub fn translate_for(css: &str, base: &str) -> Translation {
    let css = strip_comments(css);
    let vars = collect_vars(&css, base_class(base));
    let mut t = Translation { variables_found: vars.len(), fonts: collect_fonts(&css, &vars), wallpaper: wallpaper(&vars), ..Default::default() };

    for (slot, label, candidates) in SLOTS {
        for var in *candidates {
            let Some(raw) = vars.get(*var) else { continue };
            let resolved = resolve(raw, &vars, 0);
            match parse_color(&resolved) {
                Some(color) => {
                    t.palette.0.insert(slot, color);
                    t.mapped.push(Mapped { slot, label, variable: var.to_string(), color });
                    break;
                }
                None => t.warnings.push(format!("{var}: couldn't read \"{}\" as a color", raw.trim())),
            }
        }
    }
    t
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn is_root_like(selector: &str) -> bool {
    let s = selector.to_ascii_lowercase();
    let dark_or_global = [":root", "html", "body", ".theme-dark", ".theme-darker", ".theme-midnight", ".visual-refresh"]
        .iter()
        .any(|k| s.contains(k));
    let light_only = s.contains(".theme-light") && !s.contains(".theme-dark");
    dark_or_global && !light_only
}

/// Calls `f(selector, declarations)` for every innermost rule block, in
/// order (the rules inside `@media` and the like included).
fn each_rule(css: &str, mut f: impl FnMut(&str, &str)) {
    let bytes = css.as_bytes();
    let mut i = 0;
    let mut selector_start = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                // Find matching '}' for an innermost block (no nested '{').
                let body_start = i + 1;
                let mut j = body_start;
                while j < bytes.len() && bytes[j] != b'}' && bytes[j] != b'{' {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'}' {
                    f(&css[selector_start..i], &css[body_start..j]);
                    i = j + 1;
                    selector_start = i;
                    continue;
                }
                // A block containing nested blocks (@media etc): descend.
                selector_start = i + 1;
            }
            b'}' => selector_start = i + 1,
            _ => {}
        }
        i += 1;
    }
}

/// A rule's declarations: (property, value without `!important`).
fn declarations(body: &str) -> impl Iterator<Item = (&str, &str)> {
    body.split(';').filter_map(|decl| decl.split_once(':')).map(|(name, value)| (name.trim(), value.trim().trim_end_matches("!important").trim()))
}

/// The class Discord's web client gives the page for a RustCord base theme
/// (see `style::PRESETS`: Discord's Dark is `.theme-darker`).
fn base_class(base: &str) -> &'static str {
    match base {
        "ash" => "theme-dark",
        "onyx" => "theme-midnight",
        "light" => "theme-light",
        _ => "theme-darker",
    }
}

/// Whether a rule is for the page under the base theme whose class is
/// `class`: one of its selector's alternatives ends on that class (the
/// last one counts: `.theme-dark .theme-light` is a light island in a dark
/// page), or names no theme class and is the page's root.
fn for_base(selector: &str, class: &str) -> bool {
    let s = selector.to_ascii_lowercase().replace(":is(", ",").replace(":where(", ",").replace(')', ",");
    s.split(',').any(|alt| match alt.rfind(".theme-") {
        Some(i) => {
            let name = &alt[i + 1..];
            let end = name.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(name.len());
            &name[..end] == class
        }
        None => [":root", "html", "body", ".visual-refresh"].iter().any(|k| alt.contains(k)),
    })
}

/// Custom properties declared in root-like rule blocks. Later wins. Every
/// dark rule counts (a theme made for one dark theme colours them all), and
/// then the rules for the base theme, whose class is `class`, are laid over
/// them in their order, so QuickCSS's `:root` still comes last.
fn collect_vars(css: &str, class: &str) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    let mut take = |body: &str| {
        for (name, value) in declarations(body).filter(|(name, _)| name.starts_with("--")) {
            vars.insert(name.to_string(), value.to_string());
        }
    };
    each_rule(css, |selector, body| {
        if is_root_like(selector) {
            take(body);
        }
    });
    each_rule(css, |selector, body| {
        if for_base(selector, class) {
            take(body);
        }
    });
    vars
}

/// The fonts a theme asks for, as `font-family` lists in CSS order, before
/// anything is looked up. Empty: RustCord's own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fonts {
    /// The text font.
    pub text: Vec<String>,
    /// Code blocks and `inline code` (`--font-code`).
    pub code: Vec<String>,
}

/// The theme's fonts. `* { font-family }` sets every element's font and
/// wins; then `--font-primary` (`--font-display` without it), the one
/// Discord's own rules use; a `font-family` on `html`, `body` or `:root` comes
/// last, as Discord's rules set most elements' font over it.
fn collect_fonts(css: &str, vars: &HashMap<String, String>) -> Fonts {
    let (mut every, mut root) = (None, None);
    each_rule(css, |selector, body| {
        let every_element = selector.split(',').map(str::trim).any(|s| s == "*" || s.ends_with(" *"));
        if !every_element && !is_root_like(selector) {
            return;
        }
        for (_, value) in declarations(body).filter(|(name, _)| name.eq_ignore_ascii_case("font-family")) {
            *(if every_element { &mut every } else { &mut root }) = Some(value.to_string());
        }
    });
    let var = |names: &[&str]| names.iter().find_map(|n| vars.get(*n)).cloned();
    let list = |value: Option<String>| value.map(|v| families(&resolve(&v, vars, 0))).unwrap_or_default();
    Fonts { text: list(every.or_else(|| var(&["--font-primary", "--font-display"])).or(root)), code: list(var(&["--font-code"])) }
}

/// `"Fira Sans", Arial, sans-serif` → its families, unquoted. At most 16,
/// each at most 64 bytes long (a font's name, not a paragraph).
fn families(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |name: &str| {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if !name.is_empty() && name.len() <= 64 && out.len() < 16 {
            out.push(name);
        }
    };
    let (mut current, mut quote) = (String::new(), None);
    for c in list.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => quote = Some(c),
            (None, ',') => {
                push(&current);
                current.clear();
            }
            (None, c) => current.push(c),
        }
    }
    push(&current);
    out
}

/// Index of the ')' matching the '(' just before `start`.
fn matching_paren(s: &str, start: usize) -> Option<usize> {
    let mut depth = 1;
    for (i, c) in s[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// A resolved value longer than this is cut off: a theme whose variables
/// expand into each other many times over can't eat the memory.
const MAX_RESOLVED: usize = 4096;

/// Most `var()`s one value may substitute, counting those inside the
/// variables it uses: variables that fan out into each other (ten uses of the
/// next, twelve deep) would otherwise take hours while staying short.
const MAX_SUBSTITUTIONS: u32 = 2000;

/// Substitute `var(--x, fallback)` recursively. A variable that (through
/// others) refers to itself, nesting deeper than 12, or a value that needs
/// more than [`MAX_SUBSTITUTIONS`] resolves to nothing, as in a browser: a
/// theme can't make this loop or grow without end.
fn resolve(value: &str, vars: &HashMap<String, String>, depth: u8) -> String {
    let mut budget = MAX_SUBSTITUTIONS;
    resolve_in(value, vars, depth, &mut Vec::new(), &mut budget)
}

fn resolve_in<'a>(value: &str, vars: &'a HashMap<String, String>, depth: u8, stack: &mut Vec<&'a str>, budget: &mut u32) -> String {
    if depth > 12 {
        return String::new();
    }
    let mut out = value.to_string();
    while let Some(pos) = out.find("var(") {
        if out.len() > MAX_RESOLVED || *budget == 0 {
            return String::new();
        }
        *budget -= 1;
        let inner_start = pos + 4;
        let Some(end) = matching_paren(&out, inner_start) else { break };
        let inner = &out[inner_start..end];
        // Split at the first top-level comma.
        let mut level = 0;
        let mut split = None;
        for (i, c) in inner.char_indices() {
            match c {
                '(' => level += 1,
                ')' => level -= 1,
                ',' if level == 0 => {
                    split = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let (name, fallback) = match split {
            Some(i) => (inner[..i].trim(), Some(inner[i + 1..].trim())),
            None => (inner.trim(), None),
        };
        let replacement = match vars.get_key_value(name) {
            Some(_) if stack.iter().any(|s| *s == name) => String::new(),
            Some((key, v)) => {
                stack.push(key.as_str());
                let r = resolve_in(v, vars, depth + 1, stack, budget);
                stack.pop();
                r
            }
            None => fallback.map(|f| resolve_in(f, vars, depth + 1, stack, budget)).unwrap_or_default(),
        };
        out.replace_range(pos..=end, &replacement);
    }
    out
}

/// Evaluate every `calc(...)` in `s` to a plain number (keeping `%`/`deg`).
fn eval_calcs(s: &str) -> String {
    let mut out = s.to_string();
    while let Some(pos) = out.find("calc(") {
        let Some(end) = matching_paren(&out, pos + 5) else { break };
        let inner = out[pos + 5..end].to_string();
        let replacement = match Calc::new(&inner).eval() {
            Some((v, unit)) => format!("{v}{unit}"),
            None => inner,
        };
        out.replace_range(pos..=end, &replacement);
    }
    out
}

struct Calc<'a> {
    s: &'a [u8],
    i: usize,
    /// How many parentheses deep the parser is (it recurses per level).
    depth: u8,
}

impl<'a> Calc<'a> {
    fn new(s: &'a str) -> Self {
        Self { s: s.as_bytes(), i: 0, depth: 0 }
    }

    fn eval(mut self) -> Option<(f64, &'static str)> {
        let v = self.expr()?;
        self.ws();
        (self.i == self.s.len()).then_some(v)
    }

    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn expr(&mut self) -> Option<(f64, &'static str)> {
        let (mut v, mut unit) = self.term()?;
        loop {
            self.ws();
            let Some(&op) = self.s.get(self.i) else { return Some((v, unit)) };
            if op != b'+' && op != b'-' {
                return Some((v, unit));
            }
            self.i += 1;
            let (r, u) = self.term()?;
            v = if op == b'+' { v + r } else { v - r };
            if unit.is_empty() {
                unit = u;
            }
        }
    }

    fn term(&mut self) -> Option<(f64, &'static str)> {
        let (mut v, mut unit) = self.factor()?;
        loop {
            self.ws();
            let Some(&op) = self.s.get(self.i) else { return Some((v, unit)) };
            if op != b'*' && op != b'/' {
                return Some((v, unit));
            }
            self.i += 1;
            let (r, u) = self.factor()?;
            v = if op == b'*' { v * r } else if r != 0.0 { v / r } else { return None };
            if unit.is_empty() {
                unit = u;
            }
        }
    }

    fn factor(&mut self) -> Option<(f64, &'static str)> {
        self.ws();
        if self.s.get(self.i) == Some(&b'(') {
            // No real theme nests this far; a hostile one mustn't run the
            // stack out.
            if self.depth >= 32 {
                return None;
            }
            self.i += 1;
            self.depth += 1;
            let v = self.expr()?;
            self.depth -= 1;
            self.ws();
            if self.s.get(self.i) != Some(&b')') {
                return None;
            }
            self.i += 1;
            return Some(v);
        }
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.') {
            self.i += 1;
        }
        let num: f64 = std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()?;
        let unit_start = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphabetic() || self.s[self.i] == b'%') {
            self.i += 1;
        }
        let unit = match &self.s[unit_start..self.i] {
            b"%" => "%",
            b"deg" => "deg",
            _ => "",
        };
        Some((num, unit))
    }
}

/// Parse a CSS color. Supports hex, rgb[a](), hsl[a]() (both comma and space
/// syntax, with `/ alpha`, and relative colours: `hsl(from #2780e6 h s l / .5)`)
/// and a few keywords.
pub fn parse_color(input: &str) -> Option<Rgba> {
    parse_color_in(input, 0)
}

/// [`parse_color`], `depth` relative colours deep.
fn parse_color_in(input: &str, depth: u8) -> Option<Rgba> {
    // Longer than any colour is written: not worth the parsing.
    if input.len() > 1024 || depth > 4 {
        return None;
    }
    let lower = input.trim().to_ascii_lowercase();
    if let Some(relative) = relative_color(&lower, depth) {
        return relative;
    }
    let s = eval_calcs(&lower);
    let s = s.trim();

    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    match s {
        "transparent" => return Some([0, 0, 0, 0]),
        "white" => return Some([255, 255, 255, 255]),
        "black" => return Some([0, 0, 0, 255]),
        _ => {}
    }

    let open = s.find('(')?;
    let func = &s[..open];
    let close = s.rfind(')')?;
    let args: Vec<&str> = s[open + 1..close]
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|a| !a.is_empty())
        .collect();
    if args.len() < 3 {
        return None;
    }
    let alpha = match args.get(3) {
        Some(a) => parse_alpha(a)?,
        None => 255,
    };

    match func {
        "rgb" | "rgba" => {
            let ch = |a: &str| -> Option<u8> {
                Some(if let Some(p) = a.strip_suffix('%') {
                    (p.parse::<f64>().ok()? * 2.55).round().clamp(0.0, 255.0) as u8
                } else {
                    a.parse::<f64>().ok()?.round().clamp(0.0, 255.0) as u8
                })
            };
            Some([ch(args[0])?, ch(args[1])?, ch(args[2])?, alpha])
        }
        "hsl" | "hsla" => {
            let h = args[0]
                .trim_end_matches("deg")
                .parse::<f64>()
                .ok()?;
            let pct = |a: &str| a.trim_end_matches('%').parse::<f64>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0));
            let (r, g, b) = hsl_to_rgb(h, pct(args[1])?, pct(args[2])?);
            Some([r, g, b, alpha])
        }
        _ => None,
    }
}

/// CSS's relative colour syntax, which ClearVision writes every colour in:
/// `hsl(from <colour> h calc(1 * s) l / alpha)`, where the letters stand
/// for the channels of the colour after `from`. `None`: not that syntax
/// (`Some(None)`: that syntax, but not a colour RustCord can read).
fn relative_color(s: &str, depth: u8) -> Option<Option<Rgba>> {
    let open = s.find('(')?;
    let func = s[..open].trim();
    if !matches!(func, "hsl" | "hsla" | "rgb" | "rgba") {
        return None;
    }
    let close = matching_paren(s, open + 1)?;
    let rest = s[open + 1..close].trim_start().strip_prefix("from")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    // The colour it starts from: a function to its ')', or one word.
    let origin_end = match rest.find(|c: char| c.is_whitespace() || c == '(') {
        Some(i) if rest[i..].starts_with('(') => matching_paren(rest, i + 1).map_or(rest.len(), |end| end + 1),
        Some(i) => i,
        None => rest.len(),
    };
    Some(parse_color_in(&rest[..origin_end], depth + 1).and_then(|[r, g, b, a]| {
        let alpha = a as f64 / 255.0;
        let channels: [(&str, f64); 4] = if func.starts_with("hsl") {
            let (h, sat, l) = rgb_to_hsl(r, g, b);
            [("h", h), ("s", sat * 100.0), ("l", l * 100.0), ("alpha", alpha)]
        } else {
            [("r", r as f64), ("g", g as f64), ("b", b as f64), ("alpha", alpha)]
        };
        let mut filled = fill_channels(&rest[origin_end..], &channels);
        // (Without its own alpha, the colour keeps the one it started from.)
        if !filled.contains('/') {
            filled.push_str(&format!(" / {alpha}"));
        }
        parse_color_in(&format!("{func}({filled})"), depth + 1)
    }))
}

/// `channels`' letters in `s` replaced by their values (whole words only:
/// the `deg` of `30deg` and `calc` stay).
fn fill_channels(s: &str, channels: &[(&str, f64)]) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let after_number = out.ends_with(|p: char| p.is_ascii_alphanumeric() || p == '.' || p == '%');
        if c.is_ascii_alphabetic() && !after_number {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(rest.len());
            let word = &rest[..end];
            match channels.iter().find(|(name, _)| *name == word) {
                Some((_, v)) => out.push_str(&format!("{}", (v * 1000.0).round() / 1000.0)),
                None => out.push_str(word),
            }
            rest = &rest[end..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// (hue in degrees, saturation 0–1, lightness 0–1).
fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn parse_alpha(a: &str) -> Option<u8> {
    let v = match a.strip_suffix('%') {
        Some(p) => p.parse::<f64>().ok()? / 100.0,
        None => a.parse::<f64>().ok()?,
    };
    Some((v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn parse_hex(hex: &str) -> Option<Rgba> {
    let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|d| d * 17);
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    match hex.len() {
        3 => Some([digit(0)?, digit(1)?, digit(2)?, 255]),
        4 => Some([digit(0)?, digit(1)?, digit(2)?, digit(3)?]),
        6 => Some([pair(0)?, pair(2)?, pair(4)?, 255]),
        8 => Some([pair(0)?, pair(2)?, pair(4)?, pair(6)?]),
        _ => None,
    }
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0) / 360.0;
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let c = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    (c(hue(h + 1.0 / 3.0)), c(hue(h)), c(hue(h - 1.0 / 3.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse_color("#fff"), Some([255, 255, 255, 255]));
        assert_eq!(parse_color("#11223380"), Some([0x11, 0x22, 0x33, 0x80]));
        assert_eq!(parse_color("rgba(10, 20, 30, 0.5)"), Some([10, 20, 30, 128]));
        assert_eq!(parse_color("rgb(10 20 30 / 50%)"), Some([10, 20, 30, 128]));
        assert_eq!(parse_color("hsl(0, 100%, 50%)"), Some([255, 0, 0, 255]));
        assert_eq!(parse_color("hsl(220 calc(1*7.7%) 22.9% / 1)"), Some([54, 57, 63, 255]));
    }

    #[test]
    fn hostile_values_are_given_up_on() {
        // Variables that fan out while staying empty: 10^12 substitutions
        // without the budget.
        let mut vars: HashMap<String, String> =
            (0..12).map(|i| (format!("--e{i}"), format!("var(--e{}) ", i + 1).repeat(10).trim().to_string())).collect();
        vars.insert("--e12".into(), String::new());
        let started = std::time::Instant::now();
        assert_eq!(resolve("var(--e0)", &vars, 0).trim(), "");
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        // Parentheses nested past what the stack would hold.
        let deep = format!("calc({}1{})", "(".repeat(200), ")".repeat(200));
        assert_eq!(parse_color(&deep), None);
        assert_eq!(Calc::new(&format!("{}1{}", "(".repeat(100), ")".repeat(100))).eval(), None);
        assert_eq!(parse_color(&format!("calc({}1{})", "(".repeat(100_000), ")".repeat(100_000))), None);
    }

    #[test]
    fn self_referring_and_exploding_variables_resolve_quickly() {
        let vars: HashMap<String, String> = [
            ("--loop", "var(--loop)"),
            ("--a", "var(--b)"),
            ("--b", "var(--a) red"),
            ("--x0", "var(--x1) var(--x1) var(--x1) var(--x1)"),
            ("--x1", "var(--x2) var(--x2) var(--x2) var(--x2)"),
            ("--x2", "var(--x3) var(--x3) var(--x3) var(--x3)"),
            ("--x3", "var(--x4) var(--x4) var(--x4) var(--x4)"),
            ("--x4", "var(--x5) var(--x5) var(--x5) var(--x5)"),
            ("--x5", "var(--x6) var(--x6) var(--x6) var(--x6)"),
            ("--x6", "#123456"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let started = std::time::Instant::now();
        assert_eq!(resolve("var(--loop)", &vars, 0), "");
        assert_eq!(resolve("var(--a)", &vars, 0).trim(), "red");
        assert!(resolve("var(--x0)", &vars, 0).len() <= MAX_RESOLVED + 64);
        assert_eq!(resolve("var(--missing, blue)", &vars, 0), "blue");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // The one-liner from the audit no longer hangs.
        let t = translate(":root{--background-primary: var(--background-primary)}");
        assert!(t.variables_found >= 1);
        assert!(extract_imports("@import url('http://evil.example/x.css');").is_empty());
    }

    #[test]
    fn translates_vencord_style_theme() {
        let css = r#"
            @import url("https://example.com/base.css");
            /* comment { --background-primary: red; } */
            :root { --saturation-factor: 1; --primary-630-hsl: 220 calc(var(--saturation-factor, 1)*7.7%) 22.9%; }
            .theme-dark {
                --background-primary: hsl(var(--primary-630-hsl) / 1) !important;
                --text-normal: #e0e0e0;
                --brand-experiment: var(--my-accent, #ff00ff);
            }
            .theme-light { --background-secondary: #ffffff; }
            @media (min-width: 10px) { :root { --background-tertiary: rgb(1,2,3); } }
        "#;
        assert_eq!(extract_imports(css), vec!["https://example.com/base.css"]);
        let t = translate(css);
        assert_eq!(t.palette.get("bg_primary"), Some([54, 57, 63, 255]));
        assert_eq!(t.palette.get("text_normal"), Some([0xe0, 0xe0, 0xe0, 255]));
        assert_eq!(t.palette.get("accent"), Some([255, 0, 255, 255]));
        assert_eq!(t.palette.get("bg_tertiary"), Some([1, 2, 3, 255]));
        assert_eq!(t.palette.get("bg_secondary"), None, "light-only rules are ignored");
        assert_eq!(t.fonts, Fonts::default(), "no font named");
    }

    #[test]
    fn relative_colours() {
        // ClearVision's way: the origin's channels through calc().
        assert_eq!(parse_color("hsl(from #2780e6 h calc(1 * s) l/alpha)"), parse_color("#2780e6"));
        assert_eq!(parse_color("hsl(from #2780e6 h s l / .5)").map(|c| c[3]), Some(128));
        assert_eq!(parse_color("rgb(from rgba(0, 0, 0, 0.4) r g b)"), Some([0, 0, 0, 102]));
        assert_eq!(parse_color("rgb(from #102030 calc(r + 1) g b / 1)"), Some([0x11, 0x20, 0x30, 255]));
        assert_eq!(parse_color("hsl(from hsl(from #fff h s l) h s calc(l - 50))"), Some([128, 128, 128, 255]));
        // The `deg` of a number isn't a channel.
        assert_eq!(parse_color("hsl(from #000 120deg 100 50)"), Some([0, 255, 0, 255]));
        assert_eq!(parse_color("hsl(from nonsense h s l)"), None);
        // Letters that grow into long numbers stop at the length limit.
        assert_eq!(parse_color(&format!("hsl(from #2780e6 {})", "s ".repeat(400))), None);
        let nested = format!("{}#fff{}", "hsl(from ".repeat(50), " h s l)".repeat(50));
        assert_eq!(parse_color(&nested), None);
    }

    #[test]
    fn translates_clearvision() {
        // Its settings file and the shape of its main.css.
        let css = r#"
            :root {
              --main-color: #8728e6;
              --danger-color: #982929;
              --background-image: url(https://example.com/wall.jpg);
            }
            :root { --hsl-main-color: hsl(from var(--main-color) h calc(var(--saturation-factor, 1) * s) l/alpha); }
            :is(.theme-dark,.theme-light .theme-dark) { --normal-text: #d8d8db; --muted-text: #aeaeb4; }
            :is(.theme-light,.theme-dark):is(.theme-light,.theme-dark) {
              --text-default: hsl(from var(--normal-text) h calc(var(--saturation-factor, 1) * s) l/alpha);
              --text-link: var(--hsl-main-color);
            }
        "#;
        let t = translate(css);
        assert_eq!(t.palette.get("accent"), Some([0x87, 0x28, 0xe6, 255]));
        assert_eq!(t.palette.get("text_link"), Some([0x87, 0x28, 0xe6, 255]));
        assert_eq!(t.palette.get("danger"), Some([0x98, 0x29, 0x29, 255]));
        assert_eq!(t.palette.get("text_normal"), Some([0xd8, 0xd8, 0xdb, 255]));
        assert_eq!(t.palette.get("text_muted"), Some([0xae, 0xae, 0xb4, 255]));
        assert_eq!(t.wallpaper.as_deref(), Some("https://example.com/wall.jpg"));
    }

    #[test]
    fn the_base_themes_own_colours_win() {
        // ClearVision's shape: one rule per Discord theme, Onyx's last.
        let css = r#"
            :is(.theme-light,.theme-dark .theme-light) { --normal-text: #111111; }
            :is(.theme-dark,.theme-light .theme-dark) { --normal-text: #aaaaaa; }
            :is(.theme-darker,.theme-light .theme-darker) { --normal-text: #bbbbbb; }
            :is(.theme-midnight,.theme-light .theme-midnight) { --normal-text: #cccccc; }
        "#;
        let text = |base: &str| translate_for(css, base).palette.get("text_normal");
        assert_eq!(text("dark"), Some([0xbb, 0xbb, 0xbb, 255]));
        assert_eq!(text("ash"), Some([0xaa, 0xaa, 0xaa, 255]));
        assert_eq!(text("onyx"), Some([0xcc, 0xcc, 0xcc, 255]));
        // A theme for one dark theme still colours the others, and QuickCSS's
        // :root after it wins.
        let only_ash = ".theme-dark { --text-normal: #aaaaaa; --accent-x: 1 }";
        assert_eq!(translate_for(only_ash, "onyx").palette.get("text_normal"), Some([0xaa, 0xaa, 0xaa, 255]));
        let quick = format!("{only_ash}\n:root {{ --text-normal: #123456; }}");
        assert_eq!(translate_for(&quick, "ash").palette.get("text_normal"), Some([0x12, 0x34, 0x56, 255]));
    }

    #[test]
    fn wallpapers_are_https_pictures_only() {
        let wall = |css: &str| translate(css).wallpaper;
        assert_eq!(wall(r#":root { --background-image: url("https://a.example/b c.png"); }"#), None);
        assert_eq!(wall(":root { --background-image: url('http://a.example/b.png'); }"), None);
        assert_eq!(wall(":root { --background-image: none; }"), None);
        assert_eq!(wall(":root { --bg: url(https://a.example/b.png); --background-image: var(--bg); }").as_deref(), Some("https://a.example/b.png"));
        assert_eq!(wall(":root { --background-image: linear-gradient(red, blue), url( 'https://a.example/c.webp' ); }").as_deref(), Some("https://a.example/c.webp"));
    }

    #[test]
    fn reads_a_theme_header() {
        let css = "\u{feff}/**\n * @name ClearVision V7 for BetterDiscord\n * @author ClearVision Team\n * @version 7.0.1\n * @description Highly customizable theme.\n * @name Second\n */\n:root{}";
        let m = meta(css);
        assert_eq!(m.name.as_deref(), Some("ClearVision V7 for BetterDiscord"));
        assert_eq!(m.author.as_deref(), Some("ClearVision Team"));
        assert_eq!(m.version.as_deref(), Some("7.0.1"));
        assert_eq!(m.description.as_deref(), Some("Highly customizable theme."));
        assert_eq!(meta(":root { --a: 1 } /** @name Late */"), Meta::default());
        assert_eq!(meta("/* no tags */"), Meta::default());
        // An unclosed comment stops at the byte limit, mid-character or not.
        let long = format!("/**\n * @name {}", "é".repeat(10_000));
        assert_eq!(meta(&long).name.map(|n| n.chars().count()), Some(META_VALUE_CHARS));
    }

    #[test]
    fn reads_the_font_a_theme_names() {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // The QuickCSS of issue #45.
        let t = translate(r#"* { font-family: "FreeSerif", Helvetica, Arial, sans-serif; }"#);
        assert_eq!(t.fonts.text, list(&["FreeSerif", "Helvetica", "Arial", "sans-serif"]));
        // Discord's own variables, through var() and with !important.
        let t = translate(":root { --my-font: 'Fira Sans'; --font-primary: var(--my-font), sans-serif !important; --font-code: Consolas; }");
        assert_eq!((t.fonts.text, t.fonts.code), (list(&["Fira Sans", "sans-serif"]), list(&["Consolas"])));
        // `*` wins over --font-primary, which wins over body; later wins.
        let t = translate("body { font-family: A; } :root { --font-primary: B; } * { font-family: C; } * { font-family: D; }");
        assert_eq!(t.fonts.text, list(&["D"]));
        let t = translate("body { font-family: A; } .theme-light { --font-primary: B; }");
        assert_eq!(t.fonts.text, list(&["A"]));
        // Rules for other elements don't set RustCord's font.
        assert!(translate(".message { font-family: A; } h1 { font-family: B }").fonts.text.is_empty());
        // Names stay names: whitespace folded, the absurd dropped.
        assert_eq!(families(&format!("  Comic   Sans MS ,, {} ", "x".repeat(65))), list(&["Comic Sans MS"]));
        assert_eq!(families(&"a,".repeat(40)).len(), 16);
    }
}
