//! Discord's plaintext file previews: a text or code attachment shows its
//! first lines in the chat (six, or up to a hundred expanded), highlighted
//! for its extension, with "View whole file", a language picker and a menu
//! (Download, Wrap Text, Render Markdown). Like Discord web, only the first
//! 50 KB of a file is ever fetched (one Range request when the card is first
//! drawn); a few recent files stay in memory.

use super::chat::UiAction;
use super::guild_menu::{draw_menu, Row};
use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::style::{icon, icon_font, Theme};
use discord::model::{Attachment, Message};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Galley, Order, Pos2, Rect, Rounding, ScrollArea, Sense, Stroke, TextEdit, Ui};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// Discord web asks for bytes 0–50000 of a file.
pub const PREVIEW_BYTES: usize = 50_001;
const COLLAPSED_LINES: usize = 6;
const EXPANDED_LINES: usize = 100;
/// Files kept in memory (each at most 50 KB).
const KEPT: usize = 24;

/// What Discord previews: a file whose name ends in one of highlight.js's
/// language names or aliases (Discord web's list, case and all).
const EXTENSIONS: &[&str] = &[
    "1c", "4d", "SAS", "abnf", "accesslog", "actionscript", "ada", "adoc", "alan", "angelscript", "ansi", "apache", "apacheconf", "applescript",
    "arcade", "arduino", "arm", "armasm", "as", "asc", "asciidoc", "aspectj", "ass", "atom", "autohotkey", "autoit", "avrasm", "awk", "axapta",
    "bash", "basic", "bat", "bbcode", "bf", "bind", "blade", "bnf", "brainfuck", "c", "c++", "cal", "capnp", "capnproto", "cc", "chaos", "chapel",
    "chpl", "cisco", "clj", "clojure", "cls", "cmake", "cmake.in", "cmd", "coffee", "coffeescript", "console", "coq", "cos", "cpc", "cpp", "cr",
    "craftcms", "crm", "crmsh", "crystal", "cs", "csharp", "cshtml", "cson", "csp", "css", "csv", "cxx", "cypher", "d", "dart", "delphi", "dfm",
    "diff", "django", "dns", "docker", "dockerfile", "dos", "dpr", "dsconfig", "dst", "dts", "dust", "dylan", "ebnf", "elixir", "elm", "erl",
    "erlang", "ex", "extempore", "f90", "f95", "fix", "fortran", "freepascal", "fs", "fsharp", "gams", "gauss", "gawk", "gcode", "gdscript",
    "gemspec", "gf", "gherkin", "glsl", "gms", "gn", "gni", "go", "godot", "golang", "golo", "gololang", "gradle", "graph", "groovy", "gss", "gyp",
    "h", "h++", "haml", "handlebars", "haskell", "haxe", "hbs", "hcl", "hh", "hpp", "hs", "html", "html.handlebars", "html.hbs", "http", "https",
    "hx", "hxx", "hy", "hylang", "i", "i7", "iced", "iecst", "inform7", "ini", "ino", "instances", "iol", "irb", "irpf90", "java", "javascript",
    "jinja", "jolie", "js", "json", "jsonc", "jsp", "jsx", "julia", "julia-repl", "k", "kaos", "kdb", "kotlin", "kt", "lasso", "lassoscript",
    "lazarus", "ldif", "leaf", "lean", "less", "lfm", "lisp", "livecodeserver", "livescript", "ln", "lock", "log", "lpr", "ls", "lua", "mak", "make",
    "makefile", "markdown", "mathematica", "matlab", "mawk", "maxima", "md", "mel", "mercury", "mirc", "mizar", "mk", "mkd", "mkdown", "ml", "mm",
    "mma", "mojolicious", "monkey", "moon", "moonscript", "mrc", "n1ql", "nawk", "nc", "never", "nginx", "nginxconf", "nim", "nimrod", "nix", "nsis",
    "obj-c", "obj-c++", "objc", "objective-c++", "objectivec", "ocaml", "ocl", "ol", "openscad", "osascript", "oxygene", "p21", "parser3", "pas",
    "pascal", "patch", "pcmk", "perl", "pf", "pf.conf", "pgsql", "php", "php3", "php4", "php5", "php6", "php7", "pl", "plaintext", "plist", "pm",
    "podspec", "pony", "postgres", "postgresql", "powershell", "pp", "processing", "profile", "prolog", "properties", "proto", "protobuf", "ps",
    "ps1", "puppet", "py", "pycon", "python", "python-repl", "qml", "r", "razor", "razor-cshtml", "rb", "re", "reasonml", "rebol", "red",
    "red-system", "redbol", "rf", "rib", "robot", "rpm", "rpm-spec", "rpm-specfile", "rs", "rsl", "rss", "ruby", "ruleslanguage", "rust", "sas", "sc",
    "scad", "scala", "scheme", "sci", "scilab", "scl", "scss", "sh", "shell", "shexc", "smali", "smalltalk", "sml", "sol", "solidity", "spec",
    "specfile", "sql", "srt", "ssa", "st", "stan", "stanfuncs", "stata", "step", "stp", "structured-text", "styl", "stylus", "subunit",
    "supercollider", "svelte", "svg", "swift", "tao", "tap", "tcl", "terraform", "tex", "text", "tf", "thor", "thrift", "tk", "toml", "tp", "ts",
    "tsql", "tsx", "ttml", "twig", "txt", "typescript", "unicorn-rails-log", "v", "vala", "vb", "vba", "vbnet", "vbs", "vbscript", "verilog", "vhdl",
    "vim", "vtt", "wl", "x++", "x86asm", "xhtml", "xjb", "xl", "xml", "xpath", "xq", "xquery", "xsd", "xsl", "xtlang", "xtm", "yaml", "yml", "zep",
    "zephir", "zone", "zsh",
];

/// The extension Discord takes the language from: what follows the last dot
/// (the whole name when there's none, so "Makefile" stays "Makefile").
fn extension(filename: &str) -> &str {
    filename.rsplit('.').next().unwrap_or(filename)
}

pub fn previewable(a: &Attachment) -> bool {
    !a.url.is_empty() && EXTENSIONS.binary_search(&extension(&a.filename)).is_ok()
}

fn is_markdown(lang: &str) -> bool {
    matches!(lang, "markdown" | "md" | "mkd" | "mkdown")
}

enum File {
    Pending,
    Ready { text: Arc<str>, left: u64, used: u64 },
    Failed,
}

/// The files fetched for previews, and their laid-out text.
#[derive(Default)]
pub struct TextPreviews {
    files: HashMap<String, File>,
    tick: u64,
    /// Laid-out text by (url, what's shown, language, wrap width, colour):
    /// highlighting and layout happen once, not every frame.
    galleys: RefCell<HashMap<(String, u8, String, u32, [u8; 4]), Arc<Galley>>>,
    /// The file open in "View whole file": its attachment and how it shows.
    full: Option<(Attachment, View)>,
}

impl TextPreviews {
    /// Whether `url` needs fetching (and remember that it's on its way).
    pub fn want(&mut self, url: &str) -> bool {
        if self.files.contains_key(url) {
            return false;
        }
        self.files.insert(url.to_string(), File::Pending);
        true
    }

    pub fn finish(&mut self, url: String, result: Result<(String, u64), String>) {
        self.tick += 1;
        let file = match result {
            Ok((text, left)) => File::Ready { text: Arc::from(text), left, used: self.tick },
            Err(e) => {
                log::debug!("text preview: {}: {e}", crate::net_images::log_url(&url));
                File::Failed
            }
        };
        self.files.insert(url, file);
        // The oldest go, with their layouts.
        while self.files.values().filter(|f| matches!(f, File::Ready { .. })).count() > KEPT {
            let oldest = self.files.iter().filter_map(|(u, f)| if let File::Ready { used, .. } = f { Some((*used, u.clone())) } else { None }).min();
            let Some((_, url)) = oldest else { break };
            self.files.remove(&url);
        }
        let files = &self.files;
        self.galleys.get_mut().retain(|k, _| files.contains_key(&k.0));
    }

    fn touch(&mut self, url: &str) {
        self.tick += 1;
        if let Some(File::Ready { used, .. }) = self.files.get_mut(url) {
            *used = self.tick;
        }
    }
}

/// How one preview shows (kept per attachment for the session).
#[derive(Clone, PartialEq)]
pub struct View {
    expanded: bool,
    wrap: bool,
    markdown: bool,
    lang: String,
}

impl View {
    fn new(a: &Attachment) -> Self {
        Self { expanded: false, wrap: true, markdown: true, lang: extension(&a.filename).to_string() }
    }
}

#[derive(Clone, Copy)]
enum MenuAct {
    Download,
    Wrap,
    Markdown,
}

/// The text shown and the notice after it ("... (3 KB left)"), as Discord
/// words them.
fn shown(text: &str, left: u64, lines: usize, limit: usize, expanded: bool) -> (String, String) {
    let whole = left == 0;
    let mut notice = String::new();
    if whole && expanded && lines > limit {
        notice = format!("\n... {}", trf("({lines} lines left)", &[("lines", &(lines - limit))]));
    } else if !whole {
        notice = format!("... {}", trf("({formattedBytes} left)", &[("formattedBytes", &size_label(left))]));
    }
    let end = text.match_indices('\n').nth(limit.saturating_sub(1)).map_or(text.len(), |(i, _)| i);
    (text[..end].to_string(), notice)
}

/// A size as Discord's previews put it: decimal units rounded up ("1 KB"
/// for 424 bytes), gigabytes to one decimal.
fn size_label(bytes: u64) -> String {
    let kb = (bytes as f64 / 1000.0).ceil();
    if kb < 1000.0 {
        return trf("{n} KB", &[("n", &kb)]);
    }
    let mb = (kb / 1000.0).ceil();
    if mb < 1000.0 {
        return trf("{n} MB", &[("n", &mb)]);
    }
    trf("{n} GB", &[("n", &((mb / 100.0).round() / 10.0))])
}

/// Discord's small vector icons that the icon font doesn't have: a chevron
/// (up or down), "</>" and the maximise corners.
fn paint_glyph(ui: &Ui, center: Pos2, kind: &str, color: Color32) {
    let p = ui.painter();
    let s = Stroke::new(1.75_f32, color);
    let at = |x: f32, y: f32| center + vec2(x, y);
    match kind {
        "up" => {
            p.add(egui::Shape::line(vec![at(-4.5, 2.25), at(0.0, -2.25), at(4.5, 2.25)], s));
        }
        "down" => {
            p.add(egui::Shape::line(vec![at(-4.5, -2.25), at(0.0, 2.25), at(4.5, -2.25)], s));
        }
        "code" => {
            p.add(egui::Shape::line(vec![at(-3.5, -4.5), at(-7.0, 0.0), at(-3.5, 4.5)], s));
            p.add(egui::Shape::line(vec![at(3.5, -4.5), at(7.0, 0.0), at(3.5, 4.5)], s));
            p.line_segment([at(1.5, -6.0), at(-1.5, 6.0)], s);
        }
        _ => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = at(6.0 * x, 6.0 * y);
                p.add(egui::Shape::line(vec![corner - vec2(0.0, 3.5 * y), corner, corner - vec2(3.5 * x, 0.0)], s));
            }
        }
    }
}

/// A 16 px footer icon (Discord's "sm" clickable): muted, brighter hovered.
fn footer_icon(ui: &mut Ui, t: &Theme, id: egui::Id, at: Pos2, kind: &str, tip: &str) -> egui::Response {
    let rect = Rect::from_center_size(at, vec2(18.0, 18.0));
    let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let color = if r.hovered() { t.interactive_hover } else { t.interactive_normal };
    if kind == "more" {
        ui.painter().text(at, Align2::CENTER_CENTER, icon::MORE, icon_font(18.0), color);
    } else {
        paint_glyph(ui, at, kind, color);
    }
    r.on_hover_text(tip)
}

impl RustCord {
    /// A previewable attachment's card. False when the file couldn't be
    /// read: then it's an ordinary file card, as in Discord.
    pub(super) fn text_preview_ui(&self, ui: &mut Ui, a: &Attachment, actions: &mut Vec<UiAction>) -> bool {
        let t = &self.theme;
        let file = self.text_previews.files.get(&a.url);
        if matches!(file, Some(File::Failed)) {
            return false;
        }
        if file.is_none() {
            actions.push(UiAction::FetchTextPreview(a.url.clone()));
        }
        let view_id = egui::Id::new(("text_preview", a.id));
        let mut view: View = ui.ctx().data(|d| d.get_temp(view_id)).unwrap_or_else(|| View::new(a));
        let before = view.clone();
        let ready = match file {
            Some(File::Ready { text, left, .. }) => Some((text.clone(), *left)),
            _ => None,
        };
        let lines = ready.as_ref().map_or(0, |(text, _)| text.split('\n').count());
        let limit = if view.expanded { EXPANDED_LINES } else { COLLAPSED_LINES };
        let markdown = view.markdown && is_markdown(&view.lang);

        // The text on the darker ground, rounded at the top. Discord's box:
        // as wide as the longest line (302 px to half the window), 118–126
        // px tall collapsed and at most 500 expanded; the code sits 9 px in
        // (border and margin) with 8 px padding, 17 px short of the right.
        let top = ui.cursor().min;
        let max_h = if view.expanded { 500.0 } else { 126.0 };
        let shown_text = ready.as_ref().map(|(text, left)| {
            let (head, notice) = shown(text, *left, lines, limit, view.expanded);
            format!("{head}{notice}")
        });
        let column = ui.available_width();
        let natural = match &shown_text {
            Some(s) if !markdown => self.text_preview_galley(ui, &a.url, u8::from(view.expanded), &view.lang, s, None).size().x,
            _ => column,
        };
        let width = (natural + 42.0).max(302.0).min(ui.ctx().screen_rect().width() * 0.5).min(column);
        let inner_w = width - 42.0;
        // The laid-out text (cached), and how tall it is (Discord: 100 px at least).
        let galley = shown_text.as_ref().filter(|_| !markdown).map(|s| self.text_preview_galley(ui, &a.url, u8::from(view.expanded), &view.lang, s, view.wrap.then_some(inner_w)));
        let body_h = galley.as_ref().map_or(100.0, |g| g.size().y.max(100.0));
        // (Rendered Markdown isn't held to the collapsed height, only to 500
        // px: its height is last frame's.)
        let md_h_id = view_id.with("md_h");
        let body_h = if markdown { ui.ctx().data(|d| d.get_temp::<f32>(md_h_id)).unwrap_or(100.0).max(100.0) } else { body_h };
        let max_h = if markdown { 500.0 } else { max_h };
        let frame_h = (9.0 + 16.0 + body_h + 1.0).clamp(118.0, max_h);
        let text_rect = Rect::from_min_size(top, vec2(width, frame_h));
        let top_round = Rounding { nw: 8.0, ne: 8.0, sw: 0.0, se: 0.0 };
        ui.painter().rect(text_rect, top_round, t.bg_primary, Stroke::new(1.0_f32, t.border_subtle));
        let code_rect = Rect::from_min_max(text_rect.min + vec2(17.0, 17.0), text_rect.max - vec2(25.0, 1.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(code_rect).layout(egui::Layout::top_down(egui::Align::Min)));
        child.set_clip_rect(code_rect.intersect(ui.clip_rect()));
        match &ready {
            None => {
                child.add_space(30.0);
                child.horizontal(|ui| {
                    ui.add_space((inner_w - 32.0) / 2.0);
                    ui.add(egui::Spinner::new().size(32.0).color(t.interactive_normal));
                });
            }
            Some((text, left)) if markdown => {
                let (head, notice) = shown(text, *left, lines, limit, view.expanded);
                let out = ScrollArea::vertical().id_salt(("text_preview_md", a.id)).max_height(code_rect.height() - 8.0).auto_shrink([false, true]).show(&mut child, |ui| {
                    ui.set_width(inner_w);
                    self.render_markdown_sized(ui, &Message::default(), &head, 14.0, t.text_normal, actions);
                    if !notice.trim().is_empty() {
                        ui.label(egui::RichText::new(notice.trim()).size(14.0).color(t.text_muted));
                    }
                });
                let h = out.content_size.y;
                if ui.ctx().data(|d| d.get_temp::<f32>(md_h_id)) != Some(h) {
                    ui.ctx().data_mut(|d| d.insert_temp(md_h_id, h));
                    ui.ctx().request_repaint();
                }
            }
            Some(_) => {
                let galley = galley.clone().expect("laid out above");
                let scroll = if view.wrap { ScrollArea::vertical() } else { ScrollArea::both() };
                scroll.id_salt(("text_preview", a.id)).max_height(code_rect.height() - 8.0).auto_shrink([false, true]).show(&mut child, |ui| {
                    let (r, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                    ui.painter().galley(r.min, galley, t.syntax.code);
                });
            }
        }

        // The footer: expand, the name and size, then language, whole file, more.
        // (Discord's: 12 px padding round a 40 px row, a border below.)
        let foot = Rect::from_min_size(pos2(top.x, text_rect.bottom()), vec2(width, 65.0));
        let bottom_round = Rounding { nw: 0.0, ne: 0.0, sw: 8.0, se: 8.0 };
        ui.painter().rect_filled(foot, bottom_round, t.surface_high);
        let edge = Stroke::new(1.0_f32, t.border_subtle);
        ui.painter().rect_stroke(foot, bottom_round, edge);
        let mut x = foot.left() + 13.0;
        let cy = foot.top() + 32.0;
        if ready.is_some() && (view.expanded || lines > COLLAPSED_LINES) {
            let whole = ready.as_ref().is_some_and(|(_, left)| *left == 0);
            let count = if whole { trf("{lines} lines", &[("lines", &lines)]) } else { trf("More than {lines} lines", &[("lines", &lines)]) };
            let tip = format!("{} ({count})", tr(if view.expanded { "Collapse" } else { "Expand" }));
            let rect = Rect::from_min_size(pos2(x, cy - 20.0), vec2(40.0, 40.0));
            let r = ui.interact(rect, view_id.with("expand"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().rect(rect, 8.0, if r.hovered() { t.controls.hover } else { crate::style::overlay(0.12) }, Stroke::new(1.0_f32, t.controls.border));
            paint_glyph(ui, rect.center(), if view.expanded { "up" } else { "down" }, t.header_primary);
            if r.on_hover_text(tip).clicked() {
                view.expanded = !view.expanded;
            }
            x = rect.right() + 8.0;
        }
        // Right side, from the edge in: more (4 px in), whole file and language (16 px apart).
        // Right side, 18 px icons: more 4 px in from the padding, then whole
        // file and language 16 px apart.
        let more_c = pos2(foot.right() - 1.0 - 12.0 - 4.0 - 9.0, cy);
        let more = footer_icon(ui, t, view_id.with("more"), more_c, "more", tr("More"));
        let full_c = pos2(more_c.x - 34.0, cy);
        let full = ready.as_ref().map(|_| footer_icon(ui, t, view_id.with("full"), full_c, "full", tr("View whole file")));
        let lang_c = pos2(if full.is_some() { full_c.x - 34.0 } else { full_c.x }, cy);
        let lang = footer_icon(ui, t, view_id.with("lang"), lang_c, "code", tr("Change language"));
        let name_w = (lang_c.x - 9.0 - 16.0 - x).max(40.0);
        let name = ui.painter().layout(a.filename.clone(), FontId::proportional(14.0), t.text_normal, f32::INFINITY);
        let name = if name.size().x > name_w {
            let mut job = egui::text::LayoutJob::simple_singleline(a.filename.clone(), FontId::proportional(14.0), t.text_normal);
            job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
            ui.fonts(|f| f.layout_job(job))
        } else {
            name
        };
        let size = size_label(a.size);
        let name_rect = Rect::from_min_size(pos2(x, foot.top() + 15.0), vec2(name.size().x, 18.0));
        ui.painter().galley(name_rect.min, name, t.text_normal);
        ui.painter().text(pos2(x, foot.top() + 33.0), Align2::LEFT_TOP, &size, FontId::proportional(12.0), t.text_muted);
        ui.interact(name_rect, view_id.with("name"), Sense::hover()).on_hover_text(format!("{} ({size})", a.filename));
        ui.allocate_rect(Rect::from_min_max(top, foot.max), Sense::hover());

        if full.is_some_and(|r| r.clicked()) {
            actions.push(UiAction::TextPreviewFull(a.clone(), view.clone()));
        }
        let lang_open = view_id.with("lang_open");
        if lang.clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(lang_open, String::new()));
        }
        if let Some(pick) = language_picker(ui.ctx(), t, lang_open, lang_c, &view.lang) {
            view.lang = pick;
        }
        let menu_open = view_id.with("menu_open");
        if more.clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(menu_open, true));
        }
        if let Some(act) = options_menu(ui.ctx(), t, menu_open, more_c, &view) {
            match act {
                MenuAct::Download => actions.push(UiAction::OpenUrl(a.url.clone())),
                MenuAct::Wrap => view.wrap = !view.wrap,
                MenuAct::Markdown => view.markdown = !view.markdown,
            }
        }
        if view != before {
            ui.ctx().data_mut(|d| d.insert_temp(view_id, view));
        }
        true
    }

    fn text_preview_galley(&self, ui: &Ui, url: &str, mode: u8, lang: &str, text: &str, wrap: Option<f32>) -> Arc<Galley> {
        let key = (url.to_string(), mode, lang.to_string(), wrap.map_or(u32::MAX, f32::to_bits), self.theme.syntax.code.to_array());
        if let Some(g) = self.text_previews.galleys.borrow().get(&key) {
            return g.clone();
        }
        let job = super::chat::code_job(&self.theme, lang, text, 16.0, wrap);
        let galley = ui.fonts(|f| f.layout_job(job));
        let mut cache = self.text_previews.galleys.borrow_mut();
        // (A preview per mode and width at most: widths change as the window does.)
        cache.retain(|k, _| !(k.0 == key.0 && k.1 == key.1 && (k.3 == u32::MAX) == (key.3 == u32::MAX)));
        cache.insert(key, galley.clone());
        galley
    }

    /// Fetch a preview's file, once.
    pub(super) fn fetch_text_preview(&mut self, url: String) {
        if self.text_previews.want(&url) {
            self.backend.send(crate::backend::Command::FetchTextPreview(url));
        }
    }

    pub(super) fn open_text_preview(&mut self, a: Attachment, view: View) {
        self.text_previews.touch(&a.url);
        self.text_previews.full = Some((a, view));
    }

    pub(crate) fn text_preview_finished(&mut self, url: String, result: Result<(String, u64), String>) {
        self.text_previews.finish(url, result);
        self.ctx.request_repaint();
    }

    /// "View whole file": everything fetched (up to 50 KB) in a big modal.
    pub(crate) fn text_preview_modal(&mut self, ctx: &egui::Context) {
        let Some((a, mut view)) = self.text_previews.full.take() else { return };
        let Some(File::Ready { text, left, .. }) = self.text_previews.files.get(&a.url) else { return };
        let (text, left) = (text.clone(), *left);
        let t = self.theme.clone();
        crate::style::backdrop(ctx, "text_preview_dim", Order::Foreground, 150);
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let screen = ctx.screen_rect();
        let size = vec2((screen.width() - 80.0).min(1200.0), (screen.height() - 80.0).min(900.0));
        let mut actions = Vec::new();
        let area = egui::Area::new(egui::Id::new("text_preview_full")).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            egui::Frame::none().fill(t.surface_high).rounding(12.0).stroke(Stroke::new(1.0_f32, super::modal_border(&t))).inner_margin(16.0).show(ui, |ui| {
                ui.set_width(size.x - 32.0);
                let body_h = size.y - 32.0 - 48.0;
                let notice = if left > 0 { format!("... {}", trf("({formattedBytes} left)", &[("formattedBytes", &size_label(left))])) } else { String::new() };
                egui::Frame::none().fill(t.bg_primary).rounding(8.0).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(size.x - 48.0);
                    ui.set_height(body_h);
                    let markdown = view.markdown && is_markdown(&view.lang);
                    let scroll = if view.wrap || markdown { ScrollArea::vertical() } else { ScrollArea::both() };
                    scroll.id_salt(("text_preview_full", a.id)).auto_shrink([false, false]).show(ui, |ui| {
                        if markdown {
                            self.render_markdown_sized(ui, &Message::default(), &text, 14.0, t.text_normal, &mut actions);
                            if !notice.is_empty() {
                                ui.label(egui::RichText::new(&notice).size(14.0).color(t.text_muted));
                            }
                        } else {
                            let full = format!("{text}{notice}");
                            let galley = self.text_preview_galley(ui, &a.url, 2, &view.lang, &full, view.wrap.then_some(size.x - 64.0));
                            let (r, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                            ui.painter().galley(r.min, galley, t.syntax.code);
                        }
                    });
                });
                ui.add_space(16.0);
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                let size = size_label(a.size);
                ui.painter().text(row.left_top(), Align2::LEFT_TOP, &a.filename, FontId::proportional(14.0), t.text_normal);
                ui.painter().text(row.left_top() + vec2(0.0, 18.0), Align2::LEFT_TOP, &size, FontId::proportional(12.0), t.text_muted);
                let id = egui::Id::new(("text_preview_full_ui", a.id));
                let more_c = pos2(row.right() - 12.0, row.center().y);
                let more = footer_icon(ui, &t, id.with("more"), more_c, "more", tr("More"));
                let lang_c = pos2(more_c.x - 32.0, row.center().y);
                let lang = footer_icon(ui, &t, id.with("lang"), lang_c, "code", tr("Change language"));
                if lang.clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(id.with("lang_open"), String::new()));
                }
                if let Some(pick) = language_picker(ui.ctx(), &t, id.with("lang_open"), lang_c, &view.lang) {
                    view.lang = pick;
                }
                if more.clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(id.with("menu_open"), true));
                }
                match options_menu(ui.ctx(), &t, id.with("menu_open"), more_c, &view) {
                    Some(MenuAct::Download) => actions.push(UiAction::OpenUrl(a.url.clone())),
                    Some(MenuAct::Wrap) => view.wrap = !view.wrap,
                    Some(MenuAct::Markdown) => view.markdown = !view.markdown,
                    None => {}
                }
            });
        });
        let popups_open = ctx.data(|d| {
            let id = egui::Id::new(("text_preview_full_ui", a.id));
            d.get_temp::<String>(id.with("lang_open")).is_some() || d.get_temp::<bool>(id.with("menu_open")).is_some()
        });
        if !popups_open && ctx.input(|i| i.pointer.any_pressed()) && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !area.response.rect.contains(p)) {
            close = true;
        }
        for action in actions {
            if let UiAction::OpenUrl(url) = action {
                super::leaving::open_link(ctx, &url);
            }
        }
        if !close {
            self.text_previews.full = Some((a, view));
        }
    }
}

/// The ⋯ menu: Download, Wrap Text, and Render Markdown for Markdown files.
fn options_menu(ctx: &egui::Context, t: &Theme, open: egui::Id, at: Pos2, view: &View) -> Option<MenuAct> {
    ctx.data(|d| d.get_temp::<bool>(open))?;
    let mut rows = vec![Row::Item { glyph: Some(icon::DOWNLOAD), label: tr("Download").into(), sub: None, act: MenuAct::Download, danger: false, enabled: true }];
    rows.push(Row::Check { glyph: None, label: tr("Wrap Text").into(), on: view.wrap, act: MenuAct::Wrap });
    if is_markdown(&view.lang) {
        rows.push(Row::Check { glyph: None, label: tr("Render Markdown").into(), on: view.markdown, act: MenuAct::Markdown });
    }
    let (mut picked, mut rects) = (None, Vec::new());
    // Above the icon, its left edge there (Discord's "top", "left").
    let height = rows.len() as f32 * super::dense(32.0) + 16.0;
    draw_menu(ctx, t, open.with("menu"), pos2(at.x - 8.0, at.y - 16.0 - height), &rows, 0, &mut picked, &mut rects);
    let away = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r| r.contains(p))));
    if picked.is_some() || away || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        ctx.data_mut(|d| d.remove::<bool>(open));
    }
    picked
}

/// Discord's language picker: a searchable list of everything it highlights.
fn language_picker(ctx: &egui::Context, t: &Theme, open: egui::Id, at: Pos2, current: &str) -> Option<String> {
    let mut query: String = ctx.data(|d| d.get_temp(open))?;
    let mut picked = None;
    let area = egui::Area::new(open.with("area")).order(Order::Foreground).pivot(Align2::RIGHT_BOTTOM).fixed_pos(at - vec2(14.0, 4.0)).constrain_to(ctx.screen_rect().shrink(8.0)).show(ctx, |ui| {
        super::ctx_menu_frame(t).show(ui, |ui| {
            ui.set_width(160.0);
            let edit = ui.add(TextEdit::singleline(&mut query).hint_text(tr("Search languages")).desired_width(160.0));
            if !edit.has_focus() && query.is_empty() {
                edit.request_focus();
            }
            ui.add_space(4.0);
            let q = query.to_lowercase();
            ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for lang in EXTENSIONS.iter().filter(|l| q.is_empty() || l.to_lowercase().contains(&q)) {
                    let on = *lang == current;
                    if super::ctx_row(ui, t, None, lang, on.then_some(icon::CHECK), false, true).clicked() {
                        picked = Some(lang.to_string());
                    }
                }
            });
        });
    });
    let away = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
    if picked.is_some() || away || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        ctx.data_mut(|d| d.remove::<String>(open));
    } else {
        ctx.data_mut(|d| d.insert_temp(open, query));
    }
    picked
}

/// The start of a file as text: Discord's preview bytes, cut back to whole
/// characters when the file goes on, with Windows line ends and tabs evened.
pub fn decode(bytes: &[u8], truncated: bool) -> String {
    let end = match std::str::from_utf8(bytes) {
        Err(e) if truncated && e.error_len().is_none() => e.valid_up_to(),
        _ => bytes.len(),
    };
    String::from_utf8_lossy(&bytes[..end]).replace("\r\n", "\n").replace('\t', "    ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_are_sorted_for_lookup() {
        assert!(EXTENSIONS.windows(2).all(|w| w[0] < w[1]));
        let file = |name: &str| Attachment { filename: name.into(), url: "https://cdn.discordapp.com/x".into(), ..Default::default() };
        assert!(previewable(&file("main.rs")));
        assert!(previewable(&file("notes.txt")));
        assert!(previewable(&file("Makefile")) == EXTENSIONS.contains(&"Makefile"));
        assert!(!previewable(&file("NOTES.TXT")));
        assert!(!previewable(&file("photo.png")));
    }

    #[test]
    fn the_notice_is_worded_as_discord_words_it() {
        let text = (1..=8).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let (head, notice) = shown(&text, 0, 8, 6, false);
        assert_eq!(head, "1\n2\n3\n4\n5\n6");
        assert_eq!(notice, "");
        let (head, notice) = shown(&text, 2048, 8, 6, false);
        assert_eq!(head.lines().count(), 6);
        assert!(notice.starts_with("... (") && notice.ends_with(" left)"));
        let (_, notice) = shown(&text, 0, 8, 6, true);
        assert_eq!(notice, "\n... (2 lines left)");
    }

    #[test]
    fn sizes_round_up_as_discord_does() {
        assert_eq!(size_label(424), "1 KB");
        assert_eq!(size_label(50_001), "51 KB");
        assert_eq!(size_label(2_500_000), "3 MB");
    }

    #[test]
    fn a_cut_file_ends_on_a_whole_character() {
        let bytes = "héllo".as_bytes();
        assert_eq!(decode(&bytes[..2], true), "h");
        assert_eq!(decode(b"a\r\n\tb", false), "a\n    b");
    }
}
