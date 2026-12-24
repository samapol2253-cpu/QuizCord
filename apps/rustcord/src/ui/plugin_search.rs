//! Settings → Rencord Plugins: the search box over the plugin list, the
//! suggestions under it and the filter beside it.
//!
//! A plugin matches when every word typed is found in it: in its name (or
//! its Vencord original's), its authors, one of its settings or its
//! description. Names rank first: the whole name, then its start, the start
//! of a word inside it ("gif" in BetterGifPicker), anywhere in it, and last
//! its letters in order ("bgp"). A single letter only counts at the start of
//! a word, so typing "e" doesn't match every plugin.

use crate::style::{icon, icon_font, Theme};
use eframe::egui::collapsing_header::CollapsingState;
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align2, Color32, CursorIcon, FontId, Frame, Key, Modifiers, Order, Rect, Sense, Shadow, Stroke, TextEdit, TextFormat, Ui, UiBuilder};
use rencord::Entry;
use std::collections::HashMap;
use std::ops::Range;

/// The most suggestions shown under the box.
const MAX_SUGGESTIONS: usize = 6;
/// A suggestion's height.
const ROW: f32 = 40.0;
/// The filter beside the box.
const FILTER_W: f32 = 190.0;
/// How long a picked plugin's card glows, in seconds.
const GLOW: f64 = 1.2;
/// How long the words have to stay the same before the settings they matched
/// open, in seconds.
const SETTLE: f64 = 0.4;

/// The search box's id (Ctrl+F focuses it on this page).
pub fn edit_id() -> egui::Id {
    egui::Id::new("plugin_search_edit")
}

/// Which plugins the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Enabled,
    Disabled,
    VencordPorts,
}

impl Filter {
    const EVERY: [Filter; 4] = [Filter::All, Filter::Enabled, Filter::Disabled, Filter::VencordPorts];

    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Enabled => "Enabled",
            Filter::Disabled => "Disabled",
            Filter::VencordPorts => "Vencord ports",
        }
    }

    fn keeps(self, e: &Entry) -> bool {
        match self {
            Filter::All => true,
            Filter::Enabled => e.enabled,
            Filter::Disabled => !e.enabled,
            Filter::VencordPorts => e.meta.vencord_equivalent.is_some(),
        }
    }
}

/// Where a plugin matched (the best of its words).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Name,
    Author,
    Setting,
    Description,
}

/// A plugin found by the search.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// Its index in the plugin list.
    pub index: usize,
    /// Lower ranks higher.
    score: u32,
    pub place: Place,
    /// The settings a word was found in (indices into its settings).
    pub settings: Vec<usize>,
}

/// What a plugin is searched by.
pub struct Fields<'a> {
    pub name: &'a str,
    pub vencord: Option<&'a str>,
    pub authors: &'a [&'a str],
    pub description: &'a str,
    /// Each setting's label and description.
    pub settings: Vec<(&'a str, &'a str)>,
}

impl<'a> Fields<'a> {
    pub fn of(e: &'a Entry) -> Self {
        Fields {
            name: e.meta.name,
            vencord: e.meta.vencord_equivalent,
            authors: e.meta.authors,
            description: e.meta.description,
            settings: e.settings.defs().iter().map(|d| (d.label, d.description)).collect(),
        }
    }
}

/// The words of a query, lowercased.
pub fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// `s`'s characters lowercased, each with the byte range it takes in `s`.
fn folded(s: &str) -> Vec<(Range<usize>, char)> {
    s.char_indices().map(|(i, c)| (i..i + c.len_utf8(), c.to_lowercase().next().unwrap_or(c))).collect()
}

/// Whether a word starts at each character: after a space or punctuation, at
/// a capital after a small letter ("Gif" in "BetterGifPicker"), at a digit.
fn word_starts(s: &str) -> Vec<bool> {
    let chars: Vec<char> = s.chars().collect();
    (0..chars.len())
        .map(|i| {
            let Some(&prev) = i.checked_sub(1).and_then(|p| chars.get(p)) else { return true };
            let c = chars[i];
            (!prev.is_alphanumeric() && c.is_alphanumeric()) || (c.is_uppercase() && prev.is_lowercase()) || (c.is_ascii_digit() && !prev.is_ascii_digit())
        })
        .collect()
}

/// Where `word` (lowercase) is found in `hay`, as byte ranges, and whether
/// each starts a word. A single letter only counts where a word starts.
fn occurrences(hay: &str, word: &str) -> Vec<(Range<usize>, bool)> {
    let h = folded(hay);
    let w: Vec<char> = word.chars().collect();
    if w.is_empty() || w.len() > h.len() {
        return Vec::new();
    }
    let starts = word_starts(hay);
    (0..=h.len() - w.len())
        .filter(|&i| h[i..i + w.len()].iter().map(|(_, c)| *c).eq(w.iter().copied()))
        .map(|i| (h[i].0.start..h[i + w.len() - 1].0.end, starts[i]))
        .filter(|(_, start)| *start || w.len() > 1)
        .collect()
}

/// The characters of `word` found in order in `hay`, the first at the start
/// of a word ("bgp" in BetterGifPicker), as byte ranges, if they all are.
fn in_order(hay: &str, word: &str) -> Option<Vec<Range<usize>>> {
    let h = folded(hay);
    let starts = word_starts(hay);
    let w: Vec<char> = word.chars().collect();
    let first = *w.first()?;
    (0..h.len()).filter(|&i| starts[i] && h[i].1 == first).find_map(|i| {
        let mut rest = h[i + 1..].iter();
        let mut at = vec![h[i].0.clone()];
        for c in &w[1..] {
            at.push(rest.by_ref().find(|(_, x)| x == c)?.0.clone());
        }
        Some(at)
    })
}

/// How well `word` names a plugin called `name`: 0 for the whole name, then
/// its start, a word's start, anywhere, its letters in order.
fn name_rank(name: &str, word: &str) -> Option<u32> {
    let found = occurrences(name, word);
    if name.to_lowercase() == word {
        Some(0)
    } else if found.first().is_some_and(|(r, _)| r.start == 0) {
        Some(1)
    } else if found.iter().any(|(_, start)| *start) {
        Some(2)
    } else if !found.is_empty() {
        Some(3)
    } else if word.chars().count() > 1 && in_order(name, word).is_some() {
        Some(5)
    } else {
        None
    }
}

/// A word's rank in some text: `start` where a word begins, else `inside`.
fn text_rank(text: &str, word: &str, start: u32, inside: u32) -> Option<u32> {
    let found = occurrences(text, word);
    if found.iter().any(|(_, s)| *s) {
        Some(start)
    } else if !found.is_empty() {
        Some(inside)
    } else {
        None
    }
}

/// How a plugin answers the query's `words`: `None` unless every word is
/// found in it. `index` is the plugin's place in the list.
pub fn rank(index: usize, f: &Fields, words: &[String]) -> Option<Hit> {
    let mut score = 0;
    let mut best = (u32::MAX, Place::Description);
    let mut settings = Vec::new();
    for w in words {
        let name = name_rank(f.name, w).into_iter().chain(f.vencord.and_then(|v| name_rank(v, w))).min();
        let author = f.authors.iter().filter_map(|a| text_rank(a, w, 6, 7)).min();
        let mut setting = None;
        for (i, (label, description)) in f.settings.iter().enumerate() {
            if let Some(r) = text_rank(label, w, 8, 9).or_else(|| text_rank(description, w, 11, 11)) {
                setting = Some(setting.map_or(r, |s: u32| s.min(r)));
                if !settings.contains(&i) {
                    settings.push(i);
                }
            }
        }
        let description = text_rank(f.description, w, 10, 12);
        let (r, place) =
            [(name, Place::Name), (author, Place::Author), (setting, Place::Setting), (description, Place::Description)].into_iter().filter_map(|(r, p)| r.map(|r| (r, p))).min_by_key(|(r, _)| *r)?;
        score += r;
        if r < best.0 {
            best = (r, place);
        }
    }
    // The whole name typed with spaces ("better gif picker") is the name.
    let joined: String = words.concat();
    if !words.is_empty() && (f.name.to_lowercase() == joined || f.vencord.is_some_and(|v| v.to_lowercase() == joined)) {
        score = 0;
        best.1 = Place::Name;
    }
    settings.sort_unstable();
    Some(Hit { index, score, place: best.1, settings })
}

/// The parts of `text` the words were found at, sorted and merged; with
/// `in_order_too`, a word only found letter by letter marks those letters.
pub fn marks(text: &str, words: &[String], in_order_too: bool) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    for w in words {
        let at: Vec<Range<usize>> = occurrences(text, w).into_iter().map(|(r, _)| r).collect();
        if at.is_empty() && in_order_too && w.chars().count() > 1 {
            found.extend(in_order(text, w).unwrap_or_default());
        } else {
            found.extend(at);
        }
    }
    found.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in found {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// `text` laid out with the parts the words were found at tinted.
pub fn marked(t: &Theme, text: &str, words: &[String], in_order_too: bool, font: FontId, color: Color32, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let plain = TextFormat { font_id: font, color, ..Default::default() };
    let tint = TextFormat { background: t.accent.gamma_multiply(0.35), ..plain.clone() };
    let mut at = 0;
    for r in marks(text, words, in_order_too) {
        job.append(&text[at..r.start], 0.0, plain.clone());
        job.append(&text[r.clone()], 0.0, tint.clone());
        at = r.end;
    }
    job.append(&text[at..], 0.0, plain);
    job
}

/// The part of `text` around the first word found in it, with "…" where it
/// was cut (for a suggestion matched by its description).
fn snippet(text: &str, words: &[String]) -> String {
    let Some(first) = marks(text, words, false).first().map(|r| r.start) else { return text.to_string() };
    if first <= 24 {
        return text.to_string();
    }
    // From the start of a word a little before the match.
    let cut = (0..=first - 16).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
    let from = text[..cut].rfind(' ').map_or(cut, |s| s + 1);
    format!("…{}", &text[from..])
}

/// The plugin page's search: what's typed, the filter, and the suggestions.
#[derive(Default)]
pub struct PluginSearch {
    pub query: String,
    pub filter: Filter,
    /// The suggestion the arrow keys are on.
    highlight: Option<usize>,
    /// A suggestion picked with Enter or Tab this frame.
    chosen: Option<usize>,
    /// Shut with Escape or by a pick; typing opens them again.
    shut: bool,
    /// How many suggestions showed last frame, and where.
    shown: usize,
    list: Option<Rect>,
    /// The words in the box, and when they last changed.
    typing: (Vec<String>, f64),
    /// The words the matched settings were last opened for.
    revealed_for: Vec<String>,
    /// Each plugin's settings header, by plugin: learned as they're drawn
    /// (egui nests a header in a layout of its own, so its id can't be worked
    /// out beforehand).
    headers: HashMap<usize, egui::Id>,
    /// The plugins whose settings the search opened: shut again when it
    /// moves on.
    revealed: Vec<usize>,
    /// The plugin last picked from the suggestions, and when (its card glows).
    picked: Option<(&'static str, f64)>,
}

impl PluginSearch {
    /// Whether the box takes this frame's Escape (to shut the suggestions or
    /// clear the text) rather than the settings window.
    pub fn takes_escape(&self, ctx: &egui::Context) -> bool {
        !self.query.is_empty() && ctx.memory(|m| m.has_focus(edit_id()))
    }

    /// The plugins to list, in order: alphabetical, or best match first while
    /// searching.
    pub fn results(&self, entries: &[Entry]) -> Vec<Hit> {
        let words = words(&self.query);
        let mut hits: Vec<Hit> = entries.iter().enumerate().filter(|(_, e)| self.filter.keeps(e)).filter_map(|(i, e)| rank(i, &Fields::of(e), &words)).collect();
        hits.sort_by_cached_key(|h| (h.score, entries[h.index].meta.name.to_lowercase()));
        hits
    }

    /// Whether this frame opens the settings the search matched: once the
    /// words have stayed the same for a moment, so a half-typed word ("f" on
    /// the way to "FakeNitro") opens nothing. The sections an earlier search
    /// opened shut first, and at once when the box is cleared.
    pub fn reveal(&mut self, ctx: &egui::Context) -> bool {
        let words = words(&self.query);
        let now = ctx.input(|i| i.time);
        if self.typing.0 != words {
            self.typing = (words.clone(), now);
        }
        if self.revealed_for == words {
            return false;
        }
        let wait = SETTLE - (now - self.typing.1);
        if !words.is_empty() && wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return false;
        }
        for index in self.revealed.drain(..) {
            if let Some(mut state) = self.headers.get(&index).and_then(|id| CollapsingState::load(ctx, *id)) {
                state.set_open(false);
                state.store(ctx);
            }
        }
        self.revealed_for = words;
        !self.revealed_for.is_empty()
    }

    /// On a frame [`Self::reveal`] said yes, for a plugin the search found by
    /// a setting: its settings header's `open`. Settings that are open already
    /// are the user's and stay open after the search.
    pub fn open_for_search(&mut self, ctx: &egui::Context, index: usize) -> Option<bool> {
        if self.headers.get(&index).and_then(|id| CollapsingState::load(ctx, *id)).is_some_and(|s| s.is_open()) {
            return None;
        }
        self.revealed.push(index);
        Some(true)
    }

    /// A plugin's settings header was drawn, with this id.
    pub fn header_drawn(&mut self, index: usize, id: egui::Id) {
        self.headers.insert(index, id);
    }

    /// How much a plugin's card glows (fading out after a pick), 0 to 1.
    pub fn glow(&self, ctx: &egui::Context, id: &str) -> f32 {
        let Some((_, at)) = self.picked.filter(|(p, _)| *p == id) else { return 0.0 };
        let left = 1.0 - (ctx.input(|i| i.time) - at) / GLOW;
        if left <= 0.0 {
            return 0.0;
        }
        ctx.request_repaint();
        left as f32
    }

    /// The search box and the filter beside it. Returns the box's rect (the
    /// suggestions open under it).
    pub fn bar(&mut self, ui: &mut Ui, t: &Theme, entries: &[Entry]) -> Rect {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let field = Rect::from_min_max(row.min, pos2(row.right() - FILTER_W - 8.0, row.bottom()));
        self.keys(ui.ctx());
        self.search_box(ui, t, field);

        let filter = Rect::from_min_max(pos2(field.right() + 8.0, row.top()), row.max);
        let count = |f: Filter| entries.iter().filter(|e| f.keeps(e)).count();
        let label = |f: Filter| format!("{} ({})", crate::i18n::tr(f.label()), count(f));
        let mut fui = ui.new_child(UiBuilder::new().max_rect(filter));
        crate::ui::select::Select::from_id_salt("plugin_filter").width(FILTER_W).selected_text(label(self.filter)).show_ui(&mut fui, |ui| {
            for f in Filter::EVERY {
                if crate::ui::select::option(ui, self.filter == f, label(f)).clicked() {
                    self.filter = f;
                }
            }
        });
        field
    }

    /// Arrows, Enter, Tab and Escape for the suggestions, and Escape to clear
    /// the text, taken before the box sees them.
    fn keys(&mut self, ctx: &egui::Context) {
        if !ctx.memory(|m| m.has_focus(edit_id())) {
            return;
        }
        let open = self.shown > 0;
        let n = self.shown;
        let (down, up, enter, tab, escape) = ctx.input_mut(|i| {
            (
                open && i.consume_key(Modifiers::NONE, Key::ArrowDown),
                open && i.consume_key(Modifiers::NONE, Key::ArrowUp),
                open && self.highlight.is_some() && i.consume_key(Modifiers::NONE, Key::Enter),
                open && i.consume_key(Modifiers::NONE, Key::Tab),
                !self.query.is_empty() && i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if down {
            self.highlight = Some(self.highlight.map_or(0, |h| (h + 1) % n));
        }
        if up {
            self.highlight = Some(self.highlight.map_or(n - 1, |h| (h + n - 1) % n));
        }
        if enter {
            self.chosen = self.highlight;
        }
        if tab {
            self.chosen = Some(self.highlight.unwrap_or(0));
        }
        if escape {
            if open {
                self.shut = true;
            } else {
                self.query.clear();
            }
        }
    }

    /// Discord's search field: magnifier, hint, a clear button once there's
    /// text, the accent ring while typing.
    fn search_box(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let id = edit_id();
        let focused = ui.memory(|m| m.has_focus(id));
        let p = ui.painter();
        p.rect_filled(rect, 8.0, crate::ui::select::field_fill(t));
        if focused {
            p.rect_stroke(rect.shrink(1.0), 7.0, Stroke::new(2.0_f32, t.accent));
        } else {
            p.rect_stroke(rect.shrink(0.5), 8.0, Stroke::new(1.0_f32, crate::style::overlay(0.2)));
        }
        p.text(pos2(rect.left() + 18.0, rect.center().y), Align2::CENTER_CENTER, icon::SEARCH, icon_font(15.0), t.interactive_normal);
        let clear_w = if self.query.is_empty() { 0.0 } else { 30.0 };
        let edit = Rect::from_min_max(pos2(rect.left() + 32.0, rect.top()), pos2(rect.right() - 8.0 - clear_w, rect.bottom()));
        let mut eui = ui.new_child(UiBuilder::new().max_rect(edit).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let r = eui.add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .frame(false)
                .hint_text(egui::RichText::new(crate::i18n::tr("Search plugins")).color(t.text_muted))
                .font(FontId::proportional(16.0))
                .text_color(t.header_primary)
                .desired_width(edit.width())
                .margin(vec2(4.0, 0.0)),
        );
        if r.changed() {
            self.typed();
        }
        // egui takes a field's focus away on Escape and Tab before the page
        // runs: the box keeps it for the Escape it uses (with text in it) and
        // for Tab while there are suggestions.
        let filter = egui::EventFilter { tab: self.shown > 0, horizontal_arrows: true, vertical_arrows: true, escape: !self.query.is_empty() };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        if !self.query.is_empty() {
            let cr = Rect::from_center_size(pos2(rect.right() - 22.0, rect.center().y), vec2(24.0, 24.0));
            let c = ui.interact(cr, id.with("clear"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let color = if c.hovered() { t.interactive_hover } else { t.interactive_normal };
            ui.painter().text(cr.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(11.0), color);
            if c.clicked() {
                self.query.clear();
                self.typed();
                r.request_focus();
            }
        }
    }

    /// The text changed: the suggestions open again, from the top.
    fn typed(&mut self) {
        self.shut = false;
        self.highlight = None;
    }

    /// The suggestions under the box (`field`), while it's in use: the best
    /// few of `hits`, each with why it matched.
    pub fn suggestions(&mut self, ui: &Ui, t: &Theme, field: Rect, entries: &[Entry], hits: &[Hit]) {
        let ctx = ui.ctx().clone();
        let focused = ctx.memory(|m| m.has_focus(edit_id()));
        // A press on the list takes the focus from the box: stay open for it.
        let pressing_list = ctx.input(|i| (i.pointer.any_down() || i.pointer.any_released()) && i.pointer.press_origin().is_some_and(|p| self.list.is_some_and(|r| r.contains(p))));
        let rows = &hits[..hits.len().min(MAX_SUGGESTIONS)];
        if self.shut || self.query.trim().is_empty() || rows.is_empty() || !(focused || pressing_list) {
            self.shown = 0;
            self.list = None;
            self.chosen = None;
            self.highlight = None;
            return;
        }
        if self.highlight.is_some_and(|h| h >= rows.len()) {
            self.highlight = None;
        }
        let words = words(&self.query);
        let mut clicked = None;
        let mut hovered = None;
        let highlight = self.highlight;
        let w = field.width();
        let id = egui::Id::new("plugin_suggest");
        let order = ui.layer_id().order.max(Order::Foreground);
        let area = egui::Area::new(id).order(order).fixed_pos(field.left_bottom() + vec2(0.0, 4.0)).constrain(true).show(&ctx, |ui| {
            Frame::none()
                .fill(t.bg_floating)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .rounding(8.0)
                .shadow(Shadow { offset: vec2(0.0, 2.0), blur: 8.0, spread: 0.0, color: Color32::from_black_alpha(41) })
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.set_width(w - 10.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    for (i, hit) in rows.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(w - 10.0, ROW), Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        if resp.hovered() {
                            hovered = Some(i);
                        }
                        if resp.hovered() || highlight == Some(i) {
                            ui.painter().rect_filled(r, 4.0, t.bg_hover);
                        }
                        if resp.clicked() {
                            clicked = Some(i);
                        }
                        suggestion(ui, t, r, &entries[hit.index], hit, &words);
                    }
                });
        });
        // The list stays directly above the window it opened from.
        let (host, list) = (ui.layer_id(), area.response.layer_id);
        if host.order == list.order {
            ctx.set_sublayer(host, list);
        }
        self.shown = rows.len();
        self.list = Some(area.response.rect);
        if hovered.is_some() && ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
            self.highlight = hovered;
        }
        let Some(hit) = clicked.or(self.chosen.take()).and_then(|i| rows.get(i)) else { return };
        // The pick: its name in the box, so the list narrows to it, and its
        // card glows.
        let meta = &entries[hit.index].meta;
        self.query = meta.name.to_string();
        self.shut = true;
        self.highlight = None;
        self.picked = Some((meta.id, ctx.input(|i| i.time)));
        // (The list below was drawn for the old text: once more for the new.)
        ctx.request_repaint();
        ctx.memory_mut(|m| m.request_focus(edit_id()));
        if let Some(mut state) = egui::text_edit::TextEditState::load(&ctx, edit_id()) {
            let end = egui::text::CCursor::new(self.query.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(&ctx, edit_id());
        }
    }
}

/// A suggestion: the plugin's name, why it matched (a setting, its authors,
/// its description) and, on the right, whether it's on.
fn suggestion(ui: &Ui, t: &Theme, r: Rect, e: &Entry, hit: &Hit, words: &[String]) {
    let p = ui.painter_at(r);
    let mid = r.center().y;
    p.text(pos2(r.left() + 18.0, mid), Align2::CENTER_CENTER, icon::PLUGIN, icon_font(15.0), t.interactive_normal);
    let state = if e.enabled { crate::i18n::tr("Enabled") } else { crate::i18n::tr("Disabled") };
    let state = p.layout_no_wrap(state.to_string(), FontId::proportional(12.0), t.text_muted);
    let state_x = r.right() - 10.0 - state.size().x;
    p.galley(pos2(state_x, mid - state.size().y / 2.0), state, t.text_muted);

    let x = r.left() + 36.0;
    let name = marked(t, e.meta.name, words, true, crate::style::medium(15.0), t.header_primary, f32::INFINITY);
    let name = ui.fonts(|f| f.layout_job(name));
    let name_w = name.size().x.min(state_x - 12.0 - x);
    p.with_clip_rect(Rect::from_min_max(r.min, pos2(x + name_w, r.bottom()))).galley(pos2(x, mid - name.size().y / 2.0), name, t.header_primary);

    let settings = e.settings.defs();
    let why = match hit.place {
        Place::Name => None,
        Place::Author => Some(crate::i18n::trf("by {authors}", &[("authors", &e.meta.authors.join(" & "))])),
        Place::Setting => hit.settings.first().and_then(|&i| settings.get(i)).map(|d| crate::i18n::trf("Setting: {name}", &[("name", &d.label)])),
        Place::Description => Some(snippet(e.meta.description, words)),
    };
    let Some(why) = why else { return };
    let left = x + name_w + 12.0;
    let room = state_x - 16.0 - left;
    if room < 40.0 {
        return;
    }
    let mut job = marked(t, &why, words, false, FontId::proportional(13.0), t.text_muted, room);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let g = ui.fonts(|f| f.layout_job(job));
    p.galley(pos2(left, mid - g.size().y / 2.0), g, t.text_muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(name: &'static str) -> Fields<'static> {
        Fields { name, vencord: None, authors: &["Vee"], description: "Shows the GIFs you favourited first.", settings: vec![("Emoji size", "How big emoji are sent.")] }
    }

    fn score(name: &'static str, query: &str) -> Option<u32> {
        rank(0, &fields(name), &words(query)).map(|h| h.score)
    }

    #[test]
    fn names_rank_whole_then_start_then_word_then_inside_then_letters() {
        let whole = score("BetterGifPicker", "bettergifpicker").unwrap();
        let start = score("BetterGifPicker", "better").unwrap();
        let word = score("BetterGifPicker", "gif").unwrap();
        let inside = score("BetterGifPicker", "ifp").unwrap();
        let letters = score("BetterGifPicker", "bgp").unwrap();
        assert!(whole < start && start < word && word < inside && inside < letters);
    }

    #[test]
    fn the_whole_name_typed_with_spaces_is_the_name() {
        assert_eq!(score("BetterGifPicker", "better gif picker"), Some(0));
    }

    #[test]
    fn every_word_has_to_be_found() {
        assert!(score("BetterGifPicker", "gif vee").is_some());
        assert!(score("BetterGifPicker", "gif zzz").is_none());
    }

    #[test]
    fn authors_settings_and_descriptions_are_searched_too() {
        let place = |q: &str| rank(0, &fields("Translate"), &words(q)).map(|h| h.place);
        assert_eq!(place("vee"), Some(Place::Author));
        assert_eq!(place("emoji"), Some(Place::Setting));
        assert_eq!(place("favourited"), Some(Place::Description));
        assert_eq!(rank(0, &fields("Translate"), &words("emoji")).unwrap().settings, vec![0]);
        // A name match beats the rest.
        assert!(score("Translate", "trans").unwrap() < score("Translate", "vee").unwrap());
    }

    #[test]
    fn one_letter_only_counts_where_a_word_starts() {
        // "e" is inside "Translate" but starts none of its words.
        assert!(score("Translate", "t").is_some());
        let f = Fields { name: "Translate", vencord: None, authors: &[], description: "", settings: Vec::new() };
        assert!(rank(0, &f, &words("e")).is_none());
    }

    #[test]
    fn the_vencord_name_is_a_name() {
        let f = Fields { name: "Dock", vencord: Some("BetterDock"), authors: &[], description: "", settings: Vec::new() };
        assert_eq!(rank(0, &f, &words("betterdock")).map(|h| (h.score, h.place)), Some((0, Place::Name)));
    }

    #[test]
    fn marks_cover_each_match_once() {
        assert_eq!(marks("BetterGifPicker", &words("gif"), false), vec![6..9]);
        assert_eq!(marks("BetterGifPicker", &words("bgp"), true), vec![0..1, 6..7, 9..10]);
        assert_eq!(marks("gif gifs", &words("gif gi"), false), vec![0..3, 4..7]);
        // Not letter by letter in other text.
        assert!(marks("BetterGifPicker", &words("bgp"), false).is_empty());
    }

    #[test]
    fn marks_handle_text_beyond_ascii() {
        assert_eq!(marks("Über Plugin", &words("über"), false), vec![0..5]);
        assert_eq!(marks("Größe ändern", &words("änd"), false), vec![8..12]);
    }

    #[test]
    fn a_snippet_starts_near_the_match() {
        let text = "Lets you pick from a much longer list of things, including stickers";
        let s = snippet(text, &words("stickers"));
        assert!(s.starts_with('…') && s.ends_with("including stickers"), "{s}");
        assert_eq!(snippet("Short text", &words("text")), "Short text");
    }

    #[test]
    fn matched_settings_open_once_typing_stops_and_shut_when_the_search_moves_on() {
        let ctx = egui::Context::default();
        // Plugin 0's settings the user opened, plugin 1's they didn't; the
        // search finds both by a setting.
        let headers = [egui::Id::new("mine"), egui::Id::new("found")];
        let open = |i: usize| CollapsingState::load(&ctx, headers[i]).is_some_and(|s| s.is_open());
        let set = |i: usize, on| {
            let mut s = CollapsingState::load_with_default_open(&ctx, headers[i], false);
            s.set_open(on);
            s.store(&ctx);
        };
        let mut search = PluginSearch::default();
        // A frame at `time` with `query` typed, drawing both headers as the
        // page does (an `open` of Some(true) opens one).
        let mut frame = |time: f64, query: &str| {
            search.query = query.into();
            let mut revealed = false;
            let _ = ctx.run(egui::RawInput { time: Some(time), ..Default::default() }, |ctx| {
                revealed = search.reveal(ctx);
                for (i, id) in headers.into_iter().enumerate() {
                    if revealed && search.open_for_search(ctx, i) == Some(true) {
                        let mut s = CollapsingState::load_with_default_open(ctx, id, false);
                        s.set_open(true);
                        s.store(ctx);
                    }
                    search.header_drawn(i, id);
                }
            });
            revealed
        };

        set(0, true);
        // Typing: nothing opens on the way.
        assert!(!frame(0.0, "f") && !frame(0.1, "fa") && !frame(0.2, "fake"));
        assert!(!open(1));
        // It stopped: open, once.
        assert!(frame(0.7, "fake"));
        assert!(open(1));
        set(1, false);
        assert!(!frame(0.8, "fake") && !open(1));
        // A new search: it opens again once typing stops.
        assert!(!frame(1.0, "fake nitro") && frame(1.5, "fake nitro"));
        assert!(open(1));
        // Cleared: the search's settings shut at once, the user's stay open.
        assert!(!frame(1.6, ""));
        assert!(!open(1) && open(0));
    }
}
