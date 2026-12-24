//! Discord's Reactions and Votes dialogs share the same paged user list.

use super::button::{Alert, Button};
use crate::app::RustCord;
use crate::i18n::tr;
use crate::style::{bold_font, icon, icon_font};
use discord::model::{Id, Message, ReactionEmoji, User};
use eframe::egui::{self, pos2, vec2, Align2, CursorIcon, FontId, Frame, Key, Margin, Order, Rect, RichText, ScrollArea, Sense, Stroke};
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;

const PAGE: usize = 100;
const EXPIRE: &str = "poll:expire";

pub enum MessageConfirm {
    EndPoll,
    Clear(Option<ReactionEmoji>),
    /// The ✕ beside a message's embeds (Shift skips this).
    SuppressEmbeds,
}

pub struct ReactionsDialog {
    channel: Id,
    msg: Id,
    selected: usize,
    tabs: Vec<Tab>,
    opened: u64,
}

enum Target {
    Reaction { emoji: ReactionEmoji, burst: bool },
    Votes(u32),
}

impl Target {
    fn path(&self, channel: Id, msg: Id, after: Option<Id>) -> String {
        let (base, kind) = match self {
            Self::Reaction { emoji, burst } => (format!("/channels/{channel}/messages/{msg}/reactions/{}", emoji.api_path()), u8::from(*burst)),
            Self::Votes(id) => (format!("/channels/{channel}/polls/{msg}/answers/{id}"), 2),
        };
        let cursor = after.map(|id| format!("&after={id}")).unwrap_or_default();
        format!("{base}?limit={PAGE}{cursor}&type={kind}")
    }

    fn count(&self, m: &Message) -> u32 {
        match self {
            Self::Votes(id) => m.poll.as_ref().map_or(0, |p| p.votes(*id).0),
            Self::Reaction { emoji, burst } => m.reactions.iter().find(|r| r.emoji.same(emoji))
                .map_or(0, |r| if *burst { r.count_details.burst } else { r.normal_count() }),
        }
    }
}

fn remove_path(channel: Id, msg: Id, emoji: &ReactionEmoji, user: Id, burst: bool) -> String {
    let kind = u8::from(burst);
    format!("/channels/{channel}/messages/{msg}/reactions/{}/{kind}/{user}?location=Message&burst={burst}", emoji.api_path())
}

struct Tab {
    target: Target,
    users: Vec<User>,
    pending: Option<String>,
    after: Option<Id>,
    done: bool,
    error: Option<String>,
}

impl Tab {
    fn new(target: Target) -> Self {
        Self { target, users: Vec::new(), pending: None, after: None, done: false, error: None }
    }

    fn append(&mut self, mut value: Value) -> Result<(), String> {
        if matches!(self.target, Target::Votes(_)) {
            value = value.get_mut("users").map(Value::take).unwrap_or_default();
        }
        let page: Vec<User> = serde_json::from_value(value).map_err(|e| e.to_string())?;
        let last = page.last().map(|u| u.id);
        self.done = page.len() < PAGE || last == self.after;
        self.after = last;
        self.users.extend(page);
        Ok(())
    }
}

impl ReactionsDialog {
    /// A late page belongs only to the tab and dialog that asked for it.
    pub(crate) fn loaded(&mut self, tag: &str, result: Result<Value, String>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.pending.as_deref() == Some(tag)) else { return };
        tab.pending = None;
        tab.error = result.and_then(|v| tab.append(v)).err();
    }

    pub(crate) fn removed(&mut self, d: &Value) {
        if Id::from_value(&d["message_id"]) != Some(self.msg) {
            return;
        }
        let Some(user) = Id::from_value(&d["user_id"]) else { return };
        let burst = d["burst"] == true || d["type"] == 1;
        let emoji = ReactionEmoji::deserialize(&d["emoji"]).ok();
        for tab in &mut self.tabs {
            let matches = match &tab.target {
                Target::Reaction { emoji: e, burst: b } => *b == burst && emoji.as_ref().is_some_and(|v| e.same(v)),
                Target::Votes(id) => d["answer_id"] == *id,
            };
            if matches {
                tab.users.retain(|u| u.id != user);
            }
        }
    }
}

fn emoji_image(e: &ReactionEmoji) -> Option<String> {
    match (e.id, e.name.as_deref()) {
        (Some(id), _) => Some(super::emoji_img(id, e.animated, 48)),
        (None, Some(n)) => Some(crate::emoji::twemoji_url(n)),
        _ => None,
    }
}

impl RustCord {
    pub(super) fn can_manage_messages(&self, channel: Id) -> bool {
        const MANAGE_MESSAGES: u64 = 1 << 13;
        self.store.channels.get(&channel).and_then(|c| Some((c.guild_id?, self.store.channel_perms(c))))
            .is_some_and(|(g, p)| p.unwrap_or_else(|| self.store.guild_perms(g)) & MANAGE_MESSAGES != 0)
    }

    /// Discord reopens an archived thread before removing reactions there.
    /// "Remove All Embeds": the message's flags with SUPPRESS_EMBEDS (4).
    pub(super) fn suppress_embeds(&mut self, channel: Id, msg: Id) {
        let Some(flags) = self.store.message(channel, msg).map(|m| m.flags) else { return };
        self.api("suppress_embeds", Method::PATCH, format!("/channels/{channel}/messages/{msg}"), Some(serde_json::json!({ "flags": flags | 4 })));
    }

    fn remove_reactions(&mut self, channel: Id, path: String) {
        const MANAGE_THREADS: u64 = 1 << 34;
        let Some(c) = self.store.channels.get(&channel) else { return };
        let reopen = format!("reaction-unarchive:{path}");
        let delete = format!("reaction-remove:{path}");
        if self.api_busy(&reopen) || self.api_busy(&delete) {
            return;
        }
        if discord::model::channel_kind::is_thread(c.kind) && c.archived()
            && (!c.locked() || self.store.channel_perms(c).is_some_and(|p| p & MANAGE_THREADS != 0))
        {
            self.api(&reopen, Method::PATCH, format!("/channels/{channel}"), Some(serde_json::json!({"archived":false})));
        } else {
            self.api(&delete, Method::DELETE, path, None);
        }
    }

    pub fn open_reactions(&mut self, channel: Id, msg: Id, emoji: Option<&ReactionEmoji>) {
        let Some(m) = self.store.message(channel, msg) else { return };
        let mut tabs = Vec::new();
        let mut selected = 0;
        for r in &m.reactions {
            if emoji.is_some_and(|e| r.emoji.same(e)) {
                selected = tabs.len();
            }
            for (burst, count) in [(false, r.normal_count()), (true, r.count_details.burst)] {
                if count > 0 {
                    tabs.push(Tab::new(Target::Reaction { emoji: r.emoji.clone(), burst }));
                }
            }
        }
        self.reactions_dialog = Some(ReactionsDialog { channel, msg, selected, tabs, opened: self.ctx.cumulative_pass_nr() });
    }

    pub(super) fn open_votes(&mut self, channel: Id, msg: Id, answer: Option<u32>) {
        if self.join_first(channel, super::discover::JoinAsk::SeeVotes) {
            return;
        }
        let Some(p) = self.store.message(channel, msg).and_then(|m| m.poll.as_ref()) else { return };
        let selected = p.answers.iter().position(|a| Some(a.answer_id) == answer).unwrap_or(0);
        let tabs = p.answers.iter().map(|a| Tab::new(Target::Votes(a.answer_id))).collect();
        self.reactions_dialog = Some(ReactionsDialog { channel, msg, selected, tabs, opened: self.ctx.cumulative_pass_nr() });
    }

    fn message_confirm_ui(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.api_take(EXPIRE) {
            match result {
                Ok(v) => {
                    if let (Some(ch), Some(id)) = (Id::from_value(&v["channel_id"]), Id::from_value(&v["id"])) {
                        if let (Some(m), Ok(poll)) = (self.store.message_mut(ch, id), discord::model::Poll::deserialize(&v["poll"])) {
                            m.poll = Some(poll);
                        }
                    }
                }
                Err(e) => self.toast(e, true),
            }
        }
        let Some((channel, msg, action)) = self.message_confirm.take() else { return };
        let Some(m) = self.store.message(channel, msg).filter(|m| !m.meta.deleted && !m.meta.pending && !m.meta.failed) else { return };
        let (title, text, button) = match &action {
            MessageConfirm::EndPoll => {
                let Some(p) = m.poll.as_ref() else { return };
                if Some(m.author.id) != self.store.me_id() || self.store.lurking_in(channel) || super::compose_tools::poll_closed(p) {
                    return;
                }
                ("End Poll Now?", "This will close the poll immediately and reveal the results.", Button::critical("End Poll Now").enabled(!self.api_busy(EXPIRE)))
            }
            MessageConfirm::Clear(emoji) => {
                if !self.can_manage_messages(channel) || m.reactions.is_empty() {
                    return;
                }
                if let Some(e) = emoji {
                    if !m.reactions.iter().any(|r| r.emoji.same(e)) {
                        return;
                    }
                    ("Remove Reactions for Emoji", "Are you sure you want to remove all of the reactions for this emoji from this message?", Button::critical("Remove Reactions"))
                } else {
                    ("Remove All Reactions", "Are you sure you want to remove all reactions from this message?", Button::critical("Remove All Reactions"))
                }
            }
            MessageConfirm::SuppressEmbeds => ("Are you sure?", "This will remove all embeds on this message for everyone.", Button::critical("Remove All Embeds")),
        };
        let hint = matches!(action, MessageConfirm::SuppressEmbeds);
        let t = self.theme.clone();
        let answer = Alert::new("message_confirm", tr(title), button).subtitle(tr(text)).show(ctx, &t, |ui| {
            if hint {
                ui.add(egui::Label::new(egui::RichText::new(tr("Hold shift when clearing embeds to skip this modal.")).size(16.0).color(t.text_muted)).wrap());
            }
        });
        if answer.confirm {
            match action {
                MessageConfirm::EndPoll => self.api(EXPIRE, Method::POST, format!("/channels/{channel}/polls/{msg}/expire"), None),
                MessageConfirm::SuppressEmbeds => self.suppress_embeds(channel, msg),
                MessageConfirm::Clear(emoji) => {
                    let suffix = emoji.map(|e| format!("/{}", e.api_path())).unwrap_or_default();
                    self.remove_reactions(channel, format!("/channels/{channel}/messages/{msg}/reactions{suffix}"));
                }
            }
        } else if !answer.cancel {
            self.message_confirm = Some((channel, msg, action));
        }
    }

    pub fn reactions_dialog_ui(&mut self, ctx: &egui::Context) {
        self.message_confirm_ui(ctx);
        let Some(mut dialog) = self.reactions_dialog.take() else { return };
        let (channel, msg) = (dialog.channel, dialog.msg);
        let Some(m) = self.store.message(channel, msg) else { return };
        let votes = dialog.tabs.first().is_some_and(|tab| matches!(tab.target, Target::Votes(_)));
        if votes && m.poll.is_none() {
            return;
        }
        if !votes {
            dialog.tabs.retain(|tab| tab.target.count(m) > 0);
        }
        if dialog.tabs.is_empty() {
            return;
        }
        let mut selected = dialog.selected.min(dialog.tabs.len() - 1);
        let guild = m.guild_id.or_else(|| self.store.channels.get(&channel).and_then(|c| c.guild_id));
        let lurking = self.store.lurking_in(channel);
        let manage = !votes && !m.meta.deleted && !m.meta.pending && !m.meta.failed && self.can_manage_messages(channel);
        let mut remove = None;
        let mut clear = None;
        let mut scroll_more = false;
        let t = &self.theme;
        let screen = ctx.screen_rect();
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        // Dim the app; a click outside closes.
        close |= crate::style::backdrop(ctx, "reactions_dim", Order::Foreground, 178).clicked();
        let mut open_profile: Option<(User, egui::Pos2)> = None;
        let width = if votes { 640.0_f32 } else if manage { 520.0 } else { 480.0 };
        let size = vec2(width.min(screen.width() - 32.0), 440.0_f32.min(screen.height() - 32.0));
        egui::Area::new(egui::Id::new("reactions_dialog")).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            Frame::none().fill(t.bg_floating).rounding(12.0).stroke(Stroke::new(1.0_f32, t.border_subtle)).inner_margin(Margin::same(0.0)).show(ui, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                // Header: title and ✕.
                let (head, _) = ui.allocate_exact_size(vec2(size.x, 56.0), Sense::hover());
                ui.painter().text(pos2(head.left() + 16.0, head.center().y), Align2::LEFT_CENTER, tr(if votes { "Votes" } else { "Reactions" }), bold_font(20.0), t.header_primary);
                let x = Rect::from_center_size(pos2(head.right() - 28.0, head.center().y), vec2(32.0, 32.0));
                let xr = ui.interact(x, ui.id().with("close"), Sense::click());
                ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), if xr.hovered() { t.interactive_hover } else { t.interactive_normal });
                close |= xr.on_hover_cursor(CursorIcon::PointingHand).clicked();
                ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0_f32, t.border_subtle));

                let body_h = size.y - 57.0;
                ui.horizontal_top(|ui| {
                    let left = (if votes { 220.0_f32 } else if manage { 144.0 } else { 104.0 }).min(size.x * 0.44);
                    ui.allocate_ui_with_layout(vec2(left, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(left);
                        ui.set_height(body_h);
                        ScrollArea::vertical().id_salt(("reactions_left", dialog.opened)).max_width(left).max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                            ui.add_space(8.0);
                            for (i, tab) in dialog.tabs.iter().enumerate() {
                                let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if votes { 44.0 } else { 36.0 }), Sense::click());
                                let pill = row.shrink2(vec2(8.0, 2.0));
                                let on = i == selected;
                                if on || resp.hovered() {
                                    ui.painter().rect_filled(pill, 8.0, crate::style::rgba(151, 151, 159, if on { 61 } else { 31 }));
                                }
                                let color = if on { t.header_primary } else { t.interactive_normal };
                                let count = tab.target.count(m);
                                let cy = pill.center().y;
                                let mut resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                let mut delete = false;
                                match &tab.target {
                                    Target::Votes(id) => {
                                        let Some(a) = m.poll.as_ref().and_then(|p| p.answers.iter().find(|a| a.answer_id == *id)) else { continue };
                                        let mut x = pill.left() + 10.0;
                                        if let Some(url) = a.poll_media.emoji.as_ref().and_then(emoji_image) {
                                            egui::Image::new(url).paint_at(ui, Rect::from_center_size(pos2(x + 10.0, cy), vec2(20.0, 20.0)));
                                            x += 26.0;
                                        }
                                        let right = ui.painter().text(pos2(pill.right() - 10.0, cy), Align2::RIGHT_CENTER, count.to_string(), bold_font(14.0), color);
                                        let label = a.poll_media.text.as_deref().unwrap_or_default();
                                        let clip = pill.with_max_x(right.left() - 6.0);
                                        let text = ui.painter_at(clip).text(pos2(x, cy), Align2::LEFT_CENTER, label, crate::style::medium(14.0), color);
                                        if text.right() > clip.right() {
                                            resp = resp.on_hover_text(label);
                                        }
                                    }
                                    Target::Reaction { emoji, burst } => {
                                        if let Some(url) = emoji_image(emoji) {
                                            egui::Image::new(url).paint_at(ui, Rect::from_center_size(pos2(pill.left() + 18.0, cy), vec2(20.0, 20.0)));
                                        }
                                        if *burst {
                                            ui.painter().text(pos2(pill.left() + 33.0, cy), Align2::CENTER_CENTER, icon::BOLT, icon_font(12.0), t.accent);
                                            resp = resp.on_hover_text(tr("Super Reactions"));
                                        }
                                        ui.painter().text(pos2(pill.left() + 44.0, cy), Align2::LEFT_CENTER, count.to_string(), bold_font(14.0), color);
                                        if manage && resp.hovered() {
                                            let x = pos2(pill.right() - 14.0, cy);
                                            delete = ui.rect_contains_pointer(Rect::from_center_size(x, vec2(26.0, 28.0)));
                                            ui.painter().text(x, Align2::CENTER_CENTER, icon::CLOSE, icon_font(13.0), if delete { t.danger } else { t.interactive_normal });
                                            if delete {
                                                resp = resp.on_hover_text(tr("Remove Reactions for Emoji"));
                                                if resp.clicked() {
                                                    clear = Some(emoji.clone());
                                                }
                                            }
                                        }
                                    }
                                }
                                if resp.clicked() && !delete {
                                    selected = i;
                                }
                            }
                            ui.add_space(8.0);
                        });
                    });
                    let (line, _) = ui.allocate_exact_size(vec2(1.0, body_h), Sense::hover());
                    ui.painter().rect_filled(line, 0.0, t.border_subtle);
                    let right_w = size.x - left - 1.0;
                    let tab = &dialog.tabs[selected];
                    ui.allocate_ui_with_layout(vec2(right_w, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(right_w);
                        ui.set_height(body_h);
                        if let Some(error) = &tab.error {
                            ui.add_space(16.0);
                            ui.label(RichText::new(error).size(14.0).color(t.text_muted));
                            return;
                        }
                        if tab.users.is_empty() {
                            if votes && (tab.done || tab.target.count(m) == 0) {
                                ui.centered_and_justified(|ui| {
                                    ui.label(RichText::new(tr("There are no votes for this answer.")).size(14.0).color(t.text_muted));
                                });
                            } else if !lurking {
                                super::chat_placeholder::user_rows(ui, selected as u64, t.text_normal, 24.0, false);
                            }
                            return;
                        }
                        let list = ScrollArea::vertical().id_salt(("reactions_right", dialog.opened, selected))
                            .max_width(right_w).max_height(body_h).auto_shrink([false, false])
                            .show_rows(ui, 44.0, tab.users.len(), |ui, range| {
                                for i in range {
                                    let u = &tab.users[i];
                                    let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                                    let mut resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                    let mut delete = false;
                                    if resp.hovered() {
                                        ui.painter().rect_filled(row.shrink2(vec2(8.0, 1.0)), 4.0, crate::style::rgba(151, 151, 159, 20));
                                        if manage {
                                            let x = pos2(row.right() - 26.0, row.center().y);
                                            delete = ui.rect_contains_pointer(Rect::from_center_size(x, vec2(32.0, 32.0)));
                                            ui.painter().text(x, Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), if delete { t.danger } else { t.interactive_normal });
                                            if delete {
                                                resp = resp.on_hover_text(tr("Remove Reaction"));
                                            }
                                        }
                                    }
                                    if i > 0 {
                                        ui.painter().hline(row.left() + 16.0..=row.right() - 16.0, row.top(), Stroke::new(1.0_f32, t.border_subtle));
                                    }
                                    let av = Rect::from_center_size(pos2(row.left() + 28.0, row.center().y), vec2(24.0, 24.0));
                                    super::paint_avatar(ui, av, Some(u.avatar_or_default(64)), u.display_name());
                                    let shown = self.store.name_in(guild, Some(channel), u);
                                    let p = ui.painter_at(row.with_max_x(row.right() - if manage { 44.0 } else { 12.0 }));
                                    let name = super::paint_text_emoji(ui, &p, pos2(av.right() + 8.0, row.center().y), &shown, crate::style::medium(16.0), t.header_primary);
                                    p.text(pos2(name.right() + 6.0, row.center().y + 1.0), Align2::LEFT_CENTER, &u.username, FontId::proportional(14.0), t.text_muted);
                                    if resp.clicked() {
                                        if delete {
                                            remove = Some(u.id);
                                        } else {
                                            open_profile = Some((u.clone(), pos2(row.right() + 8.0, row.top())));
                                        }
                                    }
                                }
                            });
                        scroll_more = list.state.offset.y > 0.0 && list.state.offset.y + list.inner_rect.height() >= list.content_size.y - 88.0;
                    });
                });
            });
        });
        if let Some((user, pos)) = open_profile {
            self.open_profile(user, guild, pos);
            return;
        }
        if close {
            return;
        }
        if let Some(emoji) = clear {
            self.message_confirm = Some((channel, msg, MessageConfirm::Clear(Some(emoji))));
            return;
        }
        dialog.selected = selected;
        let tab = &mut dialog.tabs[selected];
        if let (Some(user), Target::Reaction { emoji, burst }) = (remove, &tab.target) {
            let path = remove_path(channel, msg, emoji, user, *burst);
            self.remove_reactions(channel, path);
        } else if !lurking && !tab.done && tab.error.is_none() && tab.pending.is_none()
            && (tab.after.is_none() || scroll_more) && tab.users.len() < tab.target.count(m) as usize
        {
            let tag = format!("reaction-list:{msg}:{}:{selected}:{}", dialog.opened, ctx.cumulative_pass_nr());
            self.api(&tag, Method::GET, tab.target.path(channel, msg, tab.after), None);
            tab.pending = Some(tag);
        }
        self.reactions_dialog = Some(dialog);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn poll_pages_use_the_vote_type_and_the_last_user() {
        let mut tab = Tab::new(Target::Votes(4));
        assert_eq!(tab.target.path(Id(7), Id(8), None), "/channels/7/polls/8/answers/4?limit=100&type=2");
        let users: Vec<_> = (1..=PAGE).map(|n| json!({"id":n.to_string(), "username":"voter"})).collect();
        tab.append(json!({"users":users})).unwrap();
        assert!(!tab.done);
        assert_eq!(tab.target.path(Id(7), Id(8), tab.after), "/channels/7/polls/8/answers/4?limit=100&after=100&type=2");
        tab.append(json!({"users":[]})).unwrap();
        assert!(tab.done);
        assert_eq!(tab.users.len(), PAGE);
    }

    #[test]
    fn removing_a_reaction_keeps_its_type_and_emoji() {
        let emoji = ReactionEmoji { name: Some("wave".into()), id: Some(Id(43)), animated: false };
        assert_eq!(remove_path(Id(1), Id(2), &emoji, Id(3), true), "/channels/1/messages/2/reactions/wave:43/1/3?location=Message&burst=true");
        assert_eq!(remove_path(Id(1), Id(2), &ReactionEmoji::unicode("🦀"), Id(3), false), "/channels/1/messages/2/reactions/%F0%9F%A6%80/0/3?location=Message&burst=false");
    }
}
