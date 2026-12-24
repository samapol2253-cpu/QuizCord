//! Invite cards under messages and the invite window, as Discord's web app
//! draws them (read 2026-12-11).
//!
//! The cards (chunk 797378, `ch`): "Resolving Invite" and a skeleton while
//! the invite is looked up; a server's invite as Discord's newer card (its
//! colour or banner on top, the icon over its edge, name and tag, who's
//! online, when it started, the description and traits, then Join or Go to
//! Server); voice channels, threads, Hubs, streams and events as the classic
//! card; group DMs and friend links as theirs; "You've been invited, but"
//! for one that has expired or got you banned. A lookup that got no answer
//! shows nothing, as on web.
//!
//! The window (web's invite modal, chunk 799753): the server, who invited
//! you, its counts, "Accept as <you>" and "No Thanks"; Discord's alert for
//! an invite that doesn't work.

use super::chat::UiAction;
use crate::app::RustCord;
use crate::backend::Command;
use crate::features::AddServerRequest;
use crate::invites::{self, Click, Invite, State};
use crate::style::{bold_font, overlay, Theme};
use discord::model::{Id, Message};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Galley, Rect, Rounding, Sense, Stroke, Ui};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;

/// Now, in Unix milliseconds (when a card's lookup failed).
pub fn wall_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Invite codes Discord web shows no card for in a one-to-one DM.
const NO_CARD_IN_DMS: [&str; 4] = ["discord-developers", "discord-testers", "discord-townhall", "discordgameslab"];

/// Discord's green ("active") button: at rest, hovered, pressed.
const GREEN: [Color32; 3] = [Color32::from_rgb(0x00, 0x86, 0x3a), Color32::from_rgb(0x01, 0x70, 0x31), Color32::from_rgb(0x01, 0x5c, 0x29)];
/// --text-status-online and --text-status-offline.
const ONLINE: Color32 = Color32::from_rgb(0x23, 0xa5, 0x5a);
const OFFLINE: Color32 = Color32::from_rgb(0x80, 0x84, 0x8e);

fn text(ui: &Ui, s: impl Into<String>, font: FontId, color: Color32, wrap: f32) -> Arc<Galley> {
    ui.painter().layout(s.into(), font, color, wrap)
}

/// One line, cut with "…" to `width`.
fn line(ui: &Ui, s: impl Into<String>, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(s.into(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.fonts(|f| f.layout_job(job))
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Green,
    Brand,
    Grey,
}

/// Discord's button over `rect`: 8 px corners, a 14 px medium label (three
/// pulsing dots while `busy`).
#[allow(clippy::too_many_arguments)]
fn button(ui: &mut Ui, t: &Theme, rect: Rect, id: egui::Id, label: &str, look: Look, enabled: bool, busy: bool) -> egui::Response {
    let live = enabled && !busy;
    let mut resp = ui.interact(rect, id, if live { Sense::click() } else { Sense::hover() });
    if live {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let state = if !live {
        0
    } else if resp.is_pointer_button_down_on() {
        2
    } else if resp.hovered() {
        1
    } else {
        0
    };
    let (fills, ink) = match look {
        Look::Green => (GREEN, Color32::WHITE),
        Look::Brand => (t.accent_fills(), Color32::WHITE),
        Look::Grey => ([overlay(0.12), t.controls.hover, t.controls.active], t.header_primary),
    };
    let (fill, ink) = if enabled { (fills[state], ink) } else { (fills[0].gamma_multiply(0.5), ink.gamma_multiply(0.5)) };
    let edge = if look == Look::Grey { Stroke::new(1.0_f32, t.controls.border) } else { Stroke::NONE };
    let p = ui.painter();
    p.rect(rect, 8.0, fill, edge);
    if busy {
        let now = ui.input(|i| i.time);
        for k in 0..3 {
            let phase = ((now * 3.0 - k as f64 * 0.4).sin() * 0.5 + 0.5) as f32;
            p.circle_filled(rect.center() + vec2((k as f32 - 1.0) * 8.0, 0.0), 2.5, ink.gamma_multiply(0.3 + 0.7 * phase));
        }
        ui.ctx().request_repaint();
    } else {
        let g = line(ui, label, crate::style::medium(14.0), ink, rect.width() - 16.0);
        p.galley((rect.center() - g.size() / 2.0 - vec2(0.0, 0.5)).round(), g, ink);
    }
    resp
}

/// The width a button needs for `label`.
fn button_width(ui: &Ui, label: &str) -> f32 {
    (text(ui, label, crate::style::medium(14.0), Color32::WHITE, f32::INFINITY).size().x + 32.0).max(60.0)
}

/// A server's icon (or its initials) in a rounded square.
fn guild_icon(ui: &Ui, t: &Theme, rect: Rect, guild: Id, icon: Option<&str>, name: &str, rounding: f32) {
    match icon {
        Some(h) => {
            let ext = if h.starts_with("a_") { "gif" } else { "png" };
            let url = format!("https://cdn.discordapp.com/icons/{guild}/{h}.{ext}?size=128");
            egui::Image::new(super::anim(&url)).rounding(rounding).paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(rect, rounding, t.accent);
            let g = text(ui, super::acronym(name), FontId::proportional((rect.height() * 0.32).max(12.0)), Color32::WHITE, f32::INFINITY);
            ui.painter().with_clip_rect(rect).galley(rect.center() - g.size() / 2.0, g, Color32::WHITE);
        }
    }
}

/// The newer card's banner: Discord's radial gradient of the server's colour
/// (`radial-gradient(105.43% 127.05% at 50.1% 127.05%, lighter 20.65%,
/// colour 85.16%)`), made once per colour.
fn banner_gradient(ctx: &egui::Context, color: Color32) -> egui::TextureHandle {
    let id = egui::Id::new(("invite_banner", color));
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    let (w, h) = (100usize, 24usize);
    let light = color.lerp_to_gamma(Color32::WHITE, 0.3);
    let mut img = egui::ColorImage::new([w, h], color);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let d = (((fx - 0.501) / 1.0543).powi(2) + ((fy - 1.2705) / 1.2705).powi(2)).sqrt();
            let k = ((d - 0.2065) / (0.8516 - 0.2065)).clamp(0.0, 1.0);
            img.pixels[y * w + x] = light.lerp_to_gamma(color, k);
        }
    }
    let tex = ctx.load_texture(format!("invite-banner-{:?}", color.to_array()), img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

/// A card's outline: --background-surface-high, a 1 px --border-subtle edge.
fn card_frame(ui: &Ui, t: &Theme, rect: Rect, rounding: f32) {
    ui.painter().rect(rect, rounding, t.surface_high, Stroke::new(1.0_f32, t.border_subtle));
}

/// The muted line over a card ("You've been invited to join a server").
fn card_header(ui: &Ui, t: &Theme, at: egui::Pos2, s: &str, width: f32, strong: bool) {
    let (font, color) = if strong { (bold_font(14.0), t.interactive_normal) } else { (crate::style::medium(14.0), t.text_muted) };
    let g = line(ui, s, font, color, width);
    ui.painter().galley(at, g, color);
}

/// "N Online  N Members" with Discord's dots.
fn counts(ui: &Ui, at: egui::Pos2, online: u64, members: u64, color: Color32, width: f32) -> f32 {
    let p = ui.painter();
    let mut x = at.x;
    for (dot, s) in [(ONLINE, crate::i18n::trf("{n} Online", &[("n", &super::popups::group_digits(online))])), (OFFLINE, members_text(members))] {
        if x + 12.0 > at.x + width {
            break;
        }
        p.circle_filled(pos2(x + 4.0, at.y + 9.0), 4.0, dot);
        let g = line(ui, s, FontId::proportional(14.0), color, at.x + width - x - 12.0);
        let w = g.size().x;
        p.galley(pos2(x + 12.0, at.y), g, color);
        x += 12.0 + w + 8.0;
    }
    18.0
}

fn members_text(n: u64) -> String {
    crate::i18n::trf("{n} Members", &[("n", &super::popups::group_digits(n))])
}

/// When a server was made, from its ID: "Est. Dec 2016".
fn established(guild: Id) -> String {
    chrono::DateTime::from_timestamp_millis(guild.timestamp_ms() as i64)
        .map(|d| crate::i18n::trf("Est. {date}", &[("date", &crate::dates::format(&d.with_timezone(&chrono::Local), crate::dates::Format::ShortMonthYear))]))
        .unwrap_or_default()
}

/// What Discord's error card and the window say about a join that failed
/// (web's `g3`): a title and a line, by error code.
fn join_error(code: Option<u64>, nitro: bool) -> Option<(String, &'static str)> {
    match code {
        Some(invites::TOO_MANY_USER_GUILDS) => Some((crate::i18n::trf("You are at the {quantity} server limit.", &[("quantity", &if nitro { 200 } else { 100 })]), crate::i18n::tr("You must leave a server first to join."))),
        Some(invites::GUILD_AT_CAPACITY) => Some((crate::i18n::tr("This server is currently full.").to_string(), crate::i18n::tr("Please try again later."))),
        _ => None,
    }
}

impl RustCord {
    /// Each frame: ask for the invites of the open channel's messages (and
    /// the thread's beside it) when they changed, start the lookups Discord
    /// web's pace allows, and open a server joined from an invite once it
    /// arrives.
    pub fn invites_tick(&mut self, ctx: &egui::Context) {
        let channels = (self.current_channel, self.thread_panel);
        let lists = [channels.0, channels.1].into_iter().flatten().filter_map(|c| self.store.messages.get(&c));
        self.invites.watch(channels, lists.flat_map(|cm| cm.list.iter()));
        let (start, wake) = self.invites.resolver.due(Instant::now(), wall_ms());
        for key in start {
            match invites::lookup_path(&key) {
                Some(path) => self.backend.send(Command::LookupInvite { key, path, card: true }),
                None => {
                    self.invites.resolver.answered(&key, &invites::Answer::Failed(String::new()), Instant::now(), wall_ms());
                }
            }
        }
        if let Some(wait) = wake {
            ctx.request_repaint_after(wait);
        }
        // (A server, or a group DM's channel, arrives over the gateway.)
        if let Some((place, channel)) = self.invites.open_when_joined {
            if self.member_of(place) {
                self.invites.open_when_joined = None;
                self.open_invite_place(place, channel);
            } else if self.store.channels.get(&place).is_some_and(|c| c.guild_id.is_none()) {
                self.invites.open_when_joined = None;
                self.current_guild = None;
                self.select_channel(Some(place));
            }
        }
    }

    /// Discord's answer to a lookup.
    pub fn invite_looked_up(&mut self, key: String, answer: invites::Answer) {
        if self.invites.resolver.answered(&key, &answer, Instant::now(), wall_ms()) {
            self.prefs.invite_lookup_failures = self.invites.resolver.failed.clone();
            self.save_prefs();
        }
        if self.invites.click.as_ref().is_some_and(|(k, _)| *k == key) {
            if let Some((key, message)) = self.invites.click.take() {
                self.invite_clicked(key, message, true);
            }
        }
    }

    /// An invite link was clicked (in the text of `message`, when it was in
    /// one): its server when you're in it, else the invite window, as
    /// Discord web's "Markdown Link" handler does.
    pub fn follow_invite(&mut self, key: String, message: Option<Id>) {
        self.invite_clicked(key, message, false);
    }

    fn invite_clicked(&mut self, key: String, message: Option<Id>, looked_up: bool) {
        let store = &self.store;
        let decision = invites::click(
            self.invites.resolver.state(&key),
            looked_up,
            |g| store.guilds.contains_key(&g) && !store.lurking.contains(&g),
            |g, roles| roles.iter().any(|r| !store.my_roles.get(&g).is_some_and(|mine| mine.contains(r))),
            |c| store.channels.contains_key(&c),
        );
        match decision {
            Click::LookUp => {
                self.invites.click = Some((key.clone(), message));
                if self.invites.resolver.start_direct(&key) {
                    match invites::lookup_path(&key) {
                        Some(path) => self.backend.send(Command::LookupInvite { key, path, card: false }),
                        None => self.invites.click = None,
                    }
                }
            }
            Click::GoThere => self.go_to_invite(&key),
            Click::Window => {
                let opened = self.ctx.input(|i| i.time);
                self.invites.window = Some(invites::Window { instance: message.map(|m| invites::instance_id(&key, m)), key, error: None, opened });
            }
            Click::Nothing => {}
        }
    }

    /// Go where an invite leads (Discord's `transitionToInvite`): the channel
    /// or message its link named when you can see it, else its channel, else
    /// its server; a group DM's channel; a friend link's DM.
    pub fn go_to_invite(&mut self, key: &str) {
        let Some(State::Resolved(inv)) = self.invites.resolver.state(key) else { return };
        let (guild, channel) = (inv.guild.as_ref().map(|g| g.id), inv.channel.as_ref().map(|c| c.id));
        let inviter = inv.inviter.as_ref().map(|u| u.id);
        let (_, _, target_channel, target_message) = invites::key_parts(key);
        self.invites.window = None;
        // (Settings' "Join the QuizCord community" goes there too.)
        if self.settings_open {
            self.close_settings(&self.ctx.clone());
        }
        match (guild, channel) {
            (Some(g), _) => {
                let target = target_channel.filter(|c| self.store.can_open_unasked(*c)).map(|c| (c, target_message));
                match target {
                    Some((c, Some(m))) => self.jump_to(c, m),
                    Some((c, None)) => self.open_invite_place(g, Some(c)),
                    None => self.open_invite_place(g, channel),
                }
            }
            (None, Some(c)) if self.store.channels.contains_key(&c) => {
                self.current_guild = None;
                self.select_channel(Some(c));
            }
            (None, None) => {
                if let Some(u) = inviter {
                    self.open_dm_with(u, String::new());
                }
            }
            _ => {}
        }
    }

    /// Open `guild` at `channel` when you can see it, else the server itself.
    fn open_invite_place(&mut self, guild: Id, channel: Option<Id>) {
        if self.settings_open {
            self.close_settings(&self.ctx.clone());
        }
        match channel.filter(|c| self.store.can_open_unasked(*c)) {
            Some(c) => {
                self.current_guild = Some(guild);
                self.select_channel(Some(c));
            }
            None => self.select_guild(Some(guild)),
        }
    }

    /// Join (only ever on a click): from a card under message `from_card`
    /// (message, channel), or from the invite window. Sent the way Discord
    /// web accepts it: the gateway session and the `invite_instance_id` in
    /// the body, where the click came from as `X-Context-Properties`
    /// ("Invite Button Embed" / "Desktop Invite Modal"), in web's order.
    pub(super) fn join_invite(&mut self, key: &str, from_card: Option<(Id, Id)>, instance: Option<String>) {
        let Some(State::Resolved(inv)) = self.invites.resolver.state(key) else { return };
        if self.invites.joining.contains(key) {
            return;
        }
        let event = inv.event.or(invites::key_parts(key).1);
        let mut context: Vec<(String, Value)> = match from_card {
            Some((msg, ch)) => {
                let c = self.store.channels.get(&ch);
                vec![
                    ("location".into(), json!("Invite Button Embed")),
                    ("location_guild_id".into(), c.and_then(|c| c.guild_id).map_or(Value::Null, |g| json!(g.to_string()))),
                    ("location_channel_id".into(), json!(ch.to_string())),
                    ("location_channel_type".into(), c.map_or(Value::Null, |c| json!(c.kind))),
                    ("location_message_id".into(), json!(msg.to_string())),
                ]
            }
            None => {
                let mut c = vec![("location".to_string(), json!("Desktop Invite Modal"))];
                if let Some(g) = &inv.guild {
                    c.push(("location_guild_id".into(), json!(g.id.to_string())));
                }
                if let Some(ch) = &inv.channel {
                    c.push(("location_channel_id".into(), json!(ch.id.to_string())));
                    c.push(("location_channel_type".into(), json!(ch.kind)));
                }
                c
            }
        };
        if let Some(e) = event {
            context.push(("invite_guild_scheduled_event_id".into(), json!(e.to_string())));
        }
        let instance = from_card.map(|(m, _)| invites::instance_id(key, m)).or(instance);
        log::info!("invite: joining from {}", if from_card.is_some() { "a card" } else { "the invite window" });
        self.invites.joining.insert(key.to_string());
        let request = AddServerRequest::Accept { key: key.to_string(), session: self.gateway_session.clone(), instance, context };
        self.backend.send(Command::AddServer { request, captcha: None });
    }

    /// Discord's answer to joining from a card or the window.
    pub fn invite_joined(&mut self, key: &str, result: Result<Id, String>, code: Option<u64>) {
        self.invites.joining.remove(key);
        match result {
            Ok(joined) => {
                log::info!("invite: joined");
                self.gate.joined = Some(joined);
                self.invites.window = None;
                let Some(State::Resolved(inv)) = self.invites.resolver.state(key) else { return };
                match (inv.kind, inv.guild.as_ref().map(|g| g.id), inv.channel.as_ref().map(|c| c.id)) {
                    // A friend link: the card turns to "Send a Message" when
                    // the friendship arrives.
                    (2, _, _) => {}
                    (_, Some(g), c) if self.member_of(g) => self.open_invite_place(g, c),
                    (_, Some(g), c) => self.invites.open_when_joined = Some((g, c)),
                    (_, None, Some(c)) if self.store.channels.contains_key(&c) => self.go_to_invite(key),
                    (_, None, Some(c)) => self.invites.open_when_joined = Some((c, None)),
                    _ => {}
                }
            }
            Err(message) => {
                log::warn!("invite: joining failed: {message}");
                if let Some(w) = self.invites.window.as_mut().filter(|w| w.key == key) {
                    // Web's modal error (`sp`).
                    w.error = Some(match code {
                        Some(invites::TOO_MANY_USER_GUILDS) => crate::i18n::tr("You must leave a server first to join.").to_string(),
                        Some(invites::GUILD_AT_CAPACITY) => crate::i18n::tr("This server is currently full. Please try again later.").to_string(),
                        _ => crate::i18n::tr("Unable to accept invite").to_string(),
                    });
                }
                self.invites.resolver.set_state(key, State::Error { transient: false, code, message });
            }
        }
    }

    /// The cards for a message's invites (`keys`), under its text.
    pub(super) fn invite_cards(&self, ui: &mut Ui, m: &Message, keys: &[String], actions: &mut Vec<UiAction>) {
        let dm = self.store.channels.get(&m.channel_id).is_some_and(|c| c.kind == discord::model::channel_kind::DM);
        for key in keys {
            if dm && NO_CARD_IN_DMS.contains(&invites::base_code(key)) {
                continue;
            }
            let state = self.invites.resolver.state(key);
            if state.is_none() && !self.invites.resolver.pending(key) {
                continue;
            }
            ui.add_space(4.0);
            self.invite_card(ui, m, key, state, actions);
        }
    }

    fn invite_card(&self, ui: &mut Ui, m: &Message, key: &str, state: Option<&State>, actions: &mut Vec<UiAction>) {
        let t = &self.theme;
        let own = Some(m.author.id) == self.store.me_id();
        match state {
            None | Some(State::Resolving) => loading_card(ui, t),
            Some(State::Expired) => invalid_card(ui, t, own, false),
            Some(State::Banned) => invalid_card(ui, t, own, true),
            Some(State::Error { transient: true, .. }) => {}
            Some(State::Error { code, message, .. }) => {
                let nitro = self.store.me.as_ref().and_then(|u| u.premium_type) == Some(2);
                let (title, line) = match join_error(*code, nitro) {
                    Some((title, line)) => (title, line.to_string()),
                    None => (crate::i18n::tr("Invalid Invite").to_string(), message.clone()),
                };
                let header = if own { "You sent an invite, but..." } else { "You received an invite, but..." };
                bad_card(ui, t, crate::i18n::tr(header), &title, &line);
            }
            Some(State::Resolved(inv)) => match inv.kind {
                1 => self.group_dm_card(ui, m, key, inv, own, actions),
                2 => self.friend_card(ui, m, key, inv, actions),
                _ if inv.newer_card() && inv.target_type.is_none() && inv.event.is_none() => self.server_card(ui, m, key, inv, actions),
                _ => self.classic_card(ui, m, key, inv, own, actions),
            },
        }
    }

    /// You're in this server (not just previewing it).
    pub(super) fn member_of(&self, guild: Id) -> bool {
        self.store.guilds.contains_key(&guild) && !self.store.lurking.contains(&guild)
    }

    /// Discord's newer invite card (`guild_invite_v2`): 300 px, 16 px
    /// corners; a 72 px banner, the 64 px icon in a 70 px frame over its
    /// edge; name and tag, who's online, "Est."; the description and traits;
    /// a full-width button.
    fn server_card(&self, ui: &mut Ui, m: &Message, key: &str, inv: &Invite, actions: &mut Vec<UiAction>) {
        let t = &self.theme;
        let Some(p) = inv.card_profile() else { return };
        let w = ui.available_width().min(300.0);
        let inner = w - 32.0;
        let member = self.member_of(p.id);
        let lacks = member && inv.roles.iter().any(|r| !self.store.my_roles.get(&p.id).is_some_and(|mine| mine.contains(r)));
        let features = inv.guild.as_ref().map(|g| g.features.as_slice()).unwrap_or_default();
        let has = |f: &str| features.iter().any(|x| x == f);
        let label = if lacks {
            "Accept"
        } else if member {
            "Go to Server"
        } else if has("MEMBER_VERIFICATION_GATE_ENABLED") && has("MEMBER_VERIFICATION_MANUAL_APPROVAL") {
            "Apply to Join"
        } else {
            "Join"
        };
        // Measured first: the card is painted in one piece.
        let name = line(ui, p.name.clone(), bold_font(16.0), t.header_primary, inner - if p.tag.is_some() { 70.0 } else { 0.0 });
        let description = (!p.description.is_empty()).then(|| text(ui, p.description.clone(), FontId::proportional(14.0), t.header_secondary, inner));
        let traits = trait_rows(ui, t, &p.traits, inner);
        let mut body = 0.0;
        if let Some(d) = &description {
            body += d.size().y;
        }
        if !traits.is_empty() {
            body += if body > 0.0 { 16.0 } else { 0.0 } + traits.len() as f32 * 26.0 + (traits.len() as f32 - 1.0) * 4.0;
        }
        let body_h = if body > 0.0 { body + 16.0 } else { 8.0 };
        let header_h = 20.0 + 4.0 + 18.0 + 2.0 + 18.0;
        let h = 72.0 + 36.0 + 8.0 + header_h + 8.0 + body_h + 32.0 + 16.0;
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        card_frame(ui, t, rect, 16.0);
        // Banner: the server's discovery banner, else its colour.
        let banner = Rect::from_min_size(rect.min, vec2(w, 72.0)).shrink2(vec2(1.0, 0.0)).translate(vec2(0.0, 1.0));
        let top = Rounding { nw: 15.0, ne: 15.0, sw: 0.0, se: 0.0 };
        let brand = p.brand_color().map(|c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)).unwrap_or(t.accent);
        let tex = banner_gradient(ui.ctx(), brand);
        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), banner.size())).rounding(top).paint_at(ui, banner);
        if has("DISCOVERABLE") {
            if let Some(url) = p.banner_url() {
                super::paint_cover(ui, banner, &url, top);
            }
        }
        // Icon: 64 px in a 70 px frame of the card's colour, over the edge.
        let frame = Rect::from_min_size(pos2(rect.left() + 16.0, banner.bottom() - 34.0), vec2(70.0, 70.0));
        ui.painter().rect_filled(frame, 22.0, t.surface_high);
        guild_icon(ui, t, frame.shrink(3.0), p.id, p.icon_hash.as_deref(), &p.name, 20.0);
        // Header.
        let mut y = banner.bottom() + 36.0 + 8.0;
        let x = rect.left() + 16.0;
        let name_w = name.size().x;
        ui.painter().galley(pos2(x, y), name, t.header_primary);
        if let Some(tag) = p.tag.as_deref() {
            super::tag_adopt::tag_chip(ui, ui.painter(), t, pos2(x + name_w + 6.0, y + 2.0), tag, p.badge_url().as_deref(), 14.0, 12.0);
        }
        y += 20.0 + 4.0;
        counts(ui, pos2(x, y), p.online_count, p.member_count, t.header_secondary, inner);
        y += 18.0 + 2.0;
        ui.painter().galley(pos2(x, y), line(ui, established(p.id), FontId::proportional(14.0), t.header_secondary, inner), t.header_secondary);
        y += 18.0 + 8.0;
        // Body.
        if let Some(d) = description {
            let dh = d.size().y;
            ui.painter().galley(pos2(x, y), d, t.header_secondary);
            y += dh + 16.0;
        }
        for row in &traits {
            let mut cx = x;
            for (tr, cw) in row {
                let chip = Rect::from_min_size(pos2(cx, y), vec2(*cw, 26.0));
                ui.painter().rect_stroke(chip.shrink(0.5), 13.0, Stroke::new(1.0_f32, t.border_subtle));
                let mut tx = chip.left() + 8.0;
                if let Some(u) = super::emoji_image(tr.emoji_id, tr.emoji_name.as_deref(), tr.emoji_animated) {
                    egui::Image::new(u).paint_at(ui, Rect::from_min_size(pos2(tx, chip.top() + 5.0), vec2(16.0, 16.0)));
                    tx += 20.0;
                }
                let g = line(ui, tr.label.clone(), FontId::proportional(14.0), t.text_normal, chip.right() - 8.0 - tx);
                ui.painter().galley(pos2(tx, chip.center().y - g.size().y / 2.0), g, t.text_normal);
                cx += cw + 4.0;
            }
            y += 30.0;
        }
        // The button.
        let b = Rect::from_min_size(pos2(x, rect.bottom() - 16.0 - 32.0), vec2(inner, 32.0));
        let busy = self.invites.joining.contains(key);
        if button(ui, t, b, egui::Id::new(("invite_card_button", m.id, key)), crate::i18n::tr(label), Look::Green, true, busy).clicked() {
            actions.push(if member && !lacks { UiAction::InviteGo(key.to_string()) } else { UiAction::InviteJoin { key: key.to_string(), msg: m.id, channel: m.channel_id } });
        }
    }

    /// Discord's classic invite card: who it's for over a row of the
    /// server's icon, name and counts (or channel) and Join / Joined; voice
    /// channels and threads with "Join Voice" across the bottom.
    fn classic_card(&self, ui: &mut Ui, m: &Message, key: &str, inv: &Invite, own: bool, actions: &mut Vec<UiAction>) {
        let t = &self.theme;
        let Some(g) = inv.guild.as_ref() else { return };
        let w = ui.available_width().min(432.0);
        let member = self.member_of(g.id);
        let kind = inv.channel.as_ref().map_or(0, |c| c.kind);
        let voice = matches!(kind, 2 | 13 | 10 | 11 | 12);
        let stage = kind == 13;
        let hub = g.features.iter().any(|f| f == "HUB");
        let stream = inv.target_type == Some(1);
        let header = match (voice, own) {
            (true, true) if stream => "You sent an invite to watch a stream",
            (true, true) if stage => "You sent an invite to join a stage channel",
            (true, true) => "You sent an invite to join a voice channel",
            (true, false) if stream => "You've been invited to watch a stream",
            (true, false) if stage => "You've been invited to join a stage channel",
            (true, false) => "You've been invited to join a voice channel",
            (false, true) if hub => "You sent an invite to join a Hub",
            (false, false) if hub => "You've been invited to join a Hub",
            (false, true) => "You sent an invite to join a server",
            (false, false) => "You've been invited to join a server",
        };
        let label = if voice {
            if stage { "Join Stage" } else { "Join Voice" }
        } else if member {
            "Joined"
        } else {
            "Join"
        };
        let bw = button_width(ui, crate::i18n::tr(label));
        let h = 16.0 + 18.0 + 12.0 + 56.0 + if voice { 16.0 + 40.0 } else { 0.0 } + 16.0;
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        card_frame(ui, t, rect, 8.0);
        let x = rect.left() + 16.0;
        card_header(ui, t, pos2(x, rect.top() + 16.0), crate::i18n::tr(header), w - 32.0, true);
        let row = rect.top() + 16.0 + 18.0 + 12.0;
        guild_icon(ui, t, Rect::from_min_size(pos2(x, row), vec2(56.0, 56.0)), g.id, g.icon.as_deref(), &g.name, 16.0);
        let info_x = x + 56.0 + 16.0;
        let info_w = rect.right() - 16.0 - info_x - if voice { 0.0 } else { bw + 16.0 };
        let (title, detail_channel) = match (&inv.channel, voice) {
            (Some(c), true) => (c.name.clone().unwrap_or_default(), Some(crate::i18n::trf("in {guildName}", &[("guildName", &g.name)]))),
            _ => (g.name.clone(), None),
        };
        ui.painter().galley(pos2(info_x, row + 8.0), line(ui, title, bold_font(16.0), t.header_primary, info_w), t.header_primary);
        let detail_y = row + 8.0 + 22.0;
        match detail_channel {
            Some(s) => {
                ui.painter().galley(pos2(info_x, detail_y), line(ui, s, FontId::proportional(14.0), t.interactive_normal, info_w), t.interactive_normal);
            }
            None if inv.members.unwrap_or(0) >= 5 || inv.online.unwrap_or(0) > 0 => {
                counts(ui, pos2(info_x, detail_y), inv.online.unwrap_or(0), inv.members.unwrap_or(0), t.interactive_normal, info_w);
            }
            None => {
                if let Some(c) = &inv.channel {
                    let s = format!("# {}", c.name.clone().unwrap_or_default());
                    ui.painter().galley(pos2(info_x, detail_y), line(ui, s, FontId::proportional(14.0), t.interactive_normal, info_w), t.interactive_normal);
                }
            }
        }
        let b = if voice {
            Rect::from_min_size(pos2(x, rect.bottom() - 16.0 - 40.0), vec2(w - 32.0, 40.0))
        } else {
            Rect::from_min_size(pos2(rect.right() - 16.0 - bw, row + 8.0), vec2(bw, 40.0))
        };
        let busy = self.invites.joining.contains(key);
        if button(ui, t, b, egui::Id::new(("invite_card_button", m.id, key)), crate::i18n::tr(label), Look::Green, true, busy).clicked() {
            actions.push(if member { UiAction::InviteGo(key.to_string()) } else { UiAction::InviteJoin { key: key.to_string(), msg: m.id, channel: m.channel_id } });
        }
    }

    /// A group DM's invite card: the group (its picture when it has one),
    /// how many are in it, and "Join Group DM" (or "Joined").
    fn group_dm_card(&self, ui: &mut Ui, m: &Message, key: &str, inv: &Invite, own: bool, actions: &mut Vec<UiAction>) {
        let t = &self.theme;
        let Some(c) = inv.channel.as_ref() else { return };
        let w = ui.available_width().min(432.0);
        let joined = self.store.channels.contains_key(&c.id);
        let names: Vec<&str> = c.recipients.iter().map(String::as_str).collect();
        let title = match (c.name.as_deref(), names.as_slice()) {
            (Some(n), _) => n.to_string(),
            (None, []) => crate::i18n::tr("Unnamed").to_string(),
            (None, [a]) => a.to_string(),
            (None, [a, b]) => crate::i18n::trf("{first}, {second}", &[("first", a), ("second", b)]),
            (None, [a, b, ..]) => crate::i18n::trf("{first}, {second} and others", &[("first", a), ("second", b)]),
        };
        let h = 16.0 + 18.0 + 12.0 + 48.0 + 16.0 + 40.0 + 16.0;
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        card_frame(ui, t, rect, 8.0);
        let x = rect.left() + 16.0;
        card_header(ui, t, pos2(x, rect.top() + 16.0), crate::i18n::tr(if own { "You sent an invite to" } else { "You've been invited to" }), w - 32.0, false);
        let row = rect.top() + 16.0 + 18.0 + 12.0;
        let mut info_x = x;
        if let Some(icon) = &c.icon {
            let url = format!("https://cdn.discordapp.com/channel-icons/{}/{icon}.png?size=96", c.id);
            super::paint_avatar(ui, Rect::from_min_size(pos2(x, row), vec2(48.0, 48.0)), Some(url), &title);
            info_x += 48.0 + 16.0;
        }
        let info_w = rect.right() - 16.0 - info_x;
        ui.painter().galley(pos2(info_x, row + 4.0), line(ui, title, crate::style::medium(16.0), t.header_primary, info_w), t.header_primary);
        let n = inv.members.unwrap_or(c.recipients.len() as u64);
        ui.painter().galley(pos2(info_x, row + 26.0), line(ui, members_text(n), crate::style::medium(14.0), t.text_muted, info_w), t.text_muted);
        let b = Rect::from_min_size(pos2(x, rect.bottom() - 16.0 - 40.0), vec2(w - 32.0, 40.0));
        let (label, look) = if joined { ("Joined", Look::Grey) } else { ("Join Group DM", Look::Green) };
        let busy = self.invites.joining.contains(key);
        if button(ui, t, b, egui::Id::new(("invite_card_button", m.id, key)), crate::i18n::tr(label), look, true, busy).clicked() {
            actions.push(if joined { UiAction::InviteGo(key.to_string()) } else { UiAction::InviteJoin { key: key.to_string(), msg: m.id, channel: m.channel_id } });
        }
    }

    /// A friend link's card: who it's from and "Add Friend" (or "Send a
    /// Message" when you're friends already).
    fn friend_card(&self, ui: &mut Ui, m: &Message, key: &str, inv: &Invite, actions: &mut Vec<UiAction>) {
        let t = &self.theme;
        let Some(u) = inv.inviter.as_ref() else { return };
        // (Web's header says "You sent" when the link is yours.)
        let own = Some(u.id) == self.store.me_id();
        let friends = self.store.relationships.get(&u.id).is_some_and(|r| r.kind == 1);
        let w = ui.available_width().min(432.0);
        let (label, look, enabled) = if friends {
            ("Send a Message", Look::Grey, true)
        } else if own {
            ("Add Friend", Look::Grey, false)
        } else {
            ("Add Friend", Look::Green, true)
        };
        let bw = button_width(ui, crate::i18n::tr(label));
        let h = 16.0 + 18.0 + 12.0 + 56.0 + 16.0;
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        card_frame(ui, t, rect, 8.0);
        let x = rect.left() + 16.0;
        card_header(ui, t, pos2(x, rect.top() + 16.0), crate::i18n::tr(if own { "You sent a friend link" } else { "You've got a friend link" }), w - 32.0, true);
        let row = rect.top() + 16.0 + 18.0 + 12.0;
        super::paint_avatar(ui, Rect::from_min_size(pos2(x, row), vec2(56.0, 56.0)), Some(u.avatar_or_default(128)), &u.username);
        let info_x = x + 56.0 + 16.0;
        let info_w = rect.right() - 16.0 - bw - 16.0 - info_x;
        ui.painter().galley(pos2(info_x, row + 8.0), line(ui, u.display_name().to_string(), bold_font(16.0), t.header_primary, info_w), t.header_primary);
        ui.painter().galley(pos2(info_x, row + 30.0), line(ui, u.username.clone(), FontId::proportional(14.0), t.interactive_normal, info_w), t.interactive_normal);
        let b = Rect::from_min_size(pos2(rect.right() - 16.0 - bw, row + 8.0), vec2(bw, 40.0));
        let busy = self.invites.joining.contains(key);
        if button(ui, t, b, egui::Id::new(("invite_card_button", m.id, key)), crate::i18n::tr(label), look, enabled, busy).clicked() {
            actions.push(if friends { UiAction::InviteGo(key.to_string()) } else { UiAction::InviteJoin { key: key.to_string(), msg: m.id, channel: m.channel_id } });
        }
    }

    /// The invite window (Discord's invite modal), while open.
    pub fn invite_window_ui(&mut self, ctx: &egui::Context) {
        let Some(win) = self.invites.window.clone() else { return };
        let t = self.theme.clone();
        let screen = ctx.screen_rect();
        let state = self.invites.resolver.state(&win.key).cloned();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut accept = false;
        // Faded in, as Discord's modals open.
        let age = ctx.input(|i| i.time) - win.opened;
        let fade = (age / 0.15).clamp(0.0, 1.0) as f32;
        if fade < 1.0 {
            ctx.request_repaint();
        }
        // (Over Settings too: About's community button opens it there.)
        let backdrop = egui::Area::new(egui::Id::new("invite_window_dim")).order(egui::Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
            ui.set_opacity(fade);
            let (_, r) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(178));
            r.clicked()
        });
        let body = egui::Area::new(egui::Id::new("invite_window")).order(egui::Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.ctx().move_to_top(ui.layer_id());
            ui.set_opacity(fade);
            match &state {
                Some(State::Resolved(inv)) => {
                    let r = self.invite_window_body(ui, &t, &win, inv);
                    accept = r.0;
                    close |= r.1;
                }
                Some(State::Resolving) | None => {
                    egui::Frame::none().fill(t.surface_high).rounding(12.0).stroke(Stroke::new(1.0_f32, super::modal_border(&t))).show(ui, |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(400.0, 200.0), Sense::hover());
                        egui::Spinner::new().size(32.0).paint_at(ui, Rect::from_center_size(rect.center(), vec2(32.0, 32.0)));
                    });
                }
                Some(other) => {
                    // Discord's alert for an invite that doesn't work (or
                    // that couldn't be accepted).
                    let transient = matches!(other, State::Error { transient: true, .. });
                    let (title, line_text) = match &win.error {
                        Some(e) => (crate::i18n::tr("Whoops..."), e.as_str()),
                        None if transient => (crate::i18n::tr("Whoops..."), crate::i18n::tr("An error occurred, please try again.")),
                        None => (crate::i18n::tr("The invite link is invalid or has expired."), crate::i18n::tr("Try using a different link to join this server.")),
                    };
                    egui::Frame::none().fill(t.surface_high).rounding(12.0).stroke(Stroke::new(1.0_f32, super::modal_border(&t))).inner_margin(24.0).show(ui, |ui| {
                        ui.set_width(352.0);
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.label(egui::RichText::new(title).font(bold_font(20.0)).color(t.header_primary));
                        ui.label(egui::RichText::new(line_text).size(16.0).color(t.text_normal));
                        ui.add_space(16.0);
                        let (b, _) = ui.allocate_exact_size(vec2(352.0, 40.0), Sense::hover());
                        close |= button(ui, &t, b, egui::Id::new("invite_window_got_it"), crate::i18n::tr("Got it"), Look::Brand, true, false).clicked();
                    });
                }
            }
        });
        // (A click on the backdrop, not on the window.)
        let outside = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !body.response.rect.contains(p));
        // (Not the click that opened it.)
        close |= backdrop.inner && outside && age > 0.2;
        if accept {
            self.join_invite(&win.key, None, win.instance.clone());
        } else if close && !self.invites.joining.contains(&win.key) {
            self.invites.window = None;
        }
    }

    /// The window for an invite that works: the server (or group, or
    /// friend), who invited you, the counts, "Accept as <you>", "No Thanks".
    /// (accept, close)
    fn invite_window_body(&self, ui: &mut Ui, t: &Theme, win: &invites::Window, inv: &Invite) -> (bool, bool) {
        let (mut accept, mut close) = (false, false);
        let splash = inv.guild.as_ref().and_then(|g| g.splash.as_ref().map(|s| format!("https://cdn.discordapp.com/splashes/{}/{s}.jpg?size=1024", g.id)));
        let content_w = 400.0;
        let busy = self.invites.joining.contains(&win.key);
        let me = self.store.me.clone();
        let nitro = me.as_ref().and_then(|u| u.premium_type) == Some(2);
        let joined = self.store.guilds.keys().filter(|g| !self.store.lurking.contains(g)).count();
        let cap = if nitro { 200 } else { 100 };
        let at_cap = inv.guild.is_some() && joined >= cap;
        egui::Frame::none().fill(t.surface_high).rounding(12.0).stroke(Stroke::new(1.0_f32, super::modal_border(t))).shadow(egui::epaint::Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(61) }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let (col, _) = ui.allocate_exact_size(vec2(content_w, 340.0), Sense::hover());
                let p = ui.painter().clone();
                let cx = col.center().x;
                let mut y = col.top() + 48.0;
                // Who invited you, or the server's icon.
                let inviter = inv.inviter.as_ref();
                let small_server = inv.guild.as_ref().is_some_and(|g| inv.members.unwrap_or(0) <= 100 && !g.features.iter().any(|f| f == "COMMUNITY"));
                match (&inv.guild, inviter) {
                    (Some(_), Some(u)) if small_server => {
                        super::paint_avatar(ui, Rect::from_center_size(pos2(cx, y + 40.0), vec2(80.0, 80.0)), Some(u.avatar_or_default(128)), &u.username);
                        y += 80.0 + 8.0;
                    }
                    (Some(g), _) => {
                        guild_icon(ui, t, Rect::from_center_size(pos2(cx, y + 32.0), vec2(64.0, 64.0)), g.id, g.icon.as_deref(), &g.name, 20.0);
                        y += 64.0 + 8.0;
                    }
                    (None, Some(u)) => {
                        super::paint_avatar(ui, Rect::from_center_size(pos2(cx, y + 40.0), vec2(80.0, 80.0)), Some(u.avatar_or_default(128)), &u.username);
                        y += 80.0 + 8.0;
                    }
                    (None, None) => {}
                }
                let inviter_name = inviter.map(|u| u.display_name().to_string());
                let (subtitle, title) = match (&inv.guild, &inv.channel, inv.kind) {
                    (Some(g), _, _) => (
                        match &inviter_name {
                            Some(n) => crate::i18n::trf("{username} invited you to join", &[("username", n)]),
                            None => crate::i18n::tr("You've been invited to join").to_string(),
                        },
                        g.name.clone(),
                    ),
                    (None, Some(c), 1) => match (c.name.as_deref(), &inviter_name) {
                        (Some(n), Some(u)) if !n.is_empty() => (crate::i18n::trf("{username} invited you to join", &[("username", u)]), n.to_string()),
                        _ => (crate::i18n::tr("You've been invited to join a group DM by").to_string(), inviter_name.clone().unwrap_or_default()),
                    },
                    _ => (String::new(), crate::i18n::trf("{username} invited you to chat", &[("username", &inviter_name.clone().unwrap_or_default())])),
                };
                let (subtitle, title) = match &win.error {
                    Some(e) => (crate::i18n::tr("Whoops...").to_string(), e.clone()),
                    None => (subtitle, title),
                };
                if !subtitle.is_empty() {
                    let g = text(ui, subtitle, FontId::proportional(16.0), t.text_normal, content_w - 48.0);
                    p.galley(pos2(cx - g.size().x / 2.0, y), g.clone(), t.text_normal);
                    y += g.size().y + 8.0;
                }
                let g = text(ui, title, bold_font(24.0), t.header_primary, content_w - 48.0);
                // A small server icon before the name when the inviter is shown big.
                let with_icon = small_server && inviter.is_some() && win.error.is_none();
                let tw = g.size().x + if with_icon { 30.0 } else { 0.0 };
                let mut tx = cx - tw / 2.0;
                if let (true, Some(gu)) = (with_icon, &inv.guild) {
                    guild_icon(ui, t, Rect::from_min_size(pos2(tx, y + (g.size().y - 24.0) / 2.0), vec2(24.0, 24.0)), gu.id, gu.icon.as_deref(), &gu.name, 8.0);
                    tx += 30.0;
                }
                let th = g.size().y;
                p.galley(pos2(tx, y), g, t.header_primary);
                y += th + 8.0;
                if inv.guild.is_some() && win.error.is_none() {
                    let (on, all) = (inv.online.unwrap_or(0), inv.members.unwrap_or(0));
                    let on_s = crate::i18n::trf("{n} Online", &[("n", &super::popups::group_digits(on))]);
                    let wide = text(ui, on_s, FontId::proportional(14.0), t.header_secondary, f32::INFINITY).size().x + 12.0 + 8.0 + text(ui, members_text(all), FontId::proportional(14.0), t.header_secondary, f32::INFINITY).size().x + 12.0;
                    counts(ui, pos2(cx - wide / 2.0, y), on, all, t.header_secondary, wide + 4.0);
                }
                if inv.kind == 2 && win.error.is_none() {
                    if let Some(n) = &inviter_name {
                        let s = crate::i18n::trf("Accepting this invite will add {username} as your friend on Discord.", &[("username", n)]);
                        let g = text(ui, s, FontId::proportional(14.0), t.text_muted, content_w - 48.0);
                        p.galley(pos2(cx - g.size().x / 2.0, y), g, t.text_muted);
                    }
                }
                // Accept, then No Thanks.
                let b = Rect::from_min_size(pos2(col.left() + 24.0, col.bottom() - 24.0 - 32.0 - 8.0 - 40.0), vec2(content_w - 48.0, 40.0));
                let name = me.as_ref().map(|u| u.display_name().to_string()).unwrap_or_default();
                if at_cap {
                    let label = if cap == 100 { crate::i18n::tr("You are at the 100 server limit").to_string() } else { crate::i18n::trf("You are at the {quantity} server limit.", &[("quantity", &cap)]) };
                    button(ui, t, b, egui::Id::new("invite_window_accept"), &label, Look::Brand, false, false);
                } else if inv.guild.is_some() {
                    // "Accept as <avatar> <name>"
                    let resp = button(ui, t, b, egui::Id::new("invite_window_accept"), "", Look::Brand, true, busy);
                    if !busy {
                        let label = crate::i18n::tr("Accept as <usernameHook></usernameHook>");
                        let (before, after) = label.split_once("<usernameHook></usernameHook>").unwrap_or((label, ""));
                        let font = crate::style::medium(14.0);
                        let g1 = text(ui, before.trim_end(), font.clone(), Color32::WHITE, f32::INFINITY);
                        let g2 = text(ui, name.clone(), font.clone(), Color32::WHITE, f32::INFINITY);
                        let g3 = text(ui, after.trim_start(), font, Color32::WHITE, f32::INFINITY);
                        let total = g1.size().x + 4.0 + 16.0 + 4.0 + g2.size().x + if g3.size().x > 0.0 { 4.0 + g3.size().x } else { 0.0 };
                        let mut bx = b.center().x - total / 2.0;
                        let by = b.center().y;
                        let (w1, w2) = (g1.size().x, g2.size().x);
                        p.galley(pos2(bx, by - g1.size().y / 2.0), g1, Color32::WHITE);
                        bx += w1 + 4.0;
                        let url = me.as_ref().map(|u| u.avatar_or_default(32));
                        super::paint_avatar(ui, Rect::from_min_size(pos2(bx, by - 8.0), vec2(16.0, 16.0)), url, &name);
                        bx += 16.0 + 4.0;
                        p.galley(pos2(bx, by - g2.size().y / 2.0), g2, Color32::WHITE);
                        bx += w2 + 4.0;
                        p.galley(pos2(bx, by - g3.size().y / 2.0), g3, Color32::WHITE);
                    }
                    accept = resp.clicked();
                } else {
                    accept = button(ui, t, b, egui::Id::new("invite_window_accept"), crate::i18n::tr("Accept Invite"), Look::Brand, true, busy).clicked();
                }
                let no = Rect::from_min_size(pos2(col.left() + 24.0, b.bottom() + 8.0), vec2(content_w - 48.0, 32.0));
                let r = ui.interact(no, egui::Id::new("invite_window_no_thanks"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let ink = if r.hovered() { t.header_primary } else { t.text_muted };
                let g = text(ui, crate::i18n::tr("No Thanks"), crate::style::medium(14.0), ink, f32::INFINITY);
                p.galley(no.center() - g.size() / 2.0, g, ink);
                close = r.clicked();
                // The server's splash beside it, as Discord's wide window has.
                if let Some(url) = &splash {
                    let (s, _) = ui.allocate_exact_size(vec2(520.0, 340.0), Sense::hover());
                    super::paint_cover(ui, s, url, Rounding { nw: 0.0, ne: 12.0, sw: 0.0, se: 12.0 });
                }
            });
        });
        (accept, close)
    }
}

/// Discord's traits as chips, laid out in at most two rows of `width`:
/// each (trait, chip width).
fn trait_rows<'a>(ui: &Ui, t: &Theme, traits: &'a [discord::model::GuildTrait], width: f32) -> Vec<Vec<(&'a discord::model::GuildTrait, f32)>> {
    let mut rows: Vec<Vec<(&discord::model::GuildTrait, f32)>> = Vec::new();
    let mut x = 0.0;
    for tr in traits {
        let has_emoji = tr.emoji_id.is_some() || tr.emoji_name.is_some();
        let cw = (text(ui, tr.label.clone(), FontId::proportional(14.0), t.text_normal, f32::INFINITY).size().x + 16.0 + if has_emoji { 20.0 } else { 0.0 }).min(width);
        if rows.is_empty() || x + cw > width {
            if rows.len() == 2 {
                break;
            }
            rows.push(Vec::new());
            x = 0.0;
        }
        if let Some(row) = rows.last_mut() {
            row.push((tr, cw));
        }
        x += cw + 4.0;
    }
    rows
}

/// "Resolving Invite" over Discord's skeleton (a 50 px icon and two lines,
/// a 66 × 38 button).
fn loading_card(ui: &mut Ui, t: &Theme) {
    let w = ui.available_width().min(432.0);
    let h = 16.0 + 18.0 + 12.0 + 50.0 + 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    card_frame(ui, t, rect, 8.0);
    let x = rect.left() + 16.0;
    card_header(ui, t, pos2(x, rect.top() + 16.0), crate::i18n::tr("Resolving Invite"), w - 32.0, true);
    let row = rect.top() + 16.0 + 18.0 + 12.0;
    let fill = overlay(0.16);
    ui.painter().rect_filled(Rect::from_min_size(pos2(x, row), vec2(50.0, 50.0)), 15.0, fill);
    let bars = (w - 32.0 - 66.0 - 16.0 - 66.0).clamp(40.0, 193.0);
    ui.painter().rect_filled(Rect::from_min_size(pos2(x + 66.0, row + 9.0), vec2(bars, 14.0)), 7.0, fill);
    ui.painter().rect_filled(Rect::from_min_size(pos2(x + 66.0, row + 31.0), vec2(bars * 0.6, 10.0)), 5.0, fill);
    ui.painter().rect_filled(Rect::from_min_size(pos2(rect.right() - 16.0 - 66.0, row + 6.0), vec2(66.0, 38.0)), 8.0, fill);
}

/// Discord's card for an invite that has expired or that you're banned from.
fn invalid_card(ui: &mut Ui, t: &Theme, own: bool, banned: bool) {
    let header = if own { "You sent an invite, but" } else { "You've been invited, but" };
    let detail = if banned {
        "Uh-oh. Looks like you've been banned."
    } else if own {
        "Try sending a new invite"
    } else {
        "Ask for a new invite"
    };
    bad_card(ui, t, crate::i18n::tr(header), crate::i18n::tr("Invalid Invite"), crate::i18n::tr(detail));
}

/// The red card: a header, the 48 px red icon, a red title and a muted line.
fn bad_card(ui: &mut Ui, t: &Theme, header: &str, title: &str, detail: &str) {
    let w = ui.available_width().min(432.0);
    let info_w = w - 32.0 - 48.0 - 16.0;
    let detail_g = text(ui, detail, FontId::proportional(14.0), t.text_muted, info_w);
    let body = (22.0 + detail_g.size().y).max(48.0);
    let h = 16.0 + 18.0 + 12.0 + body + 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    card_frame(ui, t, rect, 8.0);
    let x = rect.left() + 16.0;
    card_header(ui, t, pos2(x, rect.top() + 16.0), header, w - 32.0, false);
    let row = rect.top() + 16.0 + 18.0 + 12.0;
    let icon = Rect::from_min_size(pos2(x, row), vec2(48.0, 48.0));
    let red = t.danger;
    ui.painter().rect(icon, 12.0, red.gamma_multiply(0.12), Stroke::new(1.0_f32, red.gamma_multiply(0.12)));
    ui.painter().text(icon.center(), Align2::CENTER_CENTER, crate::style::icon::CLOSE, crate::style::icon_font(22.0), red);
    let info_x = x + 48.0 + 16.0;
    let ty = row + (body - 22.0 - detail_g.size().y) / 2.0;
    ui.painter().galley(pos2(info_x, ty), line(ui, title, crate::style::medium(16.0), red, info_w), red);
    ui.painter().galley(pos2(info_x, ty + 22.0), detail_g, t.text_muted);
}
