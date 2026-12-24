//! Right-hand panels: member list (live), search results; pinned popout.

use super::{format_timestamp, paint_avatar, paint_status_dot};
use crate::app::RustCord;
use crate::features::{OlderThreads, OLDER_THREADS_TAG};
use crate::store::{ListItem, Store};
use crate::style::{bold, bold_font, icon, icon_font, rgb, POPOUT_SHADOW};
use discord::http::SearchSort;
use discord::model::{Channel, Id, Message, User};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Frame, Margin, Order, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
};

/// The boost gem's pink (Discord's GUILD_BOOSTING_PINK).
const BOOST_PINK: Color32 = Color32::from_rgb(0xff, 0x73, 0xfa);

impl RustCord {
    pub fn member_list_ui(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let Some(ch) = self.current_channel.map(|c| self.store.member_list_channel(c)) else { return };
        let Some((gid, list_id)) = self.store.list_id_for(ch) else { return };
        // Borrowed, not cloned: this runs every frame.
        let roles: &[discord::model::Role] = self.store.guilds.get(&gid).map(|g| g.guild.roles.as_slice()).unwrap_or(&[]);
        let role_name = |id: &str| -> String {
            match id {
                "online" => crate::i18n::tr("Online").into(),
                "offline" => crate::i18n::tr("Offline").into(),
                other => roles.iter().find(|r| r.id.to_string() == other).map(|r| r.name.clone()).unwrap_or_else(|| other.into()),
            }
        };
        let name_color = |member_roles: &[Id]| -> Color32 {
            roles
                .iter()
                .filter(|r| r.color != 0 && member_roles.contains(&r.id))
                .max_by_key(|r| r.position)
                .map(|r| rgb(r.color))
                // (Accessibility → Role Colours: only "in names" colours the list.)
                .filter(|_| super::ROLE_COLORS.load(std::sync::atomic::Ordering::Relaxed) == 0)
                .unwrap_or(t.interactive_normal)
        };

        let list = self.store.member_lists.get(&(gid, list_id));
        let show_member_count = self.rencord.enabled("MemberCount").is_some_and(|e| e.settings.bool("memberList"));
        let platform_cfg = self
            .rencord
            .enabled("PlatformIndicators")
            .filter(|e| e.settings.bool("list"))
            .map(|e| e.settings.bool("colorMobileIndicator"));
        let crowned = self.store.crowned_owner(gid);
        let mut open: Option<(User, egui::Pos2)> = None;
        // Right-click: the member menu (moderation.rs).
        let mut menu: Option<(User, egui::Pos2)> = None;
        let mut need_more = false;
        let mut loaded_items = 0;
        ScrollArea::vertical().id_salt(("members", ch.0)).auto_shrink([false, false]).show(ui, |ui| {
            // Discord: rows exactly 44 px apart, each group heading 20 px below.
            ui.spacing_mut().item_spacing.y = 0.0;
            let Some(list) = list else {
                // Discord's stand-in rows until the list arrives.
                super::chat_placeholder::user_rows(ui, gid.0, t.text_normal, 32.0, true);
                return;
            };
            if show_member_count {
                let online = list.online_count as u64;
                let total = Some(list.member_count as u64)
                    .filter(|n| *n > 0)
                    .or_else(|| self.store.guilds.get(&gid).and_then(|g| g.guild.member_count))
                    .unwrap_or(0);
                if total > 0 {
                    ui.add_space(10.0);
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                    let p = ui.painter_at(r.with_max_x(r.right() - 8.0));
                    let mut cx = r.left() + 16.0;
                    let cy = r.center().y;
                    if online > 0 {
                        p.circle_filled(pos2(cx + 3.5, cy), 3.5, super::status_color("online"));
                        cx += 10.0;
                        let g = p.layout_no_wrap(crate::i18n::trf("{n} Online", &[("n", &super::popups::group_digits(online))]), crate::style::medium(12.0), t.text_muted);
                        let w = g.size().x;
                        p.galley(pos2(cx, cy - g.size().y / 2.0), g, t.text_muted);
                        cx += w + 10.0;
                    }
                    p.circle_filled(pos2(cx + 3.5, cy), 3.5, t.text_muted);
                    cx += 10.0;
                    let g = p.layout_no_wrap(crate::i18n::trf("{n} Members", &[("n", &super::popups::group_digits(total))]), crate::style::medium(12.0), t.text_muted);
                    p.galley(pos2(cx, cy - g.size().y / 2.0), g, t.text_muted);
                }
            }
            let mut offline = false;
            for item in list.items.iter() {
                match item {
                    Some(ListItem::Group { id, count }) => {
                        offline = id == "offline";
                        // The real size comes from the update's `groups` list.
                        let count = list.group_counts.get(id).copied().unwrap_or(*count);
                        // "Bot Developer — 1": 14 px medium, 16 px in.
                        ui.add_space(20.0);
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                        let p = ui.painter_at(r.with_max_x(r.right() - 8.0));
                        p.text(pos2(r.left() + 16.0, r.center().y), Align2::LEFT_CENTER, format!("{} — {}", role_name(id), count), crate::style::medium(14.0), t.channel_default);
                        ui.add_space(4.0);
                    }
                    Some(ListItem::Member { user, nick, roles: member_roles, presence, boosting_since, .. }) => {
                        let styled = self.user_in(user, Some(gid));
                        let user: &discord::model::User = &styled;
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), super::dense(44.0)), Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let inner = rect.shrink2(vec2(8.0, 1.0));
                        // Nameplate under the row; filled in once the name's width is known.
                        let plate_slot = ui.painter().add(egui::Shape::Noop);
                        if resp.hovered() {
                            ui.painter().rect_filled(inner, 6.0, t.bg_hover);
                            self.profiles_wanted.borrow_mut().push((user.id, Some(gid)));
                        }
                        // Discord: an offline member's whole row (avatar, name, tags)
                        // is drawn at 30 % opacity, back to full while hovered.
                        let dim = offline && !resp.hovered();
                        let opacity = ui.opacity();
                        if dim {
                            ui.multiply_opacity(0.3);
                        }
                        let av = Rect::from_center_size(pos2(inner.left() + 24.0, inner.center().y), vec2(32.0, 32.0));
                        let name = nick.clone().unwrap_or_else(|| user.display_name().to_string());
                        paint_avatar(ui, av, Some(super::avatar_uri(user, 64, resp.hovered())), &name);
                        if let Some(deco) = super::decoration_uri(user, resp.hovered()) {
                            egui::Image::new(deco).paint_at(ui, av.expand(av.width() * 0.1));
                        }
                        if !dim {
                            paint_status_dot(ui, av.right_bottom() - vec2(3.0, 3.0), 5.0, if presence.on_mobile() { "mobile" } else { &presence.status }, if resp.hovered() { super::over(t.bg_primary, t.bg_hover) } else { t.bg_primary });
                        }
                        let sub = super::SubLine::of(presence);
                        let painter = ui.painter_at(inner.with_max_x(inner.right() - 4.0));
                        let font = super::name_font(user, crate::style::medium(16.0));
                        let has_role_color = self.store.role_color(Some(gid), member_roles).is_some();
                        let style_color = super::name_style_colors(user).and_then(|c| c.first().copied()).map(|c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8));
                        let color = if has_role_color { name_color(member_roles) } else { style_color.unwrap_or_else(|| name_color(member_roles)) };
                        let y = if sub.is_some() { inner.center().y - 8.0 } else { inner.center().y };
                        let galley = painter.layout_no_wrap(name, font, color);
                        let name_w = galley.size().x;
                        painter.galley(pos2(av.right() + 12.0, y - galley.size().y / 2.0), galley, color);
                        if !dim {
                            let shapes = super::nameplate_shapes(ui, inner, 6.0, user, super::Plate::MemberList, resp.hovered(), false, Some(av.right() + 12.0 + name_w));
                            ui.painter().set(plate_slot, egui::Shape::Vec(shapes));
                        }
                        // After the name, as Discord orders them: the server tag,
                        // then the APP tag, the owner's crown and the boost gem.
                        let mut x = av.right() + 12.0 + name_w;
                        if let Some((tag, badge)) = user.server_tag() {
                            x += 4.0 + super::paint_tag_chip(ui, &painter, x + 4.0, y, &tag, badge.as_deref(), &t);
                        }
                        if let Some(right) = super::paint_bot_badge(&painter, x + 4.0, y, user, &t) {
                            x = right;
                        }
                        if crowned == Some(user.id) {
                            let crown = Rect::from_min_size(pos2(x + 4.0, y - 7.0), vec2(14.0, 14.0));
                            painter.text(crown.center(), Align2::CENTER_CENTER, icon::CROWN, icon_font(14.0), super::group_dm::CROWN);
                            if ui.rect_contains_pointer(crown) {
                                resp.clone().on_hover_text(crate::i18n::tr("Server Owner"));
                            }
                            x = crown.right();
                        }
                        if let Some(since) = boosting_since {
                            let gem = Rect::from_min_size(pos2(x + 3.0, y - 6.0), vec2(14.0, 14.0));
                            painter.text(gem.center(), Align2::CENTER_CENTER, icon::BOOST, icon_font(14.0), BOOST_PINK);
                            if ui.rect_contains_pointer(gem) {
                                let date = chrono::DateTime::parse_from_rfc3339(since).map(|d| super::popups::long_date(d.timestamp_millis() as u64)).unwrap_or_default();
                                resp.clone().on_hover_text(crate::i18n::trf("Server boosting since {date}", &[("date", &date)]));
                            }
                            x = gem.right();
                        }
                        if let Some(color_by_status) = platform_cfg {
                            super::paint_platform_indicators(ui, &painter, x + 5.0, y, &presence.client_status, color_by_status, t.text_muted, &resp);
                        }
                        if let Some(sub) = &sub {
                            sub.paint(ui, &painter, pos2(av.right() + 12.0, inner.center().y + 9.0), t.text_muted);
                        }
                        ui.set_opacity(opacity);
                        if resp.clicked() {
                            open = Some((user.clone(), rect.left_top()));
                        }
                        if resp.secondary_clicked() {
                            menu = Some((user.clone(), resp.interact_pointer_pos().unwrap_or(rect.center())));
                        }
                    }
                    None => {
                        // Not loaded yet (outside the subscribed range).
                        ui.allocate_exact_size(vec2(ui.available_width(), super::dense(44.0)), Sense::hover());
                    }
                }
            }
            // Near the end of what RustCord has: ask Discord for the next 100.
            let loaded = list.items.len();
            loaded_items = loaded;
            let total = (list.member_count as usize).max(loaded);
            if loaded > 0 && loaded < total && ui.is_rect_visible(Rect::from_min_size(ui.cursor().min, vec2(1.0, 1.0))) {
                need_more = true;
            }
            ui.add_space(super::USER_PANEL_SPACE / 2.0);
        });
        // Only once the windows RustCord asked for are full: in a private channel
        // Discord's member_count is the whole server's, so "fewer than the
        // total" stayed true and this asked for a window more every frame —
        // and Discord ends the session (4002) when a subscription has more
        // ranges than it accepts, then again after every reconnect.
        if need_more {
            let w = self.member_windows.entry(ch).or_insert(1);
            if *w < crate::backend::MAX_MEMBER_WINDOWS && loaded_items >= *w * 100 {
                *w += 1;
                self.subscribe_members(ch);
            }
        }
        if let Some((user, at)) = open {
            self.open_profile(user, Some(gid), at - vec2(352.0, 0.0));
        }
        if let Some((user, at)) = menu {
            self.open_member_menu(gid, user, at);
        }
    }

    /// Opens the header's Threads popout. Like Discord web's thread browser,
    /// it asks once per channel (and session) for the channel's older
    /// threads if you may read its history: the newest 25 by latest activity.
    pub fn open_threads_popout(&mut self, ch: Id, at: egui::Pos2) {
        const READ_MESSAGE_HISTORY: u64 = 1 << 16;
        self.threads_popout = Some((ch, at, self.ctx.cumulative_pass_nr()));
        let readable = self
            .store
            .channels
            .get(&ch)
            .and_then(|c| Some((c.guild_id?, self.store.channel_perms(c))))
            .is_some_and(|(g, p)| p.unwrap_or_else(|| self.store.guild_perms(g)) & READ_MESSAGE_HISTORY != 0);
        if !readable || self.older_threads.contains_key(&ch) {
            return;
        }
        self.older_threads.insert(ch, OlderThreads::Loading);
        let path = format!("/channels/{ch}/threads/search?archived=true&sort_by=last_message_time&sort_order=desc&limit=25&tag_setting=match_some&offset=0");
        self.api(&format!("{OLDER_THREADS_TAG}{ch}"), reqwest::Method::GET, path, None);
    }

    /// Discord's answer with a channel's older threads: they're kept like
    /// any thread. One that failed is asked for again the next time the
    /// popout opens, not before.
    pub(crate) fn older_threads_loaded(&mut self, tag: &str, result: Result<serde_json::Value, String>) {
        let Some(ch) = tag.strip_prefix(OLDER_THREADS_TAG).and_then(|id| id.parse().ok()).map(Id) else { return };
        let v = match result {
            Ok(v) if v["threads"].is_array() => v,
            Ok(_) => return self.older_threads_failed(ch, "no threads in the answer"),
            Err(e) => return self.older_threads_failed(ch, &e),
        };
        let threads = v["threads"].as_array().map_or(&[][..], Vec::as_slice);
        for th in threads {
            self.store.upsert_channel(th);
        }
        // Where the list stops while Discord has more: the last one loaded.
        let last = threads.last().and_then(|t| Id::from_value(&t["id"])).and_then(|id| self.store.channels.get(&id));
        let until = last.filter(|_| v["has_more"].as_bool() == Some(true)).map(|c| c.last_message_id.unwrap_or(c.id));
        self.older_threads.insert(ch, OlderThreads::Loaded { until });
    }

    fn older_threads_failed(&mut self, ch: Id, why: &str) {
        log::warn!("threads: couldn't load the older threads of {ch}: {why}");
        self.older_threads.remove(&ch);
    }

    /// The header's Threads popout, as Discord web's thread browser lists
    /// them: the threads you've joined, the other active ones, then older
    /// (archived) ones, each by latest activity. Click one to open it.
    pub fn threads_popout_ui(&mut self, ctx: &egui::Context) {
        let Some((ch, anchor, opened)) = self.threads_popout else { return };
        let t = self.theme.clone();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape)) || self.current_channel != Some(ch);
        let activity = |c: &Channel| std::cmp::Reverse(c.last_message_id.unwrap_or(c.id));
        let older_state = self.older_threads.get(&ch).copied();
        let until = match older_state {
            Some(OlderThreads::Loaded { until }) => until,
            _ => None,
        };
        let mut active: Vec<&Channel> = Vec::new();
        let mut older: Vec<&Channel> = Vec::new();
        for c in self.store.channels.values().filter(|c| c.parent_id == Some(ch) && discord::model::channel_kind::is_thread(c.kind)) {
            if !c.archived() {
                active.push(c);
            } else if until.is_none_or(|u| c.last_message_id.unwrap_or(c.id) >= u) {
                older.push(c);
            }
        }
        active.sort_by_key(|c| activity(c));
        older.sort_by_key(|c| activity(c));
        let label = |c: &&Channel| (c.id, Store::channel_label(c));
        let (joined, others): (Vec<&Channel>, Vec<&Channel>) = active.into_iter().partition(|c| self.store.joined_threads.contains(&c.id));
        let joined: Vec<(Id, String)> = joined.iter().map(label).collect();
        let others: Vec<(Id, String)> = others.iter().map(label).collect();
        let older: Vec<(Id, String)> = older.iter().map(label).collect();
        let loading = older_state == Some(OlderThreads::Loading);
        let (mut open, mut create) = (None, false);
        let mut thread_menu = None;
        let area = egui::Area::new(egui::Id::new("threads_popout"))
            .order(Order::Foreground)
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(anchor)
            .constrain(true)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(t.bg_floating)
                    .rounding(8.0)
                    .stroke(Stroke::new(1.0_f32, t.border_subtle))
                    .shadow(POPOUT_SHADOW)
                    .show(ui, |ui| {
                        ui.set_width(440.0);
                        Frame::none().inner_margin(Margin::symmetric(16.0, 12.0)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(icon::THREADS).font(icon_font(16.0)).color(t.interactive_normal));
                                ui.label(bold(crate::i18n::tr("Threads")).size(16.0).color(t.header_primary));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    create = super::button::Button::primary("Create").size(super::button::Size::Sm).show(ui, &t).clicked();
                                });
                            });
                        });
                        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, t.border_subtle));
                        ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                            Frame::none().inner_margin(12.0).show(ui, |ui| {
                                ui.set_width(416.0);
                                if joined.is_empty() && others.is_empty() && older.is_empty() {
                                    ui.add_space(24.0);
                                    ui.vertical_centered(|ui| {
                                        if loading {
                                            ui.add(egui::Spinner::new().size(32.0).color(t.text_muted));
                                            return;
                                        }
                                        ui.label(bold(crate::i18n::tr("There are no threads.")).size(16.0).color(t.header_primary));
                                        ui.add_space(4.0);
                                        ui.label(RichText::new(crate::i18n::tr("Stay focused on a conversation with a thread: a temporary text channel.")).size(14.0).color(t.text_muted));
                                    });
                                    ui.add_space(24.0);
                                    return;
                                }
                                // Discord's section headings: 14 px medium, as written
                                // (lower case), only over a section with threads.
                                let mut first = true;
                                let mut list = |ui: &mut Ui, title: &str, rows: &[(Id, String)]| {
                                    if rows.is_empty() {
                                        return;
                                    }
                                    if !first {
                                        ui.add_space(16.0);
                                    }
                                    first = false;
                                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                                    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, title, crate::style::medium(14.0), t.text_normal);
                                    ui.add_space(8.0);
                                    for (id, name) in rows {
                                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), super::dense(44.0)), Sense::click());
                                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                        ui.painter().rect(r, 8.0, if resp.hovered() { t.bg_hover } else { t.bg_primary }, Stroke::new(1.0_f32, t.border_subtle));
                                        super::paint_icon(ui.painter(), Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(20.0, 20.0)), icon::THREAD, t.channel_default);
                                        let clip = ui.painter().with_clip_rect(r.shrink2(vec2(12.0, 0.0)));
                                        clip.text(pos2(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, name, crate::style::medium(16.0), t.header_primary);
                                        if resp.secondary_clicked() {
                                            thread_menu = Some((*id, resp.interact_pointer_pos().unwrap_or(r.center())));
                                        }
                                        if resp.clicked() {
                                            open = Some(*id);
                                        }
                                        ui.add_space(8.0);
                                    }
                                };
                                if !joined.is_empty() {
                                    list(ui, &crate::i18n::trf("{count} joined threads", &[("count", &joined.len())]), &joined);
                                }
                                if !others.is_empty() {
                                    list(ui, &crate::i18n::trf("{count} other active threads", &[("count", &others.len())]), &others);
                                }
                                list(ui, crate::i18n::tr("older threads"), &older);
                            });
                        });
                    });
            });
        if let Some((id, at)) = thread_menu {
            self.open_channel_menu(id, at);
            close = true;
        }
        if let Some(id) = open {
            self.open_thread(id);
            close = true;
        }
        if create {
            self.compose.new_thread = Some(crate::features::ThreadDraft { channel: ch, name: String::new(), message: String::new(), private: false, from: None, location: "Thread Browser Toolbar" });
            close = true;
        }
        // (The click on the header button that opened it is "elsewhere" too.)
        if area.response.clicked_elsewhere() && ctx.cumulative_pass_nr() > opened + 1 {
            close = true;
        }
        if close {
            self.threads_popout = None;
        }
    }

    /// Pinned messages popout under the header's pin button, and the
    /// "pin / unpin this?" question on top of everything.
    pub fn pins_popout(&mut self, ctx: &egui::Context) {
        self.pins_list_ui(ctx);
        self.pin_confirm_ui(ctx);
    }

    /// Open the pins popout for `ch` under the header's pin button (the
    /// header leaves the button's rect in egui's temp data) and load its pins.
    pub(super) fn open_pins(&mut self, ch: Id) {
        let button: Option<Rect> = self.ctx.data(|d| d.get_temp(pins_button_id()));
        let at = button.map(pins_anchor).unwrap_or_else(|| {
            let s = self.ctx.screen_rect();
            pos2(s.right() - 8.0, s.top() + super::HEADER + 40.0)
        });
        self.pins = Some((ch, at, None));
        self.pins_opened = self.ctx.cumulative_pass_nr();
        (self.pins_next, self.pins_loading) = (None, false);
        self.backend.send(crate::backend::Command::FetchPins { channel: ch, before: None });
    }

    /// Discord's pins popout: 420 wide, at most 80 % of the window tall; each
    /// pin a card with the message laid out as in the chat, "Jump" (and ✕ to
    /// unpin, if you may) at its top right while hovered.
    fn pins_list_ui(&mut self, ctx: &egui::Context) {
        let Some((ch, anchor, result)) = self.pins.clone() else { return };
        let t = self.theme.clone();
        // While the question is up, its clicks and keys aren't the popout's.
        let asking = self.pin_confirm.is_some();
        // Follows the button when the window is resized.
        let anchor = ctx.data(|d| d.get_temp::<Rect>(pins_button_id())).map_or(anchor, pins_anchor);
        let can_unpin = self.can_pin(ch);
        let in_dm = self.store.channels.get(&ch).is_some_and(|c| c.guild_id.is_none());
        // (56: the header above the list.)
        let max_h = (ctx.screen_rect().height() * 0.8 - 56.0).max(120.0);
        let mut close = !asking && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut actions = Vec::new();
        let mut jump: Option<(Id, Id)> = None;
        let mut unpin: Option<Message> = None;
        // More pins than the page shows: Discord's next page loads 250 px from
        // the bottom, or from "Load more messages" under the list.
        let next = self.pins_next.clone();
        let loading = self.pins_loading;
        let mut load_more = false;
        let area = egui::Area::new(egui::Id::new("pins_popout"))
            .order(Order::Foreground)
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(anchor)
            .constrain(true)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(t.bg_floating)
                    .rounding(8.0)
                    // Discord: no border, a ring of white at 8 %.
                    .stroke(Stroke::new(1.0_f32, crate::style::rgba(255, 255, 255, 20)))
                    .shadow(egui::epaint::Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(61) })
                    .show(ui, |ui| {
                        ui.set_width(PINS_W);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        Frame::none().inner_margin(16.0).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                                super::paint_icon(ui.painter(), r, icon::PIN, t.interactive_normal);
                                ui.label(bold(crate::i18n::tr("Pinned Messages")).size(20.0).color(t.header_primary));
                            });
                        });
                        match &result {
                            None => {
                                // Stand-in messages until the pins arrive.
                                Frame::none().inner_margin(Margin { left: 8.0, right: 8.0, top: 0.0, bottom: 8.0 }).show(ui, |ui| {
                                    super::chat_placeholder::message_block(ui, ch.0, 320.0_f32.min(max_h), t.text_normal);
                                });
                            }
                            Some(Err(e)) => {
                                Frame::none().inner_margin(Margin { left: 16.0, right: 16.0, top: 0.0, bottom: 16.0 }).show(ui, |ui| {
                                    ui.add(egui::Label::new(RichText::new(e).size(14.0).color(t.danger)).wrap());
                                });
                            }
                            Some(Ok(list)) if list.is_empty() => pins_empty(ui, &t, in_dm),
                            Some(Ok(list)) => {
                                // (min_scrolled_height: the popout's own remembered
                                // size must not keep a long list short.)
                                let scrolled = ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h).show(ui, |ui| {
                                    ui.add_space(8.0);
                                    for m in list {
                                        let card = ui
                                            .horizontal_top(|ui| {
                                                ui.add_space(8.0);
                                                self.pin_card(ui, m, &mut actions)
                                            })
                                            .inner;
                                        if !asking && ui.rect_contains_pointer(card) && ui.input(|i| i.pointer.secondary_clicked()) {
                                            let at = ui.input(|i| i.pointer.interact_pos()).unwrap_or(card.center());
                                            open_result_menu(ui.ctx(), m, at);
                                        }
                                        if !asking && ui.rect_contains_pointer(card) {
                                            let mut right = card.right() - 8.0;
                                            if can_unpin {
                                                let r = Rect::from_min_size(pos2(right - 32.0, card.top() + 8.0), vec2(32.0, 32.0));
                                                if card_button(ui, &t, r, ("pin_remove", m.id.0), None) {
                                                    unpin = Some(m.clone());
                                                }
                                                right = r.left() - 4.0;
                                            }
                                            let r = Rect::from_min_size(pos2(right - 60.0, card.top() + 8.0), vec2(60.0, 32.0));
                                            if card_button(ui, &t, r, ("pin_jump", m.id.0), Some(crate::i18n::tr("Jump"))) {
                                                jump = Some((m.channel_id, m.id));
                                            }
                                        }
                                        ui.add_space(8.0);
                                    }
                                    if next.is_some() {
                                        ui.horizontal(|ui| {
                                            ui.add_space(8.0);
                                            let more = super::button::Button::secondary("Load more messages").size(super::button::Size::Sm).width(PIN_CARD_W).loading(loading);
                                            load_more |= more.show(ui, &t).clicked() && !loading;
                                        });
                                        ui.add_space(8.0);
                                    }
                                });
                                let left = scrolled.content_size.y - scrolled.state.offset.y - scrolled.inner_rect.height();
                                load_more |= next.is_some() && !loading && left < 250.0 && scrolled.content_size.y > scrolled.inner_rect.height();
                            }
                        }
                    });
            });
        if let (true, Some(before)) = (load_more, next) {
            self.pins_loading = true;
            self.backend.send(crate::backend::Command::FetchPins { channel: ch, before: Some(before) });
        }
        for a in actions {
            self.apply_action(a);
        }
        if let Some((c, msg)) = jump {
            self.pins = None;
            self.jump_to(c, msg);
            return;
        }
        if let Some(m) = unpin {
            self.ask_pin(m, false);
            return;
        }
        // The click on the pin button that opened it is "elsewhere" too.
        if !asking && area.response.clicked_elsewhere() && ctx.cumulative_pass_nr() > self.pins_opened + 1 {
            close = true;
        }
        if close && self.pins.as_ref().is_some_and(|p| p.0 == ch) {
            self.pins = None;
        }
    }

    /// One pin: Discord's lighter card, 400 wide, with the message laid out
    /// as in the chat (avatar, name, time, text, attachments, embeds) in a
    /// 312 px column. Returns the card's rect.
    fn pin_card(&self, ui: &mut Ui, m: &Message, actions: &mut Vec<super::chat::UiAction>) -> Rect {
        let t = &self.theme;
        Frame::none()
            .fill(t.surface_high)
            .rounding(8.0)
            .stroke(Stroke::new(1.0_f32, t.border_subtle))
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.set_width(PIN_CARD_W - 32.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    // Discord: the avatar sits 2 px below the text's top.
                    let (r, _) = ui.allocate_exact_size(vec2(40.0, 42.0), Sense::hover());
                    let av = Rect::from_min_size(r.min + vec2(0.0, 2.0), vec2(40.0, 40.0));
                    paint_avatar(ui, av, Some(super::avatar_uri(&m.author, 80, false)), m.display_name());
                    if let Some(deco) = super::decoration_uri(&m.author, false) {
                        egui::Image::new(deco).paint_at(ui, av.expand(av.width() * 0.1));
                    }
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.set_width(PIN_TEXT_W);
                        // An embed or player wider than the column is cut at
                        // the card's padding rather than drawn over its edge.
                        let left = ui.max_rect().left();
                        let mut clip = ui.clip_rect();
                        clip.min.x = clip.min.x.max(left);
                        clip.max.x = clip.max.x.min(left + PIN_TEXT_W);
                        ui.set_clip_rect(clip);
                        ui.spacing_mut().item_spacing = vec2(8.0, 3.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let name_font = self.author_font(m, crate::style::medium(16.0));
                            ui.label(RichText::new(self.author_name(m)).font(name_font).color(self.name_color(m)));
                            if let Some((tag, badge)) = m.author.server_tag() {
                                if let (Some(pos), Some(guild)) = (self.tag_chip(ui, &tag, badge), m.author.server_tag_guild()) {
                                    actions.push(super::chat::UiAction::OpenTag { guild, pos });
                                }
                            }
                            super::bot_badge(ui, t, &m.author);
                            ui.add_space(2.0);
                            ui.label(RichText::new(&*format_timestamp(&m.timestamp)).font(crate::style::medium(12.0)).color(t.text_muted));
                        });
                        // The chat's 22 px header line.
                        ui.add_space(-2.0);
                        if !m.content.is_empty() && !super::chat::link_only_media(m) {
                            self.render_markdown_sized(ui, m, &m.content, 16.0, t.text_normal, actions);
                        }
                        self.attachments_ui(ui, &m.attachments, self.sensitive_mask(m), (m.channel_id, m.id), actions);
                        self.embeds_ui(ui, m, actions);
                    });
                });
            })
            .response
            .rect
    }

    /// Discord's pin notice: "**X** pinned **a message** to this channel.
    /// See all **pinned messages**." — the first link jumps to the pinned
    /// message, the second opens the pins popout.
    pub(super) fn pin_notice(&self, ui: &mut Ui, m: &Message, actions: &mut Vec<super::chat::UiAction>) {
        use super::chat::UiAction;
        let t = &self.theme;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let plain = |ui: &mut Ui, s: &str| {
                ui.label(RichText::new(s).size(16.0).color(t.text_muted));
            };
            ui.label(RichText::new(self.author_name(m)).font(self.author_font(m, crate::style::medium(16.0))).color(self.name_color(m)));
            plain(ui, crate::i18n::tr(" pinned "));
            match m.message_reference.as_ref().and_then(|r| r.message_id) {
                Some(pinned) => {
                    if notice_link(ui, t, egui::Id::new(("pin_notice_msg", m.id.0)), crate::i18n::tr("a message")) {
                        actions.push(UiAction::JumpTo { channel: m.channel_id, msg: pinned });
                    }
                }
                // (Nothing to jump to.)
                None => {
                    ui.label(RichText::new(crate::i18n::tr("a message")).font(crate::style::medium(16.0)).color(t.header_primary));
                }
            }
            plain(ui, crate::i18n::tr(" to this channel. See all "));
            if notice_link(ui, t, egui::Id::new(("pin_notice_all", m.id.0)), crate::i18n::tr("pinned messages")) {
                actions.push(UiAction::OpenPins(m.channel_id));
            }
            plain(ui, ".");
            ui.add_space(4.0);
            ui.label(RichText::new(&*format_timestamp(&m.timestamp)).font(crate::style::medium(12.0)).color(t.text_muted));
        });
    }

    /// Discord's question before a pin ("Pin It. Pin It Good.") or an unpin
    /// ("Unpin Message"): the message, Cancel and the deed. Enter confirms;
    /// Esc, ✕ or a click on the dimmed window cancels.
    fn pin_confirm_ui(&mut self, ctx: &egui::Context) {
        let Some(pc) = self.pin_confirm.take() else { return };
        let t = self.theme.clone();
        let m = &pc.message;
        let place = match self.store.channels.get(&m.channel_id) {
            Some(c) if c.guild_id.is_some() => format!("#{}", Store::channel_label(c)),
            _ => crate::i18n::tr("this conversation").into(),
        };
        let (title, subtitle, ok_label, ok_fill) = if pc.delete {
            ("Delete Message", "Are you sure you want to delete this message?".to_string(), "Delete", Color32::from_rgb(210, 45, 57))
        } else if pc.pin {
            (
                crate::i18n::tr("Pin It. Pin It Good."),
                crate::i18n::trf("Hey, just double-checking that you want to pin this message to {place} for posterity and greatness?", &[("place", &place)]),
                crate::i18n::tr("Oh yeah. Pin it"),
                t.accent,
            )
        } else {
            (crate::i18n::tr("Unpin Message"), crate::i18n::tr("You sure you want to remove this pinned message?").to_string(), crate::i18n::tr("Remove it please!"), Color32::from_rgb(210, 45, 57))
        };
        const W: f32 = 480.0;
        // The confirm button holds the keyboard focus: Enter presses it, and
        // the message box (which sends on Enter) doesn't have it meanwhile.
        let ok_id = egui::Id::new("pin_confirm_ok");
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut confirm = ctx.memory(|mem| mem.has_focus(ok_id)) && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let mut actions = Vec::new();

        let screen = ctx.screen_rect();
        let dim = egui::Area::new(egui::Id::new("pin_confirm_dim")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            let (_, r) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(170));
            r.clicked()
        });
        // Above the pins popout it may have been opened from.
        ctx.move_to_top(dim.response.layer_id);
        let card = egui::Area::new(egui::Id::new("pin_confirm")).order(Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            Frame::none()
                .fill(t.surface_high)
                .rounding(12.0)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .shadow(POPOUT_SHADOW)
                .show(ui, |ui| {
                    ui.set_width(W);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    Frame::none().inner_margin(Margin { left: 24.0, right: 24.0, top: 16.0, bottom: 8.0 }).show(ui, |ui| {
                        ui.set_width(W - 48.0);
                        let top = ui.cursor().min;
                        ui.label(bold(title).size(20.0).color(t.header_primary));
                        let x = Rect::from_center_size(pos2(top.x + W - 48.0 - 10.0, top.y + 12.0), vec2(28.0, 28.0));
                        let xr = ui.interact(x, egui::Id::new("pin_confirm_close"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if xr.hovered() {
                            ui.painter().rect_filled(x, 6.0, t.bg_hover);
                        }
                        ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
                        cancel |= xr.clicked();
                        ui.add_space(8.0);
                        let mut job = egui::text::LayoutJob::single_section(
                            subtitle,
                            egui::TextFormat { font_id: FontId::proportional(16.0), color: t.header_secondary, line_height: Some(20.0), ..Default::default() },
                        );
                        job.wrap.max_width = W - 48.0;
                        ui.label(job);
                    });
                    ui.add_space(8.0);
                    // The message, in a darker box (a long one scrolls).
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        Frame::none().fill(t.bg_tertiary).rounding(3.0).inner_margin(Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
                            ui.set_width(W - 32.0 - 24.0);
                            ui.spacing_mut().item_spacing = vec2(8.0, 3.0);
                            ScrollArea::vertical().id_salt("pin_confirm_preview").max_height(240.0).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.message_card_body(ui, m, &mut actions);
                            });
                        });
                    });
                    Frame::none().inner_margin(Margin { left: 24.0, right: 24.0, top: 16.0, bottom: 24.0 }).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let size = vec2((W - 48.0 - 8.0) / 2.0, 40.0);
                            let (r, resp) = ui.allocate_exact_size(size, Sense::click());
                            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            ui.painter().rect_filled(r, 8.0, crate::style::overlay(if resp.hovered() { 0.2 } else { 0.12 }));
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr("Cancel"), crate::style::medium(16.0), t.header_primary);
                            cancel |= resp.clicked();
                            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                            let resp = ui.interact(r, ok_id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                            ui.painter().rect_filled(r, 8.0, if resp.hovered() { ok_fill.lerp_to_gamma(Color32::BLACK, 0.12) } else { ok_fill });
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, ok_label, crate::style::medium(16.0), Color32::WHITE);
                            confirm |= resp.clicked();
                        });
                    });
                });
        });
        // Right above the dim, whichever was pressed last.
        ctx.set_sublayer(dim.response.layer_id, card.response.layer_id);
        cancel |= dim.inner;
        for a in actions {
            self.apply_action(a);
        }
        if confirm {
            ctx.memory_mut(|mem| mem.surrender_focus(ok_id));
            if pc.delete {
                self.delete_message(m.channel_id, m.id);
            } else {
                self.set_pinned(m.channel_id, m.id, pc.pin);
            }
        } else if cancel {
            ctx.memory_mut(|mem| mem.surrender_focus(ok_id));
        } else {
            ctx.memory_mut(|mem| mem.request_focus(ok_id));
            self.pin_confirm = Some(pc);
        }
    }

    /// Compact message preview used by pins and search results.
    fn message_card(&self, ui: &mut Ui, m: &Message, actions: &mut Vec<super::chat::UiAction>) -> egui::Response {
        let t = &self.theme;
        Frame::none()
            .fill(t.bg_primary)
            .rounding(8.0)
            .stroke(Stroke::new(1.0_f32, t.border_subtle))
            .inner_margin(12.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.message_card_body(ui, m, actions);
            })
            .response
    }

    /// What's inside a [`message_card`] (also the pin question's preview).
    fn message_card_body(&self, ui: &mut Ui, m: &Message, actions: &mut Vec<super::chat::UiAction>) {
        let t = &self.theme;
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
            paint_avatar(ui, r, Some(m.author.avatar_or_default(64)), m.display_name());
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(bold(self.author_name(m)).size(15.0).color(t.header_primary));
                    ui.label(RichText::new(&*format_timestamp(&m.timestamp)).size(11.5).color(t.text_muted));
                });
                if !m.content.is_empty() {
                    self.render_markdown_sized(ui, m, &m.content, 14.0, t.text_normal, actions);
                }
                if !m.attachments.is_empty() {
                    let label = if m.is_voice_message() { crate::i18n::tr("Voice Message").to_string() } else { crate::i18n::trf("{n} attachment(s)", &[("n", &m.attachments.len())]) };
                    ui.label(RichText::new(label).size(12.0).color(t.text_muted));
                }
            });
        });
    }

    /// Search results panel (replaces the member list while open).
    pub fn search_panel(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let Some((query, result)) = self.search.clone() else { return };
        let in_dm = self.current_channel.and_then(|c| self.store.channels.get(&c)).is_some_and(|c| c.guild_id.is_none());
        let mut cog: Option<Rect> = None;
        let mut sort_button: Option<Rect> = None;
        let mut close = false;
        let mut open_filters = false;
        let (sort, offset) = self.search_sent.as_ref().map_or((self.search_sort, 0), |s| (s.filters.sort, s.filters.offset));
        // Discord web's pager: pages of 25, at most 10,000 results (400 pages).
        let total = match &result {
            Some(Ok((total, _))) => Some(*total),
            None => self.search_sent.as_ref().and_then(|s| s.total),
            Some(Err(_)) => None,
        };
        let pages = total.map_or(0, |n| n.min(SEARCH_MAX_RESULTS).div_ceil(PAGE as u64) as u32);
        let page = offset / PAGE + 1;
        let mut go_page: Option<u32> = None;
        let mut goto: Option<(Id, Id)> = None;
        let mut actions = Vec::new();
        Frame::none().inner_margin(Margin::symmetric(16.0, 10.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let label = match &result {
                    Some(Ok((total, _))) => crate::i18n::trf("{total} Results", &[("total", &total)]),
                    Some(Err(_)) => crate::i18n::tr("Search failed").into(),
                    None => crate::i18n::tr("Searching…").into(),
                };
                // (Discord web shows the count alone: the search is in the box.)
                ui.label(bold(label).size(16.0).color(t.header_primary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, b) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    let b = b.on_hover_cursor(egui::CursorIcon::PointingHand);
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(12.0), if b.hovered() { t.header_primary } else { t.interactive_normal });
                    close = b.on_hover_text(crate::i18n::tr("Close")).clicked();
                    ui.add_space(4.0);
                    // From a DM: Discord's cog for where DM searches look.
                    if in_dm {
                        let (r, b) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                        let b = b.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if b.hovered() {
                            ui.painter().rect_filled(r, 4.0, t.bg_hover);
                        }
                        super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), icon::SETTINGS, if b.hovered() { t.header_primary } else { t.interactive_normal });
                        if b.on_hover_text(crate::i18n::tr("Settings")).clicked() {
                            cog = Some(r);
                        }
                        ui.add_space(4.0);
                    }
                    // Discord's Sort: Newest, Oldest, Most Relevant.
                    let b = super::button::Button::secondary(crate::i18n::tr("Sort")).size(super::button::Size::Sm).icon(icon::ARROWS_UP_DOWN).show(ui, &t);
                    if b.clicked() {
                        sort_button = Some(b.rect);
                    }
                    ui.add_space(8.0);
                    // Discord's Filters: the search box's filters as a form.
                    let n = self.search_filter_count();
                    let label = if n == 0 { crate::i18n::tr("Filters").to_string() } else { crate::i18n::trf("Filters ({filterCount})", &[("filterCount", &n)]) };
                    if super::button::Button::secondary(&label).size(super::button::Size::Sm).icon(icon::FILTERS).show(ui, &t).clicked() {
                        open_filters = true;
                    }
                });
            });
        });
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, t.border_subtle));
        // The pager sits under the results (16 px above it, 4 px inside, 28 px buttons with 4 px round them).
        let pager_h = if pages > 1 { 16.0 + 8.0 + 36.0 } else { 0.0 };
        let list_h = (ui.available_height() - pager_h).max(0.0);
        ScrollArea::vertical().id_salt(("search_results", sort as u8, offset)).max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
            Frame::none().inner_margin(12.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                // Discord's notice on the last page it can show.
                if total.is_some_and(|n| n > SEARCH_MAX_RESULTS) && page >= pages {
                    let text = crate::i18n::trf("We can only return up to {maxPages} pages of results. Try making your search more specific!", &[("maxPages", &pages)]);
                    super::interactions::warning_notice(ui, &t, &text);
                    ui.add_space(12.0);
                }
                match &result {
                    None => {
                        // Stand-in messages until the results arrive.
                        let h = ui.available_height().max(240.0);
                        super::chat_placeholder::message_block(ui, egui::Id::new(&query).value(), h, t.text_normal);
                    }
                    Some(Err(e)) => {
                        ui.colored_label(t.danger, e);
                    }
                    Some(Ok((_, hits))) if hits.is_empty() => {
                        ui.label(RichText::new(crate::i18n::tr("No results. Try a different search.")).color(t.text_muted));
                    }
                    Some(Ok((_, hits))) => {
                        let mut last_channel = None;
                        for m in hits {
                            // One heading per run of results from the same channel, as on Discord.
                            if last_channel != Some(m.channel_id) {
                                last_channel = Some(m.channel_id);
                                let channel = self
                                    .store
                                    .channels
                                    .get(&m.channel_id)
                                    // (A DM by its name: results may come from every DM.)
                                    .map(|c| if c.guild_id.is_some() { format!("# {}", Store::channel_label(c)) } else { self.store.label(c) })
                                    .unwrap_or_default();
                                ui.label(bold(channel).size(12.0).color(t.channel_default));
                            }
                            let r = self.message_card(ui, m, &mut actions);
                            if ui.rect_contains_pointer(r.rect) && ui.input(|i| i.pointer.secondary_clicked()) {
                                let at = ui.input(|i| i.pointer.interact_pos()).unwrap_or(r.rect.center());
                                open_result_menu(ui.ctx(), m, at);
                            }
                            if jump_pill(ui, &t, r.rect, ("search_hit", m.id.0)) {
                                goto = Some((m.channel_id, m.id));
                            }
                            ui.add_space(10.0);
                        }
                    }
                }
            });
        });
        if pages > 1 {
            ui.add_space(16.0);
            go_page = pager(ui, &t, page, pages, total.is_some_and(|n| n > SEARCH_MAX_RESULTS));
        }
        for a in actions {
            self.apply_action(a);
        }
        self.dm_search_menu(ui.ctx(), &t, cog, in_dm && !close);
        let new_sort = self.search_sort_menu(ui.ctx(), &t, sort_button, sort, !close);
        if open_filters {
            if let Some(ch) = self.current_channel {
                self.open_search_filters(ch);
            }
        }
        if close {
            self.search = None;
            self.search_sent = None;
            self.search_filters = None;
        } else if let Some(s) = new_sort {
            self.search_again(s, 0);
        } else if let Some(p) = go_page {
            self.search_again(sort, (p - 1) * PAGE);
        }
        if let Some((c, msg)) = goto {
            self.jump_to(c, msg);
        }
    }
}

/// Results on a search page.
const PAGE: u32 = discord::http::SEARCH_PAGE;
/// The most results Discord web pages through (400 pages).
const SEARCH_MAX_RESULTS: u64 = 10_000;

/// Discord's pager (its Paginator with 5 pages in view): Previous, the
/// first page, a gap, the pages round this one, a gap, the last page, Next.
/// A gap can be clicked to type a page. Returns the page picked.
fn pager(ui: &mut Ui, t: &crate::style::Theme, page: u32, pages: u32, limited: bool) -> Option<u32> {
    let mut picked = None;
    let gap_id = egui::Id::new("search_pager_gap");
    let items = pager_items(page, pages);
    // Its width, to centre it: 28 px pages and gaps with 4 px either side,
    // Previous and Next at their text's width.
    let prev = crate::i18n::tr("Previous");
    let next = crate::i18n::tr("Next");
    let measure = ui.painter().clone();
    let text_w = |s: &str| measure.layout_no_wrap(s.to_string(), crate::style::medium(14.0), Color32::WHITE).size().x;
    let end_w = |s: &str| text_w(s) + 4.0 + 16.0 + 8.0 + 12.0;
    // A gap being typed into: (its place, the text, whether it opened this frame).
    let typing: Option<(usize, String, bool)> = ui.ctx().data(|d| d.get_temp(gap_id));
    let item_w = |i: usize, p: &PagerItem| match p {
        PagerItem::Page(n) => (28.0_f32).max(text_w(&n.to_string()) + 12.0) + 8.0,
        PagerItem::Gap if typing.as_ref().is_some_and(|(at, _, _)| *at == i) => 50.0 + 8.0,
        PagerItem::Gap => 28.0 + 8.0,
    };
    let width = end_w(prev) + end_w(next) + 8.0 + items.iter().enumerate().map(|(i, p)| item_w(i, p)).sum::<f32>();
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let mut x = (row.center().x - width / 2.0).max(row.left());
    let y = row.center().y;
    let end_button = |ui: &mut Ui, x: &mut f32, label: &str, left: bool, enabled: bool| -> bool {
        let w = end_w(label);
        let r = Rect::from_center_size(pos2(*x + 4.0 + w / 2.0, y), vec2(w, 28.0));
        *x += w + 8.0;
        let b = ui.interact(r, egui::Id::new(("search_pager_end", left)), if enabled { Sense::click() } else { Sense::hover() });
        let fade = if enabled { 1.0 } else { 0.5 };
        if enabled && b.hovered() {
            ui.painter().rect_filled(r, 4.0, t.bg_hover);
        }
        let c = (if enabled && b.hovered() { t.header_primary } else { t.text_normal }).gamma_multiply(fade);
        let tw = text_w(label);
        let (icon_x, text_x) = if left { (r.left() + 8.0, r.left() + 8.0 + 16.0 + 4.0) } else { (r.right() - 8.0 - 16.0, r.right() - 8.0 - 16.0 - 4.0 - tw) };
        let glyph = if left { icon::CHEVRON_SMALL_LEFT } else { icon::CHEVRON_SMALL_RIGHT };
        super::paint_icon(ui.painter(), Rect::from_min_size(pos2(icon_x, y - 8.0), vec2(16.0, 16.0)), glyph, c);
        ui.painter().text(pos2(text_x, y), Align2::LEFT_CENTER, label, crate::style::medium(14.0), c);
        enabled && b.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    };
    if end_button(ui, &mut x, prev, true, page > 1) {
        picked = Some(page - 1);
    }
    for (i, item) in items.iter().enumerate() {
        let w = item_w(i, item) - 8.0;
        let r = Rect::from_center_size(pos2(x + 4.0 + w / 2.0, y), vec2(w, 28.0));
        x += w + 8.0;
        match *item {
            PagerItem::Page(n) => {
                let b = ui.interact(r, egui::Id::new(("search_pager_page", n)), Sense::click());
                let here = n == page;
                if here {
                    ui.painter().rect_filled(r, 14.0, t.accent);
                } else if b.hovered() {
                    ui.painter().rect_filled(r, 14.0, t.bg_hover);
                }
                let c = if here { Color32::WHITE } else { t.header_primary };
                ui.painter().text(r.center(), Align2::CENTER_CENTER, n.to_string(), bold_font(14.0), c);
                let mut b = b.on_hover_cursor(egui::CursorIcon::PointingHand);
                if limited && n == pages {
                    let text = crate::i18n::trf("We can only return up to {maxPages} pages of results. Try making your search more specific!", &[("maxPages", &pages)]);
                    b = b.on_hover_text(text);
                }
                if b.clicked() && !here {
                    picked = Some(n);
                }
            }
            PagerItem::Gap => {
                if let Some((_, mut text, fresh)) = typing.clone().filter(|(at, _, _)| *at == i) {
                    let edit = ui.put(r, egui::TextEdit::singleline(&mut text).font(bold_font(14.0)).horizontal_align(egui::Align::Center).char_limit(3));
                    if fresh {
                        edit.request_focus();
                    }
                    text.retain(|c| c.is_ascii_digit());
                    // Enter on a page that exists goes there; anything else closes it.
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        picked = text.parse::<u32>().ok().filter(|n| (1..=pages).contains(n) && *n != page);
                        ui.ctx().data_mut(|d| d.remove::<(usize, String, bool)>(gap_id));
                    } else if !fresh && !edit.has_focus() {
                        ui.ctx().data_mut(|d| d.remove::<(usize, String, bool)>(gap_id));
                    } else {
                        ui.ctx().data_mut(|d| d.insert_temp(gap_id, (i, text, false)));
                    }
                } else {
                    let b = ui.interact(r, egui::Id::new(("search_pager_gap", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if b.hovered() {
                        ui.painter().rect_filled(r, 14.0, t.bg_hover);
                    }
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, "…", bold_font(14.0), t.text_normal);
                    if b.clicked() {
                        ui.ctx().data_mut(|d| d.insert_temp(gap_id, (i, String::new(), true)));
                    }
                }
            }
        }
    }
    if end_button(ui, &mut x, next, false, page < pages) {
        picked = Some(page + 1);
    }
    if picked.is_some() {
        ui.ctx().data_mut(|d| d.remove::<(usize, String, bool)>(gap_id));
    }
    picked
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PagerItem {
    Page(u32),
    Gap,
}

/// The pages Discord's Paginator lists with 5 in view (its getPageList).
fn pager_items(page: u32, pages: u32) -> Vec<PagerItem> {
    const VISIBLE: u32 = 5;
    let (up, down) = (VISIBLE.div_ceil(2), VISIBLE / 2);
    let (lo, hi) = if page <= up {
        (1, VISIBLE as i64)
    } else if page as i64 > pages as i64 - down as i64 {
        (pages as i64 - VISIBLE as i64 + 1, pages as i64)
    } else {
        (page as i64 - up as i64 + 1, (page + down) as i64)
    };
    let (mut lo, mut hi) = (lo.max(1), hi.min(pages as i64));
    let mut out = Vec::new();
    if lo > 1 {
        out.extend([PagerItem::Page(1), PagerItem::Gap]);
        lo += 2;
    }
    let mut tail = Vec::new();
    if hi < pages as i64 {
        tail.extend([PagerItem::Gap, PagerItem::Page(pages)]);
        hi -= 2;
    }
    out.extend((lo..=hi).map(|n| PagerItem::Page(n as u32)));
    out.extend(tail);
    out
}

/// What the menu on a search result or pinned message does.
#[derive(Clone, Copy, PartialEq)]
enum ResultAct {
    Pin(bool),
    MarkUnread,
    CopyLink,
    Delete,
    CopyId,
    CopyAuthorId,
}

/// The message, where the menu opened and the pass it opened on, while open.
fn result_menu_id() -> egui::Id {
    egui::Id::new("result_menu")
}

/// Right-click on a search result or a pinned message.
fn open_result_menu(ctx: &egui::Context, m: &Message, at: egui::Pos2) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(result_menu_id(), (m.clone(), at, now)));
}

impl RustCord {
    /// Discord's menu on a search result or pinned message (called every
    /// frame): pin, Mark Unread, the link, delete, and with Developer Mode
    /// the message's and its author's IDs.
    pub fn result_menu_ui(&mut self, ctx: &egui::Context) {
        use super::guild_menu::{draw_menu, item, Row};
        let id = result_menu_id();
        let Some((m, at, opened)) = ctx.data(|d| d.get_temp::<(Message, egui::Pos2, u64)>(id)) else { return };
        let channel = self.store.channels.get(&m.channel_id);
        let guild = channel.and_then(|c| c.guild_id);
        // (MANAGE_MESSAGES: deleting others' messages.)
        let moderates = channel.and_then(|c| self.store.channel_perms(c)).is_some_and(|p| p & (1 << 13) != 0);
        let mine = self.store.me_id() == Some(m.author.id);
        let mut rows = Vec::new();
        if self.can_pin(m.channel_id) {
            rows.push(item(None, if m.pinned { "Unpin Message" } else { "Pin Message" }, ResultAct::Pin(!m.pinned)));
        }
        rows.push(item(None, "Mark Unread", ResultAct::MarkUnread));
        rows.push(item(None, "Copy Message Link", ResultAct::CopyLink));
        if mine || (guild.is_some() && moderates) {
            rows.push(Row::Item { glyph: None, label: "Delete Message".into(), sub: None, act: ResultAct::Delete, danger: true, enabled: true });
        }
        if self.developer_mode() {
            rows.push(Row::Sep);
            rows.push(item(Some(icon::ID), "Copy Message ID", ResultAct::CopyId));
            rows.push(item(Some(icon::ID), "Copy Author ID", ResultAct::CopyAuthorId));
        }
        let t = self.theme.clone();
        let (mut picked, mut rects) = (None, Vec::new());
        draw_menu(ctx, &t, id.with("area"), at, &rows, 0, &mut picked, &mut rects);
        let now = ctx.cumulative_pass_nr();
        let outside = now > opened + 1 && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r: &Rect| r.contains(p))));
        if picked.is_some() || outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.data_mut(|d| d.remove::<(Message, egui::Pos2, u64)>(id));
        }
        match picked {
            Some(ResultAct::Pin(pin)) => self.ask_pin(m, pin),
            Some(ResultAct::MarkUnread) => self.mark_unread(m.channel_id, m.id),
            Some(ResultAct::CopyLink) => {
                // (Search results don't say their server: the channel does.)
                let guild = guild.map_or_else(|| "@me".to_string(), |g| g.to_string());
                ctx.copy_text(format!("https://discord.com/channels/{guild}/{}/{}", m.channel_id, m.id));
                self.toast(crate::i18n::tr("Message link copied."), false);
            }
            Some(ResultAct::Delete) => self.ask_delete(m),
            Some(ResultAct::CopyId) => ctx.copy_text(m.id.to_string()),
            Some(ResultAct::CopyAuthorId) => ctx.copy_text(m.author.id.to_string()),
            None => {}
        }
    }
}

impl RustCord {
    /// The results' Sort menu, under its button and right-aligned to it, as
    /// Discord's: Newest, Oldest, Most Relevant. `toggled`: the button's rect
    /// when it was clicked this frame. Returns an order picked that isn't
    /// `now_sort`.
    fn search_sort_menu(&mut self, ctx: &egui::Context, t: &crate::style::Theme, toggled: Option<Rect>, now_sort: SearchSort, shown: bool) -> Option<SearchSort> {
        use super::guild_menu::{draw_menu, Row};
        let id = egui::Id::new("search_sort_menu");
        let now = ctx.cumulative_pass_nr();
        let mut open: Option<(egui::Pos2, u64)> = ctx.data(|d| d.get_temp(id));
        if let Some(r) = toggled {
            open = if open.is_some() { None } else { Some((pos2(r.right(), r.bottom() + 8.0), now)) };
        }
        let Some((corner, opened)) = open.filter(|_| shown) else {
            ctx.data_mut(|d| d.remove::<(egui::Pos2, u64)>(id));
            return None;
        };
        let rows: Vec<Row<SearchSort>> = [(SearchSort::Newest, "Newest"), (SearchSort::Oldest, "Oldest"), (SearchSort::Relevant, "Most Relevant")]
            .into_iter()
            .map(|(s, label)| Row::Radio { label: crate::i18n::tr(label).into(), sub: None, on: s == now_sort, act: s })
            .collect();
        let width = ctx.data(|d| d.get_temp::<f32>(id.with("w"))).unwrap_or(200.0);
        let (mut picked, mut rects) = (None, Vec::new());
        draw_menu(ctx, t, id.with("area"), pos2(corner.x - width, corner.y), &rows, 0, &mut picked, &mut rects);
        if let Some(r) = rects.first() {
            ctx.data_mut(|d| d.insert_temp(id.with("w"), r.width()));
        }
        let outside = now > opened + 1 && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r: &Rect| r.contains(p))));
        if picked.is_some() || outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.data_mut(|d| d.remove::<(egui::Pos2, u64)>(id));
        } else {
            ctx.data_mut(|d| d.insert_temp(id, (corner, opened)));
        }
        picked.filter(|s| *s != now_sort)
    }
}

/// Where the DM search menu hangs (its top-right corner) and the pass it
/// opened on, while open.
fn dm_search_menu_id() -> egui::Id {
    egui::Id::new("dm_search_menu")
}

impl RustCord {
    /// The results header's cog in a DM: Discord's "By default…" choice
    /// between this DM and all of them. A pick changes the setting (kept in
    /// your account) and searches again. `toggled`: the cog's rect when it
    /// was clicked this frame.
    fn dm_search_menu(&mut self, ctx: &egui::Context, t: &crate::style::Theme, toggled: Option<Rect>, shown: bool) {
        use super::guild_menu::{draw_menu, Row};
        let id = dm_search_menu_id();
        let now = ctx.cumulative_pass_nr();
        let mut open: Option<(egui::Pos2, u64)> = ctx.data(|d| d.get_temp(id));
        if let Some(r) = toggled {
            open = if open.is_some() { None } else { Some((pos2(r.right(), r.bottom() + 8.0), now)) };
        }
        let Some((corner, opened)) = open.filter(|_| shown) else {
            ctx.data_mut(|d| d.remove::<(egui::Pos2, u64)>(id));
            return;
        };
        let all = self.account_proto.bool(&[6, 36]).unwrap_or(false);
        let rows = vec![
            Row::Label(crate::i18n::tr("By default…").into()),
            Row::Radio { label: crate::i18n::tr("Search this DM").into(), sub: None, on: !all, act: false },
            Row::Radio { label: crate::i18n::tr("Search all DMs").into(), sub: None, on: all, act: true },
        ];
        // Right-aligned under the cog, as Discord's.
        let width = ctx.data(|d| d.get_temp::<f32>(id.with("w"))).unwrap_or(200.0);
        let (mut picked, mut rects) = (None, Vec::new());
        draw_menu(ctx, t, id.with("area"), pos2(corner.x - width, corner.y), &rows, 0, &mut picked, &mut rects);
        if let Some(r) = rects.first() {
            ctx.data_mut(|d| d.insert_temp(id.with("w"), r.width()));
        }
        let outside = now > opened + 1 && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r: &Rect| r.contains(p))));
        if picked.is_some() || outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.data_mut(|d| d.remove::<(egui::Pos2, u64)>(id));
        } else {
            ctx.data_mut(|d| d.insert_temp(id, (corner, opened)));
        }
        if let Some(on) = picked.filter(|on| *on != all) {
            self.set_proto(&[6, 36], discord::settings_proto::Leaf::BoolValue(on));
            // The same search again, now looking where the setting says.
            if let Some((q, _)) = self.search.as_ref() {
                if self.search_input.trim().is_empty() {
                    self.search_input = q.clone();
                }
                self.search_suggest.run = true;
                ctx.request_repaint();
            }
        }
    }
}

/// Discord's "Jump" pill at the top-right of a message card (pins, search
/// results), shown while the card is hovered. True when clicked.
fn jump_pill(ui: &mut Ui, t: &crate::style::Theme, card: Rect, id: impl std::hash::Hash) -> bool {
    if !ui.rect_contains_pointer(card) {
        return false;
    }
    let font = bold_font(12.0);
    let galley = ui.painter().layout_no_wrap(crate::i18n::tr("Jump").into(), font, t.text_normal);
    let r = Rect::from_min_size(pos2(card.right() - galley.size().x - 20.0, card.top() + 6.0), vec2(galley.size().x + 12.0, 22.0));
    let resp = ui.interact(r, egui::Id::new(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect(r, 4.0, if resp.hovered() { t.bg_selected } else { t.bg_tertiary }, Stroke::new(1.0_f32, t.border_subtle));
    ui.painter().galley(pos2(r.left() + 6.0, r.center().y - galley.size().y / 2.0), galley, t.text_normal);
    resp.clicked()
}

/// The pins popout, its cards (4 px short of the list, which starts 8 px in)
/// and a card's text column (72 px in, 16 px padding on the right).
const PINS_W: f32 = 420.0;
const PIN_CARD_W: f32 = 400.0;
const PIN_TEXT_W: f32 = PIN_CARD_W - 72.0 - 16.0;

/// Where the chat header leaves its pin button's rect each frame (egui temp
/// data), for the popout to hang under.
pub(super) fn pins_button_id() -> egui::Id {
    egui::Id::new("pins_button_rect")
}

/// The pins popout's top-right corner: Discord puts its right edge 5 px
/// right of the pin button's and its top 8 px below the header.
fn pins_anchor(button: Rect) -> egui::Pos2 {
    pos2(button.right() + 5.0, button.center().y + super::HEADER / 2.0 + 8.0)
}

/// "Jump" (60 × 32) or, without a label, the ✕ that unpins (32 × 32) at the
/// top right of a hovered pin. True when clicked.
fn card_button(ui: &mut Ui, t: &crate::style::Theme, r: Rect, id: impl std::hash::Hash, label: Option<&str>) -> bool {
    let resp = ui.interact(r, egui::Id::new(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    // Opaque underneath: the message's first line may run below the button.
    ui.painter().rect_filled(r, 8.0, t.surface_high);
    ui.painter().rect_filled(r, 8.0, crate::style::overlay(if resp.hovered() { 0.24 } else { 0.12 }));
    match label {
        Some(label) => {
            ui.painter().text(r.center(), Align2::CENTER_CENTER, label, crate::style::medium(14.0), t.header_primary);
            resp.clicked()
        }
        None => {
            super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), icon::CLOSE, t.header_primary);
            resp.on_hover_text(crate::i18n::tr("Unpin")).clicked()
        }
    }
}

/// A link inside a system message: header-primary, underlined with a hand
/// cursor while hovered. True when clicked.
fn notice_link(ui: &mut Ui, t: &crate::style::Theme, id: egui::Id, text: &str) -> bool {
    // Last frame's hover: the text is laid out before its response exists.
    let was = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let mut rich = RichText::new(text).font(crate::style::medium(16.0)).color(t.header_primary);
    if was {
        rich = rich.underline();
    }
    let r = ui.add(egui::Label::new(rich).selectable(false).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.hovered() != was {
        ui.ctx().data_mut(|d| d.insert_temp(id, r.hovered()));
        ui.ctx().request_repaint();
    }
    r.clicked()
}

/// Wrapped text with every line centred in the width that's left.
fn centred_text(ui: &mut Ui, text: &str, font: FontId, color: Color32, line_height: f32, max_width: f32) {
    let mut job = egui::text::LayoutJob::single_section(text.into(), egui::TextFormat { font_id: font, color, line_height: Some(line_height), ..Default::default() });
    job.wrap.max_width = max_width;
    job.halign = egui::Align::Center;
    let galley = ui.fonts(|f| f.layout_job(job));
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
    ui.painter().galley(pos2(r.center().x, r.top()), galley, color);
}

/// The pins popout with nothing pinned: a picture, Discord's line, and its
/// "Protip" strip across the bottom.
fn pins_empty(ui: &mut Ui, t: &crate::style::Theme, in_dm: bool) {
    ui.add_space(16.0);
    // (A pin in a soft circle stands in for Discord's illustration.)
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 56.0, crate::style::overlay(0.08));
    super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(64.0, 64.0)), icon::PIN, t.interactive_muted);
    ui.add_space(20.0);
    centred_text(ui, crate::i18n::tr("This channel doesn't have any\npinned messages... yet."), crate::style::medium(16.0), t.text_normal, 20.0, PINS_W - 32.0);
    ui.add_space(32.0);
    let strip = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    ui.add_space(26.0);
    let semibold = bold_font(14.0);
    centred_text(ui, crate::i18n::tr("Protip:"), semibold, Color32::from_rgb(69, 196, 107), 18.0, PINS_W - 32.0);
    let tip = if in_dm {
        crate::i18n::tr("Anyone in this conversation can pin a message from its context menu.")
    } else {
        crate::i18n::tr("Users with the ‘Pin Messages’ permission can pin a message from its context menu.")
    };
    centred_text(ui, tip, FontId::proportional(14.0), t.text_normal, 16.0, PINS_W - 32.0);
    ui.add_space(26.0);
    let x = ui.max_rect().x_range();
    let rect = Rect::from_x_y_ranges(x, top..=ui.cursor().top());
    // The popout's own bottom corners.
    ui.painter().set(strip, egui::Shape::rect_filled(rect, egui::Rounding { sw: 8.0, se: 8.0, ..Default::default() }, crate::style::overlay(0.12)));
}

impl RustCord {
    /// Open `channel` at `msg` (Discord's "Jump"): now if the channel's
    /// messages are here, else once they've loaded.
    pub(super) fn jump_to(&mut self, channel: Id, msg: Id) {
        let guild = self.store.channels.get(&channel).and_then(|c| c.guild_id);
        self.current_guild = guild;
        self.select_channel(Some(channel));
        if self.store.messages.contains_key(&channel) {
            self.jump_to_message(channel, msg, 0);
        } else {
            self.pending_jump = Some((channel, msg, 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{pager_items, PagerItem};

    /// Pages as Discord's Paginator lists them: 0 for a gap.
    fn list(page: u32, pages: u32) -> Vec<u32> {
        pager_items(page, pages).into_iter().map(|p| if let PagerItem::Page(n) = p { n } else { 0 }).collect()
    }

    #[test]
    fn the_pager_lists_pages_as_discord_web_does() {
        assert_eq!(list(1, 2), [1, 2]);
        assert_eq!(list(2, 5), [1, 2, 3, 4, 5]);
        assert_eq!(list(1, 10), [1, 2, 3, 0, 10]);
        assert_eq!(list(3, 10), [1, 2, 3, 0, 10]);
        assert_eq!(list(4, 10), [1, 0, 4, 0, 10]);
        assert_eq!(list(9, 10), [1, 0, 8, 9, 10]);
        assert_eq!(list(10, 10), [1, 0, 8, 9, 10]);
        assert_eq!(list(400, 400), [1, 0, 398, 399, 400]);
    }
}
