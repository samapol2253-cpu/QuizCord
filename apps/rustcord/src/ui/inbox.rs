//! The title bar's Inbox, as Discord's: five tabs.
//!
//! - **Unreads**: a card for every unread channel you'd be told about (DMs
//!   with messages for you, channels whose unreads show, joined threads), in
//!   Discord's order: favourites, DMs, mentions, then by notification setting,
//!   older ones last. A card's messages load as it scrolls into reach, one
//!   channel at a time (around your last read message, as Discord web asks);
//!   each can be marked read (Ctrl+Z puts the last one back) or collapsed
//!   (kept in your Discord settings, like Discord's).
//! - **Mentions**: recent mentions, 25 at a time, with Discord's filter.
//! - **Bookmarks** and **Reminders**: saved messages (saved.rs).
//! - **Scheduled**: the messages waiting to be sent, to edit, send now or cancel.
//!
//! Ctrl+I opens it; Ctrl+Shift+E marks the top unread card read.

use super::button::{icon_button, Alert, Button, Size};
use super::chat::UiAction;
use super::guild_menu::{draw_menu, item, sub_path_id, Row};
use super::{format_timestamp, paint_avatar};
use crate::app::RustCord;
use crate::saved::{Pages, SavedMessage, Source};
use crate::store::{ChannelRow, Store};
use crate::style::{bold, bold_font, icon, icon_font, overlay, Theme};
use chrono::{DateTime, Local, Utc};
use discord::model::{channel_kind, Id, Message};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Frame, Key, Margin, Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui};
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};

/// Every answer the Inbox waits for starts with this (app.rs routes them here).
pub const INBOX_TAG: &str = "inbox:";
const SCHEDULED_LIST: &str = "inbox:sched:list";
const SCHEDULED_SEND: &str = "inbox:sched:send:";
const SCHEDULED_DELETE: &str = "inbox:sched:del:";
const SCHEDULED_EDIT: &str = "inbox:sched:edit:";
const UNREAD_PAGE: &str = "inbox:unread:";
const READ_MESSAGE_HISTORY: u64 = 1 << 16;

/// Segoe Fluent glyphs the Inbox's buttons use.
const GLYPH_CLOCK: &str = "\u{E823}";
const GLYPH_SEND: &str = "\u{E724}";
const GLYPH_FILTER: &str = "\u{E71C}";
const GLYPH_JUMP: &str = icon::CHAT;
const GLYPH_SNOOZE: &str = icon::BELL;

/// Unread cards show at most this many messages, then "View all unreads ›".
const CARD_MESSAGES: usize = 25;
/// Unread previews load once the end of what's loaded is this close (Discord's 2000 px).
const LOAD_AHEAD: f32 = 2000.0;
/// Two and ten days: unreads older than these sort lower.
const OLD_MS: u64 = 2 * 86_400_000;
const REALLY_OLD_MS: u64 = 10 * 86_400_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    Unreads,
    #[default]
    Mentions,
    Bookmarks,
    Reminders,
    Scheduled,
}

const TABS: [(Tab, &str); 5] = [(Tab::Unreads, "Unreads"), (Tab::Mentions, "Mentions"), (Tab::Bookmarks, "Bookmarks"), (Tab::Reminders, "Reminders"), (Tab::Scheduled, "Scheduled")];

/// The tab last open (the Inbox opens on it again, as Discord's does).
static LAST_TAB: AtomicU8 = AtomicU8::new(1);
/// The Mentions filter: bit 0 @everyone, bit 1 @roles, bit 2 this server only.
static MENTION_FILTER: AtomicU8 = AtomicU8::new(0b011);

/// Kinds of unread cards (Discord's: messages, an age-restricted channel's
/// name only, a forum's new posts).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CardKind {
    Messages,
    Nsfw,
    Forum,
}

/// One unread channel in the Unreads tab.
#[derive(Clone, Debug)]
pub struct UnreadCard {
    guild: Option<Id>,
    channel: Id,
    /// Your read marker (or, never read, the channel's start).
    oldest_read: Id,
    newest: Id,
    mentions: u32,
    sort: u8,
    kind: CardKind,
    collapsed: bool,
    messages: Vec<Message>,
    /// Its messages came (or failed to: `error`).
    loaded: bool,
    error: bool,
}

/// A message waiting in Discord's scheduler.
#[derive(Clone, Debug)]
pub struct Scheduled {
    pub id: Id,
    pub channel: Id,
    pub send_at: DateTime<Utc>,
    pub flags: u64,
    /// 0 waiting; anything else is why it couldn't be sent.
    pub state: u8,
    pub message: Message,
}

impl Scheduled {
    fn parse(v: &Value, me: Option<&discord::model::User>) -> Option<Scheduled> {
        let id = Id::from_value(&v["scheduled_message_id"])?;
        let args = &v["create_args"];
        let channel = Id::from_value(&args["channel_id"])?;
        let send_at = v["send_at_timestamp"].as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok())?.with_timezone(&Utc);
        let mut preview = v["message_preview"].clone();
        if !preview.is_object() {
            preview = json!({});
        }
        preview["timestamp"] = v["send_at_timestamp"].clone();
        let mut message: Message = serde_json::from_value(preview).unwrap_or_default();
        message.id = id;
        message.channel_id = channel;
        if message.content.is_empty() {
            message.content = args["content"].as_str().unwrap_or_default().to_string();
        }
        if message.author.id.0 == 0 {
            if let Some(me) = me {
                message.author = me.clone();
            }
        }
        Some(Scheduled { id, channel, send_at, flags: args["flags"].as_u64().unwrap_or(0), state: v["state"].as_u64().unwrap_or(0) as u8, message })
    }
}

/// A menu open over the Inbox.
#[derive(Clone, Copy, Debug)]
enum InboxMenu {
    Filter(Pos2),
    /// A reminder's edit / snooze menu (or a bookmark's "Remind Me").
    Remind { channel: Id, message: Id, at: Pos2 },
}

#[derive(Clone, Copy, Debug)]
enum MentionPick {
    Everyone,
    Roles,
    AllServers,
}

#[derive(Clone, Copy, Debug)]
enum RemindPick {
    At(i64),
    Complete,
    Custom,
}

/// What was clicked in the Inbox this frame.
enum Do {
    Tab(Tab),
    Jump(Id, Id),
    OpenChannel(Id),
    MarkRead(usize),
    MarkGuildRead(Id),
    Collapse(usize),
    MarkAllRead,
    FriendRequests,
    MentionRead(Id),
    Unsave(Id, Id),
    Menu(InboxMenu),
    SendNow(Id),
    EditScheduled(Id),
    SaveScheduled(Id, String),
    CancelEdit,
    Reschedule(Id),
    CancelScheduled(Id),
    NotifyMenu(Id, Pos2),
    LoadMoreMentions,
    LoadMoreBookmarks,
}

/// The Inbox while it's open.
pub struct Inbox {
    pub anchor: Pos2,
    pub tab: Tab,
    pub mentions: Option<Result<Vec<Message>, String>>,
    mentions_more: bool,
    mentions_loading: bool,
    unreads: Option<Vec<UnreadCard>>,
    /// The channel whose previews are loading (one at a time).
    unread_loading: Option<Id>,
    /// Cards marked read, for Ctrl+Z.
    undo: Vec<(UnreadCard, usize)>,
    scheduled: Option<Result<Vec<Scheduled>, String>>,
    /// A scheduled message being edited (its text lives in egui's memory,
    /// see [`edit_text_id`]).
    editing: Option<Id>,
    confirm_read_all: bool,
    menu: Option<InboxMenu>,
    menu_opened: u64,
}

impl Inbox {
    /// A message shown here, as a mention or an unread.
    pub fn message(&self, channel: Id, id: Id) -> Option<&Message> {
        let is = |m: &&Message| m.id == id && m.channel_id == channel;
        let mentions = match &self.mentions {
            Some(Ok(list)) => list.as_slice(),
            _ => &[],
        };
        mentions.iter().find(is).or_else(|| self.unreads.iter().flatten().filter(|c| c.channel == channel).flat_map(|c| &c.messages).find(is))
    }

    pub fn message_mut(&mut self, channel: Id, id: Id) -> Option<&mut Message> {
        let is = |m: &&mut Message| m.id == id && m.channel_id == channel;
        if let Some(Ok(list)) = &mut self.mentions {
            if let Some(m) = list.iter_mut().find(is) {
                return Some(m);
            }
        }
        self.unreads.iter_mut().flatten().filter(|c| c.channel == channel).flat_map(|c| &mut c.messages).find(is)
    }

    fn new(anchor: Pos2, tab: Tab) -> Self {
        Self {
            anchor,
            tab,
            mentions: None,
            mentions_more: false,
            mentions_loading: false,
            unreads: None,
            unread_loading: None,
            undo: Vec::new(),
            scheduled: None,
            editing: None,
            confirm_read_all: false,
            menu: None,
            menu_opened: 0,
        }
    }
}

fn edit_text_id(id: Id) -> egui::Id {
    egui::Id::new(("sched_edit_text", id.0))
}

fn tab_from(n: u8) -> Tab {
    TABS.get(n as usize).map_or(Tab::Mentions, |(t, _)| *t)
}

fn tab_index(tab: Tab) -> u8 {
    TABS.iter().position(|(t, _)| *t == tab).unwrap_or(1) as u8
}

/// "Due in 30 minutes" / "Due 2 hours ago" (and the longer "Reminder due …").
pub fn due_text(due: DateTime<Utc>, now: DateTime<Utc>, long: bool) -> (String, bool) {
    let overdue = now > due;
    let secs = (due - now).num_seconds().abs();
    let d = super::chat::lasted(secs);
    let text = match (overdue, long) {
        (false, false) => crate::i18n::trf("Due in {duration}", &[("duration", &d)]),
        (true, false) => crate::i18n::trf("Due {duration} ago", &[("duration", &d)]),
        (false, true) => crate::i18n::trf("Reminder due in {duration}", &[("duration", &d)]),
        (true, true) => crate::i18n::trf("Reminder due {duration} ago", &[("duration", &d)]),
    };
    (text, overdue)
}

/// A card's grey icon button (Discord's secondary, small): 32 px, 8 px corners.
fn card_button(ui: &mut Ui, t: &Theme, glyph: &str, tip: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    super::a11y(&resp, egui::WidgetType::Button, crate::i18n::tr(tip));
    let fill = if resp.is_pointer_button_down_on() {
        t.controls.active
    } else if resp.hovered() {
        t.controls.hover
    } else {
        overlay(0.12)
    };
    ui.painter().rect(r, 8.0, fill, Stroke::new(1.0_f32, t.controls.border));
    let color = if resp.hovered() { t.interactive_hover } else { t.interactive_normal };
    ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon_font(16.0), color);
    resp.on_hover_text(crate::i18n::tr(tip)).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Discord's double check mark (Mark All as Read, Mark Server As Read).
fn paint_double_check(p: &egui::Painter, c: Pos2, color: Color32) {
    p.text(c + vec2(-3.0, 0.0), Align2::CENTER_CENTER, icon::CHECK, icon_font(13.0), color);
    p.text(c + vec2(3.0, 0.0), Align2::CENTER_CENTER, icon::CHECK, icon_font(13.0), color);
}

impl RustCord {
    /// The title bar's button (or Ctrl+I): open the Inbox on its last tab.
    pub fn open_inbox(&mut self, anchor: Pos2) {
        let tab = tab_from(LAST_TAB.load(Ordering::Relaxed));
        self.open_inbox_on(anchor, tab);
    }

    pub fn open_inbox_on(&mut self, anchor: Pos2, tab: Tab) {
        self.inbox = Some(Inbox::new(anchor, tab));
        self.inbox_opened_frame = self.ctx.cumulative_pass_nr();
        self.ctx.data_mut(|d| d.insert_temp(egui::Id::new("inbox_anchor"), anchor));
        self.inbox_show(tab);
    }

    /// Where the Inbox opened last (for opening it from elsewhere).
    fn inbox_anchor(&self) -> Pos2 {
        self.ctx.data(|d| d.get_temp(egui::Id::new("inbox_anchor"))).unwrap_or_else(|| self.ctx.screen_rect().right_top() + vec2(-60.0, 40.0))
    }

    /// Switch to `tab`, asking Discord for what it shows the way Discord web does.
    fn inbox_show(&mut self, tab: Tab) {
        LAST_TAB.store(tab_index(tab), Ordering::Relaxed);
        let Some(ib) = self.inbox.as_mut() else { return };
        ib.tab = tab;
        ib.menu = None;
        match tab {
            Tab::Unreads => {
                if ib.unreads.is_none() {
                    let cards = self.unread_cards();
                    if let Some(ib) = self.inbox.as_mut() {
                        ib.unreads = Some(cards);
                    }
                }
            }
            Tab::Mentions => {
                if ib.mentions.is_none() {
                    self.fetch_mentions(None);
                }
            }
            Tab::Bookmarks | Tab::Reminders => {
                // (Asked again if the session's list never came.)
                if !self.saved.loaded && !self.api_busy(crate::saved::ALL_TAG) {
                    self.api(crate::saved::ALL_TAG, Method::GET, "/users/@me/saved-messages?bookmark_ids=true", None);
                }
                if tab == Tab::Bookmarks && self.saved.loaded && !self.saved.fetched_pages && self.saved.pages == Pages::More {
                    self.fetch_bookmarks();
                }
            }
            // Discord web asks for the list each time the tab opens.
            Tab::Scheduled => self.api(SCHEDULED_LIST, Method::GET, "/users/@me/scheduled-messages", None),
        }
    }

    fn fetch_mentions(&mut self, before: Option<Id>) {
        let f = MENTION_FILTER.load(Ordering::Relaxed);
        let guild = (f & 4 != 0).then(|| self.current_channel.and_then(|c| self.store.channels.get(&c)).and_then(|c| c.guild_id)).flatten();
        if let Some(ib) = self.inbox.as_mut() {
            ib.mentions_loading = true;
        }
        self.backend.send(crate::backend::Command::FetchMentions { before, guild, roles: f & 2 != 0, everyone: f & 1 != 0 });
    }

    fn fetch_bookmarks(&mut self) {
        if self.saved.pages == Pages::Loading {
            return;
        }
        self.saved.pages = Pages::Loading;
        let path = self.saved.page_path();
        self.api(crate::saved::PAGE_TAG, Method::GET, path, None);
    }

    /// A page of recent mentions arrived.
    pub fn mentions_loaded(&mut self, before: Option<Id>, result: Result<Vec<Message>, String>) {
        let Some(ib) = self.inbox.as_mut() else { return };
        ib.mentions_loading = false;
        match (before, result) {
            (Some(_), Ok(page)) => {
                ib.mentions_more = page.len() >= 25;
                if let Some(Ok(list)) = ib.mentions.as_mut() {
                    list.extend(page);
                }
            }
            (Some(_), Err(e)) => log::warn!("inbox: more mentions: {e}"),
            (None, r) => {
                ib.mentions_more = r.as_ref().is_ok_and(|p| p.len() >= 25);
                ib.mentions = Some(r);
            }
        }
    }

    // ---- saving ---------------------------------------------------------

    /// Bookmark a message (`due` None) or set its reminder, as Discord web does:
    /// PUT, then the answer (or the gateway's SAVED_MESSAGE_CREATE) shows it.
    pub fn save_message(&mut self, channel: Id, message: Id, due: Option<DateTime<Utc>>, source: Source) {
        let mut body = json!({ "source": source.as_str() });
        if let Some(d) = due {
            body["due_at"] = json!(d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        }
        let tag = crate::saved::tag(crate::saved::PUT_TAG, due.is_some(), channel, message);
        self.api_raw(&tag, Method::PUT, format!("/users/@me/saved-messages/{channel}/{message}"), Some(body));
    }

    /// Remove a bookmark or reminder ("Remove Bookmark", "Mark Complete", ×).
    pub fn unsave_message(&mut self, channel: Id, message: Id) {
        let reminder = self.saved.reminder(channel, message).is_some();
        let tag = crate::saved::tag(crate::saved::DELETE_TAG, reminder, channel, message);
        self.api(&tag, Method::DELETE, format!("/users/@me/saved-messages/{channel}/{message}"), None);
    }

    /// Answers for saved messages and the Inbox (tags `saved:` / `inbox:`).
    pub fn inbox_answer(&mut self, tag: &str, result: Result<Value, String>) {
        let oops = || crate::i18n::tr("Oops, something went wrong...").to_string();
        if tag == crate::saved::ALL_TAG {
            match result {
                Ok(v) => self.saved.load(&v),
                // Discord web takes a failed fetch as nothing saved (an
                // account that never saved one gets 404 Unknown Saved
                // Messages): empty lists rather than waiting for ever.
                Err(e) => {
                    if e.contains("404") {
                        log::info!("saved messages: {e}");
                    } else {
                        log::warn!("saved messages: {e}");
                    }
                    self.saved.load(&Value::Null);
                }
            }
            return;
        }
        if tag == crate::saved::PAGE_TAG {
            match result {
                Ok(v) => self.saved.page_loaded(&v),
                Err(e) => {
                    log::warn!("bookmarks: {e}");
                    self.saved.pages = Pages::Failed;
                }
            }
            return;
        }
        if let Some((reminder, channel, message)) = crate::saved::parse_tag(tag, crate::saved::PUT_TAG) {
            let answer = result.unwrap_or_else(|e| json!({ "status": 0, "body": { "message": e } }));
            let status = answer["status"].as_u64().unwrap_or(0);
            let body = &answer["body"];
            if (200..300).contains(&status) {
                if let Some(s) = SavedMessage::parse(body) {
                    self.saved.upsert(s);
                }
                let _ = (channel, message);
                self.toast(crate::i18n::tr(if reminder { "Reminder added." } else { "Bookmark added. For your eyes only." }), false);
            } else if body["code"].as_u64() == Some(crate::saved::TOO_MANY_SAVED_MESSAGES) {
                self.saved_limit = Some(reminder);
            } else {
                self.toast(body["message"].as_str().map(String::from).unwrap_or_else(oops), true);
            }
            return;
        }
        if let Some((reminder, channel, message)) = crate::saved::parse_tag(tag, crate::saved::DELETE_TAG) {
            match result {
                Ok(_) => {
                    self.saved.remove(channel, message);
                    self.toast(crate::i18n::tr(if reminder { "Reminder removed." } else { "Bookmark removed." }), false);
                }
                Err(e) => self.toast(e, true),
            }
            return;
        }
        if tag == SCHEDULED_LIST {
            let me = self.store.me.clone();
            let list = result.map(|v| v.as_array().into_iter().flatten().filter_map(|s| Scheduled::parse(s, me.as_ref())).collect::<Vec<_>>());
            if let Some(ib) = self.inbox.as_mut() {
                ib.scheduled = Some(list);
            }
            return;
        }
        let scheduled_id = |prefix: &str| tag.strip_prefix(prefix).and_then(|s| s.parse().ok()).map(Id);
        if let Some(id) = scheduled_id(SCHEDULED_SEND).or_else(|| scheduled_id(SCHEDULED_DELETE)) {
            let cancel = tag.starts_with(SCHEDULED_DELETE);
            match result {
                Ok(_) => {
                    if let Some(Some(Ok(list))) = self.inbox.as_mut().map(|ib| ib.scheduled.as_mut()) {
                        list.retain(|s| s.id != id);
                    }
                    if cancel {
                        self.toast(crate::i18n::tr("Successfully canceled the message."), false);
                    }
                }
                Err(e) => {
                    let what = if cancel { "Failed to cancel scheduled message. {error}" } else { "Failed to send scheduled message. {error}" };
                    self.toast(crate::i18n::trf(what, &[("error", &e)]), true);
                }
            }
            return;
        }
        if let Some(id) = scheduled_id(SCHEDULED_EDIT) {
            match result {
                Ok(v) => {
                    let me = self.store.me.clone();
                    if let (Some(new), Some(Some(Ok(list)))) = (Scheduled::parse(&v, me.as_ref()), self.inbox.as_mut().map(|ib| ib.scheduled.as_mut())) {
                        if let Some(slot) = list.iter_mut().find(|s| s.id == id) {
                            *slot = new;
                        }
                    }
                    self.toast(crate::i18n::tr("Scheduled message updated"), false);
                }
                Err(e) => self.toast(e, true),
            }
            return;
        }
        if let Some(ch) = tag.strip_prefix(UNREAD_PAGE).and_then(|s| s.parse().ok()).map(Id) {
            let Some(ib) = self.inbox.as_mut() else { return };
            if ib.unread_loading == Some(ch) {
                ib.unread_loading = None;
            }
            let Some(card) = ib.unreads.as_mut().and_then(|c| c.iter_mut().find(|c| c.channel == ch)) else { return };
            card.loaded = true;
            match result {
                Ok(v) => {
                    let mut msgs: Vec<Message> = serde_json::from_value(v).unwrap_or_default();
                    msgs.retain(|m| m.id > card.oldest_read && m.id <= card.newest);
                    msgs.sort_by_key(|m| m.id);
                    card.messages = msgs;
                }
                Err(e) => {
                    log::warn!("inbox: unread previews: {e}");
                    card.error = true;
                }
            }
        }
    }

    /// Reminders coming due: overdue now, and a desktop notification
    /// ("⏰ Reminder Due") like Discord's, unless you're on Do Not Disturb or
    /// have them off.
    pub(crate) fn saved_tick(&mut self) {
        if !self.saved.loaded {
            return;
        }
        let (due, wait) = self.saved.tick(Utc::now());
        for s in due {
            let Some(m) = s.message.as_deref() else { continue };
            if self.store.my_status == "dnd" || !self.prefs.desktop_notifications || self.prefs.streaming_hides(|p| p.streamer_no_notifications) {
                continue;
            }
            let guild = self.store.channels.get(&s.channel_id).and_then(|c| c.guild_id);
            let who = self.store.name_in(guild, Some(s.channel_id), &m.author);
            let text = self.readable_mentions(guild, s.channel_id, &m.content);
            let body = if text.trim().is_empty() { crate::i18n::tr("Sent an attachment").to_string() } else { format!("{who}: {text}") };
            self.notified = Some((guild, s.channel_id));
            crate::tray::notify(crate::i18n::tr("⏰ Reminder Due"), &body);
        }
        if let Some(w) = wait {
            self.ctx.request_repaint_after(w.min(std::time::Duration::from_secs(3600)) + std::time::Duration::from_millis(50));
        }
    }

    /// Discord refused a save over its limit: "Oops! Limit reached."
    pub fn saved_limit_ui(&mut self, ctx: &egui::Context) {
        let Some(reminder) = self.saved_limit else { return };
        let t = self.theme.clone();
        let body = if reminder {
            crate::i18n::trf("You've reached the limit for reminders ({max} total). To add more, please delete a few reminders.", &[("max", &crate::saved::MAX_REMINDERS)])
        } else {
            crate::i18n::trf("You've reached the limit for bookmarks ({max} total). To add more, please delete a few messages.", &[("max", &crate::saved::MAX_BOOKMARKS)])
        };
        let answer = Alert::new("saved_limit", crate::i18n::tr("Oops! Limit reached."), Button::primary("Manage Messages")).subtitle(&body).cancel("Okay").order(Order::Tooltip).show(ctx, &t, |_| {});
        if answer.confirm {
            self.saved_limit = None;
            let at = self.inbox_anchor();
            self.open_inbox_on(at, if reminder { Tab::Reminders } else { Tab::Bookmarks });
        } else if answer.cancel {
            self.saved_limit = None;
        }
    }

    // ---- unreads --------------------------------------------------------

    /// The Unreads tab's cards, worked out once when it opens (as Discord's).
    fn unread_cards(&self) -> Vec<UnreadCard> {
        let collapsed: HashSet<Id> = self.account_proto.inbox_collapsed().into_iter().map(|(_, c)| c).collect();
        let mut out = Vec::new();
        for dm in self.store.dm_list() {
            self.unread_card(&mut out, None, dm, &collapsed);
        }
        let mut guilds: Vec<Id> = self.store.folders.iter().flat_map(|f| f.guild_ids.iter().copied()).filter(|g| self.store.guilds.contains_key(g)).collect();
        for g in &self.store.guild_order {
            if !guilds.contains(g) {
                guilds.push(*g);
            }
        }
        for g in guilds {
            if self.store.guild_muted(g) {
                continue;
            }
            for row in self.store.channel_rows(g) {
                if let ChannelRow::Channel { id, .. } | ChannelRow::Thread { id, .. } = row {
                    self.unread_card(&mut out, Some(g), id, &collapsed);
                }
            }
        }
        out.sort_by_key(|c| c.sort);
        out
    }

    fn unread_card(&self, out: &mut Vec<UnreadCard>, guild: Option<Id>, ch: Id, collapsed: &HashSet<Id>) {
        let Some(c) = self.store.channels.get(&ch) else { return };
        if self.store.channel_muted(ch) || self.store.is_hidden(c) || !channel_kind::is_text(c.kind) && c.kind != channel_kind::GUILD_FORUM && c.kind != channel_kind::GUILD_MEDIA {
            return;
        }
        let private = c.guild_id.is_none();
        let mentions = self.store.mentions(ch);
        if private && mentions == 0 {
            return;
        }
        if !private {
            let unread = self.store.is_unread(ch) || (c.kind == channel_kind::GUILD_FORUM || c.kind == channel_kind::GUILD_MEDIA) && c.last_message_id.is_some_and(|l| self.store.read_states.get(&ch).and_then(|r| r.last_read).is_none_or(|r| l > r));
            if !unread && mentions == 0 {
                return;
            }
            // A channel whose unread badge is off (notifications: nothing) shows only with mentions.
            if mentions == 0 && self.store.notify_level_for(ch) == 2 && !self.store.is_unread(ch) {
                return;
            }
            let perms = self.store.channel_perms(c).unwrap_or(u64::MAX);
            if perms & READ_MESSAGE_HISTORY == 0 {
                return;
            }
        }
        let oldest_read = self.store.read_states.get(&ch).and_then(|r| r.last_read).unwrap_or(ch);
        let Some(newest) = c.last_message_id.filter(|l| *l > oldest_read) else { return };
        let favorite = self.store.favorites.channels.iter().any(|f| f.id == ch && !f.category);
        let age = crate::app::now_ms().saturating_sub(newest.timestamp_ms());
        let sort = if favorite {
            0
        } else if private {
            1
        } else if mentions > 0 {
            2
        } else if age > REALLY_OLD_MS {
            8
        } else if age > OLD_MS {
            6
        } else {
            match self.store.notify_level_for(ch) {
                0 => 4,
                2 => 7,
                _ => 5,
            }
        };
        let kind = if c.nsfw && !private {
            CardKind::Nsfw
        } else if c.kind == channel_kind::GUILD_FORUM || c.kind == channel_kind::GUILD_MEDIA {
            CardKind::Forum
        } else {
            CardKind::Messages
        };
        let loaded = kind != CardKind::Messages;
        out.push(UnreadCard { guild, channel: ch, oldest_read, newest, mentions, sort, kind, collapsed: collapsed.contains(&ch), messages: Vec::new(), loaded, error: false });
    }

    /// Load the next card's previews (one channel at a time, as Discord web).
    fn unreads_load_next(&mut self) {
        let Some(ib) = self.inbox.as_mut() else { return };
        if ib.unread_loading.is_some() {
            return;
        }
        let Some(card) = ib.unreads.as_ref().and_then(|c| c.iter().find(|c| !c.loaded && !c.collapsed)) else { return };
        let (ch, around) = (card.channel, card.oldest_read);
        ib.unread_loading = Some(ch);
        self.api_pending.insert(format!("{UNREAD_PAGE}{ch}"));
        self.backend.send(crate::backend::Command::FetchAround { tag: format!("{UNREAD_PAGE}{ch}"), channel: ch, around, limit: 30 });
    }

    /// Mark a card read (its newest message acked), keeping it for Ctrl+Z.
    fn unread_mark_read(&mut self, index: usize) {
        let Some(card) = self.inbox.as_mut().and_then(|ib| ib.unreads.as_mut()).filter(|c| index < c.len()).map(|c| c.remove(index)) else { return };
        let ch = card.channel;
        self.mark_channel_read(ch);
        if let Some(ib) = self.inbox.as_mut() {
            ib.undo.push((card, index));
        }
    }

    /// Ctrl+Z: the last card marked read is unread again (a manual ack of
    /// your old read marker, with its mentions, as Discord web does).
    fn unread_undo(&mut self) {
        let Some((card, index)) = self.inbox.as_mut().and_then(|ib| ib.undo.pop()) else { return };
        self.store.mark_unread_from(card.channel, Id(card.oldest_read.0 + 1));
        if let Some(rs) = self.store.read_states.get_mut(&card.channel) {
            rs.mentions = card.mentions;
        }
        self.backend.send(crate::backend::Command::AckManual { channel: card.channel, msg: card.oldest_read, mentions: card.mentions });
        if let Some(list) = self.inbox.as_mut().and_then(|ib| ib.unreads.as_mut()) {
            list.insert(index.min(list.len()), card);
        }
    }

    fn unread_toggle(&mut self, index: usize) {
        let Some(card) = self.inbox.as_mut().and_then(|ib| ib.unreads.as_mut()).and_then(|c| c.get_mut(index)) else { return };
        card.collapsed = !card.collapsed;
        let (guild, ch, collapsed) = (card.guild.unwrap_or(Id(0)), card.channel, card.collapsed);
        // (Kept in your Discord settings, like Discord's.)
        match self.account_proto.set_inbox_collapsed(guild, ch, collapsed) {
            Ok(patch) => self.api("us:proto", Method::PATCH, "/users/@me/settings-proto/1", Some(json!({ "settings": patch }))),
            Err(e) => log::warn!("inbox: couldn't keep the card folded: {e}"),
        }
    }

    // ---- drawing --------------------------------------------------------

    /// Ctrl+I and Ctrl+Shift+E (anywhere in the main window).
    pub fn inbox_keys(&mut self, ctx: &egui::Context) {
        if self.screen != crate::app::Screen::Main || ctx.wants_keyboard_input() {
            return;
        }
        let (open, top_read) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND, Key::I), i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::E)));
        if open && self.inbox.take().is_none() {
            let at = self.inbox_anchor();
            self.open_inbox(at);
        }
        if top_read {
            // Discord's MARK_TOP_INBOX_CHANNEL_READ: the first unread card.
            if self.inbox.as_ref().is_some_and(|ib| ib.tab == Tab::Unreads) {
                self.unread_mark_read(0);
            } else {
                let cards = self.unread_cards();
                if let Some(c) = cards.first() {
                    self.mark_channel_read(c.channel);
                }
            }
        }
    }

    /// Title bar inbox (Discord's, measured 2026-11-22): 560 wide on
    /// surface-high, a 16 px header with a 20 px icon and "Inbox" in 20/24
    /// semibold, the tab strip (14 px semibold, the open one underlined 2 px
    /// in brand colour), then cards: 12 px corners on surface-higher, a 12 px
    /// padded header (32 px server icon, "# channel" 16/20 semibold over
    /// "Server" 12/16) and the messages laid out like chat.
    pub fn inbox_popout(&mut self, ctx: &egui::Context) {
        let Some(ib) = self.inbox.as_ref() else { return };
        let (anchor, tab) = (ib.anchor, ib.tab);
        let t = self.theme.clone();
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape)) && ib.menu.is_none() && ib.editing.is_none() && !ib.confirm_read_all;
        let mut actions = Vec::new();
        let mut todo: Vec<Do> = Vec::new();
        let brand = t.accent_text();
        let overdue = self.saved.overdue_count();
        let requests = self.store.relationships.values().filter(|r| r.kind == 3).count() as u32;
        let shift = ctx.input(|i| i.modifiers.shift);
        let mut near_end = false;
        let area = egui::Area::new(egui::Id::new("inbox_popout")).order(Order::Foreground).pivot(Align2::RIGHT_TOP).fixed_pos(anchor).constrain(true).show(ctx, |ui| {
            Frame::none()
                .fill(t.surface_high)
                .rounding(8.0)
                .stroke(Stroke::new(1.0_f32, crate::style::rgba(255, 255, 255, 20)))
                .shadow(egui::epaint::Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(61) })
                .show(ui, |ui| {
                    ui.set_width(560.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    let (head, _) = ui.allocate_exact_size(vec2(560.0, 16.0 + 34.0 + 16.0 + 20.0), Sense::hover());
                    let mid = head.top() + 16.0 + 17.0;
                    ui.painter().text(pos2(head.left() + 26.0, mid), Align2::CENTER_CENTER, icon::INBOX, icon_font(20.0), t.header_primary);
                    ui.painter().text(pos2(head.left() + 44.0, mid), Align2::LEFT_CENTER, crate::i18n::tr("Inbox"), bold_font(20.0), t.header_primary);
                    // The header's buttons, right to left.
                    let mut x = head.right() - 16.0;
                    let mut button = |ui: &mut Ui, glyph: Option<&str>, tip: &str| {
                        x -= 32.0;
                        let r = Rect::from_min_size(pos2(x, mid - 16.0), vec2(32.0, 32.0));
                        x -= 8.0;
                        let resp = ui.put(r, |ui: &mut Ui| icon_button(ui, &t, glyph.unwrap_or(""), Size::Sm, tip)).on_hover_text(crate::i18n::tr(tip));
                        (resp, r)
                    };
                    let (fr, rr) = button(ui, Some(icon::FRIENDS), "View Friend Requests");
                    if requests > 0 {
                        super::sidebar::mention_badge(ui, rr.right_bottom() - vec2(4.0, 6.0), requests);
                    }
                    if fr.clicked() {
                        todo.push(Do::FriendRequests);
                    }
                    match tab {
                        Tab::Unreads => {
                            let (r, rect) = button(ui, None, "Mark All as Read");
                            paint_double_check(ui.painter(), rect.center(), if r.hovered() { t.interactive_hover } else { t.interactive_normal });
                            if r.clicked() {
                                todo.push(Do::MarkAllRead);
                            }
                        }
                        Tab::Mentions => {
                            let (r, rect) = button(ui, Some(GLYPH_FILTER), "Filter");
                            if r.clicked() {
                                todo.push(Do::Menu(InboxMenu::Filter(rect.left_bottom() + vec2(0.0, 4.0))));
                            }
                        }
                        _ => {}
                    }
                    // The tabs share the width.
                    let w = (560.0 - 32.0) / TABS.len() as f32;
                    for (i, (which, label)) in TABS.iter().enumerate() {
                        let r = Rect::from_min_size(pos2(head.left() + 16.0 + i as f32 * w, head.bottom() - 22.0), vec2(w, 22.0));
                        let resp = ui.interact(r, egui::Id::new(("inbox_tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                        let open = *which == tab;
                        let label = if *which == Tab::Reminders && overdue > 0 { crate::i18n::trf("Reminders ({count})", &[("count", &overdue)]) } else { crate::i18n::tr(label).to_string() };
                        let color = if open { brand } else if resp.hovered() { t.interactive_hover } else { t.interactive_normal };
                        ui.painter().text(pos2(r.center().x, r.top() + 9.0), Align2::CENTER_CENTER, label, bold_font(14.0), color);
                        if open {
                            ui.painter().rect_filled(Rect::from_min_max(pos2(r.left(), r.bottom() - 2.0), r.right_bottom()), egui::Rounding { nw: 2.0, ne: 2.0, sw: 0.0, se: 0.0 }, brand);
                        }
                        if resp.clicked() && !open {
                            todo.push(Do::Tab(*which));
                        }
                    }
                    ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0_f32, t.border_subtle));
                    let out = ScrollArea::vertical().id_salt(("inbox_scroll", tab_index(tab))).max_height(512.0).min_scrolled_height(512.0).auto_shrink([false, false]).show(ui, |ui| {
                        Frame::none().inner_margin(Margin { left: 16.0, right: 16.0, top: 16.0, bottom: 0.0 }).show(ui, |ui| {
                            ui.set_width(528.0);
                            match tab {
                                Tab::Unreads => self.unreads_body(ui, &t, shift, &mut todo, &mut actions),
                                Tab::Mentions => self.mentions_body(ui, &t, &mut todo, &mut actions),
                                Tab::Bookmarks => self.saved_body(ui, &t, false, &mut todo, &mut actions),
                                Tab::Reminders => self.saved_body(ui, &t, true, &mut todo, &mut actions),
                                Tab::Scheduled => self.scheduled_body(ui, &t, &mut todo, &mut actions),
                            }
                        });
                    });
                    let left = out.content_size.y - out.state.offset.y - out.inner_rect.height();
                    near_end = left < if tab == Tab::Unreads { LOAD_AHEAD } else { 250.0 };
                    // Scheduled: Discord's Nitro note under the list.
                    if tab == Tab::Scheduled && !self.store.me.as_ref().is_some_and(|m| m.premium_type == Some(2)) {
                        let n = self.inbox.as_ref().and_then(|ib| ib.scheduled.as_ref()).and_then(|r| r.as_ref().ok()).map_or(0, Vec::len);
                        if n > 0 {
                            ui.add_space(8.0);
                            Frame::none().inner_margin(Margin::symmetric(16.0, 10.0)).show(ui, |ui| {
                                ui.set_width(528.0);
                                let text = if n >= 1 { crate::i18n::trf("Scheduled message limit reached. Get Nitro for {premiumMax} scheduled messages.", &[("premiumMax", &25)]) } else { crate::i18n::trf("Schedule even more messages with {nitroTierName}.", &[("nitroTierName", &"Nitro")]) };
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(icon::NITRO).font(icon_font(16.0)).color(Color32::from_rgb(0xff, 0x73, 0xfa)));
                                    ui.add_space(8.0);
                                    ui.label(RichText::new(text).size(12.0).color(t.header_primary));
                                });
                            });
                        }
                    }
                });
        });
        // Loading as the list nears its end.
        if near_end {
            match tab {
                Tab::Unreads => self.unreads_load_next(),
                Tab::Mentions => {
                    if self.inbox.as_ref().is_some_and(|ib| ib.mentions_more && !ib.mentions_loading) {
                        todo.push(Do::LoadMoreMentions);
                    }
                }
                Tab::Bookmarks if self.saved.pages == Pages::More && self.saved.fetched_pages => todo.push(Do::LoadMoreBookmarks),
                _ => {}
            }
        }
        if tab == Tab::Unreads && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Z)) {
            self.unread_undo();
        }
        let popout = area.response.rect;
        let menu_rects = self.inbox_menu_ui(ctx, &t);
        let dialog = self.inbox_confirm_ui(ctx, &t);
        for a in actions {
            self.apply_action(a);
        }
        let opened = self.inbox_opened_frame;
        let elsewhere = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !popout.contains(p) && !menu_rects.iter().any(|r| r.contains(p))));
        if elsewhere && !dialog && opened + 1 < ctx.cumulative_pass_nr() && self.schedule_dialog_closed() && self.channel_menu.is_none() && self.saved_limit.is_none() {
            close = true;
        }
        for d in todo {
            match d {
                Do::Tab(tab) => self.inbox_show(tab),
                Do::Jump(c, m) => {
                    if !ctx.input(|i| i.modifiers.shift) {
                        close = true;
                    }
                    self.jump_to(c, m);
                }
                Do::OpenChannel(c) => {
                    close = !ctx.input(|i| i.modifiers.shift);
                    let guild = self.store.channels.get(&c).and_then(|c| c.guild_id);
                    self.current_guild = guild;
                    self.select_channel(Some(c));
                }
                Do::MarkRead(i) => self.unread_mark_read(i),
                Do::MarkGuildRead(g) => {
                    self.mark_guild_read(g);
                    if let Some(list) = self.inbox.as_mut().and_then(|ib| ib.unreads.as_mut()) {
                        list.retain(|c| c.guild != Some(g));
                    }
                }
                Do::Collapse(i) => self.unread_toggle(i),
                Do::MarkAllRead => {
                    if shift {
                        self.inbox_mark_all_read();
                    } else if let Some(ib) = self.inbox.as_mut() {
                        ib.confirm_read_all = true;
                    }
                }
                Do::FriendRequests => {
                    close = true;
                    self.open_friend_requests();
                }
                Do::MentionRead(id) => {
                    self.backend.send(crate::backend::Command::DeleteMention(id));
                    if let Some(Some(Ok(list))) = self.inbox.as_mut().map(|ib| ib.mentions.as_mut()) {
                        list.retain(|m| m.id != id);
                    }
                }
                Do::Unsave(c, m) => self.unsave_message(c, m),
                Do::Menu(m) => {
                    let now = ctx.cumulative_pass_nr();
                    ctx.data_mut(|d| d.remove::<Vec<usize>>(sub_path_id()));
                    if let Some(ib) = self.inbox.as_mut() {
                        ib.menu = Some(m);
                        ib.menu_opened = now;
                    }
                }
                Do::SendNow(id) => self.api(&format!("{SCHEDULED_SEND}{id}"), Method::POST, format!("/users/@me/scheduled-messages/{id}/send"), None),
                Do::CancelScheduled(id) => self.api(&format!("{SCHEDULED_DELETE}{id}"), Method::DELETE, format!("/users/@me/scheduled-messages/{id}"), None),
                Do::EditScheduled(id) => {
                    let text = self.inbox.as_ref().and_then(|ib| ib.scheduled.as_ref()).and_then(|r| r.as_ref().ok()).and_then(|l| l.iter().find(|s| s.id == id)).map(|s| s.message.content.clone());
                    if let (Some(ib), Some(text)) = (self.inbox.as_mut(), text) {
                        ib.editing = Some(id);
                        ctx.data_mut(|d| d.insert_temp(edit_text_id(id), text));
                    }
                }
                Do::SaveScheduled(id, text) => {
                    let flags = self.inbox.as_ref().and_then(|ib| ib.scheduled.as_ref()).and_then(|r| r.as_ref().ok()).and_then(|l| l.iter().find(|s| s.id == id)).map_or(0, |s| s.flags);
                    if let Some(ib) = self.inbox.as_mut() {
                        ib.editing = None;
                    }
                    let ch = self.inbox.as_ref().and_then(|ib| ib.scheduled.as_ref()).and_then(|r| r.as_ref().ok()).and_then(|l| l.iter().find(|s| s.id == id)).map(|s| s.channel);
                    let content = ch.map(|ch| {
                        let c = self.expand_shortcodes(&text, ch);
                        self.resolve_mentions(&c, ch)
                    });
                    self.api(&format!("{SCHEDULED_EDIT}{id}"), Method::PATCH, format!("/users/@me/scheduled-messages/{id}"), Some(json!({ "content": content.unwrap_or(text), "flags": flags })));
                }
                Do::CancelEdit => {
                    if let Some(ib) = self.inbox.as_mut() {
                        ib.editing = None;
                    }
                }
                Do::Reschedule(id) => {
                    let s = self.inbox.as_ref().and_then(|ib| ib.scheduled.as_ref()).and_then(|r| r.as_ref().ok()).and_then(|l| l.iter().find(|s| s.id == id)).map(|s| (s.channel, s.send_at));
                    if let Some((ch, at)) = s {
                        self.open_schedule_dialog(ch, at.with_timezone(&Local), crate::features::SchedulePurpose::Reschedule(id));
                    }
                }
                Do::NotifyMenu(ch, at) => self.open_channel_menu(ch, at),
                Do::LoadMoreMentions => {
                    let last = self.inbox.as_ref().and_then(|ib| ib.mentions.as_ref()).and_then(|r| r.as_ref().ok()).and_then(|l| l.last()).map(|m| m.id);
                    if let Some(last) = last {
                        self.fetch_mentions(Some(last));
                    }
                }
                Do::LoadMoreBookmarks => self.fetch_bookmarks(),
            }
        }
        if close {
            self.inbox = None;
        }
    }

    /// Whether no Custom… / reschedule dialog is open over the Inbox.
    fn schedule_dialog_closed(&self) -> bool {
        self.compose.schedule_dialog.is_none()
    }

    /// The Mentions filter and the reminder menus. Returns their rects.
    fn inbox_menu_ui(&mut self, ctx: &egui::Context, t: &Theme) -> Vec<Rect> {
        let Some(ib) = self.inbox.as_ref() else { return Vec::new() };
        let Some(menu) = ib.menu else { return Vec::new() };
        let opened = ib.menu_opened;
        let mut rects = Vec::new();
        let mut done = false;
        match menu {
            InboxMenu::Filter(at) => {
                let f = MENTION_FILTER.load(Ordering::Relaxed);
                let mut rows = vec![
                    Row::Check { glyph: None, label: crate::i18n::tr("Include @everyone mentions").into(), on: f & 1 != 0, act: MentionPick::Everyone },
                    Row::Check { glyph: None, label: crate::i18n::tr("Include @role mentions").into(), on: f & 2 != 0, act: MentionPick::Roles },
                ];
                // (Only in a server: the filter's third switch is about it.)
                if self.current_channel.and_then(|c| self.store.channels.get(&c)).is_some_and(|c| c.guild_id.is_some()) {
                    rows.push(Row::Check { glyph: None, label: crate::i18n::tr("Include all servers").into(), on: f & 4 == 0, act: MentionPick::AllServers });
                }
                let mut picked = None;
                draw_menu(ctx, t, egui::Id::new("inbox_filter"), at, &rows, 0, &mut picked, &mut rects);
                if let Some(p) = picked {
                    let bit = match p {
                        MentionPick::Everyone => 1,
                        MentionPick::Roles => 2,
                        MentionPick::AllServers => 4,
                    };
                    MENTION_FILTER.fetch_xor(bit, Ordering::Relaxed);
                    // A new filter: the list starts over (Discord's keeps the menu open).
                    if let Some(ib) = self.inbox.as_mut() {
                        ib.mentions = None;
                    }
                    self.fetch_mentions(None);
                }
            }
            InboxMenu::Remind { channel, message, at } => {
                let reminder = self.saved.reminder(channel, message).cloned();
                let now = Local::now();
                let overdue = reminder.as_ref().and_then(|r| r.due_at).is_some_and(|d| d <= Utc::now());
                let mut rows: Vec<Row<RemindPick>> = Vec::new();
                if reminder.is_some() && !overdue {
                    rows.push(item(Some(icon::CHECK), crate::i18n::tr("Mark Complete"), RemindPick::Complete));
                    rows.push(Row::Sep);
                }
                for (label, when) in crate::saved::reminder_presets(now) {
                    rows.push(item(None, crate::i18n::tr(label), RemindPick::At(when.timestamp())));
                }
                rows.push(Row::Sep);
                rows.push(item(None, crate::i18n::tr("Custom..."), RemindPick::Custom));
                let mut picked = None;
                draw_menu(ctx, t, egui::Id::new("inbox_remind"), at, &rows, 0, &mut picked, &mut rects);
                if let Some(p) = picked {
                    done = true;
                    match p {
                        RemindPick::At(ts) => {
                            if let Some(due) = DateTime::from_timestamp(ts, 0) {
                                self.save_message(channel, message, Some(due), Source::Inbox);
                            }
                        }
                        RemindPick::Complete => self.unsave_message(channel, message),
                        RemindPick::Custom => self.open_schedule_dialog(channel, now, crate::features::SchedulePurpose::Reminder(message)),
                    }
                }
            }
        }
        let outside = ctx.cumulative_pass_nr() > opened + 1 && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r| r.contains(p))));
        if done || outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
            if let Some(ib) = self.inbox.as_mut() {
                ib.menu = None;
            }
        }
        rects
    }

    /// "Mark all as read?" Returns whether it's open.
    fn inbox_confirm_ui(&mut self, ctx: &egui::Context, t: &Theme) -> bool {
        if !self.inbox.as_ref().is_some_and(|ib| ib.confirm_read_all) {
            return false;
        }
        let answer = Alert::new("inbox_read_all", crate::i18n::tr("Mark all as read?"), Button::primary("Mark As Read"))
            .subtitle(crate::i18n::tr("This will mark all your unmuted channels as read. Are you sure you want to continue?"))
            .order(Order::Tooltip)
            .enter_confirms()
            .show(ctx, t, |_| {});
        if answer.confirm {
            self.inbox_mark_all_read();
        }
        if answer.confirm || answer.cancel {
            if let Some(ib) = self.inbox.as_mut() {
                ib.confirm_read_all = false;
            }
        }
        true
    }

    /// Every card read, in one bulk ack like Discord's.
    fn inbox_mark_all_read(&mut self) {
        let ids: Vec<Id> = self.inbox.as_mut().and_then(|ib| ib.unreads.take()).unwrap_or_default().into_iter().map(|c| c.channel).collect();
        self.mark_channels_read(ids);
        if let Some(ib) = self.inbox.as_mut() {
            ib.unreads = Some(Vec::new());
            ib.undo.clear();
        }
    }

    /// A card's header: the server icon (a DM's avatar), "# channel" over
    /// "Server › Category", the mention count, and `buttons` (glyph,
    /// tooltip) on the right. Returns (header clicked, button clicked).
    #[allow(clippy::too_many_arguments)]
    fn inbox_card_header(&self, ui: &mut Ui, t: &Theme, ch: Id, guild_hint: Option<Id>, mentions: u32, buttons: &[(&str, &str)], status: Option<(String, bool)>) -> (bool, Option<(usize, Rect)>) {
        let c = self.store.channels.get(&ch);
        let guild = c.and_then(|c| c.guild_id).or(guild_hint).and_then(|g| self.store.guilds.get(&g));
        let parent = c.and_then(|c| c.parent_id).and_then(|p| self.store.channels.get(&p));
        let title = match c {
            Some(c) if c.guild_id.is_some() => Store::channel_label(c),
            Some(c) => self.store.label(c),
            None => crate::i18n::tr("Unknown channel").to_string(),
        };
        let sub = match (c, guild) {
            (Some(c), _) if c.kind == channel_kind::GROUP_DM => Some(crate::i18n::trf("{members} Members", &[("members", &(c.recipients.len() + 1))])),
            (_, Some(g)) => Some(match parent {
                Some(p) => format!("{} \u{203A} {}", g.guild.name, Store::channel_label(p)),
                None => g.guild.name.clone(),
            }),
            _ => None,
        };
        let icon_url = guild.and_then(|g| g.guild.icon_url(64)).or_else(|| c.and_then(|c| c.recipients.first()).map(|u| u.avatar_or_default(64)));
        let in_guild = guild.is_some();
        let mut clicked_button = None;
        if let Some((text, overdue)) = status {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            let color = if overdue { t.danger } else { t.text_muted };
            ui.painter().text(pos2(r.left() + 16.0, r.center().y + 2.0), Align2::LEFT_CENTER, GLYPH_CLOCK, icon_font(14.0), color);
            ui.painter().text(pos2(r.left() + 36.0, r.center().y + 2.0), Align2::LEFT_CENTER, text, crate::style::medium(12.0), color);
        }
        let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
        let hit = ui.interact(Rect::from_min_max(h.min, pos2(h.right() - 12.0 - buttons.len() as f32 * 40.0, h.bottom())), ui.id().with(("inbox_head", ch.0)), Sense::click());
        let hit = hit.on_hover_cursor(egui::CursorIcon::PointingHand);
        let icon = Rect::from_min_size(pos2(h.left() + 12.0, h.top() + 14.0), vec2(32.0, 32.0));
        match &icon_url {
            Some(u) => egui::Image::new(u.as_str()).rounding(if in_guild { 8.0 } else { 16.0 }).paint_at(ui, icon),
            None => {
                ui.painter().rect_filled(icon, 8.0, t.bg_primary);
                let initial = guild.and_then(|g| g.guild.name.chars().next()).unwrap_or('#').to_string();
                ui.painter().text(icon.center(), Align2::CENTER_CENTER, initial, crate::style::medium(14.0), t.header_primary);
            }
        }
        let x = h.left() + 56.0;
        let right = h.right() - 12.0 - buttons.len() as f32 * 40.0;
        let clip = ui.painter().with_clip_rect(Rect::from_min_max(pos2(x, h.top()), pos2(right, h.bottom())));
        let name_y = if sub.is_some() { h.top() + 22.0 } else { h.center().y };
        let mut end = if in_guild {
            let glyph = c.map_or(icon::HASH, |c| super::channel_icon(c.kind));
            clip.text(pos2(x + 8.0, name_y), Align2::CENTER_CENTER, glyph, icon_font(16.0), t.channel_default);
            clip.text(pos2(x + 18.0, name_y), Align2::LEFT_CENTER, &title, bold_font(16.0), t.header_primary).right()
        } else {
            clip.text(pos2(x, name_y), Align2::LEFT_CENTER, &title, bold_font(16.0), t.header_primary).right()
        };
        if mentions > 0 {
            end += 6.0;
            super::sidebar::mention_badge(ui, pos2(end + 8.0, name_y), mentions);
        }
        if hit.hovered() {
            let under = pos2(x + if in_guild { 18.0 } else { 0.0 }, name_y + 9.0);
            clip.hline(under.x..=(end.min(right)), under.y, Stroke::new(1.0_f32, t.header_primary));
        }
        if let Some(g) = &sub {
            clip.text(pos2(x, h.top() + 40.0), Align2::LEFT_CENTER, g, crate::style::medium(12.0), t.text_muted);
        }
        for (i, (glyph, tip)) in buttons.iter().enumerate() {
            let r = Rect::from_min_size(pos2(h.right() - 12.0 - (buttons.len() - i) as f32 * 40.0 + 8.0, h.center().y - 16.0), vec2(32.0, 32.0));
            let resp = ui.put(r, |ui: &mut Ui| card_button(ui, t, glyph, tip));
            if glyph.is_empty() {
                paint_double_check(ui.painter(), r.center(), if resp.hovered() { t.interactive_hover } else { t.interactive_normal });
            }
            if resp.clicked() {
                clicked_button = Some((i, r));
            }
        }
        (hit.clicked(), clicked_button)
    }

    /// A card: the 12 px corner frame on surface-higher.
    fn inbox_card_frame<R>(ui: &mut Ui, t: &Theme, body: impl FnOnce(&mut Ui) -> R) -> R {
        let r = Frame::none().fill(t.bg_floating).rounding(12.0).stroke(Stroke::new(1.0_f32, t.border_subtle)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let r = body(ui);
            ui.add_space(12.0);
            r
        });
        ui.add_space(16.0);
        r.inner
    }

    fn empty_state(ui: &mut Ui, t: &Theme, title: &str, body: &str) {
        ui.add_space(48.0);
        ui.vertical_centered(|ui| {
            ui.label(bold(crate::i18n::tr(title)).size(20.0).color(t.header_primary));
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(body).size(14.0).color(t.text_muted)).wrap());
        });
        ui.add_space(48.0);
    }

    fn unreads_body(&self, ui: &mut Ui, t: &Theme, shift: bool, todo: &mut Vec<Do>, actions: &mut Vec<UiAction>) {
        let Some(cards) = self.inbox.as_ref().and_then(|ib| ib.unreads.as_ref()) else { return };
        if cards.is_empty() {
            let tip = if cfg!(target_os = "macos") {
                "Open the Inbox by pressing CMD+I, and mark your top message as read with CMD+Shift+E."
            } else {
                "Open the Inbox by pressing CTRL+I, and mark your top message as read with CTRL+Shift+E."
            };
            Self::empty_state(ui, t, "You're all caught up!", &format!("{}: {}", crate::i18n::tr("Protip"), crate::i18n::tr(tip)));
            return;
        }
        let loading = self.inbox.as_ref().and_then(|ib| ib.unread_loading);
        let mut divider_old = false;
        let mut divider_off = false;
        for (i, card) in cards.iter().enumerate() {
            // Discord's dividers before the old and the silent ones.
            if card.sort == 8 && !divider_old {
                divider_old = true;
                Self::inbox_divider(ui, t, crate::i18n::tr("Messages older than 10 days"));
            }
            if card.sort == 7 && !divider_off {
                divider_off = true;
                Self::inbox_divider(ui, t, crate::i18n::tr("Notifications disabled"));
            }
            let guild_read = shift && card.guild.is_some();
            let read_tip = if guild_read { "Mark Server As Read" } else { "Mark As Read" };
            let mut buttons: Vec<(&str, &str)> = vec![(if guild_read { "" } else { icon::CHECK }, read_tip)];
            if card.guild.is_some() {
                buttons.push((icon::BELL, "Notification Settings"));
            }
            buttons.push((if card.collapsed { icon::CHEVRON } else { icon::CHEVRON_DOWN }, if card.collapsed { "Expand" } else { "Collapse" }));
            Self::inbox_card_frame(ui, t, |ui| {
                let (head, button) = self.inbox_card_header(ui, t, card.channel, card.guild, card.mentions, &buttons, None);
                if head {
                    todo.push(Do::OpenChannel(card.channel));
                }
                match button {
                    Some((0, _)) if guild_read => todo.push(Do::MarkGuildRead(card.guild.unwrap_or_default())),
                    Some((0, _)) => todo.push(Do::MarkRead(i)),
                    Some((1, r)) if card.guild.is_some() => todo.push(Do::NotifyMenu(card.channel, r.left_bottom())),
                    Some(_) => todo.push(Do::Collapse(i)),
                    None => {}
                }
                if card.collapsed {
                    return;
                }
                match card.kind {
                    CardKind::Nsfw => {}
                    CardKind::Forum => {
                        // The forum's posts since you last read it.
                        let mut posts: Vec<&discord::model::Channel> = self.store.channels.values().filter(|p| p.parent_id == Some(card.channel) && channel_kind::is_thread(p.kind) && p.id > card.oldest_read).collect();
                        posts.sort_by_key(|p| p.id);
                        for p in posts.into_iter().take(CARD_MESSAGES) {
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(r.shrink2(vec2(8.0, 0.0)), 4.0, t.bg_hover);
                            }
                            ui.painter().text(pos2(r.left() + 24.0, r.center().y), Align2::CENTER_CENTER, icon::THREAD, icon_font(14.0), t.channel_default);
                            ui.painter().text(pos2(r.left() + 40.0, r.center().y), Align2::LEFT_CENTER, Store::channel_label(p), crate::style::medium(14.0), t.text_normal);
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                todo.push(Do::OpenChannel(p.id));
                            }
                        }
                    }
                    CardKind::Messages if !card.loaded || loading == Some(card.channel) => {
                        super::chat_placeholder::message_block(ui, card.channel.0, 440.0, t.text_normal);
                    }
                    CardKind::Messages => {
                        if card.error {
                            ui.label(RichText::new(crate::i18n::tr("Oops, something went wrong...")).size(14.0).color(t.danger));
                        }
                        let shown = &card.messages[..card.messages.len().min(CARD_MESSAGES)];
                        let today = chrono::Local::now().date_naive();
                        let all_today = shown.first().is_none_or(|m| chrono::DateTime::parse_from_rfc3339(&m.timestamp).is_ok_and(|d| d.with_timezone(&Local).date_naive() == today));
                        let mut last_day = None;
                        let mut prev: Option<&Message> = None;
                        for m in shown {
                            let day = chrono::DateTime::parse_from_rfc3339(&m.timestamp).ok().map(|d| d.with_timezone(&Local).date_naive());
                            if !all_today && day != last_day {
                                if let Some(d) = day {
                                    let label = crate::dates::format(&d.and_hms_opt(0, 0, 0).unwrap_or_default(), crate::dates::Format::LongDate);
                                    Self::inbox_divider(ui, t, &label);
                                }
                                last_day = day;
                                prev = None;
                            }
                            let start = prev.is_none_or(|p| p.author.id != m.author.id || m.id.timestamp_ms().saturating_sub(p.id.timestamp_ms()) > 7 * 60_000);
                            if self.inbox_message(ui, t, m, start, true, actions) {
                                todo.push(Do::Jump(card.channel, m.id));
                            }
                            prev = Some(m);
                        }
                        if shown.last().is_some_and(|m| m.id < card.newest) {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                let label = format!("{} \u{203A}", crate::i18n::tr("View all unreads"));
                                if Button::primary(&label).size(Size::Sm).show(ui, t).clicked() {
                                    todo.push(Do::Jump(card.channel, shown.last().map_or(card.newest, |m| m.id)));
                                }
                            });
                        }
                    }
                }
            });
        }
    }

    fn inbox_divider(ui: &mut Ui, t: &Theme, label: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let g = ui.painter().layout_no_wrap(label.to_string(), bold_font(12.0), t.text_muted);
        let gx = r.center().x - g.size().x / 2.0;
        ui.painter().hline((r.left() + 16.0)..=(gx - 8.0), r.center().y, Stroke::new(1.0_f32, t.border_subtle));
        ui.painter().hline((gx + g.size().x + 8.0)..=(r.right() - 16.0), r.center().y, Stroke::new(1.0_f32, t.border_subtle));
        ui.painter().galley(pos2(gx, r.center().y - g.size().y / 2.0), g, t.text_muted);
        ui.add_space(4.0);
    }

    fn mentions_body(&self, ui: &mut Ui, t: &Theme, todo: &mut Vec<Do>, actions: &mut Vec<UiAction>) {
        let Some(ib) = self.inbox.as_ref() else { return };
        match &ib.mentions {
            None => super::chat_placeholder::message_block(ui, 0x1b0c5, 440.0, t.text_normal),
            Some(Err(e)) => {
                ui.colored_label(t.danger, e);
                ui.add_space(16.0);
            }
            Some(Ok(list)) if list.is_empty() => {
                Self::empty_state(ui, t, "You made it through everything!", &format!("{}: {}", crate::i18n::tr("Protip"), crate::i18n::tr("Whenever someone mentions you it will be saved here for 7 days.")));
            }
            Some(Ok(list)) => {
                for m in list {
                    Self::inbox_card_frame(ui, t, |ui| {
                        let (head, button) = self.inbox_card_header(ui, t, m.channel_id, m.guild_id, 0, &[(GLYPH_JUMP, "Jump to Message"), (icon::CHECK, "Mark As Read")], None);
                        match button {
                            Some((1, _)) => todo.push(Do::MentionRead(m.id)),
                            Some(_) => todo.push(Do::Jump(m.channel_id, m.id)),
                            None if head => todo.push(Do::Jump(m.channel_id, m.id)),
                            None => {}
                        }
                        self.inbox_message(ui, t, m, true, false, actions);
                    });
                }
                if ib.mentions_loading {
                    super::chat_placeholder::message_block(ui, 0x1b0c6, 440.0, t.text_normal);
                }
            }
        }
    }

    fn saved_body(&self, ui: &mut Ui, t: &Theme, reminders: bool, todo: &mut Vec<Do>, actions: &mut Vec<UiAction>) {
        if !self.saved.loaded {
            super::chat_placeholder::message_block(ui, 0x5a7ed, 440.0, t.text_normal);
            return;
        }
        let list = if reminders { self.saved.reminders() } else { self.saved.bookmarks() };
        if list.is_empty() && (reminders || matches!(self.saved.pages, Pages::Finished | Pages::Failed)) {
            let (title, body, what) = if reminders {
                ("Stay organized, never forget a follow-up", "Right-click any message and pick {item}. We'll nudge you here when it's due.", "Create Reminder")
            } else {
                ("Collect your favorite memories", "Right-click any message and pick {item}. Find it here, for your eyes only.", "Bookmark Message")
            };
            Self::empty_state(ui, t, title, &crate::i18n::trf(body, &[("item", &crate::i18n::tr(what))]));
            if self.saved.pages == Pages::Failed && !reminders {
                ui.vertical_centered(|ui| {
                    if Button::secondary("Load more messages").size(Size::Sm).show(ui, t).clicked() {
                        todo.push(Do::LoadMoreBookmarks);
                    }
                });
            }
            return;
        }
        let now = Utc::now();
        for s in list {
            let reminder = s.is_reminder();
            let readable = self.store.channels.get(&s.channel_id).is_some_and(|c| c.guild_id.is_none() || !self.store.is_hidden(c));
            Self::inbox_card_frame(ui, t, |ui| match s.message.as_deref().filter(|_| readable) {
                Some(m) => {
                    let overdue = s.due_at.is_some_and(|d| d <= now);
                    let first: (&str, &str) = if overdue { (GLYPH_SNOOZE, "Snooze Reminder") } else { (icon::EDIT, "Edit Reminder") };
                    let mut buttons: Vec<(&str, &str)> = Vec::new();
                    if reminder {
                        buttons.push(first);
                    }
                    buttons.push((GLYPH_JUMP, "Jump to Message"));
                    buttons.push((icon::CLOSE, if reminder { "Remove Reminder" } else { "Remove Bookmark" }));
                    let status = s.due_at.map(|d| due_text(d, now, false));
                    let (head, button) = self.inbox_card_header(ui, t, s.channel_id, s.guild_id, 0, &buttons, status);
                    let offset = usize::from(reminder);
                    match button {
                        Some((0, r)) if reminder => todo.push(Do::Menu(InboxMenu::Remind { channel: s.channel_id, message: s.message_id, at: r.left_bottom() + vec2(0.0, 4.0) })),
                        Some((i, _)) if i == offset => todo.push(Do::Jump(s.channel_id, s.message_id)),
                        Some(_) => todo.push(Do::Unsave(s.channel_id, s.message_id)),
                        None if head => todo.push(Do::Jump(s.channel_id, s.message_id)),
                        None => {}
                    }
                    self.inbox_message(ui, t, m, true, false, actions);
                }
                None => {
                    // Deleted, or no longer yours to read.
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                    ui.painter().text(pos2(r.left() + 24.0, r.center().y), Align2::CENTER_CENTER, icon::CIRCLE_INFO, icon_font(14.0), t.interactive_active);
                    let text = if reminder { "A message you set a reminder for could not be found." } else { "A message you bookmarked could not be found." };
                    ui.painter().text(pos2(r.left() + 40.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr(text), bold_font(14.0), t.header_primary);
                    let b = Rect::from_min_size(pos2(r.right() - 44.0, r.center().y - 16.0), vec2(32.0, 32.0));
                    if ui.put(b, |ui: &mut Ui| card_button(ui, t, icon::CLOSE, if reminder { "Remove Reminder" } else { "Remove Bookmark" })).clicked() {
                        todo.push(Do::Unsave(s.channel_id, s.message_id));
                    }
                }
            });
        }
        if !reminders {
            match self.saved.pages {
                Pages::Loading => super::chat_placeholder::message_block(ui, 0x5a7ee, 440.0, t.text_normal),
                Pages::More | Pages::Failed => {
                    if Button::secondary("Load more messages").size(Size::Sm).width(ui.available_width()).show(ui, t).clicked() {
                        todo.push(Do::LoadMoreBookmarks);
                    }
                    ui.add_space(16.0);
                }
                Pages::Finished => {}
            }
        }
    }

    fn scheduled_body(&self, ui: &mut Ui, t: &Theme, todo: &mut Vec<Do>, actions: &mut Vec<UiAction>) {
        let Some(ib) = self.inbox.as_ref() else { return };
        match &ib.scheduled {
            None => super::chat_placeholder::message_block(ui, 0x5c4ed, 440.0, t.text_normal),
            Some(Err(e)) => {
                ui.colored_label(t.danger, e);
                ui.add_space(16.0);
            }
            Some(Ok(list)) if list.is_empty() => {
                Self::empty_state(ui, t, "Send it at the perfect moment", &crate::i18n::trf("Draft your message then click the plus button and pick {item} to choose when to send. We'll handle the rest.", &[("item", &crate::i18n::tr("Schedule Message"))]));
            }
            Some(Ok(list)) => {
                let mut list: Vec<&Scheduled> = list.iter().collect();
                // The latest first, as Discord's.
                list.sort_by_key(|s| std::cmp::Reverse(s.send_at));
                for s in list {
                    let busy = self.api_busy(&format!("{SCHEDULED_SEND}{}", s.id)) || self.api_busy(&format!("{SCHEDULED_DELETE}{}", s.id)) || self.api_busy(&format!("{SCHEDULED_EDIT}{}", s.id));
                    Self::inbox_card_frame(ui, t, |ui| {
                        let local = s.send_at.with_timezone(&Local);
                        let status = if s.state == 0 {
                            let date = crate::dates::format(&local, crate::dates::Format::LongDate);
                            let time = crate::dates::format(&local, crate::dates::Format::Time);
                            (crate::i18n::trf("Message scheduled for {date} at {time}", &[("date", &date), ("time", &time)]), false)
                        } else {
                            let why = match s.state {
                                3 => "Message could not be sent, permission was denied",
                                _ => "Message could not be sent",
                            };
                            (crate::i18n::tr(why).to_string(), true)
                        };
                        let in_channel = self.store.channels.contains_key(&s.channel);
                        if !in_channel {
                            ui.label(RichText::new(crate::i18n::tr("Scheduled message's channel not found.")).size(14.0).color(t.danger));
                        }
                        let buttons: [(&str, &str); 4] = [(GLYPH_SEND, "Send now"), (icon::EDIT, "Edit message"), (GLYPH_CLOCK, "Edit schedule time"), (icon::CLOSE, "Cancel scheduled message")];
                        let (head, button) = self.inbox_card_header(ui, t, s.channel, None, 0, &buttons, Some(status));
                        if head && in_channel {
                            todo.push(Do::OpenChannel(s.channel));
                        }
                        if !busy {
                            match button {
                                Some((0, _)) => todo.push(Do::SendNow(s.id)),
                                Some((1, _)) => todo.push(Do::EditScheduled(s.id)),
                                Some((2, _)) => todo.push(Do::Reschedule(s.id)),
                                Some((3, _)) => todo.push(Do::CancelScheduled(s.id)),
                                _ => {}
                            }
                        }
                        match ib.editing.filter(|id| *id == s.id) {
                            Some(id) => {
                                let mut text: String = ui.ctx().data(|d| d.get_temp(edit_text_id(id))).unwrap_or_default();
                                Frame::none().inner_margin(Margin { left: 72.0, right: 16.0, top: 4.0, bottom: 0.0 }).show(ui, |ui| {
                                    let edit = ui.add(TextEdit::multiline(&mut text).id(egui::Id::new(("sched_edit", s.id.0))).desired_rows(1).desired_width(f32::INFINITY).font(egui::FontId::proportional(16.0)));
                                    edit.request_focus();
                                    let (enter, esc) = ui.input(|i| (i.key_pressed(Key::Enter) && !i.modifiers.shift, i.key_pressed(Key::Escape)));
                                    ui.label(RichText::new(crate::i18n::tr("escape to cancel • enter to save")).size(12.0).color(t.text_muted));
                                    if esc {
                                        todo.push(Do::CancelEdit);
                                    } else if enter {
                                        todo.push(Do::SaveScheduled(s.id, text.trim_end_matches('\n').to_string()));
                                    }
                                });
                                // (Kept as typed until saved or cancelled.)
                                ui.ctx().data_mut(|d| d.insert_temp(edit_text_id(id), text));
                            }
                            None => {
                                self.inbox_message(ui, t, &s.message, true, false, actions);
                            }
                        }
                    });
                }
            }
        }
    }

    /// A message laid out like a cozy chat message: 40 px avatar 16 px in,
    /// name (16 medium, role colour) and time (12) then the text (16/22)
    /// from 72 px; `start` false continues the author's group (text only).
    /// With `jump`, hovering shows Discord's "Jump" pill. Returns true when
    /// that was clicked.
    fn inbox_message(&self, ui: &mut Ui, t: &Theme, m: &Message, start: bool, jump: bool, actions: &mut Vec<UiAction>) -> bool {
        let top = ui.cursor().top();
        ui.add_space(if start { 2.0 } else { 0.0 });
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.add_space(16.0);
            if start {
                let (r, _) = ui.allocate_exact_size(vec2(40.0, 42.0), Sense::hover());
                paint_avatar(ui, Rect::from_min_size(r.min + vec2(0.0, 2.0), vec2(40.0, 40.0)), Some(super::avatar_uri(&m.author, 80, false)), m.display_name());
            } else {
                ui.add_space(40.0);
            }
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 16.0);
                if start {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                    let p = ui.painter_at(row);
                    let name = p.text(pos2(row.left(), row.center().y), Align2::LEFT_CENTER, self.author_name(m), crate::style::medium(16.0), self.name_color(m));
                    p.text(pos2(name.right() + 4.0, row.center().y + 1.0), Align2::LEFT_CENTER, format_timestamp(&m.timestamp), crate::style::medium(12.0), t.text_muted);
                }
                if !m.content.is_empty() {
                    self.render_markdown_sized(ui, m, &m.content, 16.0, t.text_normal, actions);
                }
                if !m.attachments.is_empty() {
                    let label = if m.is_voice_message() { crate::i18n::tr("Voice Message").to_string() } else { crate::i18n::trf("{n} attachment(s)", &[("n", &m.attachments.len())]) };
                    ui.label(RichText::new(label).size(14.0).color(t.text_muted));
                }
            });
        });
        ui.add_space(2.0);
        if !jump {
            return false;
        }
        let row = Rect::from_min_max(pos2(ui.max_rect().left(), top), pos2(ui.max_rect().right(), ui.cursor().top()));
        let hovered = ui.rect_contains_pointer(row);
        if hovered {
            ui.painter().rect_filled(row, 0.0, crate::style::rgba(0, 0, 0, 20));
            let g = ui.painter().layout_no_wrap(crate::i18n::tr("Jump").to_string(), crate::style::medium(12.0), t.header_primary);
            let pill = Rect::from_min_size(pos2(row.right() - 16.0 - g.size().x - 16.0, row.top() + 4.0), g.size() + vec2(16.0, 8.0));
            let resp = ui.interact(pill, ui.id().with(("inbox_jump", m.id.0)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(pill, 4.0, if resp.hovered() { t.bg_hover } else { t.bg_floating });
            ui.painter().galley(pill.min + vec2(8.0, 4.0), g, t.header_primary);
            return resp.clicked();
        }
        false
    }
}

impl RustCord {
    /// The Inbox's "View Friend Requests": Home's Friends page, on Pending.
    fn open_friend_requests(&mut self) {
        self.select_guild(None);
        self.select_channel(None);
        self.friends_tab = crate::features::FriendsTab::Pending;
    }
}
