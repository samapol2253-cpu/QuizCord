//! What stops you talking in a server, as Discord web shows it in place of
//! the message box: rules screening and join applications (the member
//! verification form), the server's verification level (a verified email or
//! phone, account and membership age) and its verification role.

use super::button::{Alert, Button, Size};
use super::guild_menu::{dialog, footer, paint_check, radio_row};
use crate::app::RustCord;
use crate::store::{JoinRequest, SendGate, ACCOUNT_AGE_MINUTES, MEMBER_AGE_MINUTES};
use crate::style::{bold_font, Theme};
use discord::model::{Id, Message};
use eframe::egui::{self, pos2, vec2, Align, Align2, CursorIcon, FontId, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui};
use serde_json::{json, Value};
use std::time::Duration;

/// Discord's limits for a short and a paragraph answer.
const TEXT_MAX: usize = 150;
const PARAGRAPH_MAX: usize = 1000;

#[derive(Default)]
pub struct GateUi {
    form: Option<Form>,
    /// "Are you sure? Your progress will be lost." while closing a form
    /// with answers typed in.
    confirm_close: bool,
    /// "Are you sure?" before withdrawing the application to this server.
    withdraw: Option<Id>,
    /// The rejection (its reason, Reapply) for this server.
    rejected: Option<Id>,
    /// "Verification Email" after a resend, with the address it went to.
    resent: Option<String>,
    /// Requests sent from here, by server, still to be answered.
    sent: Vec<(Id, &'static str)>,
    /// The form to open again once this server's rejected request is gone.
    pub(super) reapply: Option<Id>,
    /// A server just joined: a server that takes applications opens its
    /// form as soon as it arrives (Discord web's INVITE_ACCEPT_SUCCESS).
    pub joined: Option<Id>,
    /// The invite each server you aren't in was joined from: its form is
    /// fetched with it (Discord web's InviteStore.getInviteKeyForGuildId).
    pub invite_codes: std::collections::HashMap<Id, String>,
}

/// The member verification form of one server.
struct Form {
    guild: Id,
    /// None while it loads.
    version: Option<String>,
    fields: Vec<Field>,
    error: Option<String>,
}

struct Field {
    /// Discord's field as it came (sent back with `response` set).
    raw: Value,
    kind: Kind,
    label: String,
    required: bool,
    /// The rules (TERMS) or the choices (MULTIPLE_CHOICE).
    items: Vec<String>,
    agreed: bool,
    text: String,
    choice: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Terms,
    Text,
    Paragraph,
    Choice,
    /// One RustCord doesn't know: shown as nothing and sent back as it came.
    Other,
}

impl Field {
    fn parse(v: &Value) -> Self {
        let kind = match v["field_type"].as_str() {
            Some("TERMS") => Kind::Terms,
            Some("TEXT_INPUT") => Kind::Text,
            Some("PARAGRAPH") => Kind::Paragraph,
            Some("MULTIPLE_CHOICE") => Kind::Choice,
            _ => Kind::Other,
        };
        let list = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
        let items = if kind == Kind::Choice { list("choices") } else { list("values") };
        Field {
            raw: v.clone(),
            kind,
            label: v["label"].as_str().unwrap_or_default().to_string(),
            required: v["required"].as_bool().unwrap_or(false),
            items,
            agreed: v["response"].as_bool().unwrap_or(false),
            text: v["response"].as_str().unwrap_or_default().to_string(),
            choice: v["response"].as_u64().map(|n| n as usize),
        }
    }

    /// Discord web's check (module 709977): a required field needs an
    /// answer; a typed one more than spaces.
    fn valid(&self) -> bool {
        !self.required
            || match self.kind {
                Kind::Terms => self.agreed,
                Kind::Text | Kind::Paragraph => !self.text.trim().is_empty(),
                Kind::Choice => self.choice.is_some(),
                Kind::Other => true,
            }
    }

    fn with_response(&self) -> Value {
        let mut v = self.raw.clone();
        v["response"] = match self.kind {
            Kind::Terms => json!(self.agreed),
            Kind::Text | Kind::Paragraph => json!(self.text),
            Kind::Choice => self.choice.map_or(Value::Null, |c| json!(c)),
            Kind::Other => return v,
        };
        v
    }
}

/// HH:MM:SS left until `deadline` (Discord's countdown, with days only when
/// there are some).
fn countdown(deadline: i64, now: i64) -> String {
    let left = ((deadline - now).max(0) + 999) / 1000;
    let (d, h, m, s) = (left / 86_400, left / 3600 % 24, left / 60 % 60, left % 60);
    if d > 0 {
        format!("{d:02}:{h:02}:{m:02}:{s:02}")
    } else {
        format!("{h:02}:{m:02}:{s:02}")
    }
}

fn now_ms() -> i64 {
    crate::app::now_ms() as i64
}

/// Discord's notice in place of the message box (CSS `wrapper_ST_Y69`): a
/// 32 px row with 12 px above and below, 8 px corners, the low surface with
/// a subtle edge; a 16 px semibold title over a 12 px muted line on the
/// left, a small button 12 px from the right, then a monospaced countdown.
/// True when the button was clicked.
pub(super) fn notice_bar(ui: &mut Ui, t: &Theme, id: &'static str, title: &str, subtitle: Option<&str>, button: Option<(&str, bool)>, countdown: Option<&str>) -> bool {
    let mut clicked = false;
    egui::TopBottomPanel::bottom(id)
        .show_separator_line(false)
        .frame(Frame::none().fill(t.page(t.bg_primary)).inner_margin(Margin { left: 16.0, right: 16.0, top: 4.0, bottom: 12.0 }))
        .show_inside(ui, |ui| {
            Frame::none().fill(t.input_bg).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin { left: 16.0, right: 0.0, top: 12.0, bottom: 12.0 }).show(ui, |ui| {
                ui.set_min_height(32.0);
                ui.horizontal_centered(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(c) = countdown {
                            ui.add_space(16.0);
                            ui.label(RichText::new(c).font(FontId::monospace(14.0)).color(t.text_muted));
                        }
                        if let Some((label, primary)) = button {
                            ui.add_space(12.0);
                            let b = if primary { Button::primary(label) } else { Button::secondary(label) };
                            clicked = b.size(Size::Sm).show(ui, t).clicked();
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(RichText::new(title).font(bold_font(16.0)).color(t.header_primary)).wrap());
                                if let Some(s) = subtitle {
                                    ui.label(RichText::new(s).size(12.0).color(t.text_muted));
                                }
                            });
                        });
                    });
                });
            });
        });
    clicked
}

impl RustCord {
    /// The notice for `gate` in server `g`, in place of the message box.
    pub(super) fn gate_notice(&mut self, ui: &mut Ui, t: &Theme, g: Id, gate: SendGate) {
        let tr = crate::i18n::tr;
        let now = now_ms();
        let clock;
        let role;
        let mins;
        let (title, subtitle, button, count): (&str, Option<&str>, Option<(&str, bool)>, Option<&str>) = match gate {
            SendGate::NotClaimed => (tr("You must claim and verify your account before you can send messages in this server."), None, Some(("Claim Account", false)), None),
            SendGate::Screening => (tr("You must complete a few more steps before you can talk."), None, Some(("Complete", true)), None),
            SendGate::Submitted => (tr("Your application to join the server is awaiting review."), Some(tr("You'll get notified when there's an update.")), Some(("Withdraw Application", false)), None),
            SendGate::Rejected => (tr("Your application to join the server has been rejected."), None, Some(("Learn more", false)), None),
            SendGate::MissingRole(r) => {
                let name = self.store.guilds.get(&g).and_then(|gs| gs.guild.roles.iter().find(|x| x.id == r)).map_or_else(String::new, |x| x.name.clone());
                role = crate::i18n::trf("You must have the {roleName} role before you can send messages in this server.", &[("roleName", &format!("@{name}"))]);
                (role.as_str(), None, None, None)
            }
            SendGate::Phone => (tr("You must verify your identity by phone before you can send messages in this server."), None, Some(("Verify Phone", false)), None),
            SendGate::Email => (tr("You must verify your account before you can send messages in this server."), None, Some(("Resend Verification Email", false)), None),
            SendGate::NewMember(deadline) => {
                mins = crate::i18n::trf("You must be a member for at least {min} minutes to send messages in this server.", &[("min", &MEMBER_AGE_MINUTES)]);
                clock = countdown(deadline, now);
                (mins.as_str(), None, None, Some(clock.as_str()))
            }
            SendGate::NewAccount(deadline) => {
                mins = crate::i18n::trf("Your account must be at least {min} minutes old to send messages in this server.", &[("min", &ACCOUNT_AGE_MINUTES)]);
                clock = countdown(deadline, now);
                (mins.as_str(), None, None, Some(clock.as_str()))
            }
        };
        if count.is_some() {
            // The clock ticks; the notice goes when it reaches zero.
            ui.ctx().request_repaint_after(Duration::from_millis(1000 - (now % 1000) as u64));
        }
        if !notice_bar(ui, t, "gate_notice", title, subtitle, button, count) {
            return;
        }
        match gate {
            SendGate::Screening => self.open_screening(g),
            SendGate::NotClaimed if self.store.screening(g) => self.open_screening(g),
            SendGate::NotClaimed => {
                // An email (or phone) set in My Account claims the account.
                self.settings_tab = crate::app::SettingsTab::Account;
                self.settings_open = true;
            }
            SendGate::Submitted => self.gate.withdraw = Some(g),
            SendGate::Rejected => self.gate.rejected = Some(g),
            SendGate::Phone => self.open_discord(ui, "verify your phone number"),
            SendGate::Email => self.api("gate:resend", reqwest::Method::POST, "/auth/verify/resend", None),
            SendGate::MissingRole(_) | SendGate::NewMember(_) | SendGate::NewAccount(_) => {}
        }
    }

    /// Sends a join request change for `g`, answered in [`Self::gate_answers`].
    /// A request of this `kind` sent from here for `g` hasn't been answered yet.
    pub(super) fn gate_busy(&self, g: Id, kind: &str) -> bool {
        self.gate.sent.iter().any(|(s, k)| *s == g && *k == kind)
    }

    pub(super) fn gate_send(&mut self, g: Id, kind: &'static str, method: reqwest::Method, path: String) {
        self.api(&format!("gate:{kind}:{g}"), method, path, None);
        self.gate.sent.push((g, kind));
    }

    /// Rules screening stops sending, reacting and joining voice there: in
    /// Discord web each opens the form instead. True when it did.
    pub fn screening_stops(&mut self, g: Option<Id>) -> bool {
        let Some(g) = g.filter(|g| self.store.screening(*g)) else { return false };
        self.open_screening(g);
        true
    }

    /// Opens the member verification form of `g` (Discord web's
    /// fetchVerificationForm: `with_guild` only for non-members, with the
    /// invite they came from).
    pub fn open_screening(&mut self, g: Id) {
        if self.gate.form.as_ref().is_some_and(|f| f.guild == g) {
            return;
        }
        self.gate.form = Some(Form { guild: g, version: None, fields: Vec::new(), error: None });
        let outside = !self.store.guilds.contains_key(&g);
        let mut path = format!("/guilds/{g}/member-verification?with_guild={outside}");
        if let Some(code) = self.gate.invite_codes.get(&g) {
            path.push_str(&format!("&invite_code={}", crate::invites::base_code(code)));
        }
        self.api(&format!("gate:form:{g}"), reqwest::Method::GET, path, None);
    }

    /// Discord's answer to accepting an invite to a server that takes
    /// applications (INVITE_ACCEPT_SUCCESS with a `join_request`): the
    /// server waits in Pending Applications and its page opens, with the
    /// form when Discord wants it filled in.
    pub fn invite_application(&mut self, key: &str, invite: &Value) {
        let (Some(guild), Some(request)) = (invite["guild"].as_object(), invite["join_request"].as_object()) else { return };
        let Some(g) = Id::from_value(&invite["guild"]["id"]) else { return };
        let mut request = Value::Object(request.clone());
        if request.get("guild_id").is_none() {
            request["guild_id"] = json!(g.to_string());
        }
        self.store.join_request_update(&request);
        self.store.join_request_guild_update(&Value::Object(guild.clone()));
        self.gate.invite_codes.insert(g, key.to_string());
        if self.store.guilds.contains_key(&g) {
            return;
        }
        log::info!("invite: the server takes applications");
        self.select_guild(Some(g));
        if invite["show_verification_form"].as_bool().unwrap_or(false) || self.store.join_requests.get(&g).is_some_and(|r| r.status == "STARTED") {
            self.open_screening(g);
        }
    }

    pub(super) fn gate_dialogs_ui(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        self.gate_answers();
        if let Some(g) = self.gate.joined.filter(|g| self.store.guilds.contains_key(g)) {
            self.gate.joined = None;
            let applications = self.store.guilds.get(&g).is_some_and(|gs| gs.guild.has_feature("MEMBER_VERIFICATION_MANUAL_APPROVAL"));
            let started = self.store.join_requests.get(&g).is_none_or(|r| r.status == "STARTED");
            if applications && started && self.store.screening(g) {
                self.open_screening(g);
            }
        }
        if self.gate.form.is_some() {
            self.screening_form(ctx, &t);
        }
        if let Some(g) = self.gate.withdraw {
            let answer = Alert::new("gate_withdraw", crate::i18n::tr("Are you sure?"), Button::primary("Confirm"))
                .subtitle(crate::i18n::tr("If you want to join in the future, you\u{2019}ll have to apply again."))
                .show(ctx, &t, |_| {});
            if answer.confirm {
                self.gate_send(g, "withdraw", reqwest::Method::DELETE, format!("/guilds/{g}/requests/@me"));
            }
            if answer.confirm || answer.cancel {
                self.gate.withdraw = None;
            }
        }
        if let Some(g) = self.gate.rejected {
            self.rejection_dialog(ctx, &t, g);
        }
        if let Some(email) = self.gate.resent.clone() {
            let body = crate::i18n::trf("We have sent you a new verification email to {email}, please check both your inbox and spam folder.", &[("email", &email)]);
            let answer = Alert::new("gate_resent", crate::i18n::tr("Verification Email"), Button::primary("Okay")).subtitle(&body).cancel("Change Email").enter_confirms().show(ctx, &t, |_| {});
            if answer.cancel && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.settings_tab = crate::app::SettingsTab::Account;
                self.settings_open = true;
            }
            if answer.confirm || answer.cancel {
                self.gate.resent = None;
            }
        }
        self.welcome_ui(ctx, &t);
    }

    /// Answers to the requests above.
    fn gate_answers(&mut self) {
        if let Some(result) = self.api_take("gate:resend") {
            match result {
                Ok(_) => self.gate.resent = Some(self.store.account_email.clone().unwrap_or_default()),
                Err(e) => self.toast(e, true),
            }
        }
        if let Some(form) = &self.gate.form {
            let g = form.guild;
            if let Some(result) = self.api_take(&format!("gate:form:{g}")) {
                match result {
                    Ok(v) => {
                        if v["guild"].is_object() {
                            self.store.join_request_guild_update(&v["guild"]);
                        }
                        let fields: Vec<Field> = v["form_fields"].as_array().into_iter().flatten().map(Field::parse).collect();
                        if fields.is_empty() {
                            // Nothing to fill in (the server turned the form off).
                            self.gate.form = None;
                        } else if let Some(f) = self.gate.form.as_mut() {
                            f.version = Some(v["version"].as_str().unwrap_or_default().to_string());
                            f.fields = fields;
                        }
                    }
                    Err(e) => {
                        self.gate.form = None;
                        self.toast(e, true);
                    }
                }
            }
            if let Some(result) = self.api_take(&format!("gate:submit:{g}")) {
                match result {
                    Ok(v) => {
                        let mut r = v;
                        if r.get("guild_id").is_none() {
                            r["guild_id"] = json!(g.to_string());
                        }
                        self.store.join_request_update(&r);
                        // An application to a server you aren't in: Discord
                        // points at Pending Applications (its coachmark).
                        let questions = self.gate.form.as_ref().is_some_and(|f| f.fields.iter().any(|f| f.kind != Kind::Terms));
                        if questions && !self.store.guilds.contains_key(&g) {
                            self.applications.coachmark = Some((g, std::time::Instant::now() + Duration::from_millis(200)));
                        }
                        // A rules-only form lets you in at once: Discord's
                        // member update follows; meanwhile you can talk.
                        if self.store.join_requests.get(&g).is_none_or(|r| r.status == "APPROVED") {
                            if let Some(m) = self.store.my_member.get_mut(&g) {
                                m.pending = false;
                            }
                        }
                        self.gate.form = None;
                    }
                    Err(e) => {
                        let changed = e.contains("form_fields") || e.contains("version");
                        let e = if changed { crate::i18n::tr("This server's requirements have changed. Please close this and try again.").to_string() } else { e };
                        if let Some(f) = self.gate.form.as_mut() {
                            f.error = Some(e);
                        }
                    }
                }
            }
        }
        let mut i = 0;
        while i < self.gate.sent.len() {
            let (g, kind) = self.gate.sent[i];
            let Some(result) = self.api_take(&format!("gate:{kind}:{g}")) else {
                i += 1;
                continue;
            };
            self.gate.sent.swap_remove(i);
            match Some(result) {
                Some(Ok(v)) if kind == "reset" => {
                    let mut r = v;
                    if r.get("guild_id").is_none() {
                        r["guild_id"] = json!(g.to_string());
                    }
                    self.store.join_request_update(&r);
                    // Reapply on an application's page: the form again.
                    if self.gate.form.is_none() && self.gate.reapply.take() == Some(g) {
                        self.open_screening(g);
                    }
                }
                Some(Ok(_)) => {
                    self.store.join_requests.remove(&g);
                    if kind == "withdraw" && self.gate.form.is_none() && self.gate.reapply.take() == Some(g) {
                        self.open_screening(g);
                    }
                }
                Some(Err(e)) if kind != "ack" => self.toast(e, true),
                _ => {}
            }
        }
    }

    /// Discord's member verification modal: the server's questions and its
    /// rules to agree to, then Submit (a PUT of every field with its answer).
    fn screening_form(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut form) = self.gate.form.take() else { return };
        let g = form.guild;
        let name = self.store.guilds.get(&g).map(|gs| gs.guild.name.clone()).or_else(|| self.store.join_request_guilds.get(&g).map(|j| j.name.clone())).unwrap_or_default();
        let manual = form.fields.iter().any(|f| f.kind != Kind::Terms);
        let title = if manual { crate::i18n::trf("Answer a few questions to join {guildName}", &[("guildName", &name)]) } else { crate::i18n::tr("Before you can talk here...").to_string() };
        let subtitle = if manual { "The server admin will get back to you shortly after you submit." } else { "You\u{2019}ll need to complete the required steps below." };
        let busy = self.api_busy(&format!("gate:submit:{g}"));
        let invalid = form.fields.iter().any(|f| !f.valid());
        let terms_invalid = form.fields.iter().any(|f| f.kind == Kind::Terms && !f.valid());
        // The server's verification level (for forms without questions).
        let unverified = !manual && self.store.account_checks.is_some_and(|a| self.store.guilds.get(&g).is_some_and(|gs| match gs.guild.verification_level {
            0 => false,
            4 => !a.phone,
            _ => !a.verified && !a.phone,
        }));
        let mut submit = false;
        let mut verify = None;
        let rules_channel = Message { guild_id: Some(g), ..Default::default() };
        let mut actions = Vec::new();
        let closed = dialog(ctx, t, &title, Some(subtitle), 520.0, |ui| {
            if form.version.is_none() {
                super::chat_placeholder::text_rows(ui, 3, t.text_normal, 7);
                return;
            }
            if unverified {
                verify = self.verification_row(ui, t, g);
                ui.add_space(16.0);
            }
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height() - 320.0).max(200.0)).auto_shrink([false, true]).show(ui, |ui| {
                for (i, f) in form.fields.iter_mut().enumerate() {
                    if f.kind == Kind::Other {
                        continue;
                    }
                    let label = if f.kind == Kind::Terms { crate::i18n::tr("Agree to rules").to_string() } else { f.label.clone() };
                    ui.label(RichText::new(label).size(16.0).color(t.header_primary));
                    ui.add_space(8.0);
                    match f.kind {
                        Kind::Terms => {
                            Frame::none().fill(t.input_bg).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::same(12.0)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for (n, rule) in f.items.iter().enumerate() {
                                    ui.horizontal_top(|ui| {
                                        ui.label(RichText::new(format!("{}.", n + 1)).size(16.0).color(t.text_muted));
                                        ui.vertical(|ui| self.render_markdown_sized(ui, &rules_channel, rule, 16.0, t.text_normal, &mut actions));
                                    });
                                    ui.add_space(8.0);
                                }
                            });
                            ui.add_space(12.0);
                            let (row, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                            paint_check(ui, t, Rect::from_min_size(pos2(row.left(), row.center().y - 12.0), vec2(24.0, 24.0)), f.agreed);
                            ui.painter().text(pos2(row.left() + 34.0, row.center().y), Align2::LEFT_CENTER, crate::i18n::tr("I have read and agree to the rules"), FontId::proportional(16.0), t.text_normal);
                            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                f.agreed = !f.agreed;
                            }
                        }
                        Kind::Text | Kind::Paragraph => {
                            let max = if f.kind == Kind::Text { TEXT_MAX } else { PARAGRAPH_MAX };
                            Frame::none().fill(t.input_bg).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
                                let hint = RichText::new(crate::i18n::tr("Enter your answer")).color(t.text_muted);
                                let edit = if f.kind == Kind::Text { egui::TextEdit::singleline(&mut f.text) } else { egui::TextEdit::multiline(&mut f.text).desired_rows(3) };
                                let r = ui.add(edit.id(egui::Id::new(("gate_field", g, i))).frame(false).char_limit(max).hint_text(hint).font(FontId::proportional(16.0)).text_color(t.text_normal).desired_width(f32::INFINITY));
                                if i == 0 && !ui.memory(|m| m.focused().is_some()) {
                                    r.request_focus();
                                }
                            });
                            if f.kind == Kind::Paragraph {
                                let left = max.saturating_sub(f.text.chars().count());
                                ui.with_layout(Layout::right_to_left(Align::Min), |ui| ui.label(RichText::new(left.to_string()).size(12.0).color(t.text_muted)));
                            }
                        }
                        Kind::Choice => {
                            for (c, choice) in f.items.iter().enumerate() {
                                if radio_row(ui, t, choice, f.choice == Some(c)) {
                                    f.choice = Some(c);
                                }
                            }
                        }
                        Kind::Other => {}
                    }
                    ui.add_space(20.0);
                }
            });
            if let Some(e) = &form.error {
                ui.label(RichText::new(e).size(12.0).color(t.danger));
                ui.add_space(8.0);
            }
            if manual {
                ui.label(RichText::new(crate::i18n::tr("Make sure you have not entered your password or any other sensitive information.")).size(12.0).color(t.text_normal));
                ui.label(RichText::new(crate::i18n::tr("By applying, you give the server admins permission to message you regarding your application.")).size(12.0).color(t.text_normal));
                ui.add_space(12.0);
            }
            footer(ui, |ui| {
                let blocked = invalid || (unverified && !manual);
                let r = Button::primary("Submit").enabled(!blocked && !busy).show(ui, t);
                if blocked && manual {
                    let why = if terms_invalid { "All required fields must be filled, including agreeing to the rules." } else { "All required fields must be filled." };
                    r.clone().on_disabled_hover_text(crate::i18n::tr(why));
                }
                submit = r.clicked();
            });
        });
        for a in actions {
            if let super::chat::UiAction::Reveal(id, k) = a {
                self.reveal(id, k);
            }
        }
        match verify {
            // (RustCord has no phone verification: Discord's site does it.)
            Some(true) => {
                ctx.open_url(egui::OpenUrl::new_tab("https://discord.com/channels/@me"));
                let what = crate::i18n::tr("verify your phone number");
                self.toast(crate::i18n::trf("Opened discord.com: {what} there.", &[("what", &what)]), false);
            }
            Some(false) => self.api("gate:resend", reqwest::Method::POST, "/auth/verify/resend", None),
            None => {}
        }
        if submit {
            let body = json!({ "version": form.version.clone().unwrap_or_default(), "form_fields": form.fields.iter().map(Field::with_response).collect::<Vec<_>>() });
            form.error = None;
            self.api(&format!("gate:submit:{g}"), reqwest::Method::PUT, format!("/guilds/{g}/requests/@me"), Some(body));
        }
        if self.gate.confirm_close {
            let answer = Alert::new("gate_close", crate::i18n::tr("Are you sure? Your progress will be lost."), Button::critical("Close Anyway")).order(egui::Order::Debug).show(ctx, t, |_| {});
            if answer.confirm {
                self.gate.confirm_close = false;
                return;
            }
            if answer.cancel {
                self.gate.confirm_close = false;
            }
        } else if closed {
            // Typed answers ask first (ticking the rules doesn't).
            let typed = form.fields.iter().any(|f| matches!(f.kind, Kind::Text | Kind::Paragraph | Kind::Choice) && (!f.text.trim().is_empty() || f.choice.is_some()));
            if !typed {
                return;
            }
            self.gate.confirm_close = true;
        }
        self.gate.form = Some(form);
    }

    /// The form's email or phone step (Discord's verification row): what the
    /// server's verification level asks for, with Verify.
    fn verification_row(&mut self, ui: &mut Ui, t: &Theme, g: Id) -> Option<bool> {
        let phone = self.store.guilds.get(&g).is_some_and(|gs| gs.guild.verification_level >= 4);
        let text = if phone { "Verify your phone number." } else { "Verify your email." };
        let mut clicked = false;
        Frame::none().fill(t.input_bg).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::symmetric(16.0, 12.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::tr(text)).size(16.0).color(t.text_normal));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| clicked = Button::primary("Verify").size(Size::Sm).show(ui, t).clicked());
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new(crate::i18n::tr("Your email and phone number will not be shared with the community staff.")).size(12.0).color(t.text_normal));
        clicked.then_some(phone)
    }

    /// "Your application to join {guildName} has been denied." with the
    /// server's reason, Reapply and Okay.
    fn rejection_dialog(&mut self, ctx: &egui::Context, t: &Theme, g: Id) {
        let name = self.store.guilds.get(&g).map(|gs| gs.guild.name.clone());
        let title = match &name {
            Some(n) => crate::i18n::trf("Your application to join {guildName} has been denied.", &[("guildName", n)]),
            None => crate::i18n::tr("Your application to join the server has been denied.").to_string(),
        };
        let reason = self.store.join_requests.get(&g).and_then(|r: &JoinRequest| r.rejection_reason.clone());
        let (mut okay, mut reapply) = (false, false);
        let closed = dialog(ctx, t, &title, None, 440.0, |ui| {
            if let Some(reason) = &reason {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(crate::i18n::tr("Reason:")).font(crate::style::medium(16.0)).color(t.header_primary));
                    ui.label(RichText::new(reason).font(crate::style::medium(16.0)).color(t.text_normal));
                });
                ui.add_space(20.0);
            }
            footer(ui, |ui| {
                okay = Button::critical("Okay").show(ui, t).clicked();
                ui.add_space(8.0);
                reapply = Button::secondary("Reapply").show(ui, t).clicked();
            });
        });
        if reapply {
            // Still waiting in the server: the old request goes and the form
            // opens again; otherwise Discord starts a fresh request.
            if self.store.screening(g) {
                self.gate.reapply = Some(g);
                self.gate_send(g, "withdraw", reqwest::Method::DELETE, format!("/guilds/{g}/requests/@me"));
            } else {
                self.gate_send(g, "reset", reqwest::Method::POST, format!("/guilds/{g}/requests/@me"));
            }
        }
        if okay || reapply || closed {
            self.gate.rejected = None;
        }
    }

    /// "Welcome to {guildName}!" once the server approves your application,
    /// shown in its channels; closing it tells Discord you saw it.
    fn welcome_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(g) = self.current_guild.filter(|g| self.store.join_requests.get(g).is_some_and(|r| r.status == "APPROVED" && !r.seen)) else { return };
        let name = self.store.guilds.get(&g).map_or_else(String::new, |gs| gs.guild.name.clone());
        let title = crate::i18n::trf("Welcome to {guildName}!", &[("guildName", &name)]);
        let answer = Alert::new("gate_welcome", &title, Button::primary("Okay")).subtitle(crate::i18n::tr("You're all set. Jump in and say hi.")).enter_confirms().show(ctx, t, |_| {});
        if answer.confirm || answer.cancel {
            if let Some(id) = self.store.join_requests.get(&g).and_then(|r| r.id) {
                self.gate_send(g, "ack", reqwest::Method::POST, format!("/guilds/{g}/requests/{id}/ack"));
            }
            self.store.join_requests.remove(&g);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_reads_like_discords() {
        assert_eq!(countdown(65_000, 0), "00:01:05");
        assert_eq!(countdown(1, 0), "00:00:01");
        assert_eq!(countdown(0, 5), "00:00:00");
        assert_eq!(countdown(90_061_000, 0), "01:01:01:01");
    }

    #[test]
    fn fields_answer_as_discord_checks() {
        let mut terms = Field::parse(&json!({ "field_type": "TERMS", "label": "Read and agree to the server rules", "values": ["Be nice", " "], "required": true }));
        assert_eq!(terms.items, ["Be nice"]);
        assert!(!terms.valid());
        terms.agreed = true;
        assert!(terms.valid());
        assert_eq!(terms.with_response()["response"], json!(true));
        let mut text = Field::parse(&json!({ "field_type": "PARAGRAPH", "label": "Why?", "required": true }));
        text.text = "   ".into();
        assert!(!text.valid());
        let choice = Field::parse(&json!({ "field_type": "MULTIPLE_CHOICE", "label": "Pick", "choices": ["a", "b"], "required": false }));
        assert!(choice.valid());
        assert_eq!(choice.with_response()["response"], Value::Null);
    }
}
