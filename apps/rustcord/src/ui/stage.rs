//! Stage channels, as Discord web has them: an audience that listens and
//! speakers on the Stage. Audience members raise a hand (Request to Speak);
//! Stage moderators start and end the Stage, set its topic, and bring people
//! up (Invite to Speak) or down (Move to Audience). While RustCord is in the
//! audience its microphone sends nothing.

use super::button::{Alert, Button};
use super::guild_menu::{dialog, footer, paint_check, secondary};
use super::{paint_avatar, paint_text_emoji};
use crate::app::RustCord;
use crate::store::StageRole;
use crate::style::{bold_font, overlay, Theme};
use discord::model::{channel_kind, permissions, Id};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Frame, Key, Margin, Rect, RichText, Sense, Stroke, Ui};
use serde_json::json;

/// Discord's Stage moderator permissions: all three (web module 233993).
const MODERATOR: u64 = permissions::MANAGE_CHANNELS | permissions::MUTE_MEMBERS | permissions::MOVE_MEMBERS;
const REQUEST_TO_SPEAK: u64 = 1 << 32;
const MENTION_EVERYONE: u64 = 1 << 17;
/// A Stage only the server's members can see (`GUILD_ONLY`).
const GUILD_ONLY: u8 = 2;
/// The topic's length limit in Discord's Start Stage dialog.
const TOPIC_MAX: usize = 120;
const HAND_SVG: &[u8] = include_bytes!("../../assets/call/hand-request-speak.svg");

#[derive(Default)]
pub struct StageUi {
    dialog: Option<StageDialog>,
    /// "You have been invited to speak." for this Stage.
    invite: Option<Id>,
    /// Ending a Stage: (channel, also disconnect) for Discord's confirmation.
    end: Option<(Id, EndPrompt)>,
    /// The Start Stage request in flight: its channel (then you go on Stage).
    starting: Option<Id>,
    /// Your own last role on the Stage you're in, to notice an invite.
    my_role: Option<(Id, StageRole)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EndPrompt {
    /// "End Stage for Everyone": Cancel / End Stage.
    Everyone,
    /// The last moderator on Stage disconnects: just leave, or end it too.
    Disconnecting,
}

/// Discord's Start Stage / Edit Stage dialog.
struct StageDialog {
    channel: Id,
    topic: String,
    notify: bool,
    editing: bool,
    focus: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageAct {
    /// Raise (true) or lower your hand.
    RequestToSpeak(Id, bool),
    /// Go on Stage (a moderator) or accept an invite.
    SpeakOnStage(Id),
    /// Leave the Stage for the audience (your own Move to Audience).
    LeaveStage(Id),
    InviteToSpeak(Id, Id),
    MoveToAudience(Id, Id),
    Start(Id),
    Edit(Id),
    End(Id),
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl RustCord {
    pub fn is_stage(&self, channel: Id) -> bool {
        self.store.channels.get(&channel).is_some_and(|c| c.kind == channel_kind::GUILD_STAGE_VOICE)
    }

    fn stage_perms(&self, channel: Id) -> u64 {
        let Some(c) = self.store.channels.get(&channel) else { return 0 };
        self.store.channel_perms(c).unwrap_or_else(|| c.guild_id.map_or(0, |g| self.store.guild_perms(g)))
    }

    /// Can you moderate this Stage (Discord's isModerator)?
    pub fn stage_moderator(&self, channel: Id) -> bool {
        self.is_stage(channel) && self.stage_perms(channel) & MODERATOR == MODERATOR
    }

    /// `user`'s role on the Stage `channel`, if they're in it.
    pub fn stage_role(&self, channel: Id, user: Id) -> Option<StageRole> {
        (self.is_stage(channel) && self.store.voice.get(&channel).is_some_and(|l| l.contains(&user))).then(|| self.store.voice_flags_in(channel, user).stage_role())
    }

    /// The Stage you're in, with your role there.
    pub fn my_stage(&self) -> Option<(Id, StageRole)> {
        let channel = self.voice.as_ref().map(|v| v.channel).filter(|c| self.is_stage(*c))?;
        Some((channel, self.stage_role(channel, self.store.me_id()?)?))
    }

    /// After a voice state: your microphone follows the Stage (nothing sent
    /// from the audience), and a moderator's invite opens Discord's prompt.
    pub(crate) fn stage_voice_state(&mut self, d: &serde_json::Value) {
        let me = self.store.me_id();
        if me.is_none() || Id::from_value(&d["user_id"]) != me {
            return;
        }
        self.sync_stage_mic();
    }

    /// Gate the microphone by your role on the Stage you're in (or open it
    /// up outside a Stage), and notice a new invite to speak.
    pub(crate) fn sync_stage_mic(&mut self) {
        let now = self.my_stage();
        let before = self.stage_ui.my_role;
        if now.map(|(_, r)| r) != before.map(|(_, r)| r) || now.map(|(c, _)| c) != before.map(|(c, _)| c) {
            let suppressed = now.is_some_and(|(_, r)| matches!(r, StageRole::Audience | StageRole::Requested | StageRole::Invited));
            let was = before.is_some_and(|(_, r)| matches!(r, StageRole::Audience | StageRole::Requested | StageRole::Invited));
            if suppressed != was || before.is_none() {
                self.backend.send(crate::backend::Command::VoiceSuppress(suppressed));
            }
            if let Some((channel, StageRole::Invited)) = now {
                if before != now {
                    self.stage_ui.invite = Some(channel);
                }
            }
            if now.is_none() {
                self.stage_ui.invite = None;
            }
            self.stage_ui.my_role = now;
        }
    }

    /// The Stage rows of a person's voice menu, as Discord web adds them
    /// (modules 451162, 281165): Speak on Stage / Invite to Speak, then
    /// Leave the Stage / Move to Audience.
    pub fn stage_user_items(&self, user: Id, channel: Id) -> Vec<(&'static str, StageAct)> {
        let Some(role) = self.stage_role(channel, user) else { return Vec::new() };
        let me = self.store.me_id() == Some(user);
        let moderator = self.stage_moderator(channel);
        let mut rows = Vec::new();
        if role != StageRole::Speaker {
            if me && (moderator || role == StageRole::Invited) {
                rows.push(("Speak on Stage", StageAct::SpeakOnStage(channel)));
            } else if !me && moderator {
                rows.push(("Invite to Speak", StageAct::InviteToSpeak(channel, user)));
            }
        }
        let can_mute = self.stage_perms(channel) & permissions::MUTE_MEMBERS != 0;
        if role == StageRole::Speaker && (me || can_mute) {
            rows.push(if me { ("Leave the Stage", StageAct::LeaveStage(channel)) } else { ("Move to Audience", StageAct::MoveToAudience(channel, user)) });
        }
        rows
    }

    fn stage_guild(&self, channel: Id) -> Option<Id> {
        self.store.channels.get(&channel).and_then(|c| c.guild_id)
    }

    /// Do it, with Discord web's requests (module 849736).
    pub fn stage_act(&mut self, act: StageAct) {
        use reqwest::Method;
        let me_path = |g: Id| format!("/guilds/{g}/voice-states/@me");
        match act {
            StageAct::RequestToSpeak(ch, on) => {
                let Some(g) = self.stage_guild(ch) else { return };
                let at = on.then(now_iso);
                self.api("stage:voice", Method::PATCH, me_path(g), Some(json!({ "request_to_speak_timestamp": at, "channel_id": ch.to_string() })));
            }
            StageAct::SpeakOnStage(ch) => {
                let Some(g) = self.stage_guild(ch) else { return };
                self.stage_ui.invite = None;
                self.api("stage:voice", Method::PATCH, me_path(g), Some(json!({ "suppress": false, "request_to_speak_timestamp": null, "channel_id": ch.to_string() })));
            }
            StageAct::LeaveStage(ch) => {
                let Some(g) = self.stage_guild(ch) else { return };
                // (The audience shares no camera or screen.)
                if self.camera.on.is_some() {
                    self.toggle_camera();
                }
                if self.go_live.is_some() {
                    self.stop_go_live();
                }
                self.api("stage:voice", Method::PATCH, me_path(g), Some(json!({ "suppress": true, "channel_id": ch.to_string(), "self_video": false, "self_stream": false })));
            }
            StageAct::InviteToSpeak(ch, user) => {
                let Some(g) = self.stage_guild(ch) else { return };
                self.api("stage:invite", Method::PATCH, format!("/guilds/{g}/voice-states/{user}"), Some(json!({ "suppress": false, "request_to_speak_timestamp": now_iso(), "channel_id": ch.to_string() })));
            }
            StageAct::MoveToAudience(ch, user) => {
                let Some(g) = self.stage_guild(ch) else { return };
                // (Discord web sends both.)
                let path = format!("/guilds/{g}/voice-states/{user}");
                self.api("stage:audience", Method::PATCH, path.clone(), Some(json!({ "suppress": true, "channel_id": ch.to_string() })));
                self.api("stage:audience-media", Method::PATCH, path, Some(json!({ "suppress": true, "channel_id": ch.to_string(), "self_video": false, "self_stream": false })));
            }
            StageAct::Start(ch) | StageAct::Edit(ch) => {
                let live = self.store.stage_instances.get(&ch).map(|s| s.topic.clone());
                let notify = live.is_none() && self.stage_perms(ch) & MENTION_EVERYONE != 0;
                self.stage_ui.dialog = Some(StageDialog { channel: ch, editing: live.is_some(), topic: live.unwrap_or_default(), notify, focus: true });
            }
            StageAct::End(ch) => self.stage_ui.end = Some((ch, EndPrompt::Everyone)),
        }
    }

    /// Joining `channel`: a Stage starts you in the audience, mic closed.
    pub(crate) fn stage_ui_joining(&mut self, channel: Id) {
        let stage = self.is_stage(channel);
        self.backend.send(crate::backend::Command::VoiceSuppress(stage));
        self.stage_ui.my_role = stage.then_some((channel, StageRole::Audience));
    }

    /// Leaving voice: no Stage, mic as your own mute says.
    pub(crate) fn stage_ui_joining_none(&mut self) {
        if self.stage_ui.my_role.take().is_some() {
            self.backend.send(crate::backend::Command::VoiceSuppress(false));
        }
        self.stage_ui.invite = None;
    }

    /// Hanging up on a Stage: the last moderator on it is asked whether to
    /// end it too (module 106044). True when that question opened.
    pub fn stage_disconnect_prompt(&mut self) -> bool {
        let Some((ch, StageRole::Speaker)) = self.my_stage() else { return false };
        if !self.store.stage_instances.contains_key(&ch) || !self.stage_moderator(ch) {
            return false;
        }
        // (Discord asks when no other moderator stays on Stage; RustCord
        // can't read others' permissions, so it asks when no one else does.)
        let me = self.store.me_id();
        let other_speakers = self.store.voice.get(&ch).into_iter().flatten().any(|u| Some(*u) != me && self.store.voice_flags_in(ch, *u).stage_role() == StageRole::Speaker);
        if other_speakers {
            return false;
        }
        self.stage_ui.end = Some((ch, EndPrompt::Disconnecting));
        true
    }

    fn end_stage(&mut self, ch: Id) {
        self.api("stage:end", reqwest::Method::DELETE, format!("/stage-instances/{ch}"), None);
    }

    /// The Stage's dialogs and the answers to its requests. Every frame.
    pub fn stage_dialogs_ui(&mut self, ctx: &egui::Context) {
        for tag in ["stage:voice", "stage:invite", "stage:audience", "stage:audience-media", "stage:end", "stage:edit"] {
            if let Some(Err(e)) = self.api_take(tag) {
                self.toast(e, true);
            }
        }
        if let Some(result) = self.api_take("stage:start") {
            match (result, self.stage_ui.starting.take()) {
                (Ok(v), Some(ch)) => {
                    self.store.stage_instance_update(&v);
                    // The one who starts it goes on Stage, quietly.
                    if let Some(g) = self.stage_guild(ch) {
                        self.api("stage:voice", reqwest::Method::PATCH, format!("/guilds/{g}/voice-states/@me"), Some(json!({ "suppress": false, "request_to_speak_timestamp": null, "channel_id": ch.to_string(), "silent": true })));
                    }
                }
                (Err(e), _) => self.toast(e, true),
                _ => {}
            }
        }
        let t = self.theme.clone();
        if let Some(ch) = self.stage_ui.invite {
            let name = self.store.channels.get(&ch).and_then(|c| c.name.clone()).unwrap_or_default();
            let body = crate::i18n::trf("Join the speakers in {stageChannelHook}", &[("stageChannelHook", &name)]);
            let answer = Alert::new("stage_invite", crate::i18n::tr("You have been invited to speak."), Button::primary("Accept")).subtitle(&body).cancel("Not Now").show(ctx, &t, |_| {});
            if answer.confirm {
                self.stage_act(StageAct::SpeakOnStage(ch));
            } else if answer.cancel {
                // (Not Now leaves the invite open: Speak on Stage still accepts it.)
                self.stage_ui.invite = None;
            }
        }
        if let Some((ch, prompt)) = self.stage_ui.end {
            let answer = match prompt {
                EndPrompt::Everyone => Alert::new("stage_end", crate::i18n::tr("Are you sure you want to end the Stage for everyone?"), Button::critical("End Stage")).subtitle(crate::i18n::tr("The Stage will end immediately.")).show(ctx, &t, |_| {}),
                EndPrompt::Disconnecting => Alert::new("stage_end_leave", crate::i18n::tr("Do you want to also end the Stage?"), Button::critical("Disconnect and End"))
                    .subtitle(crate::i18n::tr("A Stage with no speakers will automatically end after a few minutes."))
                    .cancel("No, just disconnect quietly")
                    .show(ctx, &t, |_| {}),
            };
            if answer.confirm {
                self.stage_ui.end = None;
                self.end_stage(ch);
                self.leave_voice();
            } else if answer.cancel {
                self.stage_ui.end = None;
                if prompt == EndPrompt::Disconnecting && !ctx.input(|i| i.key_pressed(Key::Escape)) {
                    self.leave_voice();
                }
            }
        }
        self.stage_topic_dialog(ctx, &t);
    }

    fn stage_topic_dialog(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut d) = self.stage_ui.dialog.take() else { return };
        let can_notify = !d.editing && self.stage_perms(d.channel) & MENTION_EVERYONE != 0;
        let (title, subtitle) = if d.editing { ("Edit Stage", "Change the topic") } else { ("What will you be talking about?", "Write a topic to start your Stage.") };
        let busy = self.api_busy("stage:start") || self.api_busy("stage:edit");
        let (mut done, mut cancel) = (false, false);
        let close = dialog(ctx, t, title, Some(subtitle), 440.0, |ui| {
            ui.label(RichText::new(crate::i18n::tr("Stage Topic")).font(crate::style::medium(14.0)).color(t.header_primary));
            ui.add_space(8.0);
            Frame::none().fill(t.input_bg).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
                let hint = RichText::new(crate::i18n::tr("The debate is over: diet is better than regular")).color(t.text_muted);
                let r = ui.add(egui::TextEdit::singleline(&mut d.topic).id(egui::Id::new("stage_topic")).frame(false).char_limit(TOPIC_MAX).hint_text(hint).font(FontId::proportional(16.0)).text_color(t.text_normal).desired_width(f32::INFINITY));
                if std::mem::take(&mut d.focus) {
                    r.request_focus();
                }
                done |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            ui.add_space(20.0);
            if can_notify {
                let (row, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                paint_check(ui, t, Rect::from_min_size(pos2(row.left(), row.center().y - 10.0), vec2(20.0, 20.0)), d.notify);
                ui.painter().text(pos2(row.left() + 30.0, row.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Notify @everyone"), FontId::proportional(14.0), t.text_normal);
                if r.clicked() {
                    d.notify = !d.notify;
                }
                ui.add_space(16.0);
            }
            footer(ui, |ui| {
                let label = if d.editing { "Save Changes" } else { "Start Stage" };
                done |= Button::primary(label).enabled(!d.topic.trim().is_empty() && !busy).show(ui, t).clicked();
                ui.add_space(8.0);
                cancel = secondary(ui, t, "Cancel").clicked();
            });
        });
        let topic = d.topic.trim().to_string();
        if done && !topic.is_empty() && !busy {
            let ch = d.channel;
            if d.editing {
                let privacy = self.store.stage_instances.get(&ch).map_or(GUILD_ONLY, |s| s.privacy_level);
                self.api("stage:edit", reqwest::Method::PATCH, format!("/stage-instances/{ch}"), Some(json!({ "topic": topic, "privacy_level": privacy })));
            } else {
                // (Discord web joins the Stage first if you aren't in it.)
                if self.voice.as_ref().map(|v| v.channel) != Some(ch) {
                    self.join_voice(ch);
                }
                self.stage_ui.starting = Some(ch);
                let body = json!({ "channel_id": ch.to_string(), "topic": topic, "privacy_level": GUILD_ONLY, "guild_scheduled_event_id": null, "send_start_notification": d.notify && can_notify });
                self.api("stage:start", reqwest::Method::POST, "/stage-instances", Some(body));
            }
            return;
        }
        if !close && !cancel {
            self.stage_ui.dialog = Some(d);
        }
    }

    /// A Stage that hasn't started (Discord web's waiting screen): its
    /// moderators get Start the Stage.
    pub(super) fn stage_waiting(&mut self, ui: &mut Ui, t: &Theme, area: Rect, channel: Id) {
        let c = area.center();
        let p = ui.painter_at(area);
        p.text(pos2(c.x, c.y - 40.0), Align2::CENTER_CENTER, crate::i18n::tr("Waiting for the Stage to start"), bold_font(24.0), t.header_primary);
        p.text(pos2(c.x, c.y - 8.0), Align2::CENTER_CENTER, crate::i18n::tr("What will you be talking about today?"), FontId::proportional(16.0), t.text_muted);
        if self.stage_moderator(channel) {
            let label = crate::i18n::tr("Start the Stage");
            let w = p.layout_no_wrap(label.to_string(), bold_font(14.0), Color32::WHITE).size().x + 32.0;
            let b = Rect::from_center_size(pos2(c.x, c.y + 40.0), vec2(w, 38.0));
            let r = ui.interact(b, egui::Id::new("stage_start"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().rect_filled(b, 8.0, if r.hovered() { t.accent_hover() } else { t.accent });
            ui.painter().text(b.center(), Align2::CENTER_CENTER, label, bold_font(14.0), Color32::WHITE);
            if r.clicked() {
                self.stage_act(StageAct::Start(channel));
            }
        }
    }

    /// The live Stage's topic for the call header (clickable for its
    /// moderators: Edit Stage).
    pub(super) fn stage_header_topic(&mut self, ui: &mut Ui, t: &Theme, left: f32, cy: f32, max_right: f32, channel: Id) {
        let Some(topic) = self.store.stage_instances.get(&channel).map(|s| s.topic.clone()) else { return };
        if max_right - left < 60.0 {
            return;
        }
        let p = ui.painter_at(Rect::from_min_max(pos2(left, cy - 12.0), pos2(max_right, cy + 12.0)));
        p.circle_filled(pos2(left + 10.0, cy), 2.0, t.text_muted);
        let r = paint_text_emoji(ui, &p, pos2(left + 20.0, cy), &topic, FontId::proportional(14.0), t.header_secondary);
        if self.stage_moderator(channel) {
            let resp = ui.interact(r, egui::Id::new("stage_header_topic"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(crate::i18n::tr("Edit Stage"));
            if resp.clicked() {
                self.stage_act(StageAct::Edit(channel));
            }
        }
    }

    /// The audience under the speakers: "Audience — N", raised hands first
    /// (with Discord's hand), then everyone else. Returns the height used.
    pub(super) fn stage_audience(&mut self, ui: &mut Ui, t: &Theme, area: Rect, channel: Id) -> f32 {
        let gid = self.stage_guild(channel);
        let mut people: Vec<(Id, i64)> = self
            .store
            .voice
            .get(&channel)
            .into_iter()
            .flatten()
            .map(|u| (*u, self.store.voice_flags_in(channel, *u)))
            .filter(|(_, f)| f.suppress)
            .map(|(u, f)| (u, f.hand_at))
            .collect();
        if people.is_empty() {
            return 0.0;
        }
        // Hands in the order they went up, then the rest.
        people.sort_by_key(|(u, at)| (*at == 0, *at, u.0));
        const CELL: f32 = 88.0;
        let cols = ((area.width() / CELL).floor() as usize).max(1);
        let rows = people.len().div_ceil(cols).min(3);
        let height = 28.0 + rows as f32 * CELL;
        let top = area.bottom() - height;
        let p = ui.painter_at(Rect::from_min_max(pos2(area.left(), top), area.max));
        let title = crate::i18n::trf("Audience — {audienceSize}", &[("audienceSize", &people.len())]);
        p.text(pos2(area.left(), top + 8.0), Align2::LEFT_CENTER, title.to_uppercase(), bold_font(12.0), t.header_secondary);
        let hand = super::add_server::tinted_svg("hand-request-speak", HAND_SVG, Color32::WHITE);
        let mut menu: Option<(Id, egui::Pos2)> = None;
        for (i, (uid, at)) in people.iter().take(rows * cols).enumerate() {
            let cell = Rect::from_min_size(pos2(area.left() + (i % cols) as f32 * CELL, top + 24.0 + (i / cols) as f32 * CELL), vec2(CELL, CELL));
            let user = self.store.users.get(uid).cloned();
            let av = Rect::from_center_size(pos2(cell.center().x, cell.top() + 30.0), vec2(48.0, 48.0));
            paint_avatar(ui, av, user.as_ref().map(|u| u.avatar_or_default(64)), user.as_ref().map_or("?", |u| u.display_name()));
            if *at != 0 {
                let badge = Rect::from_center_size(av.left_top() + vec2(6.0, 6.0), vec2(22.0, 22.0));
                p.circle_filled(badge.center(), 11.0, t.accent);
                egui::Image::new(hand.clone()).fit_to_exact_size(vec2(14.0, 14.0)).paint_at(ui, Rect::from_center_size(badge.center(), vec2(14.0, 14.0)));
            }
            let name = self.store.nick_in(gid, Some(channel), *uid).or_else(|| user.as_ref().map(|u| u.display_name().to_string())).unwrap_or_default();
            let g = p.layout(name, FontId::proportional(13.0), t.text_normal, CELL - 8.0);
            let g_w = g.size().x;
            p.galley(pos2(cell.center().x - g_w / 2.0, av.bottom() + 6.0), g, t.text_normal);
            let r = ui.interact(cell, egui::Id::new(("stage_audience", uid.0)), Sense::click());
            if r.hovered() {
                p.rect_stroke(cell.shrink(2.0), 8.0, Stroke::new(1.0_f32, overlay(0.12)));
            }
            if r.secondary_clicked() || r.clicked() {
                menu = Some((*uid, r.interact_pointer_pos().unwrap_or(cell.center())));
            }
        }
        if let Some((uid, at)) = menu {
            self.toggle_voice_menu(super::voice_menu::VoiceMenuKind::User(uid, channel), Rect::from_min_size(at, vec2(1.0, 1.0)));
        }
        height
    }

    /// The Stage buttons on the call bar's left, after Invite: Request to
    /// Speak (or Cancel Request), Speak on Stage for moderators, Leave the
    /// Stage for speakers, End Stage for moderators of a live Stage.
    pub(super) fn stage_tray(&mut self, ui: &mut Ui, t: &Theme, bar: Rect, channel: Id) {
        let Some((_, role)) = self.my_stage().filter(|(c, _)| *c == channel) else { return };
        let live = self.store.stage_instances.contains_key(&channel);
        let moderator = self.stage_moderator(channel);
        let can_request = self.stage_perms(channel) & REQUEST_TO_SPEAK != 0;
        let cy = bar.center().y;
        let mut x = bar.left() + 60.0;
        let mut button = |ui: &mut Ui, id: &str, label: &str, on: bool, enabled: bool, danger: bool, hand: bool| -> bool {
            let text = crate::i18n::tr(label);
            let w = ui.painter().layout_no_wrap(text.to_string(), bold_font(13.0), Color32::WHITE).size().x + if hand { 46.0 } else { 24.0 };
            let b = Rect::from_min_size(pos2(x, cy - 18.0), vec2(w, 36.0));
            x += w + 8.0;
            let r = ui.interact(b, egui::Id::new(id), if enabled { Sense::click() } else { Sense::hover() });
            let hovered = enabled && r.hovered();
            let fill = match (danger, on) {
                (true, _) => Color32::from_rgb(210, 45, 57).gamma_multiply(if hovered { 1.0 } else { 0.85 }),
                (false, true) => crate::voice_call::VOICE_GREEN,
                (false, false) => overlay(if hovered { 0.24 } else { 0.16 }),
            };
            ui.painter().rect_filled(b, 8.0, fill);
            let color = if enabled { Color32::WHITE } else { t.text_muted };
            let mut tx = b.left() + 12.0;
            if hand {
                let icon = super::add_server::tinted_svg("hand-request-speak", HAND_SVG, color);
                egui::Image::new(icon).fit_to_exact_size(vec2(18.0, 18.0)).paint_at(ui, Rect::from_center_size(pos2(tx + 9.0, cy), vec2(18.0, 18.0)));
                tx += 24.0;
            }
            ui.painter().text(pos2(tx, cy), Align2::LEFT_CENTER, text, bold_font(13.0), color);
            enabled && r.on_hover_cursor(CursorIcon::PointingHand).clicked()
        };
        let mut act = None;
        match role {
            StageRole::Speaker => {
                if button(ui, "stage_leave", "Leave the Stage", false, true, false, false) {
                    act = Some(StageAct::LeaveStage(channel));
                }
            }
            StageRole::Invited => {
                if button(ui, "stage_speak", "Speak on Stage", false, true, false, false) {
                    act = Some(StageAct::SpeakOnStage(channel));
                }
            }
            StageRole::Audience | StageRole::Requested => {
                let raised = role == StageRole::Requested;
                let label = if raised { "Cancel Request" } else if can_request { "Request to Speak" } else { "Raise Hand Disabled" };
                if button(ui, "stage_hand", label, raised, can_request || raised, false, true) {
                    act = Some(StageAct::RequestToSpeak(channel, !raised));
                }
                if moderator && button(ui, "stage_speak", "Speak on Stage", false, true, false, false) {
                    act = Some(StageAct::SpeakOnStage(channel));
                }
            }
        }
        if moderator && live && button(ui, "stage_end", "End Stage", false, true, true, false) {
            act = Some(StageAct::End(channel));
        }
        if let Some(a) = act {
            self.stage_act(a);
        }
    }
}
