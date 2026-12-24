//! Group DMs: the member list beside the chat and Discord's "Invite to Group
//! DM" dialog (also "Add Friends to DM" in a one-to-one DM, which starts a
//! new group). Measured on Discord web, 2026-12-03.

use super::{paint_avatar, paint_status_dot};
use super::button::{Alert, Button, Size};
use super::guild_menu::{draw_menu, item, Row};
use super::profile_editor::{pick_picture, Picture};
use crate::i18n::{tr, trf};
use crate::app::RustCord;
use crate::style::{bold_font, icon, icon_font, medium, overlay, rgba};
use discord::model::{channel_kind, Id, User};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Margin, Modifiers, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui};
use serde_json::json;

/// Discord's limit: ten people in a group DM, you included.
pub(super) const MAX_MEMBERS: usize = 10;
/// The owner's crown (`--icon-feedback-warning`, read from the page).
pub(super) const CROWN: Color32 = Color32::from_rgb(206, 129, 0);
const CRITICAL: Color32 = Color32::from_rgb(0xd2, 0x2d, 0x39);
const CRITICAL_HOVER: Color32 = Color32::from_rgb(0xa9, 0x23, 0x2e);
/// The dialog's width and the API tag of a new group.
const DIALOG_W: f32 = 478.0;
const LEAVE_W: f32 = 440.0;
const CREATE_TAG: &str = "group-dm-create";
const ADMIN_TAG: &str = "group-dm-admin";

pub enum GroupAdmin {
    Edit { channel: Id, original: String, name: String, icon: Option<Option<Picture>>, focus: bool, discard: bool },
    Member { channel: Id, user: Id, at: egui::Pos2, opened: u64, action: Option<MemberAction> },
}

#[derive(Clone, Copy)]
pub enum MemberAction {
    Remove,
    Transfer,
}

fn forget_preview(ctx: &egui::Context, icon: &mut Option<Option<Picture>>) {
    if let Some(Some(picture)) = icon.take() {
        ctx.forget_image(&picture.uri);
    }
}

fn group_changes(original: &str, name: &str, icon: &Option<Option<Picture>>) -> serde_json::Value {
    let mut body = json!({});
    if name != original {
        body["name"] = json!(name);
    }
    if let Some(picture) = icon {
        body["icon"] = json!(picture.as_ref().map(|p| p.data.as_ref()));
    }
    body
}

/// The "Leave '<group>'" confirmation dialog while it is up.
pub struct LeaveGroup {
    pub channel: Id,
    pub silent: bool,
}

/// Discord's title for it (the same shape as Leave Server's).
fn leave_group_title(name: &str) -> String {
    crate::i18n::trf("Leave '{name}'", &[("name", &name)])
}

/// The invite dialog while it is up.
pub struct GroupInvite {
    /// The DM or group DM it was opened from; none for the "+" of the
    /// Direct Messages list, which starts a conversation from scratch.
    channel: Option<Id>,
    search: String,
    picked: Vec<Id>,
    /// Frame it opened on (the search field takes the focus then).
    opened: u64,
}

fn add_tag(user: Id) -> String {
    format!("group-dm-add:{user}")
}

impl RustCord {
    /// Who is in the group: its recipients and you, by username (as Discord
    /// lists them).
    fn group_members(&self, ch: Id) -> Vec<User> {
        let Some(channel) = self.store.channels.get(&ch) else { return Vec::new() };
        let mut people: Vec<User> = channel.recipients.clone();
        if let Some(me) = self.store.me.clone().filter(|me| !people.iter().any(|u| u.id == me.id)) {
            people.push(me);
        }
        people.sort_by_cached_key(|u| u.username.to_lowercase());
        people
    }

    /// Discord's group DM member list: "Members—N" (14/18 medium, 20 px down,
    /// 16 px in), one 42 px row per person (44 with a status line), offline
    /// people at 30 % until hovered, a crown after the owner's name, and an
    /// "Invite to Group DM" button under the list while there is room.
    pub fn group_member_list_ui(&mut self, ui: &mut Ui, ch: Id) {
        let t = self.theme.clone();
        let people = self.group_members(ch);
        let owner = self.store.channels.get(&ch).and_then(|c| c.owner_id);
        let me = self.store.me_id();
        let mut open: Option<(User, egui::Pos2)> = None;
        let mut invite = false;
        ScrollArea::vertical().id_salt(("group_members", ch.0)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(20.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            ui.painter().text(pos2(r.left() + 16.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::trf("Members—{n}", &[("n", &people.len())]), medium(14.0), t.channel_default);
            ui.add_space(4.0);
            for user in &people {
                let status = self.store.dot_status(user.id).to_string();
                let sub = if Some(user.id) == me {
                    self.custom_status_of(user.id).map(|custom| super::SubLine::Status { activity: None, more: 0, custom: Some(custom) })
                } else {
                    self.store.presences.get(&user.id).and_then(super::SubLine::of)
                };
                let height = super::dense(if sub.is_some() { 44.0 } else { 42.0 });
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                let inner = rect.shrink2(vec2(8.0, 1.0));
                if resp.hovered() {
                    ui.painter().rect_filled(inner, 8.0, t.bg_hover);
                    self.profiles_wanted.borrow_mut().push((user.id, None));
                }
                let dim = status == "offline" && !resp.hovered();
                let opacity = ui.opacity();
                if dim {
                    ui.multiply_opacity(0.3);
                }
                let av = Rect::from_center_size(pos2(inner.left() + 24.0, inner.center().y), vec2(32.0, 32.0));
                let name = self.store.nick_in(None, Some(ch), user.id).unwrap_or_else(|| user.display_name().to_string());
                paint_avatar(ui, av, Some(super::avatar_uri(user, 64, resp.hovered())), &name);
                if let Some(deco) = super::decoration_uri(user, resp.hovered()) {
                    egui::Image::new(deco).paint_at(ui, av.expand(av.width() * 0.1));
                }
                if !dim {
                    paint_status_dot(ui, av.right_bottom() - vec2(3.0, 3.0), 5.0, &status, if resp.hovered() { super::over(t.bg_primary, t.bg_hover) } else { t.bg_primary });
                }
                let painter = ui.painter_at(inner.with_max_x(inner.right() - 4.0));
                let font = super::name_font(user, medium(16.0));
                let color = super::name_style_colors(user).and_then(|c| c.first().copied()).map_or(t.interactive_normal, |c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8));
                let y = if sub.is_some() { inner.center().y - 8.0 } else { inner.center().y };
                let galley = painter.layout_no_wrap(name, font, color);
                let name_w = galley.size().x;
                painter.galley(pos2(av.right() + 12.0, y - galley.size().y / 2.0), galley, color);
                // After the name, as Discord orders them: the server tag,
                // then the APP tag and the owner's crown.
                let mut x = av.right() + 12.0 + name_w;
                if let Some((tag, badge)) = user.server_tag() {
                    x += 4.0 + super::paint_tag_chip(ui, &painter, x + 4.0, y, &tag, badge.as_deref(), &t);
                }
                if let Some(right) = super::paint_bot_badge(&painter, x + 4.0, y, user, &t) {
                    x = right;
                }
                if owner == Some(user.id) {
                    let crown = Rect::from_min_size(pos2(x + 4.0, y - 7.0), vec2(14.0, 14.0));
                    painter.text(crown.center(), Align2::CENTER_CENTER, icon::CROWN, icon_font(14.0), CROWN);
                    if ui.rect_contains_pointer(crown) {
                        resp.clone().on_hover_text(crate::i18n::tr("Group Owner"));
                    }
                }
                if let Some(sub) = &sub {
                    sub.paint(ui, &painter, pos2(av.right() + 12.0, inner.center().y + 9.0), t.text_muted);
                }
                ui.set_opacity(opacity);
                if resp.clicked() {
                    open = Some((user.clone(), rect.left_top()));
                } else if resp.secondary_clicked() && owner == me && me.is_some() && Some(user.id) != me {
                    self.group_admin = Some(GroupAdmin::Member {
                        channel: ch, user: user.id, at: resp.interact_pointer_pos().unwrap_or(rect.left_bottom()),
                        opened: ui.ctx().cumulative_pass_nr(), action: None,
                    });
                }
            }
            // Discord: 16 px under the list, 16 px in from the left, 8 from
            // the right: a 40 px button with the icon before its label.
            if people.len() < MAX_MEMBERS {
                ui.add_space(16.0);
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                let r = Rect::from_min_max(pos2(row.left() + 16.0, row.top()), pos2(row.right() - 8.0, row.bottom()));
                let resp = ui.interact(r, egui::Id::new(("group_invite_button", ch.0)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let fill = if resp.hovered() { rgba(151, 151, 159, 51) } else { rgba(151, 151, 159, 31) };
                ui.painter().rect(r, 8.0, fill, Stroke::new(1.0_f32, rgba(151, 151, 159, 41)));
                let label = ui.painter().layout_no_wrap(crate::i18n::tr("Invite to Group DM").into(), medium(16.0), t.text_normal);
                let left = r.center().x - (20.0 + 8.0 + label.size().x) / 2.0;
                super::paint_icon(ui.painter(), Rect::from_min_size(pos2(left, r.center().y - 10.0), vec2(20.0, 20.0)), icon::GROUP_PLUS, t.text_normal);
                ui.painter().galley(pos2(left + 28.0, r.center().y - label.size().y / 2.0), label, t.text_normal);
                invite = resp.clicked();
            }
            ui.add_space(super::USER_PANEL_SPACE / 2.0);
        });
        if let Some((user, at)) = open {
            self.open_profile(user, None, at - vec2(352.0, 0.0));
        }
        if invite {
            self.open_group_invite(ch);
        }
    }

    pub(super) fn open_group_edit(&mut self, channel: Id) {
        let Some(c) = self.store.channels.get(&channel).filter(|c| c.kind == channel_kind::GROUP_DM) else { return };
        let original = c.name.clone().unwrap_or_default();
        self.group_admin = Some(GroupAdmin::Edit { channel, name: original.clone(), original, icon: None, focus: true, discard: false });
    }

    pub(super) fn group_admin_ui(&mut self, ctx: &egui::Context) {
        if let Some(Err(e)) = self.api_take(ADMIN_TAG) {
            self.toast(e, true);
        }
        let Some(mut dialog) = self.group_admin.take() else { return };
        let channel = match &dialog {
            GroupAdmin::Edit { channel, .. } | GroupAdmin::Member { channel, .. } => *channel,
        };
        let Some(c) = self.store.channels.get(&channel).filter(|c| c.kind == channel_kind::GROUP_DM) else {
            if let GroupAdmin::Edit { icon, .. } = &mut dialog {
                forget_preview(ctx, icon);
            }
            return;
        };
        let busy = self.api_busy(ADMIN_TAG);
        let t = &self.theme;
        match &mut dialog {
            GroupAdmin::Edit { discard, icon, .. } if *discard => {
                let answer = Alert::new("group_discard", tr("Discard unsaved changes?"), Button::critical("Discard"))
                    .cancel("Keep Editing").show(ctx, t, |_| {});
                if answer.confirm {
                    forget_preview(ctx, icon);
                    return;
                }
                if answer.cancel {
                    *discard = false;
                }
            }
            GroupAdmin::Edit { original, name, icon, focus, discard, .. } => {
                let has_icon = c.icon.as_ref().is_some_and(|h| !h.is_empty());
                let changed = name != original || icon.is_some();
                let mut enter = false;
                let answer = Alert::new("group_edit", tr("Edit Group"), Button::primary("Save").enabled(changed && !busy)).show(ctx, t, |ui| {
                    ui.vertical_centered(|ui| {
                        let (rect, pick) = ui.allocate_exact_size(vec2(80.0, 80.0), Sense::click());
                        let preview = match icon.as_ref() {
                            Some(picture) => picture.as_ref().map(|p| p.uri.clone()),
                            None => has_icon.then(|| super::group_dm_icon(ctx, c, 120)),
                        };
                        let remove = preview.is_some();
                        if remove {
                            paint_avatar(ui, rect, preview, name);
                        } else {
                            ui.painter().circle_filled(rect.center(), 40.0, t.bg_secondary);
                            super::paint_icon(ui.painter(), rect.shrink(8.0), icon::PEOPLE, t.text_muted);
                        }
                        let pencil = rect.right_top() + vec2(-8.0, 8.0);
                        ui.painter().circle_filled(pencil, 13.0, t.header_primary);
                        ui.painter().text(pencil, Align2::CENTER_CENTER, icon::EDIT, icon_font(14.0), t.bg_primary);
                        if pick.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr("Edit Group Icon")).clicked() {
                            if let Some(picture) = pick_picture(ctx) {
                                forget_preview(ctx, icon);
                                *icon = Some(Some(picture));
                            }
                        }
                        ui.add_space(8.0);
                        if remove && Button::critical("Remove Icon").size(Size::Sm).show(ui, t).clicked() {
                            forget_preview(ctx, icon);
                            *icon = has_icon.then_some(None);
                        }
                    });
                    ui.add_space(16.0);
                    let hint = c.recipients.iter().map(|u| self.store.name_in(None, Some(channel), u)).collect::<Vec<_>>().join(", ");
                    let field = ui.add(TextEdit::singleline(name).char_limit(100).desired_width(ui.available_width()).hint_text(hint));
                    super::a11y(&field, egui::WidgetType::TextEdit, tr("Group Name"));
                    if std::mem::take(focus) {
                        field.request_focus();
                    }
                    enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
                if !busy && (answer.confirm || enter) && (name != original || icon.is_some()) {
                    self.api(ADMIN_TAG, reqwest::Method::PATCH, format!("/channels/{channel}"), Some(group_changes(original, name, icon)));
                    forget_preview(ctx, icon);
                    return;
                }
                if answer.cancel {
                    if name == original && icon.is_none() {
                        return;
                    }
                    *discard = true;
                }
            }
            GroupAdmin::Member { user, at, opened, action, .. } => {
                let Some(me) = self.store.me_id() else { return };
                if c.owner_id != Some(me) || *user == me {
                    return;
                }
                let Some(person) = c.recipients.iter().find(|u| u.id == *user) else { return };
                if let Some(act) = *action {
                    let name = self.store.name_in(None, Some(channel), person);
                    let (title, body, button) = match act {
                        MemberAction::Transfer if person.bot => return,
                        MemberAction::Transfer => (
                            tr("Transfer Group Ownership").to_owned(),
                            trf("Transfer ownership of this group to {usernameHook}?", &[("usernameHook", &name)]),
                            Button::critical("Transfer"),
                        ),
                        MemberAction::Remove => (
                            trf("Remove {username}?", &[("username", &name)]),
                            trf("Are you sure you want to remove {username} from this group?", &[("username", &name)]),
                            Button::critical("Remove"),
                        ),
                    };
                    let answer = Alert::new("group_member_confirm", &title, button.enabled(!busy)).subtitle(&body).show(ctx, t, |_| {});
                    if answer.confirm && !busy {
                        match act {
                            MemberAction::Transfer => self.api(ADMIN_TAG, reqwest::Method::PATCH, format!("/channels/{channel}"), Some(json!({"owner": user.to_string()}))),
                            MemberAction::Remove => self.api(ADMIN_TAG, reqwest::Method::DELETE, format!("/channels/{channel}/recipients/{user}"), None),
                        }
                        return;
                    }
                    if answer.cancel {
                        return;
                    }
                } else {
                    let mut rows = Vec::new();
                    if !person.bot {
                        rows.push(item(Some(icon::CROWN), tr("Make Group Owner"), MemberAction::Transfer));
                    }
                    rows.push(Row::Item {
                        glyph: None, label: tr("Remove From Group").into(), sub: None, act: MemberAction::Remove, danger: true, enabled: true,
                    });
                    let mut rects = Vec::new();
                    draw_menu(ctx, t, egui::Id::new("group_member_menu"), *at, &rows, 0, action, &mut rects);
                    let outside = ctx.cumulative_pass_nr() > *opened + 1
                        && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r| r.contains(p))));
                    if outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
                        return;
                    }
                }
            }
        }
        self.group_admin = Some(dialog);
    }

    /// The header's "Invite to Group DM" / "Add Friends to DM" button.
    pub fn open_group_invite(&mut self, channel: Id) {
        self.group_invite = Some(GroupInvite { channel: Some(channel), search: String::new(), picked: Vec::new(), opened: self.ctx.cumulative_pass_nr() });
    }

    /// The "+" next to "Direct Messages": Discord's "New Message" dialog,
    /// which opens a DM with one friend or starts a group with several.
    pub fn open_create_dm(&mut self) {
        self.group_invite = Some(GroupInvite { channel: None, search: String::new(), picked: Vec::new(), opened: self.ctx.cumulative_pass_nr() });
    }

    pub fn group_invite_open(&self, channel: Id) -> bool {
        self.group_invite.as_ref().is_some_and(|d| d.channel == Some(channel))
    }

    /// Friends who could be added: not in the conversation yet, matching the
    /// search, the ones you talk to most recently first (by your DM with them).
    fn invite_candidates(&self, channel: Option<Id>, search: &str) -> Vec<User> {
        let present: Vec<Id> = channel.and_then(|ch| self.store.channels.get(&ch)).map(|c| c.recipients.iter().map(|u| u.id).collect()).unwrap_or_default();
        let recent: std::collections::HashMap<Id, Id> = self
            .store
            .channels
            .values()
            .filter(|c| c.kind == channel_kind::DM)
            .filter_map(|c| Some((c.recipients.first()?.id, c.last_message_id?)))
            .collect();
        let query = search.trim().to_lowercase();
        let mut friends: Vec<User> = self
            .store
            .relationships
            .values()
            .filter(|r| r.kind == 1 && !present.contains(&r.id))
            .filter_map(|r| self.store.users.get(&r.id).cloned().or_else(|| r.user.clone()))
            .filter(|u| {
                query.is_empty()
                    || u.username.to_lowercase().contains(&query)
                    || u.display_name().to_lowercase().contains(&query)
                    || self.store.friend_nickname(u.id).is_some_and(|n| n.to_lowercase().contains(&query))
            })
            .collect();
        friends.sort_by_cached_key(|u| (std::cmp::Reverse(recent.get(&u.id).copied()), u.display_name().to_lowercase()));
        friends
    }

    /// Discord's dialog (2026-12-03): 478 px, 20/24 semibold title and the
    /// 16/20 "You can add N more people." under it; a search field beside a
    /// 100 × 40 Add button, a 12/16 hint, then the friends in 48 px rows
    /// (32 px avatar, name over username, a 20 px check box on the right).
    /// Discord's invite-link footer is left out: opening it creates a link.
    ///
    /// From the "+" of the Direct Messages list it is Discord's "New Message"
    /// (measured 2026-12-07): "Group DMs can have up to 10 members." under the
    /// title, a 42 px search field across the dialog holding a 30 px chip per
    /// person picked, up to 500 px of friends, then Cancel and Create Message
    /// (211 × 40, 8 apart) 24 px from the bottom.
    pub fn group_invite_ui(&mut self, ctx: &egui::Context) {
        self.group_invite_results();
        let Some(dialog) = self.group_invite.as_ref() else { return };
        let ch = dialog.channel;
        let channel = match ch {
            Some(id) => match self.store.channels.get(&id).cloned() {
                Some(c) => Some(c),
                None => {
                    self.group_invite = None;
                    return;
                }
            },
            None => None,
        };
        let t = self.theme.clone();
        let is_group = channel.as_ref().is_some_and(|c| c.kind == channel_kind::GROUP_DM);
        // A new group from a DM holds you, them and whoever is picked.
        let room = MAX_MEMBERS.saturating_sub(channel.as_ref().map_or(0, |c| c.recipients.len()) + 1);
        let candidates = self.invite_candidates(ch, &dialog.search);
        let creating = self.api_pending.contains(CREATE_TAG);
        let search_id = egui::Id::new(("group_invite_search", ch.map_or(0, |c| c.0)));
        if ctx.cumulative_pass_nr() <= dialog.opened + 1 {
            ctx.memory_mut(|m| m.request_focus(search_id));
        }
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        let mut add = false;
        let fresh = channel.is_none();
        // The people picked so far, for the new message's chips.
        let chips: Vec<(Id, String, Option<String>)> = if fresh {
            dialog
                .picked
                .iter()
                .filter_map(|id| {
                    let user = self.store.users.get(id).cloned().or_else(|| self.store.relationships.get(id).and_then(|r| r.user.clone()))?;
                    let name = self.store.friend_nickname(*id).map(String::from).unwrap_or_else(|| user.display_name().to_string());
                    Some((*id, name, Some(super::avatar_uri(&user, 32, false))))
                })
                .collect()
        } else {
            Vec::new()
        };
        let dialog = self.group_invite.as_mut().expect("checked above");
        let picked_now = dialog.picked.len();
        let left_to_add = room.saturating_sub(picked_now);
        close |= super::guild_pages::modal_frame(ctx, &t, "group_invite", DIALOG_W, |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(DIALOG_W, 24.0 + 24.0 + 8.0 + 20.0), Sense::hover());
            let left = head.left() + 24.0;
            let title = crate::i18n::tr(match (&channel, is_group) {
                (None, _) => "New Message",
                (Some(_), true) => "Invite to Group DM",
                (Some(_), false) => "Add Friends to DM",
            });
            ui.painter().text(pos2(left, head.top() + 36.0), Align2::LEFT_CENTER, title, bold_font(20.0), t.header_primary);
            let x = Rect::from_min_size(pos2(head.right() - 8.0 - 40.0, head.top() + 8.0), vec2(40.0, 40.0));
            let xr = ui.interact(x, egui::Id::new("group_invite_close"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if xr.hovered() {
                ui.painter().rect_filled(x, 8.0, t.bg_hover);
            }
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
            close |= xr.clicked();
            let room_line = match left_to_add {
                _ if fresh => crate::i18n::tr("Group DMs can have up to 10 members.").to_string(),
                0 => crate::i18n::tr("This group has reached its limit of 10 members.").to_string(),
                1 => crate::i18n::tr("You can add 1 more person.").to_string(),
                n => crate::i18n::trf("You can add {n} more people.", &[("n", &n)]),
            };
            ui.painter().text(pos2(left, head.bottom() - 10.0), Align2::LEFT_CENTER, room_line, FontId::proportional(16.0), t.header_secondary);

            // Search field and Add (a new message: the field across, with the
            // picks as chips at its start, wrapping onto more lines).
            ui.add_space(24.0);
            let chip_w: Vec<f32> = chips.iter().map(|(_, name, _)| ui.painter().layout_no_wrap(name.clone(), FontId::proportional(14.0), t.text_normal).size().x.min(160.0) + 52.0).collect();
            let full_w = DIALOG_W - 48.0;
            let mut places = Vec::with_capacity(chips.len());
            let (mut x, mut line) = (5.0, 0.0);
            for w in &chip_w {
                if x > 5.0 && x + w > full_w - 5.0 {
                    (x, line) = (5.0, line + 1.0);
                }
                places.push(vec2(x, 6.0 + line * 34.0));
                x += w + 4.0;
            }
            // The search box goes after the last chip, or under them when too narrow.
            if x > 5.0 && full_w - 5.0 - x < 80.0 {
                (x, line) = (5.0, line + 1.0);
            }
            let height = if fresh { 42.0 + line * 34.0 } else { 40.0 };
            let (row, _) = ui.allocate_exact_size(vec2(DIALOG_W, height), Sense::hover());
            let button = Rect::from_min_size(pos2(row.right() - 24.0 - 100.0, row.top()), vec2(100.0, 40.0));
            let field = Rect::from_min_max(pos2(left, row.top()), pos2(if fresh { row.right() - 24.0 } else { button.left() - 8.0 }, row.bottom()));
            let focused = ui.memory(|m| m.has_focus(search_id));
            ui.painter().rect(field, 8.0, Color32::from_black_alpha(31), Stroke::new(1.0_f32, if focused { t.text_link } else { rgba(151, 151, 159, 61) }));
            let mut unpick = None;
            for ((id, name, avatar), (at, w)) in chips.iter().zip(places.iter().zip(&chip_w)) {
                // Discord's tag: 4 px corners, a 12 px avatar 9 px in, the
                // 14 px name 4 px after it, then an 18 px remove button.
                let chip = Rect::from_min_size(field.min + *at, vec2(*w, 30.0));
                ui.painter().rect_filled(chip, 4.0, rgba(151, 151, 159, 31));
                let av = Rect::from_min_size(pos2(chip.left() + 9.0, chip.center().y - 6.0), vec2(12.0, 12.0));
                paint_avatar(ui, av, avatar.clone(), name);
                let text = Rect::from_min_max(pos2(av.right() + 4.0, chip.top()), pos2(chip.right() - 27.0, chip.bottom()));
                ui.painter_at(text).text(pos2(text.left(), chip.center().y), Align2::LEFT_CENTER, name, FontId::proportional(14.0), rgba(220, 220, 223, 255));
                let remove = Rect::from_min_size(pos2(chip.right() - 23.0, chip.center().y - 9.0), vec2(18.0, 18.0));
                let rr = ui.interact(remove, egui::Id::new(("group_invite_unpick", id.0)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                if rr.hovered() {
                    ui.painter().rect_filled(remove, 4.0, overlay(0.12));
                }
                ui.painter().text(remove.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(9.0), if rr.hovered() { t.interactive_hover } else { t.interactive_normal });
                if rr.clicked() {
                    unpick = Some(*id);
                }
            }
            // Backspace in an empty search box takes the last one back.
            if fresh && focused && dialog.search.is_empty() && ui.input(|i| i.key_pressed(Key::Backspace)) {
                unpick = chips.last().map(|(id, _, _)| *id);
            }
            if let Some(id) = unpick {
                dialog.picked.retain(|p| *p != id);
            }
            let field = if fresh { Rect::from_min_max(field.min + vec2(x - 10.0, line * 34.0), pos2(field.right(), field.top() + 42.0 + line * 34.0)) } else { field };
            let edit = TextEdit::singleline(&mut dialog.search)
                .id(search_id)
                .frame(false)
                .margin(Margin::symmetric(0.0, 0.0))
                .hint_text(egui::RichText::new(crate::i18n::tr("Search")).color(t.text_muted))
                .font(FontId::proportional(16.0))
                .text_color(t.text_normal)
                .vertical_align(egui::Align::Center);
            let resp = ui.put(field.shrink2(vec2(10.0, 1.0)), edit);
            let enabled = !dialog.picked.is_empty() && !creating;
            // The main button: beside the search box, or the new message's Create Message at the bottom.
            let main_button = |ui: &mut Ui, button: Rect, label: &str| -> bool {
                let br = ui.interact(button, egui::Id::new("group_invite_add"), if enabled { Sense::click() } else { Sense::hover() });
                let fill = if enabled && br.hovered() { t.accent_hover() } else { t.accent };
                ui.painter().rect(button, 8.0, if enabled { fill } else { fill.gamma_multiply(0.5) }, Stroke::new(1.0_f32, rgba(255, 255, 255, 20)));
                ui.painter().text(button.center(), Align2::CENTER_CENTER, crate::i18n::tr(label), medium(16.0), if enabled { Color32::WHITE } else { Color32::from_white_alpha(128) });
                enabled && br.on_hover_cursor(CursorIcon::PointingHand).clicked()
            };
            if !fresh {
                add |= main_button(ui, button, if is_group { "Add" } else { "Create" });
            }
            add |= enabled && resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(if fresh { 4.0 } else { 6.0 });
            let (hint, _) = ui.allocate_exact_size(vec2(DIALOG_W, 16.0), Sense::hover());
            ui.painter().text(pos2(left, hint.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Add friends to group DMs."), FontId::proportional(12.0), t.header_secondary);
            ui.add_space(12.0);

            // The friends.
            let list_h = if fresh { 488.0 } else { 340.0 };
            ScrollArea::vertical().id_salt("group_invite_list").max_height(list_h).min_scrolled_height(list_h.min(48.0 * candidates.len().max(1) as f32)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if candidates.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(DIALOG_W, 48.0), Sense::hover());
                    let text = crate::i18n::tr(if dialog.search.trim().is_empty() { "All your friends are here already." } else { "No friends found." });
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), t.text_muted);
                }
                for user in &candidates {
                    let (row, _) = ui.allocate_exact_size(vec2(DIALOG_W, 48.0), Sense::hover());
                    let r = Rect::from_min_max(pos2(row.left() + 16.0, row.top()), pos2(row.right() - 16.0, row.bottom()));
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let on = dialog.picked.contains(&user.id);
                    let can = on || dialog.picked.len() < room;
                    let resp = ui.interact(r, egui::Id::new(("group_invite_row", user.id.0)), if can { Sense::click() } else { Sense::hover() });
                    let highlight = rgba(79, 80, 90, 77);
                    if resp.hovered() && can {
                        ui.painter().rect_filled(r, 8.0, highlight);
                    }
                    let av = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 16.0), vec2(32.0, 32.0));
                    let name = self.store.friend_nickname(user.id).map(String::from).unwrap_or_else(|| user.display_name().to_string());
                    paint_avatar(ui, av, Some(super::avatar_uri(user, 64, false)), &name);
                    paint_status_dot(ui, av.right_bottom() - vec2(3.0, 3.0), 5.0, self.store.dot_status(user.id), if resp.hovered() && can { super::over(t.surface_high, highlight) } else { t.surface_high });
                    let painter = ui.painter_at(r.with_max_x(r.right() - 40.0));
                    painter.text(pos2(av.right() + 8.0, r.top() + 16.0), Align2::LEFT_CENTER, &name, medium(16.0), t.header_primary);
                    painter.text(pos2(av.right() + 8.0, r.top() + 34.0), Align2::LEFT_CENTER, &user.username, FontId::proportional(12.0), rgba(129, 130, 138, 255));
                    let b = Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(20.0, 20.0));
                    if on {
                        ui.painter().rect_filled(b, 6.0, t.accent);
                        ui.painter().text(b.center(), Align2::CENTER_CENTER, icon::CHECK, icon_font(12.0), Color32::WHITE);
                    } else {
                        let edge = if can { if resp.hovered() { t.interactive_hover } else { t.interactive_normal } } else { t.interactive_muted };
                        ui.painter().rect_stroke(b, 6.0, Stroke::new(1.0_f32, edge));
                    }
                    if resp.on_hover_cursor(if can { CursorIcon::PointingHand } else { CursorIcon::NotAllowed }).clicked() {
                        if on {
                            dialog.picked.retain(|id| *id != user.id);
                        } else {
                            dialog.picked.push(user.id);
                        }
                    }
                }
            });
            if fresh {
                // Cancel and Create Message, side by side.
                ui.add_space(24.0);
                let (row, _) = ui.allocate_exact_size(vec2(DIALOG_W, 40.0), Sense::hover());
                let w = (DIALOG_W - 48.0 - 8.0) / 2.0;
                let cancel = Rect::from_min_size(pos2(left, row.top()), vec2(w, 40.0));
                let cr = ui.interact(cancel, egui::Id::new("group_invite_cancel"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                ui.painter().rect(cancel, 8.0, if cr.hovered() { rgba(151, 151, 159, 51) } else { rgba(151, 151, 159, 31) }, Stroke::new(1.0_f32, rgba(151, 151, 159, 41)));
                ui.painter().text(cancel.center(), Align2::CENTER_CENTER, crate::i18n::tr("Cancel"), medium(16.0), t.text_normal);
                close |= cr.clicked();
                add |= main_button(ui, Rect::from_min_size(pos2(cancel.right() + 8.0, row.top()), vec2(w, 40.0)), "Create Message");
                ui.add_space(24.0);
            } else {
                ui.add_space(16.0);
            }
        });

        if add {
            let picked = dialog.picked.clone();
            if let (Some(ch), true) = (ch, is_group) {
                // One request per person, as Discord's client does.
                for user in &picked {
                    log::info!("group dm: adding {user} to {ch}");
                    self.api(&add_tag(*user), reqwest::Method::PUT, format!("/channels/{ch}/recipients/{user}"), None);
                }
                self.group_adds.extend(picked);
                self.group_invite = None;
            } else {
                let mut recipients: Vec<Id> = channel.iter().flat_map(|c| c.recipients.iter().map(|u| u.id)).collect();
                recipients.extend(picked);
                log::info!("group dm: starting a conversation of {} people", recipients.len() + 1);
                self.api(CREATE_TAG, reqwest::Method::POST, "/users/@me/channels", Some(json!({ "recipients": recipients })));
            }
        } else if close {
            ctx.memory_mut(|m| m.surrender_focus(search_id));
            self.group_invite = None;
        }
    }

    /// Answers to Add (a toast for anyone who couldn't be added; Discord's
    /// CHANNEL_RECIPIENT_ADD updates the list) and to a new group (opened
    /// as soon as it exists).
    fn group_invite_results(&mut self) {
        let mut failed = Vec::new();
        let mut i = 0;
        while i < self.group_adds.len() {
            let user = self.group_adds[i];
            match self.api_take(&add_tag(user)) {
                Some(result) => {
                    if let Err(e) = result {
                        failed.push(e);
                    }
                    self.group_adds.swap_remove(i);
                }
                None => i += 1,
            }
        }
        if let Some(e) = failed.first() {
            self.toast(if failed.len() == 1 { crate::i18n::trf("Couldn't add them to the group: {e}", &[("e", e)]) } else { crate::i18n::trf("Couldn't add {n} people to the group: {e}", &[("n", &failed.len()), ("e", e)]) }, true);
        }
        match self.api_take(CREATE_TAG) {
            Some(Ok(v)) => {
                self.group_invite = None;
                self.store.upsert_channel(&v);
                if let Some(id) = Id::from_value(&v["id"]) {
                    self.current_guild = None;
                    self.select_channel(Some(id));
                }
            }
            Some(Err(e)) => self.toast(crate::i18n::trf("Couldn't create the group: {e}", &[("e", &e)]), true),
            None => {}
        }
    }

    /// Open the "Leave '<group>'" confirmation dialog for a group DM.
    pub fn open_leave_group(&mut self, channel: Id) {
        if self.store.channels.get(&channel).is_some_and(|c| c.kind == channel_kind::GROUP_DM) {
            self.group_leave = Some(LeaveGroup { channel, silent: false });
        }
    }

    /// Discord's confirmation before leaving a group DM, with its "Leave
    /// without notifying other members" box.
    pub fn leave_group_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.group_leave.take() else { return };
        let Some(channel) = self.store.channels.get(&dialog.channel).filter(|c| c.kind == channel_kind::GROUP_DM) else {
            return;
        };
        let name = self.store.label(channel);
        let t = self.theme.clone();
        let mut cancel = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let mut confirm = false;
        cancel |= super::guild_pages::modal_frame(ctx, &t, "leave_group", LEAVE_W, |ui| {
            let plain = egui::TextFormat {
                font_id: FontId::proportional(16.0),
                color: t.header_secondary,
                line_height: Some(20.0),
                ..Default::default()
            };
            let bold_fmt = egui::TextFormat {
                font_id: bold_font(16.0),
                ..plain.clone()
            };
            let mut job = egui::text::LayoutJob::default();
            job.append(crate::i18n::tr("Are you sure you want to leave "), 0.0, plain.clone());
            job.append(&name, 0.0, bold_fmt);
            job.append(crate::i18n::tr("? You won't be able to rejoin this group unless you are re-invited."), 0.0, plain);
            job.wrap.max_width = LEAVE_W - 48.0;
            let body = ui.fonts(|f| f.layout_job(job));
            let check_label = ui.painter().layout_no_wrap(
                crate::i18n::tr("Leave without notifying other members").into(),
                FontId::proportional(14.0),
                t.text_normal,
            );
            let body_h = body.size().y;
            let h = 56.0 + body_h + 12.0 + 24.0 + 16.0 + 40.0 + 24.0;
            let (r, _) = ui.allocate_exact_size(vec2(LEAVE_W, h), Sense::hover());
            let left = r.left() + 24.0;

            let title_font = bold_font(20.0);
            let title_text = leave_group_title(&name);
            let title_elided = super::elide_text_emoji(ui, &title_text, &title_font, LEAVE_W - 24.0 - 56.0);
            super::paint_text_emoji(ui, ui.painter(), pos2(left, r.top() + 36.0), &title_elided, title_font, t.header_primary);

            let x = Rect::from_min_size(pos2(r.right() - 8.0 - 40.0, r.top() + 8.0), vec2(40.0, 40.0));
            let xr = ui.interact(x, egui::Id::new("leave_group_close"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if xr.hovered() {
                ui.painter().rect_filled(x, 8.0, t.bg_hover);
            }
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
            cancel |= xr.clicked();

            ui.painter().galley(pos2(left, r.top() + 56.0), body, t.header_secondary);

            let check_w = (24.0 + 8.0 + check_label.size().x).min(LEAVE_W - 48.0);
            let check_row = Rect::from_min_size(pos2(left, r.top() + 56.0 + body_h + 12.0), vec2(check_w, 24.0));
            let cr = ui.interact(check_row, egui::Id::new("leave_group_silent"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let b = Rect::from_min_size(check_row.min + vec2(2.0, 2.0), vec2(20.0, 20.0));
            if dialog.silent {
                ui.painter().rect_filled(b, 4.0, t.accent);
                let p = |px: f32, py: f32| b.min + vec2(px, py);
                ui.painter().line_segment([p(5.0, 10.5), p(8.5, 14.0)], Stroke::new(2.0_f32, Color32::WHITE));
                ui.painter().line_segment([p(8.5, 14.0), p(15.0, 6.5)], Stroke::new(2.0_f32, Color32::WHITE));
            } else {
                ui.painter().rect_stroke(b, 4.0, Stroke::new(1.5_f32, t.interactive_normal));
            }
            ui.painter().galley(pos2(b.right() + 10.0, check_row.center().y - check_label.size().y / 2.0), check_label, t.text_normal);
            if cr.clicked() {
                dialog.silent = !dialog.silent;
            }

            let bw = (LEAVE_W - 48.0 - 8.0) / 2.0;
            let no = Rect::from_min_size(pos2(left, r.bottom() - 24.0 - 40.0), vec2(bw, 40.0));
            let yes = no.translate(vec2(bw + 8.0, 0.0));
            let nr = ui.interact(no, egui::Id::new("leave_group_cancel"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().rect(no, 8.0, overlay(if nr.hovered() { 0.2 } else { 0.12 }), Stroke::new(1.0_f32, rgba(151, 151, 159, 10)));
            ui.painter().text(no.center(), Align2::CENTER_CENTER, crate::i18n::tr("Cancel"), medium(16.0), t.header_primary);
            cancel |= nr.clicked();

            let yr = ui.interact(yes, egui::Id::new("leave_group_ok"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let fill = if yr.hovered() { CRITICAL_HOVER } else { CRITICAL };
            ui.painter().rect(yes, 8.0, fill, Stroke::new(1.0_f32, rgba(255, 255, 255, 20)));
            ui.painter().text(yes.center(), Align2::CENTER_CENTER, crate::i18n::tr("Leave Group"), medium(16.0), Color32::WHITE);
            confirm |= yr.clicked();
        });
        if confirm {
            log::info!("group dm: leaving {} (silent={})", dialog.channel, dialog.silent);
            self.backend.send(crate::backend::Command::LeaveGroup { channel: dialog.channel, silent: dialog.silent });
        } else if !cancel {
            self.group_leave = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_only_sends_changed_fields() {
        assert_eq!(group_changes("Old", "", &None), json!({"name": ""}));
        assert_eq!(group_changes("Old", "Old", &Some(None)), json!({"icon": null}));
        assert_eq!(group_changes("", "New", &Some(None)), json!({"name":"New","icon":null}));
    }

    #[test]
    fn leave_title_quotes_group_name() {
        assert_eq!(leave_group_title("crab rave planning"), "Leave 'crab rave planning'");
        assert_eq!(leave_group_title("Ferris, Corro"), "Leave 'Ferris, Corro'");
    }
}
