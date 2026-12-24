//! Server Settings → Roles: moving roles, a role's menu, its "Manage
//! Members" tab and "View Server As Role".

use super::{bold_font, btn, input, Act, Btn, Modal, RoleRow, Ss, Theme, ROLE_ROW, TAB_DISPLAY, TAB_MEMBERS};
use crate::app::RustCord;
use crate::backend::Command;
use crate::i18n::{tr, trf};
use crate::style::{icon, icon_font, overlay};
use crate::ui::guild_menu::{draw_menu, item, sub_path_id, Row};
use discord::model::{permissions::MANAGE_ROLES, Id};
use eframe::egui::{self, pos2, vec2, Align2, CursorIcon, FontId, Frame, Pos2, Rect, Response, Sense, Stroke, TopBottomPanel, Ui};
use serde_json::Value;

/// Discord adds at most this many members to a role at once.
const MAX_ADD: usize = 30;
/// A member search waits for typing to pause this long (seconds).
const TYPING_PAUSE: f64 = 0.35;

/// The "Add members" dialog.
#[derive(Clone)]
pub(super) struct AddMembers {
    pub guild: Id,
    pub role: Id,
    pub query: String,
    /// The query last asked of Discord, and when the text last changed.
    sent: String,
    edited_at: f64,
    pub picked: Vec<Id>,
}

pub(super) fn tag_role_members(g: Id, role: Id) -> String {
    format!("ss:role-members:{g}:{role}")
}

/// The new positions after moving the role at `from` to `to` in a list that
/// is highest first: only the roles whose position changed.
fn moved(list: &[(Id, i64)], from: usize, to: usize) -> Vec<(Id, i64)> {
    let to = to.min(list.len().saturating_sub(1));
    if from >= list.len() || from == to {
        return Vec::new();
    }
    let mut order = list.to_vec();
    let role = order.remove(from);
    order.insert(to, role);
    let n = order.len() as i64;
    order.iter().zip((1..=n).rev()).filter(|((_, old), new)| old != new).map(|(&(id, _), new)| (id, new)).collect()
}

/// [`moved`] among the roles from index `first` down: the ones above (yours
/// and higher) keep their positions, as Discord requires.
fn moved_below(list: &[(Id, i64)], first: usize, from: usize, to: usize) -> Vec<(Id, i64)> {
    if from < first {
        return Vec::new();
    }
    moved(&list[first..], from - first, to.saturating_sub(first))
}

#[derive(Clone, Copy)]
enum RoleAct {
    Edit,
    Duplicate,
    Members,
    ViewAs,
    Up,
    Down,
    CopyId,
    Delete,
}

/// Only writable role fields. A custom icon hash isn't an upload.
pub(super) fn duplicate_role(role: &Value) -> Value {
    let name = role["name"].as_str().unwrap_or_default();
    let mut body = serde_json::json!({
        "name": trf("{name} copy", &[("name", &name)]).chars().take(100).collect::<String>(),
        "permissions": role["permissions"],
        "color": role["color"],
        "hoist": role["hoist"],
        "mentionable": role["mentionable"],
    });
    for key in ["colors", "unicode_emoji"] {
        if !role[key].is_null() {
            body[key] = role[key].clone();
        }
    }
    body
}

/// The open role menu: (role, where, the frame it opened on).
fn menu_id() -> egui::Id {
    egui::Id::new("ss_role_menu")
}

pub(super) fn role_menu_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<(Id, Pos2, u64)>(menu_id()).is_some())
}

pub(super) fn close_role_menu(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<(Id, Pos2, u64)>(menu_id()));
}

impl RustCord {
    /// After the Roles list's rows: dragging one to a new place, and their menu.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ss_role_rows_end(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id, roles: &[RoleRow], reorder: bool, rows: Vec<(Id, Rect, Response)>) {
        let order: Vec<(Id, i64)> = roles.iter().filter(|r| r.id != g).map(|r| (r.id, r.position)).collect();
        let manage = self.store.guild_perms(g) & MANAGE_ROLES != 0;
        let top = self.store.my_top_role(g);
        // The highest place a role you manage can take: under your own.
        let first = order.iter().position(|&(_, p)| p < top).unwrap_or(order.len());
        let movable = |i: usize| manage && i >= first && i < order.len();
        let ctx = ui.ctx().clone();

        for (id, row, resp) in &rows {
            let Some(from) = order.iter().position(|(r, _)| r == id) else { continue };
            let more = Rect::from_center_size(pos2(row.right() - 62.0, row.center().y), vec2(30.0, 30.0));
            let on_more = resp.interact_pointer_pos().is_some_and(|p| more.contains(p));
            if resp.secondary_clicked() || (resp.clicked() && on_more) {
                let at = resp.interact_pointer_pos().unwrap_or(more.left_bottom());
                let opened = ctx.cumulative_pass_nr();
                ctx.data_mut(|d| {
                    d.insert_temp(menu_id(), (*id, at, opened));
                    d.remove::<Vec<usize>>(sub_path_id());
                });
            } else if resp.clicked() {
                st.role_sel = Some(*id);
                st.role_tab = TAB_DISPLAY;
            }
            if reorder && movable(from) && ui.is_rect_visible(*row) {
                // The drag handle: two columns of dots.
                let color = if resp.hovered() || resp.dragged() { t.interactive_hover } else { t.text_muted };
                for (dx, dy) in [(0.0, -5.0), (0.0, 0.0), (0.0, 5.0), (5.0, -5.0), (5.0, 0.0), (5.0, 5.0)] {
                    ui.painter().circle_filled(pos2(row.left() + 9.0 + dx, row.center().y + dy), 1.5, color);
                }
                if resp.hovered() {
                    ctx.set_cursor_icon(CursorIcon::Grab);
                }
            }
            // (A search hides rows, so places can't be told from it.)
            if !(reorder && movable(from)) || !(resp.dragged() || resp.drag_stopped()) {
                continue;
            }
            let (Some(p), Some(start)) = (ctx.pointer_latest_pos(), rows.first().map(|r| r.1.top())) else { continue };
            let to = (((p.y - start) / ROLE_ROW).floor().max(0.0) as usize).clamp(first, order.len() - 1);
            if resp.drag_stopped() {
                acts.push(Act::MoveRoles(moved_below(&order, first, from, to)));
            } else {
                let y = start + ROLE_ROW * (to + usize::from(to > from)) as f32;
                ui.painter().hline(row.x_range(), y, Stroke::new(3.0_f32, t.text_link));
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            }
        }

        let Some((id, at, opened)) = ctx.data(|d| d.get_temp::<(Id, Pos2, u64)>(menu_id())) else { return };
        let (Some(role), Some(from)) = (roles.iter().find(|r| r.id == id), order.iter().position(|(r, _)| *r == id)) else {
            close_role_menu(&ctx);
            return;
        };
        let mut menu = vec![
            item(Some(icon::EDIT), tr("Edit Role"), RoleAct::Edit),
            item(Some(icon::PEOPLE), tr("Manage Members"), RoleAct::Members),
            item(None, tr("View Server As Role"), RoleAct::ViewAs),
        ];
        if self.ss_can_edit_role(g, role) {
            menu.push(Row::Item {
                glyph: Some(icon::COPY), label: tr("Duplicate Role").into(), sub: None,
                act: RoleAct::Duplicate, danger: false, enabled: !st.busy(|p| matches!(p, super::Pending::CreateRole)),
            });
        }
        if movable(from) {
            menu.push(Row::Sep);
            if from > first {
                menu.push(item(None, tr("Move Up"), RoleAct::Up));
            }
            if from + 1 < order.len() {
                menu.push(item(None, tr("Move Down"), RoleAct::Down));
            }
        }
        menu.push(Row::Sep);
        menu.push(item(None, tr("Copy Role ID"), RoleAct::CopyId));
        if self.ss_can_edit_role(g, role) {
            menu.push(Row::Item { glyph: None, label: tr("Delete Role").into(), sub: None, act: RoleAct::Delete, danger: true, enabled: true });
        }
        let mut picked = None;
        let mut rects = Vec::new();
        draw_menu(&ctx, t, menu_id(), at, &menu, 0, &mut picked, &mut rects);
        let outside = ctx.cumulative_pass_nr() > opened + 1
            && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r| r.contains(p))));
        if picked.is_some() || outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_role_menu(&ctx);
        }
        match picked {
            Some(a @ (RoleAct::Edit | RoleAct::Members)) => {
                st.role_sel = Some(id);
                st.role_tab = if matches!(a, RoleAct::Members) { TAB_MEMBERS } else { TAB_DISPLAY };
            }
            Some(RoleAct::ViewAs) => acts.push(Act::ViewAs(id)),
            Some(RoleAct::Duplicate) => acts.push(Act::DuplicateRole(id)),
            Some(RoleAct::Up) => acts.push(Act::MoveRoles(moved_below(&order, first, from, from - 1))),
            Some(RoleAct::Down) => acts.push(Act::MoveRoles(moved_below(&order, first, from, from + 1))),
            Some(RoleAct::CopyId) => ctx.copy_text(id.to_string()),
            Some(RoleAct::Delete) => st.modal = Some(Modal::DeleteRole { id, name: role.name.clone() }),
            None => {}
        }
    }

    /// A member's server nickname or display name, and their username.
    fn role_member_names(&self, g: Id, user: Id) -> (String, String) {
        let u = self.store.users.get(&user);
        let nick = self.store.members.get(&(g, user)).and_then(|m| m.nick.clone());
        let name = nick.or_else(|| u.map(|u| u.display_name().to_string())).unwrap_or_else(|| user.to_string());
        (name, u.map(|u| u.username.clone()).unwrap_or_default())
    }

    /// One person's row: avatar, name and username.
    fn role_member_row(&self, ui: &mut Ui, t: &Theme, g: Id, user: Id) -> (Rect, Response) {
        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
        if ui.is_rect_visible(row) {
            if resp.hovered() {
                ui.painter().rect_filled(row, 6.0, overlay(0.06));
            }
            let (name, username) = self.role_member_names(g, user);
            let av = Rect::from_center_size(pos2(row.left() + 24.0, row.center().y), vec2(32.0, 32.0));
            crate::ui::paint_avatar(ui, av, self.store.users.get(&user).map(|u| u.avatar_or_default(64)), &name);
            let p = ui.painter_at(Rect::from_min_max(row.min, pos2(row.right() - 40.0, row.bottom())));
            let after = p.text(pos2(av.right() + 12.0, row.center().y), Align2::LEFT_CENTER, &name, bold_font(14.0), t.header_primary);
            p.text(pos2(after.right() + 8.0, row.center().y), Align2::LEFT_CENTER, username, FontId::proportional(13.0), t.text_muted);
        }
        (row, resp)
    }

    /// The role editor's "Manage Members" tab.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ss_role_members(&self, ui: &mut Ui, t: &Theme, acts: &mut Vec<Act>, modal: &mut Option<Modal>, search: &mut String, g: Id, role: Id, editable: bool) {
        let tag = tag_role_members(g, role);
        let path = format!("/guilds/{g}/roles/{role}/member-ids");
        let v = match self.api_result(&tag) {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                ui.label(trf("Couldn't load the members: {error}", &[("error", e)]));
                if btn(ui, t, Btn::Primary, "Retry", true).clicked() {
                    acts.push(Act::Refetch(tag, path));
                }
                return;
            }
            None => {
                ui.spinner();
                if !self.api_busy(&tag) {
                    acts.push(Act::Refetch(tag, path));
                }
                return;
            }
        };
        let ids: Vec<Id> = v.as_array().into_iter().flatten().filter_map(Id::from_value).collect();
        let unknown: Vec<Id> = ids.iter().copied().filter(|u| !self.store.users.contains_key(u) && !self.store.members_requested.contains(&(g, *u))).collect();
        if !unknown.is_empty() {
            acts.push(Act::Run(Box::new(move |app: &mut RustCord| {
                for chunk in unknown.chunks(100) {
                    app.store.members_requested.extend(chunk.iter().map(|u| (g, *u)));
                    app.backend.send(Command::RequestMembers { guild: g, users: chunk.to_vec() });
                }
            })));
        }

        ui.horizontal(|ui| {
            let w = ui.available_width() - 150.0;
            input(ui, t, egui::Id::new("ss_role_member_search"), search, "Search Members", 1, 100, w);
            ui.add_space(8.0);
            if btn(ui, t, Btn::Primary, "Add Members", editable).clicked() {
                *modal = Some(Modal::AddRoleMembers(AddMembers { guild: g, role, query: String::new(), sent: String::new(), edited_at: 0.0, picked: Vec::new() }));
            }
        });
        ui.add_space(12.0);
        let q = search.trim().to_lowercase();
        let mut shown = 0;
        for user in ids {
            let (name, username) = self.role_member_names(g, user);
            if !q.is_empty() && !name.to_lowercase().contains(&q) && !username.to_lowercase().contains(&q) {
                continue;
            }
            shown += 1;
            let (row, _) = self.role_member_row(ui, t, g, user);
            if !editable || !ui.is_rect_visible(row) {
                continue;
            }
            let x = Rect::from_center_size(pos2(row.right() - 18.0, row.center().y), vec2(24.0, 24.0));
            let xr = ui.interact(x, egui::Id::new(("ss_role_member_remove", user.0)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(11.0), if xr.hovered() { t.danger } else { t.interactive_normal });
            if xr.on_hover_text(tr("Remove Member")).clicked() {
                acts.push(Act::RemoveRoleMember(role, user));
            }
        }
        if shown == 0 {
            ui.label(egui::RichText::new(tr("No members were found.")).color(t.text_muted));
        }
    }

    /// The "Add members" dialog's search box and list of people to pick.
    pub(super) fn ss_add_members_body(&self, ui: &mut Ui, t: &Theme, f: &mut AddMembers) {
        let w = ui.available_width();
        let before = f.query.clone();
        input(ui, t, egui::Id::new("ss_add_members_search"), &mut f.query, "Search Members", 1, 100, w);
        let now = ui.input(|i| i.time);
        if f.query != before {
            f.edited_at = now;
        }
        let q = f.query.trim().to_lowercase();
        // Discord's gateway search finds people RustCord doesn't know yet.
        if !q.is_empty() && q != f.sent {
            if now - f.edited_at >= TYPING_PAUSE {
                self.backend.send(Command::SearchMembers { guild: f.guild, query: q.clone() });
                f.sent = q.clone();
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(TYPING_PAUSE));
            }
        }
        let have: Vec<Id> = match self.api_result(&tag_role_members(f.guild, f.role)) {
            Some(Ok(Value::Array(a))) => a.iter().filter_map(Id::from_value).collect(),
            _ => Vec::new(),
        };
        let mut people: Vec<(String, Id)> = self
            .store
            .members
            .keys()
            .filter(|(g, u)| *g == f.guild && !have.contains(u))
            .map(|&(g, u)| (self.role_member_names(g, u), u))
            .filter(|((name, username), _)| q.is_empty() || name.to_lowercase().contains(&q) || username.to_lowercase().contains(&q))
            .map(|((name, _), u)| (name.to_lowercase(), u))
            .collect();
        people.sort();
        ui.add_space(8.0);
        egui::ScrollArea::vertical().max_height(260.0).min_scrolled_height(260.0).show(ui, |ui| {
            for (_, user) in people {
                let (row, resp) = self.role_member_row(ui, t, f.guild, user);
                let on = f.picked.contains(&user);
                let c = pos2(row.right() - 18.0, row.center().y);
                ui.painter().circle_stroke(c, 9.0, Stroke::new(1.5_f32, t.interactive_normal));
                if on {
                    ui.painter().circle_filled(c, 5.0, t.text_link);
                }
                if resp.clicked() {
                    if on {
                        f.picked.retain(|u| *u != user);
                    } else if f.picked.len() < MAX_ADD {
                        f.picked.push(user);
                    }
                }
            }
        });
    }

    /// "View Server As Role": show the server as someone with only that role.
    pub(super) fn view_server_as(&mut self, g: Id, role: Id) {
        self.store.view_as = Some((g, role));
        let here = self.current_guild == Some(g) && self.current_channel.is_some_and(|c| self.store.can_open_unasked(c) && self.store.channels.get(&c).is_some_and(|ch| ch.guild_id == Some(g)));
        if !here {
            self.select_guild(Some(g));
        }
    }

    /// The bar over the previewed server, with the way back.
    pub fn view_as_notice_ui(&mut self, ctx: &egui::Context) {
        let Some((g, role)) = self.store.view_as.filter(|(g, _)| self.current_guild == Some(*g)) else { return };
        let name = self.store.role_name(Some(g), role).unwrap_or_else(|| "@everyone".into());
        let (bg, fg) = self.theme.notice_positive;
        let hover = self.theme.bg_hover;
        let mut leave = false;
        TopBottomPanel::top("view_as_notice").exact_height(36.0).show_separator_line(false).frame(Frame::none().fill(bg)).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(12.0);
                ui.label(egui::RichText::new(trf("You are currently viewing the server as the role {name}", &[("name", &name)])).color(fg));
                ui.add_space(10.0);
                leave = crate::ui::button::notice_button(ui, "Stop Viewing", fg, hover).clicked();
            });
        });
        if leave {
            self.store.view_as = None;
            self.open_server_roles(g);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Roles highest first, as the page lists them.
    fn list() -> Vec<(Id, i64)> {
        vec![(Id(4), 4), (Id(3), 3), (Id(2), 2), (Id(1), 1)]
    }

    #[test]
    fn copy_preserves_permissions_and_colours_but_leaves_identity_to_discord() {
        let role = serde_json::json!({
            "name": "Mods", "id": "42", "managed": false, "position": 7, "icon": "hash",
            "permissions": "9007199254740993", "color": 23, "hoist": true, "mentionable": false,
            "colors": { "primary_color": 23, "secondary_color": 13, "tertiary_color": null }
        });
        assert_eq!(duplicate_role(&role), serde_json::json!({
            "name": "Mods copy", "permissions": "9007199254740993", "color": 23,
            "hoist": true, "mentionable": false, "colors": role["colors"]
        }));
    }

    #[test]
    fn moving_a_role_renumbers_only_the_roles_it_passes() {
        assert_eq!(moved(&list(), 2, 1), vec![(Id(2), 3), (Id(3), 2)]);
        assert_eq!(moved(&list(), 0, 2), vec![(Id(3), 4), (Id(2), 3), (Id(4), 2)]);
    }

    #[test]
    fn roles_above_yours_are_never_renumbered() {
        // Yours is the second one; the three under it share a position.
        let list = [(Id(9), 5), (Id(8), 3), (Id(3), 1), (Id(2), 1), (Id(1), 1)];
        assert_eq!(moved_below(&list, 2, 4, 2), vec![(Id(1), 3), (Id(3), 2)]);
    }

    #[test]
    fn a_role_dropped_where_it_was_changes_nothing() {
        assert!(moved(&list(), 1, 1).is_empty());
        assert!(moved(&list(), 1, 9).len() == 3);
    }
}
