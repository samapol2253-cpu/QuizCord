//! Saved messages: Discord's bookmarks and reminders. They are one resource
//! (`/users/@me/saved-messages`): a message is a bookmark, a reminder (a
//! bookmark with a due time) or neither, never both.
//!
//! As on Discord web: every new gateway session asks for the reminders (with
//! their messages) and the ids of the bookmarks; the bookmarks themselves
//! come 25 at a time when the Inbox's Bookmarks tab is opened. Changes made
//! anywhere arrive as SAVED_MESSAGE_CREATE / SAVED_MESSAGE_DELETE. A reminder
//! due within a week gets a timer; when it runs out the reminder turns
//! overdue and a desktop notification says so.

use chrono::{DateTime, Utc};
use discord::model::{Id, Message};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// The session's GET (reminders + bookmark ids).
pub const ALL_TAG: &str = "saved:all";
/// A page of bookmarks.
pub const PAGE_TAG: &str = "saved:page";
/// A save (PUT) and a removal (DELETE): `saved:put:<channel>:<message>`.
pub const PUT_TAG: &str = "saved:put:";
pub const DELETE_TAG: &str = "saved:del:";

/// Discord's limits (TOO_MANY_SAVED_MESSAGES, 30074, past them).
pub const MAX_REMINDERS: usize = 50;
pub const MAX_BOOKMARKS: usize = 500;
pub const TOO_MANY_SAVED_MESSAGES: u64 = 30074;

/// Where a save came from, as Discord web tells the API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    ContextMenu,
    /// The message's hover bar (with Shift held).
    Toolbar,
    Inbox,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::ContextMenu => "context_menu",
            Source::Toolbar => "message_toolbar",
            Source::Inbox => "for_later_list",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SavedMessage {
    pub channel_id: Id,
    pub message_id: Id,
    pub saved_at: DateTime<Utc>,
    pub due_at: Option<DateTime<Utc>>,
    pub guild_id: Option<Id>,
    /// None when Discord didn't send it (deleted, or no longer readable).
    pub message: Option<Box<Message>>,
}

impl SavedMessage {
    pub fn is_reminder(&self) -> bool {
        self.due_at.is_some()
    }

    /// Discord's saved-message object: `{message, save_data: {...}}`.
    pub fn parse(v: &Value) -> Option<SavedMessage> {
        let d = &v["save_data"];
        let id = |v: &Value| v.as_str().and_then(|s| s.parse().ok()).or_else(|| v.as_u64()).filter(|n| *n != 0).map(Id);
        let time = |v: &Value| v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&Utc));
        Some(SavedMessage {
            channel_id: id(&d["channel_id"])?,
            message_id: id(&d["message_id"])?,
            saved_at: time(&d["saved_at"]).unwrap_or_else(Utc::now),
            due_at: time(&d["due_at"]),
            guild_id: id(&d["guild_id"]),
            message: (!v["message"].is_null()).then(|| serde_json::from_value::<Message>(v["message"].clone()).ok().map(Box::new)).flatten(),
        })
    }
}

/// Where the bookmark pages are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pages {
    Loading,
    More,
    #[default]
    Finished,
    Failed,
}

#[derive(Default)]
pub struct Saved {
    /// Reminders and the bookmarks loaded so far, by (channel, message).
    entries: HashMap<(Id, Id), SavedMessage>,
    /// Every bookmark's message id (from the session's GET, then kept up to date).
    bookmark_ids: HashSet<Id>,
    /// Reminders whose time has come.
    overdue: HashSet<Id>,
    /// The session's GET has arrived.
    pub loaded: bool,
    /// The next bookmark page starts before this `saved_at`.
    cursor: Option<String>,
    pub pages: Pages,
    /// A bookmark page has arrived this session.
    pub fetched_pages: bool,
    /// The reminder the timer waits for, and when.
    timer: Option<(Id, DateTime<Utc>)>,
}

impl Saved {
    /// The session's GET arrived (`{reminders, bookmark_ids}`).
    pub fn load(&mut self, v: &Value) {
        self.entries.clear();
        self.overdue.clear();
        self.bookmark_ids = v["bookmark_ids"].as_array().into_iter().flatten().filter_map(|i| i.as_str()?.parse().ok().map(Id)).collect();
        self.cursor = None;
        self.fetched_pages = false;
        self.pages = if self.bookmark_ids.is_empty() { Pages::Finished } else { Pages::More };
        for r in v["reminders"].as_array().into_iter().flatten() {
            if let Some(s) = SavedMessage::parse(r) {
                self.upsert(s);
            }
        }
        self.loaded = true;
        self.timer = None;
    }

    /// A new session, or another account: nothing is known until it asks again.
    pub fn clear(&mut self) {
        *self = Saved::default();
    }

    /// Saved here or elsewhere (SAVED_MESSAGE_CREATE, or a PUT's answer).
    pub fn upsert(&mut self, s: SavedMessage) {
        let id = s.message_id;
        if s.is_reminder() {
            self.bookmark_ids.remove(&id);
        } else {
            self.bookmark_ids.insert(id);
        }
        if s.due_at.is_some_and(|d| d <= Utc::now()) {
            self.overdue.insert(id);
        } else {
            self.overdue.remove(&id);
        }
        // (An entry from a gateway event can come without its message.)
        let message = s.message.clone().or_else(|| self.entries.get(&(s.channel_id, id)).and_then(|o| o.message.clone()));
        self.entries.insert((s.channel_id, id), SavedMessage { message, ..s });
        self.timer = None;
    }

    /// Removed here or elsewhere (SAVED_MESSAGE_DELETE, or a DELETE's answer).
    pub fn remove(&mut self, channel: Id, message: Id) -> Option<SavedMessage> {
        self.bookmark_ids.remove(&message);
        self.overdue.remove(&message);
        self.timer = None;
        self.entries.remove(&(channel, message))
    }

    /// A page of bookmarks (`{results, has_more}`); entries removed meanwhile stay out.
    pub fn page_loaded(&mut self, v: &Value) {
        let results = v["results"].as_array().map(Vec::as_slice).unwrap_or_default();
        if let Some(at) = results.last().and_then(|r| r["save_data"]["saved_at"].as_str()) {
            self.cursor = Some(at.to_string());
        }
        for r in results {
            if let Some(s) = SavedMessage::parse(r).filter(|s| self.bookmark_ids.contains(&s.message_id)) {
                self.upsert(s);
            }
        }
        self.fetched_pages = true;
        self.pages = if v["has_more"].as_bool() == Some(true) { Pages::More } else { Pages::Finished };
    }

    /// The query for the next bookmark page.
    pub fn page_path(&self) -> String {
        match &self.cursor {
            Some(c) => format!("/users/@me/saved-messages/bookmarks?before={}&limit=25", discord::http::url_encode(c)),
            None => "/users/@me/saved-messages/bookmarks?limit=25".to_string(),
        }
    }

    pub fn get(&self, channel: Id, message: Id) -> Option<&SavedMessage> {
        self.entries.get(&(channel, message))
    }

    pub fn is_bookmarked(&self, message: Id) -> bool {
        self.bookmark_ids.contains(&message)
    }

    pub fn reminder(&self, channel: Id, message: Id) -> Option<&SavedMessage> {
        self.get(channel, message).filter(|s| s.is_reminder())
    }

    pub fn overdue_count(&self) -> usize {
        self.overdue.len()
    }

    /// Reminders, the soonest due first.
    pub fn reminders(&self) -> Vec<&SavedMessage> {
        let mut v: Vec<_> = self.entries.values().filter(|s| s.is_reminder()).collect();
        v.sort_by_key(|s| (s.due_at, s.message_id));
        v
    }

    /// The bookmarks loaded, the newest saved first.
    pub fn bookmarks(&self) -> Vec<&SavedMessage> {
        let mut v: Vec<_> = self.entries.values().filter(|s| !s.is_reminder() && self.bookmark_ids.contains(&s.message_id)).collect();
        v.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then(b.message_id.cmp(&a.message_id)));
        v
    }

    /// The message was deleted: the entry stays, as "could not be found".
    pub fn message_deleted(&mut self, channel: Id, message: Id) {
        if let Some(s) = self.entries.get_mut(&(channel, message)) {
            s.message = None;
        }
    }

    /// The message was edited (MESSAGE_UPDATE's partial message): the saved copy follows.
    pub fn message(&self, channel: Id, message: Id) -> Option<&Message> {
        self.entries.get(&(channel, message)).and_then(|s| s.message.as_deref())
    }

    pub fn message_mut(&mut self, channel: Id, message: Id) -> Option<&mut Message> {
        self.entries.get_mut(&(channel, message)).and_then(|s| s.message.as_deref_mut())
    }

    pub fn message_updated(&mut self, channel: Id, message: Id, d: &Value) {
        if let Some(m) = self.entries.get_mut(&(channel, message)).and_then(|s| s.message.as_mut()) {
            m.apply_partial(d);
        }
    }

    /// When the timer should next look (the soonest reminder due within a
    /// week, as Discord web's timer), and the reminders that are due now:
    /// those turn overdue and are returned for their notification.
    pub fn tick(&mut self, now: DateTime<Utc>) -> (Vec<SavedMessage>, Option<std::time::Duration>) {
        let mut due = Vec::new();
        if let Some((id, at)) = self.timer {
            if at <= now {
                self.timer = None;
                if let Some(s) = self.entries.values().find(|s| s.message_id == id && s.due_at == Some(at)) {
                    self.overdue.insert(id);
                    due.push(s.clone());
                }
            }
        }
        if self.timer.is_none() {
            let week = now + chrono::Duration::days(7);
            self.timer = self.entries.values().filter_map(|s| Some((s.message_id, s.due_at?))).filter(|(_, at)| *at > now && *at <= week).min_by_key(|(id, at)| (*at, *id));
        }
        let wait = self.timer.map(|(_, at)| (at - now).to_std().unwrap_or_default());
        (due, wait)
    }
}

/// A save's or removal's tag: `<prefix><r|b>:<channel>:<message>` (r: a reminder).
pub fn tag(prefix: &str, reminder: bool, channel: Id, message: Id) -> String {
    format!("{prefix}{}:{channel}:{message}", if reminder { 'r' } else { 'b' })
}

/// [`tag`] read back: (reminder, channel, message).
pub fn parse_tag(tag: &str, prefix: &str) -> Option<(bool, Id, Id)> {
    let mut parts = tag.strip_prefix(prefix)?.split(':');
    let reminder = match parts.next()? {
        "r" => true,
        "b" => false,
        _ => return None,
    };
    let channel = Id(parts.next()?.parse().ok()?);
    let message = Id(parts.next()?.parse().ok()?);
    Some((reminder, channel, message))
}

/// Discord's reminder times ("Create Reminder" ▸, "Snooze Reminder"):
/// in 30 minutes, an hour and four hours; 9 AM today (before 9) or
/// tomorrow; and Monday 9 AM: this coming one on a Sunday or a Monday
/// before 9, otherwise next week's.
pub fn reminder_presets(now: chrono::DateTime<chrono::Local>) -> Vec<(&'static str, chrono::DateTime<chrono::Local>)> {
    use chrono::{Datelike, Duration, TimeZone, Timelike};
    let nine = |d: chrono::NaiveDate| d.and_hms_opt(9, 0, 0).and_then(|n| chrono::Local.from_local_datetime(&n).earliest());
    let today = now.date_naive();
    let mut out = vec![("in 30m", now + Duration::minutes(30)), ("in 1h", now + Duration::hours(1)), ("in 4h", now + Duration::hours(4))];
    let morning = if now.hour() < 9 { ("Today at 9:00am", nine(today)) } else { ("Tomorrow at 9:00am", nine(today + Duration::days(1))) };
    if let (label, Some(t)) = morning {
        out.push((label, t));
    }
    let weekday = today.weekday().num_days_from_sunday() as i64;
    let monday = match weekday {
        0 => today + Duration::days(1),
        1 if now.hour() < 9 => today,
        n => today + Duration::days(8 - n),
    };
    if let Some(t) = nine(monday) {
        out.push(("Monday at 9:00am", t));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(channel: u64, message: u64, due: Option<&str>) -> Value {
        json!({ "message": null, "save_data": {
            "channel_id": channel.to_string(), "message_id": message.to_string(), "saved_at": "2026-12-14T04:40:00.000000+00:00",
            "guild_id": 0, "author_id": 0, "notes": "", "due_at": due,
        }})
    }

    #[test]
    fn a_message_is_a_bookmark_or_a_reminder() {
        let mut s = Saved::default();
        s.load(&json!({ "reminders": [entry(1, 2, Some("2099-01-01T09:00:00+00:00"))], "bookmark_ids": ["3"] }));
        assert!(s.is_bookmarked(Id(3)));
        assert!(s.reminder(Id(1), Id(2)).is_some());
        assert_eq!(s.pages, Pages::More);
        // Bookmarking the reminder's message turns it into a bookmark.
        s.upsert(SavedMessage::parse(&entry(1, 2, None)).unwrap());
        assert!(s.is_bookmarked(Id(2)) && s.reminder(Id(1), Id(2)).is_none());
        // And a reminder on a bookmark takes it out of the bookmarks.
        s.upsert(SavedMessage::parse(&entry(1, 3, Some("2099-01-01T09:00:00Z"))).unwrap());
        assert!(!s.is_bookmarked(Id(3)) && s.reminder(Id(1), Id(3)).is_some());
        assert_eq!(s.reminders().len(), 1);
        s.remove(Id(1), Id(3));
        assert_eq!(s.reminders().len(), 0);
        assert_eq!(s.bookmark_ids.len(), 1);
    }

    #[test]
    fn pages_follow_the_saved_at_cursor() {
        let mut s = Saved::default();
        s.load(&json!({ "reminders": [], "bookmark_ids": ["2", "5"] }));
        assert_eq!(s.page_path(), "/users/@me/saved-messages/bookmarks?limit=25");
        // Bookmark 9 was removed meanwhile: it stays out.
        s.page_loaded(&json!({ "results": [entry(1, 2, None), entry(1, 9, None)], "has_more": true }));
        assert_eq!(s.bookmarks().len(), 1);
        assert_eq!(s.pages, Pages::More);
        assert_eq!(s.page_path(), "/users/@me/saved-messages/bookmarks?before=2026-12-14T04%3A40%3A00.000000%2B00%3A00&limit=25");
    }

    #[test]
    fn the_timer_waits_for_the_soonest_reminder_within_a_week() {
        let mut s = Saved::default();
        let now = Utc::now();
        let soon = (now + chrono::Duration::minutes(30)).to_rfc3339();
        let far = (now + chrono::Duration::days(9)).to_rfc3339();
        s.load(&json!({ "reminders": [entry(1, 2, Some(&soon)), entry(1, 3, Some(&far))], "bookmark_ids": [] }));
        let (due, wait) = s.tick(now);
        assert!(due.is_empty());
        let wait = wait.unwrap().as_secs();
        assert!((1790..=1800).contains(&wait), "{wait}");
        let (due, _) = s.tick(now + chrono::Duration::minutes(31));
        assert_eq!(due.len(), 1);
        assert_eq!(s.overdue_count(), 1);
    }

    #[test]
    fn tags_carry_their_ids() {
        let t = tag(PUT_TAG, true, Id(12), Id(34));
        assert_eq!(parse_tag(&t, PUT_TAG), Some((true, Id(12), Id(34))));
        assert_eq!(parse_tag(&t, DELETE_TAG), None);
        assert_eq!(parse_tag("saved:put:x", PUT_TAG), None);
    }

    #[test]
    fn reminder_presets_follow_discord() {
        use chrono::TimeZone;
        let at = |y, m, d, h, min| chrono::Local.with_ymd_and_hms(y, m, d, h, min, 0).unwrap();
        // Monday 2026-12-14 at 4:56: today at 9, and today counts as "Monday".
        let p = reminder_presets(at(2026, 12, 14, 4, 56));
        assert_eq!(p[3], ("Today at 9:00am", at(2026, 12, 14, 9, 0)));
        assert_eq!(p[4], ("Monday at 9:00am", at(2026, 12, 14, 9, 0)));
        // Monday afternoon: tomorrow, and next week's Monday.
        let p = reminder_presets(at(2026, 12, 14, 15, 0));
        assert_eq!(p[3], ("Tomorrow at 9:00am", at(2026, 12, 15, 9, 0)));
        assert_eq!(p[4], ("Monday at 9:00am", at(2026, 12, 21, 9, 0)));
        // Sunday evening: tomorrow is Monday.
        let p = reminder_presets(at(2026, 12, 20, 20, 0));
        assert_eq!(p[4], ("Monday at 9:00am", at(2026, 12, 21, 9, 0)));
        assert_eq!(p[0].0, "in 30m");
    }
}
