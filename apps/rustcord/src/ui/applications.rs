//! Applications to join servers you aren't in yet, as Discord web shows
//! them: the server rail's Pending Applications folder (an hourglass) with
//! those servers, their right-click menu, the "Your application is
//! pending!" coachmark after sending one, and in place of a server's
//! channels its application's page: awaiting review (Withdraw), denied (the
//! reason, Reapply, Withdraw) or not sent yet (Open Application, Discard
//! Application).

use super::button::{Alert, Button, Size};
use super::guild_menu::{draw_menu, item, Row};
use crate::app::RustCord;
use crate::style::{bold_font, icon, icon_font, Theme};
use discord::model::Id;
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align2, Color32, FontId, Galley, Pos2, Rect, Sense, Shape, Stroke, TextFormat, Ui};
use std::sync::Arc;
use std::time::Instant;

/// /users/@me/join-request-guilds, asked once a session (when the folder
/// opens or a page needs a name), as Discord web does.
const FETCH: &str = "applications:guilds";
/// The page's card: Discord's 400 px at most, 24 px padding.
const CARD_MAX: f32 = 400.0;
const PAD: f32 = 24.0;
/// Discord's --primary-800, the shade over a server's splash.
const PRIMARY_800: Color32 = Color32::from_rgb(18, 18, 20);
/// Discord's --red-400 behind the rail's "denied" mark.
pub(super) const RED_400: Color32 = Color32::from_rgb(218, 55, 60);

#[derive(Default)]
pub struct ApplicationsUi {
    /// The rail's folder is open.
    pub open: bool,
    /// The server whose page opened the folder by itself (once per visit).
    opened_for: Option<Id>,
    /// The page drawn last frame was this server's: it goes when you're
    /// let in (to the channels) or the application goes (Home).
    shown: Option<Id>,
    /// "Your application is pending!" beside the folder, from that moment.
    pub coachmark: Option<(Id, Instant)>,
    /// Where the folder's hourglass is this frame (the coachmark points at it).
    pub(super) folder: Option<Rect>,
    /// A pending server's right-click menu: where, and the frame it opened.
    pub(super) menu: Option<(Id, Pos2, u64)>,
    /// "Are you sure?" before withdrawing or discarding.
    confirm: Option<(Id, Confirm)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Withdraw,
    Discard,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Reapply,
    Withdraw,
    Discard,
    CopyId,
}

impl RustCord {
    /// The server open now when it's one you applied to and aren't in.
    pub(super) fn application_guild(&self) -> Option<Id> {
        self.current_guild.filter(|g| *g != crate::app::FAVORITES && !self.store.guilds.contains_key(g) && self.store.join_requests.contains_key(g))
    }

    /// Once a frame, before the rail: the fetched servers, the folder
    /// opening for an application's page, and leaving a page whose
    /// application is over.
    pub(super) fn applications_tick(&mut self) {
        if let Some(answer) = self.api_take(FETCH) {
            match answer {
                Ok(v) => {
                    for g in v.as_array().into_iter().flatten() {
                        self.store.join_request_guild_update(g);
                    }
                }
                Err(e) => log::warn!("applications: the servers didn't load: {e}"),
            }
            self.store.join_request_guilds_fetched = true;
        }
        if let Some(g) = self.applications.shown.filter(|g| self.current_guild == Some(*g)) {
            if self.store.guilds.contains_key(&g) {
                // Let in: its channels, as Discord web moves on.
                self.applications.shown = None;
                self.select_guild(Some(g));
            } else if !self.store.join_requests.contains_key(&g) {
                // Withdrawn (here or elsewhere): Home.
                self.applications.shown = None;
                self.select_guild(None);
            }
        }
        let page = self.application_guild();
        if page.is_some() && self.applications.opened_for != page {
            self.applications.open = true;
        }
        self.applications.opened_for = page;
        if (self.applications.open || page.is_some()) && !self.store.join_request_guilds_fetched && !self.store.join_requests.is_empty() {
            self.api_get_once(FETCH, "/users/@me/join-request-guilds");
        }
        self.applications.folder = None;
    }

    /// The page in place of an application's server: its splash (or
    /// Discord's dark gradient) and the card for where the application is.
    pub(super) fn application_page_ui(&mut self, ui: &mut Ui, g: Id) {
        self.applications.shown = Some(g);
        let t = self.theme.clone();
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let joined = self.store.join_request_guilds.get(&g).cloned();
        // (Over the rail's colour, so the content frame's round corner shows.)
        super::paint_theme_surface(ui.ctx(), &painter, rect, 0.0, super::surface::FRAME, &t);
        painter.rect_filled(rect, egui::Rounding { nw: 8.0, ..Default::default() }, t.surface_high);
        match joined.as_ref().and_then(|j| j.splash.clone()) {
            Some(hash) => {
                let size = super::cdn_size(rect.width() * ui.ctx().pixels_per_point());
                let url = format!("https://cdn.discordapp.com/splashes/{g}/{hash}.jpg?size={size}");
                super::paint_cover(ui, rect, &url, egui::Rounding { nw: 8.0, ..Default::default() });
                // Discord's two shades: the picture's own colour, then its dark one.
                if let Some([r, g, b]) = crate::palette::get(&url) {
                    vertical(&painter, rect, Color32::from_rgba_unmultiplied(r, g, b, 41), Color32::from_rgb(r, g, b));
                }
                vertical(&painter, rect, Color32::from_rgba_unmultiplied(18, 18, 20, 128), PRIMARY_800);
            }
            // linear-gradient(112deg, base-lower, base-lowest).
            None => angled(&painter, rect, 112.0, t.bg_primary, t.bg_tertiary),
        }
        // The shades are square: the frame's colour back outside the round corner.
        let frame = super::theme_surface_color(ui.ctx(), rect.min, super::surface::FRAME, &t, t.bg_tertiary);
        corner_mask(&painter, rect.min, 8.0, frame);
        let Some(request) = self.store.join_requests.get(&g).cloned() else { return };
        let name = joined.as_ref().map(|j| j.name.clone()).filter(|n| !n.is_empty());
        let can_reapply = joined.as_ref().is_some_and(|j| j.has_feature("MEMBER_VERIFICATION_MANUAL_APPROVAL"));
        let named = |key: &str, unnamed: &str| match &name {
            Some(n) => crate::i18n::trf(key, &[("guildName", n)]),
            None => crate::i18n::tr(unnamed).to_string(),
        };
        let (glyph, title, body) = match request.status.as_str() {
            "SUBMITTED" => (icon::HOURGLASS, named("Your application to join {guildName} is awaiting review!", "Your application to join the server is awaiting review."), Some(crate::i18n::tr("You'll get notified when there's an update.").to_string())),
            "REJECTED" => (
                icon::X_SMALL_BOLD,
                named("Your application to join {guildName} has been denied.", "Your application to join the server has been denied."),
                request.rejection_reason.clone().map(|r| format!("{} {r}", crate::i18n::tr("Reason:"))),
            ),
            _ => (icon::LIST_VIEW, named("Submit your application to join {guildName}.", "Submit your application to join the server."), None),
        };
        // The buttons: (label, look, what it does), in a row when denied.
        let buttons: Vec<(&str, Button, Act)> = match request.status.as_str() {
            "SUBMITTED" => vec![("withdraw", Button::critical("Withdraw"), Act::Withdraw)],
            "REJECTED" => {
                let mut b = Vec::new();
                if can_reapply {
                    b.push(("reapply", Button::secondary("Reapply").loading(self.gate_busy(g, "reset")), Act::Reapply));
                }
                // (Without Reapply nothing is lost: no question first.)
                b.push(("withdraw", Button::critical("Withdraw"), if can_reapply { Act::Withdraw } else { Act::Discard }));
                b
            }
            _ => vec![("open", Button::secondary("Open Application"), Act::Reapply), ("discard", Button::critical("Discard Application"), Act::Discard)],
        };
        let row = request.status == "REJECTED";
        let busy = self.gate_busy(g, "withdraw");
        // The card is as wide as its words, 400 px at most.
        let room = CARD_MAX - 2.0 * PAD;
        let title_font = bold_font(20.0);
        let body_font = crate::style::medium(16.0);
        let natural = |text: &str, font: &FontId| ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x;
        let mut w = natural(&title, &title_font).max(body.as_deref().map_or(0.0, |b| natural(b, &body_font))).max(48.0);
        for (_, b, _) in &buttons {
            w = w.max(b.measure(ui) * if row { buttons.len() as f32 } else { 1.0 } + if row { 24.0 * (buttons.len() - 1) as f32 } else { 0.0 });
        }
        let w = w.min(room).min(rect.width() - 2.0 * PAD - 32.0).max(120.0);
        let title_g = centred(ui, &title, title_font, 24.0, t.header_primary, w);
        let body_g = body.as_deref().map(|b| centred(ui, b, body_font, 20.0, t.text_normal, w));
        let text_h = title_g.size().y + body_g.as_ref().map_or(0.0, |b| 8.0 + b.size().y);
        let buttons_h = if row { 40.0 } else { 40.0 * buttons.len() as f32 + 8.0 * (buttons.len() - 1) as f32 };
        let card_h = PAD + 48.0 + 24.0 + text_h + 24.0 + buttons_h + PAD;
        let card = Rect::from_center_size(rect.center(), vec2(w + 2.0 * PAD, card_h));
        painter.rect_filled(card, 16.0, t.surface_high);
        painter.rect_stroke(card, 16.0, Stroke::new(1.0_f32, t.border_subtle));
        let mut y = card.top() + PAD;
        painter.circle_filled(pos2(card.center().x, y + 24.0), 24.0, t.bg_tertiary);
        painter.text(pos2(card.center().x, y + 24.0), Align2::CENTER_CENTER, glyph, icon_font(24.0), t.header_primary);
        y += 48.0 + 24.0;
        // (A centred galley's rows are laid out around the point it's put at.)
        painter.galley(pos2(card.center().x, y), title_g.clone(), t.header_primary);
        y += title_g.size().y;
        if let Some(b) = body_g {
            y += 8.0;
            painter.galley(pos2(card.center().x, y), b.clone(), t.text_normal);
            y += b.size().y;
        }
        y += 24.0;
        let n = buttons.len() as f32;
        let mut picked = None;
        for (i, (key, b, act)) in buttons.into_iter().enumerate() {
            let r = if row {
                let bw = (w - 24.0 * (n - 1.0)) / n;
                Rect::from_min_size(pos2(card.left() + PAD + i as f32 * (bw + 24.0), y), vec2(bw, 40.0))
            } else {
                Rect::from_min_size(pos2(card.left() + PAD, y + i as f32 * 48.0), vec2(w, 40.0))
            };
            let b = if key == "withdraw" || key == "discard" { b.loading(busy) } else { b };
            if b.size(Size::Md).show_at(ui, &t, r, egui::Id::new(("application", g, key))).clicked() {
                picked = Some(act);
            }
        }
        match picked {
            Some(Act::Reapply) if request.status == "REJECTED" => {
                self.gate.reapply = Some(g);
                self.gate_send(g, "reset", reqwest::Method::POST, format!("/guilds/{g}/requests/@me"));
            }
            Some(Act::Reapply) => self.open_screening(g),
            Some(Act::Withdraw) => self.applications.confirm = Some((g, Confirm::Withdraw)),
            Some(Act::Discard) if request.status == "REJECTED" => self.withdraw_application(g),
            Some(Act::Discard) => self.applications.confirm = Some((g, Confirm::Discard)),
            _ => {}
        }
    }

    /// DELETE /guilds/{g}/requests/@me: the application goes (and the page
    /// with it, Home).
    fn withdraw_application(&mut self, g: Id) {
        self.gate_send(g, "withdraw", reqwest::Method::DELETE, format!("/guilds/{g}/requests/@me"));
    }

    /// What floats over everything: the coachmark, the menu, the question.
    pub(super) fn applications_ui(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        self.coachmark_ui(ctx, &t);
        self.application_menu_ui(ctx, &t);
        if let Some((g, kind)) = self.applications.confirm {
            let name = self.store.join_request_guilds.get(&g).map(|j| j.name.clone()).unwrap_or_default();
            let subtitle = match kind {
                Confirm::Withdraw => crate::i18n::trf("Are you sure you want to withdraw your application from {name}?", &[("name", &name)]),
                Confirm::Discard => crate::i18n::tr("If you discard, you can start a new application from an invite link.").to_string(),
            };
            let answer = Alert::new("application_confirm", crate::i18n::tr("Are you sure?"), Button::primary("Yes")).subtitle(&subtitle).cancel("Never Mind").enter_confirms().show(ctx, &t, |_| {});
            if answer.confirm {
                self.withdraw_application(g);
            }
            if answer.confirm || answer.cancel {
                self.applications.confirm = None;
            }
        }
    }

    /// "Your application is pending!" to the right of the folder, until Got it
    /// (or the folder is clicked).
    fn coachmark_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((_, at)) = self.applications.coachmark else { return };
        let now = Instant::now();
        if now < at {
            ctx.request_repaint_after(at - now);
            return;
        }
        let Some(folder) = self.applications.folder else { return };
        // Discord's popout: 16 px right of the folder's 48 px anchor, its top.
        let pos = pos2(folder.center().x + 24.0 + 16.0, folder.top());
        let mut got_it = false;
        egui::Area::new(egui::Id::new("application_coachmark")).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            let frame = egui::Frame::none()
                .fill(t.bg_floating)
                .rounding(12.0)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .shadow(egui::epaint::Shadow { offset: vec2(0.0, 8.0), blur: 16.0, spread: 0.0, color: Color32::from_black_alpha(61) })
                .inner_margin(egui::Margin::same(16.0));
            let r = frame.show(ui, |ui| {
                ui.set_width(256.0 - 32.0);
                let head = left_wrapped(ui, crate::i18n::tr("Your application is pending!"), crate::style::medium(16.0), 20.0, t.header_primary, 224.0);
                let sub = left_wrapped(ui, crate::i18n::tr("The server admin will get back to you soon."), FontId::proportional(12.0), 16.0, t.text_muted, 224.0);
                let (text, _) = ui.allocate_exact_size(vec2(224.0, head.size().y + 8.0 + sub.size().y), Sense::hover());
                ui.painter().galley(text.min, head.clone(), t.header_primary);
                ui.painter().galley(text.min + vec2(0.0, head.size().y + 8.0), sub, t.text_muted);
                ui.add_space(16.0);
                got_it = Button::primary("Got it").size(Size::Sm).width(224.0).show(ui, t).clicked();
            });
            // The caret on its left, 18 px down.
            let left = r.response.rect.left();
            let y = r.response.rect.top() + 24.0;
            ui.painter().add(Shape::convex_polygon(vec![pos2(left + 1.0, y - 8.5), pos2(left - 7.5, y), pos2(left + 1.0, y + 8.5)], t.bg_floating, Stroke::NONE));
        });
        if got_it {
            self.applications.coachmark = None;
        }
    }

    /// Discord's join-request-guild-context menu: Reapply (when denied),
    /// Withdraw Application (Discard Application before sending) and, with
    /// Developer Mode, Copy Server ID.
    fn application_menu_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((g, at, opened)) = self.applications.menu else { return };
        let status = self.store.join_requests.get(&g).map(|r| r.status.clone());
        let Some(status) = status else {
            self.applications.menu = None;
            return;
        };
        let mut rows: Vec<Row<Act>> = Vec::new();
        if status == "REJECTED" {
            rows.push(item(None, "Reapply", Act::Reapply));
        }
        let (label, act) = if status == "STARTED" { ("Discard Application", Act::Discard) } else { ("Withdraw Application", Act::Withdraw) };
        rows.push(Row::Item { glyph: None, label: label.into(), sub: None, act, danger: true, enabled: true });
        if self.developer_mode() {
            rows.push(Row::Sep);
            rows.push(item(Some(icon::ID), "Copy Server ID", Act::CopyId));
        }
        let mut pick = None;
        let mut rects = Vec::new();
        draw_menu(ctx, t, egui::Id::new("application_menu"), at, &rows, 0, &mut pick, &mut rects);
        let outside = ctx.cumulative_pass_nr() > opened + 1 && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r: &Rect| r.contains(p))));
        if pick.is_some() || outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.applications.menu = None;
        }
        match pick {
            // (Discord then shows the application's page.)
            Some(Act::Reapply) => {
                self.gate_send(g, "reset", reqwest::Method::POST, format!("/guilds/{g}/requests/@me"));
                self.select_guild(Some(g));
            }
            Some(Act::Withdraw) => self.applications.confirm = Some((g, Confirm::Withdraw)),
            Some(Act::Discard) => self.applications.confirm = Some((g, Confirm::Discard)),
            Some(Act::CopyId) => {
                ctx.copy_text(g.to_string());
                self.toast(crate::i18n::tr("Server ID copied."), false);
            }
            None => {}
        }
    }
}

/// Text centred on lines `width` wide, `line` px apart.
fn centred(ui: &Ui, text: &str, font: FontId, line: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color, line_height: Some(line), ..Default::default() });
    job.wrap.max_width = width;
    job.halign = egui::Align::Center;
    ui.fonts(|f| f.layout_job(job))
}

/// Text wrapped at `width` from the left, `line` px apart.
fn left_wrapped(ui: &Ui, text: &str, font: FontId, line: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color, line_height: Some(line), ..Default::default() });
    job.wrap.max_width = width;
    ui.fonts(|f| f.layout_job(job))
}

/// What lies outside a `radius` round corner at `corner` (top left),
/// filled: a fan from the corner to the arc.
fn corner_mask(p: &egui::Painter, corner: Pos2, radius: f32, color: Color32) {
    let centre = corner + vec2(radius, radius);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(corner, color);
    const STEPS: u32 = 8;
    for i in 0..=STEPS {
        let a = std::f32::consts::PI + std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32;
        mesh.colored_vertex(centre + radius * vec2(a.cos(), a.sin()), color);
        if i > 0 {
            mesh.add_triangle(0, i, i + 1);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// A top-to-bottom gradient over `rect`.
fn vertical(p: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(Shape::mesh(mesh));
}

/// CSS's `linear-gradient(<deg>, from, to)` over `rect` (a straight
/// gradient is exact on a quad: colour is linear in position).
fn angled(p: &egui::Painter, rect: Rect, deg: f32, from: Color32, to: Color32) {
    let a = deg.to_radians();
    // CSS: 0deg points up, 90deg right; the line spans the corners.
    let dir = vec2(a.sin(), -a.cos());
    let len = (rect.width() * a.sin()).abs() + (rect.height() * a.cos()).abs();
    let at = |q: Pos2| {
        let s = (((q - rect.center()).dot(dir) / len) + 0.5).clamp(0.0, 1.0);
        lerp(from, to, s)
    };
    let mut mesh = egui::Mesh::default();
    for q in [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()] {
        mesh.colored_vertex(q, at(q));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(Shape::mesh(mesh));
}

fn lerp(a: Color32, b: Color32, s: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * s).round() as u8;
    Color32::from_rgba_premultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_ends_at_the_corners() {
        let (a, b) = (Color32::from_rgb(0, 0, 0), Color32::from_rgb(200, 100, 50));
        assert_eq!(lerp(a, b, 0.0), a);
        assert_eq!(lerp(a, b, 1.0), b);
        assert_eq!(lerp(a, b, 0.5), Color32::from_rgb(100, 50, 25));
    }

    #[test]
    fn pending_are_the_servers_you_arent_in() {
        let mut store = crate::store::Store::default();
        store.join_request_update(&serde_json::json!({ "guild_id": "20", "join_request_id": "9", "application_status": "SUBMITTED" }));
        store.join_request_update(&serde_json::json!({ "guild_id": "10", "join_request_id": "7", "application_status": "REJECTED" }));
        store.join_request_update(&serde_json::json!({ "guild_id": "30", "join_request_id": "8", "application_status": "STARTED" }));
        store.guilds.insert(Id(30), crate::store::GuildState { guild: Default::default(), channels: vec![] });
        // Oldest application first; a server you're in (rules screening) isn't one.
        assert_eq!(store.pending_applications(), vec![Id(10), Id(20)]);
        store.join_request_guild_update(&serde_json::json!({ "id": "10", "name": "gmi club", "icon": "abc", "splash": null, "features": ["MEMBER_VERIFICATION_MANUAL_APPROVAL"] }));
        let j = &store.join_request_guilds[&Id(10)];
        assert_eq!((j.name.as_str(), j.icon.as_deref(), j.splash.as_deref()), ("gmi club", Some("abc"), None));
        assert!(j.has_feature("MEMBER_VERIFICATION_MANUAL_APPROVAL"));
    }
}
