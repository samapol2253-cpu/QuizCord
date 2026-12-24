//! Settings → Experimental → Spam Warnings: the card that appears when what
//! you do looks like spam or a bot to Discord (see `discord::guard`). It stays
//! until dismissed (or a minute), and each kind can be silenced for the
//! session.

use crate::app::RustCord;
use discord::guard::{Kind, Warning};
use super::button::{Button, Size};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Order, RichText, Shape, Stroke};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// Discord's yellow (--yellow-new-50 is hsl(39.4, 100%, 48.6%)), and its
/// warning icons' --yellow-new-53.
const YELLOW: Color32 = Color32::from_rgb(248, 163, 0);
const ICON: Color32 = Color32::from_rgb(234, 152, 0);
/// A card goes by itself after this long.
const STAYS: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct SpamWarnings {
    shown: Vec<(Warning, Instant)>,
    /// Kinds the person said not to warn about again this session.
    muted: HashSet<Kind>,
}

impl SpamWarnings {
    /// Show a sample warning (`RUSTCORD_DEV_VIEW=spam-warning`).
    pub fn dev_show(&mut self) {
        self.shown.push((discord::guard::warning(Kind::Messages, 6), Instant::now()));
    }
}

impl RustCord {
    /// Pick up what `discord::guard` noticed (every frame; free when nothing did).
    pub fn spam_warnings_tick(&mut self) {
        let new = discord::guard::take();
        if new.is_empty() || !self.prefs.experiments.spam_warnings {
            return;
        }
        let sw = &mut self.spam_warnings;
        for w in new.into_iter().filter(|w| !sw.muted.contains(&w.kind)) {
            sw.shown.retain(|(old, _)| old.kind != w.kind);
            sw.shown.push((w, Instant::now()));
        }
        self.ctx.request_repaint();
    }

    pub fn spam_warnings_ui(&mut self, ctx: &egui::Context) {
        let sw = &mut self.spam_warnings;
        sw.shown.retain(|(_, at)| at.elapsed() < STAYS);
        if sw.shown.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        let t = self.theme.clone();
        let mut dismiss: Option<Kind> = None;
        let mut mute: Option<Kind> = None;
        // Discord's warning notice (its InlineNotice, CSS 354320): 8 px
        // corners, 12 px in, a 16 px icon 16 px from the text, the title in
        // 14 px semibold and the text in 14 px, both in the strong colour, a
        // small secondary button. Its yellow wash is laid on the floating
        // surface, as this card floats over the app.
        let fill = t.bg_floating.lerp_to_gamma(YELLOW, 0.08);
        // The border is the yellow already mixed into the card, not a see-through
        // yellow: egui centres a frame's stroke on its edge, so half of it lies
        // outside the fill, and a see-through one let whatever is behind the card
        // (the letters of a channel topic) show through it.
        let border = fill.lerp_to_gamma(YELLOW, 0.32);
        egui::Area::new(egui::Id::new("spam_warnings")).order(Order::Tooltip).anchor(Align2::CENTER_TOP, vec2(0.0, 52.0)).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for (w, _) in &sw.shown {
                egui::Frame::none()
                    .fill(fill)
                    .rounding(8.0)
                    .stroke(Stroke::new(1.0_f32, border))
                    .shadow(egui::epaint::Shadow { offset: vec2(0.0, 6.0), blur: 18.0, spread: 0.0, color: Color32::from_black_alpha(120) })
                    .inner_margin(egui::Margin { left: 12.0 + 16.0 + 16.0, right: 12.0, top: 12.0, bottom: 12.0 })
                    .show(ui, |ui| {
                        ui.set_width(400.0);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        // The warning triangle in the margin, on the title's line.
                        let top = ui.min_rect().left_top() + vec2(-32.0, 1.0);
                        let tri = vec![pos2(top.x + 8.0, top.y), pos2(top.x + 16.0, top.y + 15.0), pos2(top.x, top.y + 15.0)];
                        ui.painter().add(Shape::convex_polygon(tri, ICON, Stroke::NONE));
                        ui.painter().text(pos2(top.x + 8.0, top.y + 9.5), Align2::CENTER_CENTER, "!", crate::style::bold_font(10.0), Color32::BLACK);

                        ui.label(RichText::new(w.title).font(crate::style::bold_font(14.0)).color(t.header_primary));
                        ui.add(egui::Label::new(RichText::new(&w.text).size(14.0).color(t.header_primary)).wrap());
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            if Button::secondary("Got it").size(Size::Sm).show(ui, &t).clicked() {
                                dismiss = Some(w.kind);
                            }
                            let quiet = super::button::text_button(ui, "Don't warn me about this again", 14.0, t.header_primary)
                                .on_hover_text(crate::i18n::tr("For the rest of this session. Spam Warnings can be switched off in Settings → Experimental."));
                            if quiet.clicked() {
                                mute = Some(w.kind);
                            }
                        });
                    });
            }
        });
        if let Some(k) = dismiss.or(mute) {
            sw.shown.retain(|(w, _)| w.kind != k);
        }
        if let Some(k) = mute {
            sw.muted.insert(k);
        }
    }
}
