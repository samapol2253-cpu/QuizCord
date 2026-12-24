//! Discord web's search Filters window (its SearchFiltersModal, read from
//! Discord web 2026-12-14): every filter of the search box as a form. It's
//! filled from the text in the box, and Apply writes the text back the way
//! Discord does ("from: name in: channel … words") and runs the search.
//!
//! The window is Mana's medium modal: 480 px, 12 px corners, a 20 px
//! semibold title 16 px from the top; fields 20 px apart, each a 16/20
//! label, a 14/18 subtle line under it and a 40 px box; "Clear Filters" on
//! the left of the footer, Cancel and Apply Filters on the right.

use super::{filter_value, parse_date, same, words, Filter, AUTHOR_TYPES, HAS};
use crate::app::RustCord;
use crate::style::{icon, icon_font, Theme};
use discord::model::{Id, User};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Frame, Key, Margin, Order, Rect, Sense, Stroke, Ui};

/// What a date filter asks: Discord's Before, After and During.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum When {
    Before,
    After,
    During,
}

impl When {
    const ALL: [When; 3] = [When::Before, When::After, When::During];

    fn filter(self) -> Filter {
        match self {
            When::Before => Filter::Before,
            When::After => Filter::After,
            When::During => Filter::During,
        }
    }

    fn label(self) -> &'static str {
        match self {
            When::Before => "Before",
            When::After => "After",
            When::During => "During",
        }
    }
}

/// A box in the window whose list can be open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    From,
    Mentions,
    In,
    Has,
    /// The Before / After / During of date row `n`.
    When(usize),
    Author,
    Pinned,
}

/// Discord lets a search name up to four dates.
const MAX_DATES: usize = 4;
/// The earliest day Discord's date picker offers (Discord's launch).
const FIRST_DAY: (i32, u32, u32) = (2015, 5, 15);
const W: f32 = 480.0;
const PAD: f32 = 24.0;
const ROW_H: f32 = 40.0;
const LIST_MAX_H: f32 = 320.0;
const MAX_OPTIONS: usize = 25;

/// The window's state while it's open.
pub struct SearchFilters {
    ch: Id,
    from: Vec<String>,
    mentions: Vec<String>,
    in_: Vec<String>,
    has: Vec<String>,
    dates: Vec<(When, chrono::NaiveDate)>,
    author: Vec<String>,
    pinned: Option<bool>,
    /// The words that aren't filters, kept as they are.
    rest: String,
    /// The filters as they were opened: Apply waits for a change.
    start: String,
    open: Option<Field>,
    /// What's typed into the open box, narrowing its list.
    typed: String,
    /// The member search last asked of the gateway for From / Mentions.
    asked: Option<String>,
}

impl SearchFilters {
    /// The window for a search from `ch`, filled in from `text`.
    pub fn new(ch: Id, text: &str) -> Self {
        let mut f = SearchFilters {
            ch,
            from: Vec::new(),
            mentions: Vec::new(),
            in_: Vec::new(),
            has: Vec::new(),
            dates: Vec::new(),
            author: Vec::new(),
            pinned: None,
            rest: String::new(),
            start: String::new(),
            open: None,
            typed: String::new(),
            asked: None,
        };
        let mut rest = Vec::new();
        let push = |list: &mut Vec<String>, v: String| {
            if !v.is_empty() && !list.iter().any(|x| same(x, &v)) {
                list.push(v);
            }
        };
        for (filter, v) in words(text) {
            match filter {
                None => rest.push(v),
                Some(Filter::From) => push(&mut f.from, v.trim_start_matches('@').to_string()),
                Some(Filter::Mentions) => push(&mut f.mentions, v.trim_start_matches('@').to_string()),
                Some(Filter::In) => push(&mut f.in_, v.trim_start_matches('#').to_string()),
                Some(Filter::Has) => {
                    if let Some((typed, _)) = HAS.iter().find(|(typed, _)| same(typed, &v)) {
                        push(&mut f.has, typed.to_string());
                    }
                }
                Some(Filter::AuthorType) => {
                    if let Some(kind) = AUTHOR_TYPES.iter().find(|k| same(k, &v)) {
                        push(&mut f.author, kind.to_string());
                    }
                }
                Some(Filter::Pinned) => match v.to_lowercase().as_str() {
                    "true" => f.pinned = Some(true),
                    "false" => f.pinned = f.pinned.or(Some(false)),
                    _ => {}
                },
                Some(date @ (Filter::Before | Filter::After | Filter::During)) => {
                    let when = When::ALL.into_iter().find(|w| w.filter() == date).unwrap_or(When::Before);
                    if let Some(day) = parse_date(&v).filter(|_| f.dates.len() < MAX_DATES) {
                        f.dates.push((when, day));
                    }
                }
            }
        }
        f.rest = rest.join(" ");
        f.start = f.filter_text();
        f
    }

    /// How many filters are set (the "Filters (N)" of Discord's button).
    pub fn count(&self) -> usize {
        self.from.len() + self.mentions.len() + self.in_.len() + self.has.len() + self.dates.len() + self.author.len() + usize::from(self.pinned.is_some())
    }

    /// The filters as search-box text, in Discord's order: from, mentions,
    /// in, has, the dates, pinned, author type.
    fn filter_text(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        let mut put = |f: Filter, v: &str| out.push(format!("{} {}", f.key(), filter_value(v)));
        for v in &self.from {
            put(Filter::From, v);
        }
        for v in &self.mentions {
            put(Filter::Mentions, v);
        }
        for v in &self.in_ {
            put(Filter::In, v);
        }
        for v in &self.has {
            put(Filter::Has, v);
        }
        for (when, day) in &self.dates {
            put(when.filter(), &day.format("%Y-%m-%d").to_string());
        }
        if let Some(p) = self.pinned {
            put(Filter::Pinned, if p { "true" } else { "false" });
        }
        for v in &self.author {
            put(Filter::AuthorType, v);
        }
        out.join(" ")
    }

    /// The whole search as Apply writes it: the filters, then the words.
    fn query(&self) -> String {
        format!("{} {}", self.filter_text(), self.rest).trim().to_string()
    }

    fn clear(&mut self) {
        self.from.clear();
        self.mentions.clear();
        self.in_.clear();
        self.has.clear();
        self.dates.clear();
        self.author.clear();
        self.pinned = None;
        self.open = None;
    }

    fn values(&mut self, field: Field) -> Option<&mut Vec<String>> {
        Some(match field {
            Field::From => &mut self.from,
            Field::Mentions => &mut self.mentions,
            Field::In => &mut self.in_,
            Field::Has => &mut self.has,
            Field::Author => &mut self.author,
            Field::Pinned | Field::When(_) => return None,
        })
    }

    fn picked(&self, field: Field, value: &str) -> bool {
        match field {
            Field::From => self.from.iter().any(|v| same(v, value)),
            Field::Mentions => self.mentions.iter().any(|v| same(v, value)),
            Field::In => self.in_.iter().any(|v| same(v, value)),
            Field::Has => self.has.iter().any(|v| v == value),
            Field::Author => self.author.iter().any(|v| v == value),
            Field::Pinned => self.pinned.is_some_and(|p| (if p { "true" } else { "false" }) == value),
            Field::When(i) => self.dates.get(i).is_some_and(|(w, _)| w.label() == value),
        }
    }

    /// An option of `field` clicked: a list toggles it, one-choice boxes
    /// take it and close.
    fn pick(&mut self, field: Field, value: &str) {
        match field {
            Field::Pinned => {
                self.pinned = Some(value == "true");
                self.open = None;
            }
            Field::When(i) => {
                if let (Some(row), Some(when)) = (self.dates.get_mut(i), When::ALL.into_iter().find(|w| w.label() == value)) {
                    row.0 = when;
                }
                self.open = None;
            }
            _ => {
                let Some(list) = self.values(field) else { return };
                if let Some(at) = list.iter().position(|v| same(v, value)) {
                    list.remove(at);
                } else {
                    list.push(value.to_string());
                }
                self.typed.clear();
            }
        }
    }
}

/// What leads an option or a tag.
#[derive(Clone)]
enum Lead {
    None,
    Avatar(Box<User>),
    Glyph(&'static str),
}

/// One option of a box's list.
struct Opt {
    value: String,
    label: String,
    /// A username after the name, in the muted colour.
    trailing: Option<String>,
    lead: Lead,
}

/// Discord's icon for a `has:` value.
fn has_glyph(v: &str) -> &'static str {
    match v {
        "image" => "\u{E8B9}",
        "video" => "\u{E714}",
        "link" => icon::LINK,
        "file" => icon::FILE,
        "embed" => icon::EMBED,
        "sound" => "\u{E995}",
        "poll" => icon::POLLS,
        "sticker" => icon::STICKER,
        _ => icon::FORWARD,
    }
}

fn author_glyph(v: &str) -> &'static str {
    match v {
        "bot" => icon::ROBOT,
        "webhook" => icon::WEBHOOK,
        _ => icon::USER,
    }
}

/// A box's fill and edge (Discord's --input-background, --input-border).
fn box_colors(t: &Theme, open: bool, hovered: bool) -> (Color32, Color32) {
    let edge = if open {
        t.accent
    } else if hovered {
        t.interactive_muted
    } else {
        t.border_subtle
    };
    (t.input_bg, edge)
}

/// What `search_filters_ui` was asked to do this frame.
enum Done {
    Keep,
    Close,
    Apply(String),
}

impl RustCord {
    /// Opens the Filters window on what's in the search box.
    pub(crate) fn open_search_filters(&mut self, ch: Id) {
        self.search_filters = Some(SearchFilters::new(ch, &self.search_input));
    }

    /// How many filters the search box's text names.
    pub(crate) fn search_filter_count(&self) -> usize {
        words(&self.search_input).iter().filter(|(f, v)| f.is_some() && !v.is_empty()).count()
    }

    /// The Filters window, while it's open.
    pub(crate) fn search_filters_ui(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.search_filters.take() else { return };
        match self.filters_window(ctx, &mut form) {
            Done::Keep => self.search_filters = Some(form),
            Done::Close => {}
            Done::Apply(query) => {
                if query.is_empty() {
                    // Nothing left to look for: the results close, as on Discord.
                    self.search_input.clear();
                    self.search = None;
                    self.search_sent = None;
                } else {
                    self.search_input = query;
                    self.search_suggest.run = true;
                }
            }
        }
    }

    fn filters_window(&mut self, ctx: &egui::Context, f: &mut SearchFilters) -> Done {
        let t = self.theme.clone();
        let ch = f.ch;
        let in_guild = self.store.channels.get(&ch).is_some_and(|c| c.guild_id.is_some());
        let show_in = in_guild || self.cross_dm_search(ch);
        // Members not met yet: ask Discord for those matching what's typed.
        if matches!(f.open, Some(Field::From | Field::Mentions)) && !f.typed.trim().is_empty() {
            let q = f.typed.trim().trim_start_matches('@').to_string();
            if let Some(g) = self.store.channels.get(&ch).and_then(|c| c.guild_id) {
                if f.asked.as_deref() != Some(q.as_str()) {
                    self.backend.send(crate::backend::Command::SearchMembers { guild: g, query: q.clone() });
                    f.asked = Some(q);
                }
            }
        }
        let options = f.open.map(|field| self.filter_options(f, field)).unwrap_or_default();
        let me = self.store.me.as_ref().map(|u| u.username.clone()).unwrap_or_else(|| "username".into());
        let here = self.store.channels.get(&ch).and_then(|c| c.name.clone()).filter(|_| in_guild).unwrap_or_else(|| "general".into());
        let tags = |field: Field, f: &SearchFilters| -> Vec<(String, String, Lead)> {
            let list: &[String] = match field {
                Field::From => &f.from,
                Field::Mentions => &f.mentions,
                Field::In => &f.in_,
                Field::Has => &f.has,
                Field::Author => &f.author,
                _ => &[],
            };
            list.iter()
                .map(|v| match field {
                    Field::From | Field::Mentions => match self.search_user(ch, v).and_then(|id| self.store.users.get(&id)) {
                        Some(u) => (v.clone(), u.display_name().to_string(), Lead::Avatar(Box::new(u.clone()))),
                        None => (v.clone(), v.clone(), Lead::None),
                    },
                    Field::In if !self.cross_dm_search(ch) => (v.clone(), v.clone(), Lead::Glyph(icon::HASH)),
                    Field::Has => (v.clone(), v.clone(), Lead::Glyph(has_glyph(v))),
                    Field::Author => (v.clone(), v.clone(), Lead::Glyph(author_glyph(v))),
                    _ => (v.clone(), v.clone(), Lead::None),
                })
                .collect()
        };
        let mut done = Done::Keep;
        let mut list_at: Option<Rect> = None;
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        if escape {
            if f.open.is_some() {
                f.open = None;
            } else {
                return Done::Close;
            }
        }
        let inner = W - 2.0 - 2.0 * PAD;
        let mut closed = false;
        let dimmed = super::super::guild_pages::modal_frame(ctx, &t, "search_filters", W - 2.0, |ui| {
            // The title 24 px down, Discord's 40 px close button 8 px from
            // the corner, then a line 16 px under the header.
            let (head, _) = ui.allocate_exact_size(vec2(W - 2.0, 56.0), Sense::hover());
            ui.painter().text(pos2(head.left() + PAD, head.top() + 24.0 + 12.0), Align2::LEFT_CENTER, crate::i18n::tr("Filters"), crate::style::bold_font(20.0), t.header_primary);
            let x = Rect::from_min_size(pos2(head.right() - 8.0 - 40.0, head.top() + 8.0), vec2(40.0, 40.0));
            let xr = ui.interact(x, egui::Id::new("search_filters_close"), Sense::click());
            super::super::a11y(&xr, egui::WidgetType::Button, crate::i18n::tr("Close"));
            if xr.hovered() {
                ui.painter().rect_filled(x, 8.0, t.bg_hover);
            }
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(16.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
            closed = xr.on_hover_cursor(CursorIcon::PointingHand).clicked();
            ui.add_space(16.0);
            let y = ui.cursor().top() + 0.5;
            ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0_f32, crate::style::overlay(0.12)));
            ui.add_space(1.0);
            let max_h = (ctx.screen_rect().height() - 260.0).max(200.0);
            egui::ScrollArea::vertical().id_salt("search_filters_body").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                Frame::none().inner_margin(Margin { left: PAD, right: PAD, top: 24.0, bottom: 20.0 }).show(ui, |ui| {
                    ui.set_width(inner);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let mut gap = false;
                    let mut section = |ui: &mut Ui, label: &str, sub: &str| {
                        // 20 px between sections, as Discord web draws them.
                        if gap {
                            ui.add_space(20.0);
                        }
                        gap = true;
                        heading(ui, &t, label, sub);
                    };
                    let field = |ui: &mut Ui, f: &mut SearchFilters, field: Field, placeholder: &str, opts_rect: &mut Option<Rect>| {
                        let tags = tags(field, f);
                        let r = multi_box(ui, &t, f, field, &tags, placeholder);
                        if f.open == Some(field) {
                            *opts_rect = Some(r);
                        }
                    };
                    section(ui, "From", "Sent by any of the selected users");
                    field(ui, f, Field::From, &crate::i18n::trf("ex. {username}", &[("username", &me)]), &mut list_at);
                    if show_in {
                        let sub = if in_guild { "Sent in any of the selected channels" } else { "Sent in any of the selected DMs" };
                        section(ui, "In", sub);
                        field(ui, f, Field::In, &crate::i18n::trf("ex. {channelName}", &[("channelName", &here)]), &mut list_at);
                    }
                    section(ui, "Has", "Includes any of the selected types of data");
                    field(ui, f, Field::Has, crate::i18n::tr("Any content"), &mut list_at);
                    section(ui, "Mentions", "Mentions any of the selected users");
                    field(ui, f, Field::Mentions, &crate::i18n::trf("ex. {username}", &[("username", &me)]), &mut list_at);
                    section(ui, "Date", "When the message was sent");
                    if let Some(r) = date_rows(ui, &t, f) {
                        list_at = Some(r);
                    }
                    if in_guild {
                        section(ui, "Author Type", "Sent by any of the selected types of author");
                        field(ui, f, Field::Author, crate::i18n::tr("ex. Bot"), &mut list_at);
                    }
                    section(ui, "Pinned", "If the message is pinned or not");
                    if let Some(r) = pinned_box(ui, &t, f) {
                        list_at = Some(r);
                    }
                });
            });
            // Footer: Clear Filters on the left; Cancel and Apply on the right.
            Frame::none().inner_margin(Margin { left: PAD, right: PAD, top: 16.0, bottom: 24.0 }).show(ui, |ui| {
                ui.set_width(inner);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let n = f.count();
                    let clear = if n == 0 { crate::i18n::tr("Clear Filters").to_string() } else { format!("{} ({n})", crate::i18n::tr("Clear Filters")) };
                    let (r, resp) = ui.allocate_exact_size(vec2(0.0, ROW_H), Sense::hover());
                    let g = ui.painter().layout_no_wrap(clear, crate::style::medium(16.0), t.text_link);
                    let hit = Rect::from_min_size(pos2(r.left(), r.center().y - g.size().y / 2.0), g.size());
                    let link = ui.interact(hit, egui::Id::new("search_filters_clear"), if n > 0 { Sense::click() } else { Sense::hover() });
                    let color = if n == 0 { t.text_muted } else { t.text_link };
                    ui.painter().galley(hit.min, g, color);
                    if n > 0 && link.hovered() {
                        ui.painter().hline(hit.x_range(), hit.bottom() - 1.0, Stroke::new(1.0_f32, color));
                    }
                    let _ = resp;
                    if link.on_hover_cursor(if n > 0 { CursorIcon::PointingHand } else { CursorIcon::Default }).clicked() {
                        f.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let changed = f.filter_text() != f.start;
                        if super::super::button::Button::primary("Apply Filters").enabled(changed).show(ui, &t).clicked() {
                            done = Done::Apply(f.query());
                        }
                        if super::super::button::Button::secondary("Cancel").show(ui, &t).clicked() {
                            done = Done::Close;
                        }
                    });
                });
            });
        });
        if let (Some(field), Some(at)) = (f.open, list_at) {
            let picked = options_list(ctx, &t, f, field, at, &options);
            if let Some(v) = picked {
                f.pick(field, &v);
            }
            // A press anywhere but the box and its list closes the list.
            let list_rect = ctx.memory(|m| m.area_rect(egui::Id::new("search_filters_list")));
            let pressed_off = ctx.input(|i| i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|p| !at.contains(p) && !list_rect.is_some_and(|r| r.contains(p))));
            if pressed_off {
                f.open = None;
            }
        } else if f.open.is_some() && list_at.is_none() {
            f.open = None;
        }
        if closed || dimmed && f.open.is_none() {
            return Done::Close;
        }
        done
    }

    /// The options of `field`'s list, narrowed to what's typed.
    fn filter_options(&self, f: &SearchFilters, field: Field) -> Vec<Opt> {
        let q = f.typed.trim().to_lowercase();
        let plain = |v: &str, lead: Lead| Opt { value: v.to_string(), label: v.to_string(), trailing: None, lead };
        match field {
            Field::From | Field::Mentions => {
                let q = q.trim_start_matches('@');
                let rank = |u: &User, nick: &Option<String>| -> Option<u8> {
                    let names = [Some(u.username.as_str()), u.global_name.as_deref(), nick.as_deref()];
                    let names: Vec<String> = names.iter().flatten().map(|n| n.to_lowercase()).collect();
                    if names.iter().any(|n| n.starts_with(q)) {
                        Some(0)
                    } else if names.iter().any(|n| n.contains(q)) {
                        Some(1)
                    } else {
                        None
                    }
                };
                let mut users: Vec<(u8, User, Option<String>)> = self.mention_pool(f.ch).into_iter().filter_map(|(u, nick)| Some((rank(&u, &nick)?, u, nick))).collect();
                users.sort_by_key(|(r, _, _)| *r);
                users
                    .into_iter()
                    .take(MAX_OPTIONS)
                    .map(|(_, u, nick)| {
                        let label = nick.clone().unwrap_or_else(|| u.display_name().to_string());
                        Opt { value: u.username.clone(), label, trailing: Some(u.username.clone()), lead: Lead::Avatar(Box::new(u)) }
                    })
                    .collect()
            }
            Field::In if self.cross_dm_search(f.ch) => {
                self.dm_pool().into_iter().map(|(_, n)| n).filter(|n| n.to_lowercase().contains(&q)).take(MAX_OPTIONS).map(|n| plain(&n, Lead::None)).collect()
            }
            Field::In => {
                let q = q.trim_start_matches('#');
                let names = self.channel_pool(f.ch).into_iter().filter_map(|c| c.name.clone()).filter(|n| n.to_lowercase().contains(q));
                names.take(MAX_OPTIONS).map(|n| plain(&n, Lead::Glyph(icon::HASH))).collect()
            }
            Field::Has => HAS.iter().map(|(v, _)| *v).filter(|v| v.contains(&q)).map(|v| plain(v, Lead::Glyph(has_glyph(v)))).collect(),
            Field::Author => AUTHOR_TYPES.iter().filter(|v| v.contains(&q)).map(|v| plain(v, Lead::Glyph(author_glyph(v)))).collect(),
            Field::Pinned => ["true", "false"].iter().map(|v| plain(v, Lead::None)).collect(),
            Field::When(_) => When::ALL.iter().map(|w| Opt { value: w.label().into(), label: crate::i18n::tr(w.label()).into(), trailing: None, lead: Lead::None }).collect(),
        }
    }
}

/// A field's label and the line under it.
fn heading(ui: &mut Ui, t: &Theme, label: &str, sub: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, crate::i18n::tr(label), crate::style::medium(16.0), t.header_primary);
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, crate::i18n::tr(sub), egui::FontId::proportional(14.0), t.interactive_normal);
    ui.add_space(8.0);
}

/// Paints what leads an option or a tag, `size` px, centred at `at`.
fn paint_lead(ui: &Ui, t: &Theme, lead: &Lead, at: egui::Pos2, size: f32, name: &str) {
    match lead {
        Lead::None => {}
        Lead::Avatar(u) => super::super::paint_avatar(ui, Rect::from_center_size(at, vec2(size, size)), Some(super::super::avatar_uri(u, 32, false)), name),
        Lead::Glyph(g) => {
            ui.painter().text(at, Align2::CENTER_CENTER, *g, icon_font(size * 0.85), t.interactive_normal);
        }
    }
}

/// A box of chosen values (tags), what's being typed, and a chevron; a
/// click opens its list. Returns the box.
fn multi_box(ui: &mut Ui, t: &Theme, f: &mut SearchFilters, field: Field, tags: &[(String, String, Lead)], placeholder: &str) -> Rect {
    let open = f.open == Some(field);
    let w = ui.available_width();
    let id = egui::Id::new(("search_filters_box", format!("{field:?}")));
    let edit_id = id.with("edit");
    let mut remove: Option<String> = None;
    // Laid out first to learn its height, then painted under.
    let bg = ui.painter().add(egui::Shape::Noop);
    let inner = Frame::none().inner_margin(Margin { left: if tags.is_empty() { 12.0 } else { 4.0 }, right: 40.0, top: 4.0, bottom: 4.0 }).show(ui, |ui| {
        ui.set_width(w - if tags.is_empty() { 52.0 } else { 44.0 });
        ui.set_min_height(ROW_H - 8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for (value, label, lead) in tags {
                let g = ui.painter().layout_no_wrap(label.clone(), crate::style::medium(14.0), t.text_normal);
                let lead_w = if matches!(lead, Lead::None) { 0.0 } else { 20.0 };
                let tw = 8.0 + lead_w + g.size().x + 4.0 + 16.0 + 4.0;
                let (r, _) = ui.allocate_exact_size(vec2(tw, 30.0), Sense::hover());
                ui.painter().rect_filled(r, 4.0, crate::style::overlay(0.12));
                paint_lead(ui, t, lead, pos2(r.left() + 8.0 + 8.0, r.center().y), 16.0, label);
                let gh = g.size().y;
                ui.painter().galley(pos2(r.left() + 8.0 + lead_w, r.center().y - gh / 2.0), g, t.text_normal);
                let x = Rect::from_center_size(pos2(r.right() - 4.0 - 8.0, r.center().y), vec2(16.0, 16.0));
                let xr = ui.interact(x, id.with(("x", value)), Sense::click());
                super::super::a11y(&xr, egui::WidgetType::Button, crate::i18n::tr("Remove"));
                ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(10.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
                if xr.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    remove = Some(value.clone());
                }
            }
            let room = (ui.available_width()).max(60.0);
            let hint = if tags.is_empty() { placeholder } else { "" };
            if open {
                let edit = egui::TextEdit::singleline(&mut f.typed)
                    .id(edit_id)
                    .frame(false)
                    .hint_text(egui::RichText::new(hint).color(t.text_muted))
                    .font(egui::FontId::proportional(16.0))
                    .text_color(t.text_normal)
                    .desired_width(room)
                    .margin(vec2(4.0, 5.0));
                let resp = ui.add(edit);
                if !resp.has_focus() && !resp.lost_focus() {
                    resp.request_focus();
                }
                // Backspace in an empty box takes off the last tag.
                if resp.has_focus() && f.typed.is_empty() && ui.input(|i| i.key_pressed(Key::Backspace)) {
                    remove = tags.last().map(|(v, ..)| v.clone());
                }
            } else if tags.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(room, ROW_H - 8.0), Sense::hover());
                ui.painter().text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, hint, egui::FontId::proportional(16.0), t.text_muted);
            }
        });
    });
    let r = inner.response.rect.with_min_x(ui.max_rect().left()).with_max_x(ui.max_rect().left() + w);
    let resp = ui.interact(r, id, Sense::click());
    let (fill, edge) = box_colors(t, open, resp.hovered());
    ui.painter().set(bg, egui::Shape::rect_filled(r, 8.0, fill));
    ui.painter().rect_stroke(r.shrink(0.5), 8.0, Stroke::new(1.0_f32, edge));
    let chevron = Rect::from_center_size(pos2(r.right() - 20.0, r.top() + ROW_H / 2.0), vec2(20.0, 20.0));
    ui.painter().text(chevron.center(), Align2::CENTER_CENTER, icon::CHEVRON_DOWN, icon_font(14.0), t.interactive_normal);
    if resp.on_hover_cursor(CursorIcon::Text).clicked() {
        if open {
            f.open = None;
        } else {
            f.open = Some(field);
            f.typed.clear();
        }
    }
    if let Some(v) = remove {
        if let Some(list) = f.values(field) {
            list.retain(|x| x != &v);
        }
    }
    r
}

/// A one-choice box: `label` (or the placeholder), a × to clear it when
/// `clearable`, and a chevron. Returns the box and whether × was clicked.
fn single_box(ui: &mut Ui, t: &Theme, f: &mut SearchFilters, field: Field, w: f32, label: Option<&str>, placeholder: &str, clearable: bool) -> (Rect, bool) {
    let open = f.open == Some(field);
    let id = egui::Id::new(("search_filters_box", format!("{field:?}")));
    let (r, resp) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::click());
    let (fill, edge) = box_colors(t, open, resp.hovered());
    ui.painter().rect_filled(r, 8.0, fill);
    ui.painter().rect_stroke(r.shrink(0.5), 8.0, Stroke::new(1.0_f32, edge));
    let (text, color) = match label {
        Some(l) => (l, t.text_normal),
        None => (placeholder, t.text_muted),
    };
    let clip = ui.painter().with_clip_rect(r.shrink2(vec2(12.0, 0.0)).with_max_x(r.right() - 40.0));
    clip.text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, text, egui::FontId::proportional(16.0), color);
    let mut cleared = false;
    if clearable && label.is_some() {
        let x = Rect::from_center_size(pos2(r.right() - 44.0, r.center().y), vec2(20.0, 20.0));
        let xr = ui.interact(x, id.with("clear"), Sense::click());
        super::super::a11y(&xr, egui::WidgetType::Button, crate::i18n::tr("Clear"));
        ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(11.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
        cleared = xr.on_hover_cursor(CursorIcon::PointingHand).clicked();
    }
    ui.painter().text(pos2(r.right() - 20.0, r.center().y), Align2::CENTER_CENTER, icon::CHEVRON_DOWN, icon_font(14.0), t.interactive_normal);
    if !cleared && resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        f.open = if open { None } else { Some(field) };
        f.typed.clear();
    }
    (r, cleared)
}

fn pinned_box(ui: &mut Ui, t: &Theme, f: &mut SearchFilters) -> Option<Rect> {
    let label = f.pinned.map(|p| if p { "true" } else { "false" });
    let w = ui.available_width();
    let (r, cleared) = single_box(ui, t, f, Field::Pinned, w, label, crate::i18n::tr("ex. True"), true);
    if cleared {
        f.pinned = None;
        f.open = None;
    }
    (f.open == Some(Field::Pinned)).then_some(r)
}

/// The date rows (Before / After / During, a day, a bin) and "Add date".
/// Returns the open Before / After / During box, if any.
fn date_rows(ui: &mut Ui, t: &Theme, f: &mut SearchFilters) -> Option<Rect> {
    let w = ui.available_width();
    let mut open_at = None;
    let mut remove = None;
    let first = chrono::NaiveDate::from_ymd_opt(FIRST_DAY.0, FIRST_DAY.1, FIRST_DAY.2);
    let today = chrono::Local::now().date_naive();
    for i in 0..f.dates.len() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let when = crate::i18n::tr(f.dates[i].0.label()).to_string();
            let (r, _) = single_box(ui, t, f, Field::When(i), 136.0, Some(&when), "", false);
            if f.open == Some(Field::When(i)) {
                open_at = Some(r);
            }
            let day_w = w - 136.0 - 8.0 - ROW_H - 8.0;
            ui.scope(|ui| {
                date_look(ui, t);
                let mut day = f.dates[i].1;
                let salt = format!("search_filters_day{i}");
                let picker = egui_extras::DatePickerButton::new(&mut day).id_salt(&salt).calendar_week(false).show_icon(false).format("%-d %b %Y");
                let r = ui.add_sized(vec2(day_w, ROW_H), picker);
                ui.painter().text(pos2(r.rect.right() - 20.0, r.rect.center().y), Align2::CENTER_CENTER, icon::CALENDAR, icon_font(15.0), t.interactive_normal);
                // Discord's picker stops at its launch day and today.
                let day = first.map_or(day, |first| day.max(first)).min(today);
                f.dates[i].1 = day;
            });
            let (bin, resp) = ui.allocate_exact_size(vec2(ROW_H, ROW_H), Sense::click());
            super::super::a11y(&resp, egui::WidgetType::Button, crate::i18n::tr("Delete"));
            if resp.hovered() {
                ui.painter().rect_filled(bin, 8.0, t.bg_hover);
            }
            ui.painter().text(bin.center(), Align2::CENTER_CENTER, icon::DELETE, icon_font(18.0), if resp.hovered() { t.danger } else { t.interactive_normal });
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                remove = Some(i);
            }
        });
        ui.add_space(8.0);
    }
    if let Some(i) = remove {
        f.dates.remove(i);
        f.open = None;
        open_at = None;
    }
    if f.dates.len() < MAX_DATES {
        let add = super::super::button::Button::secondary("Add date").icon(icon::ADD).width(w).show(ui, t);
        if add.clicked() {
            f.dates.push((When::Before, today));
        }
    }
    open_at
}

/// The date picker's button, as one of the window's boxes.
fn date_look(ui: &mut Ui, t: &Theme) {
    ui.style_mut().spacing.button_padding = vec2(12.0, 11.0);
    ui.style_mut().override_font_id = Some(egui::FontId::proportional(16.0));
    let w = &mut ui.visuals_mut().widgets;
    for s in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.weak_bg_fill = t.input_bg;
        s.bg_fill = t.input_bg;
        s.rounding = egui::Rounding::same(8.0);
        s.expansion = 0.0;
        s.fg_stroke.color = t.text_normal;
    }
    w.inactive.bg_stroke = Stroke::new(1.0_f32, t.border_subtle);
    w.hovered.bg_stroke = Stroke::new(1.0_f32, t.interactive_muted);
    w.active.bg_stroke = Stroke::new(1.0_f32, t.accent);
    w.open.bg_stroke = Stroke::new(1.0_f32, t.accent);
}

/// The open box's list under it (above it when there's no room): Mana's
/// listbox, 4 px in, 40 px options with 4 px corners, a checkbox on the
/// right of a list's options. The option clicked, if any.
fn options_list(ctx: &egui::Context, t: &Theme, f: &SearchFilters, field: Field, at: Rect, options: &[Opt]) -> Option<String> {
    let multi = !matches!(field, Field::Pinned | Field::When(_));
    let h = (options.len().max(1) as f32 * ROW_H + 8.0).min(LIST_MAX_H);
    let below = at.bottom() + 4.0 + h <= ctx.screen_rect().bottom() - 8.0;
    let top = if below { at.bottom() + 4.0 } else { at.top() - 4.0 - h };
    let mut picked = None;
    let area = egui::Area::new(egui::Id::new("search_filters_list")).order(Order::Tooltip).fixed_pos(pos2(at.left(), top)).show(ctx, |ui| {
        let shadow = egui::epaint::Shadow { offset: vec2(0.0, 2.0), blur: 8.0, spread: 0.0, color: Color32::from_black_alpha(41) };
        Frame::none().fill(t.bg_floating).rounding(8.0).stroke(Stroke::new(1.0_f32, crate::style::overlay(0.12))).shadow(shadow).inner_margin(4.0).show(ui, |ui| {
            ui.set_width(at.width() - 8.0);
            if options.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(at.width() - 8.0, ROW_H), Sense::hover());
                ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr("No results found"), egui::FontId::proportional(14.0), t.text_muted);
                return;
            }
            egui::ScrollArea::vertical().max_height(LIST_MAX_H - 8.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for o in options {
                    let (r, resp) = ui.allocate_exact_size(vec2(at.width() - 8.0, ROW_H), Sense::click());
                    let on = f.picked(field, &o.value);
                    if resp.hovered() {
                        ui.painter().rect_filled(r, 4.0, crate::style::overlay(0.16));
                    }
                    // A 32 px leading slot (a 24 px avatar or a 20 px icon), the
                    // label 4 px after it, the checkbox 4 px from the end.
                    let mut x = r.left() + 8.0;
                    if !matches!(o.lead, Lead::None) {
                        paint_lead(ui, t, &o.lead, pos2(r.left() + 16.0, r.center().y), if matches!(o.lead, Lead::Avatar(_)) { 24.0 } else { 20.0 }, &o.label);
                        x = r.left() + 36.0;
                    }
                    let right = r.right() - if multi { 32.0 } else { 12.0 };
                    let clip = ui.painter().with_clip_rect(r.with_max_x(right));
                    let g = clip.layout_no_wrap(o.label.clone(), egui::FontId::proportional(16.0), t.text_normal);
                    let gw = g.size().x;
                    let gh = g.size().y;
                    clip.galley(pos2(x, r.center().y - gh / 2.0), g, t.text_normal);
                    if let Some(tr) = &o.trailing {
                        clip.text(pos2(x + gw + 6.0, r.center().y), Align2::LEFT_CENTER, tr, egui::FontId::proportional(14.0), t.text_muted);
                    }
                    if multi {
                        let b = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(20.0, 20.0));
                        super::super::guild_menu::paint_check(ui, t, b, on);
                    } else if on {
                        ui.painter().text(pos2(r.right() - 18.0, r.center().y), Align2::CENTER_CENTER, icon::CHECK, icon_font(14.0), t.accent);
                    }
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        picked = Some(o.value.clone());
                    }
                }
            });
        });
    });
    ctx.move_to_top(area.response.layer_id);
    // Enter takes the first option of what's typed.
    if picked.is_none() && multi && !f.typed.trim().is_empty() && ctx.input(|i| i.key_pressed(Key::Enter)) {
        picked = options.iter().find(|o| !f.picked(field, &o.value)).map(|o| o.value.clone());
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_reads_and_writes_the_search_text() {
        let f = SearchFilters::new(Id(1), "hello from: vr has:image in:\"Road Trip\" before: 2026-01-02 pinned:true world authorType:bot");
        assert_eq!(f.from, ["vr"]);
        assert_eq!(f.has, ["image"]);
        assert_eq!(f.in_, ["Road Trip"]);
        assert_eq!(f.dates, [(When::Before, chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap())]);
        assert_eq!(f.pinned, Some(true));
        assert_eq!(f.author, ["bot"]);
        assert_eq!(f.rest, "hello world");
        assert_eq!(f.count(), 6);
        assert_eq!(f.query(), "from: vr in: \"Road Trip\" has: image before: 2026-01-02 pinned: true authorType: bot hello world");
        // What it writes reads back the same.
        let again = SearchFilters::new(Id(1), &f.query());
        assert_eq!(again.filter_text(), f.filter_text());
        assert_eq!(again.rest, f.rest);
    }

    #[test]
    fn picking_toggles_and_clearing_keeps_the_words() {
        let mut f = SearchFilters::new(Id(1), "cats has:link");
        f.pick(Field::Has, "video");
        f.pick(Field::Has, "link");
        assert_eq!(f.has, ["video"]);
        f.pick(Field::Pinned, "false");
        assert_eq!(f.pinned, Some(false));
        assert_ne!(f.filter_text(), f.start);
        f.clear();
        assert_eq!(f.count(), 0);
        assert_eq!(f.query(), "cats");
    }
}
