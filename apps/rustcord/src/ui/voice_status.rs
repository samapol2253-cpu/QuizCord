//! Discord's voice channel status ("Set a channel status" under a voice
//! channel): the dialog that sets it (web module 136523,
//! VoiceChannelStatusModal), saved with `PUT /channels/{id}/voice-status
//! {"status": …}`; an empty status clears it. Everyone then gets
//! VOICE_CHANNEL_STATUS_UPDATE (see `Store::voice_status_update`).

use crate::app::RustCord;
use crate::style::{bold_font, icon, icon_font, medium, overlay, rgba};
use discord::model::Id;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Margin, Rect, Sense, Stroke, TextEdit};
use serde_json::json;

/// The dialog while it is up.
pub struct VoiceStatusEditor {
    channel: Id,
    /// "Status for {name}" in the empty field.
    placeholder: String,
    value: String,
    /// Why Discord refused the last save (shown under the field).
    error: Option<String>,
    /// Frame it opened on (the field takes the keyboard focus then).
    opened: u64,
}

/// Discord's limit (UTF-16 code units, like its own count). Longer text can be
/// typed, but Set Status is off until it fits.
const MAX_LEN: usize = 500;
/// Discord shows how many characters are left once this many are used.
const SHOW_LEFT_AFTER: usize = 250;

fn tag(channel: Id) -> String {
    format!("voice-status:{channel}")
}

impl RustCord {
    /// Open the dialog for a voice channel, with its current status.
    pub fn open_voice_status(&mut self, channel: Id) {
        let Some(c) = self.store.channels.get(&channel) else { return };
        let value = self.store.voice_status_raw(c).unwrap_or_default().to_string();
        let placeholder = crate::i18n::trf("Status for {name}", &[("name", &crate::store::Store::channel_label(c))]);
        self.api_results.remove(&tag(channel));
        self.voice_status = Some(VoiceStatusEditor { channel, placeholder, value, error: None, opened: self.ctx.cumulative_pass_nr() });
    }

    /// The dialog, laid out like the base's other Discord dialogs (see
    /// `friend_nickname_ui`): title, subtitle, the "Status" field, then
    /// Cancel / Set Status. Enter saves; Esc, ✕, Cancel or a click on the
    /// dimmed window closes without saving.
    pub fn voice_status_ui(&mut self, ctx: &egui::Context) {
        self.voice_status_results();
        let Some(dialog) = self.voice_status.as_mut() else { return };
        let t = self.theme.clone();
        let tag = tag(dialog.channel);
        let saving = self.api_pending.contains(&tag);
        const W: f32 = 478.0;
        let field_id = egui::Id::new(("voice_status_field", dialog.channel.0));
        if ctx.cumulative_pass_nr() <= dialog.opened + 1 {
            ctx.memory_mut(|m| m.request_focus(field_id));
        }
        let len = dialog.value.encode_utf16().count();
        let too_long = len > MAX_LEN;
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        let mut save = false;
        close |= super::guild_pages::modal_frame(ctx, &t, "voice_status", W, |ui| {
            let mut job = egui::text::LayoutJob::single_section(
                crate::i18n::tr("Let others know what you're up to in the voice channel!").into(),
                egui::TextFormat { font_id: FontId::proportional(16.0), color: t.header_secondary, line_height: Some(20.0), ..Default::default() },
            );
            job.wrap.max_width = W - 48.0;
            let subtitle = ui.fonts(|f| f.layout_job(job));
            let sub_h = subtitle.size().y;
            let error_h = if dialog.error.is_some() { 8.0 + 16.0 } else { 0.0 };
            let h = 56.0 + sub_h + 8.0 + 16.0 + 20.0 + 8.0 + 40.0 + error_h + 24.0 + 40.0 + 24.0;
            let (r, _) = ui.allocate_exact_size(vec2(W, h), Sense::hover());
            let left = r.left() + 24.0;
            ui.painter().text(pos2(left, r.top() + 36.0), Align2::LEFT_CENTER, crate::i18n::tr("What are we chatting about?"), bold_font(20.0), t.header_primary);

            let x = Rect::from_min_size(pos2(r.right() - 8.0 - 40.0, r.top() + 8.0), vec2(40.0, 40.0));
            let xr = ui.interact(x, egui::Id::new("voice_status_close"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if xr.hovered() {
                ui.painter().rect_filled(x, 8.0, t.bg_hover);
            }
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
            close |= xr.clicked();
            ui.painter().galley(pos2(left, r.top() + 56.0), subtitle, t.header_secondary);

            // The field, under its label; past 250 characters, how many are left.
            let label_top = r.top() + 56.0 + sub_h + 8.0 + 16.0;
            ui.painter().text(pos2(left, label_top + 10.0), Align2::LEFT_CENTER, crate::i18n::tr("Status"), medium(16.0), t.header_primary);
            let field = Rect::from_min_size(pos2(left, label_top + 28.0), vec2(W - 48.0, 40.0));
            let focused = ui.memory(|m| m.has_focus(field_id));
            ui.painter().rect(field, 8.0, Color32::from_black_alpha(31), Stroke::new(1.0_f32, if focused { t.text_link } else { rgba(151, 151, 159, 61) }));
            let counter_w = if len > SHOW_LEFT_AFTER { 40.0 } else { 0.0 };
            let edit = TextEdit::singleline(&mut dialog.value)
                .id(field_id)
                .frame(false)
                .margin(Margin::symmetric(0.0, 0.0))
                .hint_text(egui::RichText::new(&dialog.placeholder).color(t.text_muted))
                .font(FontId::proportional(16.0))
                .text_color(t.text_normal)
                .vertical_align(egui::Align::Center);
            let resp = ui.put(field.shrink2(vec2(12.0, 1.0)).with_max_x(field.right() - 12.0 - counter_w), edit);
            save |= resp.lost_focus() && enter;
            if counter_w > 0.0 {
                let left_n = MAX_LEN as i64 - len as i64;
                ui.painter().text(pos2(field.right() - 12.0, field.center().y), Align2::RIGHT_CENTER, left_n.to_string(), medium(12.0), if too_long { t.danger } else { t.text_muted });
            }
            if let Some(e) = &dialog.error {
                ui.painter().text(pos2(left, field.bottom() + 8.0 + 8.0), Align2::LEFT_CENTER, e, FontId::proportional(14.0), t.danger);
            }

            // Cancel / Set Status.
            let bw = (W - 48.0 - 8.0) / 2.0;
            let no = Rect::from_min_size(pos2(left, r.bottom() - 24.0 - 40.0), vec2(bw, 40.0));
            let yes = no.translate(vec2(bw + 8.0, 0.0));
            let nr = ui.interact(no, egui::Id::new("voice_status_cancel"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().rect(no, 8.0, overlay(if nr.hovered() { 0.2 } else { 0.12 }), Stroke::new(1.0_f32, rgba(151, 151, 159, 41)));
            ui.painter().text(no.center(), Align2::CENTER_CENTER, crate::i18n::tr("Cancel"), medium(16.0), t.header_primary);
            close |= nr.clicked();
            let off = saving || too_long;
            let yr = ui.interact(yes, egui::Id::new("voice_status_save"), if off { Sense::hover() } else { Sense::click() });
            let fill = if yr.hovered() && !off { t.accent_hover() } else { t.accent };
            ui.painter().rect(yes, 8.0, if off { fill.gamma_multiply(0.5) } else { fill }, Stroke::new(1.0_f32, rgba(255, 255, 255, 20)));
            ui.painter().text(yes.center(), Align2::CENTER_CENTER, crate::i18n::tr("Set Status"), medium(16.0), if off { Color32::from_white_alpha(128) } else { Color32::WHITE });
            save |= yr.on_hover_cursor(CursorIcon::PointingHand).clicked();
        });

        if save && !saving && !too_long {
            dialog.error = None;
            let (channel, body) = (dialog.channel, json!({ "status": dialog.value }));
            self.api(&tag, reqwest::Method::PUT, format!("/channels/{channel}/voice-status"), Some(body));
        } else if close {
            ctx.memory_mut(|m| m.surrender_focus(field_id));
            self.voice_status = None;
        }
    }

    /// Discord's answer to Set Status: the dialog closes (the gateway's
    /// VOICE_CHANNEL_STATUS_UPDATE shows the new status), or says why not.
    fn voice_status_results(&mut self) {
        let Some(channel) = self.voice_status.as_ref().map(|d| d.channel) else { return };
        match self.api_take(&tag(channel)) {
            Some(Ok(_)) => self.voice_status = None,
            Some(Err(e)) => {
                if let Some(d) = self.voice_status.as_mut() {
                    d.error = Some(e);
                }
            }
            None => {}
        }
    }
}
