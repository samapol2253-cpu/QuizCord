//! Discord's sensitive content filters: which pictures and videos get covered.
//!
//! Discord's scanner flags media as mature sexual ("explicit") or graphic
//! ("gore"). Settings → Messaging Permissions → Content Filters says, for
//! each of the two and each place (server channels, DMs from friends, DMs
//! from others), whether to show, blur or block it; blur and block both
//! cover it here (Discord's servers hold blocked media back themselves).
//! Media the scanner hasn't looked at yet is covered too, while Discord
//! web asks for a scan and waits up to 3 s for the answer; then it shows.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use discord::model::{Attachment, Embed, Id, Message, UnfurledMedia};
use serde_json::Value;

/// The harms, as bits of a mask.
pub const EXPLICIT: u8 = 1;
pub const GORE: u8 = 2;

/// The levels as Discord's settings store them.
pub const SHOW: u64 = 1;
pub const BLUR: u64 = 2;
pub const BLOCK: u64 = 3;

/// Where a message is, as the filters tell places apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Server = 0,
    FriendDm = 1,
    OtherDm = 2,
}

impl Place {
    /// In the order Discord's settings list them.
    pub const ALL: [Place; 3] = [Place::FriendDm, Place::OtherDm, Place::Server];

    /// Its field in Discord's ExplicitContentSettings / GoreContentSettings.
    pub fn field(self) -> u64 {
        match self {
            Place::Server => 1,
            Place::FriendDm => 2,
            Place::OtherDm => 3,
        }
    }
}

/// The settings section (in text_and_images) for a harm.
pub fn section(harm: u8) -> u64 {
    if harm == GORE {
        32
    } else {
        29
    }
}

/// What Discord knows of your age, which decides the defaults and what may
/// be shown (from READY).
#[derive(Clone, Copy, Debug)]
pub struct Age {
    /// `user.nsfw_allowed`: false for anyone not known to be an adult (and
    /// while it is unknown: the saved READY leaves it out).
    pub nsfw_allowed: bool,
    /// `user.age_verification_status`: 1 unverified, 2 verified teen,
    /// 3 verified adult, 4 inferred adult, 5 inferred teen.
    pub status: u8,
    /// Your region turns the filters on for everyone not verified as an
    /// adult (`regional_feature_config.teen_by_default_settings`).
    pub teen_default: bool,
    /// Your region only lets those in the adult age group show sensitive
    /// media (`regional_feature_config.age_gated_features`).
    pub show_gated: bool,
    /// The scanner version results must have (`explicit_content_scan_version`,
    /// at most 4 as Discord's client takes it).
    pub scan_version: i64,
}

impl Default for Age {
    fn default() -> Self {
        Age { nsfw_allowed: false, status: 0, teen_default: false, show_gated: false, scan_version: 4 }
    }
}

impl Age {
    pub fn from_ready(d: &Value) -> Self {
        let user = &d["user"];
        let region = &d["regional_feature_config"];
        Age {
            // (Discord takes a null as allowed: only `false` restricts.)
            nsfw_allowed: match user.get("nsfw_allowed") {
                Some(Value::Bool(b)) => *b,
                Some(Value::Null) => true,
                _ => false,
            },
            status: user["age_verification_status"].as_u64().unwrap_or(0).min(255) as u8,
            teen_default: region["teen_by_default_settings"].as_u64().unwrap_or(0) & 1 != 0,
            show_gated: region["age_gated_features"].as_u64().unwrap_or(0) & 2 != 0,
            scan_version: d["explicit_content_scan_version"].as_i64().unwrap_or(4).min(4),
        }
    }

    pub fn verified_adult(&self) -> bool {
        matches!(self.status, 3 | 4)
    }

    /// Discord gives teens no way to show covered media at all.
    pub fn verified_teen(&self) -> bool {
        matches!(self.status, 2 | 5)
    }

    /// Showing covered media needs the adult age group, which RustCord
    /// can't confirm (Discord's age check runs on its site).
    pub fn show_locked(&self) -> bool {
        self.show_gated && !self.verified_adult()
    }

    /// May Show be picked in the settings at all?
    pub fn may_show(&self) -> bool {
        self.nsfw_allowed && !self.verified_teen()
    }
}

/// The level for `harm` in `place`: the one you chose, else Discord's
/// default. `stored`: the setting (None or 0 when never set); `filter`: the
/// older "explicit content filter" (0 off, 1 non-friends, 2 everyone; None
/// when never set), which the defaults still follow.
pub fn level(harm: u8, place: Place, stored: Option<u64>, filter: Option<u64>, age: &Age) -> u64 {
    if let Some(v @ 1..=3) = stored {
        return v;
    }
    if age.teen_default && !age.verified_adult() {
        return if place == Place::OtherDm { BLOCK } else { BLUR };
    }
    let restricted = !age.nsfw_allowed;
    if harm == GORE {
        return match place {
            Place::OtherDm => BLOCK,
            _ if restricted => BLUR,
            _ => SHOW,
        };
    }
    let filter = filter.unwrap_or(1).min(2) as usize;
    match place {
        Place::Server if restricted => BLUR,
        Place::Server => SHOW,
        Place::FriendDm => (if restricted { [BLUR, BLUR, BLOCK] } else { [SHOW, SHOW, BLOCK] })[filter],
        Place::OtherDm => (if restricted { [BLUR, BLOCK, BLOCK] } else { [SHOW, BLOCK, BLOCK] })[filter],
    }
}

/// The harms covered in each place (indexed by `Place as usize`).
/// `read`: a setting by its path (see `settings_proto`).
pub fn masks(read: impl Fn(&[u64]) -> Option<u64>, age: &Age) -> [u8; 3] {
    let filter = read(&[6, 19]);
    let mut out = [0u8; 3];
    for place in Place::ALL {
        for harm in [EXPLICIT, GORE] {
            if level(harm, place, read(&[6, section(harm), place.field()]), filter, age) != SHOW {
                out[place as usize] |= harm;
            }
        }
    }
    out
}

/// What the scanner said about a piece of media.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scan {
    Clear,
    Flagged,
    /// Not scanned (or by an older scanner) yet: covered without a way to
    /// show it until the answer comes.
    Pending,
}

/// The flag bits for each harm: attachments' and embeds' own, and the
/// `content_scan_metadata` of components' media.
const MEDIA_FLAGS: [(u8, u64); 2] = [(EXPLICIT, 1 << 4), (GORE, 1 << 6)];
const COMPONENT_FLAGS: [(u8, u64); 2] = [(EXPLICIT, 1), (GORE, 2)];

fn flagged(flags: u64, bits: &[(u8, u64)], mask: u8) -> bool {
    bits.iter().any(|&(harm, bit)| mask & harm != 0 && flags & bit != 0)
}

/// Discord's check: -1 means RustCord stopped waiting; any other version
/// older than the scanner's counts only where graphic media is filtered.
fn pending(version: Option<i64>, mask: u8, valid: i64) -> bool {
    match version {
        Some(-1) => false,
        None => true,
        Some(v) => mask & GORE != 0 && v < valid,
    }
}

fn visual(a: &Attachment) -> bool {
    a.is_image() || crate::video_player::is_video(&a.filename, a.content_type.as_deref())
}

pub fn attachment(a: &Attachment, mask: u8, valid: i64) -> Scan {
    if mask == 0 || !visual(a) {
        Scan::Clear
    } else if flagged(a.flags, &MEDIA_FLAGS, mask) {
        Scan::Flagged
    } else if pending(a.content_scan_version, mask, valid) {
        Scan::Pending
    } else {
        Scan::Clear
    }
}

/// An embed's media (its picture, thumbnail and video together). `bot`: the
/// message is a bot's, whose embeds Discord never waits for.
pub fn embed(e: &Embed, bot: bool, mask: u8, valid: i64) -> Scan {
    let media = [e.image.as_ref(), e.thumbnail.as_ref(), e.video.as_ref()];
    if mask == 0 || media.iter().all(Option::is_none) {
        return Scan::Clear;
    }
    if flagged(e.flags, &MEDIA_FLAGS, mask) {
        return Scan::Flagged;
    }
    // (Media Discord couldn't size is never waited for either.)
    let sized = media.iter().flatten().any(|m| m.width.unwrap_or(0) > 0 || m.height.unwrap_or(0) > 0);
    if !bot && sized && pending(e.content_scan_version, mask, valid) {
        Scan::Pending
    } else {
        Scan::Clear
    }
}

/// A component's picture (a thumbnail, a gallery item): only its flags count.
pub fn component(media: &UnfurledMedia, mask: u8) -> Scan {
    match &media.content_scan_metadata {
        Some(s) if flagged(s.flags, &COMPONENT_FLAGS, mask) => Scan::Flagged,
        _ => Scan::Clear,
    }
}

/// Is any of the message's media waiting for the scanner?
pub fn message_pending(m: &Message, mask: u8, valid: i64) -> bool {
    let waits = |a: &Attachment| attachment(a, mask, valid) == Scan::Pending;
    mask != 0 && (m.attachments.iter().any(waits) || m.embeds.iter().any(|e| embed(e, m.author.bot, mask, valid) == Scan::Pending) || m.message_snapshots.iter().any(|s| s.message.attachments.iter().any(waits)))
}

/// No answer came: show what was waiting (Discord web marks it all -1).
pub fn give_up(m: &mut Message) {
    let snapshots = m.message_snapshots.iter_mut().flat_map(|s| s.message.attachments.iter_mut());
    for a in m.attachments.iter_mut().chain(snapshots) {
        a.content_scan_version = Some(-1);
    }
    for e in &mut m.embeds {
        e.content_scan_version = Some(-1);
    }
}

/// How long Discord web waits for a scan before showing the media.
pub const SCAN_WAIT: Duration = Duration::from_secs(3);

/// How often one message is asked about at most (again after an edit that
/// left it waiting); then its media just shows.
const MAX_ASKS: u8 = 2;

/// A scan to ask Discord for.
#[derive(Debug, PartialEq, Eq)]
pub enum ScanRequest {
    /// `PATCH /channels/{channel}/explicit-media`.
    Channel(Id, Vec<Id>),
    /// `PATCH /messages/explicit-media`: messages of several channels (the
    /// first messages of forum posts).
    Batch(Vec<(Id, Id)>),
}

impl ScanRequest {
    pub fn path_and_body(&self) -> (String, Value) {
        match self {
            ScanRequest::Channel(c, ids) => (format!("/channels/{c}/explicit-media"), serde_json::json!({ "message_ids": ids.iter().map(|i| i.to_string()).collect::<Vec<_>>() })),
            ScanRequest::Batch(all) => (
                "/messages/explicit-media".to_string(),
                serde_json::json!({ "messages": all.iter().map(|(c, m)| serde_json::json!({ "channel_id": c.to_string(), "message_id": m.to_string() })).collect::<Vec<_>>() }),
            ),
        }
    }
}

/// The messages RustCord asked Discord to scan, as Discord web does: each
/// once, the answer awaited for [`SCAN_WAIT`].
#[derive(Default)]
pub struct Scans {
    /// Message → (its channel, when to stop waiting).
    waiting: HashMap<Id, (Id, Instant)>,
    /// To ask about: (channel, message, when, in a batch).
    queued: Vec<(Id, Id, Instant, bool)>,
    /// How often each message was asked about.
    asked: HashMap<Id, u8>,
}

impl Scans {
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub fn clear(&mut self) {
        self.waiting.clear();
        self.queued.clear();
        self.asked.clear();
    }

    pub fn waiting_for(&self, message: Id) -> bool {
        self.waiting.contains_key(&message)
    }

    /// Ask about `message` after `delay` (unless it is being asked about).
    /// False when it was asked about too often: show its media instead.
    pub fn ask(&mut self, channel: Id, message: Id, delay: Duration, batch: bool, now: Instant) -> bool {
        if self.waiting.contains_key(&message) {
            return true;
        }
        let asked = self.asked.entry(message).or_default();
        if *asked >= MAX_ASKS {
            return false;
        }
        *asked += 1;
        let at = now + delay;
        self.waiting.insert(message, (channel, at + SCAN_WAIT));
        self.queued.push((channel, message, at, batch));
        true
    }

    /// The answer came (the message's media isn't waiting any more).
    pub fn answered(&mut self, message: Id) {
        self.waiting.remove(&message);
        self.queued.retain(|q| q.1 != message);
    }

    /// The requests due by `now`: one per channel, and one for the batch.
    /// `still(channel, message)`: the message is there and still waiting
    /// (what was deleted or answered meanwhile isn't asked about). The wait
    /// for an answer starts as the request goes.
    pub fn due(&mut self, now: Instant, mut still: impl FnMut(Id, Id) -> bool) -> Vec<ScanRequest> {
        if !self.queued.iter().any(|q| q.2 <= now) {
            return Vec::new();
        }
        let mut channels: Vec<(Id, Vec<Id>)> = Vec::new();
        let mut batch = Vec::new();
        self.queued.retain(|&(c, m, at, batched)| {
            if at > now {
                return true;
            }
            if !still(c, m) {
                self.waiting.remove(&m);
                return false;
            }
            if let Some(w) = self.waiting.get_mut(&m) {
                w.1 = now + SCAN_WAIT;
            }
            if batched {
                batch.push((c, m));
            } else if let Some(slot) = channels.iter_mut().find(|(ch, _)| *ch == c) {
                slot.1.push(m);
            } else {
                channels.push((c, vec![m]));
            }
            false
        });
        let mut out: Vec<ScanRequest> = channels.into_iter().map(|(c, ids)| ScanRequest::Channel(c, ids)).collect();
        if !batch.is_empty() {
            out.push(ScanRequest::Batch(batch));
        }
        out
    }

    /// The messages waited for long enough: (channel, message).
    pub fn expired(&mut self, now: Instant) -> Vec<(Id, Id)> {
        let mut out = Vec::new();
        self.waiting.retain(|&m, &mut (c, until)| {
            let over = until <= now;
            if over {
                out.push((c, m));
            }
            !over
        });
        out
    }

    /// When something is next due.
    pub fn next(&self) -> Option<Instant> {
        self.queued.iter().map(|q| q.2).chain(self.waiting.values().map(|w| w.1)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adult() -> Age {
        Age { nsfw_allowed: true, status: 3, ..Age::default() }
    }

    #[test]
    fn defaults_follow_discord() {
        let teen = Age { teen_default: true, status: 1, ..Age::default() };
        assert_eq!(level(EXPLICIT, Place::OtherDm, None, None, &teen), BLOCK);
        assert_eq!(level(EXPLICIT, Place::Server, None, None, &teen), BLUR);
        assert_eq!(level(GORE, Place::FriendDm, None, None, &teen), BLUR);
        // A verified adult in such a region gets the adult defaults.
        let region_adult = Age { teen_default: true, ..adult() };
        assert_eq!(level(EXPLICIT, Place::Server, None, None, &region_adult), SHOW);

        let restricted = Age::default();
        assert_eq!(level(EXPLICIT, Place::Server, None, None, &restricted), BLUR);
        assert_eq!(level(EXPLICIT, Place::FriendDm, None, None, &restricted), BLUR);
        assert_eq!(level(EXPLICIT, Place::OtherDm, None, None, &restricted), BLOCK);
        assert_eq!(level(EXPLICIT, Place::OtherDm, None, Some(0), &restricted), BLUR);
        assert_eq!(level(EXPLICIT, Place::FriendDm, None, Some(2), &restricted), BLOCK);
        assert_eq!(level(GORE, Place::Server, None, None, &restricted), BLUR);

        let a = adult();
        assert_eq!(level(EXPLICIT, Place::Server, None, None, &a), SHOW);
        assert_eq!(level(EXPLICIT, Place::FriendDm, None, None, &a), SHOW);
        assert_eq!(level(EXPLICIT, Place::OtherDm, None, None, &a), BLOCK);
        assert_eq!(level(EXPLICIT, Place::OtherDm, None, Some(0), &a), SHOW);
        assert_eq!(level(GORE, Place::OtherDm, None, Some(0), &a), BLOCK);
        assert_eq!(level(GORE, Place::FriendDm, None, None, &a), SHOW);
        // A choice wins; 0 means never chosen.
        assert_eq!(level(GORE, Place::OtherDm, Some(1), None, &a), SHOW);
        assert_eq!(level(EXPLICIT, Place::Server, Some(0), None, &restricted), BLUR);
    }

    #[test]
    fn masks_cover_what_is_not_shown() {
        let a = adult();
        let m = masks(|_| None, &a);
        assert_eq!(m[Place::Server as usize], 0);
        assert_eq!(m[Place::FriendDm as usize], 0);
        assert_eq!(m[Place::OtherDm as usize], EXPLICIT | GORE);
        let m = masks(|p| (p == [6, 32, 1]).then_some(BLUR), &a);
        assert_eq!(m[Place::Server as usize], GORE);
    }

    #[test]
    fn scans() {
        let pic = |flags: u64, version: Option<i64>| Attachment { filename: "a.png".into(), content_type: Some("image/png".into()), width: Some(10), height: Some(10), flags, content_scan_version: version, ..Default::default() };
        assert_eq!(attachment(&pic(16, Some(4)), EXPLICIT, 4), Scan::Flagged);
        assert_eq!(attachment(&pic(16, Some(4)), GORE, 4), Scan::Clear);
        assert_eq!(attachment(&pic(64, Some(4)), GORE, 4), Scan::Flagged);
        assert_eq!(attachment(&pic(16, Some(4)), 0, 4), Scan::Clear);
        assert_eq!(attachment(&pic(0, None), EXPLICIT, 4), Scan::Pending);
        assert_eq!(attachment(&pic(0, Some(-1)), EXPLICIT, 4), Scan::Clear);
        // An older scan only counts as waiting where gore is filtered.
        assert_eq!(attachment(&pic(0, Some(3)), EXPLICIT, 4), Scan::Clear);
        assert_eq!(attachment(&pic(0, Some(3)), GORE, 4), Scan::Pending);
        let file = Attachment { filename: "a.txt".into(), flags: 16, ..Default::default() };
        assert_eq!(attachment(&file, EXPLICIT, 4), Scan::Clear);
    }

    #[test]
    fn requests_are_grouped_and_expire() {
        let now = Instant::now();
        let mut s = Scans::default();
        s.ask(Id(1), Id(10), Duration::ZERO, false, now);
        s.ask(Id(1), Id(11), Duration::ZERO, false, now);
        s.ask(Id(1), Id(10), Duration::ZERO, false, now);
        s.ask(Id(2), Id(20), Duration::from_millis(500), false, now);
        s.ask(Id(3), Id(30), Duration::ZERO, true, now);
        s.ask(Id(4), Id(40), Duration::ZERO, false, now);
        // (40 was deleted before its turn.)
        assert_eq!(s.due(now, |_, m| m != Id(40)), vec![ScanRequest::Channel(Id(1), vec![Id(10), Id(11)]), ScanRequest::Batch(vec![(Id(3), Id(30))])]);
        assert!(!s.waiting_for(Id(40)));
        assert!(s.due(now, |_, _| true).is_empty());
        // The wait starts when the request goes, however late that is.
        let late = now + Duration::from_secs(1);
        assert_eq!(s.due(late, |_, _| true), vec![ScanRequest::Channel(Id(2), vec![Id(20)])]);
        s.answered(Id(11));
        let mut gone = s.expired(now + SCAN_WAIT);
        gone.sort();
        assert_eq!(gone, vec![(Id(1), Id(10)), (Id(3), Id(30))]);
        assert!(s.expired(now + SCAN_WAIT + Duration::from_millis(500)).is_empty());
        assert_eq!(s.expired(late + SCAN_WAIT), vec![(Id(2), Id(20))]);
        assert!(s.is_empty() && s.next().is_none());
        // Asked about twice at most.
        assert!(s.ask(Id(1), Id(10), Duration::ZERO, false, now));
        s.answered(Id(10));
        assert!(!s.ask(Id(1), Id(10), Duration::ZERO, false, now));
    }
}
