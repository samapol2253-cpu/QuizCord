//! Member-side onboarding. The channel browser shares a sidebar row with
//! Customize, while Server Guide is only available to new members or for resources.

mod browse;

use super::button::{Button, Size};
use super::guild_pages::{page_header, GuildPage};
use crate::app::RustCord;
use crate::i18n::tr;
use crate::store::{GuildNotify, Store};
use crate::style::{bold_font, icon_font, medium, Theme};
use discord::model::{channel_kind, Id};
use eframe::egui::{self, pos2, vec2, Align2, CentralPanel, Color32, Frame, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const STARTED_HOME_ACTIONS: u64 = 32;
const COMPLETED_HOME_ACTIONS: u64 = 64;
const RESOURCE_CHANNEL: u32 = 128;
const SAVE_DELAY: Duration = Duration::from_secs(1);

fn new_member(store: &Store, gid: Id) -> bool {
    store.my_member.get(&gid).is_some_and(|m| {
        m.joined_ms > 0 && m.flags & COMPLETED_HOME_ACTIONS == 0 && chrono::Utc::now().timestamp_millis() - m.joined_ms < 7 * 86_400_000
    })
}

fn opt_in(store: &Store, gid: Id) -> bool {
    store.guild_notify.get(&gid).is_some_and(|n| n.flags & GuildNotify::OPT_IN_CHANNELS_ON != 0)
}

/// Discord's useGuildActionRows, excluding full server previews.
pub(super) fn sidebar(store: &Store, gid: Id) -> (bool, Option<GuildPage>) {
    let Some(gs) = store.guilds.get(&gid) else { return (false, None) };
    let g = &gs.guild;
    if !g.has_feature("COMMUNITY") || g.has_feature("HUB") {
        return (false, None);
    }
    let guide = g.has_feature("GUILD_ONBOARDING") && g.has_feature("GUILD_SERVER_GUIDE")
        && (new_member(store, gid) || gs.channels.iter().any(|id| store.channels.get(id).is_some_and(|c| c.flags & RESOURCE_CHANNEL != 0)));
    let channels = if g.has_feature("GUILD_ONBOARDING_HAS_PROMPTS") { Some(GuildPage::Customize) } else { opt_in(store, gid).then_some(GuildPage::Browse) };
    (guide, channels)
}

/// Browse mentions are valid in any Community, even with Show All Channels on.
pub(super) fn mention(store: &Store, gid: Id, label: &str) -> Option<GuildPage> {
    let g = &store.guilds.get(&gid)?.guild;
    match label {
        "Channels & Roles" if g.has_feature("COMMUNITY") && g.has_feature("GUILD_ONBOARDING_HAS_PROMPTS") => Some(GuildPage::Customize),
        "Browse Channels" if g.has_feature("COMMUNITY") => Some(GuildPage::Browse),
        "Server Guide" if sidebar(store, gid).0 => Some(GuildPage::Guide),
        _ => None,
    }
}

/// SignPostIcon and ChannelListMagnifyingGlassIcon, 24 px view boxes.
pub(super) fn paint_icon(ui: &Ui, title: &str, center: Pos2, color: Color32) {
    let (key, paths): (_, &[(bool, &str)]) = match title {
        "Server Guide" => ("guide-sign", &[(false, "M11 3a1 1 0 1 1 2 0v2h5.75c.16 0 .3.07.4.2l2.63 3.5a.5.5 0 0 1 0 .6l-2.63 3.5a.5.5 0 0 1-.4.2H13v5h2a2 2 0 0 1 2 2v1a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1v-1c0-1.1.9-2 2-2h2v-5H2.8a.5.5 0 0 1-.44-.72L3.9 9.22a.5.5 0 0 0 0-.44L2.36 5.72A.5.5 0 0 1 2.81 5H11V3Z")]),
        "Channels & Roles" | "Browse Channels" => ("channel-browser", &[
            (true, "M18.5 23c.88 0 1.7-.25 2.4-.69l1.4 1.4a1 1 0 0 0 1.4-1.42l-1.39-1.4A4.5 4.5 0 1 0 18.5 23Zm0-2a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5Z"),
            (false, "M3 3a1 1 0 0 0 0 2h18a1 1 0 1 0 0-2H3ZM2 8a1 1 0 0 1 1-1h18a1 1 0 1 1 0 2H3a1 1 0 0 1-1-1ZM3 11a1 1 0 1 0 0 2h11a1 1 0 1 0 0-2H3ZM2 16a1 1 0 0 1 1-1h8a1 1 0 1 1 0 2H3a1 1 0 0 1-1-1ZM3 19a1 1 0 1 0 0 2h8a1 1 0 1 0 0-2H3Z"),
        ]),
        _ => return super::guild_pages::paint_boost_gem(ui.painter(), center, 20.0, color),
    };
    let src = super::settings_icons::shape(key, "0 0 24 24", paths, color);
    egui::Image::new(src).show_loading_spinner(false).paint_at(ui, Rect::from_center_size(center, vec2(20.0, 20.0)));
}

#[derive(Default)]
pub(super) struct State {
    questions: HashMap<Id, Result<Questions, String>>,
    guides: HashMap<Id, Result<Guide, String>>,
    progress: HashMap<Id, Result<HashSet<Id>, String>>,
    saves: HashMap<Id, Instant>,
    customizing: Option<Id>,
    browser: browse::Browser,
    follows: HashMap<Id, browse::Edits>,
}

#[derive(Deserialize)]
struct Emoji {
    id: Option<Id>,
    name: Option<String>,
    animated: Option<bool>,
}

impl Emoji {
    fn url(&self) -> Option<String> {
        super::emoji_image(self.id, self.name.as_deref(), self.animated.unwrap_or(false))
    }
}

#[derive(Deserialize)]
struct Choice {
    id: Id,
    title: String,
    description: Option<String>,
    emoji: Option<Emoji>,
    #[serde(default, deserialize_with = "null_default")]
    role_ids: Vec<Id>,
    #[serde(default, deserialize_with = "null_default")]
    channel_ids: Vec<Id>,
    #[serde(skip)]
    image: Option<String>,
}

#[derive(Deserialize)]
struct Prompt {
    id: Id,
    title: String,
    options: Vec<Choice>,
    #[serde(default, rename = "type")]
    kind: u8,
    #[serde(default)]
    single_select: bool,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    in_onboarding: bool,
}

fn null_default<'de, T: Deserialize<'de> + Default, D: serde::Deserializer<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize)]
struct Questions {
    enabled: bool,
    prompts: Vec<Prompt>,
    #[serde(default, deserialize_with = "null_default")]
    default_channel_ids: Vec<Id>,
    #[serde(default, alias = "onboarding_responses", deserialize_with = "null_default")]
    responses: HashSet<Id>,
    #[serde(default, deserialize_with = "null_default")]
    onboarding_prompts_seen: HashMap<Id, i64>,
    #[serde(default, deserialize_with = "null_default")]
    onboarding_responses_seen: HashMap<Id, i64>,
    #[serde(skip)]
    order: Vec<(usize, bool)>,
    #[serde(skip)]
    saved: HashSet<Id>,
    #[serde(skip)]
    sending: Option<HashSet<Id>>,
}

impl Questions {
    /// Keep the original wire order for PUT. New questions and new answers
    /// come first on screen, then optional prompts before the join prompts.
    fn prepare(&mut self) {
        self.saved = self.responses.clone();
        for p in &mut self.prompts {
            for o in &mut p.options {
                o.image = o.emoji.as_ref().and_then(Emoji::url);
            }
        }
        self.sort_questions();
    }

    fn sort_questions(&mut self) {
        self.order.clear();
        if !self.enabled {
            return;
        }
        for group in 0..4 {
            for (index, p) in self.prompts.iter().enumerate() {
                let rank = if !self.onboarding_prompts_seen.contains_key(&p.id) { 0 }
                    else if p.options.iter().any(|o| !self.onboarding_responses_seen.contains_key(&o.id)) { 1 }
                    else if p.in_onboarding { 3 } else { 2 };
                if rank == group && p.kind <= 1 {
                    self.order.push((index, rank < 2));
                }
            }
        }
    }

    fn toggle(&mut self, index: usize, id: Id) -> bool {
        let p = &self.prompts[index];
        if !self.enabled || !p.options.iter().any(|o| o.id == id) {
            return false;
        }
        if self.responses.contains(&id) {
            if p.required && !p.options.iter().any(|o| o.id != id && self.responses.contains(&o.id)) {
                return false;
            }
            self.responses.remove(&id);
        } else {
            if p.single_select {
                for o in &p.options {
                    self.responses.remove(&o.id);
                }
            }
            self.responses.insert(id);
        }
        true
    }

    fn body(&self, now: i64) -> Value {
        let mut answers = Vec::new();
        let mut prompts = serde_json::Map::new();
        let mut options = serde_json::Map::new();
        for p in &self.prompts {
            prompts.insert(p.id.to_string(), now.into());
            for o in &p.options {
                options.insert(o.id.to_string(), now.into());
                if self.responses.contains(&o.id) {
                    answers.push(o.id);
                }
            }
        }
        json!({"onboarding_responses": answers, "onboarding_prompts_seen": prompts, "onboarding_responses_seen": options})
    }

    /// Discord grants the roles and channels in the same PUT. Apply just
    /// the changed grants locally, preserving overlapping answers and pins.
    fn accept(&mut self, store: &mut Store, gid: Id, answers: HashSet<Id>) {
        let grants = |ids: &HashSet<Id>| {
            let mut roles = HashSet::new();
            let mut channels = HashSet::new();
            for o in self.prompts.iter().flat_map(|p| &p.options).filter(|o| ids.contains(&o.id)) {
                roles.extend(o.role_ids.iter().copied());
                channels.extend(o.channel_ids.iter().copied());
            }
            (roles, channels)
        };
        let (old_roles, old_channels) = grants(&self.saved);
        let (roles, mut channels) = grants(&answers);
        if browse::first_use(store, gid) && answers != self.saved {
            channels.extend(self.default_channel_ids.iter().copied());
        }
        if let Some(mine) = store.my_roles.get_mut(&gid) {
            mine.retain(|r| !old_roles.contains(r) || roles.contains(r));
            for &r in roles.difference(&old_roles) {
                if !mine.contains(&r) {
                    mine.push(r);
                }
            }
        }
        for &id in channels.symmetric_difference(&old_channels) {
            let flags = store.channel_flags.entry(id).or_default();
            if channels.contains(&id) {
                *flags |= GuildNotify::CHANNEL_OPT_IN;
            } else {
                *flags &= !GuildNotify::CHANNEL_OPT_IN;
            }
        }
        self.saved = answers;
    }
}

#[derive(Deserialize)]
struct Welcome {
    author_ids: Vec<Id>,
    message: String,
}

#[derive(Deserialize)]
struct Guide {
    welcome_message: Option<Welcome>,
    #[serde(default, deserialize_with = "null_default")]
    new_member_actions: Vec<GuideItem>,
    #[serde(default, deserialize_with = "null_default")]
    resource_channels: Vec<GuideItem>,
}

#[derive(Deserialize)]
struct GuideItem {
    channel_id: Id,
    action_type: Option<u8>,
    title: String,
    description: Option<String>,
    emoji: Option<Emoji>,
    icon: Option<String>,
    #[serde(skip)]
    image: Option<String>,
}

impl Guide {
    fn mark_action(&self, target: Id, chat: bool, done: &mut HashSet<Id>) -> bool {
        self.new_member_actions.iter().any(|a| a.channel_id == target && a.action_type == Some(u8::from(chat))) && done.insert(target)
    }
}

fn completed(v: &Value) -> HashSet<Id> {
    v["channel_actions"].as_object().into_iter().flatten().filter_map(|(k, a)| {
        (a["completed"] == true).then(|| k.parse().ok().map(Id)).flatten()
    }).collect()
}

impl RustCord {
    pub(crate) fn clear_onboarding(&mut self) {
        self.guild_pages.onboarding = State::default();
        if matches!(self.guild_pages.open, Some((_, GuildPage::Guide | GuildPage::Customize | GuildPage::Browse, _))) {
            self.guild_pages.open = None;
        }
    }

    pub(crate) fn forget_onboarding_guild(&mut self, gid: Id) {
        let state = &mut self.guild_pages.onboarding;
        state.questions.remove(&gid);
        state.progress.remove(&gid);
        state.guides.remove(&gid);
        state.saves.remove(&gid);
        state.follows.remove(&gid);
    }

    pub(super) fn onboarding_open(&mut self, gid: Id, page: GuildPage) {
        let state = &self.guild_pages.onboarding;
        match page {
            GuildPage::Browse => self.guild_pages.onboarding.browser = browse::Browser::new(&self.store, gid),
            GuildPage::Customize if !state.questions.contains_key(&gid) => {
                self.api_get_once(&format!("onboard:{gid}:prompts"), format!("/guilds/{gid}/onboarding"));
            }
            GuildPage::Guide => {
                let settings = !state.guides.contains_key(&gid);
                let progress = !state.progress.contains_key(&gid) && new_member(&self.store, gid);
                if settings {
                    self.api_get_once(&format!("onboard:{gid}:guide"), format!("/guilds/{gid}/new-member-welcome"));
                }
                if progress {
                    if self.store.my_member[&gid].flags & STARTED_HOME_ACTIONS != 0 {
                        self.api_get_once(&format!("onboard:{gid}:actions"), format!("/guilds/{gid}/new-member-actions"));
                    } else {
                        self.guild_pages.onboarding.progress.insert(gid, Ok(HashSet::new()));
                    }
                }
            }
            _ => {}
        }
    }

    /// Handle writes even after a navigation. A newer edit made during a
    /// PUT stays selected and goes out after its predecessor finishes.
    pub(crate) fn onboarding_result(&mut self, tag: &str, result: Result<Value, String>) {
        let Some((gid, op)) = tag.strip_prefix("onboard:").and_then(|s| s.split_once(':')) else { return };
        let Ok(gid) = gid.parse().map(Id) else { return };
        if !self.store.guilds.contains_key(&gid) { return }
        let state = &mut self.guild_pages.onboarding;
        match op {
            "prompts" => {
                let q = result.and_then(|v| serde_json::from_value::<Questions>(v).map_err(|e| e.to_string())).map(|mut q| {
                    q.prepare();
                    q
                });
                state.questions.insert(gid, q);
            }
            "guide" => {
                let guide = result.and_then(|v| serde_json::from_value::<Guide>(v).map_err(|e| e.to_string())).map(|mut g| {
                    if let Some(welcome) = &mut g.welcome_message {
                        if let Some(me) = &self.store.me {
                            welcome.message = welcome.message.replace("[@username]", &format!("@{}", me.display_name()));
                        }
                        if let Some(&id) = welcome.author_ids.first() {
                            if !self.store.users.contains_key(&id) && self.store.members_requested.insert((gid, id)) {
                                self.backend.send(crate::backend::Command::RequestMembers { guild: gid, users: vec![id] });
                            }
                        }
                    }
                    for (items, path) in [(&mut g.new_member_actions, "new-member-actions"), (&mut g.resource_channels, "resource-channels")] {
                        for item in items {
                            item.image = item.icon.as_ref().map(|hash| {
                                let ext = if hash.starts_with("a_") { "gif" } else { "png" };
                                format!("https://cdn.discordapp.com/{path}/{}/{hash}.{ext}?size=128", item.channel_id)
                            }).or_else(|| item.emoji.as_ref().and_then(Emoji::url));
                        }
                    }
                    g
                });
                state.guides.insert(gid, guide);
            }
            "actions" => {
                state.progress.insert(gid, result.map(|v| completed(&v)));
            }
            "save" => {
                let Some(Ok(q)) = state.questions.get_mut(&gid) else { return };
                let Some(sent) = q.sending.take() else { return };
                let pending = state.saves.contains_key(&gid);
                let save = result.and_then(|mut v| {
                    let answers = match v.get_mut("onboarding_responses") {
                        Some(ids) => serde_json::from_value(ids.take()).map_err(|e| e.to_string())?,
                        None => sent,
                    };
                    if let Some(seen) = v.get_mut("onboarding_prompts_seen") {
                        if let Ok(map) = serde_json::from_value(seen.take()) {
                            q.onboarding_prompts_seen = map;
                        }
                    }
                    if let Some(seen) = v.get_mut("onboarding_responses_seen") {
                        if let Ok(map) = serde_json::from_value(seen.take()) {
                            q.onboarding_responses_seen = map;
                        }
                    }
                    Ok(answers)
                });
                let error = match save {
                    Ok(ids) => {
                        q.accept(&mut self.store, gid, ids);
                        if state.customizing != Some(gid) {
                            q.sort_questions();
                        }
                        None
                    }
                    Err(e) => Some(e),
                };
                if !pending {
                    q.responses.clone_from(&q.saved);
                }
                if let Some(e) = error {
                    self.toast(e, true);
                }
            }
            _ => {
                if let (Ok(id), Err(e)) = (op.parse().map(Id), result) {
                    if let Some(Ok(done)) = state.progress.get_mut(&gid) {
                        done.remove(&id);
                    }
                    self.toast(e, true);
                }
            }
        }
    }

    pub(crate) fn save_onboarding_when_due(&mut self, ctx: &egui::Context) {
        let state = &mut self.guild_pages.onboarding;
        // Discord marks previously unseen prompts and options on leaving
        // Customize, even if the member did not change a selection.
        if let Some(gid) = state.customizing {
            if !matches!(self.guild_pages.open, Some((g, GuildPage::Customize, _)) if g == gid) {
                state.customizing = None;
                if let Some(Ok(q)) = state.questions.get_mut(&gid) {
                    if q.sending.is_none() && q.order.iter().any(|&(_, new)| new) && !self.store.lurking.contains(&gid) {
                        state.saves.entry(gid).or_insert_with(|| Instant::now() + SAVE_DELAY);
                    }
                    q.sort_questions();
                }
            }
        }
        if !state.follows.is_empty() {
            self.flush_follows(ctx);
        }
        let state = &mut self.guild_pages.onboarding;
        if state.saves.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut ready = Vec::new();
        state.saves.retain(|gid, due| {
            let Some(Ok(q)) = state.questions.get_mut(gid) else { return false };
            if q.sending.is_some() {
                return true;
            }
            if *due > now {
                ctx.request_repaint_after(*due - now);
                return true;
            }
            q.sending = Some(q.responses.clone());
            ready.push((*gid, q.body(chrono::Utc::now().timestamp_millis())));
            false
        });
        for (gid, body) in ready {
            self.api(&format!("onboard:{gid}:save"), Method::PUT, format!("/guilds/{gid}/onboarding-responses"), Some(body));
        }
    }

    /// A VIEW completes on selection. CHAT needs the account's own gateway
    /// echo, including a new post or a reply inside a forum or media channel.
    pub(crate) fn guide_activity(&mut self, channel: Id, chat: bool) {
        let state = &mut self.guild_pages.onboarding;
        if state.progress.is_empty() {
            return;
        }
        let Some(c) = self.store.channels.get(&channel) else { return };
        let Some(gid) = c.guild_id else { return };
        let (Some(Ok(guide)), Some(Ok(done))) = (state.guides.get(&gid), state.progress.get_mut(&gid)) else { return };
        if !new_member(&self.store, gid) || self.store.is_hidden(c) || !sidebar(&self.store, gid).0 {
            return;
        }
        let parent = c.parent_id.filter(|id| chat && channel_kind::is_thread(c.kind) && self.store.channels.get(id).is_some_and(|p| channel_kind::is_forum(p.kind)));
        let target = parent.unwrap_or(channel);
        if guide.mark_action(target, chat, done) {
            self.api(&format!("onboard:{gid}:{target}"), Method::POST, format!("/guilds/{gid}/new-member-action/{target}"), None);
        }
    }
}

enum Action {
    Page(GuildPage),
    Open(Id),
    Follow(Id, bool),
    Pick(usize, Id),
    Retry,
}

fn check(ui: &Ui, t: &Theme, center: Pos2, on: bool, disabled: bool) {
    let r = Rect::from_center_size(center, vec2(20.0, 20.0));
    if on {
        ui.painter().rect_filled(r, 5.0, if disabled { t.interactive_muted } else { t.accent });
        ui.painter().text(center, Align2::CENTER_CENTER, crate::style::icon::CHECK, icon_font(11.0), Color32::WHITE);
    } else {
        ui.painter().rect_stroke(r, 5.0, Stroke::new(1.5_f32, t.interactive_normal));
    }
}

fn failed(ui: &mut Ui, t: &Theme, error: &str) -> Option<Action> {
    ui.colored_label(t.danger, error);
    Button::secondary("Try Again").show(ui, t).clicked().then_some(Action::Retry)
}

/// A card's clickable area includes the description. Long text wraps to
/// fit the space left by its image and trailing control.
fn card(ui: &mut Ui, t: &Theme, title: &str, detail: Option<&str>, image: Option<&str>, selected: Option<bool>, guide: bool) -> egui::Response {
    let width = ui.available_width();
    let inset = if image.is_some() { 56.0 } else { 16.0 };
    let text_width = (width - inset - 52.0).max(24.0);
    let heading = ui.painter().layout(title.into(), medium(16.0), t.header_primary, text_width);
    let body = detail.filter(|s| !s.is_empty()).map(|s| ui.painter().layout(s.into(), medium(14.0), t.text_muted, text_width));
    let h = heading.size().y + body.as_ref().map_or(0.0, |g| g.size().y + 4.0);
    let (r, resp) = ui.allocate_exact_size(vec2(width, (h + 20.0).max(if guide { 64.0 } else { 48.0 })), Sense::click());
    if ui.is_rect_visible(r) {
        let p = ui.painter();
        let active = !guide && selected == Some(true);
        p.rect_filled(r, 8.0, if resp.hovered() { t.bg_hover } else if active { t.bg_selected } else { t.bg_secondary });
        p.rect_stroke(r, 8.0, Stroke::new(1.0_f32, if active { t.accent } else { t.border_subtle }));
        if let Some(src) = image {
            let size = if guide { 32.0 } else { 24.0 };
            egui::Image::new(src).show_loading_spinner(false).paint_at(ui, Rect::from_center_size(pos2(r.left() + 28.0, r.center().y), vec2(size, size)));
        }
        let at = pos2(r.left() + inset, r.center().y - h / 2.0);
        let dy = heading.size().y + 4.0;
        p.galley(at, heading, t.header_primary);
        if let Some(g) = body {
            p.galley(at + vec2(0.0, dy), g, t.text_muted);
        }
        let end = pos2(r.right() - 24.0, r.center().y);
        if let Some(on) = selected {
            check(ui, t, end, on, false);
        } else {
            p.text(end, Align2::CENTER_CENTER, crate::style::icon::CHEVRON_SMALL_RIGHT, icon_font(14.0), t.interactive_normal);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn choices(ui: &mut Ui, t: &Theme, q: &Questions, index: usize) -> Option<Action> {
    let p = &q.prompts[index];
    let mut action = None;
    let count = p.options.iter().filter(|o| q.responses.contains(&o.id)).count();
    for o in &p.options {
        let on = q.responses.contains(&o.id);
        let resp = card(ui, t, &o.title, o.description.as_deref(), o.image.as_deref(), Some(on), false);
        if on && p.required && count == 1 {
            resp.on_hover_text(tr("At least one answer is required"));
        } else if resp.clicked() {
            action = Some(Action::Pick(index, o.id));
        }
    }
    action
}

fn customize(ui: &mut Ui, t: &Theme, store: &Store, gid: Id, q: &Questions) -> Option<Action> {
    if q.order.is_empty() {
        ui.label(RichText::new(tr("There are no customization options yet.")).font(bold_font(16.0)));
        return Button::primary("Browse Channels").show(ui, t).clicked().then_some(Action::Page(GuildPage::Browse));
    }
    let mut action = None;
    let new_count = q.order.iter().take_while(|(_, new)| *new).map(|(i, _)| {
        let p = &q.prompts[*i];
        if q.onboarding_prompts_seen.contains_key(&p.id) {
            p.options.iter().filter(|o| !q.onboarding_responses_seen.contains_key(&o.id)).count()
        } else { 1 }
    }).sum::<usize>();
    let mut group = None;
    for &(index, new) in &q.order {
        if group != Some(new) {
            group = Some(new);
            if !new && new_count > 0 {
                ui.separator();
            }
            let text = if new {
                if new_count == 1 { "New Option" } else { "New Options" }
            } else if q.order.iter().filter(|(_, fresh)| !fresh).count() == 1 {
                "Customization Question"
            } else {
                "Customization Questions"
            };
            ui.label(RichText::new(tr(text)).font(bold_font(16.0)).color(t.header_primary));
            if !new {
                ui.label(RichText::new(tr("Answer questions to get access to more channels and roles.")).size(13.0).color(t.text_muted));
            }
        }
        let p = &q.prompts[index];
        ui.add_space(14.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&p.title).font(bold_font(16.0)).color(t.header_primary));
            if p.required {
                ui.colored_label(t.danger, "*").on_hover_text(tr("Required"));
            }
            if new {
                ui.colored_label(t.text_link, tr("NEW"));
            }
        });
        if p.kind == 1 {
            let hint = if p.single_select { "Select one answer" } else { "Select one or more answers" };
            let mut selected = p.options.iter().filter(|o| q.responses.contains(&o.id));
            let mut label = selected.next().map_or_else(|| tr(hint).to_owned(), |o| o.title.clone());
            for o in selected {
                label.push_str(", ");
                label.push_str(&o.title);
            }
            let width = ui.available_width();
            egui::ComboBox::from_id_salt(("answers", gid, p.id)).selected_text(label).width(width).show_ui(ui, |ui| {
                ui.set_width((width - 24.0).max(64.0));
                if let Some(a) = choices(ui, t, q, index) {
                    action = Some(a);
                    if p.single_select {
                        ui.close_menu();
                    }
                }
            });
        } else if let Some(a) = choices(ui, t, q, index) {
            action = Some(a);
        }
        if !p.single_select {
            ui.label(RichText::new(tr("Choose all that apply.")).size(13.0).color(t.text_muted));
        }
        ui.horizontal_wrapped(|ui| {
            for o in p.options.iter().filter(|o| q.responses.contains(&o.id)) {
                for &role in &o.role_ids {
                    if let Some(name) = store.role_name(Some(gid), role) {
                        ui.colored_label(t.text_link, format!("@{name}"));
                    }
                }
                for id in &o.channel_ids {
                    if let Some(c) = store.channels.get(id).filter(|c| c.guild_id == Some(gid) && !store.is_hidden(c)) {
                        ui.colored_label(t.text_link, format!("#{}", c.name.as_deref().unwrap_or_default()));
                    }
                }
            }
        });
    }
    action
}

fn guide_ui(ui: &mut Ui, t: &Theme, store: &Store, gid: Id, guide: &Guide, progress: Option<&Result<HashSet<Id>, String>>) -> Option<Action> {
    let mut action = None;
    let visible = |item: &GuideItem| store.channels.get(&item.channel_id).filter(|c| c.guild_id == Some(gid) && store.can_open_unasked(c.id));
    if let Some(gs) = store.guilds.get(&gid) {
        ui.label(RichText::new(&gs.guild.name).font(bold_font(24.0)).color(t.header_primary));
    }
    if new_member(store, gid) {
        if let Some(w) = guide.welcome_message.as_ref().filter(|w| !w.message.is_empty()) {
            Frame::none().fill(t.bg_secondary).rounding(12.0).inner_margin(Margin::same(16.0)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if let Some(author) = w.author_ids.first().and_then(|id| store.users.get(id)) {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                        super::paint_avatar(ui, r, Some(super::avatar_uri(author, 96, false)), author.display_name());
                        ui.label(RichText::new(store.name_in(Some(gid), None, author)).font(bold_font(15.0)).color(t.header_primary));
                    });
                }
                ui.label(RichText::new(&w.message).font(medium(16.0)).color(t.text_normal));
            });
        }
        match progress {
            Some(Ok(done)) => {
                let total = guide.new_member_actions.iter().filter(|a| visible(a).is_some()).count();
                if total > 0 {
                    let count = guide.new_member_actions.iter().filter(|a| done.contains(&a.channel_id) && visible(a).is_some()).count();
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(tr("Get Started")).font(bold_font(20.0)).color(t.header_primary));
                        ui.colored_label(t.text_muted, format!("{count}/{total}"));
                    });
                    ui.add(egui::ProgressBar::new(count as f32 / total as f32).fill(t.accent).desired_height(6.0));
                }
                for item in &guide.new_member_actions {
                    let Some(c) = visible(item) else { continue };
                    let name = c.name.as_deref().unwrap_or_default();
                    let detail = format!("#{name}");
                    let resp = card(ui, t, &item.title, Some(&detail), item.image.as_deref(), Some(done.contains(&c.id)), true);
                    if resp.clicked() {
                        action = Some(Action::Open(c.id));
                    }
                    if item.action_type == Some(1) {
                        resp.on_hover_text(tr("Send a message"));
                    }
                }
                if total > 0 {
                    if let Some(id) = store.guilds.get(&gid).and_then(|gs| gs.guild.rules_channel_id).filter(|&id| store.can_open_unasked(id)) {
                        if card(ui, t, tr("Read the rules"), None, None, None, true).clicked() {
                            action = Some(Action::Open(id));
                        }
                    }
                }
            }
            Some(Err(e)) => action = failed(ui, t, e),
            None => { ui.spinner(); }
        }
    }
    let mut resources = false;
    for item in &guide.resource_channels {
        let Some(c) = visible(item) else { continue };
        if !resources {
            ui.add_space(16.0);
            ui.label(RichText::new(tr("Resources")).font(bold_font(20.0)).color(t.header_primary));
            resources = true;
        }
        if card(ui, t, &item.title, item.description.as_deref(), item.image.as_deref(), None, true).clicked() {
            action = Some(Action::Open(c.id));
        }
    }
    if !resources && !new_member(store, gid) {
        ui.label(tr("You're all set!"));
        if Button::primary("Explore the Server").show(ui, t).clicked() {
            action = Some(Action::Page(GuildPage::Browse));
        }
    }
    action
}

impl RustCord {
    pub(super) fn onboarding_ui(&mut self, ui: &mut Ui, gid: Id, page: GuildPage) {
        let Some(gs) = self.store.guilds.get(&gid) else { return };
        let tabs = page != GuildPage::Guide && gs.guild.has_feature("GUILD_ONBOARDING_HAS_PROMPTS");
        let title = if page == GuildPage::Guide { "Server Guide" } else if tabs { "Channels & Roles" } else { "Browse Channels" };
        let t = &self.theme;
        page_header(ui, t, "onboarding-header", title, None, |_| {});
        let state = &mut self.guild_pages.onboarding;
        let mut action = None;
        let margin = ((ui.available_width() - 880.0) / 2.0).max(16.0);
        if page == GuildPage::Customize {
            state.customizing = Some(gid);
        }
        CentralPanel::default().frame(Frame::none().fill(t.page(t.bg_primary)).inner_margin(Margin::symmetric(margin, 16.0))).show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if tabs {
                ui.horizontal(|ui| {
                    for (p, text) in [(GuildPage::Customize, "Customize"), (GuildPage::Browse, "Browse Channels")] {
                        let selected = page == p;
                        let fg = if selected { t.header_primary } else { t.interactive_normal };
                        let resp = ui.add(egui::Label::new(RichText::new(tr(text)).font(bold_font(16.0)).color(fg)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if selected {
                            ui.painter().hline(resp.rect.x_range(), resp.rect.bottom() + 5.0, Stroke::new(2.0_f32, t.accent));
                        } else if resp.clicked() {
                            action = Some(Action::Page(p));
                        }
                        ui.add_space(14.0);
                    }
                });
                ui.add_space(12.0);
            }
            let body = if page == GuildPage::Browse {
                state.browser.show(ui, t, &self.store, gid, state.follows.get(&gid))
            } else {
                ScrollArea::vertical().id_salt(("onboarding", gid, title)).auto_shrink([false, false]).show(ui, |ui| {
                    if page == GuildPage::Customize {
                        match state.questions.get(&gid) {
                            Some(Ok(q)) => customize(ui, t, &self.store, gid, q),
                            Some(Err(e)) => failed(ui, t, e),
                            None => { ui.spinner(); None }
                        }
                    } else {
                        match state.guides.get(&gid) {
                            Some(Ok(g)) => guide_ui(ui, t, &self.store, gid, g, state.progress.get(&gid)),
                            Some(Err(e)) => failed(ui, t, e),
                            None => { ui.spinner(); None }
                        }
                    }
                }).inner
            };
            action = action.take().or(body);
        });
        match action {
            Some(Action::Page(next)) => self.open_guild_page(gid, next),
            Some(Action::Open(id)) => {
                if self.store.channels.get(&id).is_some_and(|c| channel_kind::is_voice(c.kind)) {
                    self.join_voice(id);
                } else {
                    self.guild_pages.open = None;
                    self.select_channel(Some(id));
                }
            }
            Some(Action::Pick(..) | Action::Follow(..)) if self.store.lurking.contains(&gid) => {}
            Some(Action::Pick(index, id)) => {
                if let Some(Ok(q)) = state.questions.get_mut(&gid) {
                    if q.toggle(index, id) {
                        state.saves.insert(gid, Instant::now() + SAVE_DELAY);
                        self.ctx.request_repaint_after(SAVE_DELAY);
                    }
                }
            }
            Some(Action::Follow(id, on)) => self.follow_channel(gid, id, on),
            Some(Action::Retry) => {
                if page == GuildPage::Customize {
                    state.questions.remove(&gid);
                } else {
                    if matches!(state.guides.get(&gid), Some(Err(_))) {
                        state.guides.remove(&gid);
                    }
                    if matches!(state.progress.get(&gid), Some(Err(_))) {
                        state.progress.remove(&gid);
                    }
                }
                self.onboarding_open(gid, page);
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MyMember;

    fn questions() -> Questions {
        let mut q: Questions = serde_json::from_value(json!({
            "enabled": true, "responses": ["21", "11", "999"],
            "onboarding_prompts_seen": {"1": 100}, "onboarding_responses_seen": {"11": 100, "12": 100},
            "prompts": [
                {"id":"1", "title":"Choose one", "required":true, "single_select":true, "in_onboarding":true, "options":[
                    {"id":"11", "title":"A", "role_ids":["8"], "channel_ids":["10"]},
                    {"id":"12", "title":"B", "role_ids":["9"], "channel_ids":["20"]}
                ]},
                {"id":"2", "title":"Choose several", "type":1, "options":[
                    {"id":"21", "title":"C", "role_ids":["8"], "channel_ids":["10"]},
                    {"id":"22", "title":"D"}
                ]}
            ]
        })).unwrap();
        q.prepare();
        q
    }

    #[test]
    fn responses_use_wire_order_and_mark_all_options_seen() {
        let mut q = questions();
        assert_eq!(q.order, [(1, true), (0, false)]);
        assert!(!q.toggle(0, Id(11)));
        assert!(!q.toggle(0, Id(22)));
        assert!(q.toggle(0, Id(12)));
        assert!(q.toggle(1, Id(22)));
        assert_eq!(q.body(123456), json!({
            "onboarding_responses":["12","21","22"],
            "onboarding_prompts_seen":{"1":123456,"2":123456},
            "onboarding_responses_seen":{"11":123456,"12":123456,"21":123456,"22":123456}
        }));
        assert!(q.toggle(1, Id(21)));
        assert_eq!(q.body(0)["onboarding_responses"], json!(["12","22"]));
        q.enabled = false;
        q.prepare();
        assert!(q.order.is_empty());
        assert!(!q.toggle(0, Id(11)));
    }

    #[test]
    fn grants_keep_shared_roles_and_other_channel_flags() {
        let mut q = questions();
        let gid = Id(1);
        let mut store = Store::default();
        store.my_roles.insert(gid, vec![Id(5), Id(8)]);
        store.channel_flags.insert(Id(10), GuildNotify::CHANNEL_OPT_IN | 512);
        q.accept(&mut store, gid, HashSet::from([Id(12), Id(21)]));
        assert_eq!(store.my_roles[&gid], [Id(5), Id(8), Id(9)]);
        assert_eq!(store.channel_flags[&Id(10)], GuildNotify::CHANNEL_OPT_IN | 512);
        assert_eq!(store.channel_flags[&Id(20)], GuildNotify::CHANNEL_OPT_IN);
        q.accept(&mut store, gid, HashSet::from([Id(12)]));
        assert_eq!(store.my_roles[&gid], [Id(5), Id(9)]);
        assert_eq!(store.channel_flags[&Id(10)], 512);
    }

    #[test]
    fn sidebar_and_mentions_follow_community_and_guide_eligibility() {
        let mut store = Store::default();
        let gid = store.upsert_guild(&json!({
            "id":"50","name":"Community","features":["COMMUNITY","GUILD_ONBOARDING","GUILD_SERVER_GUIDE"],
            "channels":[{"id":"10","type":0,"name":"resource"}]
        })).unwrap();
        assert_eq!(sidebar(&store, gid), (false, None));
        assert_eq!(mention(&store, gid, "Browse Channels"), Some(GuildPage::Browse));
        store.my_member.insert(gid, MyMember { joined_ms: chrono::Utc::now().timestamp_millis(), ..Default::default() });
        store.guild_notify.entry(gid).or_default().flags = GuildNotify::OPT_IN_CHANNELS_ON;
        assert_eq!(sidebar(&store, gid), (true, Some(GuildPage::Browse)));
        store.my_member.get_mut(&gid).unwrap().flags = COMPLETED_HOME_ACTIONS;
        assert!(!sidebar(&store, gid).0);
        store.channels.get_mut(&Id(10)).unwrap().flags |= RESOURCE_CHANNEL;
        store.guilds.get_mut(&gid).unwrap().guild.features.as_mut().unwrap().push("GUILD_ONBOARDING_HAS_PROMPTS".into());
        assert_eq!(sidebar(&store, gid), (true, Some(GuildPage::Customize)));
        assert_eq!(mention(&store, gid, "Server Guide"), Some(GuildPage::Guide));
        store.guilds.get_mut(&gid).unwrap().guild.features.as_mut().unwrap().push("HUB".into());
        assert_eq!(sidebar(&store, gid), (false, None));
    }

    #[test]
    fn guide_progress_uses_completed_channel_actions_only() {
        let v = json!({"channel_actions":{"17":{"completed":false},"18":{"completed":true},"19":{},"invalid":{"completed":true}}});
        let mut done = completed(&v);
        assert_eq!(done, HashSet::from([Id(18)]));
        let guide: Guide = serde_json::from_value(json!({
            "new_member_actions":[
                {"channel_id":"17","title":"Introduce yourself","action_type":1},
                {"channel_id":"18","title":"Visit","action_type":0},
                {"channel_id":"19","title":"Read","action_type":0}
            ],
            "resource_channels":null
        })).unwrap();
        assert!(!guide.mark_action(Id(17), false, &mut done));
        assert!(guide.mark_action(Id(17), true, &mut done));
        assert!(!guide.mark_action(Id(17), true, &mut done));
        assert!(!guide.mark_action(Id(18), false, &mut done));
        assert!(guide.mark_action(Id(19), false, &mut done));
    }

    #[test]
    fn null_history_and_missing_options_do_not_break_questions() {
        let mut q: Questions = serde_json::from_value(json!({
            "enabled":true, "responses":null, "onboarding_prompts_seen":null, "onboarding_responses_seen":null,
            "prompts":[{"id":"11","title":"Test","options":[{"id":"12","title":"Test","channel_ids":null,"role_ids":null}]}]
        })).unwrap();
        q.prepare();
        assert_eq!(q.order, [(0, true)]);
        q.onboarding_prompts_seen.insert(Id(11), 123);
        q.sort_questions();
        assert_eq!(q.order, [(0, true)]);
        q.onboarding_responses_seen.insert(Id(12), 123);
        q.sort_questions();
        assert_eq!(q.order, [(0, false)]);
    }
}
