//! "Adopt this server's tag" (Discord's GuildTagAdoptModal, read from its web
//! app 2026-11-26): opened from the server dropdown's "Server Tag" row. Adopt
//! Tag wears the tag (`PUT /users/@me/clan`); Edit Profile goes to Profiles.
//! Also the sample chat both this modal and Server Settings → Server Tag show.

use crate::app::{RustCord, SettingsTab};
use crate::i18n::tr;
use crate::style::{bold_font, medium, rgba, Theme};
use discord::model::Id;
use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, Align2, Color32, CursorIcon, FontId, Painter, Pos2, Rect, Rounding, Sense, Stroke, TextFormat, Ui,
};

/// Left column: 24 px in, 320 px wide. Right: 24 px in, the 312 px sample.
const LEFT_W: f32 = 368.0;
const RIGHT_W: f32 = 344.0;
/// The sample chat: five 40 px rows 12 apart, 12 px in.
pub const PREVIEW_H: f32 = 272.0;
const PREVIEW_W: f32 = 312.0;

/// The adopt modal: its server, and whether Adopt Tag is waiting on Discord.
#[derive(Clone, Copy)]
pub struct TagAdopt {
    pub guild: Id,
    adopting: bool,
}

/// Discord's sample chat around the tag: Lily wears it, the rest are faded.
/// `chip` paints the tag after her name at the point it's given.
pub fn chat_preview(ui: &Ui, p: &Painter, t: &Theme, card: Rect, chip: impl FnOnce(&Painter, Pos2)) {
    p.rect_filled(card, 4.0, t.bg_tertiary);
    let lily = Color32::from_rgb(241, 165, 121);
    let people: [(&str, &[u8], &str, Color32, &str); 5] = [
        ("roka", include_bytes!("../../assets/server-tag/roka.png"), "Roka", t.accent_light(), "anyone down for aram"),
        ("hongo", include_bytes!("../../assets/server-tag/hongo.png"), "hongo", Color32::from_rgb(146, 219, 166), "count me in"),
        ("lily", include_bytes!("../../assets/server-tag/lily.png"), "Lily", lily, "check out my tag!"),
        ("sharon", include_bytes!("../../assets/server-tag/sharon.png"), "sharon", t.accent_light(), "woah how did you get that"),
        ("lily", include_bytes!("../../assets/server-tag/lily.png"), "Lily", lily, "anyone here can get it!"),
    ];
    let mut chip = Some(chip);
    for (i, (file, bytes, name, color, message)) in people.into_iter().enumerate() {
        let a = if i == 2 { 1.0 } else { 0.2 };
        let mut rp = p.clone();
        rp.set_opacity(a);
        let at = card.min + vec2(12.0, 12.0 + i as f32 * 52.0);
        let av = Rect::from_min_size(at, vec2(40.0, 40.0));
        egui::Image::from_bytes(format!("bytes://ss-tag-{file}.png"), bytes).rounding(20.0).tint(Color32::WHITE.gamma_multiply(a)).paint_at(ui, av);
        let tx = at.x + 52.0;
        let nr = rp.text(pos2(tx, at.y + 10.0), Align2::LEFT_CENTER, name, bold_font(16.0), color);
        if i == 2 {
            if let Some(chip) = chip.take() {
                chip(&rp, pos2(nr.right() + 4.0, at.y + 1.0));
            }
        }
        rp.text(pos2(tx, at.y + 30.0), Align2::LEFT_CENTER, tr(message), medium(16.0), t.text_normal);
    }
}

/// A worn tag's chip (--background-mod-strong, 4 px corners, 4 px in): the
/// badge image, 2 px, the letters in semibold. Returns its width.
pub fn tag_chip(ui: &Ui, p: &Painter, t: &Theme, at: Pos2, tag: &str, badge: Option<&str>, badge_px: f32, font_px: f32) -> f32 {
    let font = bold_font(font_px);
    let galley = p.layout_no_wrap(tag.to_string(), font, t.text_normal);
    let h = 16.0_f32.max(badge_px + 2.0);
    let badge_w = if badge.is_some() { badge_px + 2.0 } else { 0.0 };
    let r = Rect::from_min_size(at, vec2(4.0 + badge_w + galley.size().x + 4.0, h));
    p.rect_filled(r, 4.0, rgba(151, 151, 159, 61));
    if let Some(b) = badge {
        let img = Rect::from_min_size(pos2(r.left() + 4.0, r.center().y - badge_px / 2.0), vec2(badge_px, badge_px));
        egui::Image::new(b.to_string()).tint(Color32::WHITE.gamma_multiply(p.opacity())).paint_at(ui, img);
    }
    p.galley(pos2(r.left() + 4.0 + badge_w, r.center().y - galley.size().y / 2.0), galley, t.text_normal);
    r.width()
}

impl RustCord {
    /// The server dropdown's "Server Tag" row.
    pub fn open_tag_adopt(&mut self, guild: Id) {
        self.tag_adopt = Some(TagAdopt { guild, adopting: false });
    }

    pub fn tag_adopt_ui(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.tag_adopt else { return };
        let Some(gs) = self.store.guilds.get(&st.guild) else {
            self.tag_adopt = None;
            return;
        };
        // Like Discord: the modal closes once Discord has answered.
        if st.adopting && !self.api_busy("set_server_tag") {
            self.tag_adopt = None;
            return;
        }
        let Some((tag, badge)) = gs.guild.tag().map(|(t, b)| (t.to_string(), b)) else {
            self.tag_adopt = None;
            return;
        };
        let t = self.theme.clone();
        let g = st.guild;
        let name = gs.guild.name.clone();
        let icon_url = gs.guild.icon_url(64);
        let wearing = self.store.me.as_ref().and_then(|m| m.primary_guild.as_ref().or(m.clan.as_ref())).is_some_and(|pg| pg.identity_guild_id == Some(g) && pg.identity_enabled == Some(true));
        let (mut adopt, mut edit, mut close) = (false, false, false);

        let clicked_off = super::guild_pages::modal_frame(ctx, &t, "tag_adopt", LEFT_W + RIGHT_W, |ui| {
            let height = PREVIEW_H + 48.0;
            let (card, _) = ui.allocate_exact_size(vec2(LEFT_W + RIGHT_W, height), Sense::hover());
            let p = ui.painter().clone();

            // Right: the sample chat on --background-base-lower.
            let right = Rect::from_min_max(pos2(card.left() + LEFT_W, card.top()), card.max);
            p.rect_filled(right, Rounding { nw: 0.0, sw: 0.0, ne: 11.0, se: 11.0 }, t.bg_primary);
            let preview = Rect::from_min_size(right.min + vec2(24.0, 24.0), vec2(PREVIEW_W, PREVIEW_H));
            chat_preview(ui, &p, &t, preview, |rp, at| {
                tag_chip(ui, rp, &t, at, &tag, badge.as_deref(), 12.0, 12.0);
            });

            // Left: heading, the server and its tag, the two buttons.
            let w = LEFT_W - 48.0;
            let mut job = LayoutJob::single_section(
                tr("Represent your favorite server, everywhere you go on Discord.").into(),
                TextFormat { font_id: FontId::proportional(16.0), color: t.text_normal, line_height: Some(20.0), ..Default::default() },
            );
            job.wrap.max_width = w;
            let body = p.layout_job(job);
            let body_h = body.rows.len() as f32 * 20.0;
            let content_h = 24.0 + 4.0 + body_h + 24.0 + 50.0 + 24.0 + 88.0;
            let x = card.left() + 24.0;
            let mut y = card.center().y - content_h / 2.0;
            p.text(pos2(x, y + 12.0), Align2::LEFT_CENTER, tr("Adopt this server's tag"), bold_font(20.0), t.header_primary);
            y += 28.0;
            p.galley(pos2(x, y), body, t.text_normal);
            y += body_h + 24.0;

            // The server: icon, name, and its tag in a bordered chip.
            let row = Rect::from_min_size(pos2(x, y), vec2(w, 50.0));
            p.rect_filled(row, 8.0, t.bg_tertiary);
            p.rect_stroke(row.shrink(0.5), 8.0, Stroke::new(1.0_f32, t.border_subtle));
            let icon = Rect::from_min_size(row.min + vec2(9.0, 9.0), vec2(32.0, 32.0));
            match &icon_url {
                Some(u) => {
                    egui::Image::new(u.clone()).rounding(10.0).paint_at(ui, icon);
                }
                None => {
                    p.rect_filled(icon, 10.0, t.bg_secondary);
                    p.with_clip_rect(icon).text(icon.center(), Align2::CENTER_CENTER, super::acronym(&name), FontId::proportional(12.0), t.header_primary);
                }
            }
            let tag_font = bold_font(14.0);
            let tag_w = p.layout_no_wrap(tag.clone(), tag_font.clone(), t.interactive_normal).size().x;
            let chip_w = 8.0 + if badge.is_some() { 18.0 } else { 0.0 } + tag_w + 8.0 + 2.0;
            let chip = Rect::from_min_size(pos2(row.right() - 9.0 - chip_w, row.center().y - 14.0), vec2(chip_w, 28.0));
            p.rect_filled(chip, 4.0, t.surface_high);
            p.rect_stroke(chip.shrink(0.5), 4.0, Stroke::new(1.0_f32, rgba(143, 143, 153, 112)));
            let mut cx = chip.left() + 9.0;
            if let Some(b) = &badge {
                egui::Image::new(b.clone()).paint_at(ui, Rect::from_min_size(pos2(cx, chip.center().y - 8.0), vec2(16.0, 16.0)));
                cx += 18.0;
            }
            p.text(pos2(cx, chip.center().y), Align2::LEFT_CENTER, &tag, tag_font, t.interactive_normal);
            // The name, cut with "…" where it meets the chip.
            let mut job = LayoutJob::single_section(name.clone(), TextFormat::simple(bold_font(16.0), t.header_primary));
            job.wrap.max_width = chip.left() - 8.0 - (icon.right() + 8.0);
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            let name_galley = p.layout_job(job);
            p.galley(pos2(icon.right() + 8.0, row.center().y - name_galley.size().y / 2.0), name_galley, t.header_primary);
            y += 50.0 + 24.0;

            // Adopt Tag (off while you wear it, a spinner while it saves) / Edit Profile.
            let b1 = Rect::from_min_size(pos2(x, y), vec2(w, 40.0));
            let can = !wearing && !st.adopting;
            let r1 = ui.interact(b1, egui::Id::new("tag_adopt_btn"), if can { Sense::click() } else { Sense::hover() });
            let fill = if can && r1.hovered() { t.accent_hover() } else { t.accent };
            let mut bp = p.clone();
            if wearing {
                bp.set_opacity(0.5);
            }
            bp.rect_filled(b1, 8.0, fill);
            if st.adopting {
                egui::Spinner::new().size(16.0).color(Color32::WHITE).paint_at(ui, Rect::from_center_size(b1.center(), vec2(16.0, 16.0)));
            } else {
                bp.text(b1.center(), Align2::CENTER_CENTER, tr("Adopt Tag"), medium(16.0), Color32::WHITE);
            }
            if wearing {
                r1.on_hover_text(tr("You've already adopted this server's tag"));
            } else if can && r1.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                adopt = true;
            }
            let b2 = Rect::from_min_size(pos2(x, y + 48.0), vec2(w, 40.0));
            let r2 = ui.interact(b2, egui::Id::new("tag_adopt_edit"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            p.rect_filled(b2, 8.0, rgba(151, 151, 159, if r2.hovered() { 51 } else { 31 }));
            p.text(b2.center(), Align2::CENTER_CENTER, tr("Edit Profile"), medium(16.0), Color32::from_rgb(220, 220, 223));
            edit = r2.clicked();

            close = super::guild_pages::close_button(ui, &t, pos2(card.right() - 32.0, card.top() + 32.0), "tag_adopt");
        });

        if adopt {
            st.adopting = true;
            self.tag_adopt = Some(st);
            self.set_server_tag(Some(g));
        } else if edit {
            self.tag_adopt = None;
            self.settings_tab = SettingsTab::Profiles;
            self.settings_open = true;
        } else if close || clicked_off || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.tag_adopt = None;
        }
    }
}
