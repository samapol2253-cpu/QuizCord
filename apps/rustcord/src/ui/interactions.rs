//! Bot interactions the way Discord's client runs them: the wait after a
//! button or select click (three dots on the button, the message's other
//! controls off), "This interaction failed", and the forms (modals) an app
//! opens in answer, which are filled in and sent back.

use crate::app::RustCord;
use crate::backend::Command;
use crate::style::{bold_font, icon, icon_font, medium, Theme};
use discord::model::{Component, Id, SelectOption, Upload, UploadData};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Frame, Key, Margin, Order, Rect, RichText, Sense, Stroke, Ui};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A click that got no answer at all (connection trouble) gives up after this.
const GIVE_UP: Duration = Duration::from_secs(15);

/// A click (or form) sent to an app, not answered yet.
pub struct PendingInteraction {
    pub nonce: String,
    /// The message whose control was used (none for a form).
    pub msg: Option<Id>,
    pub custom_id: String,
    pub at: Instant,
}

/// One input of a form.
pub enum Field {
    Text { custom_id: String, id: Option<u64>, label: String, description: Option<String>, paragraph: bool, placeholder: String, min: usize, max: usize, required: bool, value: String, in_label: bool },
    Select { custom_id: String, id: Option<u64>, label: String, description: Option<String>, placeholder: String, options: Vec<SelectOption>, min: usize, max: usize, required: bool, picked: Vec<String>, open: bool },
    Files(FileField),
    /// Plain text between the inputs.
    Display(String),
}

/// Files for the app (`FILE_UPLOAD`): what may be picked, and what was.
pub struct FileField {
    custom_id: String,
    id: Option<u64>,
    label: String,
    description: Option<String>,
    min: usize,
    max: usize,
    required: bool,
    /// The extensions the app takes (empty: any file), and how the form
    /// names them ("image or .pdf").
    exts: Vec<String>,
    types: Option<String>,
    /// Discord's size cap for the form's files ("20 MB").
    max_size: String,
    files: Vec<PathBuf>,
    /// Why the last files picked weren't taken.
    error: Option<String>,
}

impl FileField {
    fn new(c: &Component, raw: &Value, label: String, description: Option<String>, max_size: String) -> Self {
        let (exts, types) = file_types(&raw["file_types"]);
        let max = c.max_values.unwrap_or(1).clamp(1, 10) as usize;
        Self {
            custom_id: c.custom_id.clone().unwrap_or_default(),
            id: raw["id"].as_u64(),
            label,
            description,
            min: (c.min_values.unwrap_or(1) as usize).min(max),
            max,
            required: c.required.unwrap_or(false),
            exts,
            types,
            max_size,
            files: Vec::new(),
            error: None,
        }
    }

    /// Takes picked or dropped files the way Discord's field does: never
    /// past the limit, and only the types the app asked for.
    fn add(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if self.files.len() + paths.len() > self.max {
            self.error = Some(if self.max == 1 {
                crate::i18n::tr("Too many uploads! You can upload up to 1 file.").into()
            } else {
                crate::i18n::trf("Too many uploads! You can upload up to {n} files.", &[("n", &self.max)])
            });
            return;
        }
        let allowed = |p: &PathBuf| {
            let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            self.exts.is_empty() || self.exts.iter().any(|e| name.ends_with(&format!(".{e}")))
        };
        if !paths.iter().all(allowed) {
            self.error = Some(crate::i18n::trf("Invalid file type. File must be {types}.", &[("types", &self.types.as_deref().unwrap_or_default())]));
            return;
        }
        self.error = None;
        self.files.extend(paths);
    }

    /// Discord's line under "Drop files here" (web module 257249 `fw`).
    fn subtitle(&self) -> String {
        let (min, max, size) = (self.min, self.max, &self.max_size);
        let trf = crate::i18n::trf;
        match &self.types {
            Some(types) if min <= 1 && max == 1 => trf("Upload 1 {types} file under {size}.", &[("types", types), ("size", size)]),
            Some(types) if min <= 1 => trf("Upload up to {max} {types} files under {size}.", &[("max", &max), ("types", types), ("size", size)]),
            Some(types) if min == max => trf("Upload {min} {types} files under {size}.", &[("min", &min), ("types", types), ("size", size)]),
            Some(types) => trf("Upload {min}\u{2013}{max} {types} files under {size}.", &[("min", &min), ("max", &max), ("types", types), ("size", size)]),
            None if min > 1 && min == max => trf("Upload {min} files under {size}.", &[("min", &min), ("size", size)]),
            None if min > 1 => trf("Upload {min}\u{2013}{max} files under {size}.", &[("min", &min), ("max", &max), ("size", size)]),
            None if max == 1 => trf("Upload a file under {size}.", &[("size", size)]),
            None => trf("Upload up to {max} files under {size}.", &[("max", &max), ("size", size)]),
        }
    }
}

/// An upload field's `file_types` ("image", "video", "audio", ".pdf"…):
/// the extensions they allow, and how Discord names them in the form
/// (web module 424170).
fn file_types(raw: &Value) -> (Vec<String>, Option<String>) {
    const KINDS: [(&str, &[&str]); 3] = [
        ("image", &["png", "gif", "jpg", "jpeg", "jfif", "webp", "avif"]),
        ("video", &["mp4", "mov", "qt", "webm"]),
        ("audio", &["mp3", "m4a", "wav", "ogg", "opus", "flac"]),
    ];
    let types: Vec<&str> = raw.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut dotted: Vec<&str> = types.iter().copied().filter(|t| t.starts_with('.')).collect();
    let mut exts: Vec<String> = dotted.iter().map(|t| t[1..].to_lowercase()).collect();
    let mut names = Vec::new();
    for (kind, list) in KINDS {
        if types.contains(&kind) {
            exts.extend(list.iter().map(|e| e.to_string()));
            names.push(kind);
        }
    }
    dotted.sort_unstable();
    names.extend(dotted);
    let named = match names.as_slice() {
        [] => None,
        [one] => Some(one.to_string()),
        [a, b] => Some(format!("{a} or {b}")),
        [rest @ .., last] => Some(format!("{}, or {last}", rest.join(", "))),
    };
    (exts, named)
}

/// Discord's 24 px FileUpIcon and CircleCheckIcon, white for tinting.
const FILE_UP_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#fff" d="M13.82 21.7c.17.05.14.3-.04.3H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4h7.5c.28 0 .5.22.5.5V5a5 5 0 0 0 5 5h2.5c.28 0 .5.22.5.5v2.3a.4.4 0 0 1-.68.27l-.2-.2a3 3 0 0 0-4.24 0l-4 4a3 3 0 0 0 0 4.25c.3.3.6.46.94.58Z"/><path fill="#fff" d="M21.66 8c.03 0 .05-.03.04-.06a3 3 0 0 0-.58-.82l-4.24-4.24a3 3 0 0 0-.82-.58.04.04 0 0 0-.06.04V5a3 3 0 0 0 3 3h2.66ZM18.3 14.3a1 1 0 0 1 1.4 0l4 4a1 1 0 0 1-1.4 1.4L20 17.42V23a1 1 0 1 1-2 0v-5.59l-2.3 2.3a1 1 0 0 1-1.4-1.42l4-4Z"/></svg>"##;
const CIRCLE_CHECK_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#fff" d="M12 23a11 11 0 1 0 0-22 11 11 0 0 0 0 22Zm5.7-13.3a1 1 0 0 0-1.4-1.4L10 14.58l-2.3-2.3a1 1 0 0 0-1.4 1.42l3 3a1 1 0 0 0 1.4 0l7-7Z"/></svg>"##;

/// A form an app opened (`INTERACTION_MODAL_CREATE`).
pub struct BotModal {
    /// The interaction the form answers.
    id: String,
    custom_id: String,
    title: String,
    application: Id,
    app_name: String,
    app_icon: Option<String>,
    channel: Id,
    fields: Vec<Field>,
    /// Sent, waiting for the app (the nonce).
    submitting: Option<String>,
    /// The form, waiting for its files to be stored first.
    awaiting_files: Option<Value>,
    error: Option<String>,
    focus: bool,
}

fn new_nonce() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    Id::from_timestamp_ms(now).0.to_string()
}

/// Discord's three pulsing dots (a button or form waiting for its app).
pub fn loading_dots(ui: &Ui, center: egui::Pos2, color: Color32) {
    let time = ui.input(|i| i.time);
    for k in 0..3 {
        let phase = ((time / 1.4 - k as f64 * 0.14).rem_euclid(1.0)) as f32;
        // Up and back down over the first 60 % of the cycle.
        let pulse = if phase < 0.6 { (phase / 0.6 * std::f32::consts::PI).sin() } else { 0.0 };
        let c = pos2(center.x + (k as f32 - 1.0) * 9.0, center.y);
        ui.painter().circle_filled(c, 2.5 + pulse * 0.8, color.gamma_multiply(0.35 + 0.65 * pulse));
    }
    if super::animating() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
}

impl RustCord {
    /// Is this message waiting for its app? `Some(true)` for the control
    /// that was used, `Some(false)` for the message's other controls.
    pub(super) fn interaction_state(&self, msg: Id, custom_id: Option<&str>) -> Option<bool> {
        let p = self.interaction.as_ref().filter(|p| p.msg == Some(msg))?;
        Some(custom_id == Some(p.custom_id.as_str()))
    }

    fn interaction_base(&self, channel: Id, application: Id, nonce: &str) -> Option<Value> {
        let session_id = self.store.session_id.clone()?;
        let guild = self.store.channels.get(&channel).and_then(|c| c.guild_id);
        Some(json!({
            "nonce": nonce,
            "guild_id": guild.map(|g| g.to_string()),
            "channel_id": channel.to_string(),
            "application_id": application.to_string(),
            "session_id": session_id,
        }))
    }

    /// Click a bot's button or pick from its select menu (`values`): an
    /// interaction of type 3, like the official client sends.
    pub(super) fn start_interaction(&mut self, channel: Id, msg: Id, component_type: u8, custom_id: String, values: Option<Vec<String>>) {
        self.open_select = None;
        // One at a time, as in Discord (the controls are off meanwhile), and
        // none in a server you only preview (they're off there too).
        if self.interaction.is_some() || self.store.lurking_in(channel) {
            return;
        }
        let Some(m) = self.store.message(channel, msg) else { return };
        let (application, flags) = (m.application_id.unwrap_or(m.author.id), m.flags);
        let nonce = new_nonce();
        let Some(mut body) = self.interaction_base(channel, application, &nonce) else {
            self.toast(crate::i18n::tr("Not connected yet, try again in a moment."), true);
            return;
        };
        let mut data = json!({ "component_type": component_type, "custom_id": custom_id });
        if let Some(v) = values {
            data["type"] = json!(component_type);
            data["values"] = json!(v);
        }
        body["type"] = json!(3);
        body["message_flags"] = json!(flags);
        body["message_id"] = json!(msg.to_string());
        body["data"] = data;
        self.interaction_failed = None;
        self.interaction = Some(PendingInteraction { nonce: nonce.clone(), msg: Some(msg), custom_id, at: Instant::now() });
        self.api(&format!("interact:{nonce}"), reqwest::Method::POST, "/interactions", Some(body));
    }

    /// The app answered (`ok`) or failed to. True when `nonce` was one of
    /// RustCord's (a button, select or form; slash commands report on their own).
    pub fn interaction_done(&mut self, nonce: &str, ok: bool) -> bool {
        let mut ours = false;
        if self.interaction.as_ref().is_some_and(|p| p.nonce == nonce) {
            let p = self.interaction.take();
            if !ok {
                self.interaction_failed = p.and_then(|p| p.msg);
            }
            ours = true;
        }
        if self.bot_modal.as_ref().is_some_and(|m| m.submitting.as_deref() == Some(nonce)) {
            if ok {
                self.bot_modal = None;
            } else if let Some(m) = &mut self.bot_modal {
                m.submitting = None;
                m.error = Some(crate::i18n::tr("Something went wrong. Try again.").into());
            }
            ours = true;
        }
        ours
    }

    /// `INTERACTION_MODAL_CREATE`: an app answered with a form.
    pub fn open_bot_modal(&mut self, d: &Value) {
        let Some(channel) = Id::from_value(&d["channel_id"]) else { return };
        // The click that led here is answered.
        if let Some(nonce) = d["nonce"].as_str() {
            self.interaction_done(nonce, true);
        }
        let app = &d["application"];
        let Some(application) = Id::from_value(&app["id"]) else { return };
        let comps: Vec<Component> = serde_json::from_value(d["components"].clone()).unwrap_or_default();
        let raw = d["components"].as_array().cloned().unwrap_or_default();
        let id_of = |v: &Value| v["id"].as_u64();
        let mut fields = Vec::new();
        for (c, v) in comps.iter().zip(&raw) {
            match c.kind {
                // The classic form: one text input per action row.
                1 => {
                    for (child, cv) in c.components.iter().zip(v["components"].as_array().into_iter().flatten()) {
                        if child.kind == 4 {
                            fields.push(text_field(child, id_of(cv), child.label.clone().unwrap_or_default(), None, false));
                        }
                    }
                }
                // A label around a text input or a select.
                18 => {
                    let (label, description) = (c.label.clone().unwrap_or_default(), c.description.clone());
                    match c.component.as_deref() {
                        Some(child) if child.kind == 4 => fields.push(text_field(child, id_of(&v["component"]), label, description, true)),
                        Some(child) if child.kind == 3 => fields.push(Field::Select {
                            custom_id: child.custom_id.clone().unwrap_or_default(),
                            id: id_of(&v["component"]),
                            label,
                            description,
                            placeholder: child.placeholder.clone().unwrap_or_else(|| crate::i18n::tr("Make a selection").into()),
                            options: child.options.clone(),
                            min: child.min_values.unwrap_or(1) as usize,
                            max: child.max_values.unwrap_or(1).max(1) as usize,
                            required: child.required.unwrap_or(false),
                            picked: child.options.iter().filter(|o| o.default).map(|o| o.value.clone()).collect(),
                            open: false,
                        }),
                        Some(child) if child.kind == 19 => fields.push(Field::Files(FileField::new(child, &v["component"], label, description, self.form_file_cap(channel)))),
                        _ => {}
                    }
                }
                10 => fields.push(Field::Display(c.content.clone().unwrap_or_default())),
                _ => {}
            }
        }
        let app_icon = app["icon"].as_str().map(|h| format!("https://cdn.discordapp.com/app-icons/{application}/{h}.png?size=64"));
        self.bot_modal = Some(BotModal {
            id: d["id"].as_str().unwrap_or_default().to_string(),
            custom_id: d["custom_id"].as_str().unwrap_or_default().to_string(),
            title: d["title"].as_str().unwrap_or(crate::i18n::tr("Form")).to_string(),
            application,
            app_name: app["name"].as_str().unwrap_or(crate::i18n::tr("this app")).to_string(),
            app_icon,
            channel,
            fields,
            submitting: None,
            awaiting_files: None,
            error: None,
            focus: true,
        });
    }

    /// The open form, and each frame the check for a click nobody answered.
    pub fn bot_modal_ui(&mut self, ctx: &egui::Context) {
        if self.interaction.as_ref().is_some_and(|p| p.at.elapsed() > GIVE_UP) {
            let nonce = self.interaction.as_ref().map(|p| p.nonce.clone()).unwrap_or_default();
            self.interaction_done(&nonce, false);
        }
        let Some(mut modal) = self.bot_modal.take() else { return };
        self.send_with_stored_files(&mut modal);
        let t = self.theme.clone();
        let busy = modal.submitting.is_some();
        // Files dropped on the window go to the form's first file field
        // with room (the composer behind the form doesn't take them).
        let drop_to = modal.fields.iter().position(|f| matches!(f, Field::Files(ff) if ff.files.len() < ff.max)).filter(|_| !busy);
        let dragging = drop_to.filter(|_| ctx.input(|i| !i.raw.hovered_files.is_empty()));
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if let Some(Field::Files(ff)) = drop_to.and_then(|i| modal.fields.get_mut(i)) {
            ff.add(dropped);
        }
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        let mut submit = false;
        let screen = ctx.screen_rect();
        close |= crate::style::backdrop(ctx, "bot_modal_dim", Order::Foreground, 178).clicked();
        egui::Area::new(egui::Id::new("bot_modal")).order(Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.ctx().move_to_top(ui.layer_id());
            Frame::none()
                .fill(t.bg_secondary)
                .rounding(12.0)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .shadow(egui::epaint::Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(61) })
                .inner_margin(Margin { left: 24.0, right: 24.0, top: 24.0, bottom: 24.0 })
                .show(ui, |ui| {
                    let w = 432.0;
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    // Header: the app's icon, the title, close.
                    let (head, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
                    let mut x = head.left();
                    if let Some(url) = &modal.app_icon {
                        egui::Image::new(url.as_str()).rounding(12.0).paint_at(ui, Rect::from_min_size(pos2(x, head.center().y - 12.0), vec2(24.0, 24.0)));
                        x += 36.0;
                    }
                    let p = ui.painter_at(Rect::from_min_max(pos2(x, head.top()), pos2(head.right() - 44.0, head.bottom())));
                    super::paint_text_emoji(ui, &p, pos2(x, head.center().y), &modal.title, bold_font(24.0), t.header_primary);
                    let xr = Rect::from_center_size(pos2(head.right() - 4.0, head.top() + 4.0), vec2(40.0, 40.0));
                    let xb = ui.interact(xr, egui::Id::new("bot_modal_close"), Sense::click());
                    if xb.hovered() {
                        ui.painter().rect_filled(xr, 8.0, t.bg_hover);
                    }
                    ui.painter().text(xr.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(16.0), if xb.hovered() { t.header_primary } else { t.interactive_normal });
                    close |= xb.on_hover_cursor(CursorIcon::PointingHand).clicked();
                    ui.add_space(24.0);

                    egui::ScrollArea::vertical().max_height((screen.height() - 280.0).max(160.0)).show(ui, |ui| {
                        ui.set_width(w);
                        warning(ui, &t, &modal.app_name);
                        let mut focus = std::mem::take(&mut modal.focus);
                        for (i, f) in modal.fields.iter_mut().enumerate() {
                            ui.add_space(if i == 0 { 16.0 } else { 24.0 });
                            submit |= field_ui(ui, &t, i, f, &mut focus, busy, dragging == Some(i));
                        }
                        if let Some(e) = &modal.error {
                            ui.add_space(12.0);
                            ui.label(RichText::new(e).size(14.0).color(t.danger));
                        }
                    });

                    // Footer: two equal buttons.
                    ui.add_space(24.0);
                    let ready = modal.fields.iter().all(field_ready);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let bw = (w - 8.0) / 2.0;
                        let (r, b) = ui.allocate_exact_size(vec2(bw, 40.0), Sense::click());
                        ui.painter().rect(r, 8.0, crate::style::rgba(151, 151, 159, if b.hovered() { 51 } else { 31 }), Stroke::new(1.0_f32, crate::style::overlay(0.04)));
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr("Cancel"), medium(16.0), Color32::from_rgb(251, 251, 251));
                        close |= b.on_hover_cursor(CursorIcon::PointingHand).clicked();
                        let on = ready && !busy;
                        let (r, b) = ui.allocate_exact_size(vec2(bw, 40.0), if on { Sense::click() } else { Sense::hover() });
                        let fill = if b.hovered() && on { t.accent_hover() } else { t.accent };
                        ui.painter().rect(r, 8.0, fill.gamma_multiply(if on || busy { 1.0 } else { 0.5 }), Stroke::new(1.0_f32, crate::style::rgba(255, 255, 255, 20)));
                        if busy {
                            loading_dots(ui, r.center(), Color32::WHITE);
                        } else {
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr("Submit"), medium(16.0), Color32::WHITE.gamma_multiply(if on { 1.0 } else { 0.6 }));
                        }
                        submit |= b.on_hover_cursor(if on { CursorIcon::PointingHand } else { CursorIcon::NotAllowed }).clicked();
                        submit &= on;
                    });
                });
        });
        if submit {
            self.submit_bot_modal(&mut modal);
        }
        // A form being sent stays up until the app has answered.
        if !close || busy {
            self.bot_modal = Some(modal);
        }
    }

    fn submit_bot_modal(&mut self, modal: &mut BotModal) {
        let nonce = new_nonce();
        let Some(mut body) = self.interaction_base(modal.channel, modal.application, &nonce) else {
            modal.error = Some(crate::i18n::tr("Not connected yet, try again in a moment.").into());
            return;
        };
        let with_id = |mut v: Value, id: &Option<u64>| {
            if let Some(id) = id {
                v["id"] = json!(id);
            }
            v
        };
        // Discord's client stores the files first; each file field then names
        // its files by their place in the form's `attachments`.
        let mut uploads = Vec::new();
        let components: Vec<Value> = modal
            .fields
            .iter()
            .filter_map(|f| match f {
                // An unanswered input goes out as null, like Discord web's.
                Field::Text { custom_id, id, value, in_label, .. } => {
                    let value = (!value.is_empty()).then_some(value);
                    let input = with_id(json!({ "type": 4, "custom_id": custom_id, "value": value }), id);
                    Some(if *in_label { json!({ "type": 18, "component": input }) } else { json!({ "type": 1, "components": [input] }) })
                }
                Field::Select { custom_id, id, picked, .. } => {
                    let values = (!picked.is_empty()).then_some(picked);
                    Some(json!({ "type": 18, "component": with_id(json!({ "type": 3, "custom_id": custom_id, "values": values }), id) }))
                }
                Field::Files(f) => {
                    let first = uploads.len();
                    uploads.extend(f.files.iter().map(|p| Upload {
                        description: None,
                        filename: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into()),
                        data: UploadData::Disk(p.clone()),
                    }));
                    let values: Vec<usize> = (first..uploads.len()).collect();
                    Some(json!({ "type": 18, "component": with_id(json!({ "type": 19, "custom_id": f.custom_id, "values": values }), &f.id) }))
                }
                Field::Display(_) => None,
            })
            .collect();
        body["type"] = json!(5);
        body["data"] = json!({ "id": modal.id, "custom_id": modal.custom_id, "components": components });
        modal.error = None;
        modal.submitting = Some(nonce.clone());
        if uploads.is_empty() {
            self.api(&format!("interact:{nonce}"), reqwest::Method::POST, "/interactions", Some(body));
            return;
        }
        let tag = format!("formfiles:{nonce}");
        self.api_results.remove(&tag);
        self.api_pending.insert(tag.clone());
        self.backend.send(Command::StoreFiles { tag, channel: modal.channel, uploads });
        modal.awaiting_files = Some(body);
    }

    /// The form's files are stored: send it, naming them (or say why they
    /// couldn't be).
    fn send_with_stored_files(&mut self, modal: &mut BotModal) {
        let Some(nonce) = modal.submitting.clone().filter(|_| modal.awaiting_files.is_some()) else { return };
        let Some(stored) = self.api_results.remove(&format!("formfiles:{nonce}")) else { return };
        let Some(mut body) = modal.awaiting_files.take() else { return };
        match stored {
            Ok(attachments) => {
                body["data"]["attachments"] = attachments;
                self.api(&format!("interact:{nonce}"), reqwest::Method::POST, "/interactions", Some(body));
            }
            Err(e) => {
                modal.submitting = None;
                modal.error = Some(e);
            }
        }
    }

    /// Discord's size cap for a form's files (web module 453771 `o2`, and
    /// 20 MB at least): the larger of your Nitro's and the server's boost
    /// limit.
    fn form_file_cap(&self, channel: Id) -> String {
        const MB: u64 = 1024 * 1024;
        let mine = match self.store.me.as_ref().and_then(|u| u.premium_type) {
            Some(2) => 500 * MB,
            Some(1 | 3) => 50 * MB,
            _ => 10 * MB,
        };
        let features = self.store.channels.get(&channel).and_then(|c| c.guild_id).and_then(|g| self.store.guilds.get(&g)).and_then(|g| g.guild.features.as_ref());
        let has = |f: &str| features.is_some_and(|l| l.iter().any(|x| x == f));
        let server = if has("MAX_FILE_SIZE_100_MB") {
            100 * MB
        } else if has("MAX_FILE_SIZE_50_MB") {
            50 * MB
        } else {
            10 * MB
        };
        let mb = mine.max(server).max(20 * MB).div_ceil(MB);
        if mb < 1024 {
            format!("{mb} MB")
        } else {
            format!("{} GB", (mb as f64 / 1024.0 * 10.0).round() / 10.0)
        }
    }
}

fn text_field(c: &Component, id: Option<u64>, label: String, description: Option<String>, in_label: bool) -> Field {
    Field::Text {
        custom_id: c.custom_id.clone().unwrap_or_default(),
        id,
        label,
        description,
        paragraph: c.style == Some(2),
        placeholder: c.placeholder.clone().unwrap_or_default(),
        min: c.min_length.unwrap_or(0) as usize,
        max: c.max_length.unwrap_or(4000).clamp(1, 4000) as usize,
        // Discord sends `required: true` for required inputs; a missing one is
        // optional (Discord web reads it as `required ?? false`), so an empty
        // optional field doesn't hold the form back (#49).
        required: c.required.unwrap_or(false),
        value: c.value.clone().unwrap_or_default(),
        in_label,
    }
}

/// Can the form be sent as far as this input goes?
fn field_ready(f: &Field) -> bool {
    match f {
        Field::Text { min, required, value, .. } => {
            let n = value.chars().count();
            if n == 0 {
                !*required
            } else {
                n >= *min
            }
        }
        Field::Select { min, required, picked, .. } => {
            if picked.is_empty() {
                !*required
            } else {
                picked.len() >= *min
            }
        }
        Field::Files(f) => {
            if f.files.is_empty() {
                !f.required
            } else {
                (f.min..=f.max).contains(&f.files.len())
            }
        }
        Field::Display(_) => true,
    }
}

/// Discord's notice at the top of every app form.
fn warning(ui: &mut Ui, t: &Theme, app: &str) {
    notice(ui, |ui| {
        let text = |s: &str| RichText::new(s).size(14.0).line_height(Some(18.0)).color(t.header_primary);
        ui.label(text(crate::i18n::tr("This form will be submitted to ")));
        ui.label(text(app).family(egui::FontFamily::Name(crate::style::BOLD.into())));
        ui.label(text(crate::i18n::tr(". Do not share passwords or other sensitive information.")));
    });
}

/// Discord's yellow warning notice around one line of text.
pub(super) fn warning_notice(ui: &mut Ui, t: &Theme, text: &str) {
    notice(ui, |ui| {
        ui.label(RichText::new(text).size(14.0).line_height(Some(18.0)).color(t.header_primary));
    });
}

/// Discord's yellow notice (its warning triangle, then `body`, wrapped).
fn notice(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::none()
        .fill(crate::style::rgba(240, 178, 50, 20))
        .stroke(Stroke::new(1.0_f32, crate::style::rgba(240, 178, 50, 82)))
        .rounding(8.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                // A warning triangle.
                let (r, _) = ui.allocate_exact_size(vec2(24.0, 18.0), Sense::hover());
                let c = pos2(r.left() + 8.0, r.center().y);
                let tri = vec![pos2(c.x, c.y - 7.0), pos2(c.x + 8.0, c.y + 6.5), pos2(c.x - 8.0, c.y + 6.5)];
                ui.painter().add(egui::Shape::convex_polygon(tri, Color32::from_rgb(240, 178, 50), Stroke::NONE));
                ui.painter().text(pos2(c.x, c.y + 1.5), Align2::CENTER_CENTER, "!", bold_font(10.0), Color32::from_rgb(40, 30, 0));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    body(ui);
                });
            });
        });
}

/// One input with its label. True when Enter asked to send the form.
/// `dropping`: files are dragged over the window, for this field.
fn field_ui(ui: &mut Ui, t: &Theme, index: usize, f: &mut Field, focus: &mut bool, busy: bool, dropping: bool) -> bool {
    let label_row = |ui: &mut Ui, label: &str, description: &Option<String>, required: bool| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(label).font(medium(16.0)).color(t.header_primary));
            if required {
                ui.label(RichText::new("*").font(medium(16.0)).color(t.danger));
            }
        });
        if let Some(d) = description.as_ref().filter(|d| !d.is_empty()) {
            ui.add_space(4.0);
            ui.label(RichText::new(d).size(14.0).color(t.text_muted));
        }
        ui.add_space(8.0);
    };
    match f {
        Field::Display(text) => {
            ui.label(RichText::new(text.as_str()).size(16.0).color(t.text_normal));
            false
        }
        Field::Files(f) => {
            label_row(ui, &f.label, &f.description, f.required);
            files_ui(ui, t, index, f, busy, dropping);
            false
        }
        Field::Text { label, description, paragraph, placeholder, max, required, value, .. } => {
            label_row(ui, label, description, *required);
            let id = egui::Id::new(("bot_modal_field", index));
            let focused = ui.memory(|m| m.has_focus(id));
            let out = Frame::none()
                .fill(Color32::from_black_alpha(31))
                .stroke(Stroke::new(1.0_f32, if focused { t.accent } else { crate::style::overlay(0.2) }))
                .rounding(8.0)
                .inner_margin(Margin::symmetric(12.0, 9.0))
                .show(ui, |ui| {
                    let edit = if *paragraph { egui::TextEdit::multiline(value).desired_rows(4) } else { egui::TextEdit::singleline(value) };
                    ui.add_enabled(
                        !busy,
                        edit.id(id).frame(false).desired_width(f32::INFINITY).font(FontId::proportional(16.0)).text_color(t.text_normal).hint_text(RichText::new(placeholder.as_str()).color(t.text_muted)).char_limit(*max),
                    )
                });
            if std::mem::take(focus) {
                out.inner.request_focus();
            }
            // Enter sends from a one-line input.
            !*paragraph && out.inner.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
        }
        Field::Select { label, description, placeholder, options, max, required, picked, open, .. } => {
            label_row(ui, label, description, *required);
            let shown: Vec<&str> = options.iter().filter(|o| picked.contains(&o.value)).map(|o| o.label.as_str()).collect();
            let text = if shown.is_empty() { placeholder.clone() } else { shown.join(", ") };
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), if busy { Sense::hover() } else { Sense::click() });
            ui.painter().rect(rect, 8.0, Color32::from_black_alpha(31), Stroke::new(1.0_f32, if *open { t.accent } else { crate::style::overlay(0.2) }));
            let p = ui.painter_at(rect.shrink2(vec2(12.0, 0.0)));
            super::paint_text_emoji(ui, &p, pos2(rect.left() + 12.0, rect.center().y), &text, medium(16.0), if shown.is_empty() { t.text_muted } else { t.text_normal });
            ui.painter().text(pos2(rect.right() - 17.0, rect.center().y), Align2::CENTER_CENTER, icon::CHEVRON_DOWN, icon_font(11.0), t.interactive_normal);
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                *open = !*open;
            }
            if *open {
                ui.add_space(4.0);
                Frame::none().fill(t.bg_floating).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical().id_salt(("bot_modal_options", index)).max_height(200.0).show(ui, |ui| {
                        for o in options.iter() {
                            let on = picked.contains(&o.value);
                            let (r, b) = ui.allocate_exact_size(vec2(ui.available_width(), if o.description.is_some() { 56.0 } else { 40.0 }), Sense::click());
                            if b.hovered() || on {
                                ui.painter().rect_filled(r.shrink(2.0), 6.0, t.bg_hover);
                            }
                            let p = ui.painter_at(r.shrink2(vec2(8.0, 0.0)));
                            let y = if o.description.is_some() { r.top() + 17.0 } else { r.center().y };
                            super::paint_text_emoji(ui, &p, pos2(r.left() + 10.0, y), &o.label, bold_font(14.0), t.header_primary);
                            if let Some(d) = &o.description {
                                super::paint_text_emoji(ui, &p, pos2(r.left() + 10.0, r.top() + 39.0), d, FontId::proportional(14.0), t.text_muted);
                            }
                            if on {
                                ui.painter().text(pos2(r.right() - 18.0, r.center().y), Align2::CENTER_CENTER, icon::CHECK, icon_font(12.0), t.accent);
                            }
                            if b.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                if on {
                                    picked.retain(|v| v != &o.value);
                                } else if *max <= 1 {
                                    *picked = vec![o.value.clone()];
                                    *open = false;
                                } else if picked.len() < *max {
                                    picked.push(o.value.clone());
                                }
                            }
                        }
                    });
                });
            }
            false
        }
    }
}

/// Discord's file field (web module 713235): a box to drop files on or
/// browse for them, with the picked files in two columns under it. A field
/// for one file shows just that file once picked.
fn files_ui(ui: &mut Ui, t: &Theme, index: usize, f: &mut FileField, busy: bool, dropping: bool) {
    let mut remove = None;
    if f.max == 1 && f.files.len() == 1 {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
        if file_chip(ui, t, r, egui::Id::new(("bot_modal_file", index, 0)), &f.files[0], true, busy) {
            remove = Some(0);
        }
    } else {
        let border = if f.error.is_some() { t.danger } else { crate::style::overlay(0.2) };
        Frame::none()
            .fill(if dropping { t.bg_floating } else { Color32::from_black_alpha(31) })
            .stroke(Stroke::new(1.0_f32, border))
            .rounding(8.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let w = ui.available_width();
                ui.add_space(24.0);
                let line = |ui: &mut Ui, text: &str, font: FontId, color: Color32| {
                    let g = ui.painter().layout(text.to_string(), font, color, w - 24.0);
                    let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
                    ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.top()), g, color);
                };
                let svg_icon = |ui: &mut Ui, name: &str, svg: &'static [u8]| {
                    let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
                    egui::Image::from_bytes(format!("bytes://{name}.svg"), svg).tint(t.header_primary).paint_at(ui, Rect::from_center_size(r.center(), vec2(20.0, 20.0)));
                    ui.add_space(8.0);
                };
                if dropping {
                    svg_icon(ui, "file-up", FILE_UP_SVG);
                    line(ui, "Drop here to upload", FontId::proportional(16.0), t.header_primary);
                    ui.add_space(24.0);
                } else if f.files.len() >= f.max {
                    svg_icon(ui, "circle-check", CIRCLE_CHECK_SVG);
                    line(ui, "File upload limit reached", FontId::proportional(16.0), t.header_primary);
                    ui.add_space(8.0);
                    line(ui, "Remove some files to upload new ones.", FontId::proportional(12.0), t.text_muted);
                    ui.add_space(24.0);
                } else {
                    svg_icon(ui, "file-up", FILE_UP_SVG);
                    // "Drop files here or browse", "browse" opening the file dialog.
                    let font = FontId::proportional(16.0);
                    let lead = ui.painter().layout_no_wrap(crate::i18n::tr(if f.max == 1 { "Drop file here or " } else { "Drop files here or " }).to_string(), font.clone(), t.text_muted);
                    let link = ui.painter().layout_no_wrap(crate::i18n::tr("browse").into(), font, t.text_link);
                    let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
                    let x = r.center().x - (lead.size().x + link.size().x) / 2.0;
                    let link_rect = Rect::from_min_size(pos2(x + lead.size().x, r.top()), link.size());
                    let browse = ui.interact(link_rect, egui::Id::new(("bot_modal_browse", index)), if busy { Sense::hover() } else { Sense::click() });
                    if browse.hovered() && !busy {
                        ui.painter().hline(link_rect.x_range(), link_rect.bottom() - 1.0, Stroke::new(1.0_f32, t.text_link));
                    }
                    ui.painter().galley(pos2(x, r.top()), lead, t.text_muted);
                    ui.painter().galley(link_rect.min, link, t.text_link);
                    if browse.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        let mut dialog = rfd::FileDialog::new().set_title(if f.max == 1 { "Upload File" } else { "Upload Files" });
                        if !f.exts.is_empty() {
                            dialog = dialog.add_filter(f.types.as_deref().unwrap_or("Files"), &f.exts);
                        }
                        let picked = if f.max == 1 { dialog.pick_file().map(|p| vec![p]) } else { dialog.pick_files() };
                        f.add(picked.unwrap_or_default());
                    }
                    ui.add_space(8.0);
                    line(ui, &f.subtitle(), FontId::proportional(12.0), t.text_muted);
                    ui.add_space(24.0);
                }
                if !f.files.is_empty() {
                    // Two columns, 8 px apart, 12 px in from the box.
                    let col = (w - 24.0 - 8.0) / 2.0;
                    let rows = f.files.len().div_ceil(2);
                    let (area, _) = ui.allocate_exact_size(vec2(w, rows as f32 * 50.0 - 8.0 + 12.0), Sense::hover());
                    for (k, path) in f.files.iter().enumerate() {
                        let min = pos2(area.left() + 12.0 + (k % 2) as f32 * (col + 8.0), area.top() + (k / 2) as f32 * 50.0);
                        if file_chip(ui, t, Rect::from_min_size(min, vec2(col, 42.0)), egui::Id::new(("bot_modal_file", index, k)), path, false, busy) {
                            remove = Some(k);
                        }
                    }
                }
            });
    }
    if let Some(k) = remove {
        f.files.remove(k);
        f.error = None;
    }
    if let Some(e) = &f.error {
        ui.add_space(8.0);
        ui.label(RichText::new(e).size(14.0).color(t.danger));
    }
}

/// A picked file: its icon and name, with a remove button over its corner
/// while hovered. `large`: a one-file field's. True when removed.
fn file_chip(ui: &mut Ui, t: &Theme, r: Rect, id: egui::Id, path: &std::path::Path, large: bool, busy: bool) -> bool {
    ui.painter().rect(r, 8.0, t.bg_floating, Stroke::new(1.0_f32, t.border_subtle));
    let icon_size = if large { 32.0 } else { 24.0 };
    let icon_rect = Rect::from_min_size(pos2(r.left() + 9.0, r.center().y - icon_size / 2.0), vec2(icon_size, icon_size));
    ui.painter().text(icon_rect.center(), Align2::CENTER_CENTER, icon::FILE, icon_font(icon_size * 0.8), t.interactive_normal);
    let font = medium(if large { 16.0 } else { 12.0 });
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Unknown file".into());
    let x = icon_rect.right() + 12.0;
    let name = super::elide_text_emoji(ui, &name, &font, r.right() - 9.0 - x);
    super::paint_text_emoji(ui, &ui.painter_at(r), pos2(x, r.center().y), &name, font, t.header_primary);
    // Discord's mini popover: a trash button, 6 px out past the corner.
    let pop = Rect::from_min_size(pos2(r.right() - 22.0, r.top() - 6.0), vec2(28.0, 28.0));
    if busy || !ui.rect_contains_pointer(r.union(pop)) {
        return false;
    }
    let b = ui.interact(pop, id, Sense::click());
    ui.painter().rect(pop, 8.0, t.surface_high, Stroke::new(1.0_f32, t.border_subtle));
    if b.hovered() {
        ui.painter().rect_filled(pop.shrink(2.0), 6.0, t.bg_hover);
    }
    ui.painter().text(pop.center(), Align2::CENTER_CENTER, icon::DELETE, icon_font(16.0), if b.hovered() { t.danger } else { t.interactive_normal });
    b.on_hover_text(crate::i18n::tr("Remove")).on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(v: Value) -> Field {
        let c: Component = serde_json::from_value(v).unwrap();
        text_field(&c, None, String::new(), None, true)
    }

    #[test]
    fn fields_without_required_are_optional() {
        // #49: Discord's client lets these be left empty.
        assert!(field_ready(&input(json!({ "type": 4, "custom_id": "url", "style": 1 }))));
        assert!(field_ready(&input(json!({ "type": 4, "custom_id": "url", "required": false }))));
        assert!(field_ready(&input(json!({ "type": 4, "custom_id": "a", "min_length": 5 }))));
        assert!(!field_ready(&input(json!({ "type": 4, "custom_id": "text", "required": true }))));
    }

    fn files(v: Value) -> FileField {
        let c: Component = serde_json::from_value(v.clone()).unwrap();
        FileField::new(&c, &v, String::new(), None, "20 MB".into())
    }

    #[test]
    fn file_fields_take_what_discord_takes() {
        let mut f = files(json!({ "type": 19, "custom_id": "f", "max_values": 2, "file_types": [".PDF", "image"] }));
        assert_eq!(f.types.as_deref(), Some("image or .PDF"));
        assert_eq!(f.subtitle(), "Upload up to 2 image or .PDF files under 20 MB.");
        f.add(vec!["notes.txt".into()]);
        assert!(f.files.is_empty() && f.error.is_some());
        f.add(vec!["a.pdf".into(), "b.PNG".into()]);
        assert_eq!(f.files.len(), 2);
        f.add(vec!["c.png".into()]);
        assert_eq!((f.files.len(), f.error.as_deref()), (2, Some("Too many uploads! You can upload up to 2 files.")));
        assert!(field_ready(&Field::Files(f)));
    }

    #[test]
    fn file_field_limits() {
        // Optional and empty is fine; fewer than `min_values` isn't.
        let mut f = files(json!({ "type": 19, "custom_id": "f", "min_values": 2, "max_values": 4 }));
        assert_eq!(f.subtitle(), "Upload 2\u{2013}4 files under 20 MB.");
        assert!(f.types.is_none() && field_ready(&Field::Files(files(json!({ "type": 19, "custom_id": "f", "min_values": 2, "max_values": 4 })))));
        f.add(vec!["a.bin".into()]);
        assert!(!field_ready(&Field::Files(f)));
        let one = files(json!({ "type": 19, "custom_id": "f", "required": true }));
        assert_eq!(one.subtitle(), "Upload a file under 20 MB.");
        assert!(!field_ready(&Field::Files(one)));
        let kinds = files(json!({ "type": 19, "custom_id": "f", "file_types": ["audio", "video", ".zip", ".7z"] }));
        assert_eq!(kinds.types.as_deref(), Some("video, audio, .7z, or .zip"));
    }
}
