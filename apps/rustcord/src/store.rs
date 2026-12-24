//! In-memory client state: guilds, channels, bounded message caches,
//! permissions and typing indicators.

use discord::model::{
    channel_kind, permissions, Activity, Channel, DisplayNameStyle, Guild, Id, Message, Presence, Reaction, ReactionEmoji,
    Relationship, Role, User,
};
use discord::settings_proto::{CustomStatus, Folder};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub const MAX_MESSAGES_PER_CHANNEL: usize = 300;
/// How far past [`MAX_MESSAGES_PER_CHANNEL`] a channel you left may be
/// before it is trimmed back (see `Store::compact_unviewed`).
const COMPACT_SLACK: usize = 100;
/// A channel no pane has drawn for this long counts as left.
const UNVIEWED: Duration = Duration::from_secs(10);

/// A page of messages (any order) merged into a sorted list in one pass:
/// one inserted at a time, an older page moved the whole list along for
/// each of its 50 messages. A message both have is the page's copy with
/// the list's local plugin state (MessageLogger history) kept.
fn merge_page(list: Vec<Message>, mut page: Vec<Message>) -> Vec<Message> {
    page.sort_unstable_by_key(|m| m.id);
    page.dedup_by_key(|m| m.id);
    // Most pages are older than everything loaded, or the first.
    if list.first().is_none_or(|first| page.last().is_some_and(|last| last.id < first.id)) {
        page.extend(list);
        return page;
    }
    let mut out = Vec::with_capacity(list.len() + page.len());
    let (mut old, mut new) = (list.into_iter().peekable(), page.into_iter().peekable());
    loop {
        match (old.peek(), new.peek()) {
            (Some(a), Some(b)) if a.id < b.id => out.extend(old.next()),
            (Some(a), Some(b)) if a.id == b.id => {
                let meta = old.next().map(|m| m.meta).unwrap_or_default();
                out.extend(new.next().map(|mut m| {
                    m.meta = meta;
                    m
                }));
            }
            (_, Some(_)) => out.extend(new.next()),
            (Some(_), None) => out.extend(old.next()),
            (None, None) => return out,
        }
    }
}

/// A message only RustCord holds (unsent, failed, or kept by MessageLogger
/// after a delete or edit): never dropped from memory to save room.
fn keep_message(m: &Message) -> bool {
    m.meta.pending || m.meta.failed || m.meta.deleted || !m.meta.edit_history.is_empty()
}

/// The first possible message id of today (local midnight): messages from
/// today are never trimmed from memory, and opening a channel loads back
/// at least to here.
pub fn today_start_id() -> Id {
    use chrono::TimeZone;
    let today = chrono::Local::now().date_naive();
    let midnight = today.and_hms_opt(0, 0, 0).and_then(|t| chrono::Local.from_local_datetime(&t).earliest());
    Id::from_timestamp_ms(midnight.map_or(0, |m| m.timestamp_millis().max(0) as u64))
}
/// Channels whose messages stay in memory at once (least recently viewed
/// go first; their newest page is still on disk, see `cache`).
pub const MAX_LOADED_CHANNELS: usize = 40;
const TYPING_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct ChannelMessages {
    /// Sorted oldest → newest.
    pub list: Vec<Message>,
    pub loaded: bool,
    pub loading: bool,
    pub has_more: bool,
    /// Loaded before a reconnect; refetch the latest page when viewed.
    pub stale: bool,
    /// Showing the page cached on disk until the fresh one arrives.
    pub from_cache: bool,
    pub error: Option<String>,
    /// Last time the channel was opened (or prefetched).
    pub viewed: Option<Instant>,
    /// The list stops short of the newest message: a jump far back (a
    /// search hit, a pin, an old reply), Discord web's `hasMoreAfter`. Newer
    /// pages load as you scroll down, live messages aren't added meanwhile
    /// (Discord web's aren't either), and Jump To Present goes back.
    pub newer: bool,
    /// The newest messages from before such a jump, for Jump To Present
    /// while nothing has arrived since (Discord web's cached present).
    pub present: Vec<Message>,
}

/// Messages a history page asks for, as Discord web asks: the newest, older
/// or newer than one, or around one (a jump).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Latest,
    Before(Id),
    After(Id),
    Around(Id),
}

/// How many messages Discord web asks for around a jump's target.
pub const JUMP_PAGE: usize = 30;
/// How many it asks for in every other page.
pub const PAGE: usize = 50;

pub struct GuildState {
    pub guild: Guild,
    pub channels: Vec<Id>,
}

/// A server's scheduled event, kept up to date from the gateway the way
/// Discord web keeps it (READY / GUILD_CREATE, then GUILD_SCHEDULED_EVENT_*).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScheduledEvent {
    pub id: Id,
    pub channel_id: Option<Id>,
    pub creator_id: Option<Id>,
    pub name: String,
    pub description: String,
    pub start: Option<chrono::DateTime<chrono::Utc>>,
    pub end: Option<chrono::DateTime<chrono::Utc>>,
    /// 1 scheduled, 2 happening now (ended and canceled ones aren't kept).
    pub status: u8,
    /// 1 stage, 2 voice, 3 somewhere else.
    pub entity_type: u8,
    /// Where an event somewhere else is.
    pub location: String,
    /// The cover's hash.
    pub image: Option<String>,
    /// How it repeats (Discord's `recurrence_rule`), if it does.
    pub recurrence: Option<Value>,
}

impl ScheduledEvent {
    /// The event and its server, from Discord's object.
    fn parse(v: &Value) -> Option<(Id, ScheduledEvent)> {
        let time = |k: &str| v[k].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|t| t.to_utc());
        let event = ScheduledEvent {
            id: Id::from_value(&v["id"])?,
            channel_id: Id::from_value(&v["channel_id"]),
            creator_id: Id::from_value(&v["creator_id"]),
            name: v["name"].as_str().unwrap_or_default().to_string(),
            description: v["description"].as_str().unwrap_or_default().to_string(),
            start: time("scheduled_start_time"),
            end: time("scheduled_end_time"),
            status: v["status"].as_u64().unwrap_or(1) as u8,
            entity_type: v["entity_type"].as_u64().unwrap_or(0) as u8,
            location: v["entity_metadata"]["location"].as_str().unwrap_or_default().to_string(),
            image: v["image"].as_str().map(String::from),
            recurrence: v["recurrence_rule"].is_object().then(|| v["recurrence_rule"].clone()),
        };
        Some((Id::from_value(&v["guild_id"])?, event))
    }

    pub fn live(&self) -> bool {
        self.status == 2
    }
}

pub enum ChannelRow {
    Category { id: Id, name: String },
    /// Discord's "Pinned Channels" header, above the channels you pinned
    /// to the top ("Pin Channel to Top"); they leave their category for it.
    Pinned,
    Channel { id: Id, name: String, kind: u8, parent: Option<Id> },
    /// A thread you've joined, under its channel. `category`: the channel's
    /// category (rows fold away with it); `last`: the channel's last thread.
    Thread { id: Id, name: String, category: Option<Id>, last: bool },
}

pub struct Typist {
    pub user: Id,
    pub name: String,
    pub since: Instant,
}

/// One row of a server's member list (Discord's lazy member list).
#[derive(Clone, Debug)]
pub enum ListItem {
    /// A role group ("online"/"offline" or a role id) and how many are in it.
    Group { id: String, count: u32 },
    Member {
        user: User,
        nick: Option<String>,
        roles: Vec<Id>,
        styles: Option<DisplayNameStyle>,
        presence: Presence,
        /// When they started boosting the server (ISO 8601), if they do.
        boosting_since: Option<String>,
    },
}

#[derive(Clone, Debug, Default)]
pub struct MemberList {
    pub items: Vec<Option<ListItem>>,
    pub member_count: u32,
    pub online_count: u32,
    /// Group sizes ("online", "offline", role ids). Discord sends these in
    /// the update's `groups`; the group rows themselves don't carry them.
    pub group_counts: HashMap<String, u32>,
}

/// What RustCord knows of someone's membership in a server (for name colours,
/// nicknames and role icons in chat).
#[derive(Clone, Debug, Default)]
pub struct MemberInfo {
    pub nick: Option<String>,
    pub roles: Vec<Id>,
    /// The display name style they set for this server.
    pub styles: Option<DisplayNameStyle>,
}

/// A member object's own display name style (`display_name_styles`).
fn member_styles(member: &Value) -> Option<DisplayNameStyle> {
    DisplayNameStyle::deserialize(&member["display_name_styles"]).ok()
}

fn parse_list_item(v: &Value) -> Option<ListItem> {
    if let Some(g) = v.get("group") {
        return Some(ListItem::Group {
            id: g["id"].as_str().map(String::from).or_else(|| Id::from_value(&g["id"]).map(|i| i.to_string()))?,
            count: g["count"].as_u64().unwrap_or(0) as u32,
        });
    }
    let m = v.get("member")?;
    let user = User::deserialize(&m["user"]).ok()?;
    let presence = m.get("presence").and_then(parse_presence).map(|(_, p)| p).unwrap_or_default();
    Some(ListItem::Member {
        user,
        nick: m["nick"].as_str().map(String::from),
        roles: ids(&m["roles"]),
        styles: member_styles(m),
        presence,
        boosting_since: m["premium_since"].as_str().map(String::from),
    })
}

/// A member list row's member, as the shared member cache keeps them.
fn list_member(item: &Option<ListItem>) -> Option<(Id, MemberInfo)> {
    match item {
        Some(ListItem::Member { user, nick, roles, styles, .. }) => Some((user.id, MemberInfo { nick: nick.clone(), roles: roles.clone(), styles: styles.clone() })),
        _ => None,
    }
}

/// Discord's member list id for a channel: "everyone" when @everyone can see
/// it, else a murmur3 hash of the view-channel overwrites. Ported from Serein
/// (crates/model/src/permissions.rs, MIT OR Apache-2.0), which follows
/// discord.py-self.
pub fn member_list_id(everyone: u64, overwrites: &[discord::model::PermissionOverwrite]) -> String {
    let view = permissions::VIEW_CHANNEL;
    if everyone & view != 0 && !overwrites.iter().any(|o| o.deny_bits() & view != 0) {
        return "everyone".into();
    }
    let mut entries: Vec<String> = overwrites
        .iter()
        .filter_map(|o| {
            if o.allow_bits() & view != 0 {
                Some(format!("allow:{}", o.id))
            } else if o.deny_bits() & view != 0 {
                Some(format!("deny:{}", o.id))
            } else {
                None
            }
        })
        .collect();
    entries.sort();
    murmur3(entries.join(",").as_bytes()).to_string()
}

/// murmur3 (x86, 32-bit, seed 0), as Discord hashes member list ids and
/// experiment names.
pub fn murmur3(bytes: &[u8]) -> u32 {
    let mix = |n: u32| n.wrapping_mul(0xcc9e2d51).rotate_left(15).wrapping_mul(0x1b873593);
    let mut hash = 0u32;
    let chunks = bytes.chunks_exact(4);
    let remainder = chunks.remainder();
    for part in chunks {
        hash ^= mix(u32::from_le_bytes([part[0], part[1], part[2], part[3]]));
        hash = hash.rotate_left(13).wrapping_mul(5).wrapping_add(0xe6546b64);
    }
    let tail = remainder.iter().enumerate().fold(0u32, |n, (i, b)| n | (u32::from(*b) << (i * 8)));
    if !remainder.is_empty() {
        hash ^= mix(tail);
    }
    hash ^= bytes.len() as u32;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x85ebca6b);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(0xc2b2ae35);
    hash ^ (hash >> 16)
}

/// Where you've read up to in a channel, and unread mentions.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReadState {
    pub last_read: Option<Id>,
    pub mentions: u32,
}

/// A server's notification settings beyond the level and mute.
#[derive(Clone, Debug)]
pub struct GuildNotify {
    pub suppress_everyone: bool,
    pub suppress_roles: bool,
    /// Highlights: 0 Discord's default, 1 off, 2 on.
    pub highlights: u8,
    /// "Mute New Events".
    pub mute_events: bool,
    pub mobile_push: bool,
    pub flags: u64,
    /// When a timed server mute ends (ISO 8601).
    pub mute_until: Option<String>,
}

/// One server's notification settings as RustCord shows them, kept while a
/// change is on its way so it can be put back if Discord refuses it.
#[derive(Clone, Debug)]
pub struct NotifySnapshot {
    guild: Id,
    muted: bool,
    hide_muted: bool,
    level: Option<u8>,
    notify: Option<GuildNotify>,
    /// Each of its channels: (channel, flags, muted, mute end, level).
    channels: Vec<(Id, Option<u64>, bool, Option<String>, Option<u8>)>,
}

impl Default for GuildNotify {
    /// Discord's defaults for a server you never changed anything in.
    fn default() -> Self {
        Self { suppress_everyone: false, suppress_roles: false, highlights: 0, mute_events: false, mobile_push: true, flags: 0, mute_until: None }
    }
}

impl GuildNotify {
    /// Server flag: only opted-in channels show ("Show All Channels" off).
    pub const OPT_IN_CHANNELS_ON: u64 = 1 << 14;
    /// Channel override flag: this channel (or category) is opted in.
    pub const CHANNEL_OPT_IN: u64 = 1 << 12;
}

/// Someone Discord suggests you add (Friends → Suggestions).
#[derive(Clone)]
pub struct FriendSuggestion {
    pub user: User,
    /// The first reason's name: what you call them (a contact's name), if any.
    pub name: Option<String>,
}

#[derive(Default)]
pub struct Store {
    /// The frame being drawn (0: not drawing, as in tests): what is worked
    /// out once a frame is kept for that frame only. (Something changed
    /// during the frame shows from the next one.)
    pub frame: u64,
    dm_memo: std::cell::RefCell<Option<(u64, Vec<Id>)>>,
    pub me: Option<User>,
    /// Rencord's ShowHiddenChannels is on: channels you can't see stay in
    /// the channel list, locked.
    pub show_hidden: bool,
    /// Gateway session (button / select interactions need it).
    pub session_id: Option<String>,
    pub guild_order: Vec<Id>,
    pub guilds: HashMap<Id, GuildState>,
    /// Goes up whenever a server's emoji list is replaced (a renamed emoji
    /// or one that stopped being available counts the same), so the emoji
    /// picker knows to look again.
    pub emoji_rev: u64,
    pub channels: HashMap<Id, Channel>,
    pub messages: HashMap<Id, ChannelMessages>,
    /// Your own role ids per guild, for permission checks.
    pub my_roles: HashMap<Id, Vec<Id>>,
    /// "View Server As Role": (server, role) while previewing. Permissions
    /// there are worked out as for someone holding only that role.
    pub view_as: Option<(Id, Id)>,
    /// Servers you're in only as a lurker (Discover's preview mode). As in
    /// Discord's client, there you may only see channels and read history.
    pub lurking: HashSet<Id>,
    /// Servers Discord says are down for now (their channels aren't known).
    pub unavailable_guilds: HashSet<Id>,
    pub users: HashMap<Id, User>,
    pub typing: HashMap<Id, Vec<Typist>>,
    pub read_states: HashMap<Id, ReadState>,
    pub muted_guilds: HashSet<Id>,
    pub muted_channels: HashSet<Id>,
    /// When a timed channel mute ends (RFC 3339), for "Muted until …".
    pub channel_mute_until: HashMap<Id, String>,
    /// Threads you are a member of (Discord lists these under their channel).
    pub joined_threads: HashSet<Id>,
    /// Your thread membership settings (Discord keeps them on the member,
    /// not in the server's settings): its notification flags (2 all, 4
    /// @mentions, 8 nothing) and a mute, with when it ends.
    pub thread_flags: HashMap<Id, u64>,
    pub thread_mutes: HashMap<Id, Option<String>>,
    /// DMs pinned to the top of the list. Discord keeps this as the FAVORITED flag
    /// (2048) of the DM's channel override in the private ("@me") notification settings.
    pub pinned_dms: HashSet<Id>,
    /// Those overrides' flags, so pinning changes one bit and keeps the rest.
    pub dm_flags: HashMap<Id, u64>,
    /// Servers where muted channels are hidden from the list.
    pub hide_muted: HashSet<Id>,
    /// Notification level per server: 0 all, 1 @mentions, 2 nothing.
    pub notify_level: HashMap<Id, u8>,
    /// Each server's default notification level (0 all, 1 only @mentions).
    pub default_notify: HashMap<Id, u8>,
    /// Per-channel notification overrides (0 all, 1 @mentions, 2 nothing; absent = category / server default).
    pub channel_notify: HashMap<Id, u8>,
    /// The rest of each server's notification settings (the server menus' toggles).
    pub guild_notify: HashMap<Id, GuildNotify>,
    /// Flags of each server channel's notification override (opted in, favourited…).
    pub channel_flags: HashMap<Id, u64>,
    pub presences: HashMap<Id, Presence>,
    pub relationships: HashMap<Id, Relationship>,
    /// Discord's friend suggestions (Friends → Suggestions), by the suggested person.
    pub friend_suggestions: HashMap<Id, FriendSuggestion>,
    /// Games messages mentioned (`<@$id>`) and "@game" found: name and icon
    /// hash, for notifications and replies that don't carry them.
    pub games: HashMap<Id, (String, Option<String>)>,
    /// How many there are: READY's count until the list arrives (Discord
    /// web's FriendSuggestionStore).
    pub friend_suggestion_count: usize,
    pub folders: Vec<Folder>,
    /// Pinned DMs and the Favourites server (account settings).
    pub favorites: discord::settings_proto::Favorites,
    /// Your own status as others see it (it turns "idle" while you're away)
    /// and custom status.
    pub my_status: String,
    pub my_custom: Option<CustomStatus>,
    /// The status picked in your settings ("" until they arrive): what a
    /// change of custom status keeps.
    pub chosen_status: String,
    /// Your own activities (see `own_activities`): Discord sends no presence
    /// updates about yourself, only your sessions.
    pub my_activities: Vec<Activity>,
    /// Lazy member lists by (guild, list id).
    pub member_lists: HashMap<(Id, String), MemberList>,
    /// Known server members by (guild, user).
    pub members: HashMap<(Id, Id), MemberInfo>,
    /// Members already asked for (op 8), so RustCord doesn't ask twice.
    pub members_requested: HashSet<(Id, Id)>,
    /// Who's in which voice channel: channel → users.
    pub voice: HashMap<Id, Vec<Id>>,
    /// Where each person is in voice, per server (`None`: DM and group calls).
    /// Discord keeps one voice state per server, so a bot can be in several
    /// servers' calls at once.
    voice_at: HashMap<(Option<Id>, Id), Id>,
    /// Voice channels' statuses ("Set a channel status"), by server then
    /// channel, from CHANNEL_INFO and VOICE_CHANNEL_STATUS_UPDATE (Discord's
    /// ChannelStatusStore): as Discord sent it, and as shown (custom emoji
    /// as `:name:`).
    pub voice_status: HashMap<Id, HashMap<Id, (String, String)>>,
    /// Voice channels with a call going on (a start time), by server, from
    /// CHANNEL_INFO and VOICE_CHANNEL_START_TIME_UPDATE: their speaker icon
    /// turns green, as in Discord.
    pub voice_live: HashMap<Id, HashSet<Id>>,
    /// Servers whose statuses and start times were asked for (gateway op 43)
    /// on this connection; READY, RESUMED and the server's GUILD_CREATE or
    /// GUILD_DELETE clear it, as in Discord.
    pub channel_info_asked: HashSet<Id>,
    /// When the shown presence was processed (`processed_at_timestamp`).
    presence_ts: HashMap<Id, u64>,
    /// Mute / deafen / stream flags of everyone in voice, by (channel, user):
    /// see [`Self::voice_flags_in`].
    pub voice_flags: HashMap<(Id, Id), VoiceFlags>,
    /// Live Stages, by their stage channel (Discord's StageInstanceStore).
    pub stage_instances: HashMap<Id, StageInstance>,
    /// You as a member of each server: rules screening, join time, flags.
    pub my_member: HashMap<Id, MyMember>,
    /// Your account's email and phone checks; None until a live READY (the
    /// saved one leaves them out).
    pub account_checks: Option<AccountChecks>,
    /// What Discord knows of your age, for the sensitive content filters.
    pub age: crate::sensitive::Age,
    /// Your email address (for "We have sent you a new verification
    /// email to …"); kept in memory only.
    pub account_email: Option<String>,
    /// Your account has two-factor authentication on (Discord then asks for
    /// it instead of an emailed code, e.g. to transfer a server).
    pub account_mfa: bool,
    /// Your applications to join servers, by server (Discord's
    /// UserGuildJoinRequestStore).
    pub join_requests: HashMap<Id, JoinRequest>,
    /// The servers you applied to without being in them: their name and
    /// pictures (Discord's join request guilds, from
    /// /users/@me/join-request-guilds, a verification form or an invite).
    pub join_request_guilds: HashMap<Id, JoinGuild>,
    /// /users/@me/join-request-guilds has answered since READY.
    pub join_request_guilds_fetched: bool,
    /// Each server's scheduled events that haven't ended: live ones first,
    /// then by start (Discord web's order).
    pub events: HashMap<Id, Vec<ScheduledEvent>>,
    /// How many are interested in an event, once Discord has said.
    pub event_counts: HashMap<Id, u64>,
    /// Events this account said it's interested in (the whole series).
    pub my_rsvps: HashSet<Id>,
    /// Servers whose own RSVPs were asked for this connection (Discord web
    /// asks once per server).
    pub rsvps_asked: HashSet<Id>,
    /// Bumped on every change to `events` or `event_counts`.
    pub events_version: u64,
    /// The account's experiment variants, from READY.
    pub apex: crate::apex::Experiments,
}

/// See [`Store::guild_voice_users`].
#[derive(Default)]
pub struct GuildVoiceUsers {
    pub stage: Vec<Id>,
    pub voice: Vec<Id>,
    pub streaming: Vec<Id>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceFlags {
    pub muted: bool,
    pub deafened: bool,
    /// Muted / deafened by a moderator (Discord draws those red).
    pub server_muted: bool,
    /// The moderator flags on their own (the context menu's Server Mute / Server Deafen).
    pub server_mute: bool,
    pub server_deaf: bool,
    pub streaming: bool,
    pub video: bool,
    /// A Stage's audience (not a speaker), and when they raised their hand
    /// (Unix ms; 0: hand down). Not suppressed with a raised hand: invited.
    pub suppress: bool,
    pub hand_at: i64,
}

/// You as a member of one server, as Discord's send checks read it.
#[derive(Clone, Copy, Debug, Default)]
pub struct MyMember {
    /// Still to pass the server's rules screening.
    pub pending: bool,
    /// When you joined, in Unix ms (0 when Discord didn't say).
    pub joined_ms: i64,
    /// Member flags (BYPASSES_VERIFICATION is 4).
    pub flags: u64,
}

impl MyMember {
    fn from_member(m: &Value) -> Self {
        let joined_ms = m["joined_at"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map_or(0, |t| t.timestamp_millis());
        MyMember { pending: m["pending"].as_bool().unwrap_or(false), joined_ms, flags: m["flags"].as_u64().unwrap_or(0) }
    }
}

/// Your account's checks (READY's and USER_UPDATE's own user).
#[derive(Clone, Copy, Debug, Default)]
pub struct AccountChecks {
    /// The email address is verified.
    pub verified: bool,
    /// An email or a phone number is set (Discord's "claimed" account).
    pub claimed: bool,
    /// A phone number is set (Discord counts that as phone-verified).
    pub phone: bool,
}

impl AccountChecks {
    pub fn from_user(u: &Value) -> Option<Self> {
        // The saved READY strips these; without them nothing is known.
        u.get("verified")?;
        let set = |k: &str| u[k].as_str().is_some_and(|s| !s.is_empty());
        Some(AccountChecks { verified: u["verified"].as_bool().unwrap_or(false), claimed: set("email") || set("phone"), phone: set("phone") })
    }
}

/// Your application to join a server.
#[derive(Clone, Debug, Default)]
pub struct JoinRequest {
    pub id: Option<Id>,
    /// STARTED, SUBMITTED, REJECTED or APPROVED.
    pub status: String,
    pub rejection_reason: Option<String>,
    /// You saw the answer (`last_seen`).
    pub seen: bool,
}

impl JoinRequest {
    pub fn from_value(v: &Value) -> Self {
        JoinRequest {
            id: Id::from_value(&v["join_request_id"]).or_else(|| Id::from_value(&v["id"])),
            status: v["application_status"].as_str().unwrap_or("STARTED").to_string(),
            rejection_reason: v["rejection_reason"].as_str().filter(|s| !s.is_empty()).map(String::from),
            seen: !v["last_seen"].is_null(),
        }
    }

    /// An approval you already saw: Discord forgets those.
    fn done(&self) -> bool {
        self.status == "APPROVED" && self.seen
    }
}

/// A server you applied to, as much as Discord tells someone outside it.
#[derive(Clone, Debug, Default)]
pub struct JoinGuild {
    pub name: String,
    pub icon: Option<String>,
    pub splash: Option<String>,
    pub features: Vec<String>,
}

impl JoinGuild {
    pub fn from_value(v: &Value) -> Self {
        let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        JoinGuild {
            name: v["name"].as_str().unwrap_or_default().to_string(),
            icon: text("icon"),
            splash: text("splash"),
            features: v["features"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect(),
        }
    }

    pub fn has_feature(&self, name: &str) -> bool {
        self.features.iter().any(|f| f == name)
    }
}

/// Why you can't talk in a server yet, in the order Discord web checks
/// (`GuildVerificationStore` and the channel text area's notice).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SendGate {
    /// No email or phone on the account.
    NotClaimed,
    /// Rules screening (or a join application) to fill in.
    Screening,
    /// A join application waiting for the server's answer.
    Submitted,
    /// A join application the server turned down.
    Rejected,
    /// The server's verification role is missing.
    MissingRole(Id),
    /// The server wants a verified phone.
    Phone,
    /// The server wants a verified email.
    Email,
    /// Not a member long enough yet: until this Unix ms.
    NewMember(i64),
    /// The account isn't old enough yet: until this Unix ms.
    NewAccount(i64),
}

/// Discord's ACCOUNT_AGE and MEMBER_AGE, in minutes.
pub const ACCOUNT_AGE_MINUTES: i64 = 5;
pub const MEMBER_AGE_MINUTES: i64 = 10;

/// A live Stage (`stage_instance`): its topic and who can find it.
#[derive(Clone, Debug, Default)]
pub struct StageInstance {
    pub guild: Option<Id>,
    pub topic: String,
    pub privacy_level: u8,
}

/// Where someone stands on a Stage, as Discord web reads a voice state
/// (module 105530).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageRole {
    Audience,
    /// Raised their hand.
    Requested,
    /// A moderator asked them to speak; they haven't answered yet.
    Invited,
    Speaker,
}

impl VoiceFlags {
    pub fn stage_role(&self) -> StageRole {
        match (self.suppress, self.hand_at != 0) {
            (true, true) => StageRole::Requested,
            (true, false) => StageRole::Audience,
            (false, true) => StageRole::Invited,
            (false, false) => StageRole::Speaker,
        }
    }
}

fn parse_presence(v: &Value) -> Option<(Id, Presence)> {
    let id = Id::from_value(&v["user"]["id"]).or_else(|| Id::from_value(&v["user_id"]))?;
    let status = v["status"].as_str().unwrap_or("offline").to_string();
    // Dev aid: RUSTCORD_TRACE_USER=<id> logs every presence seen for that user.
    static TRACE: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    if *TRACE.get_or_init(|| crate::diagnostics::dev_var("RUSTCORD_TRACE_USER").ok().and_then(|s| s.parse().ok())) == Some(id.0) {
        log::info!("presence for {id}: {v}");
    }
    let activities = parse_activities(&v["activities"]);
    let client_status = discord::model::ClientStatus::deserialize(&v["client_status"]).unwrap_or_default();
    Some((id, Presence { status, activities, client_status }))
}

/// A presence's or session's activities. One odd activity mustn't drop the rest.
fn parse_activities(v: &Value) -> Vec<Activity> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| match Activity::deserialize(x) {
                    Ok(a) => Some(a),
                    Err(e) => {
                        log::debug!("skipped activity ({e}): {x}");
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Your own activities from your sessions (READY's `sessions`, then each
/// SESSIONS_REPLACE), the way Discord web's SelfPresenceStore builds them:
/// this session's own (the games and Spotify RustCord shares; none while
/// you're invisible), then the first other active session's (say, the
/// desktop app you're playing on) but its custom status; one per type,
/// application and name, ordered as Discord orders activities, and a single
/// game.
fn own_activities(sessions: &[Value], mine: Option<&str>, invisible: bool) -> Vec<Activity> {
    let local = sessions.iter().find(|s| mine.is_some() && s["session_id"].as_str() == mine).filter(|_| !invisible);
    let remote = sessions.iter().find(|s| s["active"].as_bool() == Some(true) && s["session_id"].as_str() != mine);
    let mut all: Vec<Activity> = local.map(|s| parse_activities(&s["activities"])).unwrap_or_default();
    all.extend(remote.map(|s| parse_activities(&s["activities"])).unwrap_or_default().into_iter().filter(|a| a.kind != 4));
    // Custom status, competing, streaming, playing, then the rest.
    let rank = |a: &Activity| match a.kind {
        4 => 0,
        5 => 1,
        1 => 2,
        0 => 3,
        _ => 4,
    };
    all.sort_by_key(rank);
    let mut seen = HashSet::new();
    all.retain(|a| seen.insert((a.kind, a.application_id, a.name.clone())));
    let mut game = false;
    all.retain(|a| a.kind != 0 || !std::mem::replace(&mut game, true));
    all
}

/// Accepts `{entries: [...]}` or a bare array.
/// A versioned READY list's entries (`{version, partial, entries}`), or a plain list.
pub(crate) fn entries(v: &Value) -> Vec<Value> {
    v.get("entries")
        .and_then(Value::as_array)
        .or_else(|| v.as_array())
        .cloned()
        .unwrap_or_default()
}

fn ids(v: &Value) -> Vec<Id> {
    v.as_array()
        .map(|a| a.iter().filter_map(Id::from_value).collect())
        .unwrap_or_default()
}

/// Discord web's order of a server's events: live ones first, then by start.
fn sort_events(list: &mut [ScheduledEvent]) {
    list.sort_by_key(|e| (!e.live(), e.start, e.id));
}

/// Discord's channel-override flag FAVORITED: on a DM, "pinned".
pub const DM_PINNED: u64 = 2048;

/// A voice channel status as text: custom emoji (`<:name:id>`, `<a:name:id>`)
/// become `:name:`.
fn plain_voice_status(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let emoji = tail.find('>').and_then(|end| {
            let inner = tail[1..end].strip_prefix('a').unwrap_or(&tail[1..end]);
            let (name, id) = inner.strip_prefix(':')?.split_once(':')?;
            (!name.is_empty() && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some((name, end))
        });
        match emoji {
            Some((name, end)) => {
                out.push(':');
                out.push_str(name);
                out.push(':');
                rest = &tail[end + 1..];
            }
            None => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A timed mute whose end time (RFC 3339, from Discord) has passed.
fn mute_ran_out(end: Option<&String>) -> bool {
    end.and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok()).is_some_and(|t| t < chrono::Utc::now())
}

impl Store {
    pub fn me_id(&self) -> Option<Id> {
        self.me.as_ref().map(|u| u.id)
    }

    // ---- READY / guilds / channels -------------------------------------

    pub fn load_ready(&mut self, d: &Value) {
        let reconnect = self.me.is_some();
        self.channel_info_asked.clear();
        self.me = User::deserialize(&d["user"]).ok();
        self.account_checks = AccountChecks::from_user(&d["user"]);
        self.age = crate::sensitive::Age::from_ready(d);
        self.account_email = d["user"]["email"].as_str().map(String::from);
        self.account_mfa = d["user"]["mfa_enabled"].as_bool().unwrap_or(false);
        self.friend_suggestions.clear();
        self.friend_suggestion_count = d["friend_suggestion_count"].as_u64().unwrap_or(0) as usize;
        self.my_member.clear();
        self.join_requests.clear();
        self.join_request_guilds.clear();
        self.join_request_guilds_fetched = false;
        for r in d["guild_join_requests"].as_array().into_iter().flatten() {
            self.join_request_update(r);
        }
        if let Some(locale) = d["user"]["locale"].as_str() {
            discord::http::set_account_locale(locale);
            crate::i18n::set_locale(locale);
        }
        self.session_id = d["session_id"].as_str().map(str::to_string);
        let me = self.me_id();
        self.apex = crate::apex::Experiments::from_ready(&d["apex_experiments"], me);

        // The compact READY lists everyone once; DMs, friends and members
        // then name them by ID.
        for u in d["users"].as_array().into_iter().flatten() {
            if let Ok(u) = User::deserialize(u) {
                self.users.insert(u.id, u);
            }
        }

        self.guild_order.clear();
        self.guilds.clear();
        self.channels.clear();
        self.my_roles.clear();
        self.events.clear();
        self.event_counts.clear();
        self.events_version += 1;
        self.view_as = None;
        self.lurking.clear();
        // Before the servers: their threads carry your membership (`member`).
        self.joined_threads.clear();
        self.thread_flags.clear();
        self.thread_mutes.clear();

        let merged = d["merged_members"].as_array();
        if let Some(guilds) = d["guilds"].as_array() {
            for (i, g) in guilds.iter().enumerate() {
                let Some(gid) = self.upsert_guild(g) else { continue };
                let members = merged.and_then(|m| m.get(i)).and_then(Value::as_array);
                if let (Some(members), Some(me)) = (members, me) {
                    for m in members {
                        let uid = Id::from_value(&m["user_id"]).or_else(|| Id::from_value(&m["user"]["id"]));
                        if uid == Some(me) {
                            self.my_roles.insert(gid, ids(&m["roles"]));
                            self.my_member.insert(gid, MyMember::from_member(m));
                        }
                    }
                }
            }
        }

        for c in d["private_channels"].as_array().into_iter().flatten() {
            self.add_private_channel(c);
        }

        // Servers in Discord's order: the ones in no folder yet (new ones) on
        // top, then the order of your folders. That comes from the classic
        // READY's settings, or from the account settings (all that READY has
        // with capabilities, and already taken from it: see `folders`).
        let in_folders: Vec<Id> = match d["user_settings"]["guild_folders"].as_array() {
            Some(folders) => folders.iter().flat_map(|f| ids(&f["guild_ids"])).collect(),
            None => self.folders.iter().flat_map(|f| f.guild_ids.iter().copied()).collect(),
        };
        let mut order: Vec<Id> = self.guild_order.iter().copied().filter(|g| !in_folders.contains(g)).collect();
        for id in in_folders {
            if self.guilds.contains_key(&id) && !order.contains(&id) {
                order.push(id);
            }
        }
        self.guild_order = order;

        // Read states: unread markers and mention counts. Only channels'
        // (type 0); the others are for events, the inbox, onboarding…
        self.read_states.clear();
        for e in entries(&d["read_state"]) {
            if e["read_state_type"].as_u64().or_else(|| e["type"].as_u64()).unwrap_or(0) != 0 {
                continue;
            }
            let Some(ch) = Id::from_value(&e["id"]) else { continue };
            let last_read = Id::from_value(&e["last_message_id"]).filter(|id| id.0 != 0);
            let mentions = e["mention_count"].as_u64().or_else(|| e["badge_count"].as_u64()).unwrap_or(0) as u32;
            self.read_states.insert(ch, ReadState { last_read, mentions });
        }

        // Muted servers / channels.
        self.muted_guilds.clear();
        self.muted_channels.clear();
        self.channel_mute_until.clear();
        self.pinned_dms.clear();
        self.dm_flags.clear();
        for s in entries(&d["user_guild_settings"]) {
            self.apply_guild_settings(&s);
        }

        // Server presences, then friends' (see `put_presence` for why).
        self.presences.clear();
        self.presence_ts.clear();
        self.voice.clear();
        self.voice_at.clear();
        self.voice_flags.clear();
        self.stage_instances.clear();
        if let Some(guilds) = d["guilds"].as_array() {
            for g in guilds {
                let gid = Id::from_value(&g["id"]);
                for vs in g["voice_states"].as_array().into_iter().flatten() {
                    self.voice_state_in(gid, vs);
                }
                for p in g["presences"].as_array().into_iter().flatten() {
                    self.put_presence(p);
                }
            }
        }
        let friends = d["merged_presences"]["friends"].as_array().or_else(|| d["presences"].as_array());
        for p in friends.into_iter().flatten() {
            self.put_presence(p);
        }

        self.relationships.clear();
        for r in d["relationships"].as_array().into_iter().flatten() {
            if let Ok(mut rel) = Relationship::deserialize(r) {
                if rel.user.is_none() {
                    rel.user = self.users.get(&rel.id).cloned();
                }
                if let Some(u) = &rel.user {
                    self.users.insert(u.id, u.clone());
                }
                self.relationships.insert(rel.id, rel);
            }
        }

        // Your own status from the sessions list (what other clients show you as).
        if let Some(s) = d["sessions"].as_array().and_then(|a| a.first()) {
            if let Some(st) = s["status"].as_str() {
                self.my_status = st.to_string();
            }
        }
        if self.my_status.is_empty() {
            self.my_status = "online".into();
        }
        let sessions = d["sessions"].as_array().map_or(&[][..], Vec::as_slice);
        self.my_activities = own_activities(sessions, self.session_id.as_deref(), self.my_status == "invisible");

        if reconnect {
            for cm in self.messages.values_mut() {
                cm.stale = true;
                // (What arrived while disconnected isn't in it.)
                cm.present.clear();
            }
        }
    }

    /// A DM or group DM as READY lists it: with its people, or (the compact
    /// READY) their IDs, the people themselves being in READY's `users`.
    pub fn add_private_channel(&mut self, c: &Value) {
        let Ok(mut ch) = Channel::deserialize(c) else { return };
        if ch.recipients.is_empty() {
            ch.recipients = ids(&c["recipient_ids"]).into_iter().filter_map(|id| self.users.get(&id).cloned()).collect();
        }
        self.channels.insert(ch.id, ch);
    }

    /// Insert or replace a guild from a READY / GUILD_CREATE payload.
    /// GUILD_UPDATE: name / icon / owner changed (channels and roles come
    /// in their own events, so only these are taken).
    pub fn guild_update(&mut self, d: &Value) {
        let Some(gs) = Id::from_value(&d["id"]).and_then(|id| self.guilds.get_mut(&id)) else { return };
        if let Some(n) = d["name"].as_str() {
            gs.guild.name = n.to_string();
        }
        if d.get("icon").is_some() {
            gs.guild.icon = d["icon"].as_str().map(String::from);
        }
        if let Some(o) = Id::from_value(&d["owner_id"]) {
            gs.guild.owner_id = Some(o);
        }
        gs.guild.apply_extras(d);
    }

    /// GUILD_EMOJIS_UPDATE: the server's full emoji list.
    pub fn guild_emojis_update(&mut self, d: &Value) {
        let Some(gs) = Id::from_value(&d["guild_id"]).and_then(|id| self.guilds.get_mut(&id)) else { return };
        if let Ok(list) = Vec::<discord::model::GuildEmoji>::deserialize(&d["emojis"]) {
            gs.guild.emojis = list;
            self.emoji_rev += 1;
        }
    }

    /// GUILD_STICKERS_UPDATE: the server's full sticker list.
    pub fn guild_stickers_update(&mut self, d: &Value) {
        let Some(gs) = Id::from_value(&d["guild_id"]).and_then(|id| self.guilds.get_mut(&id)) else { return };
        if let Ok(list) = Vec::<discord::model::Sticker>::deserialize(&d["stickers"]) {
            gs.guild.stickers = list;
        }
    }

    /// MESSAGE_POLL_VOTE_ADD / _REMOVE.
    /// MESSAGE_REACTION_ADD_MANY / MESSAGE_POLL_VOTE_ADD_MANY: a burst of
    /// reactions (or votes) on one message that Discord sends as one event,
    /// each `{users: [ids], emoji | answer_id}`. Taken one by one.
    pub fn add_many(&mut self, event: &str, v: &Value) {
        let (list, what) = if event == "MESSAGE_POLL_VOTE_ADD_MANY" { (&v["votes"], "answer_id") } else { (&v["reactions"], "emoji") };
        for entry in list.as_array().into_iter().flatten() {
            for user in entry["users"].as_array().into_iter().flatten() {
                let one = serde_json::json!({ "channel_id": v["channel_id"], "message_id": v["message_id"], "user_id": user, what: entry[what], "burst": entry["burst"], "type": entry["type"] });
                match what {
                    "answer_id" => self.poll_vote_event(true, &one),
                    _ => self.reaction_event("MESSAGE_REACTION_ADD", &one),
                }
            }
        }
    }

    /// PASSIVE_UPDATE_V2: what changed in a server that isn't open, gathered
    /// into one event: channels' newest messages (what makes them unread),
    /// who is in voice now and who left, and the members involved.
    pub fn passive_update(&mut self, d: &Value) {
        let Some(guild) = Id::from_value(&d["guild_id"]) else { return };
        for c in d["updated_channels"].as_array().into_iter().flatten() {
            let (Some(id), Some(last)) = (Id::from_value(&c["id"]), Id::from_value(&c["last_message_id"])) else { continue };
            if let Some(ch) = self.channels.get_mut(&id) {
                ch.last_message_id = Some(last);
            }
        }
        for m in d["updated_members"].as_array().into_iter().flatten() {
            self.remember_member(guild, m);
            if let Ok(u) = User::deserialize(&m["user"]) {
                self.users.entry(u.id).or_insert(u);
            }
        }
        for vs in d["updated_voice_states"].as_array().into_iter().flatten() {
            self.voice_state_in(Some(guild), vs);
        }
        // Left voice in this server (they may still be in a call elsewhere).
        for user in ids(&d["removed_voice_states"]) {
            if let Some(channel) = self.voice_at.remove(&(Some(guild), user)) {
                self.leave_voice_channel(channel, user);
            }
        }
    }

    pub fn poll_vote_event(&mut self, add: bool, v: &Value) {
        let (Some(ch), Some(mid)) = (Id::from_value(&v["channel_id"]), Id::from_value(&v["message_id"])) else { return };
        let Some(answer) = v["answer_id"].as_u64() else { return };
        let mine = self.me_id().is_some() && Id::from_value(&v["user_id"]) == self.me_id();
        if let Some(poll) = self.message_mut(ch, mid).and_then(|m| m.poll.as_mut()) {
            poll.apply_vote(answer as u32, add, mine);
        }
    }

    pub fn upsert_guild(&mut self, g: &Value) -> Option<Id> {
        let id = Id::from_value(&g["id"])?;
        let mut guild = Guild::deserialize(g).unwrap_or_default();
        // Boost count etc. sit next to `properties` on user READY guilds.
        guild.apply_extras(g);
        if let Some(n) = g["default_message_notifications"].as_u64().or_else(|| g["properties"]["default_message_notifications"].as_u64()) {
            self.default_notify.insert(id, n as u8);
        }
        if let Some(p) = g.get("properties") {
            if let Some(n) = p["name"].as_str() {
                guild.name = n.to_string();
            }
            guild.icon = p["icon"].as_str().map(String::from);
            guild.owner_id = Id::from_value(&p["owner_id"]);
            guild.apply_extras(p);
        }
        if guild.unavailable && guild.name.is_empty() {
            self.unavailable_guilds.insert(id);
            return None;
        }
        self.unavailable_guilds.remove(&id);
        guild.id = id;

        let mut channel_ids = Vec::new();
        for mut c in std::mem::take(&mut guild.channels) {
            c.guild_id = Some(id);
            channel_ids.push(c.id);
            self.channels.insert(c.id, c);
        }
        // Active threads you're in come with the server.
        for t in g["threads"].as_array().into_iter().flatten() {
            if let Ok(mut c) = Channel::deserialize(t) {
                c.guild_id = Some(id);
                if t["member"].is_object() {
                    self.thread_member(c.id, &t["member"]);
                }
                channel_ids.push(c.id);
                self.channels.insert(c.id, c);
            }
        }
        // Your roles here (classic READY / GUILD_CREATE list your own member),
        // needed to hide channels you can't see.
        if let Some(me) = self.me_id() {
            for m in g["members"].as_array().into_iter().flatten() {
                let uid = Id::from_value(&m["user"]["id"]).or_else(|| Id::from_value(&m["user_id"]));
                if uid == Some(me) {
                    self.my_roles.insert(id, ids(&m["roles"]));
                    self.my_member.insert(id, MyMember::from_member(m));
                }
            }
        }
        self.guilds.insert(id, GuildState { guild, channels: channel_ids });
        self.emoji_rev += 1;
        self.set_guild_events(id, &g["guild_scheduled_events"]);
        if let Some(list) = g["stage_instances"].as_array() {
            self.stage_instances.retain(|_, s| s.guild != Some(id));
            for s in list {
                self.stage_instance_update(s);
            }
        }
        // A server not seen before goes in front of the others, as in
        // Discord's client (so of those in no folder, the last listed is first).
        if !self.guild_order.contains(&id) {
            self.guild_order.insert(0, id);
        }
        Some(id)
    }

    pub fn remove_guild(&mut self, id: Id) {
        if let Some(g) = self.guilds.remove(&id) {
            for c in g.channels {
                self.channels.remove(&c);
            }
        }
        self.guild_order.retain(|g| *g != id);
        self.my_roles.remove(&id);
        self.my_member.remove(&id);
        self.join_requests.remove(&id);
        self.voice_status.remove(&id);
        self.voice_live.remove(&id);
        self.stage_instances.retain(|_, s| s.guild != Some(id));
        self.lurking.remove(&id);
        // Its members and member lists: kept for good before, a server left.
        self.members.retain(|(g, _), _| *g != id);
        self.members_requested.retain(|(g, _)| *g != id);
        self.member_lists.retain(|(g, _), _| *g != id);
        if self.events.remove(&id).is_some() {
            self.events_version += 1;
        }
    }

    // ---- Scheduled events ----------------------------------------------

    /// A server's events as READY / GUILD_CREATE list them, in place of
    /// those known.
    fn set_guild_events(&mut self, guild: Id, list: &Value) {
        let mut events: Vec<ScheduledEvent> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                self.event_creator(v);
                ScheduledEvent::parse(v).map(|(_, e)| e)
            })
            .filter(|e| matches!(e.status, 1 | 2))
            .collect();
        let had = self.events.contains_key(&guild);
        if events.is_empty() {
            self.events.remove(&guild);
        } else {
            sort_events(&mut events);
            self.events.insert(guild, events);
        }
        if had || self.events.contains_key(&guild) {
            self.events_version += 1;
        }
    }

    /// The event's creator, when the event comes with them.
    fn event_creator(&mut self, v: &Value) {
        if v["creator"].is_object() {
            if let Ok(u) = User::deserialize(&v["creator"]) {
                self.users.entry(u.id).or_insert(u);
            }
        }
    }

    /// GUILD_SCHEDULED_EVENT_CREATE / _UPDATE (and Create Event's answer):
    /// the event as it is now. One that ended or was canceled goes.
    pub fn scheduled_event_upsert(&mut self, v: &Value) {
        let Some((guild, event)) = ScheduledEvent::parse(v) else { return };
        self.event_creator(v);
        let list = self.events.entry(guild).or_default();
        list.retain(|e| e.id != event.id);
        if matches!(event.status, 1 | 2) {
            list.push(event);
            sort_events(list);
        } else if list.is_empty() {
            self.events.remove(&guild);
        }
        self.events_version += 1;
    }

    /// GUILD_SCHEDULED_EVENT_DELETE.
    pub fn scheduled_event_delete(&mut self, v: &Value) {
        let (Some(guild), Some(id)) = (Id::from_value(&v["guild_id"]), Id::from_value(&v["id"])) else { return };
        if let Some(list) = self.events.get_mut(&guild) {
            list.retain(|e| e.id != id);
            if list.is_empty() {
                self.events.remove(&guild);
            }
        }
        self.event_counts.remove(&id);
        self.events_version += 1;
    }

    /// GUILD_SCHEDULED_EVENT_USER_ADD / _REMOVE: someone said they're
    /// interested, or took it back. As in Discord web, the count moves by one
    /// (from 0 if not known yet); a recurrence's own answers leave it be.
    pub fn scheduled_event_user(&mut self, v: &Value, add: bool) {
        let Some(event) = Id::from_value(&v["guild_scheduled_event_id"]) else { return };
        if !v["guild_scheduled_event_exception_id"].is_null() {
            return;
        }
        let interested = v["response"].as_u64() == Some(1);
        if interested && self.me_id().is_some() && Id::from_value(&v["user_id"]) == self.me_id() {
            if add {
                self.my_rsvps.insert(event);
            } else {
                self.my_rsvps.remove(&event);
            }
        }
        let n = self.event_counts.get(&event).copied().unwrap_or(0);
        let n = if add == interested { n + 1 } else { n.saturating_sub(1) };
        self.event_counts.insert(event, n);
        self.events_version += 1;
    }

    /// How many are interested, from GET …/users/counts.
    pub fn set_event_count(&mut self, event: Id, n: u64) {
        if self.event_counts.insert(event, n) != Some(n) {
            self.events_version += 1;
        }
    }

    /// A server's events that haven't ended (live first, then soonest).
    pub fn guild_events(&self, guild: Id) -> &[ScheduledEvent] {
        self.events.get(&guild).map_or(&[], Vec::as_slice)
    }

    pub fn upsert_channel(&mut self, v: &Value) {
        let Ok(ch) = Channel::deserialize(v) else { return };
        // A thread sent with your membership of it: you're in it.
        if v["member"].is_object() && channel_kind::is_thread(ch.kind) {
            self.thread_member(ch.id, &v["member"]);
        }
        if let Some(gid) = ch.guild_id {
            if let Some(g) = self.guilds.get_mut(&gid) {
                if !g.channels.contains(&ch.id) {
                    g.channels.push(ch.id);
                }
            }
        }
        self.channels.insert(ch.id, ch);
    }

    /// CHANNEL_RECIPIENT_ADD / CHANNEL_RECIPIENT_REMOVE: someone joined or
    /// left a group DM (`{channel_id, user}`).
    pub fn group_recipient(&mut self, v: &Value, added: bool) {
        let (Some(channel), Ok(user)) = (Id::from_value(&v["channel_id"]), User::deserialize(&v["user"])) else { return };
        let Some(ch) = self.channels.get_mut(&channel) else { return };
        ch.recipients.retain(|u| u.id != user.id);
        if added && Some(user.id) != self.me.as_ref().map(|m| m.id) {
            ch.recipients.push(user);
        }
    }

    /// Drop a channel and its cached per-channel state (messages, read state,
    /// DM pin, typing, voice roster) from the local store.
    pub fn remove_channel_by_id(&mut self, id: Id) {
        if let Some(ch) = self.channels.remove(&id) {
            if let Some(g) = ch.guild_id.and_then(|g| self.guilds.get_mut(&g)) {
                g.channels.retain(|c| *c != id);
            }
        }
        self.messages.remove(&id);
        self.left_thread(id);
        self.pinned_dms.remove(&id);
        self.dm_flags.remove(&id);
        self.read_states.remove(&id);
        self.typing.remove(&id);
        self.voice.remove(&id);
        self.voice_at.retain(|_, ch| *ch != id);
        self.voice_flags.retain(|(ch, _), _| *ch != id);
    }

    /// THREAD_LIST_SYNC: the active threads of a server (or of the channels
    /// named), and which of them you're in.
    pub fn thread_list_sync(&mut self, v: &Value) {
        let gid = Id::from_value(&v["guild_id"]);
        for t in v["threads"].as_array().into_iter().flatten() {
            let mut t = t.clone();
            if let (Some(g), Some(o)) = (gid, t.as_object_mut()) {
                o.entry("guild_id").or_insert_with(|| Value::String(g.to_string()));
            }
            self.upsert_channel(&t);
        }
        for m in v["members"].as_array().into_iter().flatten() {
            if let Some(id) = Id::from_value(&m["id"]) {
                self.thread_member(id, m);
            }
        }
    }

    /// THREAD_MEMBERS_UPDATE: people joined or left a thread; RustCord only
    /// tracks your own.
    pub fn thread_members_update(&mut self, v: &Value) {
        let (Some(id), Some(me)) = (Id::from_value(&v["id"]), self.me_id()) else { return };
        if let Some(m) = v["added_members"].as_array().into_iter().flatten().find(|m| Id::from_value(&m["user_id"]) == Some(me)) {
            self.thread_member(id, m);
        }
        if v["removed_member_ids"].as_array().into_iter().flatten().any(|u| Id::from_value(u) == Some(me)) {
            self.left_thread(id);
        }
    }

    /// Your membership of thread `id` (a thread member object: READY,
    /// THREAD_MEMBER_UPDATE, …): joined, with its notification flags and mute.
    pub fn thread_member(&mut self, id: Id, m: &Value) {
        self.joined_threads.insert(id);
        if let Some(flags) = m["flags"].as_u64() {
            self.thread_flags.insert(id, flags);
        }
        if let Some(muted) = m["muted"].as_bool() {
            if muted {
                self.thread_mutes.insert(id, m["mute_config"]["end_time"].as_str().map(String::from));
            } else {
                self.thread_mutes.remove(&id);
            }
        }
    }

    /// You left thread `id` (or it's gone): its member settings go with you.
    pub fn left_thread(&mut self, id: Id) {
        self.joined_threads.remove(&id);
        self.thread_flags.remove(&id);
        self.thread_mutes.remove(&id);
    }

    /// A joined thread's own notification level from its member flags (0
    /// all, 1 @mentions, 2 nothing), as Discord web reads them.
    pub fn thread_level(&self, id: Id) -> Option<u8> {
        let flags = *self.thread_flags.get(&id)?;
        [(2, 0), (4, 1), (8, 2)].into_iter().find(|(bit, _)| flags & bit != 0).map(|(_, level)| level)
    }

    /// Is joined thread `id` muted by its own member settings (not run out)?
    pub fn thread_muted(&self, id: Id) -> bool {
        self.thread_mutes.get(&id).is_some_and(|end| !mute_ran_out(end.as_ref()))
    }

    /// A channel RustCord can open: one it knows, of a kind Discord's channel
    /// list shows (so not the server hub), or a thread.
    pub fn can_open(&self, id: Id) -> bool {
        self.channels.get(&id).is_some_and(|c| {
            c.guild_id.is_none() || ((channel_kind::is_listed(c.kind) || channel_kind::is_thread(c.kind)) && c.flags & Channel::FLAG_OBFUSCATED == 0)
        })
    }


    /// A channel RustCord may open by itself (a server's last or first
    /// channel): one you can see. While your roles there aren't known, locked
    /// channels (hidden from @everyone, like moderator rooms) don't count.
    pub fn can_open_unasked(&self, id: Id) -> bool {
        self.can_open(id)
            && self.channels.get(&id).is_some_and(|c| match c.guild_id {
                None => true,
                Some(g) => match self.base_perms(g) {
                    Some(base) => self.channel_perms_from(c, base).is_some_and(|p| p & permissions::VIEW_CHANNEL != 0),
                    None => !self.is_private(c),
                },
            })
    }

    /// A channel you may not see, so the client shows it locked: Discord sent
    /// it obfuscated (name blanked, flag 1 << 17), or its permission
    /// overwrites deny you VIEW_CHANNEL. Ported from Vencord's
    /// ShowHiddenChannels: the row stays in the list with a lock, the chat
    /// area shows a lock screen and nothing is fetched or joined.
    pub fn is_hidden(&self, c: &Channel) -> bool {
        if c.guild_id.is_none() {
            return false;
        }
        c.flags & Channel::FLAG_OBFUSCATED != 0
            || self.channel_perms(c).is_some_and(|p| p & permissions::VIEW_CHANNEL == 0)
    }

    pub fn upsert_role(&mut self, v: &Value) {
        let (Some(gid), Ok(role)) = (Id::from_value(&v["guild_id"]), Role::deserialize(&v["role"])) else { return };
        if let Some(g) = self.guilds.get_mut(&gid) {
            g.guild.roles.retain(|r| r.id != role.id);
            g.guild.roles.push(role);
        }
    }

    pub fn remove_role(&mut self, v: &Value) {
        let (Some(gid), Some(rid)) = (Id::from_value(&v["guild_id"]), Id::from_value(&v["role_id"])) else { return };
        if let Some(g) = self.guilds.get_mut(&gid) {
            g.guild.roles.retain(|r| r.id != rid);
        }
    }

    pub fn member_update(&mut self, v: &Value) {
        let me = self.me_id();
        if Id::from_value(&v["user"]["id"]) == me && me.is_some() {
            if let Some(gid) = Id::from_value(&v["guild_id"]) {
                self.my_roles.insert(gid, ids(&v["roles"]));
                self.my_member.insert(gid, MyMember::from_member(v));
            }
        }
    }

    // ---- permissions ----------------------------------------------------

    /// The role being previewed in this server, if any.
    fn viewed_role(&self, gid: Id) -> Option<&Id> {
        self.view_as.as_ref().filter(|(g, _)| *g == gid).map(|(_, r)| r)
    }

    /// The roles permissions are worked out from: yours, or the previewed one.
    fn perm_roles(&self, gid: Id) -> Option<&[Id]> {
        match self.viewed_role(gid) {
            Some(r) => Some(std::slice::from_ref(r)),
            // (A lurker has no member, so no roles: @everyone's alone.)
            None => self.my_roles.get(&gid).map(Vec::as_slice).or_else(|| self.lurking.contains(&gid).then_some(&[][..])),
        }
    }

    /// Whether `channel` (or thread) is in a server you only preview. Discord's
    /// client sends nothing from there: no reactions, poll votes or app
    /// buttons until you join.
    pub fn lurking_in(&self, channel: Id) -> bool {
        self.channels.get(&channel).and_then(|c| c.guild_id).is_some_and(|g| self.lurking.contains(&g))
    }

    /// What a lurker keeps of any permissions (Discord's client masks them
    /// to View Channel and Read Message History in a server you preview).
    fn lurker_mask(&self, gid: Id, perms: u64) -> u64 {
        const READ_MESSAGE_HISTORY: u64 = 1 << 16;
        if self.lurking.contains(&gid) {
            perms & (permissions::VIEW_CHANNEL | READ_MESSAGE_HISTORY)
        } else {
            perms
        }
    }

    /// Your server-wide permissions (all of them for the owner / admins).
    pub fn guild_perms(&self, gid: Id) -> u64 {
        let (Some(g), Some(me)) = (self.guilds.get(&gid), self.me_id()) else { return 0 };
        if g.guild.owner_id == Some(me) && self.viewed_role(gid).is_none() {
            return u64::MAX;
        }
        let mine = self.perm_roles(gid);
        let perms = g
            .guild
            .roles
            .iter()
            .filter(|r| r.id == gid || mine.is_some_and(|m| m.contains(&r.id)))
            .fold(0, |p, r| p | r.permission_bits());
        let perms = if perms & permissions::ADMINISTRATOR != 0 { u64::MAX } else { perms };
        self.lurker_mask(gid, perms)
    }

    pub fn has_perm(&self, gid: Id, perm: u64) -> bool {
        self.guild_perms(gid) & perm != 0
    }

    /// Who gets the crown in the server's member list: the owner, unless a
    /// role with Administrator is shown separately (hoisted), whether or not
    /// anyone has it. That is Discord's rule.
    pub fn crowned_owner(&self, gid: Id) -> Option<Id> {
        let g = self.guilds.get(&gid)?;
        let hoisted_admin = g.guild.roles.iter().any(|r| r.hoist && r.permission_bits() & permissions::ADMINISTRATOR != 0);
        g.guild.owner_id.filter(|_| !hoisted_admin)
    }

    /// Position of your highest role (roles below it are ones you can manage).
    pub fn my_top_role(&self, gid: Id) -> i64 {
        let Some(g) = self.guilds.get(&gid) else { return 0 };
        if g.guild.owner_id.is_some() && g.guild.owner_id == self.me_id() {
            return i64::MAX;
        }
        let mine = self.my_roles.get(&gid);
        g.guild.roles.iter().filter(|r| mine.is_some_and(|m| m.contains(&r.id))).map(|r| r.position as i64).max().unwrap_or(0)
    }

    /// Hidden from @everyone (Discord draws a lock on its #).
    pub fn is_private(&self, ch: &Channel) -> bool {
        let Some(g) = ch.guild_id else { return false };
        ch.permission_overwrites.iter().any(|o| o.id == g && !o.is_member() && o.deny_bits() & permissions::VIEW_CHANNEL != 0)
    }

    /// Whether you can see a channel. Unknown data errs on showing it.
    pub fn can_view(&self, ch: &Channel) -> bool {
        self.channel_perms(ch).map_or(true, |p| p & permissions::VIEW_CHANNEL != 0)
    }

    /// Bypass Slowmode in a channel (Administrator includes it). Unknown
    /// permissions: no, so the countdown shows.
    pub fn bypasses_slowmode(&self, ch: &Channel) -> bool {
        const BYPASS_SLOWMODE: u64 = 1 << 52;
        self.channel_perms(ch).is_some_and(|p| p & BYPASS_SLOWMODE != 0)
    }

    /// Whether you may post in a channel (DMs: yes). Unknown data errs on yes.
    pub fn can_send(&self, ch: &Channel) -> bool {
        const SEND_IN_THREADS: u64 = 1 << 38;
        let thread = channel_kind::is_thread(ch.kind);
        let need = if thread { SEND_IN_THREADS } else { permissions::SEND_MESSAGES };
        self.channel_perms(ch).is_none_or(|p| {
            p & need != 0 && (!thread || !ch.locked() || p & permissions::MANAGE_THREADS != 0)
        })
    }

    /// Whether you may add new reactions in a channel (Discord's
    /// `disableReactionCreates`, web module 707985): in DMs and group DMs
    /// (not Discord's own system DM) and where you have Add Reactions; never
    /// on media posts, nor in an archived thread you couldn't reopen (locked,
    /// or no Send Messages in Threads). Reacting with a reaction already on a
    /// message needs no permission. Unknown permissions err on yes.
    pub fn can_add_reactions(&self, ch: &Channel) -> bool {
        const SEND_IN_THREADS: u64 = 1 << 38;
        if ch.kind == channel_kind::MEDIA_THREAD {
            return false;
        }
        if ch.guild_id.is_none() {
            return !(ch.kind == channel_kind::DM && ch.recipients.first().is_some_and(|u| u.system));
        }
        let perms = self.channel_perms(ch);
        let has = |bit: u64| perms.is_none_or(|p| p & bit != 0);
        if channel_kind::is_thread(ch.kind) && ch.archived() && (ch.locked() || !has(SEND_IN_THREADS)) {
            return false;
        }
        has(permissions::ADD_REACTIONS)
    }

    /// Your permissions in a server channel, overwrites applied (Discord's
    /// algorithm: @everyone, roles, member). None for DMs or when RustCord doesn't
    /// know enough yet.
    pub fn channel_perms(&self, ch: &Channel) -> Option<u64> {
        let base = self.base_perms(ch.guild_id?)?;
        self.channel_perms_from(ch, base)
    }

    /// [`channel_perms`] with the server-wide part ([`base_perms`]) given.
    pub fn channel_perms_from(&self, ch: &Channel, base: u64) -> Option<u64> {
        let perms = self.overwritten_perms(ch, base)?;
        Some(self.lurker_mask(ch.guild_id?, perms))
    }

    /// Your server-wide permissions before any channel overwrite (@everyone
    /// plus your roles), `u64::MAX` for the owner and administrators. None
    /// when RustCord doesn't know enough yet. The same for every channel of a
    /// server, so callers scanning many channels compute it once.
    pub fn base_perms(&self, gid: Id) -> Option<u64> {
        let (g, me) = (self.guilds.get(&gid)?, self.me_id()?);
        if g.guild.owner_id == Some(me) && self.viewed_role(gid).is_none() {
            return Some(u64::MAX);
        }
        let my_roles = self.perm_roles(gid)?;
        let mut perms = 0;
        for r in &g.guild.roles {
            if r.id == gid || my_roles.contains(&r.id) {
                perms |= r.permission_bits();
            }
        }
        if perms & permissions::ADMINISTRATOR != 0 {
            return Some(self.lurker_mask(gid, u64::MAX));
        }
        Some(self.lurker_mask(gid, perms))
    }

    /// `base` with the channel's (or a thread's parent's) overwrites applied.
    fn overwritten_perms(&self, ch: &Channel, base: u64) -> Option<u64> {
        if base == u64::MAX {
            return Some(u64::MAX);
        }
        let gid = ch.guild_id?;
        let me = self.me_id()?;
        let my_roles = self.perm_roles(gid)?;
        // Threads follow their parent channel's overwrites.
        let ch = match ch.parent_id.filter(|_| channel_kind::is_thread(ch.kind)).and_then(|p| self.channels.get(&p)) {
            Some(parent) => parent,
            None => ch,
        };
        let mut perms = base;

        let ows = &ch.permission_overwrites;
        if ows.is_empty() {
            return Some(perms);
        }
        if let Some(o) = ows.iter().find(|o| o.id == gid && !o.is_member()) {
            perms &= !o.deny_bits();
            perms |= o.allow_bits();
        }
        let (mut allow, mut deny) = (0u64, 0u64);
        for o in ows.iter().filter(|o| !o.is_member() && o.id != gid && my_roles.contains(&o.id)) {
            allow |= o.allow_bits();
            deny |= o.deny_bits();
        }
        perms &= !deny;
        perms |= allow;
        // (A previewed role isn't you: your own overwrite doesn't count.)
        let own = self.viewed_role(gid).is_none();
        if let Some(o) = ows.iter().find(|o| own && o.is_member() && o.id == me) {
            perms &= !o.deny_bits();
            perms |= o.allow_bits();
        }
        Some(perms)
    }

    // ---- lookups ----------------------------------------------------------

    pub fn channel_name(&self, id: Id) -> String {
        self.channels.get(&id).map(|c| self.label(c)).unwrap_or_else(|| "unknown".into())
    }

    pub fn channel_label(c: &Channel) -> String {
        Self::label_with(c, |u| u.display_name())
    }

    /// A channel's name as you see it: [`Self::channel_label`], with your
    /// friend nicknames in place of the names of the people in a DM or an
    /// unnamed group (Discord's channel name: the DM list, the chat header,
    /// "Message @…").
    pub fn label<'a>(&'a self, c: &'a Channel) -> String {
        Self::label_with(c, |u| self.friend_nickname(u.id).unwrap_or_else(|| u.display_name()))
    }

    fn label_with<'a>(c: &'a Channel, name: impl Fn(&'a User) -> &'a str) -> String {
        if let Some(n) = c.name.as_deref().filter(|n| !n.is_empty()) {
            return n.to_string();
        }
        let names: Vec<&str> = c.recipients.iter().map(name).collect();
        if names.is_empty() {
            crate::i18n::tr("Unnamed").into()
        } else {
            names.join(", ")
        }
    }

    /// Your private name for someone (Discord's "Friend Nickname"), shown
    /// instead of theirs in DMs, group DMs and the Friends list.
    pub fn friend_nickname(&self, user: Id) -> Option<&str> {
        self.relationships.get(&user)?.nickname.as_deref().filter(|n| !n.is_empty())
    }

    /// A DM or group DM: where friend nicknames are used.
    pub fn is_dm_channel(&self, channel: Id) -> bool {
        self.channels.get(&channel).is_some_and(|c| matches!(c.kind, channel_kind::DM | channel_kind::GROUP_DM))
    }

    /// Someone's nickname where they're seen (Discord's
    /// NicknameUtils.getNickname): their server nickname in `guild`, else,
    /// in a DM or group DM, your friend nickname for them.
    pub fn nick_in(&self, guild: Option<Id>, channel: Option<Id>, user: Id) -> Option<String> {
        if let Some(g) = guild {
            return self.members.get(&(g, user)).and_then(|m| m.nick.clone()).filter(|n| !n.is_empty());
        }
        channel.filter(|c| self.is_dm_channel(*c)).and_then(|_| self.friend_nickname(user)).map(String::from)
    }

    /// [`Self::nick_in`], else their display name (NicknameUtils.getName).
    pub fn name_in(&self, guild: Option<Id>, channel: Option<Id>, user: &User) -> String {
        self.nick_in(guild, channel, user.id).unwrap_or_else(|| user.display_name().to_string())
    }

    pub fn role_name(&self, guild: Option<Id>, role: Id) -> Option<String> {
        let g = self.guilds.get(&guild?)?;
        g.guild.roles.iter().find(|r| r.id == role).map(|r| r.name.clone())
    }

    /// Visible channel rows for a guild's sidebar, in Discord's order.
    pub fn channel_rows(&self, gid: Id) -> Vec<ChannelRow> {
        let Some(g) = self.guilds.get(&gid) else { return Vec::new() };
        let chans: Vec<&Channel> = g
            .channels
            .iter()
            .filter_map(|id| self.channels.get(id))
            // (Discord's list: no server hub, nothing it sent RustCord blanked.)
            .filter(|c| channel_kind::is_listed(c.kind) && (self.show_hidden || c.flags & Channel::FLAG_OBFUSCATED == 0))
            .collect();
        // A channel's row, then the threads of it you're in.
        // (Grouped once: this runs every frame, for every channel.)
        let mut threads: HashMap<Id, Vec<&Channel>> = HashMap::new();
        for t in self.joined_threads.iter().filter_map(|id| self.channels.get(id)).filter(|t| t.guild_id == Some(gid) && !t.archived()) {
            if let Some(p) = t.parent_id {
                threads.entry(p).or_default().push(t);
            }
        }
        for list in threads.values_mut() {
            list.sort_by_key(|c| std::cmp::Reverse(c.last_message_id.unwrap_or(c.id)));
        }
        // A hidden channel: Vencord's ShowHiddenChannels, ported. Discord
        // sent it with the name blanked (flag 1 << 17), so the row reads
        // "Hidden channel" instead of the label's "Unnamed" fallback.
        let row_name = |c: &Channel| {
            let obfuscated = c.flags & Channel::FLAG_OBFUSCATED != 0;
            if obfuscated && c.name.as_deref().is_none_or(str::is_empty) {
                if c.kind == channel_kind::GUILD_CATEGORY { "Hidden category".to_string() } else { "Hidden channel".to_string() }
            } else {
                Self::channel_label(c)
            }
        };
        let row = |c: &Channel| {
            let name = row_name(c);
            let mut out = vec![ChannelRow::Channel { id: c.id, name, kind: c.kind, parent: c.parent_id }];
            if let Some(list) = threads.get(&c.id) {
                out.extend(list.iter().enumerate().map(|(i, t)| ChannelRow::Thread {
                    id: t.id,
                    name: Self::channel_label(t),
                    category: c.parent_id,
                    last: i + 1 == list.len(),
                }));
            }
            out
        };
        // "Hide Muted Channels" (server menu).
        let hide_muted = self.hide_muted.contains(&gid);
        let chans: Vec<&Channel> = chans.into_iter().filter(|c| !(hide_muted && self.muted_channels.contains(&c.id))).collect();
        // "Show All Channels" off (Community servers): only the channels you
        // picked, or whose category you picked.
        let opt_in = self.guild_notify.get(&gid).is_some_and(|n| n.flags & GuildNotify::OPT_IN_CHANNELS_ON != 0);
        let picked = |id: Id| self.channel_flags.get(&id).is_some_and(|f| f & GuildNotify::CHANNEL_OPT_IN != 0);
        let chans: Vec<&Channel> = if opt_in {
            chans.into_iter().filter(|c| c.kind == channel_kind::GUILD_CATEGORY || picked(c.id) || c.parent_id.is_some_and(picked)).collect()
        } else {
            chans
        };
        let order = |c: &&Channel| (channel_kind::is_voice(c.kind) as u8, c.position, c.id);
        // (`can_view`, with the server-wide part worked out once for all of
        // them; with ShowHiddenChannels on, every channel is listed.)
        let base = self.base_perms(gid);
        let can_view = |c: &Channel| self.show_hidden || base.and_then(|b| self.channel_perms_from(c, b)).is_none_or(|p| p & permissions::VIEW_CHANNEL != 0);

        let mut rows = Vec::new();
        // Pinned to the top: their own section first, out of their category.
        let pinned = |c: &Channel| c.kind != channel_kind::GUILD_CATEGORY && self.is_pinned_channel(c.id);
        let mut pins: Vec<&Channel> = chans.iter().copied().filter(|c| pinned(c) && can_view(c)).collect();
        if !pins.is_empty() {
            pins.sort_by_key(order);
            rows.push(ChannelRow::Pinned);
            // (No category folds them away here.)
            for mut r in pins.into_iter().flat_map(&row) {
                if let ChannelRow::Channel { parent: c, .. } | ChannelRow::Thread { category: c, .. } = &mut r {
                    *c = None;
                }
                rows.push(r);
            }
        }
        let chans: Vec<&Channel> = chans.into_iter().filter(|c| !pinned(c)).collect();
        let mut top: Vec<&Channel> = chans
            .iter()
            .copied()
            .filter(|c| c.kind != channel_kind::GUILD_CATEGORY && c.parent_id.is_none() && can_view(c))
            .collect();
        top.sort_by_key(order);
        rows.extend(top.into_iter().flat_map(&row));

        let mut cats: Vec<&Channel> = chans.iter().copied().filter(|c| c.kind == channel_kind::GUILD_CATEGORY).collect();
        cats.sort_by_key(|c| (c.position, c.id));
        // Each category's channels, in one pass (not one pass over every
        // channel per category, each frame).
        let mut by_parent: HashMap<Id, Vec<&Channel>> = HashMap::new();
        for c in chans.iter().copied().filter(|c| c.kind != channel_kind::GUILD_CATEGORY) {
            if let Some(p) = c.parent_id.filter(|_| can_view(c)) {
                by_parent.entry(p).or_default().push(c);
            }
        }
        // A category with nothing in it you can see is left out, as on
        // Discord, except for those who can manage its channels: they see an
        // empty one (a category just made, say).
        let manages = |c: &Channel| base.and_then(|b| self.channel_perms_from(c, b)).is_some_and(|p| p & (permissions::VIEW_CHANNEL | permissions::MANAGE_CHANNELS) == permissions::VIEW_CHANNEL | permissions::MANAGE_CHANNELS);
        for cat in cats {
            let mut children = by_parent.remove(&cat.id).unwrap_or_default();
            if children.is_empty() && !manages(cat) {
                continue;
            }
            children.sort_by_key(order);
            rows.push(ChannelRow::Category { id: cat.id, name: row_name(cat) });
            rows.extend(children.into_iter().flat_map(&row));
        }
        rows
    }

    /// A server channel pinned to the top of its channel list (the
    /// FAVORITED flag on its notification override, as Discord stores it).
    pub fn is_pinned_channel(&self, id: Id) -> bool {
        self.channel_flags.get(&id).is_some_and(|f| f & DM_PINNED != 0)
    }

    /// DMs and group DMs, most recently active first. Worked out once a
    /// frame (see [`Self::frame`]): the rail, the DM list and its pinned
    /// group each asked, and each went through every channel of every server.
    pub fn dm_list(&self) -> Vec<Id> {
        if self.frame != 0 {
            if let Some((_, list)) = self.dm_memo.borrow().as_ref().filter(|(f, _)| *f == self.frame) {
                return list.clone();
            }
        }
        let list = self.dm_list_now();
        if self.frame != 0 {
            *self.dm_memo.borrow_mut() = Some((self.frame, list.clone()));
        }
        list
    }

    fn dm_list_now(&self) -> Vec<Id> {
        let mut dms: Vec<&Channel> = self
            .channels
            .values()
            .filter(|c| c.guild_id.is_none() && !c.is_message_request && matches!(c.kind, channel_kind::DM | channel_kind::GROUP_DM))
            .collect();
        dms.sort_by_key(|c| std::cmp::Reverse(c.last_message_id.unwrap_or(c.id)));
        dms.into_iter().map(|c| c.id).collect()
    }

    /// Favourites you can still open (the Favourites server): server
    /// channels you can see, DMs and group DMs, and Favorites categories.
    pub fn favorite_channels(&self) -> Vec<&discord::settings_proto::Favorite> {
        self.favorites
            .channels
            .iter()
            .filter(|f| f.category || self.channels.get(&f.id).is_some_and(|c| c.guild_id.is_none() || self.can_view(c)))
            .collect()
    }

    /// A channel or DM in Favorites (not a Favorites category).
    pub fn is_favorite(&self, id: Id) -> bool {
        self.favorites.channels.iter().any(|f| f.id == id && !f.category)
    }

    /// Discord's rule: shown when turned on, else while there are any.
    pub fn has_favorites_server(&self) -> bool {
        self.favorites.guild_visible.unwrap_or(!self.favorites.channels.is_empty())
    }

    pub fn first_text_channel(&self, guild: Option<Id>) -> Option<Id> {
        if guild == Some(crate::app::FAVORITES) {
            return self
                .favorite_channels()
                .into_iter()
                .find(|f| !f.category && self.channels.get(&f.id).is_some_and(|c| channel_kind::is_text(c.kind)))
                .map(|f| f.id);
        }
        match guild {
            None => self.dm_list().first().copied(),
            Some(g) => self.channel_rows(g).into_iter().find_map(|r| match r {
                ChannelRow::Channel { id, kind, .. } if channel_kind::is_text(kind) && self.can_open_unasked(id) => Some(id),
                _ => None,
            }),
        }
    }

    // ---- read states ------------------------------------------------------

    /// New messages since you last read the channel?
    pub fn is_unread(&self, ch: Id) -> bool {
        let Some(c) = self.channels.get(&ch) else { return false };
        // (Permissions only matter for a channel without a read state.)
        let base = if self.read_states.contains_key(&ch) { None } else { c.guild_id.and_then(|g| self.base_perms(g)) };
        self.is_unread_with(c, base)
    }

    /// [`is_unread`] with the server's [`base_perms`] already known.
    fn is_unread_with(&self, c: &Channel, base: Option<u64>) -> bool {
        if !channel_kind::is_text(c.kind) || self.channel_muted(c.id) {
            return false;
        }
        // A thread you never joined isn't yours to read: as in Discord, it
        // doesn't light up its server (the list doesn't even show it).
        if channel_kind::is_thread(c.kind) && !self.joined_threads.contains(&c.id) {
            return false;
        }
        let Some(last) = c.last_message_id else { return false };
        match self.read_states.get(&c.id) {
            Some(rs) => rs.last_read.is_none_or(|r| last > r),
            // No read state at all: Discord treats DMs as read, guild channels
            // as unread (when you can see them; unknown data errs on showing).
            None => {
                c.guild_id.is_some()
                    && match base {
                        Some(b) => self.channel_perms_from(c, b).map_or(true, |p| p & permissions::VIEW_CHANNEL != 0),
                        None => true,
                    }
            }
        }
    }

    pub fn mentions(&self, ch: Id) -> u32 {
        self.read_states.get(&ch).map_or(0, |r| r.mentions)
    }

    fn guild_channel_ids(&self, gid: Id) -> impl Iterator<Item = Id> + '_ {
        self.guilds.get(&gid).into_iter().flat_map(|g| g.channels.iter().copied())
    }

    /// The folder a server is in, if any.
    pub fn folder_of(&self, guild: Id) -> Option<u64> {
        self.folders.iter().find(|f| f.guild_ids.contains(&guild)).and_then(|f| f.id)
    }

    /// Drawn for every server every frame: the role scan happens once per
    /// server here, not once per channel.
    pub fn guild_unread(&self, gid: Id) -> bool {
        !self.guild_muted(gid) && self.guild_has_unread(gid)
    }

    /// Any unread channel in the server, muted server or not: what its "Mark
    /// as Read" clears (the channel list shows them even when it's muted).
    pub fn guild_has_unread(&self, gid: Id) -> bool {
        let base = self.base_perms(gid);
        self.guild_channel_ids(gid).any(|c| self.channels.get(&c).is_some_and(|c| self.is_unread_with(c, base)))
    }

    /// The servers Rencord's Read All marks as read: every one with something
    /// unread or a mention, muted or not, as Vencord's ReadAllNotificationsButton
    /// does (it acks every server's unread channels).
    pub fn guilds_to_read(&self) -> Vec<Id> {
        self.guilds.keys().copied().filter(|&g| self.guild_has_unread(g) || self.guild_mentions(g) > 0).collect()
    }

    /// The server's red number, counted as Discord counts it
    /// ([`Self::countable_mentions`]).
    pub fn guild_mentions(&self, gid: Id) -> u32 {
        let base = self.base_perms(gid);
        self.guild_channel_ids(gid).filter_map(|c| self.channels.get(&c)).map(|c| self.countable_mentions(c, base)).sum()
    }

    /// Your mentions in every server and DM: the taskbar badge's number, as
    /// Discord totals it. A channel RustCord doesn't know doesn't count.
    pub fn badge_mentions(&self) -> u32 {
        let mut bases: HashMap<Id, Option<u64>> = HashMap::new();
        self.read_states
            .iter()
            .filter(|(_, r)| r.mentions > 0)
            .filter_map(|(id, _)| self.channels.get(id))
            .map(|c| {
                let base = c.guild_id.and_then(|g| *bases.entry(g).or_insert_with(|| self.base_perms(g)));
                self.countable_mentions(c, base)
            })
            .sum()
    }

    /// A channel's mentions as Discord's red numbers count them (web's
    /// GuildReadStateStore): none from a server's resource channel, or from a
    /// server channel you can't open (View Channel, and Connect for a voice
    /// channel). Muting a channel or server, and "Show All Channels", leave out
    /// only channels without mentions, so neither hides any here.
    /// (`base`: the server-wide permissions, from `base_perms`.)
    fn countable_mentions(&self, c: &Channel, base: Option<u64>) -> u32 {
        const GUILD_RESOURCE_CHANNEL: u32 = 1 << 7;
        const CONNECT: u64 = 1 << 20;
        let n = self.mentions(c.id);
        if n == 0 || c.flags & GUILD_RESOURCE_CHANNEL != 0 {
            return 0;
        }
        if c.guild_id.is_none() {
            return n;
        }
        let needed = if channel_kind::is_voice(c.kind) { permissions::VIEW_CHANNEL | CONNECT } else { permissions::VIEW_CHANNEL };
        let allowed = base.and_then(|b| self.channel_perms_from(c, b)).is_none_or(|p| p & needed == needed);
        if allowed {
            n
        } else {
            0
        }
    }

    /// Each server's red number for the rail (drawn every frame), counted as
    /// [`Self::guild_mentions`] counts it, but from the few channels that have
    /// mentions rather than by looking up each of every server's channels
    /// (thousands of lookups a frame on a big account). Counts what a server
    /// lists among its channels, like `guild_channel_ids`.
    pub fn mentions_by_guild(&self) -> HashMap<Id, u32> {
        let mut out = HashMap::new();
        let mut bases: HashMap<Id, Option<u64>> = HashMap::new();
        for (ch, _) in self.read_states.iter().filter(|(_, rs)| rs.mentions > 0) {
            let Some(c) = self.channels.get(ch) else { continue };
            let Some(gid) = c.guild_id else { continue };
            if !self.guilds.get(&gid).is_some_and(|g| g.channels.contains(ch)) {
                continue;
            }
            let base = *bases.entry(gid).or_insert_with(|| self.base_perms(gid));
            let n = self.countable_mentions(c, base);
            if n > 0 {
                *out.entry(gid).or_default() += n;
            }
        }
        out
    }

    /// CHANNEL_INFO (the answer to op 43): every voice channel's status and
    /// call start time in one server, replacing what was known there.
    pub fn channel_info(&mut self, d: &Value) {
        let Some(g) = Id::from_value(&d["guild_id"]) else { return };
        let (mut status, mut live) = (HashMap::new(), HashSet::new());
        for c in d["channels"].as_array().into_iter().flatten() {
            let Some(id) = Id::from_value(&c["id"]) else { continue };
            if let Some(text) = c["status"].as_str().filter(|s| !s.is_empty()) {
                status.insert(id, (text.to_string(), plain_voice_status(text)));
            }
            if !c["voice_start_time"].is_null() {
                live.insert(id);
            }
        }
        self.voice_status.insert(g, status);
        self.voice_live.insert(g, live);
    }

    /// VOICE_CHANNEL_STATUS_UPDATE: a voice channel's status set or cleared.
    pub fn voice_status_update(&mut self, d: &Value) {
        let (Some(g), Some(id)) = (Id::from_value(&d["guild_id"]), Id::from_value(&d["id"])) else { return };
        let statuses = self.voice_status.entry(g).or_default();
        match d["status"].as_str().filter(|s| !s.is_empty()) {
            Some(text) => statuses.insert(id, (text.to_string(), plain_voice_status(text))),
            None => statuses.remove(&id),
        };
    }

    /// VOICE_CHANNEL_START_TIME_UPDATE: a call in a voice channel began or ended.
    pub fn voice_start_time_update(&mut self, d: &Value) {
        let (Some(g), Some(id)) = (Id::from_value(&d["guild_id"]), Id::from_value(&d["id"])) else { return };
        let live = self.voice_live.entry(g).or_default();
        if d["voice_start_time"].is_null() {
            live.remove(&id);
        } else {
            live.insert(id);
        }
    }

    /// A voice channel's status as shown, if it has one.
    pub fn voice_status_of(&self, c: &Channel) -> Option<&str> {
        self.voice_status_entry(c).map(|(_, shown)| shown.as_str())
    }

    /// A voice channel's status as Discord sent it (what its editor starts from).
    pub fn voice_status_raw(&self, c: &Channel) -> Option<&str> {
        self.voice_status_entry(c).map(|(raw, _)| raw.as_str())
    }

    fn voice_status_entry(&self, c: &Channel) -> Option<&(String, String)> {
        let g = c.guild_id.filter(|_| c.kind == channel_kind::GUILD_VOICE)?;
        self.voice_status.get(&g)?.get(&c.id)
    }

    /// A voice channel has a call going on.
    pub fn voice_is_live(&self, c: &Channel) -> bool {
        c.kind == channel_kind::GUILD_VOICE && c.guild_id.and_then(|g| self.voice_live.get(&g)).is_some_and(|l| l.contains(&c.id))
    }

    /// Mark a channel read locally. Returns the message to ack, if it changed.
    pub fn mark_read(&mut self, ch: Id) -> Option<Id> {
        let last = self.channels.get(&ch)?.last_message_id?;
        let rs = self.read_states.entry(ch).or_default();
        if rs.last_read.is_some_and(|r| r >= last) && rs.mentions == 0 {
            return None;
        }
        rs.last_read = Some(last);
        rs.mentions = 0;
        Some(last)
    }

    /// Mark unread from `msg` (inclusive).
    pub fn mark_unread_from(&mut self, ch: Id, msg: Id) {
        let rs = self.read_states.entry(ch).or_default();
        rs.last_read = Some(Id(msg.0.saturating_sub(1)));
    }

    /// Does `m` ping you, as Discord counts it (the red badge, "Only
    /// @mentions"): every message in a DM you haven't muted, a direct @mention,
    /// and @everyone / @here or one of your roles unless the server's
    /// "Suppress …" setting is on.
    pub fn pings_me(&self, m: &Message) -> bool {
        let Some(me) = self.me_id() else { return false };
        if m.author.id == me {
            return false;
        }
        let direct = m.mentions.iter().any(|u| u.id == me);
        // A DM or group DM: every message, unless it's muted (then only real
        // mentions), as in Discord's read states.
        let Some(g) = m.guild_id else { return direct || m.mention_everyone || !self.channel_muted(m.channel_id) };
        let n = self.guild_notify.get(&g);
        direct
            || (m.mention_everyone && !n.is_some_and(|n| n.suppress_everyone))
            || (!n.is_some_and(|n| n.suppress_roles) && self.my_roles.get(&g).is_some_and(|r| m.mention_roles.iter().any(|id| r.contains(id))))
    }

    /// Whether `m` alerts you (sound, notification), from your notification
    /// settings as Discord applies them: nothing from muted channels, categories
    /// or servers; in a server, the level from [`notify_level_for`].
    pub fn should_alert(&self, m: &Message) -> bool {
        if self.me_id().is_none_or(|me| m.author.id == me) {
            return false;
        }
        if self.channel_muted(m.channel_id) || m.guild_id.is_some_and(|g| self.guild_muted(g)) {
            return false;
        }
        if m.guild_id.is_none() {
            return true;
        }
        match self.notify_level_for(m.channel_id) {
            0 => true,
            1 => self.pings_me(m),
            _ => false,
        }
    }

    /// The notification level for `ch` (0 all messages, 1 only @mentions,
    /// 2 nothing), worked out as Discord does: the channel's own override, then
    /// its category's (a thread: its channel's, then that category's), then the
    /// server's setting, then the server's default. A thread you haven't joined
    /// alerts at most for @mentions.
    pub fn notify_level_for(&self, ch: Id) -> u8 {
        if let Some(level) = self.thread_level(ch) {
            return level;
        }
        let c = self.channels.get(&ch);
        let parent = c.and_then(|c| c.parent_id);
        let grand = parent.and_then(|p| self.channels.get(&p)).and_then(|p| p.parent_id);
        let own = [Some(ch), parent, grand].into_iter().flatten().find_map(|id| self.channel_notify.get(&id).copied().filter(|n| *n <= 2));
        let g = c.and_then(|c| c.guild_id);
        let level = own
            .or_else(|| g.and_then(|g| self.notify_level.get(&g).copied().filter(|n| *n <= 2)))
            .or_else(|| g.and_then(|g| self.default_notify.get(&g).copied().filter(|n| *n <= 1)))
            .unwrap_or(1);
        let unjoined_thread = c.is_some_and(|c| channel_kind::is_thread(c.kind)) && !self.joined_threads.contains(&ch);
        if unjoined_thread {
            level.max(1)
        } else {
            level
        }
    }

    /// Is `ch` muted: by itself, through its category, or (a thread) through
    /// its channel or that channel's category? A timed mute that has run out
    /// doesn't count (Discord checks the end time itself).
    pub fn channel_muted(&self, ch: Id) -> bool {
        let muted = |id: Id| self.muted_channels.contains(&id) && !mute_ran_out(self.channel_mute_until.get(&id));
        let parent = self.channels.get(&ch).and_then(|c| c.parent_id);
        let grand = parent.and_then(|p| self.channels.get(&p)).and_then(|p| p.parent_id);
        self.thread_muted(ch) || [Some(ch), parent, grand].into_iter().flatten().any(muted)
    }

    /// Is the server muted (and not a timed mute that has run out)?
    pub fn guild_muted(&self, g: Id) -> bool {
        self.muted_guilds.contains(&g) && !mute_ran_out(self.guild_notify.get(&g).and_then(|n| n.mute_until.as_ref()))
    }

    pub fn message_ack(&mut self, v: &Value) {
        let Some(ch) = Id::from_value(&v["channel_id"]) else { return };
        let rs = self.read_states.entry(ch).or_default();
        let id = Id::from_value(&v["message_id"]);
        // Like Discord's ReadStateStore: only a manual ack ("Mark Unread",
        // here or on another device) moves the marker back. Otherwise an
        // ack's echo arriving after a newer one (RustCord's: acks go out while
        // messages keep coming) made a channel you were reading unread again.
        let manual = v["manual"].as_bool().unwrap_or(false);
        if !manual && id.is_some_and(|id| rs.last_read.is_some_and(|r| id < r)) {
            return;
        }
        rs.last_read = id.or(rs.last_read);
        rs.mentions = v["mention_count"].as_u64().unwrap_or(0) as u32;
    }

    pub fn apply_guild_settings(&mut self, s: &Value) {
        let Some(gid) = Id::from_value(&s["guild_id"]) else {
            // The private settings (no server): which DMs are pinned or muted.
            for o in s["channel_overrides"].as_array().into_iter().flatten() {
                if let Some(ch) = Id::from_value(&o["channel_id"]) {
                    if o["muted"].as_bool() == Some(true) {
                        self.muted_channels.insert(ch);
                    } else {
                        self.muted_channels.remove(&ch);
                    }
                    match o["mute_config"]["end_time"].as_str() {
                        Some(end) => self.channel_mute_until.insert(ch, end.to_string()),
                        None => self.channel_mute_until.remove(&ch),
                    };
                    let flags = o["flags"].as_u64().unwrap_or(0);
                    self.dm_flags.insert(ch, flags);
                    if flags & DM_PINNED != 0 {
                        self.pinned_dms.insert(ch);
                    } else {
                        self.pinned_dms.remove(&ch);
                    }
                }
            }
            return;
        };
        if s["muted"].as_bool() == Some(true) {
            self.muted_guilds.insert(gid);
        } else {
            self.muted_guilds.remove(&gid);
        }
        if s["hide_muted_channels"].as_bool() == Some(true) {
            self.hide_muted.insert(gid);
        } else {
            self.hide_muted.remove(&gid);
        }
        if let Some(n) = s["message_notifications"].as_u64() {
            self.notify_level.insert(gid, n as u8);
        }
        self.guild_notify.insert(
            gid,
            GuildNotify {
                suppress_everyone: s["suppress_everyone"].as_bool().unwrap_or(false),
                suppress_roles: s["suppress_roles"].as_bool().unwrap_or(false),
                highlights: s["notify_highlights"].as_u64().unwrap_or(0) as u8,
                mute_events: s["mute_scheduled_events"].as_bool().unwrap_or(false),
                mobile_push: s["mobile_push"].as_bool().unwrap_or(true),
                flags: s["flags"].as_u64().unwrap_or(0),
                mute_until: s["mute_config"]["end_time"].as_str().map(String::from),
            },
        );
        for o in s["channel_overrides"].as_array().into_iter().flatten() {
            if let Some(ch) = Id::from_value(&o["channel_id"]) {
                self.channel_flags.insert(ch, o["flags"].as_u64().unwrap_or(0));
                if o["muted"].as_bool() == Some(true) {
                    self.muted_channels.insert(ch);
                } else {
                    self.muted_channels.remove(&ch);
                }
                match o["mute_config"]["end_time"].as_str() {
                    Some(end) => self.channel_mute_until.insert(ch, end.to_string()),
                    None => self.channel_mute_until.remove(&ch),
                };
                match o["message_notifications"].as_u64() {
                    Some(n @ 0..=2) => {
                        self.channel_notify.insert(ch, n as u8);
                    }
                    _ => {
                        self.channel_notify.remove(&ch);
                    }
                }
            }
        }
    }

    /// A copy of `guild`'s notification settings, to put back with
    /// [`Self::restore_notify`].
    pub fn notify_snapshot(&self, guild: Id) -> NotifySnapshot {
        let channels = self.guilds.get(&guild).map(|g| g.channels.as_slice()).unwrap_or_default();
        NotifySnapshot {
            guild,
            muted: self.muted_guilds.contains(&guild),
            hide_muted: self.hide_muted.contains(&guild),
            level: self.notify_level.get(&guild).copied(),
            notify: self.guild_notify.get(&guild).cloned(),
            channels: channels
                .iter()
                .map(|c| (*c, self.channel_flags.get(c).copied(), self.muted_channels.contains(c), self.channel_mute_until.get(c).cloned(), self.channel_notify.get(c).copied()))
                .collect(),
        }
    }

    /// Put a server's notification settings back as they were.
    pub fn restore_notify(&mut self, s: NotifySnapshot) {
        fn put<K: std::hash::Hash + Eq, V>(map: &mut HashMap<K, V>, k: K, v: Option<V>) {
            match v {
                Some(v) => map.insert(k, v),
                None => map.remove(&k),
            };
        }
        fn mark(set: &mut HashSet<Id>, id: Id, on: bool) {
            if on {
                set.insert(id);
            } else {
                set.remove(&id);
            }
        }
        let g = s.guild;
        mark(&mut self.muted_guilds, g, s.muted);
        mark(&mut self.hide_muted, g, s.hide_muted);
        put(&mut self.notify_level, g, s.level);
        put(&mut self.guild_notify, g, s.notify);
        for (c, flags, muted, until, level) in s.channels {
            put(&mut self.channel_flags, c, flags);
            mark(&mut self.muted_channels, c, muted);
            put(&mut self.channel_mute_until, c, until);
            put(&mut self.channel_notify, c, level);
        }
    }

    /// Show a friend-list change before Discord makes it: accepting a
    /// request makes a friend, adding someone sends a request, and removing
    /// drops whatever there was. Gives back what was there, for
    /// [`Self::restore_relationship`].
    pub fn my_relationship(&mut self, user: Id, add: bool) -> Option<Relationship> {
        let before = self.relationships.get(&user).cloned();
        if !add {
            self.relationships.remove(&user);
            return before;
        }
        match before.as_ref().map(|r| r.kind) {
            // Their request, accepted.
            Some(3) => {
                if let Some(r) = self.relationships.get_mut(&user) {
                    r.kind = 1;
                    r.since = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
                }
            }
            // A new request from you.
            None => {
                let rel = Relationship { id: user, kind: 4, user_ignored: false, nickname: None, user: self.users.get(&user).cloned(), since: None };
                self.relationships.insert(user, rel);
            }
            _ => {}
        }
        before
    }

    /// Put a friend-list entry back as it was before [`Self::my_relationship`].
    pub fn restore_relationship(&mut self, user: Id, before: Option<Relationship>) {
        match before {
            Some(r) => self.relationships.insert(user, r),
            None => self.relationships.remove(&user),
        };
    }

    // ---- member list & voice ----------------------------------------------

    /// The member list id for a guild channel.
    pub fn list_id_for(&self, channel: Id) -> Option<(Id, String)> {
        let c = self.channels.get(&self.member_list_channel(channel))?;
        let gid = c.guild_id?;
        let everyone = self.guilds.get(&gid)?.guild.roles.iter().find(|r| r.id == gid).map(Role::permission_bits).unwrap_or(0);
        Some((gid, member_list_id(everyone, &c.permission_overwrites)))
    }

    /// The channel whose member list `channel` shows: a thread (a forum post
    /// too) shows its parent's, the channel its permissions come from (#264:
    /// the thread's own came up empty).
    pub fn member_list_channel(&self, channel: Id) -> Id {
        self.channels.get(&channel).filter(|c| channel_kind::is_thread(c.kind)).and_then(|c| c.parent_id).unwrap_or(channel)
    }

    /// GUILD_MEMBER_LIST_UPDATE: SYNC / INSERT / UPDATE / DELETE / INVALIDATE.
    pub fn member_list_update(&mut self, v: &Value) {
        let Some(gid) = Id::from_value(&v["guild_id"]) else { return };
        let Some(list_id) = v["id"].as_str() else { return };
        let mut fresh_presences = Vec::new();
        // Members this update brings: only theirs go into the shared member
        // cache. The rest of the list is as old as the op that brought it,
        // and copying it back each time undid newer GUILD_MEMBER_UPDATEs.
        let mut fresh_members = Vec::new();
        let list = self.member_lists.entry((gid, list_id.to_string())).or_default();
        if let Some(n) = v["member_count"].as_u64() {
            list.member_count = n as u32;
        }
        if let Some(n) = v["online_count"].as_u64() {
            list.online_count = n as u32;
        }
        if let Some(groups) = v["groups"].as_array() {
            list.group_counts = groups
                .iter()
                .filter_map(|g| {
                    let id = g["id"].as_str().map(String::from).or_else(|| Id::from_value(&g["id"]).map(|i| i.to_string()))?;
                    Some((id, g["count"].as_u64().unwrap_or(0) as u32))
                })
                .collect();
        }
        // A list has a row per member and per group heading; an index past
        // that (plus slack for counts that lag behind) is not one to grow to.
        let max_len = list.member_count as usize + list.group_counts.len() + 1024;
        let index = |v: &Value| v.as_u64().map_or(0, |n| n.min(max_len as u64) as usize);
        for op in v["ops"].as_array().into_iter().flatten() {
            match op["op"].as_str().unwrap_or("") {
                "SYNC" => {
                    let start = index(&op["range"][0]);
                    for (i, item) in op["items"].as_array().into_iter().flatten().enumerate() {
                        let idx = start + i;
                        if idx >= max_len {
                            break;
                        }
                        if list.items.len() <= idx {
                            list.items.resize(idx + 1, None);
                        }
                        list.items[idx] = parse_list_item(item);
                        fresh_members.extend(list_member(&list.items[idx]));
                    }
                }
                "INSERT" => {
                    let idx = index(&op["index"]).min(list.items.len());
                    list.items.insert(idx, parse_list_item(&op["item"]));
                    fresh_members.extend(list_member(&list.items[idx]));
                }
                "UPDATE" => {
                    let idx = index(&op["index"]);
                    if idx >= max_len {
                        continue;
                    }
                    if list.items.len() <= idx {
                        list.items.resize(idx + 1, None);
                    }
                    list.items[idx] = parse_list_item(&op["item"]);
                    fresh_members.extend(list_member(&list.items[idx]));
                }
                "DELETE" => {
                    let idx = index(&op["index"]);
                    if idx < list.items.len() {
                        list.items.remove(idx);
                    }
                }
                "INVALIDATE" => {
                    let (a, b) = (index(&op["range"][0]), index(&op["range"][1]));
                    for slot in list.items.iter_mut().take(b.saturating_add(1)).skip(a) {
                        *slot = None;
                    }
                }
                _ => {}
            }
        }
        // Keep the shared presence/user caches warm from the list.
        for item in list.items.iter().flatten() {
            if let ListItem::Member { user, presence, .. } = item {
                fresh_presences.push((user.clone(), presence.clone()));
            }
        }
        for (u, p) in fresh_presences {
            // People RustCord already tracks get live PRESENCE_UPDATEs; the list's
            // copy is this server's view and mustn't replace theirs.
            if !self.presence_ts.contains_key(&u.id) && (p.status != "offline" || self.presences.contains_key(&u.id)) {
                self.presences.insert(u.id, p);
            }
            self.users.entry(u.id).or_insert(u);
        }
        for (uid, info) in fresh_members {
            self.members.insert((gid, uid), info);
        }
    }

    /// Remember a member object (`{user, nick, roles}`) from any event.
    pub fn remember_member(&mut self, guild: Id, m: &Value) {
        let Some(uid) = Id::from_value(&m["user"]["id"]).or_else(|| Id::from_value(&m["user_id"])) else { return };
        self.members.insert((guild, uid), MemberInfo { nick: m["nick"].as_str().map(String::from), roles: ids(&m["roles"]), styles: member_styles(m) });
    }

    /// The display name style `user` set for `guild`, when they set one.
    pub fn member_style(&self, guild: Option<Id>, user: Id) -> Option<&DisplayNameStyle> {
        self.members.get(&(guild?, user))?.styles.as_ref()
    }

    /// Authors in a server's messages RustCord has no member info for yet.
    pub fn unknown_members(&self, guild: Id, msgs: &[Message]) -> Vec<Id> {
        let mut out: Vec<Id> = msgs
            .iter()
            .filter(|m| m.member.is_none() && !m.author.bot && !self.members.contains_key(&(guild, m.author.id)))
            .map(|m| m.author.id)
            .collect();
        out.sort();
        out.dedup();
        out.retain(|u| !self.members_requested.contains(&(guild, *u)));
        out
    }

    /// The voice channel `user` is in (in servers you share), if any.
    pub fn voice_channel_of(&self, user: Id) -> Option<Id> {
        self.voice.iter().find(|(_, users)| users.contains(&user)).map(|(c, _)| *c)
    }

    /// A voice state (VOICE_STATE_UPDATE): where someone is, and their
    /// mute / deafen / stream / camera flags.
    pub fn voice_state_update(&mut self, v: &Value) {
        self.voice_state_in(Id::from_value(&v["guild_id"]), v);
    }

    /// A voice state of `guild` (READY and READY_SUPPLEMENTAL list them per
    /// server, without the server's id; `None` for a DM or group call, or to
    /// go by the channel's server). Like Discord's VoiceStateStore, it moves
    /// the person within that server only: a bot can be in a call in each
    /// server, and leaving one doesn't take it out of the others.
    pub fn voice_state_in(&mut self, guild: Option<Id>, v: &Value) {
        let Some(user) = Id::from_value(&v["user_id"]) else { return };
        let channel = Id::from_value(&v["channel_id"]);
        let guild = guild.or_else(|| channel.and_then(|c| self.channels.get(&c)).and_then(|c| c.guild_id));
        let before = match channel {
            Some(ch) => self.voice_at.insert((guild, user), ch),
            None => self.voice_at.remove(&(guild, user)),
        };
        if before != channel {
            if let Some(old) = before {
                self.leave_voice_channel(old, user);
            }
        }
        if let Some(ch) = channel {
            let list = self.voice.entry(ch).or_default();
            if !list.contains(&user) {
                list.push(user);
            }
            let flag = |k: &str| v[k].as_bool().unwrap_or(false);
            self.voice_flags.insert(
                (ch, user),
                VoiceFlags {
                    muted: flag("self_mute") || flag("mute"),
                    deafened: flag("self_deaf") || flag("deaf"),
                    server_muted: flag("mute") || flag("deaf"),
                    server_mute: flag("mute"),
                    server_deaf: flag("deaf"),
                    streaming: flag("self_stream"),
                    video: flag("self_video"),
                    suppress: flag("suppress"),
                    hand_at: v["request_to_speak_timestamp"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map_or(0, |t| t.timestamp_millis().max(1)),
                },
            );
        }
        let member = &v["member"];
        if let Ok(m) = User::deserialize(&member["user"]) {
            if !m.username.is_empty() {
                if let Some(g) = Id::from_value(&v["guild_id"]) {
                    let info = MemberInfo { nick: member["nick"].as_str().map(str::to_string), roles: ids(&member["roles"]), styles: member_styles(member) };
                    self.members.insert((g, m.id), info);
                }
                self.users.insert(m.id, m);
            }
        }
    }

    /// USER_UPDATE for your own account (a change made on another device).
    pub fn own_user_update(&mut self, v: &Value) {
        if Id::from_value(&v["id"]).is_none() || Id::from_value(&v["id"]) != self.me_id() {
            return;
        }
        if let Ok(u) = User::deserialize(v) {
            self.users.insert(u.id, u.clone());
            self.me = Some(u);
        }
        if let Some(c) = AccountChecks::from_user(v) {
            self.account_checks = Some(c);
            self.account_email = v["email"].as_str().map(String::from);
            self.account_mfa = v["mfa_enabled"].as_bool().unwrap_or(false);
        }
    }

    /// A join request of yours (READY's `guild_join_requests`, the
    /// GUILD_JOIN_REQUEST_* events' `request`, or a PUT's answer).
    pub fn join_request_update(&mut self, v: &Value) {
        let Some(g) = Id::from_value(&v["guild_id"]) else { return };
        if Id::from_value(&v["user_id"]).is_some_and(|u| Some(u) != self.me_id()) {
            return;
        }
        let r = JoinRequest::from_value(v);
        if r.done() {
            self.join_requests.remove(&g);
        } else {
            self.join_requests.insert(g, r);
        }
    }

    /// A server you applied to (an entry of /users/@me/join-request-guilds,
    /// a verification form's or an invite's `guild`).
    pub fn join_request_guild_update(&mut self, v: &Value) {
        if let Some(g) = Id::from_value(&v["id"]) {
            self.join_request_guilds.insert(g, JoinGuild::from_value(v));
        }
    }

    /// The servers you applied to and aren't in (Discord's pending
    /// applications folder), oldest application first.
    pub fn pending_applications(&self) -> Vec<Id> {
        let mut ids: Vec<(Id, Id)> = self.join_requests.iter().filter(|(g, _)| !self.guilds.contains_key(g)).map(|(g, r)| (r.id.unwrap_or(*g), *g)).collect();
        ids.sort_unstable();
        ids.into_iter().map(|(_, g)| g).collect()
    }

    /// Whether `gid` holds you at its rules screening (Discord web's
    /// `isPending` with MEMBER_VERIFICATION_GATE_ENABLED): sending, reacting
    /// and joining voice open the form instead.
    pub fn screening(&self, gid: Id) -> bool {
        self.my_member.get(&gid).is_some_and(|m| m.pending) && self.guilds.get(&gid).is_some_and(|g| g.guild.has_feature("MEMBER_VERIFICATION_GATE_ENABLED"))
    }

    /// Why you can't talk in `gid` yet, if anything stops you: Discord
    /// web's GuildVerificationStore check, then its text area notice order.
    pub fn send_gate(&self, gid: Id, now_ms: i64) -> Option<SendGate> {
        let g = &self.guilds.get(&gid)?.guild;
        let me = self.me.as_ref()?;
        let mine = self.my_member.get(&gid);
        let level = g.verification_level;
        let role_gate = g.verification_role_id;
        let mut gates = Vec::new();
        let checked = (level > 0 || role_gate.is_some()) && g.owner_id != Some(me.id) && !mine.is_some_and(|m| m.flags & 4 != 0);
        if let (true, Some(account)) = (checked, self.account_checks) {
            let missing_role = role_gate.filter(|r| mine.is_some() && !self.my_roles.get(&gid).is_some_and(|mine| mine.contains(r)));
            if level > 0 && !account.phone {
                // Members holding a role of their own skip the checks, except
                // where a verification role or onboarding (for members who
                // joined after 2 December 2022) decides instead.
                const ONBOARDING_CUTOFF_MS: i64 = 1_669_939_200_000;
                let exempt = mine.is_some_and(|m| {
                    let onboarding = g.has_feature("GUILD_ONBOARDING_EVER_ENABLED") && m.joined_ms >= ONBOARDING_CUTOFF_MS;
                    let own_role = self.my_roles.get(&gid).is_some_and(|roles| roles.iter().any(|r| g.roles.iter().any(|gr| gr.id == *r && !gr.managed)));
                    role_gate.is_none() && !onboarding && own_role
                });
                if !exempt {
                    let staff = me.public_flags & 1 != 0;
                    let account_deadline = me.id.timestamp_ms() as i64 + ACCOUNT_AGE_MINUTES * 60_000;
                    let member_deadline = mine.map_or(0, |m| m.joined_ms) + MEMBER_AGE_MINUTES * 60_000;
                    if !account.claimed {
                        gates.push(SendGate::NotClaimed);
                    }
                    if !staff {
                        if level >= 4 {
                            gates.push(SendGate::Phone);
                        }
                        if !account.verified {
                            gates.push(SendGate::Email);
                        }
                        if level >= 3 && mine.is_some_and(|m| m.joined_ms > 0) && member_deadline > now_ms {
                            gates.push(SendGate::NewMember(member_deadline));
                        }
                        if level >= 2 && account_deadline > now_ms {
                            gates.push(SendGate::NewAccount(account_deadline));
                        }
                    }
                }
            }
            if let Some(r) = missing_role {
                gates.push(SendGate::MissingRole(r));
            }
        }
        if gates.first() == Some(&SendGate::NotClaimed) {
            return Some(SendGate::NotClaimed);
        }
        if self.screening(gid) {
            return Some(match self.join_requests.get(&gid).map(|r| r.status.as_str()) {
                Some("SUBMITTED") => SendGate::Submitted,
                Some("REJECTED") => SendGate::Rejected,
                _ => SendGate::Screening,
            });
        }
        // The notice's order: role, phone, email, member age, account age.
        let rank = |g: &SendGate| match g {
            SendGate::MissingRole(_) => 0,
            SendGate::Phone => 1,
            SendGate::Email => 2,
            SendGate::NewMember(_) => 3,
            SendGate::NewAccount(_) => 4,
            _ => 5,
        };
        gates.into_iter().min_by_key(rank)
    }

    /// STAGE_INSTANCE_CREATE / _UPDATE (and a server's `stage_instances`).
    pub fn stage_instance_update(&mut self, v: &Value) {
        let Some(channel) = Id::from_value(&v["channel_id"]) else { return };
        let topic = v["topic"].as_str().unwrap_or_default().to_string();
        let privacy_level = v["privacy_level"].as_u64().unwrap_or(2) as u8;
        self.stage_instances.insert(channel, StageInstance { guild: Id::from_value(&v["guild_id"]), topic, privacy_level });
    }

    /// STAGE_INSTANCE_DELETE: the Stage ended.
    pub fn stage_instance_delete(&mut self, v: &Value) {
        if let Some(channel) = Id::from_value(&v["channel_id"]) {
            self.stage_instances.remove(&channel);
        }
    }

    /// Takes `user` out of a voice channel's list, with their flags there.
    fn leave_voice_channel(&mut self, channel: Id, user: Id) {
        if let Some(list) = self.voice.get_mut(&channel) {
            list.retain(|u| *u != user);
            if list.is_empty() {
                self.voice.remove(&channel);
            }
        }
        self.voice_flags.remove(&(channel, user));
    }

    /// Mute / deafen / stream / camera flags of `user` in `channel` (all off
    /// when they aren't there).
    pub fn voice_flags_in(&self, channel: Id, user: Id) -> VoiceFlags {
        self.voice_flags.get(&(channel, user)).copied().unwrap_or_default()
    }

    /// People in voice channels of `guild` RustCord has no user / member info for.
    pub fn unknown_voice_members(&self, guild: Id) -> Vec<Id> {
        let gs = match self.guilds.get(&guild) {
            Some(gs) => gs,
            None => return Vec::new(),
        };
        let mut out: Vec<Id> = gs
            .channels
            .iter()
            .filter_map(|c| self.voice.get(c))
            .flatten()
            .copied()
            .filter(|u| (!self.users.contains_key(u) || !self.members.contains_key(&(guild, *u))) && !self.members_requested.contains(&(guild, *u)))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    // ---- presence & friends -----------------------------------------------

    /// A PRESENCE_UPDATE, or one entry of READY_SUPPLEMENTAL's presences.
    pub fn presence_update(&mut self, v: &Value) {
        if let Ok(u) = User::deserialize(&v["user"]) {
            if !u.username.is_empty() && Some(u.id) != self.me_id() {
                self.users.insert(u.id, u);
            }
        }
        self.put_presence(v);
    }

    /// Someone has a presence per shared server plus one as a friend, and
    /// they can differ (a server can hide activities). Discord shows the most
    /// recently processed copy and, on a tie, the first one it got — servers
    /// come before friends. (Checked against the web client.)
    fn put_presence(&mut self, v: &Value) {
        let Some((id, p)) = parse_presence(v) else { return };
        if Some(id) == self.me_id() {
            return;
        }
        let old = self.presence_ts.get(&id).copied();
        let ts = match v["processed_at_timestamp"].as_u64() {
            Some(ts) if old.is_some_and(|old| ts <= old) => return,
            Some(ts) => ts,
            // Unstamped: it's live, so it applies (keeping the last stamp).
            None => old.unwrap_or(0),
        };
        self.presence_ts.insert(id, ts);
        self.presences.insert(id, p);
    }

    /// `status_of`, but "mobile" when they're online only on their phone
    /// (what the status dot draws).
    pub fn dot_status(&self, user: Id) -> &str {
        match self.presences.get(&user) {
            Some(p) if Some(user) != self.me_id() && p.on_mobile() => "mobile",
            _ => self.status_of(user),
        }
    }

    pub fn status_of(&self, user: Id) -> &str {
        if Some(user) == self.me_id() {
            return if self.my_status == "invisible" { "offline" } else { &self.my_status };
        }
        self.presences.get(&user).map_or("offline", |p| p.status.as_str())
    }

    /// RELATIONSHIP_ADD / RELATIONSHIP_UPDATE. An update replaces the
    /// nickname (one it lacks is gone, as in Discord's store); the user,
    /// `since` and `user_ignored` it leaves out stay as they were.
    pub fn relationship_add(&mut self, v: &Value) {
        if let Ok(mut rel) = Relationship::deserialize(v) {
            if let Some(u) = &rel.user {
                self.users.insert(u.id, u.clone());
            }
            if let Some(old) = self.relationships.get(&rel.id) {
                if rel.user.is_none() {
                    rel.user = old.user.clone();
                }
                if v.get("since").is_none() {
                    rel.since = old.since.clone();
                }
                if v.get("user_ignored").is_none() {
                    rel.user_ignored = old.user_ignored;
                }
            }
            self.relationships.insert(rel.id, rel);
        }
    }

    /// One of GET /friend-suggestions's entries, or FRIEND_SUGGESTION_CREATE's.
    /// False when it's someone already suggested (or unreadable).
    pub fn friend_suggestion_add(&mut self, v: &Value) -> bool {
        let Ok(user) = User::deserialize(&v["suggested_user"]) else { return false };
        if self.friend_suggestions.contains_key(&user.id) {
            return false;
        }
        let name = v["reasons"].get(0).and_then(|r| r["name"].as_str()).filter(|n| !n.is_empty()).map(String::from);
        self.users.entry(user.id).or_insert_with(|| user.clone());
        self.friend_suggestions.insert(user.id, FriendSuggestion { user, name });
        true
    }

    /// GET /friend-suggestions answered: the list replaces what was there.
    pub fn load_friend_suggestions(&mut self, list: &Value) {
        self.friend_suggestions.clear();
        for s in list.as_array().into_iter().flatten() {
            self.friend_suggestion_add(s);
        }
        self.friend_suggestion_count = self.friend_suggestions.len();
    }

    /// FRIEND_SUGGESTION_DELETE (or an ignored suggestion).
    pub fn friend_suggestion_remove(&mut self, user: Id) {
        self.friend_suggestions.remove(&user);
        self.friend_suggestion_count = self.friend_suggestion_count.saturating_sub(1);
    }

    pub fn relationship_remove(&mut self, v: &Value) {
        if let Some(id) = Id::from_value(&v["id"]) {
            self.relationships.remove(&id);
        }
    }

    /// The servers with someone in one of their voice channels (for the
    /// rail, which asks once a frame rather than once per server).
    pub fn guilds_in_voice(&self) -> std::collections::HashSet<Id> {
        self.voice.iter().filter(|(_, users)| !users.is_empty()).filter_map(|(c, _)| self.channels.get(c)?.guild_id).collect()
    }

    /// Who is in a server's voice and stage channels, for its rail tooltip:
    /// (on stage, in voice, streaming), channels in list order. Like
    /// Discord's tooltip, someone streaming is counted only as streaming.
    pub fn guild_voice_users(&self, guild: Id) -> GuildVoiceUsers {
        let mut channels: Vec<&Channel> = self
            .voice
            .iter()
            .filter(|(_, users)| !users.is_empty())
            .filter_map(|(c, _)| self.channels.get(c))
            .filter(|c| c.guild_id == Some(guild))
            .collect();
        channels.sort_by_key(|c| (c.position, c.id));
        let mut out = GuildVoiceUsers::default();
        for c in channels {
            for &u in self.voice.get(&c.id).into_iter().flatten() {
                if self.voice_flags_in(c.id, u).streaming {
                    out.streaming.push(u);
                } else if c.kind == channel_kind::GUILD_STAGE_VOICE {
                    out.stage.push(u);
                } else {
                    out.voice.push(u);
                }
            }
        }
        out
    }

    pub fn incoming_requests(&self) -> usize {
        self.relationships.values().filter(|r| r.kind == 3).count()
    }

    pub fn sessions_replace(&mut self, v: &Value) {
        let list = v.as_array();
        let all = list.and_then(|a| a.iter().find(|s| s["session_id"] == "all")).or_else(|| list.and_then(|a| a.first()));
        if let Some(st) = all.and_then(|s| s["status"].as_str()) {
            self.my_status = st.to_string();
        }
        self.my_activities = own_activities(list.map_or(&[][..], Vec::as_slice), self.session_id.as_deref(), self.my_status == "invisible");
    }

    /// What someone is doing; for you, `my_activities`.
    pub fn activities_of(&self, user: Id) -> &[Activity] {
        if Some(user) == self.me_id() {
            return &self.my_activities;
        }
        self.presences.get(&user).map_or(&[][..], |p| p.activities.as_slice())
    }

    // ---- messages ---------------------------------------------------------

    /// Note that `channel` is being viewed, and keep the number of channels
    /// held in memory bounded by dropping the least recently viewed ones
    /// (their newest page stays on disk). Channels with unsent messages or
    /// with MessageLogger history are kept.
    pub fn touch_messages(&mut self, channel: Id) {
        let now = Instant::now();
        self.messages.entry(channel).or_default().viewed = Some(now);
        if self.messages.len() <= MAX_LOADED_CHANNELS {
            return;
        }
        let mut victims: Vec<(Instant, Id)> = self
            .messages
            .iter()
            .filter(|(id, cm)| **id != channel && !cm.loading && !cm.list.iter().any(keep_message))
            .map(|(id, cm)| (cm.viewed.unwrap_or(now), *id))
            .collect();
        victims.sort();
        for (_, id) in victims.into_iter().take(self.messages.len() - MAX_LOADED_CHANNELS) {
            self.messages.remove(&id);
        }
    }

    /// Channels not drawn for [`UNVIEWED`] that history was scrolled back in keep
    /// only their newest [`MAX_MESSAGES_PER_CHANNEL`] (more come back a page
    /// at a time if you scroll up there again). Scrolling back used to keep
    /// every page loaded for as long as the channel stayed in memory. Kept
    /// all the same: today's messages, everything from `anchor` on (where
    /// you left the channel: going back there would otherwise page through
    /// history to find it again) and from the oldest unsent or
    /// MessageLogger-kept message on. Only channels [`COMPACT_SLACK`] over
    /// the cap are looked at, so this is next to free when called often.
    pub fn compact_unviewed(&mut self, anchor: impl Fn(Id) -> Option<Id>) {
        let today = today_start_id();
        let now = Instant::now();
        for (&id, cm) in self.messages.iter_mut() {
            // (Any pane drawing a channel marks it viewed each frame: the main
            // chat, a thread or call chat beside it, a DM preview.)
            let shown = cm.viewed.is_some_and(|v| now.saturating_duration_since(v) < UNVIEWED);
            if shown || cm.loading || cm.list.len() <= MAX_MESSAGES_PER_CHANNEL + COMPACT_SLACK {
                continue;
            }
            let mut cut = (cm.list.len() - MAX_MESSAGES_PER_CHANNEL).min(cm.list.partition_point(|m| m.id < today));
            if let Some(a) = anchor(id) {
                cut = cut.min(cm.list.partition_point(|m| m.id < a));
            }
            if let Some(k) = cm.list.iter().position(keep_message) {
                cut = cut.min(k);
            }
            if cut > 0 {
                cm.list.drain(..cut);
                cm.has_more = true;
            }
        }
    }

    pub fn message(&self, channel: Id, id: Id) -> Option<&Message> {
        let list = &self.messages.get(&channel)?.list;
        list.binary_search_by_key(&id, |m| m.id).ok().map(|i| &list[i])
    }

    pub fn message_mut(&mut self, channel: Id, id: Id) -> Option<&mut Message> {
        let list = &mut self.messages.get_mut(&channel)?.list;
        let i = list.binary_search_by_key(&id, |m| m.id).ok()?;
        Some(&mut list[i])
    }

    pub fn remove_message(&mut self, channel: Id, id: Id) {
        if let Some(cm) = self.messages.get_mut(&channel) {
            cm.list.retain(|m| m.id != id);
        }
    }

    /// Insert a live message. Ignored (returns false) if the channel's history
    /// hasn't been loaded yet, so RustCord never shows a channel with a gap.
    pub fn insert_message(&mut self, mut m: Message) -> bool {
        // Messages from channels that aren't open are dropped (and their
        // authors not remembered): on a big account that's most traffic.
        if !self.messages.get(&m.channel_id).is_some_and(|cm| cm.loaded) {
            return false;
        }
        self.keep_thread(&mut m);
        let Some(cm) = self.messages.get_mut(&m.channel_id) else { return false };
        // Reading history a jump left short of the present: a new message
        // isn't put after it (it would look like the next one), and the
        // present kept for Jump To Present is out of date now.
        if cm.newer && cm.list.binary_search_by_key(&m.id, |x| x.id).is_err() {
            cm.present.clear();
            return false;
        }
        self.users.insert(m.author.id, m.author.clone());
        // Replace RustCord's optimistic copy when the gateway echoes it back.
        if let Some(nonce) = m.nonce_string() {
            cm.list.retain(|x| !((x.meta.pending || x.meta.failed) && x.author.id == m.author.id && x.nonce_string().as_deref() == Some(nonce.as_str())));
        }
        match cm.list.binary_search_by_key(&m.id, |x| x.id) {
            Ok(i) => cm.list[i] = m,
            Err(i) => cm.list.insert(i, m),
        }
        // Bounded, but today's messages always stay, and so does anything
        // from the oldest unsent or MessageLogger-kept message on. Not in a
        // channel on screen: you may be reading what scrolling back loaded
        // (`compact_unviewed` trims it once you have left).
        let shown = cm.viewed.is_some_and(|v| v.elapsed() < UNVIEWED);
        if cm.list.len() > MAX_MESSAGES_PER_CHANNEL && !shown {
            let today = today_start_id();
            let older = cm.list.partition_point(|m| m.id < today);
            let kept = cm.list.iter().position(keep_message).unwrap_or(usize::MAX);
            let extra = (cm.list.len() - MAX_MESSAGES_PER_CHANNEL).min(older).min(kept);
            if extra > 0 {
                cm.list.drain(..extra);
                cm.has_more = true;
            }
        }
        true
    }

    /// Note the games `games` names (at most a few hundred are kept).
    pub fn learn_games(&mut self, games: &[discord::model::GameMention]) {
        if games.is_empty() {
            return;
        }
        if self.games.len() > 500 {
            self.games.clear();
        }
        for g in games {
            self.games.insert(g.id, (g.name.clone(), g.icon.clone()));
        }
    }

    /// A thread started from a message comes with it (archived ones too, which
    /// nothing else sends): keep it with the channels, for the message's
    /// thread card.
    fn keep_thread(&mut self, m: &mut Message) {
        if let Some(t) = m.thread.take() {
            self.channels.insert(t.id, *t);
        }
    }

    /// The authors, threads and games a REST page brings.
    fn learn_page(&mut self, msgs: &mut [Message]) {
        for m in msgs.iter_mut() {
            self.users.insert(m.author.id, m.author.clone());
            self.keep_thread(m);
        }
        for m in msgs.iter() {
            self.learn_games(&m.mention_games);
        }
    }

    /// A page of history (newest-first, as Discord sends it) put where it
    /// belongs: the newest or an older page, a newer one (below what a jump
    /// loaded), or the page around a jump's target.
    pub fn add_page(&mut self, channel: Id, page: Page, msgs: Vec<Message>) {
        match page {
            Page::Latest => self.add_history(channel, None, msgs),
            Page::Before(b) => self.add_history(channel, Some(b), msgs),
            Page::After(_) => self.add_newer(channel, msgs),
            Page::Around(target) => self.add_around(channel, target, msgs),
        }
    }

    /// The page around a jump's target. If it reaches the newest message, or
    /// what's loaded, it joins that; otherwise it replaces it (the newest kept aside
    /// for Jump To Present). Older and newer messages are left for later as
    /// Discord web decides: by where the target falls in the page.
    fn add_around(&mut self, channel: Id, target: Id, mut msgs: Vec<Message>) {
        self.learn_page(&mut msgs);
        let last = self.channels.get(&channel).and_then(|c| c.last_message_id);
        let cm = self.messages.entry(channel).or_default();
        cm.loading = false;
        cm.error = None;
        let (half, first_after) = (JUMP_PAGE / 2, JUMP_PAGE / 2 + JUMP_PAGE % 2);
        let mut ids: Vec<Id> = msgs.iter().map(|m| m.id).chain([target]).collect();
        ids.sort_unstable();
        ids.dedup();
        let at = ids.binary_search(&target).unwrap_or(0);
        let older = at + 1 >= first_after;
        let newer = msgs.len().saturating_sub(at) >= half && msgs.first().map(|m| m.id) != last;
        // It joins what's loaded when that reaches the newest message and
        // the two meet (or the page reaches the newest message itself).
        let first = cm.list.iter().find(|m| !(m.meta.pending || m.meta.failed)).map(|m| m.id);
        let meets = msgs.first().is_some_and(|m| first.is_some_and(|f| m.id >= f));
        let joins = (!newer || meets) && cm.loaded && !cm.from_cache && !cm.newer;
        if joins {
            if msgs.last().is_none_or(|m| cm.list.first().is_none_or(|f| m.id < f.id)) {
                cm.has_more = older;
            }
            cm.list = merge_page(std::mem::take(&mut cm.list), msgs);
        } else {
            if newer && !cm.newer && cm.loaded && !cm.from_cache {
                let sent = cm.list.iter().filter(|m| !(m.meta.pending || m.meta.failed));
                let n = sent.clone().count();
                cm.present = sent.skip(n.saturating_sub(PAGE)).cloned().collect();
            }
            if !newer {
                cm.present.clear();
            }
            cm.list.retain(|m| m.meta.pending || m.meta.failed);
            cm.list = merge_page(std::mem::take(&mut cm.list), msgs);
            cm.has_more = older;
            cm.newer = newer;
        }
        cm.loaded = true;
        cm.from_cache = false;
        cm.stale = false;
    }

    /// A page of messages after the newest a jump loaded. Once one comes back
    /// short (or with the channel's newest), the list reaches the present.
    fn add_newer(&mut self, channel: Id, mut msgs: Vec<Message>) {
        self.learn_page(&mut msgs);
        let last = self.channels.get(&channel).and_then(|c| c.last_message_id);
        let Some(cm) = self.messages.get_mut(&channel) else { return };
        cm.loading = false;
        cm.error = None;
        // Back at the present meanwhile (Jump To Present): not this page's place.
        if !cm.newer {
            return;
        }
        let empty = msgs.is_empty();
        let full = msgs.len() >= PAGE;
        cm.list = merge_page(std::mem::take(&mut cm.list), msgs);
        let newest = cm.list.iter().rev().find(|m| !(m.meta.pending || m.meta.failed)).map(|m| m.id);
        let behind = last.is_some_and(|l| newest.is_none_or(|n| n < l));
        // (Not once a page came back empty: the newest may have been deleted.)
        cm.newer = !empty && if full { last.is_none() || behind } else { behind };
        if !cm.newer {
            cm.present.clear();
        }
    }

    /// Jump To Present from history a jump left short of it: the newest
    /// messages kept aside, if nothing has arrived since. False: they have
    /// to be loaded again (the list is emptied for them).
    pub fn back_to_present(&mut self, channel: Id) -> bool {
        let Some(cm) = self.messages.get_mut(&channel).filter(|cm| cm.newer) else { return true };
        cm.newer = false;
        cm.list.retain(|m| m.meta.pending || m.meta.failed);
        let present = std::mem::take(&mut cm.present);
        cm.has_more = true;
        if present.is_empty() {
            return false;
        }
        cm.list = merge_page(std::mem::take(&mut cm.list), present);
        true
    }

    /// Merge a REST page (newest-first) into the cache.
    pub fn add_history(&mut self, channel: Id, before: Option<Id>, mut msgs: Vec<Message>) {
        self.learn_page(&mut msgs);
        let cm = self.messages.entry(channel).or_default();
        // An older page asked for before the list changed under it (Jump To
        // Present, a jump): it no longer joins on.
        if let Some(b) = before {
            if cm.list.first().is_some_and(|f| f.id != b) {
                cm.loading = false;
                return;
            }
        }
        // The newest page while a jump has the list further back: it's the
        // present to go back to, not part of what's shown.
        if before.is_none() && cm.newer {
            msgs.sort_unstable_by_key(|m| m.id);
            cm.present = msgs;
            cm.loading = false;
            cm.stale = false;
            return;
        }
        // The disk-cached page is replaced by the real one (it may have
        // messages deleted since).
        if before.is_none() && cm.from_cache {
            cm.list.retain(|m| m.meta.pending || m.meta.failed);
            cm.from_cache = false;
            cm.loaded = false;
        }
        if before.is_some() || !cm.loaded {
            cm.has_more = msgs.len() >= 50;
        }
        cm.loaded = true;
        cm.loading = false;
        cm.stale = false;
        cm.error = None;
        cm.list = merge_page(std::mem::take(&mut cm.list), msgs);
    }

    /// Name colour from the highest coloured role, like Discord.
    pub fn role_color(&self, guild: Option<Id>, roles: &[Id]) -> Option<u32> {
        let g = self.guilds.get(&guild?)?;
        g.guild
            .roles
            .iter()
            .filter(|r| r.color != 0 && roles.contains(&r.id))
            .max_by_key(|r| r.position)
            .map(|r| crate::ui::custom_color(r.color))
    }

    /// Role icon (image or Unicode emoji) of the highest role that has one.
    pub fn role_icon(&self, guild: Option<Id>, roles: &[Id]) -> Option<String> {
        let g = self.guilds.get(&guild?)?;
        let role = g
            .guild
            .roles
            .iter()
            .filter(|r| roles.contains(&r.id) && (r.icon.is_some() || r.unicode_emoji.is_some()))
            .max_by_key(|r| r.position)?;
        role.icon_url()
            .or_else(|| role.unicode_emoji.as_deref().map(crate::emoji::twemoji_url))
    }

    // ---- reactions --------------------------------------------------------

    pub fn reaction_event(&mut self, event: &str, v: &Value) {
        let (Some(ch), Some(mid)) = (Id::from_value(&v["channel_id"]), Id::from_value(&v["message_id"])) else { return };
        let mine = self.me_id().is_some() && Id::from_value(&v["user_id"]) == self.me_id();
        let emoji = ReactionEmoji::deserialize(&v["emoji"]).unwrap_or_default();
        let burst = v["burst"] == true || v["type"] == 1;
        let Some(m) = self.message_mut(ch, mid) else { return };
        match event {
            "MESSAGE_REACTION_ADD" => {
                count_reaction(m, emoji.clone(), true, mine, burst);
                // A Super Reaction brings its colours.
                let colors = v["burst_colors"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect::<Vec<_>>());
                if let (true, Some(colors), Some(r)) = (burst, colors.filter(|c| !c.is_empty()), m.reactions.iter_mut().find(|r| r.emoji.same(&emoji))) {
                    r.burst_colors = colors;
                }
            }
            "MESSAGE_REACTION_REMOVE" => count_reaction(m, emoji, false, mine, burst),
            "MESSAGE_REACTION_REMOVE_ALL" => m.reactions.clear(),
            "MESSAGE_REACTION_REMOVE_EMOJI" => m.reactions.retain(|r| !r.emoji.same(&emoji)),
            _ => {}
        }
    }

    /// Your reaction added or taken away at once, before Discord answers
    /// (its echo then changes nothing, since yours count once).
    pub fn my_reaction(&mut self, channel: Id, msg: Id, emoji: ReactionEmoji, add: bool, burst: bool) {
        if let Some(m) = self.message_mut(channel, msg) {
            count_reaction(m, emoji, add, true, burst);
        }
    }

    // ---- typing -----------------------------------------------------------

    pub fn typing_start(&mut self, v: &Value) {
        let (Some(ch), Some(user)) = (Id::from_value(&v["channel_id"]), Id::from_value(&v["user_id"])) else { return };
        if Some(user) == self.me_id() {
            return;
        }
        let friend_nick = self.is_dm_channel(ch).then(|| self.friend_nickname(user)).flatten();
        let name = v["member"]["nick"]
            .as_str()
            .or(friend_nick)
            .or_else(|| v["member"]["user"]["global_name"].as_str())
            .or_else(|| v["member"]["user"]["username"].as_str())
            .map(String::from)
            .or_else(|| self.users.get(&user).map(|u| u.display_name().to_string()))
            .unwrap_or_else(|| crate::i18n::tr("Someone").into());
        let list = self.typing.entry(ch).or_default();
        list.retain(|t| t.user != user);
        list.push(Typist { user, name, since: Instant::now() });
    }

    pub fn typing_stop(&mut self, channel: Id, user: Id) {
        if let Some(list) = self.typing.get_mut(&channel) {
            list.retain(|t| t.user != user);
        }
    }

    pub fn typing_names(&self, channel: Id) -> Vec<String> {
        self.typing
            .get(&channel)
            .map(|l| {
                l.iter()
                    .filter(|t| t.since.elapsed() < TYPING_TIMEOUT)
                    .map(|t| t.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// One reaction added to or taken from `m` (`mine`: yours, which counts
/// once however often it's reported).
fn count_reaction(m: &mut Message, emoji: ReactionEmoji, add: bool, mine: bool, burst: bool) {
    let pos = m.reactions.iter().position(|r| r.emoji.same(&emoji));
    match (add, pos) {
        (true, Some(i)) => {
            let r = &mut m.reactions[i];
            let me = if burst { &mut r.me_burst } else { &mut r.me };
            if !(mine && *me) {
                r.count += 1;
                *me |= mine;
                r.count_details.burst += u32::from(burst);
                r.count_details.normal = r.normal_count();
            }
        }
        (true, None) => m.reactions.push(Reaction {
            count: 1, me: mine && !burst, me_burst: mine && burst, emoji, burst_colors: Vec::new(),
            count_details: discord::model::ReactionCounts { normal: u32::from(!burst), burst: u32::from(burst) },
        }),
        (false, Some(i)) => {
            let r = &mut m.reactions[i];
            let count = if burst { r.count_details.burst } else { r.normal_count() };
            let me = if burst { &mut r.me_burst } else { &mut r.me };
            if count == 0 || (mine && !*me) {
                return;
            }
            *me &= !mine;
            r.count = r.count.saturating_sub(1);
            r.count_details.burst -= u32::from(burst);
            r.count_details.normal = r.normal_count();
            if r.count == 0 {
                m.reactions.remove(i);
            }
        }
        (false, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn late_echo_replaces_only_the_matching_failed_send() {
        let mut store = Store::default();
        let ch = Id(7);
        store.messages.entry(ch).or_default().loaded = true;
        let mut failed = Message { channel_id: ch, id: Id(1), nonce: Some(json!("451")), ..Default::default() };
        failed.author.id = Id(13);
        failed.meta.failed = true;
        store.insert_message(failed.clone());
        let mut echo = failed;
        echo.meta = Default::default();
        echo.id = Id(2);
        echo.nonce = Some(json!(451));
        echo.author.id = Id(14);
        store.insert_message(echo.clone());
        assert!(store.message(ch, Id(1)).is_some());
        echo.id = Id(3);
        echo.author.id = Id(13);
        store.insert_message(echo);
        assert!(store.message(ch, Id(1)).is_none());
        assert_eq!(store.messages[&ch].list.len(), 2);
    }

    fn rows(store: &Store, gid: Id) -> Vec<String> {
        store
            .channel_rows(gid)
            .into_iter()
            .map(|r| match r {
                ChannelRow::Category { name, .. } => format!("[{name}]"),
                ChannelRow::Pinned => "[Pinned Channels]".to_string(),
                ChannelRow::Channel { name, .. } => name,
                ChannelRow::Thread { name, last, .. } => format!("  {name}{}", if last { " (last)" } else { "" }),
            })
            .collect()
    }

    /// Opening a server by itself never lands in a channel you can't see:
    /// with your roles unknown, locked channels are skipped; once known, a
    /// locked channel your role is let into counts again.
    #[test]
    fn a_server_opens_in_a_channel_you_can_see() {
        let mut store = Store::default();
        store.me = Some(discord::model::User { id: Id(1), ..Default::default() });
        let view = permissions::VIEW_CHANNEL.to_string();
        let gid = store
            .upsert_guild(&json!({
                "id": "500", "name": "Server",
                "roles": [
                    { "id": "500", "name": "@everyone", "permissions": view, "position": 0 },
                    { "id": "600", "name": "Mods", "permissions": "0", "position": 1 },
                ],
                "channels": [
                    { "id": "10", "type": 0, "name": "mod-chat", "position": 0,
                      "permission_overwrites": [
                          { "id": "500", "type": 0, "allow": "0", "deny": view },
                          { "id": "600", "type": 0, "allow": view, "deny": "0" },
                      ] },
                    { "id": "11", "type": 0, "name": "general", "position": 1 },
                ],
            }))
            .unwrap();
        assert_eq!(store.first_text_channel(Some(gid)), Some(Id(11)), "roles unknown: the locked room is skipped");
        store.my_roles.insert(gid, vec![]);
        assert_eq!(store.first_text_channel(Some(gid)), Some(Id(11)));
        assert!(!store.can_open_unasked(Id(10)));
        store.my_roles.insert(gid, vec![Id(600)]);
        assert!(store.can_open_unasked(Id(10)), "a moderator may be put back in it");
    }

    /// ShowHiddenChannels: a channel whose overwrites deny you View Channel
    /// stays in the list in its place (with its name, unless Discord sent it
    /// blanked), and opening the server still lands in a channel you can see.
    #[test]
    fn hidden_channels_stay_listed_locked() {
        let mut store = Store::default();
        store.me = Some(discord::model::User { id: Id(1), ..Default::default() });
        let view = permissions::VIEW_CHANNEL.to_string();
        let gid = store
            .upsert_guild(&json!({
                "id": "500", "name": "Server",
                "roles": [{ "id": "500", "name": "@everyone", "permissions": view, "position": 0 }],
                "channels": [
                    { "id": "10", "type": 4, "name": "Staff", "position": 0 },
                    { "id": "11", "type": 0, "name": "mod-chat", "parent_id": "10", "position": 0,
                      "permission_overwrites": [{ "id": "500", "type": 0, "allow": "0", "deny": view }] },
                    { "id": "12", "type": 0, "name": "", "parent_id": "10", "position": 1, "flags": 131072 },
                    { "id": "13", "type": 0, "name": "general", "position": 1 },
                ],
            }))
            .unwrap();
        store.my_roles.insert(gid, vec![]);
        assert!(store.is_hidden(&store.channels[&Id(11)]), "denied View Channel");
        assert!(store.is_hidden(&store.channels[&Id(12)]), "sent blanked");
        assert!(!store.is_hidden(&store.channels[&Id(13)]));
        // Off (Discord's list): neither is there, nor their category.
        assert_eq!(rows(&store, gid), ["general"]);
        store.show_hidden = true;
        assert_eq!(rows(&store, gid), ["general", "[Staff]", "mod-chat", "Hidden channel"]);
        assert_eq!(store.first_text_channel(Some(gid)), Some(Id(13)));
    }

    /// A category with nothing in it shows only to those who can manage
    /// its channels (on Discord too): a category you just made appears.
    #[test]
    fn empty_categories_show_to_channel_managers() {
        let mut store = Store { me: Some(discord::model::User { id: Id(1), ..Default::default() }), ..Default::default() };
        let view = permissions::VIEW_CHANNEL.to_string();
        let manage = (permissions::VIEW_CHANNEL | permissions::MANAGE_CHANNELS).to_string();
        let gid = store
            .upsert_guild(&json!({
                "id": "500", "name": "Server",
                "roles": [
                    { "id": "500", "name": "@everyone", "permissions": view, "position": 0 },
                    { "id": "600", "name": "Admins", "permissions": manage, "position": 1 },
                ],
                "channels": [{ "id": "13", "type": 0, "name": "general", "position": 0 }],
            }))
            .unwrap();
        store.my_roles.insert(gid, vec![]);
        // CHANNEL_CREATE for a new, empty category.
        store.upsert_channel(&json!({ "id": "20", "type": 4, "name": "New Category", "guild_id": "500", "position": 1 }));
        assert_eq!(rows(&store, gid), ["general"], "a member doesn't see it");
        store.my_roles.insert(gid, vec![Id(600)]);
        assert_eq!(rows(&store, gid), ["general", "[New Category]"], "whoever made it does");
    }

    /// A friend nickname names them in DMs and group DMs (channel names,
    /// authors, typing) and never in a server, where the server nickname rules.
    #[test]
    fn friend_nicknames_show_only_in_dms() {
        let mut store = Store::default();
        store.me = Some(discord::model::User { id: Id(1), ..Default::default() });
        store.relationship_add(&json!({ "id": "2", "type": 1, "nickname": "Bestie", "user": { "id": "2", "username": "pat", "global_name": "Pat" } }));
        store.relationship_add(&json!({ "id": "3", "type": 1, "nickname": null, "user": { "id": "3", "username": "sam" } }));
        store.add_private_channel(&json!({ "id": "100", "type": 1, "recipient_ids": ["2"] }));
        store.add_private_channel(&json!({ "id": "101", "type": 3, "recipient_ids": ["2", "3"] }));
        let gid = store
            .upsert_guild(&json!({ "id": "500", "name": "Server", "channels": [{ "id": "10", "type": 0, "name": "general", "position": 0 }] }))
            .unwrap();
        let pat = store.users[&Id(2)].clone();

        assert_eq!(store.channel_name(Id(100)), "Bestie");
        assert_eq!(store.channel_name(Id(101)), "Bestie, sam");
        assert_eq!(Store::channel_label(&store.channels[&Id(100)]), "Pat", "the plain label ignores nicknames");
        assert_eq!(store.name_in(None, Some(Id(100)), &pat), "Bestie");
        assert_eq!(store.name_in(Some(gid), Some(Id(10)), &pat), "Pat", "not in a server");
        store.typing_start(&json!({ "channel_id": "100", "user_id": "2" }));
        store.typing_start(&json!({ "channel_id": "10", "user_id": "2", "member": { "user": { "id": "2", "username": "pat", "global_name": "Pat" } } }));
        assert_eq!(store.typing_names(Id(100)), ["Bestie"]);
        assert_eq!(store.typing_names(Id(10)), ["Pat"]);

        // RELATIONSHIP_UPDATE carries no user: the nickname goes, the user stays.
        store.relationship_add(&json!({ "id": "2", "type": 1, "nickname": null }));
        assert_eq!(store.channel_name(Id(100)), "Pat");
        assert!(store.relationships[&Id(2)].user.is_some());
    }

    /// "Add Reaction" follows Discord's rule: DMs yes (not Discord's system
    /// DM), server channels with Add Reactions, archived threads only when
    /// they could be unarchived, media posts never.
    #[test]
    fn reactions_follow_the_permission() {
        let mut store = Store::default();
        store.me = Some(discord::model::User { id: Id(1), ..Default::default() });
        let everyone = (permissions::VIEW_CHANNEL | permissions::SEND_MESSAGES | (1 << 6) | (1 << 38)).to_string();
        let gid = store
            .upsert_guild(&json!({
                "id": "500", "name": "Server",
                "roles": [{ "id": "500", "name": "@everyone", "permissions": everyone, "position": 0 }],
                "channels": [
                    { "id": "10", "type": 0, "name": "general", "position": 0 },
                    { "id": "11", "type": 0, "name": "no-reactions", "position": 1,
                      "permission_overwrites": [{ "id": "500", "type": 0, "allow": "0", "deny": "64" }] },
                ],
            }))
            .unwrap();
        store.my_roles.insert(gid, vec![]);
        for (id, kind, archived, locked) in [(20, 11, false, false), (21, 11, true, false), (22, 11, true, true), (23, 19, false, false)] {
            store.upsert_channel(&json!({ "id": id.to_string(), "type": kind, "guild_id": "500", "parent_id": "10", "name": "thread",
                                          "thread_metadata": { "archived": archived, "locked": locked } }));
        }
        store.add_private_channel(&json!({ "id": "100", "type": 1, "recipients": [{ "id": "2", "username": "pat" }] }));
        store.add_private_channel(&json!({ "id": "101", "type": 1, "recipients": [{ "id": "3", "username": "Discord", "system": true }] }));
        let can = |id: u64| store.can_add_reactions(&store.channels[&Id(id)]);
        assert!(can(10));
        assert!(!can(11), "Add Reactions denied");
        assert!(can(20) && can(21), "open, or archived but could be reopened");
        assert!(!can(22), "archived and locked");
        assert!(store.can_send(&store.channels[&Id(20)]));
        assert!(!store.can_send(&store.channels[&Id(22)]));
        assert!(!can(23), "media post");
        assert!(can(100));
        assert!(!can(101), "Discord's system DM");
    }

    /// A server's tag comes in its READY `properties.profile` and goes away
    /// on a GUILD_UPDATE with `profile: null`; it needs the GUILD_TAGS feature.
    #[test]
    fn server_tag_follows_the_guild_object() {
        let mut store = Store::default();
        let gid = store
            .upsert_guild(&json!({
                "id": "500",
                "properties": { "name": "Server", "features": ["GUILD_TAGS"], "profile": { "tag": "SOL", "badge": "abc" } },
            }))
            .unwrap();
        let tag = store.guilds[&gid].guild.tag().map(|(t, b)| (t.to_string(), b));
        assert_eq!(tag, Some(("SOL".into(), Some("https://cdn.discordapp.com/guild-tag-badges/500/abc.png?size=32".into()))));
        store.guild_update(&json!({ "id": "500", "features": [] }));
        assert!(store.guilds[&gid].guild.tag().is_none());
        store.guild_update(&json!({ "id": "500", "features": ["GUILD_TAGS"], "profile": null }));
        assert!(store.guilds[&gid].guild.tag().is_none());
    }

    /// Discord's channel list leaves out the server hub (type 20), channels
    /// sent blanked (unless ShowHiddenChannels is on), and kinds it doesn't
    /// know; joined threads sit under their channel, archived ones don't.
    #[test]
    fn channel_list_matches_discord() {
        let mut store = Store::default();
        let gid = store
            .upsert_guild(&json!({
                "id": "500", "name": "Server",
                "channels": [
                    { "id": "10", "type": 20, "name": "server-hub", "position": 0, "flags": 0 },
                    { "id": "11", "type": 0, "name": "general", "position": 1 },
                    { "id": "12", "type": 15, "name": "help", "position": 2, "available_tags": null, "flags": null },
                    { "id": "13", "type": 0, "name": "___hidden___", "position": 3, "flags": 131072 },
                    { "id": "14", "type": 99, "name": "from-the-future", "position": 4 },
                ],
                "threads": [
                    { "id": "20", "type": 11, "name": "older", "parent_id": "11", "last_message_id": "30", "member": {} },
                    { "id": "21", "type": 11, "name": "newer", "parent_id": "11", "last_message_id": "40", "member": {} },
                    { "id": "22", "type": 11, "name": "archived", "parent_id": "11", "member": {}, "thread_metadata": { "archived": true } },
                    { "id": "23", "type": 11, "name": "a post", "parent_id": "12", "member": {} },
                ],
            }))
            .unwrap();
        assert_eq!(rows(&store, gid), ["general", "  newer", "  older (last)", "help", "  a post (last)"]);
        assert_eq!(store.first_text_channel(Some(gid)), Some(Id(11)));
        assert!(!store.can_open(Id(10)), "the server hub can't be opened");
        assert!(!store.can_open(Id(13)), "a channel sent blanked can't open by itself");
        assert!(store.is_hidden(&store.channels[&Id(13)]));
        assert!(store.can_open(Id(12)) && store.can_open(Id(20)));
        store.show_hidden = true;
        assert_eq!(rows(&store, gid), ["general", "  newer", "  older (last)", "help", "  a post (last)", "___hidden___"]);
        assert_eq!(store.first_text_channel(Some(gid)), Some(Id(11)), "and still not opened by itself");
        store.show_hidden = false;

        // Leaving a thread, or its deletion, takes it off the list.
        store.me = Some(User { id: Id(7), ..Default::default() });
        store.thread_members_update(&json!({ "id": "21", "guild_id": "500", "removed_member_ids": ["7"] }));
        store.remove_channel_by_id(Id(23));
        assert_eq!(rows(&store, gid), ["general", "  older (last)", "help"]);
        store.thread_list_sync(&json!({ "guild_id": "500", "threads": [{ "id": "24", "type": 11, "name": "synced", "parent_id": "12" }], "members": [{ "id": "24", "user_id": "7" }] }));
        assert_eq!(rows(&store, gid), ["general", "  older (last)", "help", "  synced (last)"]);
    }

    /// READY's threads say which ones you're in (`member`), as Discord's
    /// JoinedThreadsStore reads them on CONNECTION_OPEN; the rest of READY
    /// (server settings included) mustn't drop them, and the next READY
    /// starts over.
    #[test]
    fn threads_you_are_in_from_ready_stay_listed() {
        let ready = |member: bool| {
            let mut joined = json!({ "id": "20", "type": 11, "name": "added by a bot", "parent_id": "11" });
            if member {
                joined["member"] = json!({ "flags": 1, "muted": false, "join_timestamp": "2026-12-06T05:00:00+00:00" });
            }
            json!({
                "user": { "id": "1", "username": "me" },
                "guilds": [{
                    "id": "500", "properties": { "name": "S" }, "roles": [],
                    "channels": [{ "id": "11", "type": 0, "name": "general", "position": 0 }],
                    "threads": [joined, { "id": "21", "type": 11, "name": "not yours", "parent_id": "11" }],
                }],
                "user_guild_settings": { "version": 1, "partial": false, "entries": [{ "guild_id": "500", "muted": false }] },
            })
        };
        let mut store = Store::default();
        store.load_ready(&ready(true));
        assert!(store.joined_threads.contains(&Id(20)) && !store.joined_threads.contains(&Id(21)));
        assert_eq!(rows(&store, Id(500)), ["general", "  added by a bot (last)"]);
        store.load_ready(&ready(false));
        assert!(store.joined_threads.is_empty(), "a new READY replaces the old memberships");
        assert_eq!(rows(&store, Id(500)), ["general"]);
    }

    /// Your own activities come from your sessions, as in Discord web (no
    /// presence update is sent about yourself): what this session shares,
    /// then the other active session's (its custom status aside), one game.
    #[test]
    fn your_own_activities_come_from_your_sessions() {
        let mut store = Store::default();
        let game = |id: &str, name: &str| json!({ "type": 0, "name": name, "application_id": id });
        let custom = json!({ "type": 4, "name": "Custom Status", "state": "hi" });
        let spotify = json!({ "type": 2, "name": "Spotify", "details": "Song" });
        store.load_ready(&json!({
            "user": { "id": "1", "username": "me" },
            "session_id": "mine",
            "sessions": [
                { "session_id": "all", "status": "online", "activities": [game("9", "Everything")] },
                { "session_id": "mine", "status": "online", "activities": [custom.clone(), spotify.clone()] },
            ],
        }));
        let names = |store: &Store| store.activities_of(Id(1)).iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&store), ["Custom Status", "Spotify"], "not the combined \"all\" session");

        // The desktop app plays a game; RustCord's own Rich Presence has one too.
        store.sessions_replace(&json!([
            { "session_id": "all", "status": "dnd", "activities": [] },
            { "session_id": "mine", "status": "dnd", "activities": [custom.clone(), game("7", "Mine"), spotify.clone()] },
            { "session_id": "phone", "status": "dnd", "activities": [] },
            { "session_id": "desktop", "status": "dnd", "active": true, "activities": [{ "type": 4, "name": "Custom Status", "state": "other" }, game("8", "Theirs"), spotify] },
        ]));
        assert_eq!(names(&store), ["Custom Status", "Mine", "Spotify"], "one game, the same song once, their custom status left out");

        // Invisible: only the other session's.
        store.sessions_replace(&json!([
            { "session_id": "all", "status": "invisible" },
            { "session_id": "mine", "status": "invisible", "activities": [game("7", "Mine")] },
            { "session_id": "desktop", "status": "invisible", "active": true, "activities": [game("8", "Theirs")] },
        ]));
        assert_eq!(names(&store), ["Theirs"]);
        store.sessions_replace(&json!([{ "session_id": "all", "status": "online" }]));
        assert!(store.activities_of(Id(1)).is_empty(), "the game ended");
        assert!(store.activities_of(Id(2)).is_empty());
    }

    #[test]
    fn viewing_as_a_role_swaps_your_permissions_for_that_roles() {
        let gid = Id(500);
        let view = permissions::VIEW_CHANNEL;
        let mut store = Store { me: Some(serde_json::from_value(json!({ "id": "7", "username": "me" })).unwrap()), ..Store::default() };
        let guild = json!({ "id": "500", "name": "g", "owner_id": "7", "roles": [
            { "id": "500", "name": "@everyone", "permissions": "0", "position": 0 },
            { "id": "600", "name": "mods", "permissions": view.to_string(), "position": 1 },
        ] });
        store.guilds.insert(gid, GuildState { guild: serde_json::from_value(guild).unwrap(), channels: vec![] });
        store.my_roles.insert(gid, vec![]);
        // Your own member overwrite must not leak into the preview.
        let ch: Channel = serde_json::from_value(json!({ "id": "20", "guild_id": "500", "type": 0, "permission_overwrites": [
            { "id": "7", "type": 1, "allow": view.to_string(), "deny": "0" },
        ] }))
        .unwrap();

        store.view_as = Some((gid, Id(500)));
        assert_eq!(store.base_perms(gid), Some(0));
        assert_eq!(store.guild_perms(gid), 0);
        assert!(!store.can_view(&ch));

        store.view_as = Some((gid, Id(600)));
        assert!(store.can_view(&ch));

        store.view_as = None;
        assert_eq!(store.guild_perms(gid), u64::MAX);
    }

    #[test]
    fn a_lurker_may_only_see_and_read() {
        let gid = Id(500);
        let (view, send) = (permissions::VIEW_CHANNEL, permissions::SEND_MESSAGES);
        let mut store = Store { me: Some(serde_json::from_value(json!({ "id": "7", "username": "me" })).unwrap()), ..Store::default() };
        let everyone = (view | send | 1 << 6).to_string();
        let guild = json!({ "id": "500", "name": "g", "owner_id": "1", "roles": [{ "id": "500", "name": "@everyone", "permissions": everyone, "position": 0 }] });
        store.guilds.insert(gid, GuildState { guild: serde_json::from_value(guild).unwrap(), channels: vec![] });
        let open: Channel = serde_json::from_value(json!({ "id": "20", "guild_id": "500", "type": 0 })).unwrap();
        let hidden: Channel = serde_json::from_value(json!({ "id": "21", "guild_id": "500", "type": 0, "permission_overwrites": [
            { "id": "500", "type": 0, "allow": "0", "deny": view.to_string() },
        ] }))
        .unwrap();
        // Previewing (no member, so no roles of your own): @everyone's, masked.
        store.lurking.insert(gid);
        assert!(store.can_view(&open) && !store.can_view(&hidden));
        assert!(!store.can_send(&open) && !store.can_add_reactions(&open));
        // Joined: your roles count again, and nothing is masked.
        store.lurking.remove(&gid);
        store.my_roles.insert(gid, vec![]);
        assert!(store.can_send(&open));
    }

    /// Discord's crown rule: the owner has it unless a role with
    /// Administrator is displayed separately, even one nobody has.
    #[test]
    fn the_owner_loses_the_crown_to_a_hoisted_admin_role() {
        let crowned = |roles: serde_json::Value| {
            let mut store = Store::default();
            store.load_ready(&json!({
                "user": { "id": "1", "username": "me" },
                "guilds": [{ "id": "500", "properties": { "name": "S", "owner_id": "2" }, "roles": roles, "channels": [] }],
            }));
            store.crowned_owner(Id(500))
        };
        let admin = (1u64 << 3).to_string();
        assert_eq!(crowned(json!([])), Some(Id(2)));
        assert_eq!(crowned(json!([{ "id": "7", "name": "Mods", "hoist": true, "permissions": "8192" }])), Some(Id(2)), "hoisted, not admin");
        assert_eq!(crowned(json!([{ "id": "7", "name": "Admin", "hoist": false, "permissions": admin }])), Some(Id(2)), "admin, not hoisted");
        assert_eq!(crowned(json!([{ "id": "7", "name": "Admin", "hoist": true, "permissions": admin }])), None);
    }

    /// The compact READY (IDENTIFY with capabilities): everyone once in
    /// `users` and named by ID elsewhere, your own members in `merged_members`,
    /// a server's details under `properties`, read states that aren't
    /// channels, and no settings but the account's own (already in `folders`).
    #[test]
    fn the_compact_ready_loads_like_the_classic_one() {
        let mut store = Store::default();
        store.folders = vec![discord::settings_proto::Folder { guild_ids: vec![Id(600)], ..Default::default() }];
        let third = json!({ "id": "700", "properties": { "name": "Third" }, "roles": [], "channels": [] });
        store.load_ready(&json!({
            "user": { "id": "1", "username": "me" },
            "users": [{ "id": "2", "username": "friend" }, { "id": "3", "username": "stranger" }],
            "guilds": [
                { "id": "500", "properties": { "name": "First", "owner_id": "2" }, "roles": [], "channels": [{ "id": "10", "type": 0, "name": "general" }] },
                { "id": "600", "properties": { "name": "Second" }, "roles": [], "channels": [] },
                third,
            ],
            "merged_members": [[{ "user_id": "1", "roles": ["700"] }], [{ "user_id": "1", "roles": [] }], []],
            "private_channels": [{ "id": "20", "type": 1, "recipient_ids": ["2"] }],
            "relationships": [{ "id": "2", "type": 1, "user_id": "2" }],
            "read_state": { "version": 3, "partial": false, "entries": [
                { "id": "10", "read_state_type": 0, "last_message_id": "99", "mention_count": 2 },
                // A server's events: not a channel.
                { "id": "500", "read_state_type": 1, "last_acked_id": 0, "badge_count": 4 },
            ] },
            "user_guild_settings": { "version": 1, "partial": false, "entries": [{ "guild_id": "600", "muted": true }] },
        }));
        assert_eq!(store.guild_order, [Id(700), Id(500), Id(600)], "servers in no folder on top (the last listed first), then the folders'");
        assert_eq!(store.guilds[&Id(500)].guild.name, "First");
        assert_eq!(store.guilds[&Id(500)].guild.owner_id, Some(Id(2)));
        assert_eq!(store.my_roles[&Id(500)], [Id(700)]);
        assert_eq!(store.channels[&Id(20)].recipients[0].username, "friend");
        assert_eq!(store.relationships[&Id(2)].user.as_ref().map(|u| u.username.as_str()), Some("friend"));
        assert_eq!(store.read_states[&Id(10)].mentions, 2);
        assert!(!store.read_states.contains_key(&Id(500)));
        assert!(store.muted_guilds.contains(&Id(600)));
    }

    /// PASSIVE_UPDATE_V2 carries a closed server's news in one event.
    #[test]
    fn a_passive_update_moves_unread_marks_and_voice() {
        let mut store = Store::default();
        store.upsert_guild(&json!({ "id": "500", "name": "S", "channels": [
            { "id": "10", "type": 0, "name": "general", "last_message_id": "5" },
            { "id": "11", "type": 2, "name": "Voice" },
        ] }));
        store.upsert_guild(&json!({ "id": "600", "name": "T", "channels": [{ "id": "12", "type": 2, "name": "Voice" }] }));
        store.voice_state_update(&json!({ "user_id": "2", "channel_id": "11" }));
        store.voice_state_update(&json!({ "user_id": "3", "channel_id": "12" }));
        store.passive_update(&json!({
            "guild_id": "500",
            "updated_channels": [{ "id": "10", "last_message_id": "9" }],
            "updated_voice_states": [{ "user_id": "4", "channel_id": "11", "self_mute": true }],
            // 3 is in the other server's call, which this event isn't about.
            "removed_voice_states": ["2", "3"],
            "updated_members": [{ "user": { "id": "4", "username": "four" }, "nick": "Four", "roles": [] }],
        }));
        assert_eq!(store.channels[&Id(10)].last_message_id, Some(Id(9)));
        assert_eq!(store.voice[&Id(11)], [Id(4)]);
        assert_eq!(store.voice[&Id(12)], [Id(3)]);
        assert!(store.voice_flags_in(Id(11), Id(4)).muted);
        assert!(!store.voice_flags.contains_key(&(Id(11), Id(2))) && store.voice_flags.contains_key(&(Id(12), Id(3))));
        assert_eq!(store.members[&(Id(500), Id(4))].nick.as_deref(), Some("Four"));
        assert_eq!(store.users[&Id(4)].username, "four");
    }

    /// A bot can be in a call in every server at once, as Discord keeps one
    /// voice state per server: each server's call lists it with its own
    /// flags, and it leaving one server's call leaves the others alone.
    #[test]
    fn a_bot_is_in_a_call_in_each_server() {
        let mut store = Store::default();
        store.upsert_guild(&json!({ "id": "500", "name": "S", "channels": [{ "id": "11", "type": 2, "name": "Lofi" }] }));
        store.upsert_guild(&json!({ "id": "600", "name": "T", "channels": [
            { "id": "12", "type": 2, "name": "Music" },
            { "id": "13", "type": 2, "name": "Chill" },
        ] }));
        // READY_SUPPLEMENTAL: per server, without the server's id.
        store.voice_state_in(Some(Id(500)), &json!({ "user_id": "7", "channel_id": "11", "self_deaf": true }));
        store.voice_state_in(Some(Id(600)), &json!({ "user_id": "7", "channel_id": "12", "mute": true }));
        assert_eq!(store.voice[&Id(11)], [Id(7)]);
        assert_eq!(store.voice[&Id(12)], [Id(7)]);
        assert!(store.voice_flags_in(Id(11), Id(7)).deafened && !store.voice_flags_in(Id(11), Id(7)).server_mute);
        assert!(store.voice_flags_in(Id(12), Id(7)).server_mute && !store.voice_flags_in(Id(12), Id(7)).deafened);

        // Moving within a server moves it there only.
        store.voice_state_update(&json!({ "guild_id": "600", "user_id": "7", "channel_id": "13" }));
        assert!(!store.voice.contains_key(&Id(12)) && !store.voice_flags.contains_key(&(Id(12), Id(7))));
        assert_eq!(store.voice[&Id(13)], [Id(7)]);
        assert_eq!(store.voice[&Id(11)], [Id(7)]);

        // Leaving one server's call.
        store.voice_state_update(&json!({ "guild_id": "600", "user_id": "7", "channel_id": null }));
        assert!(!store.voice.contains_key(&Id(13)));
        assert_eq!(store.voice[&Id(11)], [Id(7)]);
        assert!(store.voice_flags_in(Id(11), Id(7)).deafened);

        // And the other one, in a passive update.
        store.passive_update(&json!({ "guild_id": "500", "removed_voice_states": ["7"] }));
        assert!(store.voice.is_empty() && store.voice_flags.is_empty());
    }

    /// A Stage's voice states read as Discord web reads them, and its
    /// instances come and go with the gateway.
    #[test]
    fn stage_roles_and_instances() {
        let mut store = Store::default();
        let state = |user: u64, suppress: bool, hand: Option<&str>| json!({ "guild_id": "1", "channel_id": "5", "user_id": user.to_string(), "suppress": suppress, "request_to_speak_timestamp": hand });
        store.voice_state_update(&state(10, true, None));
        store.voice_state_update(&state(11, true, Some("2026-12-14T08:00:00.000Z")));
        store.voice_state_update(&state(12, false, Some("2026-12-14T08:01:00.000Z")));
        store.voice_state_update(&state(13, false, None));
        let role = |s: &Store, u: u64| s.voice_flags_in(Id(5), Id(u)).stage_role();
        assert_eq!(role(&store, 10), StageRole::Audience);
        assert_eq!(role(&store, 11), StageRole::Requested);
        assert_eq!(role(&store, 12), StageRole::Invited);
        assert_eq!(role(&store, 13), StageRole::Speaker);
        assert!(store.voice_flags_in(Id(5), Id(11)).hand_at < store.voice_flags_in(Id(5), Id(12)).hand_at);
        store.stage_instance_update(&json!({ "id": "7", "guild_id": "1", "channel_id": "5", "topic": "Q&A", "privacy_level": 2 }));
        assert_eq!(store.stage_instances.get(&Id(5)).map(|s| s.topic.as_str()), Some("Q&A"));
        store.stage_instance_delete(&json!({ "id": "7", "guild_id": "1", "channel_id": "5" }));
        assert!(store.stage_instances.is_empty());
    }

    /// Discord web's send checks, in its notice order.
    #[test]
    fn send_gates_follow_discord() {
        let mut store = Store::default();
        // An account made at 2026-12-14 00:00 UTC (id from its time).
        let made = 1_765_670_400_000_u64;
        let me = Id((made - 1_420_070_400_000) << 22);
        store.me = Some(User { id: me, username: "me".into(), ..Default::default() });
        store.account_checks = Some(AccountChecks { verified: true, claimed: true, phone: false });
        store.upsert_guild(&json!({ "id": "500", "name": "S", "owner_id": "1", "verification_level": 3, "features": ["MEMBER_VERIFICATION_GATE_ENABLED"],
            "roles": [{ "id": "500", "name": "@everyone" }, { "id": "600", "name": "Bot", "managed": true }, { "id": "700", "name": "Fan" }] }));
        let joined = made as i64 + 60 * 60_000;
        let member = |pending: bool, roles: &[&str]| json!({ "guild_id": "500", "user": { "id": me.to_string() }, "roles": roles, "pending": pending, "joined_at": chrono::DateTime::from_timestamp_millis(joined).unwrap().to_rfc3339() });
        store.member_update(&member(true, &[]));
        let g = Id(500);
        assert_eq!(store.send_gate(g, joined), Some(SendGate::Screening));
        store.join_request_update(&json!({ "guild_id": "500", "user_id": me.to_string(), "application_status": "SUBMITTED" }));
        assert_eq!(store.send_gate(g, joined), Some(SendGate::Submitted));
        store.member_update(&member(false, &[]));
        // Ten minutes from joining; the account's five are long gone.
        assert_eq!(store.send_gate(g, joined + 1000), Some(SendGate::NewMember(joined + 10 * 60_000)));
        assert_eq!(store.send_gate(g, joined + 10 * 60_000), None);
        // A role of your own skips the checks; a bot's managed one doesn't.
        store.member_update(&member(false, &["600"]));
        assert!(store.send_gate(g, joined + 1000).is_some());
        store.member_update(&member(false, &["700"]));
        assert_eq!(store.send_gate(g, joined + 1000), None);
        // An unverified email comes before the wait; no email at all first.
        store.member_update(&member(false, &[]));
        store.account_checks = Some(AccountChecks { verified: false, claimed: true, phone: false });
        assert_eq!(store.send_gate(g, joined + 1000), Some(SendGate::Email));
        store.account_checks = Some(AccountChecks { verified: false, claimed: false, phone: false });
        assert_eq!(store.send_gate(g, joined + 1000), Some(SendGate::NotClaimed));
        // A phone number passes it all; so does owning the server.
        store.account_checks = Some(AccountChecks { verified: false, claimed: true, phone: true });
        assert_eq!(store.send_gate(g, joined + 1000), None);
        store.account_checks = Some(AccountChecks { verified: false, claimed: false, phone: false });
        store.guild_update(&json!({ "id": "500", "owner_id": me.to_string() }));
        assert_eq!(store.send_gate(g, joined + 1000), None);
    }

    /// A thread you never joined doesn't light up its server; one you're in does.
    #[test]
    fn only_joined_threads_make_a_server_unread() {
        let mut store = Store::default();
        store.upsert_guild(&json!({ "id": "500", "name": "S",
            "channels": [{ "id": "10", "type": 0, "name": "general", "last_message_id": "5" }],
            "threads": [{ "id": "20", "type": 11, "name": "t", "parent_id": "10", "last_message_id": "9" }],
        }));
        store.read_states.insert(Id(10), ReadState { last_read: Some(Id(5)), mentions: 0 });
        assert!(!store.guild_unread(Id(500)));
        store.upsert_channel(&json!({ "id": "20", "type": 11, "name": "t", "guild_id": "500", "parent_id": "10", "last_message_id": "9", "member": {} }));
        assert!(store.guild_unread(Id(500)));
    }

    /// Notification settings decide alerts as in Discord: the channel's level,
    /// else its category's, else the server's (then its default); Suppress
    /// @everyone stops those pings; a muted category mutes its channels, a timed
    /// mute that ran out doesn't count, and a DM muted in Discord stays quiet.
    #[test]
    fn notification_settings_decide_alerts_like_discord() {
        let mut store = Store::default();
        store.me = Some(User { id: Id(1), ..Default::default() });
        store.upsert_guild(&json!({ "id": "500", "name": "S", "default_message_notifications": 1, "channels": [
            { "id": "30", "type": 4, "name": "cat" },
            { "id": "10", "type": 0, "name": "a", "parent_id": "30" },
            { "id": "11", "type": 0, "name": "b" },
        ] }));
        let msg = |ch: &str, everyone: bool, mention_me: bool| {
            Message::deserialize(&json!({
                "id": "99", "channel_id": ch, "guild_id": if ch == "40" { Value::Null } else { json!("500") },
                "author": { "id": "2", "username": "a" }, "content": "hi", "timestamp": "2026-01-01T00:00:00+00:00",
                "mention_everyone": everyone, "mentions": if mention_me { json!([{ "id": "1", "username": "me" }]) } else { json!([]) },
            }))
            .unwrap()
        };
        // The server's default: only @mentions.
        assert!(!store.should_alert(&msg("11", false, false)));
        assert!(store.should_alert(&msg("11", false, true)));
        // "All Messages" on the category reaches its channel, not the other one.
        store.apply_guild_settings(&json!({ "guild_id": "500", "message_notifications": 3, "channel_overrides": [{ "channel_id": "30", "message_notifications": 0 }] }));
        assert!(store.should_alert(&msg("10", false, false)));
        assert!(!store.should_alert(&msg("11", false, false)));
        // @everyone pings until the server suppresses it.
        assert!(store.should_alert(&msg("11", true, false)));
        store.apply_guild_settings(&json!({ "guild_id": "500", "suppress_everyone": true, "channel_overrides": [] }));
        assert!(!store.pings_me(&msg("11", true, false)) && !store.should_alert(&msg("11", true, false)));
        // A muted category mutes its channel; once its timed mute has run out, it doesn't.
        store.apply_guild_settings(&json!({ "guild_id": "500", "channel_overrides": [{ "channel_id": "30", "muted": true, "mute_config": { "end_time": "2999-01-01T00:00:00+00:00" } }] }));
        assert!(store.channel_muted(Id(10)) && !store.should_alert(&msg("10", false, true)));
        store.apply_guild_settings(&json!({ "guild_id": "500", "channel_overrides": [{ "channel_id": "30", "muted": true, "mute_config": { "end_time": "2000-01-01T00:00:00+00:00" } }] }));
        assert!(!store.channel_muted(Id(10)));
        // A DM pings you with every message until it is muted in Discord's
        // private settings; then only a real mention counts, and nothing alerts.
        assert!(store.pings_me(&msg("40", false, false)));
        store.apply_guild_settings(&json!({ "guild_id": null, "channel_overrides": [{ "channel_id": "40", "muted": true }] }));
        assert!(!store.should_alert(&msg("40", false, false)));
        assert!(!store.pings_me(&msg("40", false, false)) && store.pings_me(&msg("40", false, true)));
    }

    /// Voice channel statuses and calls, as Discord's stores keep them.
    #[test]
    fn voice_channel_statuses_and_calls() {
        let mut store = Store::default();
        store.upsert_guild(&json!({ "id": "500", "name": "S", "channels": [
            { "id": "11", "type": 2, "name": "Voice" },
            { "id": "12", "type": 2, "name": "Other" },
        ] }));
        let voice = |store: &Store, id: u64| store.channels[&Id(id)].clone();
        store.channel_info(&json!({ "guild_id": "500", "channels": [
            { "id": "11", "status": "gaming <:pog:123> <3", "voice_start_time": 1_764_900_000 },
            { "id": "12", "status": null, "voice_start_time": null },
        ] }));
        assert_eq!(store.voice_status_of(&voice(&store, 11)), Some("gaming :pog: <3"));
        assert_eq!(store.voice_status_raw(&voice(&store, 11)), Some("gaming <:pog:123> <3"));
        assert!(store.voice_is_live(&voice(&store, 11)) && !store.voice_is_live(&voice(&store, 12)));
        store.voice_status_update(&json!({ "id": "11", "guild_id": "500", "status": "" }));
        store.voice_status_update(&json!({ "id": "12", "guild_id": "500", "status": "<a:dance:9>" }));
        assert_eq!(store.voice_status_of(&voice(&store, 11)), None);
        assert_eq!(store.voice_status_of(&voice(&store, 12)), Some(":dance:"));
        store.voice_start_time_update(&json!({ "id": "11", "guild_id": "500", "voice_start_time": null }));
        assert!(!store.voice_is_live(&voice(&store, 11)));
        // A new CHANNEL_INFO replaces that server's.
        store.channel_info(&json!({ "guild_id": "500", "channels": [] }));
        assert_eq!(store.voice_status_of(&voice(&store, 12)), None);
    }

    /// A muted server shows no unread dot, yet its unread channels can be marked read.
    #[test]
    fn a_muted_server_can_still_be_marked_read() {
        let mut store = Store::default();
        store.upsert_guild(&json!({ "id": "500", "name": "S",
            "channels": [{ "id": "10", "type": 0, "name": "general", "last_message_id": "9" }],
        }));
        store.read_states.insert(Id(10), ReadState { last_read: Some(Id(5)), mentions: 0 });
        store.apply_guild_settings(&json!({ "guild_id": "500", "muted": true, "channel_overrides": [] }));
        assert!(!store.guild_unread(Id(500)));
        assert!(store.guild_has_unread(Id(500)));
        // Read All takes it too: Vencord's marks muted servers as well.
        assert_eq!(store.guilds_to_read(), vec![Id(500)]);
        store.mark_read(Id(10));
        assert!(store.guilds_to_read().is_empty());
    }

    /// A burst of reactions sent as one event counts each person once.
    #[test]
    fn reactions_sent_together_are_each_counted() {
        let mut store = Store::default();
        store.me = Some(User { id: Id(1), ..Default::default() });
        let message = json!({ "id": "30", "channel_id": "10", "author": { "id": "2", "username": "a" }, "content": "hi", "timestamp": "2026-01-01T00:00:00+00:00" });
        store.messages.entry(Id(10)).or_default().loaded = true;
        store.insert_message(Message::deserialize(&message).unwrap());
        store.add_many("MESSAGE_REACTION_ADD_MANY", &json!({
            "channel_id": "10", "message_id": "30",
            "reactions": [{ "users": ["1", "2", "3"], "emoji": { "id": null, "name": "+1" } }, { "users": ["2"], "emoji": { "id": "77", "name": "wave" } }],
        }));
        let reactions = &store.message(Id(10), Id(30)).unwrap().reactions;
        assert_eq!(reactions.iter().map(|r| (r.count, r.me)).collect::<Vec<_>>(), [(3, true), (1, false)]);
    }

    /// An ack's late echo doesn't make a channel you've read unread again;
    /// a manual one ("Mark Unread") still moves the marker back.
    #[test]
    fn late_ack_echo_keeps_channel_read() {
        let mut store = Store::default();
        let ch = Id(11);
        store.message_ack(&json!({ "channel_id": "11", "message_id": "50", "mention_count": 0 }));
        store.message_ack(&json!({ "channel_id": "11", "message_id": "40", "mention_count": 2 }));
        assert_eq!(store.read_states[&ch].last_read, Some(Id(50)));
        assert_eq!(store.read_states[&ch].mentions, 0);
        store.message_ack(&json!({ "channel_id": "11", "message_id": "60", "mention_count": 0 }));
        assert_eq!(store.read_states[&ch].last_read, Some(Id(60)));
        store.message_ack(&json!({ "channel_id": "11", "message_id": "30", "mention_count": 1, "manual": true }));
        assert_eq!(store.read_states[&ch].last_read, Some(Id(30)));
        assert_eq!(store.read_states[&ch].mentions, 1);
    }

    #[test]
    fn leaving_group_dm_removes_channel_and_state() {
        let mut store = Store::default();
        store.me = Some(User { id: Id(1), ..Default::default() });
        store.add_private_channel(&json!({
            "id": "30", "type": 1, "last_message_id": "100",
            "recipients": [{ "id": "2", "username": "ferris" }]
        }));
        store.add_private_channel(&json!({
            "id": "31", "type": 3, "name": "crab rave", "last_message_id": "200",
            "recipients": [{ "id": "2", "username": "ferris" }, { "id": "3", "username": "corro" }]
        }));
        let group = Id(31);
        store.pinned_dms.insert(group);
        store.dm_flags.insert(group, DM_PINNED);
        store.messages.entry(group).or_default().loaded = true;
        store.message_ack(&json!({ "channel_id": "31", "message_id": "150", "mention_count": 2, "manual": true }));
        store.typing_start(&json!({ "channel_id": "31", "user_id": "2" }));
        store.voice_state_update(&json!({ "user_id": "2", "channel_id": "31" }));

        assert_eq!(store.dm_list(), [Id(31), Id(30)]);
        store.remove_channel_by_id(group);
        assert!(!store.channels.contains_key(&group));
        assert_eq!(store.dm_list(), [Id(30)]);
        assert!(!store.pinned_dms.contains(&group));
        assert!(!store.dm_flags.contains_key(&group));
        assert!(!store.messages.contains_key(&group));
        assert!(!store.read_states.contains_key(&group));
        assert!(!store.typing.contains_key(&group));
        assert!(!store.voice.contains_key(&group));

        // Idempotent if CHANNEL_DELETE arrives after local removal.
        store.remove_channel_by_id(Id(31));
        assert_eq!(store.dm_list(), [Id(30)]);
    }

    /// The red numbers count mentions the way Discord's do: not from a channel
    /// you can't open (a voice channel needs Connect too), a server's resource
    /// channel, or one RustCord doesn't know; DMs too. Muting and "Show All
    /// Channels" hide none.
    #[test]
    fn badges_count_mentions_like_discord() {
        let mut store = Store::default();
        let (view, connect) = (permissions::VIEW_CHANNEL, 1u64 << 20);
        store.load_ready(&json!({
            "user": { "id": "1", "username": "me" },
            "users": [{ "id": "2", "username": "friend" }],
            "guilds": [{ "id": "500", "properties": { "name": "S", "owner_id": "2" }, "roles": [{ "id": "500", "name": "@everyone", "permissions": (view | connect).to_string(), "position": 0 }], "channels": [
                { "id": "10", "type": 0, "name": "general" },
                { "id": "11", "type": 0, "name": "staff", "permission_overwrites": [{ "id": "500", "type": 0, "allow": "0", "deny": view.to_string() }] },
                { "id": "12", "type": 2, "name": "locked-voice", "permission_overwrites": [{ "id": "500", "type": 0, "allow": "0", "deny": connect.to_string() }] },
                { "id": "13", "type": 2, "name": "voice" },
                { "id": "14", "type": 0, "name": "rules", "flags": 128 },
                { "id": "15", "type": 0, "name": "muted" },
            ] }],
            "merged_members": [[{ "user_id": "1", "roles": [] }]],
            "private_channels": [{ "id": "20", "type": 1, "recipient_ids": ["2"] }],
            "read_state": { "version": 3, "partial": false, "entries": [
                { "id": "10", "read_state_type": 0, "last_message_id": "9", "mention_count": 1 },
                { "id": "11", "read_state_type": 0, "last_message_id": "9", "mention_count": 3 },
                { "id": "12", "read_state_type": 0, "last_message_id": "9", "mention_count": 4 },
                { "id": "13", "read_state_type": 0, "last_message_id": "9", "mention_count": 1 },
                { "id": "14", "read_state_type": 0, "last_message_id": "9", "mention_count": 6 },
                { "id": "15", "read_state_type": 0, "last_message_id": "9", "mention_count": 2 },
                { "id": "20", "read_state_type": 0, "last_message_id": "9", "mention_count": 2 },
                { "id": "30", "read_state_type": 0, "last_message_id": "9", "mention_count": 5 },
            ] },
            "user_guild_settings": { "version": 1, "partial": false, "entries": [{
                "guild_id": "500", "muted": true, "flags": GuildNotify::OPT_IN_CHANNELS_ON,
                "channel_overrides": [{ "channel_id": "15", "muted": true }],
            }] },
        }));
        assert_eq!(store.guild_mentions(Id(500)), 4, "general 1, voice 1, the muted channel's 2");
        assert_eq!(store.badge_mentions(), 6, "the server's 4 and the DM's 2");
    }

    #[test]
    fn a_super_reaction_is_independent_of_the_normal_one() {
        let mut store = Store::default();
        store.me = Some(User { id: Id(1), ..Default::default() });
        store.add_history(Id(9), None, vec![Message { id: Id(50), channel_id: Id(9), ..Default::default() }]);
        let mut event = json!({"channel_id":"9", "message_id":"50", "user_id":"1", "emoji":{"name":"wave"}});
        store.reaction_event("MESSAGE_REACTION_ADD", &event);
        event["type"] = json!(1);
        store.reaction_event("MESSAGE_REACTION_ADD", &event);
        let r = &store.message(Id(9), Id(50)).unwrap().reactions[0];
        assert_eq!((r.normal_count(), r.count_details.burst, r.me, r.me_burst), (1, 1, true, true));
        store.reaction_event("MESSAGE_REACTION_REMOVE", &event);
        let r = &store.message(Id(9), Id(50)).unwrap().reactions[0];
        assert_eq!((r.count, r.count_details.burst, r.me, r.me_burst), (1, 0, true, false));
    }

    #[test]
    fn your_reaction_shows_before_discord_answers() {
        let mut store = Store::default();
        store.me = Some(User { id: Id(1), ..Default::default() });
        let msg = Message { id: Id(50), channel_id: Id(9), ..Default::default() };
        store.add_history(Id(9), None, vec![msg]);
        let crab = ReactionEmoji { name: Some("🦀".into()), ..Default::default() };
        let from = |user: &str| json!({ "channel_id": "9", "message_id": "50", "user_id": user, "emoji": { "name": "🦀" } });
        let shown = |store: &Store| store.message(Id(9), Id(50)).map(|m| m.reactions.iter().map(|r| (r.count, r.me)).collect::<Vec<_>>());

        store.my_reaction(Id(9), Id(50), crab.clone(), true, false);
        assert_eq!(shown(&store), Some(vec![(1, true)]), "shown at once");
        store.reaction_event("MESSAGE_REACTION_ADD", &from("1"));
        assert_eq!(shown(&store), Some(vec![(1, true)]), "the echo changes nothing");
        // Someone else reacts too, then Discord refuses yours: theirs stays.
        store.reaction_event("MESSAGE_REACTION_ADD", &from("2"));
        store.my_reaction(Id(9), Id(50), crab.clone(), false, false);
        assert_eq!(shown(&store), Some(vec![(1, false)]));
        store.reaction_event("MESSAGE_REACTION_REMOVE", &from("1"));
        assert_eq!(shown(&store), Some(vec![(1, false)]), "a second removal of yours changes nothing");
    }

    #[test]
    fn friend_changes_show_before_discord_answers() {
        let mut store = Store::default();
        store.relationship_add(&json!({ "id": "7", "type": 3, "user": { "id": "7", "username": "corro" } }));
        store.users.insert(Id(8), User { id: Id(8), ..Default::default() });
        let kind = |store: &Store, id: u64| store.relationships.get(&Id(id)).map(|r| r.kind);

        // Accepting their request makes a friend at once; refused, it's a request again.
        let before = store.my_relationship(Id(7), true);
        assert_eq!(kind(&store, 7), Some(1));
        store.restore_relationship(Id(7), before);
        assert_eq!(kind(&store, 7), Some(3));
        // Adding someone shows your request (with who it's to); refused, nothing.
        let before = store.my_relationship(Id(8), true);
        assert_eq!(kind(&store, 8), Some(4));
        assert!(store.relationships[&Id(8)].user.is_some());
        store.restore_relationship(Id(8), before);
        assert_eq!(kind(&store, 8), None);
        // Declining goes at once, and comes back if refused.
        let before = store.my_relationship(Id(7), false);
        assert_eq!(kind(&store, 7), None);
        store.restore_relationship(Id(7), before);
        assert_eq!(kind(&store, 7), Some(3));
    }

    #[test]
    fn a_refused_notification_change_goes_back() {
        let mut store = Store::default();
        store.upsert_guild(&json!({ "id": "500", "name": "Server", "channels": [{ "id": "10", "type": 0, "name": "general", "position": 0 }] }));
        store.apply_guild_settings(&json!({ "guild_id": "500", "message_notifications": 1, "channel_overrides": [{ "channel_id": "10", "message_notifications": 2 }] }));
        let before = store.notify_snapshot(Id(500));

        // What a mute and a channel change do to the store, shown at once.
        store.muted_guilds.insert(Id(500));
        store.notify_level.insert(Id(500), 2);
        store.muted_channels.insert(Id(10));
        store.channel_notify.remove(&Id(10));
        store.restore_notify(before);

        assert!(!store.muted_guilds.contains(&Id(500)));
        assert_eq!(store.notify_level.get(&Id(500)), Some(&1));
        assert!(!store.muted_channels.contains(&Id(10)));
        assert_eq!(store.channel_notify.get(&Id(10)), Some(&2));
    }

    #[test]
    fn scheduled_events_follow_the_gateway() {
        let mut store = Store::default();
        let event = |id: &str, status: u8, start: &str| {
            json!({ "id": id, "guild_id": "500", "name": format!("Event {id}"), "status": status, "entity_type": 3,
                    "entity_metadata": { "location": "Park" }, "scheduled_start_time": start, "creator": { "id": "7", "username": "host" } })
        };
        store.upsert_guild(&json!({ "id": "500", "name": "S", "guild_scheduled_events": [
            event("1", 1, "2030-01-02T10:00:00+00:00"), event("2", 2, "2030-01-03T10:00:00+00:00"), event("3", 3, "2030-01-01T10:00:00+00:00"),
        ] }));
        // Live first, then by start; ended ones aren't kept.
        let ids: Vec<u64> = store.guild_events(Id(500)).iter().map(|e| e.id.0).collect();
        assert_eq!(ids, [2, 1]);
        assert_eq!(store.guild_events(Id(500))[1].location, "Park");
        assert!(store.users.contains_key(&Id(7)));

        // Interested: +1 from nothing known, then back; a recurrence's answer leaves it.
        let user = |response: u8| json!({ "guild_id": "500", "guild_scheduled_event_id": "1", "user_id": "8", "response": response });
        store.scheduled_event_user(&user(1), true);
        assert_eq!(store.event_counts.get(&Id(1)), Some(&1));
        let mut exception = user(1);
        exception["guild_scheduled_event_exception_id"] = json!("99");
        store.scheduled_event_user(&exception, true);
        assert_eq!(store.event_counts.get(&Id(1)), Some(&1));
        store.scheduled_event_user(&user(1), false);
        assert_eq!(store.event_counts.get(&Id(1)), Some(&0));

        // Started, then ended: it moves to the front, then goes.
        store.scheduled_event_upsert(&event("1", 2, "2030-01-02T10:00:00+00:00"));
        assert_eq!(store.guild_events(Id(500))[0].id, Id(1));
        store.scheduled_event_upsert(&event("1", 3, "2030-01-02T10:00:00+00:00"));
        store.scheduled_event_delete(&json!({ "id": "2", "guild_id": "500" }));
        assert!(store.guild_events(Id(500)).is_empty());
        assert!(!store.events.contains_key(&Id(500)));
    }

    fn page(ids: &[u64]) -> Vec<Message> {
        ids.iter().map(|&i| Message { id: Id(i), content: format!("v{i}"), ..Default::default() }).collect()
    }

    #[test]
    fn pages_merge_in_one_pass_and_keep_local_state() {
        // An older page, newest first as Discord sends it.
        let list = merge_page(page(&[10, 11, 12]), page(&[9, 8, 7]));
        assert_eq!(list.iter().map(|m| m.id.0).collect::<Vec<_>>(), [7, 8, 9, 10, 11, 12]);
        // A refetch overlapping what is loaded: the fresh copy, the old local state.
        let mut list = list;
        list[3].meta.deleted = true;
        let mut fresh = page(&[13, 10, 6]);
        fresh[1].content = "edited".into();
        let list = merge_page(list, fresh);
        assert_eq!(list.iter().map(|m| m.id.0).collect::<Vec<_>>(), [6, 7, 8, 9, 10, 11, 12, 13]);
        assert!(list[4].meta.deleted && list[4].content == "edited");
    }

    /// Newest first, as Discord sends a page.
    fn rpage(ids: impl DoubleEndedIterator<Item = u64>) -> Vec<Message> {
        page(&ids.rev().collect::<Vec<_>>())
    }

    #[test]
    fn a_jump_far_back_reads_there_and_comes_back_as_discord_web_does() {
        let ch = Id(9);
        let mut store = Store::default();
        store.channels.insert(ch, Channel { id: ch, last_message_id: Some(Id(1000)), ..Default::default() });
        store.add_history(ch, None, rpage(951..=1000));
        // The page around 500: 15 on each side, so older and newer both wait.
        store.add_page(ch, Page::Around(Id(500)), rpage(485..=514));
        let cm = &store.messages[&ch];
        assert_eq!((cm.list[0].id, cm.list.last().unwrap().id, cm.has_more, cm.newer), (Id(485), Id(514), true, true));
        assert_eq!((cm.present.len(), cm.present[0].id), (50, Id(951)), "the newest kept aside");
        // A live message isn't put after it, and the kept present is out of date.
        let live = Message { id: Id(1001), channel_id: ch, ..Default::default() };
        assert!(!store.insert_message(live));
        assert!(store.messages[&ch].present.is_empty());
        // Scrolling down: a full page after it, then a short one with the newest.
        store.add_page(ch, Page::After(Id(514)), rpage(515..=564));
        assert!(store.messages[&ch].newer);
        store.channels.get_mut(&ch).unwrap().last_message_id = Some(Id(570));
        store.add_page(ch, Page::After(Id(564)), rpage(565..=570));
        let cm = &store.messages[&ch];
        assert_eq!((cm.list.len(), cm.newer), (86, false), "back at the present");
        // Jump back again, then Jump To Present with nothing new: no request.
        store.add_page(ch, Page::Around(Id(100)), rpage(85..=114));
        assert!(store.back_to_present(ch));
        let cm = &store.messages[&ch];
        assert_eq!((cm.list[0].id, cm.list.last().unwrap().id, cm.newer, cm.has_more), (Id(521), Id(570), false, true));
        // An older page asked for before that, for the list as it was: let go.
        store.add_page(ch, Page::Before(Id(85)), rpage(35..=84));
        assert_eq!(store.messages[&ch].list[0].id, Id(521));
    }

    #[test]
    fn a_jump_near_the_newest_joins_what_is_loaded() {
        let ch = Id(9);
        let mut store = Store::default();
        store.channels.insert(ch, Channel { id: ch, last_message_id: Some(Id(1000)), ..Default::default() });
        store.add_history(ch, None, rpage(951..=1000));
        // Around 940: it meets what's loaded, so it joins on.
        store.add_page(ch, Page::Around(Id(940)), rpage(925..=954));
        let cm = &store.messages[&ch];
        assert_eq!((cm.list[0].id, cm.list.len(), cm.newer, cm.has_more), (Id(925), 76, false, true));
        // Near the channel's start: nothing older to ask for.
        let mut store = Store::default();
        store.add_page(ch, Page::Around(Id(3)), rpage(1..=17));
        assert!(!store.messages[&ch].has_more);
    }

    #[test]
    fn channels_left_are_trimmed_back_but_not_past_where_you_were() {
        let mut store = Store::default();
        let n = (MAX_MESSAGES_PER_CHANNEL + COMPACT_SLACK + 50) as u64;
        // (Ids from long ago: none of them are today's.)
        for ch in [1, 2, 3] {
            let cm = store.messages.entry(Id(ch)).or_default();
            cm.list = page(&(1..=n).collect::<Vec<_>>());
        }
        store.messages.get_mut(&Id(1)).unwrap().viewed = Some(Instant::now());
        store.compact_unviewed(|c| (c == Id(3)).then_some(Id(20)));
        assert_eq!(store.messages[&Id(1)].list.len(), n as usize, "a channel on screen is left alone");
        let two = &store.messages[&Id(2)];
        assert_eq!((two.list.len(), two.list[0].id, two.has_more), (MAX_MESSAGES_PER_CHANNEL, Id(n - 299), true));
        assert_eq!(store.messages[&Id(3)].list[0].id, Id(20), "kept from where you left it");
    }

    /// A member list update writes the members it brings into the member
    /// cache, not the whole list again: Alice's newer nick (from a
    /// GUILD_MEMBER_UPDATE) stays when an op about Bob comes in.
    #[test]
    fn member_list_ops_leave_newer_members_alone() {
        let mut store = Store::default();
        let member = |id: &str, nick: &str| json!({ "member": { "user": { "id": id, "username": nick }, "nick": nick, "roles": [] } });
        store.member_list_update(&json!({
            "guild_id": "500", "id": "everyone", "member_count": 2, "online_count": 2,
            "ops": [{ "op": "SYNC", "range": [0, 99], "items": [member("1", "old alice"), member("2", "bob")] }],
        }));
        assert_eq!(store.members[&(Id(500), Id(1))].nick.as_deref(), Some("old alice"));
        store.remember_member(Id(500), &json!({ "user": { "id": "1" }, "nick": "alice", "roles": [] }));
        store.member_list_update(&json!({
            "guild_id": "500", "id": "everyone",
            "ops": [{ "op": "UPDATE", "index": 1, "item": member("2", "bobby") }],
        }));
        assert_eq!(store.members[&(Id(500), Id(1))].nick.as_deref(), Some("alice"));
        assert_eq!(store.members[&(Id(500), Id(2))].nick.as_deref(), Some("bobby"));
    }
}
