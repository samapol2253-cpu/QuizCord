//! Browse uses the full permission-filtered channel list. Sidebar folds,
//! hidden muted channels, pins and opt-ins must not remove entries here.

use super::*;
use crate::store::DM_PINNED;
use crate::ui::{channel_icon, paint_topic};
use discord::model::{permissions, Channel};
use std::hash::{DefaultHasher, Hash, Hasher};

const COMPLETED_ONBOARDING: u64 = 2;

fn picked(store: &Store, id: Id) -> bool {
    store.channel_flags.get(&id).is_some_and(|f| f & GuildNotify::CHANNEL_OPT_IN != 0)
}

/// An existing member who has never picked channels starts with all of them.
pub(super) fn first_use(store: &Store, gid: Id) -> bool {
    !opt_in(store, gid) && !store.my_member.get(&gid).is_some_and(|m| m.flags & COMPLETED_ONBOARDING != 0)
        && store.guilds.get(&gid).is_some_and(|g| !g.channels.iter().any(|&id| picked(store, id)))
}

fn listed(c: &Channel) -> bool {
    c.kind != channel_kind::GUILD_CATEGORY && channel_kind::is_listed(c.kind) && c.flags & Channel::FLAG_OBFUSCATED == 0
}

fn flags(old: u64, add: bool) -> u64 {
    if add { old | GuildNotify::CHANNEL_OPT_IN } else { old & !(GuildNotify::CHANNEL_OPT_IN | DM_PINNED) }
}

#[derive(Default)]
pub(super) struct Browser {
    query: String,
    stamp: Option<u64>,
    rows: Vec<Id>,
}

impl Browser {
    pub(super) fn new(store: &Store, gid: Id) -> Self {
        let mut browser = Self::default();
        browser.refresh(store, gid);
        browser
    }

    /// Check the live channel records without allocating. Only sort and
    /// lowercase names again when the list, visibility or search changed.
    fn refresh(&mut self, store: &Store, gid: Id) {
        let Some(gs) = store.guilds.get(&gid) else {
            self.rows.clear();
            self.stamp = None;
            return;
        };
        let base = store.base_perms(gid);
        let visible = |c: &Channel| c.guild_id == Some(gid) && listed(c)
            && base.and_then(|p| store.channel_perms_from(c, p)).map_or_else(|| !store.is_private(c), |p| p & permissions::VIEW_CHANNEL != 0);
        let mut hash = DefaultHasher::new();
        self.query.hash(&mut hash);
        gid.hash(&mut hash);
        for c in gs.channels.iter().filter_map(|id| store.channels.get(id)) {
            (c.id, c.kind, c.position, c.parent_id, &c.name, visible(c)).hash(&mut hash);
        }
        let stamp = hash.finish();
        if self.stamp == Some(stamp) {
            return;
        }
        self.stamp = Some(stamp);
        let query = self.query.trim().to_lowercase();
        let matches = |c: &Channel| query.is_empty() || c.name.as_ref().is_some_and(|s| s.to_lowercase().contains(&query));
        let mut channels = Vec::new();
        for c in gs.channels.iter().filter_map(|id| store.channels.get(id)).filter(|c| visible(c)) {
            let parent = c.parent_id.and_then(|id| store.channels.get(&id))
                .filter(|p| p.kind == channel_kind::GUILD_CATEGORY && p.guild_id == Some(gid) && p.flags & Channel::FLAG_OBFUSCATED == 0);
            if matches(c) || parent.is_some_and(matches) {
                channels.push((parent.map(|p| (p.position, p.id)), channel_kind::is_voice(c.kind), c.position, c.id));
            }
        }
        channels.sort_unstable();
        self.rows.clear();
        let mut last = None;
        for (category, _, _, id) in channels {
            if category != last {
                if let Some((_, cat)) = category {
                    self.rows.push(cat);
                }
                last = category;
            }
            self.rows.push(id);
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, t: &Theme, store: &Store, gid: Id, pending: Option<&Edits>) -> Option<Action> {
        let search = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(tr("Search Channels")).desired_width(340.0));
        if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.query.clear();
        }
        self.refresh(store, gid);
        ui.add_space(10.0);
        if self.rows.is_empty() {
            ui.label(tr("No Results Found"));
            return None;
        }
        let initial = first_use(store, gid);
        let selected = |id| pending.and_then(|edits| edits.changes.get(&id).copied()).unwrap_or_else(|| picked(store, id));
        let mut action = None;
        ScrollArea::vertical().id_salt(("browse", gid)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for &id in &self.rows {
                let c = &store.channels[&id];
                let category = c.kind == channel_kind::GUILD_CATEGORY;
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if category { 48.0 } else { 64.0 }), Sense::hover());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let inherited = !category && c.parent_id.is_some_and(selected);
                let on = selected(id) || !category && (initial || inherited);
                let name = c.name.as_deref().unwrap_or_default();
                let y = r.center().y;
                if category {
                    let label = tr("Follow Category");
                    let w = ui.painter().layout_no_wrap(label.into(), medium(14.0), t.text_normal).size().x;
                    let hit = Rect::from_min_max(pos2(r.right() - w - 54.0, r.top()), r.right_bottom());
                    let resp = ui.interact(hit, ui.id().with(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    paint_topic(ui, ui.painter(), pos2(r.left(), y - 10.0), name, medium(18.0), t.header_primary, (hit.left() - r.left() - 8.0).max(0.0));
                    ui.painter().text(pos2(r.right() - 42.0, y), Align2::RIGHT_CENTER, label, medium(14.0), t.text_normal);
                    check(ui, t, pos2(r.right() - 22.0, y), on, false);
                    if resp.clicked() {
                        action = Some(Action::Follow(id, !on));
                    }
                    continue;
                }
                let button = Rect::from_center_size(pos2(r.right() - 84.0, y), vec2(68.0, 32.0));
                let resp = ui.interact(r, ui.id().with(id), if inherited { Sense::hover() } else { Sense::click() });
                let fg = if inherited { t.text_muted } else { t.header_primary };
                ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.0)), 8.0, if resp.hovered() && !inherited { t.bg_hover } else { t.bg_secondary });
                ui.painter().text(pos2(r.left() + 24.0, y), Align2::CENTER_CENTER, channel_icon(c.kind), icon_font(20.0), t.text_muted);
                let x = r.left() + 46.0;
                let w = (button.left() - x - 10.0).max(0.0);
                let topic = c.topic.as_deref().filter(|s| !s.is_empty());
                paint_topic(ui, ui.painter(), pos2(x, y - if topic.is_some() { 20.0 } else { 10.0 }), name, medium(16.0), fg, w);
                if let Some(s) = topic {
                    paint_topic(ui, ui.painter(), pos2(x, y + 3.0), s, medium(13.0), t.text_muted, w);
                }
                check(ui, t, pos2(r.right() - 22.0, y), on, inherited);
                let label = if channel_kind::is_voice(c.kind) { "Join" } else if channel_kind::is_forum(c.kind) { "Open" } else { "View" };
                if Button::secondary(label).size(Size::Sm).show_at(ui, t, button, ui.id().with(("view", id))).clicked() {
                    action = Some(Action::Open(id));
                } else if inherited {
                    resp.on_hover_text(tr("You must unfollow this category to add or remove specific channels."));
                } else if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    action = Some(Action::Follow(id, !on));
                }
            }
        });
        action
    }
}

/// Hold only the intended edits until the debounce expires. The current
/// notification flags are read at send time so unrelated changes survive.
pub(super) struct Edits {
    pub(super) due: Instant,
    changes: HashMap<Id, bool>,
}

impl RustCord {
    pub(super) fn follow_channel(&mut self, gid: Id, id: Id, add: bool) {
        let Some(channel) = self.store.channels.get(&id).filter(|c| c.guild_id == Some(gid)) else { return };
        let category = channel.kind == channel_kind::GUILD_CATEGORY;
        let mut changes = HashMap::new();
        if first_use(&self.store, gid) {
            for c in self.store.guilds[&gid].channels.iter().filter_map(|id| self.store.channels.get(id)) {
                if listed(c) && self.store.can_open_unasked(c.id) && c.id != id {
                    changes.insert(c.id, true);
                }
            }
            if category {
                changes.insert(id, true);
            }
            if let Some(q) = self.guild_pages.onboarding.questions.get(&gid).and_then(|q| q.as_ref().ok()).filter(|q| q.enabled) {
                for &id in &q.default_channel_ids {
                    if self.store.channels.get(&id).is_some_and(|c| c.guild_id == Some(gid) && !self.store.is_hidden(c)) {
                        changes.insert(id, true);
                    }
                }
            }
        } else {
            changes.insert(id, add);
        }
        if !opt_in(&self.store, gid) {
            if !changes.is_empty() {
                self.save_follows(gid, changes, true);
            }
        } else {
            let due = Instant::now() + SAVE_DELAY;
            let edits = self.guild_pages.onboarding.follows.entry(gid).or_insert_with(|| Edits { due, changes: HashMap::new() });
            edits.changes.extend(changes);
            edits.due = due;
            self.ctx.request_repaint_after(SAVE_DELAY);
        }
    }

    pub(super) fn flush_follows(&mut self, ctx: &egui::Context) {
        let pending = &mut self.guild_pages.onboarding.follows;
        let now = Instant::now();
        let mut ready = Vec::new();
        pending.retain(|gid, edits| {
            if edits.due > now {
                ctx.request_repaint_after(edits.due - now);
                return true;
            }
            ready.push((*gid, std::mem::take(&mut edits.changes)));
            false
        });
        for (gid, changes) in ready {
            self.save_follows(gid, changes, false);
        }
    }

    fn save_follows(&mut self, gid: Id, changes: HashMap<Id, bool>, enable: bool) {
        self.before_notify_change(gid);
        let mut overrides = serde_json::Map::new();
        for (id, add) in changes {
            let f = self.store.channel_flags.entry(id).or_default();
            *f = flags(*f, add);
            overrides.insert(id.to_string(), json!({"flags": *f}));
        }
        let mut patch = json!({"channel_overrides": overrides});
        if enable {
            let n = self.store.guild_notify.entry(gid).or_default();
            n.flags |= GuildNotify::OPT_IN_CHANNELS_ON;
            patch["flags"] = n.flags.into();
        }
        self.save_guild_settings(gid, patch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_filters_hidden_channels_and_groups_by_category() {
        let mut store = Store::default();
        store.me = Some(discord::model::User { id: Id(1), ..Default::default() });
        let view = permissions::VIEW_CHANNEL.to_string();
        let gid = store.upsert_guild(&json!({
            "id":"500","name":"Community","roles":[{"id":"500","name":"@everyone","permissions":view}],
            "channels":[
                {"id":"11","type":4,"name":"Games","position":2},
                {"id":"12","type":0,"name":"general","position":5},
                {"id":"13","type":2,"name":"voice","parent_id":"11","position":1},
                {"id":"14","type":0,"name":"games-chat","parent_id":"11","position":2},
                {"id":"15","type":0,"name":"locked","permission_overwrites":[{"id":"500","type":0,"allow":"0","deny":view}]},
                {"id":"16","type":0,"name":"","flags":131072},
                {"id":"17","type":20,"name":"hub"}
            ]
        })).unwrap();
        store.my_roles.insert(gid, vec![]);
        store.show_hidden = true;
        assert!(first_use(&store, gid));
        store.channel_flags.insert(Id(12), GuildNotify::CHANNEL_OPT_IN);
        assert!(!first_use(&store, gid));
        store.guild_notify.entry(gid).or_default().flags = GuildNotify::OPT_IN_CHANNELS_ON;
        let mut b = Browser::new(&store, gid);
        assert_eq!(b.rows, [Id(12), Id(11), Id(14), Id(13)]);
        b.query = "VOICE".into();
        b.refresh(&store, gid);
        assert_eq!(b.rows, [Id(11), Id(13)]);
        store.channels.get_mut(&Id(13)).unwrap().flags |= Channel::FLAG_OBFUSCATED;
        b.refresh(&store, gid);
        assert!(b.rows.is_empty());
    }

    #[test]
    fn unfollow_clears_favorite_and_preserves_other_flags() {
        assert_eq!(flags(512, true), 512 | 4096);
        assert_eq!(flags(512 | 2048 | 4096, false), 512);
    }
}
