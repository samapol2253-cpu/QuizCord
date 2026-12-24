//! Login screen: Discord's own login page (`login_view`) fills the window
//! under the title bar, with a notice bar above it when there is something to say.

use crate::app::RustCord;
use eframe::egui::{self, vec2, Align2, CentralPanel, Color32, Frame, Rect, RichText, Sense, Stroke, UiBuilder};

/// Discord's notice bar: 36 px, 14 px medium text, centred.
const NOTICE: f32 = 36.0;

impl RustCord {
    pub fn login_ui(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        CentralPanel::default().frame(Frame::none().fill(t.bg_tertiary)).show(ctx, |ui| {
            let mut area = ui.max_rect();
            // Adding an account: a bar that says so, whose × goes back to the running one.
            let adding = self.adding_account && self.login.notice.is_none();
            let notice = self.login.notice.clone().or_else(|| adding.then(|| crate::i18n::tr("Log in to add an account").to_string()));
            if let Some(text) = notice {
                // (A long notice wraps, and the bar grows to fit it.)
                let galley = ui.painter().layout(text, crate::style::medium(14.0), Color32::WHITE, (area.width() - 2.0 * NOTICE).max(100.0));
                let bar = Rect::from_min_size(area.min, vec2(area.width(), NOTICE.max(galley.size().y + 18.0)));
                area.min.y = bar.bottom();
                ui.painter().rect_filled(bar, 0.0, if adding { t.accent } else { t.danger });
                let text_rect = Align2::CENTER_CENTER.anchor_size(bar.center(), galley.size());
                ui.painter().galley(text_rect.min, galley, Color32::WHITE);
                let close = Rect::from_center_size(egui::pos2(bar.right() - NOTICE / 2.0, bar.center().y), vec2(24.0, 24.0));
                let b = ui.interact(close, egui::Id::new("login_notice_close"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let c = if b.hovered() { Color32::WHITE } else { crate::style::rgba(255, 255, 255, 200) };
                let (m, h) = (ui.painter().round_pos_to_pixels(close.center()), 4.5);
                ui.painter().line_segment([m + vec2(-h, -h), m + vec2(h, h)], Stroke::new(1.5_f32, c));
                ui.painter().line_segment([m + vec2(-h, h), m + vec2(h, -h)], Stroke::new(1.5_f32, c));
                if b.clicked() {
                    if self.adding_account {
                        self.cancel_add_account();
                    } else {
                        self.login.notice = None;
                    }
                }
            }
            match self.login.open_error.clone() {
                // WebView2 couldn't start: say so, and offer another go (and,
                // where it isn't installed, Microsoft's installer first).
                Some(err) => {
                    self.login.webview_rect = None;
                    let no_runtime = self.login.no_runtime;
                    let rect = Rect::from_center_size(area.center(), vec2(area.width().min(440.0), if no_runtime { 220.0 } else { 160.0 }));
                    ui.allocate_new_ui(UiBuilder::new().max_rect(rect), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(crate::style::bold(crate::i18n::tr("Couldn't open the login page")).size(20.0).color(t.header_primary));
                            ui.add_space(8.0);
                            let detail = if no_runtime {
                                crate::i18n::tr("Discord's login page needs Microsoft's WebView2 Runtime, which isn't on this PC. Install it, then choose Try Again.").to_string()
                            } else {
                                err
                            };
                            ui.label(RichText::new(detail).size(14.0).color(t.header_secondary));
                            ui.add_space(16.0);
                            if no_runtime {
                                if super::button::Button::primary("Get WebView2").show(ui, &t).clicked() {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(crate::login_view::RUNTIME_DOWNLOAD));
                                }
                                ui.add_space(8.0);
                            }
                            let again = if no_runtime { super::button::Button::secondary("Try Again") } else { super::button::Button::primary("Try Again") };
                            if again.show(ui, &t).clicked() {
                                self.login.open_error = None;
                                self.login.no_runtime = false;
                            }
                        });
                    });
                }
                None => self.login.webview_rect = Some(area),
            }
        });
    }
}
