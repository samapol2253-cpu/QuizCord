//! Favorites, as Discord's web client has it (read from web build 693686,
//! 2026-12-14): the Favorites server's channel list with its own categories,
//! its header and "+" menus, the Add to Favorites picker, nicknames,
//! categories, Thread Settings, the suggestions on an empty Favorites, and
//! adding channels and DMs from their menus and taking them out. All of it
//! is the account's settings (field 15), sent whole on each change.

use super::guild_menu::{dialog, draw_menu, footer, item, paint_check, primary, radio_row, secondary, sub_path_id, Row};
use crate::app::{RustCord, FAVORITES};
use crate::store::Store;
use crate::style::{bold, bold_font, icon, icon_font, Theme};
use discord::model::{channel_kind, Channel, Id};
use discord::settings_proto::{Favorite, FavoriteCheck, FavoriteTarget, FAVORITES_CAP};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Frame, Key, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui};
use reqwest::Method;
use serde_json::json;

/// Free accounts may keep this many favourites (categories don't count).
pub const FREE_FAVORITES: usize = 3;
/// With Nitro, and the most anyone may have.
pub const MAX_FAVORITES: usize = FAVORITES_CAP;
/// How many the picker adds at once, like Discord's.
const PICK_MAX: usize = 20;
/// Discord's dismissed-content flag for the suggestions on an empty Favorites.
const SUGGESTIONS_DISMISSED: usize = 807;
/// The category Discord puts suggested channels in.
const SUGGESTED_CATEGORY: &str = "Channels";
/// The category joined threads go to when they don't get their server's.
const AUTO_ADDED: &str = "Auto-Added Threads";
/// How soon after joining a thread Discord still counts it as just joined.
const JUST_JOINED_MS: u64 = 60_000;

/// Which Favorites menu is open.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FavMenu {
    /// The header's (and the rail star's): Thread Settings, Hide Favorites.
    Header,
    /// The "+" button's and the empty list's: Add to Favorites, Create Category.
    Plus,
    /// A Favorites category's.
    Category(Id),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum FavAct {
    ThreadSettings,
    Hide,
    Reset,
    Add,
    CreateCategory,
    MarkRead,
    AddTo,
    Rename,
    MoveFirst,
    MoveLast,
    Remove,
    CopyId,
}

/// Something the Add to Favorites picker lists.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pick {
    Channel(Id),
    /// A friend without an open DM (one is opened when it's added).
    User(Id),
}

/// A Favorites dialog, while open.
pub enum FavDialog {
    Picker { query: String, picked: Vec<Pick>, parent: Option<Id>, focus: bool },
    /// Change Nickname (a channel or group) or Rename Category.
    Nickname { id: Id, text: String, hint: String, category: bool, focus: bool },
    CreateCategory { name: String, focus: bool },
    RemoveCategory { id: Id, name: String },
    /// Auto-add, prune, prune everywhere, and what they were on opening.
    ThreadSettings { auto: Option<bool>, prune: Option<u32>, all: bool, was: (Option<bool>, Option<u32>, bool) },
}

/// A row of the Favorites channel list.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Entry(Id),
    Category(Id),
}

/// A new snowflake for now, as Discord's client makes a category's ID.
fn snowflake_now() -> Id {
    Id::from_timestamp_ms(crate::app::now_ms())
}

/// What RustCord knows of a favourite's channel, for Discord's clean-up.
/// While a server is down its channels aren't known: then nothing is let
/// go, nor before the account has loaded.
fn checker(store: &Store, demo: bool) -> impl Fn(Id) -> FavoriteCheck + '_ {
    move |id| match store.channels.get(&id) {
        Some(c) if c.guild_id.is_some() && !store.can_view(c) => FavoriteCheck::Hidden,
        Some(c) => FavoriteCheck::Here(c.kind),
        None if demo || store.me.is_none() || !store.unavailable_guilds.is_empty() => FavoriteCheck::Unknown,
        None => FavoriteCheck::Missing,
    }
}

/// Is `voice` a voice-like channel (they sort after the rest in a group)?
fn is_voice(store: &Store, id: Id) -> bool {
    store.channels.get(&id).is_some_and(|c| channel_kind::is_voice(c.kind))
}

impl RustCord {
    /// How many favourites this account may keep: Nitro (not Basic) lifts
    /// Discord's free limit.
    pub fn favorite_limit(&self) -> usize {
        let nitro = self.store.me.as_ref().and_then(|u| u.premium_type) == Some(2);
        if nitro { MAX_FAVORITES } else { FREE_FAVORITES }
    }

    /// Add channels or DMs to Favorites, at the top or in a Favorites
    /// category; past the limit, Discord's dialog says how far it goes.
    pub fn add_to_favorites(&mut self, channels: &[Id], target: FavoriteTarget) {
        let new: Vec<(Id, u8)> = channels.iter().filter(|c| !self.store.is_favorite(**c)).map(|c| (*c, self.store.channels.get(c).map_or(0, |ch| ch.kind))).collect();
        if new.is_empty() {
            return;
        }
        let limit = self.favorite_limit();
        let added = self.account_proto.add_favorites(&new, target, limit, false, &checker(&self.store, self.demo));
        match added {
            Ok(a) => {
                if let Some(cap) = a.stopped {
                    self.favorites_limit = Some(if cap { MAX_FAVORITES } else { limit });
                }
                if self.send_favorites(Ok(a.patch)) && a.added > 0 {
                    self.toast(crate::i18n::tr("Added to Favourites!"), false);
                }
            }
            Err(e) => log::warn!("favorites: couldn't add: {e}"),
        }
    }

    /// Take a channel, DM or Favorites category out of Favorites. If it's
    /// what's open in the Favorites server, the one above it opens (else
    /// the first left, else none), like Discord.
    pub fn remove_from_favorites(&mut self, id: Id) {
        let viewing = self.current_guild == Some(FAVORITES) && self.current_channel == Some(id);
        let order: Vec<Id> = self.favorite_lines().into_iter().filter_map(|l| if let Line::Entry(e) = l { Some(e) } else { None }).collect();
        let patch = self.account_proto.remove_favorite(id, &checker(&self.store, self.demo));
        if !self.send_favorites(patch) || !viewing {
            return;
        }
        let at = order.iter().position(|e| *e == id).unwrap_or(0);
        let left: Vec<Id> = order.iter().copied().filter(|e| *e != id && self.store.is_favorite(*e)).collect();
        let next = left.get(at.saturating_sub(1)).or_else(|| left.first()).copied();
        self.select_channel(next);
    }

    /// Send a Favorites change (made in `account_proto`) to Discord and show
    /// it here. False when nothing changed or it couldn't be made.
    pub(crate) fn send_favorites(&mut self, patch: Result<Option<String>, discord::settings_proto::DecodeError>) -> bool {
        match patch {
            Ok(Some(patch)) => {
                self.store.favorites = self.account_proto.favorites();
                if !self.demo {
                    self.api("favorites:save", Method::PATCH, "/users/@me/settings-proto/1", Some(json!({ "settings": patch })));
                }
                true
            }
            Ok(None) => false,
            Err(e) => {
                log::warn!("favorites: couldn't change them: {e}");
                false
            }
        }
    }

    /// Whether the account's Developer Mode is on (Discord's own setting).
    pub(crate) fn developer_mode(&self) -> bool {
        self.account_proto.bool(&[9, 2]).unwrap_or(false)
    }

    // ---- the channel list -------------------------------------------------

    /// The Favorites list's rows in Discord's order: favourites outside a
    /// category, then each category with its own; in each, text-like before
    /// voice, then by position.
    fn favorite_lines(&self) -> Vec<Line> {
        let favs = self.store.favorite_channels();
        let is_cat = |p: Id| favs.iter().any(|c| c.category && c.id == p);
        let key = |f: &&&Favorite| (u32::from(is_voice(&self.store, f.id)), f.position, f.id);
        let mut lines = Vec::new();
        let mut loose: Vec<&&Favorite> = favs.iter().filter(|f| !f.category && f.parent_id.is_none_or(|p| !is_cat(p))).collect();
        loose.sort_by_key(key);
        lines.extend(loose.into_iter().map(|f| Line::Entry(f.id)));
        let mut cats: Vec<&&Favorite> = favs.iter().filter(|f| f.category).collect();
        cats.sort_by_key(|f| (f.position, f.id));
        for cat in cats {
            lines.push(Line::Category(cat.id));
            let mut inside: Vec<&&Favorite> = favs.iter().filter(|f| !f.category && f.parent_id == Some(cat.id)).collect();
            inside.sort_by_key(key);
            lines.extend(inside.into_iter().map(|f| Line::Entry(f.id)));
        }
        lines
    }

    /// The name a favourite shows: its Favorites nickname (not for a 1:1
    /// DM), else its own.
    pub fn favorite_name(&self, c: &Channel) -> String {
        let nick = self.store.favorites.channels.iter().find(|f| f.id == c.id).and_then(|f| f.nickname.clone()).filter(|_| c.kind != channel_kind::DM);
        nick.unwrap_or_else(|| self.store.label(c))
    }

    fn category_name(&self, id: Id) -> String {
        self.store.favorites.channels.iter().find(|f| f.id == id).and_then(|f| f.nickname.clone()).unwrap_or_default()
    }

    /// The Favorites server's channel list (the sidebar under its header).
    pub(super) fn favorites_list(&mut self, ui: &mut Ui, t: &Theme) {
        // Right-click on the empty part of the list: the "+" menu (registered
        // first, so every row wins over it).
        let empty = ui.interact(ui.clip_rect(), egui::Id::new("favorites_list_empty"), Sense::click());
        if empty.secondary_clicked() {
            if let Some(p) = empty.interact_pointer_pos() {
                self.open_favorites_menu(FavMenu::Plus, p);
            }
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        if !self.store.favorite_channels().iter().any(|f| !f.category) {
            self.favorites_empty_list(ui, t);
            return;
        }
        let lines = self.favorite_lines();
        let mut select = None;
        let mut toggle = None;
        let mut menu: Option<(Line, Pos2)> = None;
        let mut targets: Vec<(Rect, Line)> = Vec::new();
        let mut folded = false;
        let drag = drag_id();
        let dragging: Option<Id> = ui.data(|d| d.get_temp(drag));
        let mut started = None;
        ui.add_space(8.0);
        for line in lines {
            match line {
                Line::Category(cat) => {
                    let Some(f) = self.store.favorites.channels.iter().find(|f| f.id == cat) else { continue };
                    folded = f.collapsed;
                    ui.add_space(16.0);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click_and_drag());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let c = if resp.hovered() { t.interactive_hover } else { t.channel_default };
                    let painter = ui.painter_at(r);
                    let name = f.nickname.clone().unwrap_or_default();
                    let text = super::paint_text_emoji(ui, &painter, pos2(r.left() + 16.0, r.center().y), &name, crate::style::medium(14.0), c);
                    painter.text(pos2(text.right() + 10.0, r.center().y), Align2::CENTER_CENTER, if folded { icon::CHEVRON } else { icon::CHEVRON_DOWN }, icon_font(8.0), c);
                    if resp.clicked() {
                        toggle = Some((cat, !folded));
                    }
                    if resp.secondary_clicked() {
                        menu = resp.interact_pointer_pos().map(|p| (line, p));
                    }
                    if resp.drag_started() {
                        started = Some(cat);
                    }
                    targets.push((r, line));
                }
                Line::Entry(id) => {
                    let Some(c) = self.store.channels.get(&id) else { continue };
                    let selected = self.current_guild == Some(FAVORITES) && self.current_channel == Some(id);
                    let unread = self.store.is_unread(id);
                    let mentions = self.store.mentions(id);
                    let muted = self.store.channel_muted(id);
                    let private = c.guild_id.is_none();
                    // A folded category keeps only what's open or unread (never
                    // muted channels, DMs or voice), like Discord's.
                    if folded && !(selected || (unread || mentions > 0) && !muted && !private && !channel_kind::is_voice(c.kind)) {
                        continue;
                    }
                    let name = self.favorite_name(c);
                    let glyph = if private { " " } else { super::channel_icon(c.kind) };
                    let (resp, _) = super::sidebar::channel_row(ui, t, selected, unread, muted, mentions, glyph, &name, super::sidebar::RowRight::default());
                    let r = resp.rect;
                    if private {
                        // A DM's picture where a channel's icon goes.
                        let av = Rect::from_center_size(pos2(r.left() + 26.0, r.center().y), vec2(20.0, 20.0));
                        let url = match c.kind {
                            channel_kind::GROUP_DM => Some(super::group_dm_icon(ui.ctx(), c, 64)),
                            _ => c.recipients.first().map(|u| u.avatar_or_default(64)),
                        };
                        super::paint_avatar(ui, av, url, &name);
                    }
                    let resp = resp.interact(Sense::click_and_drag());
                    let resp = match c.guild_id.and_then(|g| self.store.guilds.get(&g)) {
                        Some(g) => resp.on_hover_text(g.guild.name.clone()),
                        None => resp,
                    };
                    if resp.clicked() {
                        select = Some(id);
                    }
                    if resp.secondary_clicked() {
                        menu = resp.interact_pointer_pos().map(|p| (line, p));
                    }
                    if resp.drag_started() {
                        started = Some(id);
                    }
                    targets.push((r, line));
                }
            }
        }
        ui.add_space(16.0);
        if let Some(id) = started {
            ui.data_mut(|d| d.insert_temp(drag, id));
        }
        if let Some(dragged) = dragging {
            self.favorites_drag(ui, t, dragged, &targets);
        }
        if let Some((cat, collapsed)) = toggle {
            let patch = self.account_proto.set_favorite_collapsed(Some(cat), collapsed);
            self.send_favorites(patch);
        }
        match menu {
            Some((Line::Category(cat), p)) => self.open_favorites_menu(FavMenu::Category(cat), p),
            Some((Line::Entry(id), p)) => match self.store.channels.get(&id).map(|c| c.guild_id.is_some()) {
                Some(true) => self.open_channel_menu(id, p),
                Some(false) => self.open_dm_menu(id, p),
                None => {}
            },
            None => {}
        }
        if let Some(id) = select {
            self.current_guild = Some(FAVORITES);
            self.select_channel(Some(id));
        }
    }

    /// While a favourite or category is dragged: a line where it lands, and
    /// letting go moves it (Discord's order: zero-based positions in each
    /// group, only the ones that changed sent).
    fn favorites_drag(&mut self, ui: &mut Ui, t: &Theme, dragged: Id, targets: &[(Rect, Line)]) {
        let (pos, released, down, escape) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.any_released(), i.pointer.primary_down(), i.key_pressed(Key::Escape)));
        if escape || (!down && !released) {
            ui.data_mut(|d| d.remove::<Id>(drag_id()));
            return;
        }
        let Some(pos) = pos else { return };
        let is_cat = self.store.favorites.channels.iter().any(|f| f.id == dragged && f.category);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let target = targets
            .iter()
            .filter(|(_, l)| *l != Line::Entry(dragged) && *l != Line::Category(dragged))
            .filter(|(_, l)| !is_cat || matches!(l, Line::Category(_)))
            .min_by(|a, b| (a.0.center().y - pos.y).abs().total_cmp(&(b.0.center().y - pos.y).abs()))
            .copied();
        let layer = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("fav_drag_layer")));
        if let Some((r, l)) = target {
            let after = pos.y > r.center().y || (!is_cat && matches!(l, Line::Category(_)));
            let y = if after { r.bottom() + 1.0 } else { r.top() - 1.0 };
            layer.line_segment([pos2(r.left() + 8.0, y), pos2(r.right() - 8.0, y)], Stroke::new(2.0_f32, t.accent));
            layer.circle_filled(pos2(r.left() + 8.0, y), 3.0, t.accent);
        }
        ui.ctx().request_repaint();
        if !released {
            return;
        }
        ui.data_mut(|d| d.remove::<Id>(drag_id()));
        let Some((r, l)) = target else { return };
        let after = pos.y > r.center().y;
        let favs = self.store.favorites.channels.clone();
        let position = |id: Id| favs.iter().find(|f| f.id == id).map(|f| f.position);
        let mut moves: Vec<(Id, Option<u32>, Option<Option<Id>>)> = Vec::new();
        if is_cat {
            let Line::Category(on) = l else { return };
            let mut cats: Vec<&Favorite> = favs.iter().filter(|f| f.category && f.id != dragged).collect();
            cats.sort_by_key(|f| (f.position, f.id));
            let mut order: Vec<Id> = cats.iter().map(|f| f.id).collect();
            let at = order.iter().position(|x| *x == on).map_or(order.len(), |i| i + usize::from(after));
            order.insert(at.min(order.len()), dragged);
            for (i, id) in order.iter().enumerate() {
                if position(*id) != Some(i as u32) {
                    moves.push((*id, Some(i as u32), None));
                }
            }
        } else {
            // Over a category: last in it. Over a favourite: beside it, in
            // its group.
            let is_cat = |p: Id| favs.iter().any(|c| c.category && c.id == p);
            let (parent, beside) = match l {
                Line::Category(c) => (Some(c), None),
                Line::Entry(e) => (favs.iter().find(|f| f.id == e).and_then(|f| f.parent_id).filter(|p| is_cat(*p)), Some((e, after))),
            };
            let voice = |id: Id| is_voice(&self.store, id);
            let mut group: Vec<&Favorite> = favs.iter().filter(|f| !f.category && f.id != dragged && f.parent_id.filter(|p| is_cat(*p)) == parent).collect();
            group.sort_by_key(|f| (u32::from(voice(f.id)), f.position, f.id));
            let mut order: Vec<Id> = group.iter().map(|f| f.id).collect();
            let at = match beside {
                Some((e, after)) => order.iter().position(|x| *x == e).map_or(order.len(), |i| i + usize::from(after)),
                None => order.len(),
            };
            order.insert(at.min(order.len()), dragged);
            let old_parent = favs.iter().find(|f| f.id == dragged).and_then(|f| f.parent_id).filter(|p| is_cat(*p));
            for (i, id) in order.iter().enumerate() {
                let moved_here = *id == dragged && old_parent != parent;
                if position(*id) != Some(i as u32) || moved_here {
                    moves.push((*id, Some(i as u32), moved_here.then_some(parent)));
                }
            }
        }
        let patch = self.account_proto.move_favorites(&moves);
        self.send_favorites(patch);
    }

    /// An empty Favorites: Discord's suggestions (unless dismissed) and how
    /// to add the first one.
    fn favorites_empty_list(&mut self, ui: &mut Ui, t: &Theme) {
        let w = ui.available_width();
        let pad = 12.0;
        let suggestions = if self.account_proto.content_dismissed(SUGGESTIONS_DISMISSED) { Vec::new() } else { self.favorite_suggestions(4) };
        let mut add = None;
        let mut dismiss = false;
        if !suggestions.is_empty() {
            ui.add_space(8.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
            ui.painter().text(pos2(r.left() + pad, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Suggested"), crate::style::medium(12.0), t.text_muted);
            let x = Rect::from_center_size(pos2(r.right() - pad - 6.0, r.center().y), vec2(18.0, 18.0));
            let xr = ui.interact(x, egui::Id::new("fav_suggest_dismiss"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(10.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
            dismiss = xr.on_hover_text(crate::i18n::tr("Dismiss")).clicked();
            for id in suggestions {
                let Some(c) = self.store.channels.get(&id) else { continue };
                let (r, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
                let name = self.store.label(c);
                let av = Rect::from_center_size(pos2(r.left() + pad + 12.0, r.center().y), vec2(24.0, 24.0));
                let sub = match c.guild_id.and_then(|g| self.store.guilds.get(&g)) {
                    Some(g) => {
                        super::paint_avatar(ui, av, g.guild.icon_url(64), &g.guild.name);
                        // The channel's icon on the server picture's corner.
                        let badge = Rect::from_center_size(av.right_bottom() - vec2(2.0, 2.0), vec2(14.0, 14.0));
                        ui.painter().circle_filled(badge.center(), 7.0, t.bg_secondary);
                        super::paint_icon(ui.painter(), badge.shrink(2.0), super::channel_icon(c.kind), t.text_muted);
                        g.guild.name.clone()
                    }
                    None => {
                        let url = match c.kind {
                            channel_kind::GROUP_DM => Some(super::group_dm_icon(ui.ctx(), c, 64)),
                            _ => c.recipients.first().map(|u| u.avatar_or_default(64)),
                        };
                        super::paint_avatar(ui, av, url, &name);
                        crate::i18n::tr("Direct Message").to_string()
                    }
                };
                let painter = ui.painter_at(r.with_max_x(r.right() - 64.0));
                painter.text(pos2(av.right() + 12.0, r.center().y - 8.0), Align2::LEFT_CENTER, &name, crate::style::medium(14.0), t.header_primary);
                painter.text(pos2(av.right() + 12.0, r.center().y + 9.0), Align2::LEFT_CENTER, &sub, FontId::proportional(11.0), t.text_muted);
                let b = Rect::from_min_size(pos2(r.right() - pad - 48.0, r.center().y - 12.0), vec2(48.0, 24.0));
                if super::button::Button::secondary("Add").size(super::button::Size::Xs).show_at(ui, t, b, egui::Id::new(("fav_suggest_add", id))).clicked() {
                    add = Some(id);
                }
            }
            ui.add_space(8.0);
            let y = ui.cursor().top();
            ui.painter().hline((ui.max_rect().left() + pad)..=(ui.max_rect().right() - pad), y, Stroke::new(1.0_f32, t.border_subtle));
            ui.add_space(8.0);
        }
        ui.add_space(16.0);
        let mut open_picker = false;
        Frame::none().inner_margin(Margin::symmetric(pad, 0.0)).show(ui, |ui| {
            ui.label(bold(crate::i18n::tr("Fill up your Favourites")).size(14.0).color(t.header_primary));
            ui.add_space(6.0);
            // "Right-click any channel or DM and [add to your Favorites] for
            // quick access.": the link opens the picker.
            let full = crate::i18n::tr("Right-click any channel or DM and add to your Favourites for quick access.");
            let link = crate::i18n::tr("add to your Favourites");
            let fmt = |c: Color32| egui::TextFormat { font_id: FontId::proportional(12.0), color: c, line_height: Some(16.0), ..Default::default() };
            let mut job = egui::text::LayoutJob::default();
            let (before, after, has_link) = match full.split_once(link) {
                Some((b, a)) => (b, a, true),
                None => (full, "", false),
            };
            job.append(before, 0.0, fmt(t.text_muted));
            if has_link {
                job.append(link, 0.0, fmt(t.text_link));
            }
            job.append(after, 0.0, fmt(t.text_muted));
            job.wrap.max_width = ui.available_width();
            let g = ui.fonts(|f| f.layout_job(job));
            let (r, resp) = ui.allocate_exact_size(g.size(), Sense::click());
            let start = before.chars().count();
            let on_link = |p: Pos2| has_link && (start..start + link.chars().count()).contains(&g.cursor_from_pos(p - r.min).ccursor.index);
            let hover_link = resp.hover_pos().is_some_and(on_link);
            if hover_link {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            open_picker = resp.clicked() && resp.interact_pointer_pos().is_some_and(on_link);
            ui.painter().galley(r.min, g.clone(), t.text_muted);
        });
        if open_picker {
            self.open_favorites_picker(None);
        }
        if let Some(id) = add {
            self.add_to_favorites(&[id], FavoriteTarget::Named(SUGGESTED_CATEGORY, snowflake_now()));
        }
        if dismiss {
            match self.account_proto.set_content_dismissed(SUGGESTIONS_DISMISSED, true) {
                Ok(patch) if !self.demo => self.api("us:proto", Method::PATCH, "/users/@me/settings-proto/1", Some(json!({ "settings": patch }))),
                Ok(_) => {}
                Err(e) => log::warn!("favorites: couldn't dismiss the suggestions: {e}"),
            }
        }
    }

    /// Channels and DMs to suggest for Favorites, from where you've been
    /// lately (each server's last channel, newest first) taking turns with
    /// your DMs (newest messages first). Nothing is asked of Discord for it.
    fn favorite_suggestions(&self, n: usize) -> Vec<Id> {
        let me = self.store.me_id();
        let ok = |id: &Id| {
            !self.store.is_favorite(*id)
                && self.store.channels.get(id).is_some_and(|c| match c.guild_id {
                    None => c.kind == channel_kind::GROUP_DM || c.recipients.first().is_some_and(|u| Some(u.id) != me),
                    Some(g) => !self.store.lurking.contains(&g) && self.store.can_view(c) && (channel_kind::is_text(c.kind) || channel_kind::is_voice(c.kind)) && !channel_kind::is_thread(c.kind),
                })
        };
        let mut channels: Vec<Id> = self.last_channel.iter().filter(|(g, _)| g.is_some_and(|g| g != FAVORITES)).map(|(_, c)| *c).filter(ok).collect();
        channels.sort_by_key(|c| std::cmp::Reverse(self.store.channels.get(c).and_then(|c| c.last_message_id).unwrap_or(*c)));
        let dms: Vec<Id> = self.store.dm_list().into_iter().filter(ok).collect();
        let mut out: Vec<Id> = Vec::new();
        let (mut a, mut b) = (channels.into_iter(), dms.into_iter());
        while out.len() < n {
            let (x, y) = (a.next(), b.next());
            if x.is_none() && y.is_none() {
                break;
            }
            for id in x.into_iter().chain(y) {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        out.truncate(n);
        out
    }

    /// The main pane of the Favorites server with nothing open: Discord's
    /// picture, its words and "Add to Favorites".
    pub fn favorites_empty_page(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let mid = ui.max_rect().center();
        // (Discord's is a 197 × 107 picture: here its star on a tile.)
        let tile = Rect::from_center_size(mid - vec2(0.0, 110.0), vec2(76.0, 76.0));
        ui.painter().rect_filled(tile, 18.0, Color32::from_rgb(0x58, 0x65, 0xf2));
        ui.painter().text(tile.center(), Align2::CENTER_CENTER, icon::STAR, icon_font(44.0), Color32::from_rgb(0xff, 0x73, 0xfa));
        let mut y = tile.bottom() + 24.0;
        for line in crate::i18n::tr("Your favourite conversations,\nall in one place.").lines() {
            ui.painter().text(pos2(mid.x, y), Align2::CENTER_TOP, line, bold_font(20.0), t.header_primary);
            y += 26.0;
        }
        y += 6.0;
        let body = crate::i18n::tr("Bring your most-used channels and DMs together for quick access.");
        let mut job = egui::text::LayoutJob::single_section(body.to_owned(), egui::TextFormat { font_id: FontId::proportional(14.0), color: t.text_muted, line_height: Some(18.0), ..Default::default() });
        job.wrap.max_width = 240.0;
        job.halign = egui::Align::Center;
        let g = ui.fonts(|f| f.layout_job(job));
        let h = g.size().y;
        ui.painter().galley(pos2(mid.x, y), g, t.text_muted);
        y += h + 16.0;
        let b = super::button::Button::primary("Add to Favourites").icon(icon::ADD);
        let bw = b.measure(ui);
        let b = super::button::Button::primary("Add to Favourites").icon(icon::ADD);
        if b.show_at(ui, &t, Rect::from_min_size(pos2(mid.x - bw / 2.0, y), vec2(bw, 32.0)), egui::Id::new("fav_empty_add")).clicked() {
            self.open_favorites_picker(None);
        }
    }

    // ---- menus --------------------------------------------------------------

    pub fn open_favorites_menu(&mut self, menu: FavMenu, at: Pos2) {
        self.server_menu = None;
        self.guild_menu = None;
        self.channel_menu = None;
        self.channel_list_menu = None;
        self.dm_menu = None;
        self.folder_menu = None;
        self.favorites_menu = Some((menu, at, self.ctx.cumulative_pass_nr()));
        self.ctx.data_mut(|d| d.remove::<Vec<usize>>(sub_path_id()));
    }

    /// The open Favorites menu (see [`FavMenu`]), and the answers Favorites
    /// waits for.
    pub fn favorites_menu_ui(&mut self, ctx: &egui::Context) {
        self.favorites_answers();
        let Some((menu, at, opened)) = self.favorites_menu else { return };
        // Another menu opened over it.
        if self.channel_menu.is_some() || self.dm_menu.is_some() || self.guild_menu.is_some() || self.server_menu.is_some() || self.folder_menu.is_some() || self.channel_list_menu.is_some() {
            self.favorites_menu = None;
            return;
        }
        let danger = |label: &str, act: FavAct| Row::Item { glyph: None, label: label.into(), sub: None, act, danger: true, enabled: true };
        let rows: Vec<Row<FavAct>> = match menu {
            FavMenu::Header => {
                let mut rows = vec![item(None, "Thread Settings", FavAct::ThreadSettings), Row::Sep, danger("Hide Favourites", FavAct::Hide)];
                if self.developer_mode() {
                    rows.push(Row::Sep);
                    rows.push(danger("Reset Favourites", FavAct::Reset));
                }
                rows
            }
            FavMenu::Plus => vec![item(None, "Add to Favourites", FavAct::Add), item(None, "Create Category", FavAct::CreateCategory)],
            FavMenu::Category(cat) => {
                if !self.store.favorites.channels.iter().any(|f| f.id == cat && f.category) {
                    self.favorites_menu = None;
                    return;
                }
                let unread = self.store.favorites.channels.iter().filter(|f| f.parent_id == Some(cat)).any(|f| self.store.is_unread(f.id) || self.store.mentions(f.id) > 0);
                let cats = self.store.favorites.channels.iter().filter(|f| f.category).count();
                let mut rows = vec![Row::Item { glyph: None, label: "Mark As Read".into(), sub: None, act: FavAct::MarkRead, danger: false, enabled: unread }, Row::Sep, item(None, "Add to Category", FavAct::AddTo), item(None, "Rename Category", FavAct::Rename)];
                if cats > 1 {
                    rows.push(Row::Sub { glyph: None, label: "Move to...".into(), sub: None, rows: vec![item(None, "First in List", FavAct::MoveFirst), item(None, "Last in List", FavAct::MoveLast)] });
                }
                rows.push(Row::Item { glyph: None, label: "Remove Category".into(), sub: Some(crate::i18n::tr("Channels will be uncategorised").into()), act: FavAct::Remove, danger: true, enabled: true });
                rows.push(Row::Sep);
                rows.push(item(Some(icon::ID), "Copy Category ID", FavAct::CopyId));
                rows
            }
        };
        let t = self.theme.clone();
        let mut picked = None;
        let mut rects = Vec::new();
        draw_menu(ctx, &t, egui::Id::new("favorites_menu"), at, &rows, 0, &mut picked, &mut rects);
        let now = ctx.cumulative_pass_nr();
        let outside = now > opened + 1 && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r: &Rect| r.contains(p))));
        if picked.is_some() || outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.favorites_menu = None;
        }
        let Some(act) = picked else { return };
        let cat = if let FavMenu::Category(c) = menu { Some(c) } else { None };
        match act {
            FavAct::ThreadSettings => {
                let was = self.account_proto.favorite_thread_settings();
                self.favorites_dialog = Some(FavDialog::ThreadSettings { auto: was.0, prune: was.1, all: was.2, was });
            }
            FavAct::Hide => {
                let patch = self.account_proto.set_favorites_visible(false);
                self.send_favorites(patch);
                if self.current_guild == Some(FAVORITES) {
                    self.select_guild(None);
                }
            }
            FavAct::Reset => {
                let patch = self.account_proto.reset_favorites();
                self.send_favorites(patch);
                match self.account_proto.set_content_dismissed(SUGGESTIONS_DISMISSED, false) {
                    Ok(patch) if !self.demo => self.api("us:proto", Method::PATCH, "/users/@me/settings-proto/1", Some(json!({ "settings": patch }))),
                    _ => {}
                }
            }
            FavAct::Add => self.open_favorites_picker(None),
            FavAct::AddTo => self.open_favorites_picker(cat),
            FavAct::CreateCategory => self.favorites_dialog = Some(FavDialog::CreateCategory { name: String::new(), focus: true }),
            FavAct::MarkRead => {
                let inside: Vec<Id> = self.store.favorites.channels.iter().filter(|f| cat.is_some() && f.parent_id == cat).map(|f| f.id).collect();
                for c in inside {
                    self.mark_channel_read(c);
                }
            }
            FavAct::Rename => {
                if let Some(cat) = cat {
                    let name = self.category_name(cat);
                    self.favorites_dialog = Some(FavDialog::Nickname { id: cat, text: name.clone(), hint: name, category: true, focus: true });
                }
            }
            FavAct::MoveFirst | FavAct::MoveLast => {
                if let Some(cat) = cat {
                    let mut cats: Vec<(u32, Id)> = self.store.favorites.channels.iter().filter(|f| f.category && f.id != cat).map(|f| (f.position, f.id)).collect();
                    cats.sort();
                    let mut order: Vec<Id> = cats.into_iter().map(|(_, id)| id).collect();
                    if act == FavAct::MoveFirst {
                        order.insert(0, cat);
                    } else {
                        order.push(cat);
                    }
                    self.renumber_favorites(&order);
                }
            }
            FavAct::Remove => {
                if let Some(cat) = cat {
                    self.favorites_dialog = Some(FavDialog::RemoveCategory { id: cat, name: self.category_name(cat) });
                }
            }
            FavAct::CopyId => {
                if let Some(cat) = cat {
                    ctx.copy_text(cat.to_string());
                    self.toast(crate::i18n::tr("Category ID copied."), false);
                }
            }
        }
    }

    /// Give `order` positions 0, 1, 2… (sending only the ones that change).
    fn renumber_favorites(&mut self, order: &[Id]) {
        let favs = &self.store.favorites.channels;
        let moves: Vec<(Id, Option<u32>, Option<Option<Id>>)> =
            order.iter().enumerate().filter(|(i, id)| favs.iter().find(|f| f.id == **id).is_some_and(|f| f.position != *i as u32)).map(|(i, id)| (*id, Some(i as u32), None)).collect();
        let patch = self.account_proto.move_favorites(&moves);
        self.send_favorites(patch);
    }

    /// "Move to… ▸" for a favourite in the Favorites server: Category ▸
    /// (Uncategorized | each Favorites category, where it is greyed out),
    /// then First / Last in Category (or List) when others of its kind are
    /// beside it. `None` when there's nowhere to move it.
    pub(super) fn favorite_move_row<A: Copy>(&self, id: Id, to_category: impl Fn(Option<Id>) -> A, place: impl Fn(bool) -> A) -> Option<Row<A>> {
        let favs = &self.store.favorites.channels;
        let me = favs.iter().find(|f| f.id == id && !f.category)?;
        let mut cats: Vec<&Favorite> = favs.iter().filter(|f| f.category).collect();
        cats.sort_by_key(|f| (f.position, f.id));
        let here = me.parent_id.filter(|p| cats.iter().any(|c| c.id == *p));
        let mut rows = Vec::new();
        if !cats.is_empty() {
            let mut sub = vec![Row::Item { glyph: None, label: crate::i18n::tr("Uncategorised").into(), sub: None, act: to_category(None), danger: false, enabled: here.is_some() }];
            for c in &cats {
                sub.push(Row::Item { glyph: None, label: c.nickname.clone().unwrap_or_default(), sub: None, act: to_category(Some(c.id)), danger: false, enabled: here != Some(c.id) });
            }
            rows.push(Row::Sub { glyph: None, label: "Category".into(), sub: None, rows: sub });
        }
        let voice = is_voice(&self.store, id);
        let siblings = favs.iter().filter(|f| !f.category && f.parent_id.filter(|p| cats.iter().any(|c| c.id == *p)) == here && is_voice(&self.store, f.id) == voice).count();
        if siblings > 1 {
            let (first, last) = if here.is_some() { ("First in Category", "Last in Category") } else { ("First in List", "Last in List") };
            rows.push(item(None, first, place(true)));
            rows.push(item(None, last, place(false)));
        }
        (!rows.is_empty()).then(|| Row::Sub { glyph: None, label: "Move to...".into(), sub: None, rows })
    }

    /// Move a favourite into a Favorites category (None: out of them), last
    /// there.
    pub fn move_favorite_to(&mut self, id: Id, category: Option<Id>) {
        let voice = is_voice(&self.store, id);
        let last = self.store.favorites.channels.iter().filter(|f| !f.category && f.id != id && f.parent_id == category && is_voice(&self.store, f.id) == voice).map(|f| f.position + 1).max().unwrap_or(0);
        let patch = self.account_proto.move_favorites(&[(id, Some(last), Some(category))]);
        self.send_favorites(patch);
    }

    /// Move a favourite first or last among its kind in its group.
    pub fn move_favorite_place(&mut self, id: Id, first: bool) {
        let Some(parent) = self.store.favorites.channels.iter().find(|f| f.id == id).map(|f| f.parent_id) else { return };
        let voice = is_voice(&self.store, id);
        let mut group: Vec<(u32, Id)> = self.store.favorites.channels.iter().filter(|f| !f.category && f.id != id && f.parent_id == parent && is_voice(&self.store, f.id) == voice).map(|f| (f.position, f.id)).collect();
        group.sort();
        let mut order: Vec<Id> = group.into_iter().map(|(_, id)| id).collect();
        if first {
            order.insert(0, id);
        } else {
            order.push(id);
        }
        self.renumber_favorites(&order);
    }

    /// Change Nickname for a favourite (a channel or group DM).
    pub fn open_favorite_nickname(&mut self, id: Id) {
        let Some(c) = self.store.channels.get(&id) else { return };
        let original = self.store.label(c);
        let nick = self.store.favorites.channels.iter().find(|f| f.id == id).and_then(|f| f.nickname.clone()).unwrap_or_default();
        self.favorites_dialog = Some(FavDialog::Nickname { id, text: nick, hint: original, category: false, focus: true });
    }

    /// The Favorites server's "Go to Server" (and the header's Jump): the
    /// channel in its own server.
    pub fn go_to_server(&mut self, id: Id) {
        let Some(guild) = self.store.channels.get(&id).and_then(|c| c.guild_id) else { return };
        self.current_guild = Some(guild);
        self.select_channel(Some(id));
    }

    fn open_favorites_picker(&mut self, parent: Option<Id>) {
        // Full already: Discord says so instead of opening it.
        let count = self.store.favorites.channels.iter().filter(|f| !f.category).count();
        let limit = self.favorite_limit();
        let total = self.store.favorites.channels.len();
        if count >= limit || total >= MAX_FAVORITES {
            self.favorites_limit = Some(if total >= MAX_FAVORITES { MAX_FAVORITES } else { limit });
            return;
        }
        self.favorites_dialog = Some(FavDialog::Picker { query: String::new(), picked: Vec::new(), parent, focus: true });
    }

    // ---- dialogs ------------------------------------------------------------

    /// The open Favorites dialog, and Discord's limit and error dialogs.
    pub fn favorites_dialogs_ui(&mut self, ctx: &egui::Context) {
        self.favorites_limit_ui(ctx);
        let Some(mut d) = self.favorites_dialog.take() else { return };
        let t = self.theme.clone();
        let keep = match &mut d {
            FavDialog::Picker { query, picked, parent, focus } => self.favorites_picker_ui(ctx, &t, query, picked, *parent, focus),
            FavDialog::Nickname { id, text, hint, category, focus } => {
                let (title, label) = if *category { ("Rename Category", "Category Name") } else { ("Change Nickname", "Nickname") };
                let (mut done, mut cancel) = (false, false);
                let close = dialog(ctx, &t, title, None, 440.0, |ui| {
                    done |= name_field(ui, &t, label, text, hint, focus);
                    ui.add_space(8.0);
                    ui.label(RichText::new(crate::i18n::tr("This name will only appear in your favourites.")).size(12.0).color(t.text_muted));
                    ui.add_space(24.0);
                    footer(ui, |ui| {
                        done |= primary(ui, &t, "Save").clicked();
                        ui.add_space(8.0);
                        cancel = secondary(ui, &t, "Cancel").clicked();
                    });
                });
                // (Discord keeps the name as typed; empty brings back the own one.
                // A category can't be left without a name.)
                if done && !(*category && text.trim().is_empty()) {
                    let patch = self.account_proto.set_favorite_nickname(*id, text);
                    self.send_favorites(patch);
                    false
                } else {
                    !close && !cancel
                }
            }
            FavDialog::CreateCategory { name, focus } => {
                let (mut done, mut cancel) = (false, false);
                let close = dialog(ctx, &t, "Create Category", None, 440.0, |ui| {
                    done |= name_field(ui, &t, "Category Name", name, crate::i18n::tr("New Category"), focus);
                    ui.add_space(24.0);
                    footer(ui, |ui| {
                        done |= super::button::Button::primary("Create Category").enabled(!name.trim().is_empty()).show(ui, &t).clicked();
                        ui.add_space(8.0);
                        cancel = secondary(ui, &t, "Cancel").clicked();
                    });
                });
                if done && !name.trim().is_empty() {
                    let patch = self.account_proto.create_favorite_category(snowflake_now(), name.trim());
                    self.send_favorites(patch);
                    false
                } else {
                    !close && !cancel
                }
            }
            FavDialog::RemoveCategory { id, name } => {
                let title = crate::i18n::tr("Remove from Favourites");
                let body = crate::i18n::trf("Are you sure you want to delete {channelName} from Favourites? Conversations under this category will be uncategorised.", &[("channelName", name)]);
                let answer = super::button::Alert::new("fav_remove_category", title, super::button::Button::critical("Remove Category")).subtitle(&body).order(egui::Order::Tooltip).show(ctx, &t, |_| {});
                if answer.confirm {
                    self.remove_from_favorites(*id);
                }
                !answer.confirm && !answer.cancel
            }
            FavDialog::ThreadSettings { auto, prune, all, was } => {
                let (mut save, mut cancel) = (false, false);
                let close = dialog(ctx, &t, "Thread Settings", None, 480.0, |ui| {
                    ui.label(bold(crate::i18n::tr("Auto-add joined threads")).size(14.0).color(t.header_primary));
                    ui.add_space(8.0);
                    for (value, label, sub) in [(Some(true), "To a per-server category", "Each server gets a category with its name"), (Some(false), "To their own category", "All go to Auto-Added Threads"), (None, "Never", "")] {
                        if radio_row(ui, &t, label, *auto == value) {
                            *auto = value;
                        }
                        if !sub.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(34.0);
                                ui.label(RichText::new(crate::i18n::tr(sub)).size(12.0).color(t.text_muted));
                            });
                        }
                    }
                    ui.add_space(16.0);
                    ui.label(bold(crate::i18n::tr("Remove read threads")).size(14.0).color(t.header_primary));
                    ui.label(RichText::new(crate::i18n::tr("Threads with unread messages are never removed.")).size(12.0).color(t.text_muted));
                    ui.add_space(8.0);
                    for (value, label) in [(Some(0), "When archived"), (Some(7), "When archived or inactive for 7 days"), (Some(14), "When archived or inactive for 14 days"), (None, "Never")] {
                        if radio_row(ui, &t, label, *prune == value) {
                            *prune = value;
                        }
                    }
                    if prune.is_some() {
                        ui.add_space(16.0);
                        ui.label(bold(crate::i18n::tr("Remove from")).size(14.0).color(t.header_primary));
                        ui.add_space(8.0);
                        for (value, label) in [(false, "Categories used for auto-add"), (true, "All favourited threads")] {
                            if radio_row(ui, &t, label, *all == value) {
                                *all = value;
                            }
                        }
                    }
                    ui.add_space(24.0);
                    footer(ui, |ui| {
                        save = super::button::Button::primary("Save").enabled((*auto, *prune, *all) != *was).show(ui, &t).clicked();
                        ui.add_space(8.0);
                        cancel = secondary(ui, &t, "Cancel").clicked();
                    });
                });
                if save {
                    let patch = self.account_proto.set_favorite_thread_settings(*auto, *prune, *all);
                    self.send_favorites(patch);
                    // "Their own category" is made at once, like Discord's.
                    if *auto == Some(false) && !self.store.favorites.channels.iter().any(|f| f.category && f.nickname.as_deref().is_some_and(|n| n.trim().eq_ignore_ascii_case(AUTO_ADDED))) {
                        let patch = self.account_proto.create_favorite_category(snowflake_now(), AUTO_ADDED);
                        self.send_favorites(patch);
                    }
                    false
                } else {
                    !close && !cancel
                }
            }
        };
        if keep && self.favorites_dialog.is_none() {
            self.favorites_dialog = Some(d);
        }
    }

    /// Discord's Add to Favorites picker: search, tick up to 20, add.
    /// True while it stays open.
    fn favorites_picker_ui(&mut self, ctx: &egui::Context, t: &Theme, query: &mut String, picked: &mut Vec<Pick>, parent: Option<Id>, focus: &mut bool) -> bool {
        let items = self.picker_items(ctx, query);
        let mut add = false;
        let close = dialog(ctx, t, "Add to Favourites", None, 440.0, |ui| {
            Frame::none().fill(t.input_bg).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::symmetric(12.0, 8.0)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::SEARCH).font(icon_font(14.0)).color(t.text_muted));
                    let r = ui.add(egui::TextEdit::singleline(query).id(egui::Id::new("fav_picker_search")).frame(false).hint_text(RichText::new(crate::i18n::tr("Search")).color(t.text_muted)).font(FontId::proportional(16.0)).text_color(t.text_normal).desired_width(f32::INFINITY));
                    if std::mem::take(focus) {
                        r.request_focus();
                    }
                });
            });
            ui.add_space(8.0);
            ScrollArea::vertical().max_height(400.0).min_scrolled_height(400.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if items.is_empty() {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Label::new(RichText::new(crate::i18n::tr("We searched far and wide. Unfortunately, no results were found. Join a server or start a DM to add your first Favourite.")).size(14.0).color(t.text_muted)).wrap());
                    });
                }
                for (pick, label, sub, avatar) in &items {
                    let on = picked.contains(pick);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() {
                        ui.painter().rect_filled(r, 6.0, t.bg_hover);
                    }
                    let av = Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(28.0, 28.0));
                    match avatar {
                        Some(url) => super::paint_avatar(ui, av, Some(url.clone()), label),
                        None => super::paint_hashtag(ui.painter(), Rect::from_center_size(av.center(), vec2(20.0, 20.0)), t.text_muted),
                    }
                    let painter = ui.painter_at(r.with_max_x(r.right() - 40.0));
                    painter.text(pos2(r.left() + 46.0, r.center().y - if sub.is_empty() { 0.0 } else { 8.0 }), Align2::LEFT_CENTER, label, crate::style::medium(15.0), t.header_primary);
                    if !sub.is_empty() {
                        painter.text(pos2(r.left() + 46.0, r.center().y + 9.0), Align2::LEFT_CENTER, sub, FontId::proportional(12.0), t.text_muted);
                    }
                    paint_check(ui, t, Rect::from_center_size(pos2(r.right() - 20.0, r.center().y), vec2(20.0, 20.0)), on);
                    if resp.clicked() {
                        if on {
                            picked.retain(|p| p != pick);
                        } else if picked.len() < PICK_MAX {
                            picked.push(*pick);
                        }
                    }
                }
            });
            ui.add_space(16.0);
            let label = if picked.is_empty() { crate::i18n::tr("Add to Favourites").to_string() } else { crate::i18n::trf("Add to Favourites ({count})", &[("count", &picked.len())]) };
            add = super::button::Button::primary(&label).enabled(!picked.is_empty()).width(ui.available_width()).show(ui, t).clicked();
        });
        if !add {
            return !close;
        }
        let target = parent.map_or(FavoriteTarget::Top, FavoriteTarget::Category);
        let channels: Vec<Id> = picked.iter().filter_map(|p| if let Pick::Channel(c) = p { Some(*c) } else { None }).collect();
        // Friends without a DM: one is opened for each, then added (see
        // `favorites_answers`).
        for p in picked.iter() {
            if let Pick::User(u) = p {
                self.pending_favorite_dms.push((*u, parent));
                self.api(&format!("favorites:dm:{u}"), Method::POST, "/users/@me/channels", Some(json!({ "recipients": [u.to_string()] })));
            }
        }
        self.add_to_favorites(&channels, target);
        false
    }

    /// What the picker lists for `query`: with nothing typed, where you've
    /// been lately and your DMs (15 at most); else every DM, friend and
    /// text or voice channel you can see whose name matches (Discord's
    /// "@", "#" and "!" ask for only people, text or voice). Favourites
    /// already there aren't listed.
    fn picker_items(&self, ctx: &egui::Context, query: &str) -> Vec<(Pick, String, String, Option<String>)> {
        let sigil = query.trim().chars().next().filter(|c| matches!(c, '@' | '#' | '!'));
        let q = query.trim().trim_start_matches(['@', '#', '!']).to_lowercase();
        let avatar_of = |c: &Channel| match c.kind {
            channel_kind::GROUP_DM => Some(super::group_dm_icon(ctx, c, 64)),
            _ => c.recipients.first().map(|u| u.avatar_or_default(64)),
        };
        let mut out = Vec::new();
        if q.is_empty() && sigil.is_none() {
            for id in self.favorite_suggestions(15) {
                let Some(c) = self.store.channels.get(&id) else { continue };
                let (sub, av) = match c.guild_id.and_then(|g| self.store.guilds.get(&g)) {
                    Some(g) => (g.guild.name.clone(), None),
                    None => (String::new(), avatar_of(c)),
                };
                out.push((Pick::Channel(id), self.store.label(c), sub, av));
            }
            return out;
        }
        let matches = |s: &str| s.to_lowercase().contains(&q);
        if sigil.is_none() || sigil == Some('@') {
            let mut with_dm = std::collections::HashSet::new();
            for id in self.store.dm_list() {
                let Some(c) = self.store.channels.get(&id) else { continue };
                if c.kind == channel_kind::DM {
                    with_dm.extend(c.recipients.first().map(|u| u.id));
                }
                let label = self.store.label(c);
                if !self.store.is_favorite(id) && (matches(&label) || c.recipients.iter().any(|u| matches(&u.username))) && (sigil.is_none() || c.kind == channel_kind::DM) {
                    out.push((Pick::Channel(id), label, String::new(), avatar_of(c)));
                }
            }
            for r in self.store.relationships.values().filter(|r| r.kind == 1 && !with_dm.contains(&r.id)) {
                if let Some(u) = self.store.users.get(&r.id).filter(|u| matches(u.display_name()) || matches(&u.username)) {
                    out.push((Pick::User(u.id), u.display_name().to_string(), u.username.clone(), Some(u.avatar_or_default(64))));
                }
            }
        }
        if sigil != Some('@') {
            for gid in self.store.guild_order.iter().filter(|g| !self.store.lurking.contains(g)) {
                let Some(g) = self.store.guilds.get(gid) else { continue };
                for row in self.store.channel_rows(*gid) {
                    let crate::store::ChannelRow::Channel { id, name, kind, .. } = row else { continue };
                    let wanted = match sigil {
                        Some('#') => channel_kind::is_text(kind),
                        Some('!') => channel_kind::is_voice(kind),
                        _ => channel_kind::is_text(kind) || channel_kind::is_voice(kind),
                    };
                    if wanted && !self.store.is_favorite(id) && matches(&name) && self.store.channels.get(&id).is_some_and(|c| self.store.can_view(c) && !channel_kind::is_thread(c.kind)) {
                        out.push((Pick::Channel(id), name, g.guild.name.clone(), None));
                    }
                }
            }
        }
        out.truncate(60);
        out
    }

    /// Answers Favorites waits for: a save Discord refused (its own copy is
    /// read back, as Discord's client does), and DMs opened for the picker
    /// (added once they exist).
    fn favorites_answers(&mut self) {
        if let Some(Err(e)) = self.api_take("favorites:save") {
            log::warn!("favorites: Discord refused the change: {e}");
            self.favorites_failed = true;
            self.api("favorites:reload", Method::GET, "/users/@me/settings-proto/1", None);
        }
        if let Some(Ok(v)) = self.api_take("favorites:reload") {
            let all = v["settings"].as_str().and_then(|b| discord::settings_proto::RawSettings::from_base64(b).ok()).and_then(|raw| discord::settings_proto::decode_wire(&raw.to_wire()).ok());
            if let Some(all) = all {
                self.apply_account_settings(all, false);
            }
        }
        if self.pending_favorite_dms.is_empty() {
            return;
        }
        for (user, parent) in std::mem::take(&mut self.pending_favorite_dms) {
            match self.api_take(&format!("favorites:dm:{user}")) {
                Some(Ok(v)) => {
                    self.store.upsert_channel(&v);
                    if let Some(id) = Id::from_value(&v["id"]) {
                        self.add_to_favorites(&[id], parent.map_or(FavoriteTarget::Top, FavoriteTarget::Category));
                    }
                }
                Some(Err(e)) => {
                    log::warn!("favorites: couldn't open a DM to add: {e}");
                    self.toast(crate::i18n::tr("Oops, something went wrong..."), true);
                }
                None => self.pending_favorite_dms.push((user, parent)),
            }
        }
    }

    /// Favorites is full, or a save failed: Discord's dialogs. Without
    /// Nitro, how far Nitro goes (Discord's upsell, without its purchase
    /// button), with "Manage Favorites" to open them.
    fn favorites_limit_ui(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        if self.favorites_failed {
            let title = crate::i18n::tr("Oh no! Something went wrong.");
            let body = crate::i18n::tr("Seems like something's gone wrong. Sorry about that.");
            let answer = super::button::Alert::new("favorites_failed", title, super::button::Button::primary("Okay")).subtitle(body).order(egui::Order::Tooltip).show(ctx, &t, |_| {});
            if answer.confirm || answer.cancel {
                self.favorites_failed = false;
            }
            return;
        }
        let Some(limit) = self.favorites_limit else { return };
        let answer = if limit >= MAX_FAVORITES {
            let body = crate::i18n::trf("You cannot have more than {count} favourites.", &[("count", &MAX_FAVORITES)]);
            super::button::Alert::new("favorites_limit", crate::i18n::tr("Oh no!"), super::button::Button::primary("Okay")).subtitle(&body).order(egui::Order::Tooltip).show(ctx, &t, |_| {})
        } else {
            let body = crate::i18n::trf("Free Favourites are limited to {count}. Get Nitro to add up to {maxCount} channels and DMs.", &[("count", &limit), ("maxCount", &MAX_FAVORITES)]);
            let answer = super::button::Alert::new("favorites_limit", crate::i18n::tr("Need more Favourites?"), super::button::Button::primary("Manage Favourites")).subtitle(&body).cancel("Close").order(egui::Order::Tooltip).show(ctx, &t, |_| {});
            if answer.confirm {
                self.select_guild(Some(FAVORITES));
            }
            answer
        };
        if answer.confirm || answer.cancel {
            self.favorites_limit = None;
        }
    }

    // ---- threads --------------------------------------------------------------

    /// You joined a thread (`joined`: when, as Discord sends it). Just now
    /// (within a minute, as Discord counts it) and with Thread Settings'
    /// auto-add on, it goes to Favorites quietly, in its server's category
    /// or in "Auto-Added Threads".
    pub fn favorite_joined_thread(&mut self, thread: Id, joined: Option<&str>) {
        let (auto, _, _) = self.account_proto.favorite_thread_settings();
        let Some(per_guild) = auto else { return };
        let at = joined.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp_millis().max(0) as u64);
        if at.is_none_or(|t| crate::app::now_ms().saturating_sub(t) > JUST_JOINED_MS) || self.store.is_favorite(thread) {
            return;
        }
        let Some(c) = self.store.channels.get(&thread).filter(|c| channel_kind::is_thread(c.kind)) else { return };
        let kind = c.kind;
        let server = c.guild_id.and_then(|g| self.store.guilds.get(&g)).map(|g| g.guild.name.clone()).filter(|_| per_guild);
        let name = server.unwrap_or_else(|| AUTO_ADDED.to_string());
        let added = self.account_proto.add_favorites(&[(thread, kind)], FavoriteTarget::Named(&name, snowflake_now()), self.favorite_limit(), true, &checker(&self.store, self.demo));
        if let Ok(a) = added {
            self.send_favorites(Ok(a.patch));
        }
    }

    /// You left a thread: it leaves Favorites too.
    pub fn favorite_left_thread(&mut self, thread: Id) {
        if self.store.is_favorite(thread) {
            let patch = self.account_proto.remove_favorite(thread, &checker(&self.store, self.demo));
            self.send_favorites(patch);
        }
    }

    /// Thread Settings' "Remove read threads": favourited threads that are
    /// read and archived (or quiet for the set number of days) go, from the
    /// auto-add categories or from everywhere. Run when Favorites opens; the
    /// open one stays.
    pub fn prune_favorite_threads(&mut self) {
        let (auto, prune, all) = self.account_proto.favorite_thread_settings();
        let Some(days) = prune else { return };
        let mut scope: Vec<String> = vec![AUTO_ADDED.to_lowercase()];
        if auto == Some(true) {
            scope.extend(self.store.guilds.values().map(|g| g.guild.name.trim().to_lowercase()));
        }
        let cats: Vec<Id> = self.store.favorites.channels.iter().filter(|f| f.category && f.nickname.as_deref().is_some_and(|n| scope.contains(&n.trim().to_lowercase()))).map(|f| f.id).collect();
        let now = crate::app::now_ms();
        let stale = |c: &Channel| c.archived() || days > 0 && now.saturating_sub(c.last_message_id.unwrap_or(c.id).timestamp_ms()) > u64::from(days) * 86_400_000;
        let gone: Vec<Id> = self
            .store
            .favorites
            .channels
            .iter()
            .filter(|f| !f.category && (all || f.parent_id.is_some_and(|p| cats.contains(&p))) && Some(f.id) != self.current_channel)
            .filter_map(|f| self.store.channels.get(&f.id))
            .filter(|c| channel_kind::is_thread(c.kind) && self.store.can_view(c) && !self.store.is_unread(c.id) && self.store.mentions(c.id) == 0 && stale(c))
            .map(|c| c.id)
            .collect();
        if !gone.is_empty() {
            let patch = self.account_proto.remove_favorites(&gone, &checker(&self.store, self.demo));
            self.send_favorites(patch);
        }
    }
}

/// The favourite being dragged in the Favorites list.
fn drag_id() -> egui::Id {
    egui::Id::new("favorites_drag")
}

/// A dialog's labelled name box (100 characters, like Discord's). True on
/// Enter.
fn name_field(ui: &mut Ui, t: &Theme, label: &str, text: &mut String, hint: &str, focus: &mut bool) -> bool {
    ui.label(RichText::new(crate::i18n::tr(label)).font(crate::style::medium(14.0)).color(t.header_primary));
    ui.add_space(8.0);
    let mut enter = false;
    Frame::none().fill(t.input_bg).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
        let r = ui.add(egui::TextEdit::singleline(text).id(egui::Id::new(("fav_name", label))).frame(false).char_limit(100).hint_text(RichText::new(hint).color(t.text_muted)).font(FontId::proportional(16.0)).text_color(t.text_normal).desired_width(f32::INFINITY));
        if std::mem::take(focus) {
            r.request_focus();
        }
        enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    });
    enter
}
