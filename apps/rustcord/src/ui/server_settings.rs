//! Server Settings and Channel Settings: Discord's full-window settings
//! screens for a server (Overview, Roles, Emoji, Bans, Invites, Delete
//! Server) and for a channel (Overview, Permissions, Invites, Delete
//! Channel). State lives in egui's temp memory; Discord calls go through
//! `RustCord::api` (tags "ss:*").

use super::button::Look as Btn;
use super::toggle_switch;
use crate::i18n::{tr, trf};
use crate::app::RustCord;
use crate::store::Store;
use crate::style::{bold, bold_font, icon, icon_font, medium, overlay, rgb, POPOUT_SHADOW, Theme};
use discord::model::permissions::{MANAGE_CHANNELS, MANAGE_GUILD, MANAGE_ROLES, VIEW_CHANNEL};
use discord::model::{channel_kind, GuildEmoji, Id, PermissionOverwrite, User};
use eframe::egui::{
    self, epaint::Shadow, pos2, text::LayoutJob, vec2, Align, Align2, Color32, CursorIcon,
    FontId, Frame, Key, Label, Layout, Margin, Order, Rect, Response, RichText, Rounding, ScrollArea, Sense, Stroke,
    TextEdit, TextFormat, Ui, UiBuilder, Vec2, WidgetText,
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[path = "server_tag.rs"]
mod tag_page;
// Pages kept in their own files (each an `impl RustCord` block).
#[path = "ss_expression.rs"]
mod expression_pages;
#[path = "ss_apps.rs"]
mod apps_pages;
#[path = "ss_members.rs"]
mod members_page;
#[path = "ss_safety.rs"]
mod safety_pages;
#[path = "ss_community.rs"]
mod community_pages;
#[path = "ss_roles.rs"]
mod roles_page;
#[path = "ss_forum.rs"]
mod forum_settings;
// Mod View (beside the chat; it shares the permission list and the audit log's sentences).
#[path = "mod_view.rs"]
mod mod_view_page;
pub(super) use mod_view_page::WIDTH as MOD_VIEW_WIDTH;
pub(super) use forum_settings::{choice, ARCHIVE_CHOICES};
pub(super) use community_pages::save_bar as page_save_bar;
use forum_settings::TagForm;
use roles_page::{tag_role_members, AddMembers};
use tag_page::{TagDraft, TagUi};

/// The role editor's tabs.
const TAB_DISPLAY: usize = 0;
const TAB_PERMS: usize = 1;
const TAB_MEMBERS: usize = 2;
/// A row of the Roles list.
const ROLE_ROW: f32 = 50.0;

// ---- permissions ---------------------------------------------------------------

/// Bits the model doesn't name.
const KICK_MEMBERS: u64 = 1 << 1;
const BAN_MEMBERS: u64 = 1 << 2;
const VIEW_AUDIT_LOG: u64 = 1 << 7;
const VIEW_GUILD_ANALYTICS: u64 = 1 << 19;
const MANAGE_WEBHOOKS: u64 = 1 << 29;
const MODERATE_MEMBERS: u64 = 1 << 40;
const MANAGE_GUILD_EXPRESSIONS: u64 = 1 << 30;
const CREATE_GUILD_EXPRESSIONS: u64 = 1 << 43;

/// Where a permission applies: server-wide only, text channels, voice channels.
const SERVER: u8 = 0;
const TEXT: u8 = 1;
const VOICE: u8 = 2;
const BOTH: u8 = TEXT | VOICE;

struct PermDef {
    bit: u64,
    name: &'static str,
    /// Name on a channel's permission page ("Manage Channel", "Manage Permissions").
    channel_name: &'static str,
    desc: &'static str,
    scope: u8,
}

const fn p(shift: u32, name: &'static str, desc: &'static str, scope: u8) -> PermDef {
    PermDef { bit: 1u64 << shift, name, channel_name: name, desc, scope }
}

const fn pc(shift: u32, name: &'static str, channel_name: &'static str, desc: &'static str, scope: u8) -> PermDef {
    PermDef { bit: 1u64 << shift, name, channel_name, desc, scope }
}

/// Discord's permission list, grouped and ordered like its role editor.
const PERM_GROUPS: &[(&str, &[PermDef])] = &[
    (
        "General Server Permissions",
        &[
            pc(10, "View Channels", "View Channel", "Allows members to view channels by default (excluding private channels).", BOTH),
            pc(4, "Manage Channels", "Manage Channel", "Allows members to create, edit, or delete channels.", BOTH),
            pc(
                28,
                "Manage Roles",
                "Manage Permissions",
                "Allows members to create new roles and edit or delete roles lower than their highest role. Also allows members to change permissions of individual channels that they have access to.",
                BOTH,
            ),
            p(43, "Create Expressions", "Allows members to add custom emoji, stickers, and sounds in this server.", SERVER),
            p(30, "Manage Expressions", "Allows members to edit or remove custom emoji, stickers, and sounds in this server.", SERVER),
            p(7, "View Audit Log", "Allows members to view a record of who made which changes in this server.", SERVER),
            p(19, "View Server Insights", "Allows members to view Server Insights, which shows data on community growth, engagement, and more.", SERVER),
            p(29, "Manage Webhooks", "Allows members to create, edit, or delete webhooks, which can post messages from other apps or sites into this server.", BOTH),
            p(
                5,
                "Manage Server",
                "Allows members to change this server's name, switch regions, view all invites, add apps to this server and create and update AutoMod rules.",
                SERVER,
            ),
        ],
    ),
    (
        "Membership Permissions",
        &[
            p(0, "Create Invite", "Allows members to invite new people to this server.", BOTH),
            p(26, "Change Nickname", "Allows members to change their own nickname, a custom name for just this server.", SERVER),
            p(27, "Manage Nicknames", "Allows members to change the nicknames of other members.", SERVER),
            p(1, "Kick, Approve, and Reject Members", "Kick will remove other members from this server. Kicked members will be able to rejoin if they have another invite.", SERVER),
            p(2, "Ban Members", "Allows members to permanently ban and delete the message history of other members from this server.", SERVER),
            p(
                40,
                "Timeout Members",
                "When you put a user in timeout they will not be able to send messages in chat, reply within threads, react to messages, or speak in voice or Stage channels.",
                SERVER,
            ),
        ],
    ),
    (
        "Text Channel Permissions",
        &[
            pc(11, "Send Messages and Create Posts", "Send Messages", "Allows members to send messages in text channels and create posts in forum channels.", BOTH),
            p(38, "Send Messages in Threads and Posts", "Allows members to send messages in threads and in posts on forum channels.", TEXT),
            p(35, "Create Public Threads", "Allows members to create threads that everyone in a channel can view.", TEXT),
            p(36, "Create Private Threads", "Allows members to create invite-only threads.", TEXT),
            p(14, "Embed Links", "Allows links that members share to show embedded content in text channels.", BOTH),
            p(15, "Attach Files", "Allows members to upload files or media in text channels.", BOTH),
            p(
                6,
                "Add Reactions",
                "Allows members to add new emoji reactions to a message. If this permission is disabled, members can still react using any existing reactions on a message.",
                BOTH,
            ),
            p(18, "Use External Emoji", "Allows members to use emoji from other servers, if they're a Discord Nitro member.", BOTH),
            p(37, "Use External Stickers", "Allows members to use stickers from other servers, if they're a Discord Nitro member.", BOTH),
            p(
                17,
                "Mention @everyone, @here, and All Roles",
                "Allows members to use @everyone or @here, and to @mention all roles, even if the role's \"Allow anyone to mention this role\" permission is disabled.",
                BOTH,
            ),
            p(13, "Manage Messages", "Allows members to delete messages by other members.", BOTH),
            p(51, "Pin Messages", "Allows members to pin or unpin any message.", BOTH),
            p(34, "Manage Threads and Posts", "Allows members to rename, delete, close, and turn on slow mode for threads and posts. They can also view private threads.", TEXT),
            p(
                16,
                "Read Message History",
                "Allows members to read previous messages sent in channels. If this permission is disabled, members only see messages sent while they are online.",
                BOTH,
            ),
            p(12, "Send Text-to-Speech Messages", "Allows members to send text-to-speech messages by starting a message with /tts.", BOTH),
            p(46, "Send Voice Messages", "Allows members to send voice messages.", BOTH),
            p(49, "Create Polls", "Allows members to create polls.", BOTH),
        ],
    ),
    (
        "Voice Channel Permissions",
        &[
            p(20, "Connect", "Allows members to join voice channels and hear others.", VOICE),
            p(
                21,
                "Speak",
                "Allows members to talk in voice channels. If this permission is disabled, members are default muted until somebody with the \"Mute Members\" permission un-mutes them.",
                VOICE,
            ),
            p(9, "Video", "Allows members to share their video, screen share, or stream a game in this server.", VOICE),
            p(42, "Use Soundboard", "Allows members to send sounds from the server soundboard.", VOICE),
            p(45, "Use External Sounds", "Allows members to use sounds from other servers, if they're a Discord Nitro member.", VOICE),
            p(25, "Use Voice Activity", "Allows members to speak in voice channels by simply talking. If disabled, members are required to use Push-to-talk.", VOICE),
            p(
                8,
                "Priority Speaker",
                "Allows members to be more easily heard in voice channels. When activated, the volume of others without this permission will be automatically lowered.",
                VOICE,
            ),
            p(22, "Mute Members", "Allows members to mute other members in voice channels for everyone.", VOICE),
            p(23, "Deafen Members", "Allows members to deafen other members in voice channels, which means they won't be able to speak or hear others.", VOICE),
            p(
                24,
                "Move Members",
                "Allows members to disconnect or move other members between voice channels that the member with this permission has access to.",
                VOICE,
            ),
            p(48, "Set Voice Channel Status", "Allows members to create and edit voice channel status.", VOICE),
        ],
    ),
    (
        "Apps Permissions",
        &[
            p(31, "Use Application Commands", "Allows members to use commands from applications, including slash commands and context menu commands.", BOTH),
            p(39, "Use Activities", "Allows members to use Activities in this server.", BOTH),
            p(50, "Use External Apps", "Allows apps that members have added to their account to post messages in this server.", BOTH),
        ],
    ),
    (
        "Stage Channel Permissions",
        &[p(32, "Request to Speak", "Allows requests to speak in Stage channels. Stage moderators manually approve or deny each request.", VOICE)],
    ),
    (
        "Events Permissions",
        &[
            p(44, "Create Events", "Allows members to create events.", VOICE),
            p(33, "Manage Events", "Allows members to edit and cancel events.", VOICE),
        ],
    ),
    (
        "Advanced Permissions",
        &[p(
            3,
            "Administrator",
            "Members with this permission will have every permission and will also bypass all channel specific permissions or restrictions. This is a dangerous permission to grant.",
            SERVER,
        )],
    ),
];

// ---- constants -----------------------------------------------------------------

/// Discord's slowmode choices.
pub(super) const SLOWMODE: &[(u32, &str)] = &[
    (0, "Off"),
    (5, "5 seconds"),
    (10, "10 seconds"),
    (15, "15 seconds"),
    (30, "30 seconds"),
    (60, "1 minute"),
    (120, "2 minutes"),
    (300, "5 minutes"),
    (600, "10 minutes"),
    (900, "15 minutes"),
    (1800, "30 minutes"),
    (3600, "1 hour"),
    (7200, "2 hours"),
    (21600, "6 hours"),
];

const AFK_TIMEOUTS: &[(u32, &str)] = &[(60, "1 minute"), (300, "5 minutes"), (900, "15 minutes"), (1800, "30 minutes"), (3600, "1 hour")];

/// System channel flags are "suppress" bits: a toggle is on when its bit is clear.
const SYSTEM_FLAGS: &[(u64, &str)] = &[
    (1 << 0, "Send a random welcome message when someone joins this server."),
    (1 << 3, "Prompt members to reply to welcome messages with a sticker."),
    (1 << 1, "Send a message when someone boosts this server."),
    (1 << 2, "Send helpful tips for server setup."),
];

/// Discord's colour presets for roles and server folders (two rows of ten).
pub(super) const ROLE_COLORS: [u32; 20] = [
    0x1abc9c, 0x2ecc71, 0x3498db, 0x9b59b6, 0xe91e63, 0xf1c40f, 0xe67e22, 0xe74c3c, 0x95a5a6, 0x607d8b, 0x11806a,
    0x1f8b4c, 0x206694, 0x71368a, 0xad1457, 0xc27c0e, 0xa84300, 0x992d22, 0x979c9f, 0x546e7a,
];
/// What "no colour" (0) looks like.
const DEFAULT_ROLE_COLOR: u32 = 0x99aab5;

const GREEN: Color32 = Color32::from_rgb(0x24, 0x80, 0x46);

pub(super) const IMAGE_EXTS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

// ---- state ---------------------------------------------------------------------

fn state_id() -> egui::Id {
    egui::Id::new("server_settings_state")
}

fn tag_guild(g: Id) -> String {
    format!("ss:guild:{g}")
}
fn tag_profile(g: Id) -> String {
    format!("ss:profile:{g}")
}
fn tag_roles(g: Id) -> String {
    format!("ss:roles:{g}")
}
fn tag_counts(g: Id) -> String {
    format!("ss:role-counts:{g}")
}
fn tag_emojis(g: Id) -> String {
    format!("ss:emojis:{g}")
}
fn tag_invites(g: Id) -> String {
    format!("ss:invites:{g}")
}
fn tag_bans(g: Id) -> String {
    format!("ss:bans:{g}")
}
fn tag_channel(c: Id) -> String {
    format!("ss:channel:{c}")
}
fn tag_widget(g: Id) -> String {
    format!("ss:widget:{g}")
}
fn tag_ch_invites(c: Id) -> String {
    format!("ss:channel-invites:{c}")
}
/// Discord's voice regions, for a voice channel's Region Override.
const TAG_REGIONS: &str = "ss:voice-regions";

/// Discord's names for its Server Settings sections (as in its server
/// context menu's "Server Settings ›" ids), to RustCord's pages.
fn page_for_key(key: &str) -> Option<Page> {
    Some(match key {
        "PROFILE" | "OVERVIEW" => Page::Overview,
        "TAG" => Page::Tag,
        "ENGAGEMENT" => Page::Engagement,
        "BOOST_PERKS" => Page::BoostPerks,
        "EMOJI" => Page::Emoji,
        "STICKERS" => Page::Stickers,
        "SOUNDBOARD" => Page::Soundboard,
        "MEMBERS" => Page::Members,
        "ROLES" => Page::Roles,
        "INVITES" => Page::Invites,
        "ACCESS" => Page::Access,
        "INTEGRATIONS" => Page::Integrations,
        "MODERATION" => Page::Safety,
        "AUDIT_LOG" => Page::AuditLog,
        "BANS" => Page::Bans,
        "GUILD_AUTOMOD" => Page::AutoMod,
        "COMMUNITY" => Page::Community,
        "ANALYTICS" => Page::Insights,
        "GUILD_TEMPLATES" => Page::Template,
        _ => return None,
    })
}

static SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Server(Id),
    Channel(Id),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Page {
    /// "Server Profile": name, icon, description.
    Overview,
    /// Server Tag (servers with the Server Tag perk).
    Tag,
    /// System messages, default notifications, inactive channel, widget.
    Engagement,
    /// Boost progress bar, banner, invite background, custom invite link.
    BoostPerks,
    Emoji,
    Stickers,
    Soundboard,
    Members,
    Roles,
    Invites,
    /// Who can join: invite only / apply to join, server rules.
    Access,
    /// Webhooks, followed channels, bots and apps.
    Integrations,
    /// "Safety Setup": verification level, 2FA, content filter, alerts.
    Safety,
    AuditLog,
    Bans,
    AutoMod,
    /// "Enable Community" / Community Settings.
    Community,
    /// Server Insights (Community servers, View Server Insights).
    Insights,
    /// Server Template.
    Template,
    ChOverview,
    ChPerms,
    ChInvites,
}

/// A form's values as loaded (`orig`) and as edited (`cur`).
#[derive(Clone)]
struct Edit<T> {
    orig: T,
    cur: T,
}

impl<T: Clone + PartialEq> Edit<T> {
    fn new(v: T) -> Self {
        Self { orig: v.clone(), cur: v }
    }
    fn dirty(&self) -> bool {
        self.orig != self.cur
    }
    fn reset(&mut self) {
        self.cur = self.orig.clone();
    }
}

#[derive(Clone, PartialEq, Default)]
struct GuildDraft {
    name: String,
    description: String,
    system_channel: Option<Id>,
    system_flags: u64,
    afk_channel: Option<Id>,
    afk_timeout: u32,
    notifications: u8,
    /// Boost Perks: "Show Boost progress bar".
    progress_bar: bool,
}

impl GuildDraft {
    fn from_value(v: &Value) -> Self {
        Self {
            name: vstr(v, "name").to_string(),
            description: vstr(v, "description").to_string(),
            system_channel: vid(v, "system_channel_id"),
            system_flags: vu64(v, "system_channel_flags"),
            afk_channel: vid(v, "afk_channel_id"),
            afk_timeout: match vu64(v, "afk_timeout") {
                0 => 300,
                n => n as u32,
            },
            notifications: vu64(v, "default_message_notifications") as u8,
            progress_bar: vbool(v, "premium_progress_bar_enabled"),
        }
    }
}

#[derive(Clone)]
enum IconEdit {
    Keep,
    Remove,
    New { data_uri: Arc<str>, preview: Arc<[u8]>, uri: String },
}

#[derive(Clone, PartialEq)]
struct RoleDraft {
    id: Id,
    name: String,
    color: u32,
    hoist: bool,
    mentionable: bool,
    perms: u64,
}

impl RoleDraft {
    fn from_value(v: &Value) -> Self {
        Self {
            id: vid(v, "id").unwrap_or_default(),
            name: vstr(v, "name").to_string(),
            color: vu64(v, "color") as u32,
            hoist: vbool(v, "hoist"),
            mentionable: vbool(v, "mentionable"),
            perms: vu64(v, "permissions"),
        }
    }
}

#[derive(Clone, PartialEq)]
struct ChanDraft {
    name: String,
    topic: String,
    slowmode: u32,
    nsfw: bool,
    /// Voice only, from a fresh GET (the gateway copy doesn't keep them).
    bitrate: Option<u32>,
    user_limit: Option<u32>,
    /// The voice region everyone in it is sent to (None: Discord picks).
    rtc_region: Option<String>,
    /// Channel flags: require tags, spoiler channel, hide media downloads.
    flags: u32,
    /// Forums: slowmode for messages in new posts.
    post_slowmode: u32,
    /// Minutes of quiet before new threads / posts leave the channel list.
    archive_after: u32,
    /// Forums: 0 not set (list), 1 list, 2 gallery.
    layout: u8,
    /// Forums: 0 recent activity, 1 creation time.
    sort: u8,
    /// Forums: "match_some" or "match_all".
    tag_matching: String,
    /// Forums: the reaction offered on every post (emoji id, unicode name).
    reaction: Option<(Option<Id>, Option<String>)>,
}

impl ChanDraft {
    fn from_channel(c: &discord::model::Channel) -> Self {
        Self {
            name: c.name.clone().unwrap_or_default(),
            topic: c.topic.clone().unwrap_or_default(),
            slowmode: c.rate_limit_per_user,
            nsfw: c.nsfw,
            bitrate: None,
            user_limit: None,
            rtc_region: None,
            flags: c.flags,
            post_slowmode: c.default_thread_rate_limit_per_user.unwrap_or(0),
            archive_after: c.default_auto_archive_duration.unwrap_or(4320),
            layout: c.default_forum_layout.unwrap_or(0),
            sort: c.default_sort_order.unwrap_or(0),
            tag_matching: c.default_tag_setting.clone().unwrap_or_else(|| "match_some".into()),
            reaction: c
                .default_reaction_emoji
                .as_ref()
                .map(|r| (r.emoji_id, r.emoji_name.clone().filter(|n| !n.is_empty())))
                .filter(|r| r.0.is_some() || r.1.is_some()),
        }
    }

    fn from_value(v: &Value) -> Self {
        let reaction = &v["default_reaction_emoji"];
        Self {
            name: vstr(v, "name").to_string(),
            topic: vstr(v, "topic").to_string(),
            slowmode: vu64(v, "rate_limit_per_user") as u32,
            nsfw: vbool(v, "nsfw"),
            bitrate: v.get("bitrate").and_then(Value::as_u64).map(|b| b as u32),
            user_limit: v.get("user_limit").and_then(Value::as_u64).map(|b| b as u32),
            rtc_region: v.get("rtc_region").and_then(Value::as_str).map(str::to_string),
            flags: vu64(v, "flags") as u32,
            post_slowmode: vu64(v, "default_thread_rate_limit_per_user") as u32,
            archive_after: v.get("default_auto_archive_duration").and_then(Value::as_u64).map_or(4320, |m| m as u32),
            layout: vu64(v, "default_forum_layout") as u8,
            sort: vu64(v, "default_sort_order") as u8,
            tag_matching: v.get("default_tag_setting").and_then(Value::as_str).unwrap_or("match_some").to_string(),
            reaction: Some((vid(reaction, "emoji_id"), reaction["emoji_name"].as_str().filter(|n| !n.is_empty()).map(str::to_string)))
                .filter(|r| r.0.is_some() || r.1.is_some()),
        }
    }
}

/// One permission overwrite: `kind` 0 = role, 1 = member.
#[derive(Clone, PartialEq, Debug)]
struct OwDraft {
    id: Id,
    kind: u8,
    allow: u64,
    deny: u64,
}

#[derive(Clone)]
enum Modal {
    DeleteRole { id: Id, name: String },
    AddRoleMembers(AddMembers),
    DeleteEmoji { id: Id, name: String },
    Unban { user: Id, name: String, reason: String },
    DeleteServer { typed: String },
    DeleteChannel,
    /// A forum's Create Tag / Edit Tag dialog.
    ForumTag(TagForm),
}

/// A Discord call in flight and what to do with its answer.
#[derive(Clone)]
enum Pending {
    SaveGuild,
    SaveTag,
    SaveRole,
    CreateRole,
    DeleteRole(Id),
    MoveRoles,
    AddRoleMembers(Id, Vec<Id>),
    RemoveRoleMember(Id, Id),
    UploadEmoji,
    RenameEmoji,
    DeleteEmoji(Id),
    RevokeInvite { code: String, list: String },
    Unban(Id),
    DeleteGuild,
    SaveChannel,
    SaveOverwrite(OwDraft),
    /// (role or member, 0 role / 1 member)
    AddOverwrite(Id, u8),
    RemoveOverwrite(Id),
    SyncPerms,
    SetPrivate(OwDraft),
    DeleteChannel,
    /// A forum tag made or changed, or (`removed`) deleted.
    ForumTag { removed: Option<Id> },
}

impl Pending {
    fn failure(&self) -> &'static str {
        match self {
            Pending::SaveGuild => "Couldn't save the server settings",
            Pending::SaveTag => "Couldn't save the Server Tag",
            Pending::SaveRole => "Couldn't save the role",
            Pending::CreateRole => "Couldn't create a role",
            Pending::DeleteRole(_) => "Couldn't delete the role",
            Pending::MoveRoles => "Couldn't move the role",
            Pending::AddRoleMembers(..) => "Couldn't add the members",
            Pending::RemoveRoleMember(..) => "Couldn't remove the member",
            Pending::UploadEmoji => "Couldn't upload the emoji",
            Pending::RenameEmoji => "Couldn't rename the emoji",
            Pending::DeleteEmoji(_) => "Couldn't delete the emoji",
            Pending::RevokeInvite { .. } => "Couldn't revoke the invite",
            Pending::Unban(_) => "Couldn't revoke the ban",
            Pending::DeleteGuild => "Couldn't delete the server",
            Pending::SaveChannel => "Couldn't save the channel",
            Pending::SaveOverwrite(_) => "Couldn't save the permissions",
            Pending::AddOverwrite(..) => "Couldn't add the role or member",
            Pending::RemoveOverwrite(_) => "Couldn't remove the permission overwrite",
            Pending::SyncPerms => "Couldn't sync the permissions",
            Pending::SetPrivate(_) => "Couldn't change who can see the channel",
            Pending::DeleteChannel => "Couldn't delete the channel",
            Pending::ForumTag { removed: None } => "Couldn't save the tag",
            Pending::ForumTag { removed: Some(_) } => "Couldn't remove the tag",
        }
    }

    fn is_save(&self) -> bool {
        matches!(self, Pending::SaveGuild | Pending::SaveTag | Pending::SaveRole | Pending::SaveChannel | Pending::SaveOverwrite(_))
    }
}

/// Everything the settings screen remembers between frames.
#[derive(Clone)]
struct Ss {
    target: Target,
    page: Page,
    /// The page the content was last drawn for: a new one starts at the
    /// top, as in Discord (also when the screen opens again).
    drawn: Option<(Page, bool)>,
    close: bool,
    /// When the user last tried to leave with unsaved changes (the bar shakes).
    nag_at: f64,
    modal: Option<Modal>,
    pending: Vec<(String, Pending)>,
    // Server → Overview
    guild: Option<Edit<GuildDraft>>,
    icon: IconEdit,
    // Server → Server Tag
    tag: Option<Edit<TagDraft>>,
    tag_ui: TagUi,
    // Server → Roles
    role_sel: Option<Id>,
    /// The role editor's tab: `TAB_DISPLAY`, `TAB_PERMS` or `TAB_MEMBERS`.
    role_tab: usize,
    role: Option<Edit<RoleDraft>>,
    hex: String,
    role_search: String,
    members_search: String,
    perm_search: String,
    // Server → Emoji: the emoji being renamed and its new name.
    emoji_edit: Option<(Id, String)>,
    // Server → Bans
    ban_search: String,
    // Channel → Overview
    chan: Option<Edit<ChanDraft>>,
    // Channel → Permissions
    ow_sel: Option<Id>,
    ow: Option<Edit<OwDraft>>,
}

impl Ss {
    fn new(target: Target, page: Page) -> Self {
        Self {
            target,
            page,
            drawn: None,
            close: false,
            nag_at: f64::NEG_INFINITY,
            modal: None,
            pending: Vec::new(),
            guild: None,
            icon: IconEdit::Keep,
            tag: None,
            tag_ui: TagUi::default(),
            role_sel: None,
            role_tab: TAB_DISPLAY,
            role: None,
            hex: String::new(),
            role_search: String::new(),
            members_search: String::new(),
            perm_search: String::new(),
            emoji_edit: None,
            ban_search: String::new(),
            chan: None,
            ow_sel: None,
            ow: None,
        }
    }

    /// Unsaved changes on the page that's showing.
    fn dirty(&self) -> bool {
        match self.page {
            Page::Overview | Page::Engagement | Page::BoostPerks => {
                self.guild.as_ref().is_some_and(Edit::dirty) || !matches!(self.icon, IconEdit::Keep)
            }
            Page::Tag => self.tag.as_ref().is_some_and(Edit::dirty),
            Page::Roles => self.role_sel.is_some() && self.role.as_ref().is_some_and(Edit::dirty),
            Page::ChOverview => self.chan.as_ref().is_some_and(Edit::dirty),
            Page::ChPerms => self.ow.as_ref().is_some_and(Edit::dirty),
            _ => false,
        }
    }

    fn reset(&mut self) {
        match self.page {
            Page::Overview | Page::Engagement | Page::BoostPerks => {
                if let Some(e) = self.guild.as_mut() {
                    e.reset();
                }
                self.icon = IconEdit::Keep;
            }
            Page::Tag => {
                if let Some(e) = self.tag.as_mut() {
                    e.reset();
                }
                self.tag_ui.colors_open = false;
            }
            Page::Roles => {
                if let Some(e) = self.role.as_mut() {
                    e.reset();
                    self.hex = hex_for(e.cur.color);
                }
            }
            Page::ChOverview => {
                if let Some(e) = self.chan.as_mut() {
                    e.reset();
                }
            }
            Page::ChPerms => {
                if let Some(e) = self.ow.as_mut() {
                    e.reset();
                }
            }
            _ => {}
        }
    }

    /// Whether you may leave this page / form; if not, the save bar nags.
    fn can_leave(&mut self, now: f64) -> bool {
        if self.dirty() {
            self.nag_at = now;
            false
        } else {
            true
        }
    }

    fn saving(&self) -> bool {
        self.pending.iter().any(|(_, p)| p.is_save())
    }

    fn busy(&self, f: impl Fn(&Pending) -> bool) -> bool {
        self.pending.iter().any(|(_, p)| f(p))
    }
}

/// Something the page asked for while drawing (done after, with `&mut self`).
enum Act {
    Close,
    Save,
    Refetch(String, String),
    PickIcon,
    CreateRole,
    DuplicateRole(Id),
    DeleteRole(Id),
    /// New positions for the roles that moved.
    MoveRoles(Vec<(Id, i64)>),
    ViewAs(Id),
    AddRoleMembers(Id, Vec<Id>),
    RemoveRoleMember(Id, Id),
    UploadEmoji,
    RenameEmoji(Id, String),
    DeleteEmoji(Id),
    RevokeInvite { code: String, list: String },
    Unban(Id),
    DeleteGuild,
    /// (role or member, 0 role / 1 member)
    AddOverwrite(Id, u8),
    RemoveOverwrite(Id),
    SyncPerms,
    SetPrivate(bool),
    DeleteChannel,
    /// The open tag dialog's Save.
    SaveForumTag,
    DeleteForumTag(Id),
    /// Another page of this screen (a link in a page's text).
    Goto(Page),
    /// Say something in a toast.
    Note(&'static str),
    OpenUrl(&'static str),
    /// Server Tag → "Adopt Tag": wear this server's tag.
    AdoptTag,
    /// Server Tag → a locked badge / "Unlock with Boosting": the badge packs.
    BadgePacks,
    /// Anything a page in another file needs done with `&mut RustCord` (the
    /// pages in `ss_*.rs` keep their own state in egui's temp memory).
    Run(Box<dyn FnOnce(&mut RustCord)>),
}

/// A role as the REST API gives it.
struct RoleRow {
    id: Id,
    name: String,
    color: u32,
    position: i64,
    managed: bool,
}

fn parse_roles(v: &Value) -> Vec<RoleRow> {
    let mut roles: Vec<RoleRow> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(RoleRow {
                id: vid(r, "id")?,
                name: vstr(r, "name").to_string(),
                color: vu64(r, "color") as u32,
                position: r.get("position").and_then(Value::as_i64).unwrap_or(0),
                managed: vbool(r, "managed"),
            })
        })
        .collect();
    roles.sort_by_key(|r| (std::cmp::Reverse(r.position), r.id));
    roles
}

struct ChanOpt {
    id: Id,
    name: String,
    category: String,
}

// ---- entry points ----------------------------------------------------------------

/// Where a forum's "Get Started" checklist step takes you in its settings.
#[derive(Clone, Copy)]
pub enum ForumSetup {
    Permissions,
    Guidelines,
    Tags,
    Reaction,
}

impl RustCord {
    /// Open Server Settings for `guild`.
    pub fn open_server_settings(&mut self, guild: Id) {
        if !self.store.guilds.contains_key(&guild) {
            return;
        }
        let target = Target::Server(guild);
        let page = self.ss_pages(target).first().copied().unwrap_or(Page::Overview);
        // Fresh data every time the screen opens.
        self.api(&tag_guild(guild), Method::GET, format!("/guilds/{guild}"), None);
        roles_page::close_role_menu(&self.ctx);
        // (Each role's member list is asked for again too.)
        self.api_results.retain(|tag, _| !tag.starts_with("ss:role-members:"));
        for tag in [tag_profile(guild), tag_roles(guild), tag_counts(guild), tag_emojis(guild), tag_invites(guild), tag_bans(guild)] {
            self.api_take(&tag);
        }
        self.ss_open(Ss::new(target, page));
    }

    /// Open Server Settings on its Roles page (its first page if you can't
    /// manage roles): where a boosted server's role styles are set.
    pub fn open_server_roles(&mut self, guild: Id) {
        self.open_server_settings(guild);
        if self.ss_pages(Target::Server(guild)).contains(&Page::Roles) {
            let ctx = self.ctx.clone();
            if let Some(mut st) = ctx.data(|d| d.get_temp::<Ss>(state_id())) {
                st.page = Page::Roles;
                ctx.data_mut(|d| d.insert_temp(state_id(), st));
            }
        }
    }

    /// Open Server Settings on Roles with `role`'s editor open (Mod View's
    /// role chips), or on its first page when you can't manage roles.
    pub fn open_server_role(&mut self, guild: Id, role: Id) {
        self.open_server_roles(guild);
        let ctx = self.ctx.clone();
        if let Some(mut st) = ctx.data(|d| d.get_temp::<Ss>(state_id())).filter(|st| st.page == Page::Roles) {
            st.role_sel = Some(role);
            ctx.data_mut(|d| d.insert_temp(state_id(), st));
        }
    }

    /// Open Server Settings on its Server Tag page (its first page when you
    /// can't manage the server): where the tag's letters, badge and colours
    /// are set, or the "Unlock with Boosting" prompt without the perk.
    pub fn open_server_tag(&mut self, guild: Id) {
        self.open_server_settings(guild);
        if self.ss_pages(Target::Server(guild)).contains(&Page::Tag) {
            let ctx = self.ctx.clone();
            if let Some(mut st) = ctx.data(|d| d.get_temp::<Ss>(state_id())) {
                st.page = Page::Tag;
                ctx.data_mut(|d| d.insert_temp(state_id(), st));
            }
        }
    }

    /// Open Server Settings on the page Discord calls `key` ("ROLES",
    /// "AUDIT_LOG"…; see `guild_menu::SETTINGS_PAGES`), or its first page
    /// when you can't open that one.
    pub fn open_server_settings_at(&mut self, guild: Id, key: &str) {
        self.open_server_settings(guild);
        let Some(page) = page_for_key(key).filter(|p| self.ss_pages(Target::Server(guild)).contains(p)) else { return };
        let ctx = self.ctx.clone();
        if let Some(mut st) = ctx.data(|d| d.get_temp::<Ss>(state_id())) {
            st.page = page;
            ctx.data_mut(|d| d.insert_temp(state_id(), st));
        }
    }

    /// Whether you can open the Server Settings page Discord calls `key`.
    pub fn server_settings_has(&self, guild: Id, key: &str) -> bool {
        page_for_key(key).is_some_and(|p| self.ss_pages(Target::Server(guild)).contains(&p))
    }

    /// Open a forum's Channel Settings where a "Get Started" step is done.
    pub fn open_forum_setup(&mut self, channel: Id, step: ForumSetup) {
        self.open_channel_settings(channel);
        let ctx = self.ctx.clone();
        let Some(mut st) = ctx.data(|d| d.get_temp::<Ss>(state_id())) else { return };
        match step {
            ForumSetup::Permissions => {
                if self.ss_pages(st.target).contains(&Page::ChPerms) {
                    st.page = Page::ChPerms;
                }
            }
            ForumSetup::Guidelines => ctx.memory_mut(|m| m.request_focus(egui::Id::new("ss_channel_topic"))),
            ForumSetup::Tags => st.modal = Some(Modal::ForumTag(TagForm::new())),
            ForumSetup::Reaction => {
                let at = ctx.screen_rect().center() - vec2(200.0, 220.0);
                let target = crate::features::PickerTarget::Settings { channel, slot: crate::features::EmojiSlot::Reaction };
                self.open_emoji_picker(target, at);
            }
        }
        ctx.data_mut(|d| d.insert_temp(state_id(), st));
    }

    /// Open Channel Settings for `channel`.
    pub fn open_channel_settings(&mut self, channel: Id) {
        let Some(c) = self.store.channels.get(&channel) else { return };
        let Some(guild) = c.guild_id else {
            // Group DMs have no settings screen: the small rename dialog does.
            self.open_channel_editor(channel);
            return;
        };
        let target = Target::Channel(channel);
        let page = self.ss_pages(target).first().copied().unwrap_or(Page::ChOverview);
        self.api(&tag_channel(channel), Method::GET, format!("/channels/{channel}"), None);
        self.api_take(&tag_ch_invites(channel));
        self.api_get_once(&tag_guild(guild), format!("/guilds/{guild}"));
        self.ss_open(Ss::new(target, page));
    }

    fn ss_open(&mut self, st: Ss) {
        self.server_menu = None;
        self.ctx.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
        self.ctx.data_mut(|d| d.insert_temp(state_id(), st));
    }

    /// Close Server / Channel Settings without asking about unsaved changes
    /// (after the server changed hands, as Discord does).
    pub fn close_server_settings(&self) {
        self.ctx.data_mut(|d| d.remove::<Ss>(state_id()));
    }

    /// Is Server / Channel Settings showing?
    pub fn server_settings_is_open(&self) -> bool {
        self.ctx.data(|d| d.get_temp::<Ss>(state_id()).is_some())
    }

    /// Draws whichever settings screen is open (called every frame).
    pub fn server_settings_ui(&mut self, ctx: &egui::Context) {
        let Some(mut st) = ctx.data(|d| d.get_temp::<Ss>(state_id())) else {
            if std::mem::take(&mut self.server_settings_shown) {
                // Just closed: the audit log's pages (and the people they
                // name) go with it; it loads afresh when opened anyway.
                self.api_results.retain(|tag, _| !tag.starts_with("ss:audit"));
                self.api_pending.retain(|tag| !tag.starts_with("ss:audit"));
            }
            // Closed with a page's dialog up: drop its Esc guard (see `expression_pages::dialog`).
            expression_pages::release_dialog_ctx(ctx);
            return;
        };
        self.server_settings_shown = true;
        // Logged out, or the server / channel is gone.
        if self.store.me.is_none() || !self.ss_target_alive(st.target) {
            ctx.data_mut(|d| d.remove::<Ss>(state_id()));
            return;
        }
        let now = ctx.input(|i| i.time);
        self.ss_poll(&mut st);
        forum_settings::take_emoji(ctx, &mut st);
        let mut acts = Vec::new();
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !ctx.memory(|m| m.any_popup_open()) && !roles_page::role_menu_open(ctx) {
            if st.modal.is_some() {
                st.modal = None;
            } else if st.tag_ui.colors_open {
                st.tag_ui.colors_open = false;
            } else if st.emoji_edit.is_some() {
                st.emoji_edit = None;
            } else {
                acts.push(Act::Close);
            }
        }
        self.ss_prepare(&mut st);
        let t = self.theme.clone();
        if !st.close {
            self.ss_overlay(ctx, &t, &mut st, &mut acts, now);
            self.ss_modal(ctx, &t, &mut st, &mut acts);
            // The emoji picker a forum's settings opened stays above the tag dialog.
            if self.emoji_picker.as_ref().is_some_and(|p| matches!(p.target, crate::features::PickerTarget::Settings { .. })) {
                ctx.set_sublayer(egui::LayerId::new(Order::Tooltip, egui::Id::new("ss_modal")), egui::LayerId::new(Order::Tooltip, egui::Id::new("emoji_picker")));
            }
        }
        for a in acts {
            self.ss_act(a, &mut st, now);
        }
        if st.close {
            ctx.data_mut(|d| d.remove::<Ss>(state_id()));
            return;
        }
        // The chat composer underneath mustn't keep the keyboard (chat.rs
        // doesn't grab it while this is open; drop it if it had it).
        let composer = self.current_channel.map(|c| egui::Id::new(("composer", c.0)));
        if let Some(c) = composer.filter(|c| ctx.memory(|m| m.has_focus(*c))) {
            ctx.memory_mut(|m| m.surrender_focus(c));
        }
        if now - st.nag_at < 1.0 {
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.insert_temp(state_id(), st));
    }
}

// ---- plumbing --------------------------------------------------------------------

impl RustCord {
    fn ss_target_alive(&self, target: Target) -> bool {
        if self.store.guilds.is_empty() {
            // (Re)connecting: the store is still empty.
            return true;
        }
        match target {
            Target::Server(g) => self.store.guilds.contains_key(&g),
            Target::Channel(c) => self.store.channels.contains_key(&c),
        }
    }

    fn ss_guild(&self, target: Target) -> Option<Id> {
        match target {
            Target::Server(g) => Some(g),
            Target::Channel(c) => self.store.channels.get(&c).and_then(|c| c.guild_id),
        }
    }

    fn ss_is_owner(&self, g: Id) -> bool {
        let owner = self.store.guilds.get(&g).and_then(|gs| gs.guild.owner_id);
        owner.is_some() && owner == self.store.me_id()
    }

    /// The pages your permissions allow (owner / Administrator: all).
    fn ss_pages(&self, target: Target) -> Vec<Page> {
        let mut v = Vec::new();
        match target {
            Target::Server(g) => {
                let p = self.store.guild_perms(g);
                let Some(gs) = self.store.guilds.get(&g) else { return v };
                let feature = |f: &str| super::guild_pages::has_feature(&gs.guild, f);
                let manage = p & MANAGE_GUILD != 0;
                // Discord's order (2026-11-23): profile pages, Expression,
                // People, Apps, Moderation, then Community and Template.
                if manage {
                    v.push(Page::Overview);
                    // Discord lists Server Tag even before the perk is unlocked.
                    v.push(Page::Tag);
                    v.push(Page::Engagement);
                    v.push(Page::BoostPerks);
                }
                if p & (MANAGE_GUILD_EXPRESSIONS | CREATE_GUILD_EXPRESSIONS) != 0 {
                    v.extend([Page::Emoji, Page::Stickers, Page::Soundboard]);
                }
                if p & (MANAGE_GUILD | MANAGE_ROLES | KICK_MEMBERS | BAN_MEMBERS | MODERATE_MEMBERS) != 0 {
                    v.push(Page::Members);
                }
                if p & MANAGE_ROLES != 0 {
                    v.push(Page::Roles);
                }
                if manage {
                    v.push(Page::Invites);
                    v.push(Page::Access);
                }
                if p & (MANAGE_GUILD | MANAGE_WEBHOOKS) != 0 {
                    v.push(Page::Integrations);
                }
                if manage {
                    v.push(Page::Safety);
                }
                if p & VIEW_AUDIT_LOG != 0 {
                    v.push(Page::AuditLog);
                }
                if p & BAN_MEMBERS != 0 {
                    v.push(Page::Bans);
                }
                if manage {
                    v.push(Page::AutoMod);
                    v.push(Page::Community);
                }
                if p & VIEW_GUILD_ANALYTICS != 0 && feature("COMMUNITY") {
                    v.push(Page::Insights);
                }
                if manage {
                    v.push(Page::Template);
                }
            }
            Target::Channel(c) => {
                let Some(ch) = self.store.channels.get(&c) else { return v };
                let p = ch.guild_id.map(|g| self.store.guild_perms(g)).unwrap_or(0);
                let thread = channel_kind::is_thread(ch.kind);
                if p & MANAGE_CHANNELS != 0 {
                    v.push(Page::ChOverview);
                }
                if p & MANAGE_ROLES != 0 && !thread {
                    v.push(Page::ChPerms);
                }
                if p & MANAGE_CHANNELS != 0 && !thread && ch.kind != channel_kind::GUILD_CATEGORY {
                    v.push(Page::ChInvites);
                }
            }
        }
        v
    }

    fn ss_can_edit_role(&self, g: Id, r: &RoleRow) -> bool {
        if r.managed || self.store.guild_perms(g) & MANAGE_ROLES == 0 {
            return false;
        }
        r.id == g || r.position < self.store.my_top_role(g)
    }

    /// Start a Discord call; `ss_poll` handles its answer.
    fn ss_send(&mut self, st: &mut Ss, p: Pending, method: Method, path: String, body: Option<Value>) {
        let tag = format!("ss:act:{}", next_seq());
        self.api(&tag, method, path, body);
        st.pending.push((tag, p));
    }

    fn ss_list_mut(&mut self, tag: &str) -> Option<&mut Vec<Value>> {
        match self.api_results.get_mut(tag) {
            Some(Ok(Value::Array(a))) => Some(a),
            _ => None,
        }
    }

    /// Replace the item with `v`'s id in a loaded list (or add it).
    fn ss_list_upsert(&mut self, tag: &str, v: &Value) {
        let Some(id) = vid(v, "id") else { return };
        if let Some(list) = self.ss_list_mut(tag) {
            match list.iter_mut().find(|x| vid(x, "id") == Some(id)) {
                Some(slot) => *slot = v.clone(),
                None => list.push(v.clone()),
            }
        }
    }

    fn ss_list_remove(&mut self, tag: &str, gone: impl Fn(&Value) -> bool) {
        if let Some(list) = self.ss_list_mut(tag) {
            list.retain(|x| !gone(x));
        }
    }

    /// The emoji pickers read the store: give it the list you just changed.
    fn ss_sync_store_emojis(&mut self, g: Id) {
        let Some(Ok(Value::Array(list))) = self.api_result(&tag_emojis(g)) else { return };
        let emojis: Vec<GuildEmoji> = list.iter().filter_map(|v| GuildEmoji::deserialize(v).ok()).collect();
        if let Some(gs) = self.store.guilds.get_mut(&g) {
            gs.guild.emojis = emojis;
            self.store.emoji_rev += 1;
        }
    }

    fn ss_set_overwrite(&mut self, channel: Id, d: &OwDraft) {
        if let Some(c) = self.store.channels.get_mut(&channel) {
            let ow = PermissionOverwrite { id: d.id, kind: json!(d.kind), allow: d.allow.to_string(), deny: d.deny.to_string() };
            match c.permission_overwrites.iter_mut().find(|o| o.id == d.id) {
                Some(slot) => *slot = ow,
                None => c.permission_overwrites.push(ow),
            }
        }
    }

    /// Handle the answers to RustCord's calls that came in.
    fn ss_poll(&mut self, st: &mut Ss) {
        let pending = std::mem::take(&mut st.pending);
        for (tag, p) in pending {
            match self.api_take(&tag) {
                None => st.pending.push((tag, p)),
                Some(Err(e)) => {
                    let mut text = format!("{}: {e}", tr(p.failure()));
                    if matches!(p, Pending::SaveTag) && (e.contains("429") || e.to_lowercase().contains("rate limit")) {
                        text = tr("Too many server tag updates. Please try again later.").into();
                    }
                    if matches!(p, Pending::DeleteGuild) && (e.to_lowercase().contains("two factor") || e.contains("60003")) {
                        text.push_str(tr(" (Discord wants your two-factor code: delete it on discord.com)"));
                    }
                    self.toast(text, true);
                }
                Some(Ok(v)) => self.ss_done(st, p, v),
            }
        }
    }

    fn ss_done(&mut self, st: &mut Ss, p: Pending, v: Value) {
        let guild = self.ss_guild(st.target);
        let channel = match st.target {
            Target::Channel(c) => Some(c),
            Target::Server(_) => None,
        };
        match p {
            Pending::SaveGuild => {
                let Some(g) = guild else { return };
                st.guild = Some(Edit::new(GuildDraft::from_value(&v)));
                st.icon = IconEdit::Keep;
                if let Some(gs) = self.store.guilds.get_mut(&g) {
                    if let Some(n) = v["name"].as_str() {
                        gs.guild.name = n.to_string();
                    }
                    gs.guild.icon = v["icon"].as_str().map(String::from);
                }
                self.api_results.insert(tag_guild(g), Ok(v));
            }
            Pending::SaveTag => {
                let Some(g) = guild else { return };
                st.tag = Some(Edit::new(TagDraft::from_value(&v)));
                // The tag card and the tag picker show the same profile.
                if let Ok(profile) = discord::model::GuildProfile::deserialize(&v) {
                    self.guild_profiles.insert(g, Ok(profile));
                }
                self.api_results.insert(tag_profile(g), Ok(v));
            }
            Pending::SaveRole | Pending::CreateRole => {
                let Some(g) = guild else { return };
                let d = RoleDraft::from_value(&v);
                self.ss_list_upsert(&tag_roles(g), &v);
                self.store.upsert_role(&json!({ "guild_id": g.to_string(), "role": v }));
                st.hex = hex_for(d.color);
                if matches!(p, Pending::CreateRole) {
                    st.role_sel = Some(d.id);
                    st.role_tab = TAB_DISPLAY;
                }
                st.role = Some(Edit::new(d));
            }
            Pending::DeleteRole(id) => {
                let Some(g) = guild else { return };
                self.ss_list_remove(&tag_roles(g), |r| vid(r, "id") == Some(id));
                self.store.remove_role(&json!({ "guild_id": g.to_string(), "role_id": id.to_string() }));
                if self.store.view_as == Some((g, id)) {
                    self.store.view_as = None;
                }
                if st.role_sel == Some(id) {
                    st.role_sel = None;
                    st.role = None;
                }
            }
            Pending::MoveRoles => {
                let Some(g) = guild else { return };
                for role in v.as_array().into_iter().flatten() {
                    self.store.upsert_role(&json!({ "guild_id": g.to_string(), "role": role }));
                }
                self.api_results.insert(tag_roles(g), Ok(v));
            }
            Pending::AddRoleMembers(role, users) => {
                let Some(g) = guild else { return };
                if let Some(list) = self.ss_list_mut(&tag_role_members(g, role)) {
                    list.extend(users.iter().map(|u| json!(u.to_string())));
                }
                self.api(&tag_counts(g), Method::GET, format!("/guilds/{g}/roles/member-counts"), None);
            }
            Pending::RemoveRoleMember(role, user) => {
                let Some(g) = guild else { return };
                self.ss_list_remove(&tag_role_members(g, role), |u| Id::from_value(u) == Some(user));
                self.api(&tag_counts(g), Method::GET, format!("/guilds/{g}/roles/member-counts"), None);
            }
            Pending::UploadEmoji | Pending::RenameEmoji => {
                let Some(g) = guild else { return };
                self.ss_list_upsert(&tag_emojis(g), &v);
                self.ss_sync_store_emojis(g);
            }
            Pending::DeleteEmoji(id) => {
                let Some(g) = guild else { return };
                self.ss_list_remove(&tag_emojis(g), |e| vid(e, "id") == Some(id));
                self.ss_sync_store_emojis(g);
            }
            Pending::RevokeInvite { code, list } => {
                self.ss_list_remove(&list, |i| vstr(i, "code") == code);
            }
            Pending::Unban(user) => {
                let Some(g) = guild else { return };
                self.ss_list_remove(&tag_bans(g), |b| vid(&b["user"], "id") == Some(user));
            }
            Pending::DeleteGuild => {
                self.toast(tr("Server deleted."), false);
                st.close = true;
            }
            Pending::SaveChannel => {
                let Some(c) = channel else { return };
                self.store.upsert_channel(&v);
                st.chan = Some(Edit::new(ChanDraft::from_value(&v)));
                self.api_results.insert(tag_channel(c), Ok(v));
            }
            Pending::SaveOverwrite(d) => {
                let Some(c) = channel else { return };
                self.ss_set_overwrite(c, &d);
                if let Some(e) = st.ow.as_mut().filter(|e| e.orig.id == d.id) {
                    e.orig = d;
                }
            }
            Pending::AddOverwrite(id, kind) => {
                let Some(c) = channel else { return };
                self.ss_set_overwrite(c, &OwDraft { id, kind, allow: 0, deny: 0 });
                st.ow_sel = Some(id);
                st.ow = None;
            }
            Pending::RemoveOverwrite(id) => {
                let Some(c) = channel else { return };
                if let Some(ch) = self.store.channels.get_mut(&c) {
                    ch.permission_overwrites.retain(|o| o.id != id);
                }
                if st.ow_sel == Some(id) {
                    st.ow_sel = None;
                    st.ow = None;
                }
            }
            Pending::SyncPerms => {
                if v.is_object() {
                    self.store.upsert_channel(&v);
                }
                if !st.ow.as_ref().is_some_and(Edit::dirty) {
                    st.ow = None;
                }
            }
            Pending::SetPrivate(d) => {
                let Some(c) = channel else { return };
                self.ss_set_overwrite(c, &d);
                // An open @everyone form takes the new View Channel state and
                // keeps its other edits.
                if let Some(e) = st.ow.as_mut().filter(|e| e.orig.id == d.id) {
                    let s = tri_get(d.allow, d.deny, VIEW_CHANNEL);
                    (e.orig.allow, e.orig.deny) = tri_set(e.orig.allow, e.orig.deny, VIEW_CHANNEL, s);
                    (e.cur.allow, e.cur.deny) = tri_set(e.cur.allow, e.cur.deny, VIEW_CHANNEL, s);
                }
            }
            Pending::DeleteChannel => {
                self.toast(tr("Channel deleted."), false);
                st.close = true;
            }
            Pending::ForumTag { removed } => {
                let Some(c) = channel else { return };
                // Discord answers with the forum and its tags.
                if vid(&v, "id") == Some(c) {
                    self.store.upsert_channel(&v);
                    self.api_results.insert(tag_channel(c), Ok(v));
                } else if let (Some(tag), Some(ch)) = (removed, self.store.channels.get_mut(&c)) {
                    ch.available_tags.retain(|g| g.id != tag);
                }
                if matches!(st.modal, Some(Modal::ForumTag(_))) {
                    st.modal = None;
                }
            }
        }
    }

    /// Fetch what the open page shows, and fill its form once loaded.
    fn ss_prepare(&mut self, st: &mut Ss) {
        match st.target {
            Target::Server(g) => match st.page {
                Page::Overview | Page::Engagement | Page::BoostPerks => {
                    let tag = tag_guild(g);
                    self.api_get_once(&tag, format!("/guilds/{g}"));
                    if st.guild.is_none() {
                        if let Some(Ok(v)) = self.api_result(&tag) {
                            st.guild = Some(Edit::new(GuildDraft::from_value(v)));
                        }
                    }
                }
                Page::Tag => {
                    let tag = tag_profile(g);
                    self.api_get_once(&tag, format!("/guilds/{g}/profile"));
                    if st.tag.is_none() {
                        if let Some(Ok(v)) = self.api_result(&tag) {
                            st.tag = Some(Edit::new(TagDraft::from_value(v)));
                        }
                    }
                }
                Page::Roles => {
                    self.api_get_once(&tag_roles(g), format!("/guilds/{g}/roles"));
                    self.api_get_once(&tag_counts(g), format!("/guilds/{g}/roles/member-counts"));
                }
                Page::Emoji => {
                    self.api_get_once(&tag_emojis(g), format!("/guilds/{g}/emojis"));
                    self.api_get_once(&tag_guild(g), format!("/guilds/{g}"));
                }
                Page::Invites => self.api_get_once(&tag_invites(g), format!("/guilds/{g}/invites")),
                Page::Bans => self.api_get_once(&tag_bans(g), format!("/guilds/{g}/bans?limit=1000")),
                _ => {}
            },
            Target::Channel(c) => {
                let guild = self.store.channels.get(&c).and_then(|ch| ch.guild_id);
                match st.page {
                    Page::ChOverview => {
                        self.api_get_once(&tag_channel(c), format!("/channels/{c}"));
                        if let Some(g) = guild {
                            self.api_get_once(&tag_guild(g), format!("/guilds/{g}"));
                        }
                        if self.store.channels.get(&c).is_some_and(|ch| channel_kind::is_voice(ch.kind)) {
                            self.api_get_once(TAG_REGIONS, "/voice/regions");
                        }
                        if st.chan.is_none() {
                            if let Some(ch) = self.store.channels.get(&c) {
                                st.chan = Some(Edit::new(ChanDraft::from_channel(ch)));
                            }
                        }
                        // Bitrate / user limit only come with the REST copy.
                        if let (Some(e), Some(Ok(v))) = (st.chan.as_mut(), self.api_result(&tag_channel(c))) {
                            if e.orig.bitrate.is_none() && v.get("bitrate").is_some() {
                                let fresh = ChanDraft::from_value(v);
                                e.orig.bitrate = fresh.bitrate;
                                e.cur.bitrate = fresh.bitrate;
                                e.orig.user_limit = fresh.user_limit;
                                e.cur.user_limit = fresh.user_limit;
                                e.orig.rtc_region = fresh.rtc_region.clone();
                                e.cur.rtc_region = fresh.rtc_region;
                            }
                        }
                    }
                    Page::ChInvites => self.api_get_once(&tag_ch_invites(c), format!("/channels/{c}/invites")),
                    _ => {}
                }
            }
        }
    }

    /// Carry out what the page asked for.
    fn ss_act(&mut self, act: Act, st: &mut Ss, now: f64) {
        let guild = self.ss_guild(st.target);
        let channel = match st.target {
            Target::Channel(c) => Some(c),
            Target::Server(_) => None,
        };
        match act {
            Act::Close => {
                if st.dirty() {
                    st.nag_at = now;
                } else {
                    st.close = true;
                }
            }
            Act::Save => self.ss_save(st),
            Act::Refetch(tag, path) => self.api(&tag, Method::GET, path, None),
            Act::PickIcon => {
                let Some(path) = rfd::FileDialog::new().set_title(tr("Choose a server icon")).add_filter(tr("Images"), &IMAGE_EXTS).pick_file() else {
                    return;
                };
                match prepare_image(&path, 1024, 8 << 20) {
                    Ok(img) => {
                        st.icon = IconEdit::New {
                            data_uri: img.data_uri.into(),
                            preview: img.bytes,
                            uri: format!("bytes://ss-icon-{}.png", next_seq()),
                        }
                    }
                    Err(e) => self.toast(e, true),
                }
            }
            Act::CreateRole => {
                let Some(g) = guild else { return };
                // No permissions given: Discord starts it with @everyone's.
                self.ss_send(st, Pending::CreateRole, Method::POST, format!("/guilds/{g}/roles"), Some(json!({ "name": "new role", "color": 0 })));
            }
            Act::DuplicateRole(id) => {
                let Some(g) = guild else { return };
                let Some(Ok(Value::Array(list))) = self.api_result(&tag_roles(g)) else { return };
                let Some(source) = list.iter().find(|r| vid(r, "id") == Some(id)) else { return };
                let body = roles_page::duplicate_role(source);
                self.ss_send(st, Pending::CreateRole, Method::POST, format!("/guilds/{g}/roles"), Some(body));
            }
            Act::DeleteRole(id) => {
                let Some(g) = guild else { return };
                self.ss_send(st, Pending::DeleteRole(id), Method::DELETE, format!("/guilds/{g}/roles/{id}"), None);
            }
            Act::MoveRoles(moves) => {
                let Some(g) = guild else { return };
                if moves.is_empty() || st.busy(|p| matches!(p, Pending::MoveRoles)) {
                    return;
                }
                let body: Vec<Value> = moves.iter().map(|(id, position)| json!({ "id": id.to_string(), "position": position })).collect();
                self.ss_send(st, Pending::MoveRoles, Method::PATCH, format!("/guilds/{g}/roles"), Some(Value::Array(body)));
            }
            Act::ViewAs(role) => {
                let Some(g) = guild else { return };
                if st.can_leave(now) {
                    st.close = true;
                    self.view_server_as(g, role);
                }
            }
            Act::AddRoleMembers(role, users) => {
                let Some(g) = guild else { return };
                let ids: Vec<String> = users.iter().map(Id::to_string).collect();
                let path = format!("/guilds/{g}/roles/{role}/members");
                self.ss_send(st, Pending::AddRoleMembers(role, users), Method::PATCH, path, Some(json!({ "member_ids": ids })));
            }
            Act::RemoveRoleMember(role, user) => {
                let Some(g) = guild else { return };
                self.ss_send(st, Pending::RemoveRoleMember(role, user), Method::DELETE, format!("/guilds/{g}/members/{user}/roles/{role}"), None);
            }
            Act::UploadEmoji => {
                let Some(g) = guild else { return };
                let Some(paths) = rfd::FileDialog::new().set_title(tr("Upload Emoji")).add_filter(tr("Images"), &IMAGE_EXTS).pick_files() else {
                    return;
                };
                for path in paths {
                    match prepare_image(&path, 128, 256 * 1024) {
                        Ok(img) => {
                            let body = json!({ "name": emoji_name(&img.stem), "image": img.data_uri, "roles": [] });
                            self.ss_send(st, Pending::UploadEmoji, Method::POST, format!("/guilds/{g}/emojis"), Some(body));
                        }
                        Err(e) => {
                            let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                            self.toast(format!("{file}: {e}"), true);
                        }
                    }
                }
            }
            Act::RenameEmoji(id, name) => {
                let Some(g) = guild else { return };
                self.ss_send(st, Pending::RenameEmoji, Method::PATCH, format!("/guilds/{g}/emojis/{id}"), Some(json!({ "name": name })));
            }
            Act::DeleteEmoji(id) => {
                let Some(g) = guild else { return };
                self.ss_send(st, Pending::DeleteEmoji(id), Method::DELETE, format!("/guilds/{g}/emojis/{id}"), None);
            }
            Act::RevokeInvite { code, list } => {
                let path = format!("/invites/{code}");
                self.ss_send(st, Pending::RevokeInvite { code, list }, Method::DELETE, path, None);
            }
            Act::Unban(user) => {
                let Some(g) = guild else { return };
                self.ss_send(st, Pending::Unban(user), Method::DELETE, format!("/guilds/{g}/bans/{user}"), None);
            }
            Act::DeleteGuild => {
                let Some(g) = guild else { return };
                self.ss_send(st, Pending::DeleteGuild, Method::DELETE, format!("/guilds/{g}"), None);
            }
            Act::AddOverwrite(id, kind) => {
                let Some(c) = channel else { return };
                let body = json!({ "type": kind, "allow": "0", "deny": "0" });
                self.ss_send(st, Pending::AddOverwrite(id, kind), Method::PUT, format!("/channels/{c}/permissions/{id}"), Some(body));
            }
            Act::RemoveOverwrite(id) => {
                let Some(c) = channel else { return };
                self.ss_send(st, Pending::RemoveOverwrite(id), Method::DELETE, format!("/channels/{c}/permissions/{id}"), None);
            }
            Act::SyncPerms => {
                let Some(c) = channel else { return };
                let Some(parent) = self.store.channels.get(&c).and_then(|ch| ch.parent_id).and_then(|p| self.store.channels.get(&p)) else {
                    return;
                };
                let list: Vec<Value> = parent
                    .permission_overwrites
                    .iter()
                    .map(|o| json!({ "id": o.id.to_string(), "type": if o.is_member() { 1 } else { 0 }, "allow": o.allow_bits().to_string(), "deny": o.deny_bits().to_string() }))
                    .collect();
                self.ss_send(st, Pending::SyncPerms, Method::PATCH, format!("/channels/{c}"), Some(json!({ "permission_overwrites": list })));
            }
            Act::SetPrivate(on) => {
                let (Some(c), Some(g)) = (channel, guild) else { return };
                let (allow, deny) = self
                    .store
                    .channels
                    .get(&c)
                    .and_then(|ch| ch.permission_overwrites.iter().find(|o| o.id == g && !o.is_member()))
                    .map(|o| (o.allow_bits(), o.deny_bits()))
                    .unwrap_or((0, 0));
                let (allow, deny) = tri_set(allow, deny, VIEW_CHANNEL, if on { -1 } else { 0 });
                let d = OwDraft { id: g, kind: 0, allow, deny };
                let body = json!({ "type": 0, "allow": allow.to_string(), "deny": deny.to_string() });
                self.ss_send(st, Pending::SetPrivate(d), Method::PUT, format!("/channels/{c}/permissions/{g}"), Some(body));
            }
            Act::DeleteChannel => {
                let Some(c) = channel else { return };
                self.ss_send(st, Pending::DeleteChannel, Method::DELETE, format!("/channels/{c}"), None);
            }
            Act::SaveForumTag => {
                let Some(c) = channel else { return };
                let Some(Modal::ForumTag(f)) = &st.modal else { return };
                if st.busy(|p| matches!(p, Pending::ForumTag { .. })) {
                    return;
                }
                let (emoji_id, emoji_name) = f.emoji.clone().unwrap_or_default();
                let body = json!({
                    "name": f.name.trim(),
                    "emoji_id": emoji_id.map(|i| i.to_string()),
                    "emoji_name": emoji_name,
                    "moderated": f.moderated,
                });
                let (method, path) = match f.id {
                    Some(id) => (Method::PUT, format!("/channels/{c}/tags/{id}")),
                    None => (Method::POST, format!("/channels/{c}/tags")),
                };
                self.ss_send(st, Pending::ForumTag { removed: None }, method, path, Some(body));
            }
            Act::DeleteForumTag(id) => {
                let Some(c) = channel else { return };
                self.ss_send(st, Pending::ForumTag { removed: Some(id) }, Method::DELETE, format!("/channels/{c}/tags/{id}"), None);
            }
            Act::Goto(page) => {
                if st.page != page && self.ss_pages(st.target).contains(&page) && st.can_leave(now) {
                    st.page = page;
                }
            }
            Act::Note(text) => self.toast(tr(text), false),
            Act::OpenUrl(url) => self.ctx.open_url(egui::OpenUrl::new_tab(url)),
            Act::AdoptTag => {
                let Some(g) = guild else { return };
                // The tag card's cache is what a tag shows from right away.
                if let Some(Ok(profile)) = self.api_result(&tag_profile(g)).map(|r| r.as_ref().map_err(|_| ()).and_then(|v| discord::model::GuildProfile::deserialize(v).map_err(|_| ()))) {
                    self.guild_profiles.insert(g, Ok(profile));
                }
                self.set_server_tag(Some(g));
            }
            Act::BadgePacks => {
                let Some(g) = guild else { return };
                if st.can_leave(now) {
                    st.close = true;
                    self.open_boost_badge_packs(g);
                }
            }
            Act::Run(f) => f(self),
        }
    }

    /// Boost Perks: pick an image and save it as the server's `field`
    /// ("banner" or "splash") right away.
    fn ss_upload_guild_image(&mut self, g: Id, field: &str) {
        let Some(path) = rfd::FileDialog::new().set_title(tr("Choose an image")).add_filter(tr("Images"), &IMAGE_EXTS).pick_file() else {
            return;
        };
        match prepare_image(&path, 1920, 10 << 20) {
            Ok(img) => {
                let body = json!({ field: img.data_uri });
                self.api(&tag_guild(g), Method::PATCH, format!("/guilds/{g}"), Some(body));
            }
            Err(e) => self.toast(e, true),
        }
    }

    /// "Save Changes": send what changed on the page that's showing.
    fn ss_save(&mut self, st: &mut Ss) {
        if st.saving() {
            return;
        }
        match (st.target, st.page) {
            (Target::Server(g), Page::Overview | Page::Engagement | Page::BoostPerks) => {
                let Some(e) = &st.guild else { return };
                let (o, c) = (&e.orig, &e.cur);
                let name = c.name.trim();
                if !(2..=100).contains(&name.chars().count()) {
                    self.toast(tr("Server names must be between 2 and 100 characters long."), true);
                    return;
                }
                let mut b = Map::new();
                if c.name != o.name {
                    b.insert("name".into(), json!(name));
                }
                if c.description != o.description {
                    let d = c.description.trim();
                    b.insert("description".into(), if d.is_empty() { Value::Null } else { json!(d) });
                }
                if c.system_channel != o.system_channel {
                    b.insert("system_channel_id".into(), opt_id(c.system_channel));
                }
                if c.system_flags != o.system_flags {
                    b.insert("system_channel_flags".into(), json!(c.system_flags));
                }
                if c.afk_channel != o.afk_channel {
                    b.insert("afk_channel_id".into(), opt_id(c.afk_channel));
                }
                if c.afk_timeout != o.afk_timeout {
                    b.insert("afk_timeout".into(), json!(c.afk_timeout));
                }
                if c.notifications != o.notifications {
                    b.insert("default_message_notifications".into(), json!(c.notifications));
                }
                if c.progress_bar != o.progress_bar {
                    b.insert("premium_progress_bar_enabled".into(), json!(c.progress_bar));
                }
                match &st.icon {
                    IconEdit::Keep => {}
                    IconEdit::Remove => {
                        b.insert("icon".into(), Value::Null);
                    }
                    IconEdit::New { data_uri, .. } => {
                        b.insert("icon".into(), json!(&**data_uri));
                    }
                }
                if b.is_empty() {
                    st.reset();
                    return;
                }
                self.ss_send(st, Pending::SaveGuild, Method::PATCH, format!("/guilds/{g}"), Some(Value::Object(b)));
            }
            (Target::Server(g), Page::Tag) => {
                let Some(e) = &st.tag else { return };
                let body = e.cur.body();
                st.tag_ui.colors_open = false;
                self.ss_send(st, Pending::SaveTag, Method::PATCH, format!("/guilds/{g}/profile"), Some(body));
            }
            (Target::Server(g), Page::Roles) => {
                let Some(e) = &st.role else { return };
                let (o, c) = (&e.orig, &e.cur);
                let mut b = Map::new();
                if c.name != o.name {
                    let name = c.name.trim();
                    if name.is_empty() {
                        self.toast(tr("Roles need a name."), true);
                        return;
                    }
                    b.insert("name".into(), json!(name));
                }
                if c.color != o.color {
                    b.insert("color".into(), json!(c.color));
                }
                if c.hoist != o.hoist {
                    b.insert("hoist".into(), json!(c.hoist));
                }
                if c.mentionable != o.mentionable {
                    b.insert("mentionable".into(), json!(c.mentionable));
                }
                if c.perms != o.perms {
                    b.insert("permissions".into(), json!(c.perms.to_string()));
                }
                let id = c.id;
                if b.is_empty() {
                    st.reset();
                    return;
                }
                self.ss_send(st, Pending::SaveRole, Method::PATCH, format!("/guilds/{g}/roles/{id}"), Some(Value::Object(b)));
            }
            (Target::Channel(ch), Page::ChOverview) => {
                let Some(e) = &st.chan else { return };
                let (o, c) = (&e.orig, &e.cur);
                let name = c.name.trim();
                if name.is_empty() || name.chars().count() > 100 {
                    self.toast(tr("Channel names must be between 1 and 100 characters long."), true);
                    return;
                }
                let mut b = Map::new();
                if c.name != o.name {
                    b.insert("name".into(), json!(name));
                }
                if c.topic != o.topic {
                    b.insert("topic".into(), json!(c.topic.trim()));
                }
                if c.slowmode != o.slowmode {
                    b.insert("rate_limit_per_user".into(), json!(c.slowmode));
                }
                if c.nsfw != o.nsfw {
                    b.insert("nsfw".into(), json!(c.nsfw));
                }
                if let (Some(n), true) = (c.bitrate, c.bitrate != o.bitrate) {
                    b.insert("bitrate".into(), json!(n));
                }
                if let (Some(n), true) = (c.user_limit, c.user_limit != o.user_limit) {
                    b.insert("user_limit".into(), json!(n));
                }
                if c.rtc_region != o.rtc_region {
                    b.insert("rtc_region".into(), json!(c.rtc_region));
                }
                if c.flags != o.flags {
                    b.insert("flags".into(), json!(c.flags));
                }
                if c.post_slowmode != o.post_slowmode {
                    b.insert("default_thread_rate_limit_per_user".into(), json!(c.post_slowmode));
                }
                if c.archive_after != o.archive_after {
                    b.insert("default_auto_archive_duration".into(), json!(c.archive_after));
                }
                if c.layout != o.layout {
                    b.insert("default_forum_layout".into(), json!(c.layout));
                }
                if c.sort != o.sort {
                    b.insert("default_sort_order".into(), json!(c.sort));
                }
                if c.tag_matching != o.tag_matching {
                    b.insert("default_tag_setting".into(), json!(c.tag_matching));
                }
                if c.reaction != o.reaction {
                    let emoji = c.reaction.as_ref().map(|(id, name)| json!({ "emoji_id": id.map(|i| i.to_string()), "emoji_name": name }));
                    b.insert("default_reaction_emoji".into(), emoji.unwrap_or(Value::Null));
                }
                if b.is_empty() {
                    st.reset();
                    return;
                }
                self.ss_send(st, Pending::SaveChannel, Method::PATCH, format!("/channels/{ch}"), Some(Value::Object(b)));
            }
            (Target::Channel(ch), Page::ChPerms) => {
                let Some(e) = &st.ow else { return };
                let d = e.cur.clone();
                let body = json!({ "type": d.kind, "allow": d.allow.to_string(), "deny": d.deny.to_string() });
                let path = format!("/channels/{ch}/permissions/{}", d.id);
                self.ss_send(st, Pending::SaveOverwrite(d), Method::PUT, path, Some(body));
            }
            _ => {}
        }
    }
}

// ---- the screen --------------------------------------------------------------------

impl RustCord {
    fn ss_overlay(&self, ctx: &egui::Context, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, now: f64) {
        let screen = ctx.screen_rect();
        let rect = Rect::from_min_max(pos2(screen.left(), screen.top() + super::TITLE_BAR), screen.max);
        // Discord: sidebar `flex: 1 0 218px`, content `flex: 1 1 800px`.
        let side_w = 218.0 + ((rect.width() - 1018.0) / 2.0).max(0.0);
        let side = Rect::from_min_max(rect.min, pos2(rect.left() + side_w, rect.bottom()));
        let content = Rect::from_min_max(pos2(side.right(), rect.top()), rect.max);
        let col_w = (content.width() - 140.0).clamp(240.0, 740.0);
        let col_left = content.left() + 40.0;

        egui::Area::new(egui::Id::new("server_settings")).order(Order::Foreground).fixed_pos(rect.min).constrain(false).show(ctx, |ui| {
            // Covers the app: clicks and hover stop here.
            ui.allocate_exact_size(rect.size(), Sense::click());
            ui.painter().rect_filled(side, 0.0, t.bg_secondary);
            ui.painter().rect_filled(content, 0.0, t.bg_primary);

            let mut sui = ui.new_child(UiBuilder::new().max_rect(side).layout(Layout::top_down(Align::Min)));
            ScrollArea::vertical().id_salt("ss_sidebar").auto_shrink([false, false]).drag_to_scroll(false).show(&mut sui, |ui| {
                ui.add_space(60.0);
                ui.horizontal(|ui| {
                    ui.add_space((side_w - 218.0).max(0.0) + 20.0 - ui.spacing().item_spacing.x);
                    ui.vertical(|ui| {
                        ui.set_width(192.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        self.ss_sidebar(ui, t, st, now);
                    });
                });
                ui.add_space(60.0);
            });

            let mut cui = ui.new_child(UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)));
            let key = (st.page, st.role_sel.is_some());
            let mut content_scroll = ScrollArea::vertical().id_salt(("ss_content", key)).auto_shrink([false, false]).drag_to_scroll(false);
            if st.drawn.replace(key) != Some(key) {
                content_scroll = content_scroll.vertical_scroll_offset(0.0);
            }
            content_scroll.show(&mut cui, |ui| {
                ui.add_space(60.0);
                ui.horizontal(|ui| {
                    ui.add_space(40.0 - ui.spacing().item_spacing.x);
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        if self.ss_pages(st.target).contains(&st.page) {
                            self.ss_page(ui, t, st, acts, now);
                        } else {
                            title(ui, t, "Nothing to see here");
                            help(ui, t, "You don't have permission to change these settings.");
                        }
                    });
                });
                ui.add_space(140.0);
            });

            // ESC (top right of the content column).
            let center = pos2((col_left + col_w + 40.0 + 18.0).min(rect.right() - 34.0), rect.top() + 60.0 + 18.0);
            let r = Rect::from_center_size(center, vec2(36.0, 36.0));
            let resp = ui.interact(r, egui::Id::new("ss_esc"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let color = if resp.hovered() { t.interactive_hover } else { t.interactive_normal };
            if resp.hovered() {
                ui.painter().circle_filled(center, 18.0, overlay(0.12));
            }
            ui.painter().circle_stroke(center, 17.0, Stroke::new(2.0_f32, color));
            ui.painter().text(center, Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), color);
            ui.painter().text(center + vec2(0.0, 32.0), Align2::CENTER_CENTER, tr("ESC"), bold_font(13.0), t.interactive_normal);
            if resp.clicked() {
                acts.push(Act::Close);
            }

            if st.dirty() {
                let bar = Rect::from_min_max(pos2(col_left - 10.0, rect.bottom() - 72.0), pos2(col_left + col_w + 10.0, rect.bottom() - 20.0));
                save_bar(ui, t, st, acts, bar, now);
            }
        });
    }

    fn ss_sidebar(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, now: f64) {
        let pages = self.ss_pages(st.target);
        let item = |ui: &mut Ui, st: &mut Ss, page: Page, label: &str| {
            if !pages.contains(&page) {
                return;
            }
            if side_item(ui, t, label, st.page == page, false).clicked() {
                if st.page != page {
                    if st.can_leave(now) {
                        st.page = page;
                        st.emoji_edit = None;
                        st.tag_ui.colors_open = false;
                    }
                } else if page == Page::Roles && st.role_sel.is_some() && st.can_leave(now) {
                    st.role_sel = None;
                }
            }
        };
        match st.target {
            Target::Server(g) => {
                let Some(gs) = self.store.guilds.get(&g) else { return };
                side_header(ui, WidgetText::from(bold(gs.guild.name.to_uppercase()).size(12.0).color(t.text_muted)));
                item(ui, st, Page::Overview, "Server Profile");
                item(ui, st, Page::Tag, "Server Tag");
                item(ui, st, Page::Engagement, "Engagement");
                item(ui, st, Page::BoostPerks, "Boost Perks");
                // A titled group of pages, shown when you can open any of them.
                let group = |ui: &mut Ui, st: &mut Ss, heading: &str, items: &[(Page, &str)]| {
                    if !items.iter().any(|(p, _)| pages.contains(p)) {
                        return;
                    }
                    side_sep(ui, t);
                    side_header(ui, WidgetText::from(bold(tr(heading)).size(12.0).color(t.text_muted)));
                    for (page, label) in items {
                        item(ui, st, *page, label);
                    }
                };
                group(ui, st, "EXPRESSION", &[(Page::Emoji, "Emoji"), (Page::Stickers, "Stickers"), (Page::Soundboard, "Soundboard")]);
                group(ui, st, "PEOPLE", &[(Page::Members, "Members"), (Page::Roles, "Roles"), (Page::Invites, "Invites"), (Page::Access, "Access")]);
                group(ui, st, "APPS", &[(Page::Integrations, "Integrations")]);
                group(ui, st, "MODERATION", &[(Page::Safety, "Safety Setup"), (Page::AuditLog, "Audit Log"), (Page::Bans, "Bans"), (Page::AutoMod, "AutoMod")]);
                let community = super::guild_pages::has_feature(&gs.guild, "COMMUNITY");
                group(
                    ui,
                    st,
                    "COMMUNITY",
                    &[
                        (Page::Community, if community { "Community Overview" } else { "Enable Community" }),
                        (Page::Insights, "Server Insights"),
                        (Page::Template, "Server Template"),
                    ],
                );
                if self.ss_is_owner(g) {
                    side_sep(ui, t);
                    if side_item(ui, t, "Delete Server", false, true).clicked() {
                        st.modal = Some(Modal::DeleteServer { typed: String::new() });
                    }
                }
            }
            Target::Channel(c) => {
                let Some(ch) = self.store.channels.get(&c) else { return };
                let category = ch.parent_id.and_then(|p| self.store.channels.get(&p)).map(Store::channel_label).unwrap_or_default();
                let mut job = LayoutJob::default();
                job.append(channel_glyph(ch.kind), 0.0, TextFormat { font_id: icon_font(11.0), color: t.text_muted, valign: Align::Center, ..Default::default() });
                job.append(
                    &Store::channel_label(ch).to_uppercase(),
                    4.0,
                    TextFormat { font_id: bold_font(12.0), color: t.text_muted, valign: Align::Center, ..Default::default() },
                );
                if !category.is_empty() {
                    job.append(
                        &category.to_uppercase(),
                        6.0,
                        TextFormat { font_id: FontId::proportional(11.0), color: t.channel_default, valign: Align::Center, ..Default::default() },
                    );
                }
                side_header(ui, WidgetText::from(job));
                item(ui, st, Page::ChOverview, "Overview");
                item(ui, st, Page::ChPerms, "Permissions");
                item(ui, st, Page::ChInvites, "Invites");
                if pages.contains(&Page::ChOverview) {
                    side_sep(ui, t);
                    let label = if ch.kind == channel_kind::GUILD_CATEGORY { "Delete Category" } else { "Delete Channel" };
                    if side_item(ui, t, label, false, true).clicked() {
                        st.modal = Some(Modal::DeleteChannel);
                    }
                }
            }
        }
    }

    fn ss_page(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, now: f64) {
        match (st.target, st.page) {
            (Target::Server(g), Page::Overview) => self.ss_overview(ui, t, st, acts, g),
            (Target::Server(g), Page::Engagement) => self.ss_engagement(ui, t, st, acts, g),
            (Target::Server(g), Page::BoostPerks) => self.ss_boost_perks(ui, t, st, acts, g),
            (Target::Server(g), Page::Stickers) => self.ss_stickers(ui, t, acts, g),
            (Target::Server(g), Page::Soundboard) => self.ss_soundboard(ui, t, acts, g),
            (Target::Server(g), Page::Members) => self.ss_members(ui, t, acts, g),
            (Target::Server(g), Page::Access) => self.ss_access(ui, t, acts, g),
            (Target::Server(g), Page::Integrations) => self.ss_integrations(ui, t, acts, g),
            (Target::Server(g), Page::Safety) => self.ss_safety(ui, t, acts, g),
            (Target::Server(g), Page::AuditLog) => self.ss_audit_log(ui, t, acts, g),
            (Target::Server(g), Page::AutoMod) => self.ss_automod(ui, t, acts, g),
            (Target::Server(g), Page::Community) => self.ss_community(ui, t, acts, g),
            (Target::Server(g), Page::Insights) => self.ss_insights(ui, t, acts, g),
            (Target::Server(g), Page::Template) => self.ss_template(ui, t, acts, g),
            (Target::Server(g), Page::Tag) => self.ss_tag(ui, t, st, acts, g),
            (Target::Server(g), Page::Roles) => self.ss_roles(ui, t, st, acts, g, now),
            (Target::Server(g), Page::Emoji) => self.ss_emoji(ui, t, st, acts, g),
            (Target::Server(g), Page::Bans) => self.ss_bans(ui, t, st, acts, g),
            (Target::Server(g), Page::Invites) => {
                self.ss_invites(ui, t, st, acts, &tag_invites(g), &format!("/guilds/{g}/invites"), true)
            }
            (Target::Channel(c), Page::ChOverview) => self.ss_channel_overview(ui, t, st, acts, c),
            (Target::Channel(c), Page::ChPerms) => self.ss_channel_perms(ui, t, st, acts, c, now),
            (Target::Channel(c), Page::ChInvites) => {
                self.ss_invites(ui, t, st, acts, &tag_ch_invites(c), &format!("/channels/{c}/invites"), false)
            }
            _ => {}
        }
    }

    /// The loaded answer for `tag`; else a spinner, or the error and Try Again.
    fn ss_loaded<'a>(&'a self, ui: &mut Ui, t: &Theme, tag: &str, path: &str, acts: &mut Vec<Act>) -> Option<&'a Value> {
        match self.api_result(tag) {
            Some(Ok(v)) => Some(v),
            Some(Err(e)) => {
                ui.label(RichText::new(trf("Couldn't load this: {e}", &[("e", &e)])).color(t.danger));
                ui.add_space(8.0);
                if btn(ui, t, Btn::Secondary, "Try Again", true).clicked() {
                    acts.push(Act::Refetch(tag.to_string(), path.to_string()));
                }
                None
            }
            None => {
                super::chat_placeholder::text_rows(ui, 1, t.text_normal, 4);
                None
            }
        }
    }

    /// A server's channels of some kinds, in sidebar order, for dropdowns.
    fn ss_guild_channels(&self, g: Id, want: impl Fn(u8) -> bool) -> Vec<ChanOpt> {
        let Some(gs) = self.store.guilds.get(&g) else { return Vec::new() };
        let mut v: Vec<((i32, i32, Id), ChanOpt)> = gs
            .channels
            .iter()
            .filter_map(|id| self.store.channels.get(id))
            .filter(|c| want(c.kind))
            .map(|c| {
                let cat = c.parent_id.and_then(|p| self.store.channels.get(&p));
                let key = (cat.map_or(-1, |p| p.position), c.position, c.id);
                (key, ChanOpt { id: c.id, name: Store::channel_label(c), category: cat.map(Store::channel_label).unwrap_or_default() })
            })
            .collect();
        v.sort_by_key(|(k, _)| *k);
        v.into_iter().map(|(_, o)| o).collect()
    }

    // ---- Server → Overview ----------------------------------------------------------

    fn ss_overview(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id) {
        title(ui, t, "Server Profile");
        let Some(gs) = self.store.guilds.get(&g) else { return };
        let Ss { guild, icon: icon_edit, .. } = st;
        let Some(edit) = guild.as_mut() else {
            self.ss_loaded(ui, t, &tag_guild(g), &format!("/guilds/{g}"), acts);
            return;
        };
        let d = &mut edit.cur;

        ui.horizontal_top(|ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(100.0, 100.0), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            match &*icon_edit {
                IconEdit::New { uri, preview, .. } => egui::Image::from_bytes(uri.clone(), preview.clone()).rounding(50.0).paint_at(ui, r),
                IconEdit::Remove => paint_acronym(ui, t, r, &d.name),
                IconEdit::Keep => match gs.guild.icon_url(256) {
                    Some(url) => egui::Image::new(url).rounding(50.0).paint_at(ui, r),
                    None => paint_acronym(ui, t, r, &d.name),
                },
            }
            if resp.hovered() {
                ui.painter().circle_filled(r.center(), 50.0, Color32::from_black_alpha(150));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, tr("CHANGE\nICON"), bold_font(11.0), Color32::WHITE);
            }
            if resp.clicked() {
                acts.push(Act::PickIcon);
            }
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(180.0);
                ui.label(RichText::new(tr("We recommend an image of at least 512x512 for the server.")).size(13.0).color(t.text_muted));
                ui.add_space(10.0);
                if btn(ui, t, Btn::Secondary, "Upload Image", true).clicked() {
                    acts.push(Act::PickIcon);
                }
                let has_icon = match &*icon_edit {
                    IconEdit::Keep => gs.guild.icon.is_some(),
                    IconEdit::New { .. } => true,
                    IconEdit::Remove => false,
                };
                if has_icon {
                    ui.add_space(2.0);
                    if link(ui, "Remove", t.text_muted).clicked() {
                        *icon_edit = IconEdit::Remove;
                    }
                }
            });
            ui.add_space(20.0);
            ui.vertical(|ui| {
                section(ui, t, "SERVER NAME");
                let w = ui.available_width();
                input(ui, t, egui::Id::new("ss_guild_name"), &mut d.name, "", 1, 100, w);
            });
        });

        divider(ui, t);
        section(ui, t, "SERVER DESCRIPTION");
        help(ui, t, "How did your server get started? Why should people join? Shown in server invites and, for Community servers, in Server Discovery.");
        ui.add_space(8.0);
        let w = ui.available_width();
        input(ui, t, egui::Id::new("ss_guild_description"), &mut d.description, "Tell people what your server is about", 3, 120, w);
    }

    // ---- Server → Engagement ------------------------------------------------------------

    fn ss_engagement(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id) {
        title(ui, t, "Engagement");
        help(ui, t, "Manage settings that help keep your server active.");
        ui.add_space(20.0);
        let Some(edit) = st.guild.as_mut() else {
            self.ss_loaded(ui, t, &tag_guild(g), &format!("/guilds/{g}"), acts);
            return;
        };
        let d = &mut edit.cur;
        let voice = self.ss_guild_channels(g, |k| k == channel_kind::GUILD_VOICE);
        let text = self.ss_guild_channels(g, |k| k == channel_kind::GUILD_TEXT);

        section(ui, t, "SYSTEM MESSAGES");
        help(ui, t, "Configure system event messages sent to your server.");
        ui.add_space(12.0);
        for (bit, label) in SYSTEM_FLAGS {
            let mut on = d.system_flags & bit == 0;
            if switch_row(ui, t, label, None, &mut on) {
                if on {
                    d.system_flags &= !bit;
                } else {
                    d.system_flags |= bit;
                }
            }
        }
        ui.add_space(8.0);
        section(ui, t, "SYSTEM MESSAGES CHANNEL");
        channel_combo(ui, t, "ss_system_channel", &mut d.system_channel, &text, "No System Messages", false);
        ui.add_space(8.0);
        help(ui, t, "This is the channel that we send system event messages to.");

        divider(ui, t);
        section(ui, t, "DEFAULT NOTIFICATION SETTINGS");
        help(
            ui,
            t,
            "This will determine whether members who have not explicitly set their notification settings receive a notification for every message sent in this server or not.",
        );
        ui.add_space(12.0);
        for (n, label) in [(0u8, "All Messages"), (1, "Only @mentions")] {
            if radio(ui, t, label, d.notifications == n) {
                d.notifications = n;
            }
        }
        ui.add_space(6.0);
        help(ui, t, "We highly recommend setting this to only @mentions for a Community Server.");

        divider(ui, t);
        ui.columns(2, |cols| {
            section(&mut cols[0], t, "INACTIVE CHANNEL");
            channel_combo(&mut cols[0], t, "ss_afk_channel", &mut d.afk_channel, &voice, "No Inactive Channel", true);
            section(&mut cols[1], t, "INACTIVE TIME-OUT");
            let label = AFK_TIMEOUTS
                .iter()
                .find(|(s, _)| *s == d.afk_timeout)
                .map(|(_, l)| tr(l).to_string())
                .unwrap_or_else(|| trf("{n} minutes", &[("n", &(d.afk_timeout / 60))]));
            let w = cols[1].available_width();
            combo(&mut cols[1], "ss_afk_timeout", w, WidgetText::from(label), |ui| {
                for (secs, label) in AFK_TIMEOUTS {
                    if crate::ui::select::option(ui, d.afk_timeout == *secs, tr(label)).clicked() {
                        d.afk_timeout = *secs;
                    }
                }
            });
        });
        ui.add_space(8.0);
        help(
            ui,
            t,
            "Automatically move members to this channel and mute them when they have been idle for longer than the inactive time-out. This does not affect browsers.",
        );

        // Server Widget: saved as soon as it's switched (its own endpoint).
        divider(ui, t);
        section(ui, t, "SERVER WIDGET");
        help(ui, t, "Embed an HTML widget on your website to display your online members, voice channels and invite link.");
        ui.add_space(12.0);
        let wtag = tag_widget(g);
        match self.api_result(&wtag) {
            Some(Ok(w)) => {
                let mut on = vbool(w, "enabled");
                let mut channel = vid(w, "channel_id");
                if switch_row(ui, t, "Enable Server Widget", None, &mut on) {
                    let body = json!({ "enabled": on, "channel_id": opt_id(channel) });
                    acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.api(&tag_widget(g), Method::PATCH, format!("/guilds/{g}/widget"), Some(body)))));
                }
                help(ui, t, "By enabling the widget, your server profile will be visible to others outside your server members.");
                if on {
                    ui.add_space(12.0);
                    section(ui, t, "INVITE CHANNEL");
                    let before = channel;
                    channel_combo(ui, t, "ss_widget_channel", &mut channel, &text, "No Invite", false);
                    if channel != before {
                        let body = json!({ "enabled": true, "channel_id": opt_id(channel) });
                        acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.api(&tag_widget(g), Method::PATCH, format!("/guilds/{g}/widget"), Some(body)))));
                    }
                    ui.add_space(8.0);
                    let id = g.to_string();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(trf("Server ID  {id}", &[("id", &id)])).size(13.0).color(t.text_muted));
                        if link(ui, "Copy", t.text_link).clicked() {
                            ui.ctx().copy_text(id.clone());
                        }
                    });
                    let api = format!("https://discord.com/api/guilds/{g}/widget.json");
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(trf("JSON API  {api}", &[("api", &api)])).size(13.0).color(t.text_muted));
                        if link(ui, "Copy", t.text_link).clicked() {
                            ui.ctx().copy_text(api.clone());
                        }
                    });
                }
            }
            Some(Err(e)) => {
                ui.label(RichText::new(trf("Couldn't load the widget settings: {e}", &[("e", &e)])).color(t.danger));
                if btn(ui, t, Btn::Secondary, "Try Again", true).clicked() {
                    acts.push(Act::Refetch(wtag, format!("/guilds/{g}/widget")));
                }
            }
            None => {
                acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.api_get_once(&tag_widget(g), format!("/guilds/{g}/widget")))));
                super::chat_placeholder::text_rows(ui, 2, t.text_normal, 3);
            }
        }
    }

    // ---- Server → Boost Perks -----------------------------------------------------------

    fn ss_boost_perks(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id) {
        title(ui, t, "Boost Perks");
        let Some(gs) = self.store.guilds.get(&g) else { return };
        let Some(edit) = st.guild.as_mut() else {
            self.ss_loaded(ui, t, &tag_guild(g), &format!("/guilds/{g}"), acts);
            return;
        };
        let d = &mut edit.cur;
        let level = super::guild_pages::boost_level(&gs.guild).0;
        switch_row(
            ui,
            t,
            "Show Boost progress bar",
            Some("Servers with the Boost progress bar enabled get more Boosts. This progress bar will display in your channel list, attached to your server name (or server banner if you have one set)."),
            &mut d.progress_bar,
        );

        // Images Discord unlocks by level; each saves when picked.
        for (key, name, need, feature, desc, field) in [
            (
                "banner",
                "Server Banner Background",
                2u8,
                "BANNER",
                "This image will display at the top of your channels list. The recommended minimum size is 960x540 and recommended aspect ratio is 16:9.",
                "banner",
            ),
            (
                "splash",
                "Server Invite Background",
                1,
                "INVITE_SPLASH",
                "This image will display in server invite embeds, invite in browser and invite confirmation modal. The recommended minimum size is 1920x1080 and recommended aspect ratio is 16:9.",
                "splash",
            ),
        ] {
            divider(ui, t);
            ui.horizontal(|ui| {
                ui.label(bold(tr(name)).size(16.0).color(t.header_primary));
                ui.label(RichText::new(trf("LVL {n}", &[("n", &need)])).size(11.0).color(t.text_muted));
            });
            ui.add_space(6.0);
            help(ui, t, desc);
            ui.add_space(10.0);
            let unlocked = level >= need || super::guild_pages::has_feature(&gs.guild, feature);
            if !unlocked {
                if btn(ui, t, Btn::Primary, "Unlock with Boosting", true).clicked() {
                    acts.push(Act::Run(Box::new(move |app: &mut RustCord| {
                        app.ctx.data_mut(|d| d.remove::<Ss>(state_id()));
                        app.open_guild_page(g, super::guild_pages::GuildPage::Boosts);
                    })));
                }
                continue;
            }
            let has = self.api_result(&tag_guild(g)).and_then(|r| r.as_ref().ok()).is_some_and(|v| v[field].is_string());
            ui.horizontal(|ui| {
                if btn(ui, t, Btn::Primary, "Upload Image", true).clicked() {
                    acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.ss_upload_guild_image(g, key))));
                }
                if has && btn(ui, t, Btn::Secondary, "Remove", true).clicked() {
                    let body = json!({ key: Value::Null });
                    acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.api(&tag_guild(g), Method::PATCH, format!("/guilds/{g}"), Some(body)))));
                }
            });
        }

        // Custom invite link (Level 3 / VANITY_URL).
        divider(ui, t);
        ui.horizontal(|ui| {
            ui.label(bold(tr("Custom Invite Link")).size(16.0).color(t.header_primary));
            ui.label(RichText::new(trf("LVL {n}", &[("n", &3)])).size(11.0).color(t.text_muted));
        });
        ui.add_space(6.0);
        help(
            ui,
            t,
            "Bring others to your server easily with your own customised invite link. Anyone with the link can join and you'll need at least one text channel that is open to all server members.",
        );
        ui.add_space(10.0);
        if !super::guild_pages::has_feature(&gs.guild, "VANITY_URL") {
            if btn(ui, t, Btn::Primary, "Unlock with Boosting", true).clicked() {
                acts.push(Act::Run(Box::new(move |app: &mut RustCord| {
                    app.ctx.data_mut(|d| d.remove::<Ss>(state_id()));
                    app.open_guild_page(g, super::guild_pages::GuildPage::Boosts);
                })));
            }
            return;
        }
        let vtag = format!("ss:vanity:{g}");
        let Some(Ok(v)) = self.api_result(&vtag) else {
            acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.api_get_once(&format!("ss:vanity:{g}"), format!("/guilds/{g}/vanity-url")))));
            super::chat_placeholder::text_rows(ui, 3, t.text_normal, 2);
            return;
        };
        let current = vstr(v, "code").to_string();
        let uses = vu64(v, "uses");
        let id = egui::Id::new(("ss_vanity", g.0));
        let mut code = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.clone());
        ui.horizontal(|ui| {
            ui.label(RichText::new("discord.gg/").color(t.text_muted));
            input(ui, t, id.with("edit"), &mut code, "your-server", 1, 25, 220.0);
            let changed = code.trim() != current;
            if btn(ui, t, Btn::Primary, "Save", changed && !code.trim().is_empty()).clicked() {
                let body = json!({ "code": code.trim() });
                acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.api(&format!("ss:vanity:{g}"), Method::PATCH, format!("/guilds/{g}/vanity-url"), Some(body)))));
            }
        });
        ui.data_mut(|d| d.insert_temp(id, code));
        if !current.is_empty() {
            ui.add_space(6.0);
            help(ui, t, &trf("discord.gg/{code} has been used {uses} times.", &[("code", &current), ("uses", &uses)]));
        }
    }

    // ---- Server → Roles ------------------------------------------------------------------

    fn ss_roles(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id, now: f64) {
        let tag = tag_roles(g);
        let roles = match self.api_result(&tag) {
            Some(Ok(v)) => parse_roles(v),
            _ => {
                title(ui, t, "Roles");
                self.ss_loaded(ui, t, &tag, &format!("/guilds/{g}/roles"), acts);
                return;
            }
        };
        if st.role_sel.is_some() {
            self.ss_role_editor(ui, t, st, acts, g, &roles, now);
            return;
        }
        let counts = match self.api_result(&tag_counts(g)) {
            Some(Ok(v)) => Some(v),
            _ => None,
        };
        let can_manage = self.store.guild_perms(g) & MANAGE_ROLES != 0;

        title(ui, t, "Roles");
        help(ui, t, "Use roles to group your server members and assign permissions.");
        ui.add_space(16.0);

        // @everyone: "Default Permissions".
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 68.0), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        ui.painter().rect_filled(r, 8.0, if resp.hovered() { overlay(0.12) } else { overlay(0.06) });
        let c = pos2(r.left() + 34.0, r.center().y);
        ui.painter().circle_filled(c, 20.0, overlay(0.16));
        ui.painter().text(c, Align2::CENTER_CENTER, icon::PEOPLE, icon_font(18.0), t.header_primary);
        ui.painter().text(pos2(r.left() + 68.0, r.center().y - 10.0), Align2::LEFT_CENTER, tr("Default Permissions"), bold_font(16.0), t.header_primary);
        ui.painter().text(
            pos2(r.left() + 68.0, r.center().y + 11.0),
            Align2::LEFT_CENTER,
            tr("@everyone · applies to all server members"),
            FontId::proportional(13.0),
            t.text_muted,
        );
        ui.painter().text(pos2(r.right() - 20.0, r.center().y), Align2::CENTER_CENTER, icon::CHEVRON, icon_font(12.0), t.interactive_normal);
        if resp.clicked() {
            st.role_sel = Some(g);
            st.role_tab = TAB_PERMS;
        }
        ui.add_space(20.0);

        let creating = st.busy(|p| matches!(p, Pending::CreateRole));
        ui.horizontal(|ui| {
            let w = ui.available_width() - 140.0;
            input(ui, t, egui::Id::new("ss_role_search"), &mut st.role_search, "Search Roles", 1, 100, w);
            ui.add_space(8.0);
            if btn(ui, t, Btn::Primary, if creating { "Creating…" } else { "Create Role" }, can_manage && !creating).clicked() {
                acts.push(Act::CreateRole);
            }
        });
        ui.add_space(8.0);
        help(ui, t, "Members use the colour of the highest role they have on this list.");
        ui.add_space(16.0);

        let q = st.role_search.trim().to_lowercase();
        let list: Vec<&RoleRow> = roles.iter().filter(|r| r.id != g && (q.is_empty() || r.name.to_lowercase().contains(&q))).collect();
        let w = ui.available_width();
        let (hr, _) = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover());
        let total = roles.iter().filter(|r| r.id != g).count();
        ui.painter().text(hr.left_center(), Align2::LEFT_CENTER, trf("ROLES — {n}", &[("n", &total)]), bold_font(12.0), t.header_secondary);
        ui.painter().text(pos2(hr.right() - 170.0, hr.center().y), Align2::LEFT_CENTER, tr("MEMBERS"), bold_font(12.0), t.header_secondary);
        if self.api_busy(&tag_counts(g)) {
            ui.put(Rect::from_center_size(pos2(hr.right() - 92.0, hr.center().y), vec2(12.0, 12.0)), egui::Spinner::new().size(12.0));
        }
        ui.painter().hline(hr.x_range(), hr.bottom(), Stroke::new(1.0_f32, t.border_subtle));
        if list.is_empty() {
            ui.add_space(16.0);
            help(ui, t, if total == 0 { "No roles yet. Create one to get started." } else { "No roles match your search." });
        }
        let mut rows = Vec::with_capacity(list.len());
        for r in list {
            let (row, resp) = ui.allocate_exact_size(vec2(w, ROLE_ROW), Sense::click_and_drag());
            rows.push((r.id, row, resp.clone()));
            if !ui.is_rect_visible(row) {
                continue;
            }
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(row.shrink2(vec2(0.0, 2.0)), 6.0, overlay(0.06));
            }
            let col = role_color(r.color);
            p.text(pos2(row.left() + 36.0, row.center().y), Align2::CENTER_CENTER, icon::SHIELD, icon_font(16.0), col);
            let name_clip = ui.painter_at(Rect::from_min_max(row.min, pos2(row.right() - 190.0, row.bottom())));
            name_clip.text(pos2(row.left() + 58.0, row.center().y), Align2::LEFT_CENTER, &r.name, bold_font(15.0), t.header_primary);
            if !self.ss_can_edit_role(g, r) {
                let g2 = p.layout_no_wrap(r.name.clone(), bold_font(15.0), t.header_primary);
                let x = (row.left() + 58.0 + g2.size().x + 14.0).min(row.right() - 200.0);
                p.text(pos2(x, row.center().y), Align2::CENTER_CENTER, "\u{E72E}", icon_font(12.0), t.text_muted);
            }
            if let Some(n) = counts.and_then(|c| c.get(r.id.to_string())).and_then(Value::as_u64) {
                p.text(pos2(row.right() - 170.0, row.center().y), Align2::LEFT_CENTER, icon::PROFILE, icon_font(13.0), t.interactive_normal);
                p.text(pos2(row.right() - 150.0, row.center().y), Align2::LEFT_CENTER, n.to_string(), FontId::proportional(14.0), t.text_normal);
            }
            p.text(pos2(row.right() - 62.0, row.center().y), Align2::CENTER_CENTER, icon::MORE, icon_font(15.0), t.interactive_normal);
            let pen = pos2(row.right() - 22.0, row.center().y);
            p.circle_filled(pen, 16.0, if resp.hovered() { overlay(0.2) } else { overlay(0.12) });
            p.text(pen, Align2::CENTER_CENTER, icon::EDIT, icon_font(13.0), t.interactive_normal);
            p.hline(row.x_range(), row.bottom(), Stroke::new(1.0_f32, t.border_subtle));
        }
        self.ss_role_rows_end(ui, t, st, acts, g, &roles, q.is_empty(), rows);
    }

    #[allow(clippy::too_many_arguments)]
    fn ss_role_editor(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id, roles: &[RoleRow], now: f64) {
        let Some(sel) = st.role_sel else { return };
        let Some(role) = roles.iter().find(|r| r.id == sel) else {
            st.role_sel = None;
            st.role = None;
            return;
        };
        if st.role.as_ref().map(|e| e.orig.id) != Some(sel) {
            // From the full REST copy: the list rows don't keep every field.
            let d = match self.api_result(&tag_roles(g)) {
                Some(Ok(Value::Array(list))) => list.iter().find(|r| vid(r, "id") == Some(sel)).map(RoleDraft::from_value),
                _ => None,
            };
            let Some(d) = d else { return };
            st.hex = hex_for(d.color);
            st.role = Some(Edit::new(d));
        }
        let editable = self.ss_can_edit_role(g, role);
        let everyone = sel == g;
        let grant = self.store.guild_perms(g);
        let full = ui.available_width();
        let left_w = 180.0;

        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 0.0;
                if back_link(ui, t).clicked() && st.can_leave(now) {
                    st.role_sel = None;
                }
                ui.add_space(12.0);
                let order = roles.iter().filter(|r| r.id != g).chain(roles.iter().filter(|r| r.id == g));
                for r in order {
                    let label = if r.id == g { "@everyone" } else { r.name.as_str() };
                    if role_list_row(ui, t, label, r.color, r.id == sel).clicked() && r.id != sel && st.can_leave(now) {
                        st.role_sel = Some(r.id);
                        if r.id == g {
                            st.role_tab = TAB_PERMS;
                        }
                    }
                }
            });
            ui.add_space(24.0);
            ui.vertical(|ui| {
                ui.set_width((full - left_w - 24.0 - ui.spacing().item_spacing.x * 2.0).max(240.0));
                if st.role_sel != Some(sel) {
                    // Switched this frame; drawn next frame.
                    return;
                }
                let Ss { role: role_edit, hex, perm_search, role_tab, modal, members_search, .. } = &mut *st;
                let Some(edit) = role_edit.as_mut() else { return };
                let heading = if everyone { "@EVERYONE".to_string() } else { edit.cur.name.to_uppercase() };
                ui.add(Label::new(bold(trf("EDIT ROLE — {name}", &[("name", &heading)])).size(12.0).color(t.header_secondary)).truncate());
                ui.add_space(12.0);
                if link(ui, "View Server As Role", t.text_link).clicked() {
                    acts.push(Act::ViewAs(sel));
                }
                ui.add_space(8.0);
                let names: &[&str] = if everyone { &["Permissions"] } else { &["Display", "Permissions", "Manage Members"] };
                let current = if everyone { 0 } else { *role_tab };
                if let Some(i) = tabs(ui, t, names, current) {
                    // (Unsaved changes stay in the form while on another tab.)
                    *role_tab = if everyone { TAB_PERMS } else { i };
                }
                ui.add_space(20.0);
                if !editable {
                    let why = if role.managed {
                        "This role is managed by an integration, so it can't be edited here."
                    } else {
                        "You can only edit roles below your highest role."
                    };
                    notice(ui, t, why);
                    ui.add_space(16.0);
                }
                if !everyone && *role_tab == TAB_MEMBERS {
                    self.ss_role_members(ui, t, acts, modal, members_search, g, sel, editable);
                } else if everyone || *role_tab == TAB_PERMS {
                    perms_tab(ui, t, &mut edit.cur.perms, perm_search, grant, editable);
                } else {
                    ui.add_enabled_ui(editable, |ui| display_tab(ui, t, &mut edit.cur, hex));
                    if editable {
                        divider(ui, t);
                        if btn(ui, t, Btn::Critical, "Delete Role", true).clicked() {
                            *modal = Some(Modal::DeleteRole { id: sel, name: role.name.clone() });
                        }
                    }
                }
            });
        });
    }

    // ---- Server → Emoji --------------------------------------------------------------------

    fn ss_emoji(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id) {
        title(ui, t, "Emoji");
        let tier = match self.api_result(&tag_guild(g)) {
            Some(Ok(v)) => vu64(v, "premium_tier"),
            _ => 0,
        };
        let slots: usize = match tier {
            1 => 100,
            2 => 150,
            3 => 250,
            _ => 50,
        };
        help(
            ui,
            t,
            &trf(
                "Add up to {slots} custom emoji that anyone can use in this server. Animated GIF emoji may be used by members with Discord Nitro.",
                &[("slots", &slots)],
            ),
        );
        ui.add_space(16.0);
        section(ui, t, "UPLOAD REQUIREMENTS");
        for line in [
            "File type: JPEG, PNG, GIF, WEBP",
            "Recommended file size: 256 KB (QuizCord shrinks bigger still images for you)",
            "Recommended dimensions: 128x128",
            "Naming: Emoji names must be at least 2 characters long and can only contain alphanumeric characters and underscores",
        ] {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").color(t.text_muted));
                ui.label(RichText::new(tr(line)).size(14.0).color(t.text_muted));
            });
        }
        ui.add_space(16.0);
        let perms = self.store.guild_perms(g);
        let can_create = perms & (CREATE_GUILD_EXPRESSIONS | MANAGE_GUILD_EXPRESSIONS) != 0;
        let manage_all = perms & MANAGE_GUILD_EXPRESSIONS != 0;
        let uploading = st.busy(|p| matches!(p, Pending::UploadEmoji));
        if btn(ui, t, Btn::Primary, if uploading { "Uploading…" } else { "Upload Emoji" }, can_create && !uploading).clicked() {
            acts.push(Act::UploadEmoji);
        }
        divider(ui, t);

        let Some(v) = self.ss_loaded(ui, t, &tag_emojis(g), &format!("/guilds/{g}/emojis"), acts) else { return };
        let list: &[Value] = v.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let me = self.store.me_id();
        let esc = ui.input(|i| i.key_pressed(Key::Escape));
        for animated in [false, true] {
            let items: Vec<&Value> = list.iter().filter(|e| vbool(e, "animated") == animated).collect();
            let label = if animated { "Animated Emoji" } else { "Emoji" };
            ui.label(bold(trf("{label} — {n} slots available", &[("label", &tr(label)), ("n", &slots.saturating_sub(items.len()))])).size(16.0).color(t.header_primary));
            ui.add_space(12.0);
            if items.is_empty() {
                help(ui, t, if animated { "No animated emoji yet." } else { "No emoji yet. Upload one to get started." });
                ui.add_space(28.0);
                continue;
            }
            let w = ui.available_width();
            let (hr, _) = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover());
            let name_x = hr.left() + 72.0;
            let user_x = hr.left() + w * 0.5;
            for (x, h) in [(hr.left(), "IMAGE"), (name_x, "NAME"), (user_x, "UPLOADED BY")] {
                ui.painter().text(pos2(x, hr.center().y), Align2::LEFT_CENTER, tr(h), bold_font(12.0), t.header_secondary);
            }
            ui.painter().hline(hr.x_range(), hr.bottom(), Stroke::new(1.0_f32, t.border_subtle));
            for e in items {
                let Some(id) = vid(e, "id") else { continue };
                let name = vstr(e, "name");
                let (row, _) = ui.allocate_exact_size(vec2(w, 56.0), Sense::hover());
                if !ui.is_rect_visible(row) {
                    continue;
                }
                let user = e.get("user").and_then(|u| User::deserialize(u).ok());
                let can = manage_all || (can_create && user.as_ref().is_some_and(|u| Some(u.id) == me));
                let hovered = ui.rect_contains_pointer(row);
                if hovered {
                    ui.painter().rect_filled(row.shrink2(vec2(0.0, 2.0)), 6.0, overlay(0.06));
                }
                let img = Rect::from_center_size(pos2(row.left() + 24.0, row.center().y), vec2(32.0, 32.0));
                egui::Image::new(super::emoji_img(id, animated, 64)).paint_at(ui, img);

                // Name: click to rename (Enter or click away saves, Esc cancels).
                let name_rect = Rect::from_min_max(pos2(name_x - 8.0, row.top() + 10.0), pos2(user_x - 16.0, row.bottom() - 10.0));
                let edit_id = egui::Id::new(("ss_emoji_name", id.0));
                let editing = st.emoji_edit.as_ref().is_some_and(|(eid, _)| *eid == id);
                if editing {
                    ui.painter().rect(name_rect, 8.0, Color32::from_black_alpha(31), Stroke::new(1.0_f32, t.text_link));
                    let mut done = false;
                    if let Some((_, text)) = st.emoji_edit.as_mut() {
                        let r = ui.put(
                            name_rect.shrink2(vec2(8.0, 4.0)),
                            TextEdit::singleline(text).id(edit_id).frame(false).char_limit(32).font(FontId::proportional(15.0)).text_color(t.text_normal),
                        );
                        text.retain(|c| c.is_ascii_alphanumeric() || c == '_');
                        done = r.lost_focus();
                    }
                    if done {
                        if let Some((eid, new)) = st.emoji_edit.take() {
                            if !esc && new != name && valid_emoji_name(&new) {
                                acts.push(Act::RenameEmoji(eid, new));
                            }
                        }
                    }
                } else {
                    let sense = if can { Sense::click() } else { Sense::hover() };
                    let r = ui.interact(name_rect, egui::Id::new(("ss_emoji_name_btn", id.0)), sense);
                    if can && r.hovered() {
                        ui.painter().rect(name_rect, 8.0, Color32::from_black_alpha(31), Stroke::new(1.0_f32, overlay(0.2)));
                    }
                    let p = ui.painter_at(name_rect);
                    p.text(pos2(name_rect.left() + 8.0, name_rect.center().y), Align2::LEFT_CENTER, format!(":{name}:"), FontId::proportional(15.0), t.text_normal);
                    if can && r.clicked() {
                        // Renaming another one: keep what was typed there.
                        if let Some((other, new)) = st.emoji_edit.take() {
                            let old = list.iter().find(|e| vid(e, "id") == Some(other)).map(|e| vstr(e, "name"));
                            if old.is_some_and(|o| o != new) && valid_emoji_name(&new) {
                                acts.push(Act::RenameEmoji(other, new));
                            }
                        }
                        st.emoji_edit = Some((id, name.to_string()));
                        ui.memory_mut(|m| m.request_focus(edit_id));
                    }
                }

                if let Some(u) = &user {
                    let av = Rect::from_center_size(pos2(user_x + 12.0, row.center().y), vec2(24.0, 24.0));
                    super::paint_avatar(ui, av, Some(u.avatar_or_default(64)), u.display_name());
                    let p = ui.painter_at(Rect::from_min_max(pos2(av.right() + 8.0, row.top()), pos2(row.right() - 40.0, row.bottom())));
                    p.text(pos2(av.right() + 8.0, row.center().y), Align2::LEFT_CENTER, u.display_name(), FontId::proportional(14.0), t.text_normal);
                }

                let x = Rect::from_center_size(pos2(row.right() - 18.0, row.center().y), vec2(24.0, 24.0));
                let xr = ui.interact(x, egui::Id::new(("ss_emoji_delete", id.0)), if can { Sense::click() } else { Sense::hover() }).on_hover_cursor(if can { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default });
                let deleting = st.busy(|p| matches!(p, Pending::DeleteEmoji(d) if *d == id));
                if deleting {
                    ui.put(x, egui::Spinner::new().size(14.0));
                } else if can && (hovered || xr.hovered()) {
                    ui.painter().circle_filled(x.center(), 12.0, if xr.hovered() { t.danger } else { overlay(0.12) });
                    ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(10.0), if xr.hovered() { Color32::WHITE } else { t.danger });
                }
                if can && xr.on_hover_text(tr("Delete")).clicked() {
                    st.modal = Some(Modal::DeleteEmoji { id, name: name.to_string() });
                }
                ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0_f32, t.border_subtle));
            }
            ui.add_space(32.0);
        }
    }

    // ---- Server → Invites, Channel → Invites -------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn ss_invites(&self, ui: &mut Ui, t: &Theme, st: &Ss, acts: &mut Vec<Act>, tag: &str, path: &str, show_channel: bool) {
        title(ui, t, "Invites");
        help(ui, t, "Here's a list of all active invite links. You can revoke any one.");
        ui.add_space(20.0);
        let Some(v) = self.ss_loaded(ui, t, tag, path, acts) else { return };
        let list: &[Value] = v.as_array().map(Vec::as_slice).unwrap_or(&[]);
        if list.is_empty() {
            empty_state(ui, t, "No invites yet", "Invite links people create show up here, until they expire or you revoke them.");
            return;
        }
        let w = ui.available_width();
        let cols = [0.0, w * 0.46, w * 0.68, w * 0.80];
        let (hr, _) = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover());
        for (x, label) in cols.iter().zip(["INVITER", "INVITE CODE", "USES", "EXPIRES"]) {
            ui.painter().text(pos2(hr.left() + x, hr.center().y), Align2::LEFT_CENTER, tr(label), bold_font(12.0), t.header_secondary);
        }
        ui.painter().hline(hr.x_range(), hr.bottom(), Stroke::new(1.0_f32, t.border_subtle));
        for inv in list {
            let code = vstr(inv, "code");
            let (row, _) = ui.allocate_exact_size(vec2(w, 60.0), Sense::hover());
            if !ui.is_rect_visible(row) {
                continue;
            }
            let hovered = ui.rect_contains_pointer(row);
            if hovered {
                ui.painter().rect_filled(row.shrink2(vec2(0.0, 2.0)), 6.0, overlay(0.06));
            }
            let user = inv.get("inviter").and_then(|u| User::deserialize(u).ok());
            let av = Rect::from_center_size(pos2(row.left() + 20.0, row.center().y), vec2(32.0, 32.0));
            let name = user.as_ref().map(|u| u.display_name().to_string()).unwrap_or_else(|| tr("Unknown").into());
            match &user {
                Some(u) => super::paint_avatar(ui, av, Some(u.avatar_or_default(64)), &name),
                None => super::paint_avatar(ui, av, None, &name),
            }
            let p = ui.painter_at(Rect::from_min_max(row.min, pos2(row.left() + cols[1] - 8.0, row.bottom())));
            let channel = inv.get("channel").map(|c| vstr(c, "name")).unwrap_or("");
            if show_channel && !channel.is_empty() {
                p.text(pos2(av.right() + 12.0, row.center().y - 9.0), Align2::LEFT_CENTER, &name, FontId::proportional(15.0), t.header_primary);
                p.text(pos2(av.right() + 12.0, row.center().y + 10.0), Align2::LEFT_CENTER, format!("#{channel}"), FontId::proportional(13.0), t.text_muted);
            } else {
                p.text(pos2(av.right() + 12.0, row.center().y), Align2::LEFT_CENTER, &name, FontId::proportional(15.0), t.header_primary);
            }
            let painter = ui.painter();
            painter.text(pos2(row.left() + cols[1], row.center().y), Align2::LEFT_CENTER, code, FontId::monospace(14.0), t.text_normal);
            let uses = vu64(inv, "uses");
            let uses = match vu64(inv, "max_uses") {
                0 => uses.to_string(),
                max => format!("{uses}/{max}"),
            };
            painter.text(pos2(row.left() + cols[2], row.center().y), Align2::LEFT_CENTER, uses, FontId::proportional(14.0), t.text_normal);
            painter.text(pos2(row.left() + cols[3], row.center().y), Align2::LEFT_CENTER, expires_in(vstr(inv, "expires_at")), FontId::monospace(14.0), t.text_normal);

            let x = Rect::from_center_size(pos2(row.right() - 18.0, row.center().y), vec2(24.0, 24.0));
            let xr = ui.interact(x, egui::Id::new(("ss_revoke", code)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let revoking = st.busy(|p| matches!(p, Pending::RevokeInvite { code: c, .. } if c == code));
            if revoking {
                ui.put(x, egui::Spinner::new().size(14.0));
            } else if hovered || xr.hovered() {
                ui.painter().circle_filled(x.center(), 12.0, if xr.hovered() { t.danger } else { overlay(0.12) });
                ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(10.0), if xr.hovered() { Color32::WHITE } else { t.danger });
            }
            if !revoking && xr.on_hover_text(tr("Revoke invite")).clicked() {
                acts.push(Act::RevokeInvite { code: code.to_string(), list: tag.to_string() });
            }
            ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0_f32, t.border_subtle));
        }
    }

    // ---- Server → Bans ---------------------------------------------------------------------------

    fn ss_bans(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id) {
        title(ui, t, "Bans");
        help(ui, t, "Bans by default are by account and IP. A user can circumvent an IP ban by using a proxy.");
        ui.add_space(16.0);
        let w = ui.available_width();
        input(ui, t, egui::Id::new("ss_ban_search"), &mut st.ban_search, "Search Bans by User Id or Username", 1, 100, w);
        ui.add_space(16.0);
        let Some(v) = self.ss_loaded(ui, t, &tag_bans(g), &format!("/guilds/{g}/bans?limit=1000"), acts) else { return };
        let list: &[Value] = v.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let q = st.ban_search.trim().to_lowercase();
        let shown: Vec<&Value> = list
            .iter()
            .filter(|b| {
                let u = &b["user"];
                q.is_empty()
                    || vstr(u, "id") == q
                    || vstr(u, "username").to_lowercase().contains(&q)
                    || vstr(u, "global_name").to_lowercase().contains(&q)
            })
            .collect();
        section(ui, t, &trf("BANS — {n}", &[("n", &list.len())]));
        if list.is_empty() {
            empty_state(ui, t, "No Bans", "Members you ban from the member list show up here.");
            return;
        }
        if shown.is_empty() {
            help(ui, t, "No bans match your search.");
            return;
        }
        for b in shown {
            let Ok(user) = User::deserialize(&b["user"]) else { continue };
            let (row, resp) = ui.allocate_exact_size(vec2(w, 52.0), Sense::click());
            if !ui.is_rect_visible(row) {
                continue;
            }
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(row, 6.0, overlay(0.08));
            }
            let av = Rect::from_center_size(pos2(row.left() + 26.0, row.center().y), vec2(32.0, 32.0));
            super::paint_avatar(ui, av, Some(user.avatar_or_default(64)), user.display_name());
            let p = ui.painter_at(row.shrink(4.0));
            p.text(pos2(av.right() + 12.0, row.center().y - 9.0), Align2::LEFT_CENTER, user.display_name(), bold_font(15.0), t.header_primary);
            p.text(pos2(av.right() + 12.0, row.center().y + 10.0), Align2::LEFT_CENTER, &user.username, FontId::proportional(13.0), t.text_muted);
            if st.busy(|p| matches!(p, Pending::Unban(u) if *u == user.id)) {
                ui.put(Rect::from_center_size(pos2(row.right() - 20.0, row.center().y), vec2(16.0, 16.0)), egui::Spinner::new().size(14.0));
            }
            if resp.clicked() {
                st.modal = Some(Modal::Unban { user: user.id, name: user.display_name().to_string(), reason: vstr(b, "reason").to_string() });
            }
        }
    }

    // ---- Channel → Overview ----------------------------------------------------------------------

    fn ss_channel_overview(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, c: Id) {
        title(ui, t, "Overview");
        let Some(ch) = self.store.channels.get(&c) else { return };
        let kind = ch.kind;
        let tier = ch
            .guild_id
            .and_then(|g| match self.api_result(&tag_guild(g)) {
                Some(Ok(v)) => Some(vu64(v, "premium_tier")),
                _ => None,
            })
            .unwrap_or(0);
        let Some(edit) = st.chan.as_mut() else {
            super::chat_placeholder::text_rows(ui, 4, t.text_normal, 5);
            return;
        };
        let d = &mut edit.cur;
        let category = kind == channel_kind::GUILD_CATEGORY;
        let voice = channel_kind::is_voice(kind);
        let thread = channel_kind::is_thread(kind);
        let forum = matches!(kind, channel_kind::GUILD_FORUM | channel_kind::GUILD_MEDIA);
        let text = matches!(kind, channel_kind::GUILD_TEXT | channel_kind::GUILD_ANNOUNCEMENT);

        section(ui, t, if category { "CATEGORY NAME" } else if thread { "THREAD NAME" } else { "CHANNEL NAME" });
        let w = ui.available_width();
        if input(ui, t, egui::Id::new("ss_channel_name"), &mut d.name, "", 1, 100, w).changed() && (text || forum) {
            d.name = channel_slug(&d.name);
        }
        if forum {
            divider(ui, t);
            self.ss_forum_overview(ui, t, st, acts, ch);
            return;
        }
        if text {
            divider(ui, t);
            section(ui, t, "CHANNEL TOPIC");
            input(ui, t, egui::Id::new("ss_channel_topic"), &mut d.topic, "Let everyone know how to use this channel!", 4, 1024, w);
        }
        if !category {
            divider(ui, t);
            section(ui, t, "SLOWMODE");
            forum_settings::choice(ui, "ss_slowmode", &mut d.slowmode, SLOWMODE, slowmode_label);
            ui.add_space(8.0);
            help(
                ui,
                t,
                if thread || voice {
                    "Members will be restricted to sending one message per this interval, unless they have the Bypass Slowmode permission."
                } else {
                    "Members will be restricted to sending one message and creating one thread per this interval, unless they have the Bypass Slowmode permission."
                },
            );
        }
        if text {
            divider(ui, t);
            forum_settings::content_visibility(ui, t, d);
            divider(ui, t);
            forum_settings::hide_after(ui, t, d, false);
        } else if voice {
            divider(ui, t);
            switch_row(
                ui,
                t,
                "Age-Restricted Channel",
                Some("Users will need to confirm they are of over legal age to view the content in this channel. Age-restricted channels are exempt from the explicit content filter."),
                &mut d.nsfw,
            );
        }
        if voice {
            divider(ui, t);
            section(ui, t, "BITRATE");
            match d.bitrate {
                Some(bps) => {
                    let max = if kind == channel_kind::GUILD_STAGE_VOICE {
                        64
                    } else {
                        match tier {
                            1 => 128,
                            2 => 256,
                            3 => 384,
                            _ => 96,
                        }
                    };
                    let stops: Vec<u32> = (8..=max).collect();
                    let mut kbps = (bps / 1000).clamp(8, max);
                    if notch_slider(ui, t, &stops, &mut kbps, |k| format!("{k}kbps"), false) {
                        d.bitrate = Some(kbps * 1000);
                    }
                    ui.add_space(4.0);
                    help(ui, t, "Higher bitrates sound better but use more bandwidth for everyone in the channel. Boosting the server raises the limit.");
                }
                None => {
                    super::chat_placeholder::text_rows(ui, 5, t.text_normal, 1);
                }
            }
            if kind == channel_kind::GUILD_VOICE {
                divider(ui, t);
                section(ui, t, "USER LIMIT");
                match d.user_limit {
                    Some(mut n) => {
                        let stops: Vec<u32> = (0..=99).collect();
                        if notch_slider(ui, t, &stops, &mut n, |n| if n == 0 { "∞".to_string() } else { trf("{n} users", &[("n", &n)]) }, false) {
                            d.user_limit = Some(n);
                        }
                        ui.add_space(4.0);
                        help(
                            ui,
                            t,
                            "Limits the number of users that can connect to this voice channel. Users with the Move Members permission ignore this limit and can move other users into the channel.",
                        );
                    }
                    None => {
                        super::chat_placeholder::text_rows(ui, 6, t.text_normal, 1);
                    }
                }
            }
            if d.bitrate.is_some() {
                divider(ui, t);
                section(ui, t, "REGION OVERRIDE");
                // Discord's regions (`/voice/regions`): id and name.
                let regions: Vec<(&str, &str)> = match self.api_result(TAG_REGIONS) {
                    Some(Ok(Value::Array(list))) => list.iter().filter(|r| !vbool(r, "deprecated")).map(|r| (vstr(r, "id"), vstr(r, "name"))).collect(),
                    _ => Vec::new(),
                };
                let shown = match &d.rtc_region {
                    None => tr("Automatic").to_string(),
                    Some(id) => regions.iter().find(|r| r.0 == id).map_or_else(|| id.clone(), |r| r.1.to_string()),
                };
                combo(ui, "ss_rtc_region", ui.available_width(), RichText::new(shown).color(t.text_normal).into(), |ui| {
                    if crate::ui::select::option(ui, d.rtc_region.is_none(), tr("Automatic")).clicked() {
                        d.rtc_region = None;
                    }
                    for (id, name) in &regions {
                        if crate::ui::select::option(ui, d.rtc_region.as_deref() == Some(id), *name).clicked() {
                            d.rtc_region = Some(id.to_string());
                        }
                    }
                });
                ui.add_space(8.0);
                help(
                    ui,
                    t,
                    "Anyone in this channel will attempt to connect to the region you set, regardless of where they live. Regions affect voice and video quality. Leave it on Automatic and Discord will figure out what works best.",
                );
            }
        }
    }

    // ---- Channel → Permissions ---------------------------------------------------------------------

    fn ss_channel_perms(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, c: Id, now: f64) {
        let Some(ch) = self.store.channels.get(&c) else { return };
        let Some(g) = ch.guild_id else { return };
        let Some(gs) = self.store.guilds.get(&g) else { return };
        let category = ch.kind == channel_kind::GUILD_CATEGORY;
        let grant = self.store.guild_perms(g);
        // (Discord titles a category's page "Category Settings".)
        if category {
            title(ui, t, "Category Settings");
            help(ui, t, "Use permissions to customize who can do what in this category.");
        } else {
            title(ui, t, "Channel Permissions");
            help(ui, t, "Use permissions to customize who can do what in this channel.");
        }
        ui.add_space(20.0);

        // Category sync.
        if let Some(parent) = ch.parent_id.and_then(|p| self.store.channels.get(&p)) {
            let synced = overwrites_synced(&ch.permission_overwrites, &parent.permission_overwrites);
            let syncing = st.busy(|p| matches!(p, Pending::SyncPerms));
            Frame::none().fill(overlay(0.06)).rounding(8.0).inner_margin(Margin::symmetric(16.0, 12.0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::LINK).font(icon_font(14.0)).color(if synced { t.text_link } else { t.text_muted }));
                    let text = if synced { "Permissions synced with category: " } else { "Permissions not synced with category: " };
                    ui.label(RichText::new(tr(text)).color(t.text_normal));
                    ui.label(bold(Store::channel_label(parent)).color(t.header_primary));
                    if !synced {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if btn(ui, t, Btn::Primary, if syncing { "Syncing…" } else { "Sync Now" }, !syncing).clicked() {
                                acts.push(Act::SyncPerms);
                            }
                        });
                    }
                });
            });
            ui.add_space(20.0);
        }

        // Private channel: @everyone can't View Channel.
        let everyone_ow = ch.permission_overwrites.iter().find(|o| o.id == g && !o.is_member());
        let private = everyone_ow.is_some_and(|o| o.deny_bits() & VIEW_CHANNEL != 0);
        let mut on = private;
        let busy_private = st.busy(|p| matches!(p, Pending::SetPrivate(_)));
        let (label, about) = if category {
            (
                "Private Category",
                "By making a category private, only select members and roles will be able to view this category. Linked channels in this category will automatically match to this setting.",
            )
        } else {
            ("Private Channel", "By making a channel private, only select members and roles will be able to view this channel.")
        };
        let changed = ui.add_enabled_ui(!busy_private && grant & VIEW_CHANNEL != 0, |ui| switch_row(ui, t, label, Some(about), &mut on)).inner;
        if changed {
            acts.push(Act::SetPrivate(on));
        }
        divider(ui, t);
        section(ui, t, "ADVANCED PERMISSIONS");
        ui.add_space(8.0);

        // Who has overwrites: roles by position, @everyone, then members.
        struct OwRow {
            id: Id,
            kind: u8,
            label: String,
            color: Option<u32>,
            pos: i64,
        }
        let mut rows: Vec<OwRow> = Vec::new();
        for o in &ch.permission_overwrites {
            if o.is_member() {
                let label = self
                    .store
                    .members
                    .get(&(g, o.id))
                    .and_then(|m| m.nick.clone())
                    .or_else(|| self.store.users.get(&o.id).map(|u| u.display_name().to_string()))
                    .unwrap_or_else(|| trf("Member {id}", &[("id", &o.id)]));
                rows.push(OwRow { id: o.id, kind: 1, label, color: None, pos: i64::MIN });
            } else if o.id != g {
                let role = gs.guild.roles.iter().find(|r| r.id == o.id);
                rows.push(OwRow {
                    id: o.id,
                    kind: 0,
                    label: role.map(|r| r.name.clone()).unwrap_or_else(|| tr("Deleted Role").into()),
                    color: Some(role.map(|r| r.color).unwrap_or(0)),
                    pos: role.map(|r| r.position as i64).unwrap_or(0),
                });
            }
        }
        rows.push(OwRow { id: g, kind: 0, label: "@everyone".into(), color: Some(0), pos: -1 });
        rows.sort_by_key(|r| (std::cmp::Reverse(r.pos), r.kind, r.id));

        let sel = st.ow_sel.filter(|s| rows.iter().any(|r| r.id == *s)).unwrap_or(g);
        if st.ow.as_ref().map(|e| e.orig.id) != Some(sel) {
            let kind = rows.iter().find(|r| r.id == sel).map(|r| r.kind).unwrap_or(0);
            let (allow, deny) =
                ch.permission_overwrites.iter().find(|o| o.id == sel).map(|o| (o.allow_bits(), o.deny_bits())).unwrap_or((0, 0));
            st.ow = Some(Edit::new(OwDraft { id: sel, kind, allow, deny }));
        }
        let scope = if category {
            BOTH
        } else if channel_kind::is_voice(ch.kind) {
            VOICE
        } else {
            TEXT
        };
        let full = ui.available_width();
        let left_w = 190.0;
        let taken: Vec<Id> = rows.iter().map(|r| r.id).collect();
        let mut addable: Vec<&discord::model::Role> = gs.guild.roles.iter().filter(|r| !taken.contains(&r.id)).collect();
        addable.sort_by_key(|r| (std::cmp::Reverse(r.position), r.id));
        // Members RustCord knows in this server (search fills in more over op 8).
        let mut members: Vec<(Id, String, String, String)> = self
            .store
            .members
            .iter()
            .filter(|((gid, uid), _)| *gid == g && !taken.contains(uid))
            .filter_map(|((_, uid), m)| {
                let u = self.store.users.get(uid)?;
                let shown = m.nick.clone().unwrap_or_else(|| u.display_name().to_string());
                Some((*uid, shown, u.username.clone(), u.avatar_or_default(48)))
            })
            .collect();
        members.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));

        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.label(bold(tr("ROLES/MEMBERS")).size(12.0).color(t.header_secondary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let adding = st.busy(|p| matches!(p, Pending::AddOverwrite(..)));
                        let plus = icon_button(ui, t, icon::ADD, !adding).on_hover_text(tr("Add a role or member"));
                        let open_id = egui::Id::new("ss_add_overwrite_open");
                        let query_id = egui::Id::new("ss_add_overwrite_query");
                        let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
                        if plus.clicked() {
                            open = !open;
                            ui.data_mut(|d| d.insert_temp(query_id, String::new()));
                        }
                        if open {
                            if let Some((picked, close)) = add_overwrite_popover(ui, t, plus.rect, query_id, &addable, &members) {
                                if let Some((id, kind)) = picked {
                                    acts.push(Act::AddOverwrite(id, kind));
                                }
                                open = !close;
                            }
                            // A new search asks Discord for matching members.
                            let q: String = ui.data(|d| d.get_temp::<String>(query_id).unwrap_or_default());
                            let asked_id = egui::Id::new("ss_add_overwrite_asked");
                            let asked: String = ui.data(|d| d.get_temp::<String>(asked_id).unwrap_or_default());
                            if !q.trim().is_empty() && q != asked {
                                ui.data_mut(|d| d.insert_temp(asked_id, q.clone()));
                                self.backend.send(crate::backend::Command::SearchMembers { guild: g, query: q.trim().to_string() });
                            }
                        }
                        ui.data_mut(|d| d.insert_temp(open_id, open));
                    });
                });
                ui.add_space(8.0);
                for r in &rows {
                    if role_list_row(ui, t, &r.label, r.color.unwrap_or(0), r.id == sel).clicked() && r.id != sel && st.can_leave(now) {
                        st.ow_sel = Some(r.id);
                    }
                }
            });
            ui.add_space(20.0);
            ui.vertical(|ui| {
                ui.set_width((full - left_w - 20.0 - ui.spacing().item_spacing.x * 2.0).max(240.0));
                let Some(edit) = st.ow.as_mut() else { return };
                let label = rows.iter().find(|r| r.id == edit.cur.id).map(|r| r.label.clone()).unwrap_or_default();
                let removable = edit.cur.id != g;
                ui.horizontal(|ui| {
                    ui.add(Label::new(bold(label).size(16.0).color(t.header_primary)).truncate());
                    if removable {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if link(ui, "Remove", t.danger).clicked() {
                                acts.push(Act::RemoveOverwrite(edit.cur.id));
                            }
                        });
                    }
                });
                ui.add_space(4.0);
                help(ui, t, "✗ denies a permission, / leaves it to the server's role settings, ✓ allows it.");
                let d = &mut edit.cur;
                for (group, defs) in PERM_GROUPS {
                    let shown: Vec<&PermDef> = defs.iter().filter(|p| p.scope & scope != 0).collect();
                    if shown.is_empty() {
                        continue;
                    }
                    // Discord names the first group after what is being edited.
                    let group = match *group {
                        "General Server Permissions" if category => "General Category Permissions",
                        "General Server Permissions" => "General Channel Permissions",
                        g => g,
                    };
                    ui.add_space(20.0);
                    ui.label(bold(tr(group).to_uppercase()).size(12.0).color(t.header_secondary));
                    ui.add_space(10.0);
                    for p in shown {
                        let state = tri_get(d.allow, d.deny, p.bit);
                        let enabled = grant & p.bit != 0;
                        // A category's page keeps the server's plural names
                        // ("View Channels"), except Manage Permissions.
                        let name = if category && p.bit != MANAGE_ROLES { p.name } else { p.channel_name };
                        ui.horizontal_top(|ui| {
                            let w = ui.available_width() - 110.0;
                            ui.vertical(|ui| {
                                ui.set_width(w);
                                ui.label(RichText::new(tr(name)).size(15.0).color(t.header_primary));
                                ui.label(RichText::new(tr(p.desc)).size(13.0).color(t.text_muted));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                ui.add_enabled_ui(enabled, |ui| {
                                    if let Some(s) = tri(ui, t, egui::Id::new(("ss_tri", p.bit)), state) {
                                        (d.allow, d.deny) = tri_set(d.allow, d.deny, p.bit, s);
                                    }
                                });
                            });
                        });
                        thin_rule(ui, t);
                    }
                }
            });
        });
    }

    // ---- confirmations ---------------------------------------------------------------------------------

    fn ss_modal(&self, ctx: &egui::Context, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>) {
        match st.modal {
            None => return,
            Some(Modal::ForumTag(_)) => return self.ss_tag_modal(ctx, t, st, acts),
            _ => {}
        }
        let guild_name = self.ss_guild(st.target).and_then(|g| self.store.guilds.get(&g)).map(|gs| gs.guild.name.clone()).unwrap_or_default();
        let (channel_name, category) = match st.target {
            Target::Channel(c) => self
                .store
                .channels
                .get(&c)
                .map(|ch| (Store::channel_label(ch), ch.kind == channel_kind::GUILD_CATEGORY))
                .unwrap_or_default(),
            Target::Server(_) => (String::new(), false),
        };
        let mut close = false;
        close |= crate::style::backdrop(ctx, "ss_modal_dim", Order::Tooltip, 170).clicked();
        let Some(modal) = st.modal.as_mut() else { return };
        egui::Area::new(egui::Id::new("ss_modal")).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.ctx().move_to_top(ui.layer_id());
            Frame::none()
                .fill(t.bg_primary)
                .rounding(12.0)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .shadow(POPOUT_SHADOW)
                .show(ui, |ui| {
                    ui.set_width(440.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    // (title, confirm label, confirm enabled, danger?)
                    let mut confirm: Option<Act> = None;
                    let (heading, button, enabled, danger) = match &*modal {
                        Modal::DeleteRole { name, .. } => (trf("Delete '{name}'", &[("name", &name)]), "Okay", true, true),
                        Modal::AddRoleMembers(f) => (tr("Add members").to_string(), "Add", !f.picked.is_empty(), false),
                        Modal::DeleteEmoji { name, .. } => (trf("Delete :{name}:", &[("name", &name)]), "Delete", true, true),
                        Modal::Unban { name, .. } => (name.clone(), "Done", true, false),
                        Modal::DeleteServer { typed } => (trf("Delete '{name}'", &[("name", &guild_name)]), "Delete Server", typed.trim() == guild_name.trim(), true),
                        Modal::DeleteChannel => (if category { tr("Delete Category").into() } else { tr("Delete Channel").into() }, if category { "Delete Category" } else { "Delete Channel" }, true, true),
                        // (Its own dialog: `ss_tag_modal`.)
                        Modal::ForumTag(_) => return,
                    };
                    Frame::none().inner_margin(Margin { left: 16.0, right: 16.0, top: 20.0, bottom: 20.0 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(Label::new(bold(heading).size(20.0).color(t.header_primary)).truncate());
                        ui.add_space(14.0);
                        match &mut *modal {
                            Modal::DeleteRole { name, .. } => {
                                ui.label(RichText::new(trf("Are you sure you want to delete the {name} role? This action cannot be undone.", &[("name", &name)])).size(15.0).color(t.text_normal));
                            }
                            Modal::AddRoleMembers(f) => self.ss_add_members_body(ui, t, f),
                            Modal::DeleteEmoji { name, .. } => {
                                ui.label(RichText::new(trf("Are you sure you want to delete :{name}:? Messages that use it will show its name instead.", &[("name", &name)])).size(15.0).color(t.text_normal));
                            }
                            Modal::Unban { user, reason, .. } => {
                                section(ui, t, "BAN REASON");
                                let reason = if reason.trim().is_empty() { tr("No reason provided.") } else { reason.as_str() };
                                ui.label(RichText::new(reason).size(15.0).color(t.text_normal));
                                ui.add_space(16.0);
                                let user = *user;
                                if link(ui, "Revoke Ban", t.danger).clicked() {
                                    confirm = Some(Act::Unban(user));
                                }
                            }
                            Modal::DeleteServer { typed } => {
                                Frame::none().fill(Color32::from_rgb(0xf0, 0xb2, 0x32)).rounding(6.0).inner_margin(10.0).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(trf("Are you sure you want to delete {name}? This action cannot be undone.", &[("name", &guild_name)]))
                                            .size(14.0)
                                            .color(Color32::BLACK),
                                    );
                                });
                                ui.add_space(16.0);
                                section(ui, t, "ENTER SERVER NAME");
                                let w = ui.available_width();
                                input(ui, t, egui::Id::new("ss_delete_server_name"), typed, "", 1, 100, w);
                            }
                            Modal::DeleteChannel => {
                                let what = if category { channel_name.clone() } else { format!("#{channel_name}") };
                                ui.label(RichText::new(trf("Are you sure you want to delete {what}? This cannot be undone.", &[("what", &what)])).size(15.0).color(t.text_normal));
                            }
                            Modal::ForumTag(_) => {}
                        }
                    });
                    Frame::none()
                        .fill(t.bg_secondary)
                        .rounding(Rounding { nw: 0.0, ne: 0.0, sw: 12.0, se: 12.0 })
                        .inner_margin(Margin::symmetric(16.0, 14.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let kind = if danger { Btn::Critical } else { Btn::Primary };
                                if btn(ui, t, kind, button, enabled).clicked() {
                                    match &*modal {
                                        Modal::DeleteRole { id, .. } => confirm = Some(Act::DeleteRole(*id)),
                                        Modal::AddRoleMembers(f) => confirm = Some(Act::AddRoleMembers(f.role, f.picked.clone())),
                                        Modal::DeleteEmoji { id, .. } => confirm = Some(Act::DeleteEmoji(*id)),
                                        Modal::Unban { .. } => close = true,
                                        Modal::DeleteServer { .. } => confirm = Some(Act::DeleteGuild),
                                        Modal::DeleteChannel => confirm = Some(Act::DeleteChannel),
                                        Modal::ForumTag(_) => {}
                                    }
                                }
                                if !matches!(&*modal, Modal::Unban { .. }) {
                                    ui.add_space(8.0);
                                    if link(ui, "Cancel", t.text_normal).clicked() {
                                        close = true;
                                    }
                                }
                            });
                        });
                    if let Some(a) = confirm {
                        acts.push(a);
                        close = true;
                    }
                });
        });
        if close {
            st.modal = None;
        }
    }
}

// ---- widgets -------------------------------------------------------------------------------------

fn role_color(c: u32) -> Color32 {
    rgb(if c == 0 { DEFAULT_ROLE_COLOR } else { c })
}

fn darken(c: Color32, f: f32) -> Color32 {
    let m = |v: u8| (v as f32 * f) as u8;
    Color32::from_rgba_premultiplied(m(c.r()), m(c.g()), m(c.b()), c.a())
}

fn title(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(bold(tr(text)).size(20.0).color(t.header_primary));
    ui.add_space(16.0);
}

/// Form label ("SERVER NAME").
fn section(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(bold(tr(text)).size(12.0).color(t.header_secondary));
    ui.add_space(8.0);
}

fn help(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(RichText::new(tr(text)).size(14.0).color(t.text_muted));
}

fn divider(ui: &mut Ui, t: &Theme) {
    ui.add_space(28.0);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0_f32, t.border_subtle));
    ui.add_space(28.0);
}

fn thin_rule(ui: &mut Ui, t: &Theme) {
    ui.add_space(14.0);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0_f32, t.border_subtle));
    ui.add_space(14.0);
}

fn notice(ui: &mut Ui, t: &Theme, text: &str) {
    Frame::none().fill(overlay(0.08)).rounding(8.0).inner_margin(Margin::symmetric(14.0, 10.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(tr(text)).size(14.0).color(t.text_normal));
    });
}

fn empty_state(ui: &mut Ui, t: &Theme, heading: &str, text: &str) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(bold(tr(heading).to_uppercase()).size(16.0).color(t.header_secondary));
        ui.add_space(6.0);
        ui.label(RichText::new(tr(text)).size(14.0).color(t.text_muted));
    });
}

/// Discord's text input: dark fill, hairline border, 8px corners.
#[allow(clippy::too_many_arguments)]
fn input(ui: &mut Ui, t: &Theme, id: egui::Id, text: &mut String, hint: &str, rows: usize, limit: usize, width: f32) -> Response {
    let out = Frame::none()
        .fill(Color32::from_black_alpha(31))
        .rounding(8.0)
        .stroke(Stroke::new(1.0_f32, overlay(0.2)))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            let edit = if rows > 1 { TextEdit::multiline(text).desired_rows(rows) } else { TextEdit::singleline(text) };
            ui.add(
                edit.id(id)
                    .frame(false)
                    .hint_text(tr(hint))
                    .char_limit(limit)
                    .desired_width((width - 22.0).max(40.0))
                    .font(FontId::proportional(15.0))
                    .text_color(t.text_normal),
            )
        });
    if out.inner.has_focus() {
        ui.painter().rect_stroke(out.response.rect, 8.0, Stroke::new(1.0_f32, t.text_link));
    }
    out.inner
}

/// The save bar's "Save Changes": Discord's small green button, as its own
/// save bar has ("Saving…" meanwhile).
fn save_button(ui: &mut Ui, t: &Theme, saving: bool) -> Response {
    super::button::Button::new(Btn::Positive, if saving { "Saving…" } else { "Save Changes" }).size(super::button::Size::Sm).enabled(!saving).show(ui, t)
}

/// Discord's medium button (40 px, a 16 px label).
fn btn(ui: &mut Ui, t: &Theme, kind: Btn, text: &str, enabled: bool) -> Response {
    super::button::Button::new(kind, text).enabled(enabled).show(ui, t)
}

/// Text button that underlines on hover ("Reset", "Cancel", "Remove").
fn link(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let text = tr(text);
    let galley = ui.painter().layout_no_wrap(text.to_string(), medium(14.0), color);
    let gsize = galley.size();
    let (rect, resp) = ui.allocate_exact_size(gsize + vec2(8.0, 12.0), Sense::click());
    let pos = rect.center() - gsize / 2.0;
    ui.painter().galley(pos, galley, color);
    if resp.hovered() && ui.is_enabled() {
        ui.painter().hline(pos.x..=pos.x + gsize.x, pos.y + gsize.y, Stroke::new(1.0_f32, color));
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn back_link(ui: &mut Ui, t: &Theme) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(90.0, 28.0), Sense::click());
    let color = if resp.hovered() { t.interactive_hover } else { t.interactive_normal };
    ui.painter().text(pos2(r.left() + 8.0, r.center().y), Align2::CENTER_CENTER, icon::BACK, icon_font(12.0), color);
    ui.painter().text(pos2(r.left() + 22.0, r.center().y), Align2::LEFT_CENTER, tr("BACK"), bold_font(13.0), color);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn icon_button(ui: &mut Ui, t: &Theme, glyph: &str, enabled: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hot = enabled && resp.hovered();
    if hot {
        ui.painter().rect_filled(r, 6.0, overlay(0.16));
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon_font(12.0), if hot { t.interactive_hover } else { t.interactive_normal });
    resp
}

fn side_header(ui: &mut Ui, text: WidgetText) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0 - ui.spacing().item_spacing.x);
        ui.add(Label::new(text).truncate());
    });
    ui.add_space(6.0);
}

fn side_item(ui: &mut Ui, t: &Theme, label: &str, selected: bool, danger: bool) -> Response {
    let label = tr(label);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let hovered = resp.hovered();
    if selected {
        ui.painter().rect_filled(r, 6.0, t.bg_selected);
    } else if hovered {
        ui.painter().rect_filled(r, 6.0, t.bg_hover);
    }
    let color = if danger {
        t.danger
    } else if selected {
        t.interactive_active
    } else if hovered {
        t.interactive_hover
    } else {
        t.interactive_normal
    };
    ui.painter_at(r).text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(15.5), color);
    ui.add_space(2.0);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn side_sep(ui: &mut Ui, t: &Theme) {
    ui.add_space(8.0);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range().shrink(10.0), y, Stroke::new(1.0_f32, t.border_subtle));
    ui.add_space(8.0);
}

/// A role (or member) in a narrow list: colour dot and name.
/// Discord's "Add:" popover for channel permissions: a "Role/Member"
/// search box, then matching roles (tagged "Role") and members (avatar,
/// name, username, tagged "Member"). Returns (picked (id, 0 role / 1
/// member), close) once something happens.
#[allow(clippy::type_complexity)]
fn add_overwrite_popover(
    ui: &mut Ui,
    t: &Theme,
    anchor: Rect,
    query_id: egui::Id,
    roles: &[&discord::model::Role],
    members: &[(Id, String, String, String)],
) -> Option<(Option<(Id, u8)>, bool)> {
    let mut query: String = ui.data(|d| d.get_temp::<String>(query_id).unwrap_or_default());
    let q = query.trim().to_lowercase();
    let mut result = None;
    let area = egui::Area::new(egui::Id::new("ss_add_overwrite_popover"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor.left_bottom() + vec2(-8.0, 6.0))
        .constrain(true)
        .show(ui.ctx(), |ui| {
            Frame::none()
                .fill(t.bg_floating)
                .rounding(8.0)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .shadow(egui::epaint::Shadow { offset: vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(120) })
                .inner_margin(Margin::same(10.0))
                .show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(bold(tr("Add:")).size(12.0).color(t.header_secondary));
                    ui.add_space(6.0);
                    Frame::none().fill(t.input_bg).rounding(6.0).stroke(Stroke::new(1.0_f32, t.accent)).inner_margin(Margin::symmetric(8.0, 6.0)).show(ui, |ui| {
                        let r = ui.add(TextEdit::singleline(&mut query).frame(false).hint_text(tr("Role/Member")).desired_width(f32::INFINITY));
                        r.request_focus();
                    });
                    ui.add_space(6.0);
                    let row = |ui: &mut Ui, tag: &str| -> (Rect, Response) {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.hovered() {
                            ui.painter().rect_filled(r, 4.0, overlay(0.08));
                        }
                        ui.painter().text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, tr(tag), FontId::proportional(12.0), t.text_muted);
                        (r, resp)
                    };
                    ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        let roles: Vec<_> = roles.iter().filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q)).collect();
                        let members: Vec<_> = members
                            .iter()
                            .filter(|(_, shown, user, _)| q.is_empty() || shown.to_lowercase().contains(&q) || user.to_lowercase().contains(&q))
                            .take(50)
                            .collect();
                        if !roles.is_empty() {
                            ui.label(bold(tr("ROLES")).size(11.0).color(t.text_muted));
                            ui.add_space(4.0);
                        }
                        for r in roles {
                            let (rect, resp) = row(ui, "Role");
                            let color = if r.color == 0 { t.text_normal } else { rgb(r.color) };
                            ui.painter().circle_filled(rect.left_center() + vec2(14.0, 0.0), 5.0, if r.color == 0 { t.interactive_normal } else { color });
                            ui.painter_at(rect.shrink2(vec2(50.0, 0.0)).translate(vec2(-20.0, 0.0))).text(rect.left_center() + vec2(28.0, 0.0), Align2::LEFT_CENTER, &r.name, FontId::proportional(14.0), color);
                            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                result = Some((Some((r.id, 0)), true));
                            }
                        }
                        if !members.is_empty() {
                            ui.add_space(6.0);
                            ui.label(bold(tr("MEMBERS")).size(11.0).color(t.text_muted));
                            ui.add_space(4.0);
                        }
                        for (id, shown, user, avatar) in members {
                            let (rect, resp) = row(ui, "Member");
                            let av = Rect::from_center_size(rect.left_center() + vec2(18.0, 0.0), vec2(22.0, 22.0));
                            egui::Image::new(avatar.as_str()).rounding(11.0).paint_at(ui, av);
                            let p = ui.painter_at(rect.shrink2(vec2(30.0, 0.0)).translate(vec2(-24.0, 0.0)));
                            let name = p.layout_no_wrap(shown.clone(), FontId::proportional(14.0), t.header_primary);
                            let name_w = name.size().x;
                            p.galley(pos2(av.right() + 8.0, rect.center().y - name.size().y / 2.0), name, t.header_primary);
                            p.text(pos2(av.right() + 14.0 + name_w, rect.center().y), Align2::LEFT_CENTER, user, FontId::proportional(12.5), t.text_muted);
                            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                result = Some((Some((*id, 1)), true));
                            }
                        }
                    });
                    if roles.iter().all(|r| !(q.is_empty() || r.name.to_lowercase().contains(&q)))
                        && members.iter().all(|(_, s, u, _)| !(q.is_empty() || s.to_lowercase().contains(&q) || u.to_lowercase().contains(&q)))
                    {
                        ui.add_space(6.0);
                        let hint = if q.is_empty() { "Every role is here already. Type to find members." } else { "No roles or members match. Members are looked up as you type." };
                        ui.label(RichText::new(tr(hint)).size(13.0).color(t.text_muted));
                    }
                });
        });
    ui.data_mut(|d| d.insert_temp(query_id, query));
    let esc = ui.input(|i| i.key_pressed(Key::Escape));
    let outside = ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p) && !anchor.contains(p)));
    if result.is_none() && (esc || outside) {
        result = Some((None, true));
    }
    result
}

fn role_list_row(ui: &mut Ui, t: &Theme, label: &str, color: u32, selected: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    if ui.is_rect_visible(r) {
        if selected {
            ui.painter().rect_filled(r, 6.0, t.bg_selected);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 6.0, t.bg_hover);
        }
        ui.painter().circle_filled(pos2(r.left() + 16.0, r.center().y), 6.0, role_color(color));
        let fg = if selected || resp.hovered() { t.interactive_active } else { t.interactive_normal };
        ui.painter_at(r.shrink2(vec2(4.0, 0.0))).text(pos2(r.left() + 30.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.5), fg);
    }
    ui.add_space(2.0);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Underlined tabs ("Display | Permissions"); returns the one clicked.
fn tabs(ui: &mut Ui, t: &Theme, names: &[&str], selected: usize) -> Option<usize> {
    let mut picked = None;
    let top = ui.cursor().top();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 24.0;
        for (i, name) in names.iter().enumerate() {
            let on = i == selected;
            let w = ui.painter().layout_no_wrap(tr(name).to_string(), bold_font(15.0), t.header_primary).size().x;
            let (r, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
            let color = if on || resp.hovered() { t.header_primary } else { t.interactive_normal };
            ui.painter().text(pos2(r.left(), r.center().y - 2.0), Align2::LEFT_CENTER, tr(name), bold_font(15.0), color);
            if on {
                ui.painter().rect_filled(Rect::from_min_max(pos2(r.left(), r.bottom() - 2.0), r.max), 1.0, t.accent);
            }
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
                picked = Some(i);
            }
        }
    });
    ui.painter().hline(ui.max_rect().x_range(), top + 34.0, Stroke::new(1.0_f32, t.border_subtle));
    picked
}

/// Label (and description) on the left, Discord's switch on the right.
fn switch_row(ui: &mut Ui, t: &Theme, label: &str, desc: Option<&str>, on: &mut bool) -> bool {
    let (label, desc) = (tr(label), desc.map(tr));
    let mut changed = false;
    ui.horizontal_top(|ui| {
        let w = (ui.available_width() - 60.0).max(80.0);
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.label(RichText::new(label).size(15.0).color(t.header_primary));
            if let Some(d) = desc {
                ui.add_space(4.0);
                ui.label(RichText::new(d).size(13.0).color(t.text_muted));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            changed = toggle_switch(ui, on, t).changed();
        });
    });
    ui.add_space(12.0);
    changed
}

fn radio(ui: &mut Ui, t: &Theme, label: &str, on: bool) -> bool {
    let label = tr(label);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let fill = if on {
        overlay(0.16)
    } else if resp.hovered() {
        overlay(0.12)
    } else {
        overlay(0.06)
    };
    ui.painter().rect_filled(r, 8.0, fill);
    let c = pos2(r.left() + 22.0, r.center().y);
    ui.painter().circle_stroke(c, 9.0, Stroke::new(2.0_f32, if on { t.header_primary } else { t.interactive_normal }));
    if on {
        ui.painter().circle_filled(c, 5.0, t.header_primary);
    }
    ui.painter().text(pos2(r.left() + 44.0, c.y), Align2::LEFT_CENTER, label, FontId::proportional(15.0), if on { t.header_primary } else { t.text_normal });
    ui.add_space(8.0);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A colour square; selected ones carry a check.
pub(super) fn swatch(ui: &mut Ui, color: u32, size: Vec2, selected: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    ui.painter().rect_filled(r, 4.0, rgb(color));
    if selected {
        paint_check(ui, r, color);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub(super) fn paint_check(ui: &Ui, r: Rect, color: u32) {
    let c = rgb(color);
    let light = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32 > 160.0;
    let size = (r.height() * 0.55).clamp(9.0, 18.0);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::CHECK, icon_font(size), if light { Color32::BLACK } else { Color32::WHITE });
}

fn paint_acronym(ui: &Ui, t: &Theme, r: Rect, name: &str) {
    ui.painter().circle_filled(r.center(), r.width() / 2.0, overlay(0.16));
    ui.painter().with_clip_rect(r).text(r.center(), Align2::CENTER_CENTER, super::acronym(name), bold_font(r.width() * 0.3), t.header_primary);
}

/// Discord's select.
fn combo(ui: &mut Ui, id: &str, width: f32, selected: WidgetText, body: impl FnOnce(&mut Ui)) {
    crate::ui::select::Select::from_id_salt(id).width(width).height(320.0).selected_text(selected).show_ui(ui, body);
}

fn channel_combo(ui: &mut Ui, t: &Theme, id: &str, value: &mut Option<Id>, options: &[ChanOpt], none: &str, voice: bool) {
    let none = tr(none);
    let w = ui.available_width();
    let selected = match value.and_then(|v| options.iter().find(|o| o.id == v)) {
        Some(o) => WidgetText::from(chan_job(t, o, voice)),
        None => WidgetText::from(RichText::new(none).color(t.text_normal)),
    };
    combo(ui, id, w, selected, |ui| {
        if crate::ui::select::option(ui, value.is_none(), none).clicked() {
            *value = None;
        }
        for o in options {
            if crate::ui::select::option(ui, *value == Some(o.id), chan_job(t, o, voice)).clicked() {
                *value = Some(o.id);
            }
        }
    });
}

fn chan_job(t: &Theme, o: &ChanOpt, voice: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    let (glyph, font) = if voice { (icon::VOICE, icon_font(14.0)) } else { (icon::HASH, icon_font(14.0)) };
    job.append(glyph, 0.0, TextFormat { font_id: font, color: t.text_muted, valign: Align::Center, ..Default::default() });
    job.append(&o.name, 6.0, TextFormat { font_id: FontId::proportional(14.0), color: t.text_normal, valign: Align::Center, ..Default::default() });
    if !o.category.is_empty() {
        job.append(
            &o.category.to_uppercase(),
            8.0,
            TextFormat { font_id: bold_font(11.0), color: t.text_muted, valign: Align::Center, ..Default::default() },
        );
    }
    job
}

/// The icon before a channel's name in Channel Settings (Discord's folder
/// for a category).
fn channel_glyph(kind: u8) -> &'static str {
    match kind {
        channel_kind::GUILD_CATEGORY => icon::FOLDER,
        k => super::channel_icon(k),
    }
}

/// Discord's notched slider: one stop per value; `every_label` writes each
/// stop's label under it (slowmode), else the ends and the current value.
fn notch_slider(ui: &mut Ui, t: &Theme, values: &[u32], value: &mut u32, label: impl Fn(u32) -> String, every_label: bool) -> bool {
    if values.is_empty() {
        return false;
    }
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, if every_label { 48.0 } else { 62.0 }), Sense::click_and_drag());
    let n = values.len();
    let (x0, x1) = (rect.left() + 12.0, rect.right() - 12.0);
    let span = (n - 1).max(1) as f32;
    let x_of = |i: usize| x0 + (x1 - x0) * i as f32 / span;
    let mut idx = nearest(values, *value);
    let mut changed = false;
    if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let i = (((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0) * span).round() as usize;
            let i = i.min(n - 1);
            if values[i] != *value {
                *value = values[i];
                changed = true;
            }
            idx = i;
        }
    }
    let ty = if every_label { rect.top() + 12.0 } else { rect.top() + 30.0 };
    let painter = ui.painter();
    painter.rect_filled(Rect::from_min_max(pos2(x0, ty - 4.0), pos2(x1, ty + 4.0)), 4.0, overlay(0.24));
    painter.rect_filled(Rect::from_min_max(pos2(x0, ty - 4.0), pos2(x_of(idx).max(x0 + 8.0), ty + 4.0)), 4.0, t.accent);
    if every_label {
        for (i, v) in values.iter().enumerate() {
            let x = x_of(i);
            painter.vline(x, (ty + 8.0)..=(ty + 14.0), Stroke::new(1.0_f32, overlay(0.4)));
            let color = if i == idx { t.header_primary } else { t.text_muted };
            painter.text(pos2(x, ty + 26.0), Align2::CENTER_CENTER, label(*v), FontId::proportional(12.0), color);
        }
    } else {
        painter.text(pos2(x0, ty + 22.0), Align2::LEFT_CENTER, label(values[0]), FontId::proportional(12.0), t.text_muted);
        painter.text(pos2(x1, ty + 22.0), Align2::RIGHT_CENTER, label(values[n - 1]), FontId::proportional(12.0), t.text_muted);
        let cx = x_of(idx).min(x1 - 24.0).max(x0 + 24.0);
        painter.text(pos2(cx, rect.top() + 9.0), Align2::CENTER_CENTER, label(values[idx]), bold_font(13.0), t.header_primary);
    }
    let knob = Rect::from_center_size(pos2(x_of(idx), ty), vec2(10.0, 24.0));
    painter.rect(knob, 3.0, Color32::WHITE, Stroke::new(1.0_f32, Color32::from_black_alpha(60)));
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    changed
}

/// Discord's ✗ / / / ✓ switch for one channel permission.
fn tri(ui: &mut Ui, t: &Theme, id: egui::Id, state: i8) -> Option<i8> {
    let cell = vec2(32.0, 26.0);
    let (rect, _) = ui.allocate_exact_size(vec2(cell.x * 3.0, cell.y), Sense::hover());
    let mut out = None;
    for (i, s) in [-1i8, 0, 1].into_iter().enumerate() {
        let r = Rect::from_min_size(rect.min + vec2(cell.x * i as f32, 0.0), cell);
        let resp = ui.interact(r, id.with(i), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = state == s;
        let fill = match (s, active) {
            (-1, true) => t.danger,
            (1, true) => GREEN,
            (_, true) => overlay(0.3),
            _ if resp.hovered() && ui.is_enabled() => overlay(0.12),
            _ => Color32::TRANSPARENT,
        };
        let rounding = match i {
            0 => Rounding { nw: 6.0, sw: 6.0, ne: 0.0, se: 0.0 },
            2 => Rounding { nw: 0.0, sw: 0.0, ne: 6.0, se: 6.0 },
            _ => Rounding::ZERO,
        };
        ui.painter().rect_filled(r, rounding, fill);
        let color = if active {
            Color32::WHITE
        } else {
            match s {
                -1 => t.danger,
                1 => GREEN,
                _ => t.interactive_normal,
            }
        };
        match s {
            -1 => ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(11.0), color),
            1 => ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::CHECK, icon_font(12.0), color),
            _ => ui.painter().text(r.center(), Align2::CENTER_CENTER, "/", bold_font(15.0), color),
        };
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !active {
            out = Some(s);
        }
    }
    ui.painter().rect_stroke(rect, 6.0, Stroke::new(1.0_f32, overlay(0.24)));
    out
}

/// "Careful — you have unsaved changes!" with Reset / Save Changes. Shakes
/// and turns red when you try to leave without saving.
fn save_bar(ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, area: Rect, now: f64) {
    let since = now - st.nag_at;
    let nag = since < 0.9;
    let shake = if nag { ((since * 45.0).sin() * 7.0 * (1.0 - since / 0.9)) as f32 } else { 0.0 };
    let bar = area.translate(vec2(shake, 0.0));
    let shadow = Shadow { offset: vec2(0.0, 6.0), blur: 20.0, spread: 0.0, color: Color32::from_black_alpha(120) };
    ui.painter().add(shadow.as_shape(bar, 8.0));
    ui.painter().rect(bar, 8.0, if nag { t.danger } else { t.bg_secondary }, Stroke::new(1.0_f32, t.border_subtle));
    // Swallow clicks on the bar itself.
    ui.interact(bar, egui::Id::new("ss_save_bar"), Sense::click());
    ui.painter_at(bar.shrink(4.0)).text(
        pos2(bar.left() + 16.0, bar.center().y),
        Align2::LEFT_CENTER,
        tr("Careful — you have unsaved changes!"),
        bold_font(15.0),
        if nag { Color32::WHITE } else { t.header_primary },
    );
    let mut bui = ui.new_child(UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 8.0))).layout(Layout::right_to_left(Align::Center)));
    let saving = st.saving();
    if save_button(&mut bui, t, saving).clicked() {
        acts.push(Act::Save);
    }
    bui.add_space(4.0);
    if link(&mut bui, "Reset", if nag { Color32::WHITE } else { t.text_normal }).clicked() && !saving {
        st.reset();
    }
}

// ---- role editor tabs ------------------------------------------------------------------------------

fn display_tab(ui: &mut Ui, t: &Theme, d: &mut RoleDraft, hex: &mut String) {
    section(ui, t, "ROLE NAME");
    let w = ui.available_width();
    input(ui, t, egui::Id::new("ss_role_name"), &mut d.name, "", 1, 100, w);
    divider(ui, t);
    section(ui, t, "ROLE COLOR");
    help(ui, t, "Members use the colour of the highest role they have on the roles list.");
    ui.add_space(12.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if swatch(ui, DEFAULT_ROLE_COLOR, vec2(66.0, 50.0), d.color == 0).on_hover_text(tr("Default")).clicked() {
            d.color = 0;
            hex.clear();
        }
        let custom = d.color != 0 && !ROLE_COLORS.contains(&d.color);
        let c = role_color(d.color);
        let mut arr = [c.r(), c.g(), c.b()];
        let r = ui
            .scope(|ui| {
                ui.spacing_mut().interact_size = vec2(66.0, 50.0);
                egui::color_picker::color_edit_button_srgb(ui, &mut arr)
            })
            .inner
            .on_hover_text(tr("Custom colour"));
        if custom {
            paint_check(ui, r.rect, d.color);
        }
        if r.changed() {
            d.color = (arr[0] as u32) << 16 | (arr[1] as u32) << 8 | arr[2] as u32;
            *hex = hex_for(d.color);
        }
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
            for row in ROLE_COLORS.chunks(10) {
                ui.horizontal(|ui| {
                    for &c in row {
                        if swatch(ui, c, vec2(20.0, 20.0), d.color == c).clicked() {
                            d.color = c;
                            *hex = hex_for(c);
                        }
                    }
                });
            }
        });
    });
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Hex").color(t.text_muted));
        if input(ui, t, egui::Id::new("ss_role_hex"), hex, "#99AAB5", 1, 7, 120.0).changed() {
            if let Some(c) = parse_hex(hex) {
                d.color = c;
            }
        }
    });
    divider(ui, t);
    switch_row(ui, t, "Display role members separately from online members", None, &mut d.hoist);
    thin_rule(ui, t);
    switch_row(
        ui,
        t,
        "Allow anyone to @mention this role",
        Some("Note: Members with the \"Mention @everyone, @here, and All Roles\" permission will always be able to ping this role."),
        &mut d.mentionable,
    );
}

fn perms_tab(ui: &mut Ui, t: &Theme, perms: &mut u64, search: &mut String, grant: u64, editable: bool) {
    ui.horizontal(|ui| {
        let w = ui.available_width() - 150.0;
        input(ui, t, egui::Id::new("ss_perm_search"), search, "Search permissions", 1, 64, w);
        ui.add_space(8.0);
        let clear = ui.add_enabled_ui(editable, |ui| link(ui, "Clear permissions", t.text_link)).inner;
        if clear.clicked() {
            // Only what you could switch off one by one.
            *perms &= !grant;
        }
    });
    let q = search.trim().to_lowercase();
    let mut any = false;
    for (group, defs) in PERM_GROUPS {
        let rows: Vec<&PermDef> = defs.iter().filter(|d| q.is_empty() || d.name.to_lowercase().contains(&q) || tr(d.name).to_lowercase().contains(&q)).collect();
        if rows.is_empty() {
            continue;
        }
        any = true;
        ui.add_space(24.0);
        ui.label(bold(group.to_uppercase()).size(12.0).color(t.header_secondary));
        ui.add_space(12.0);
        for d in rows {
            let mut on = *perms & d.bit != 0;
            let changed = ui.add_enabled_ui(editable && grant & d.bit != 0, |ui| switch_row(ui, t, d.name, Some(d.desc), &mut on)).inner;
            if changed {
                if on {
                    *perms |= d.bit;
                } else {
                    *perms &= !d.bit;
                }
            }
            thin_rule(ui, t);
        }
    }
    if !any {
        ui.add_space(20.0);
        help(ui, t, "No permissions match your search.");
    }
}

// ---- helpers -------------------------------------------------------------------------------------

fn vstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn vid(v: &Value, k: &str) -> Option<Id> {
    v.get(k).and_then(Id::from_value)
}

/// Numbers Discord sends either as numbers or as strings (permissions).
fn vu64(v: &Value, k: &str) -> u64 {
    match v.get(k) {
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        _ => 0,
    }
}

fn vbool(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn opt_id(id: Option<Id>) -> Value {
    id.map(|i| json!(i.to_string())).unwrap_or(Value::Null)
}

fn slowmode_label(secs: u32) -> String {
    SLOWMODE.iter().find(|(s, _)| *s == secs).map(|(_, l)| tr(l).to_string()).unwrap_or_else(|| format!("{secs}s"))
}

fn nearest(values: &[u32], v: u32) -> usize {
    values.iter().enumerate().min_by_key(|(_, x)| (**x as i64 - v as i64).abs()).map(|(i, _)| i).unwrap_or(0)
}

/// "#RRGGBB" / "RRGGBB" / "#RGB" → colour.
fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match h.len() {
        6 => u32::from_str_radix(h, 16).ok(),
        3 => {
            let expanded: String = h.chars().flat_map(|c| [c, c]).collect();
            u32::from_str_radix(&expanded, 16).ok()
        }
        _ => None,
    }
}

/// The hex box's text for a role colour ("" for no colour).
fn hex_for(c: u32) -> String {
    if c == 0 {
        String::new()
    } else {
        format!("#{c:06X}")
    }
}

/// -1 denied, 0 inherited, 1 allowed.
fn tri_get(allow: u64, deny: u64, bit: u64) -> i8 {
    if allow & bit != 0 {
        1
    } else if deny & bit != 0 {
        -1
    } else {
        0
    }
}

fn tri_set(allow: u64, deny: u64, bit: u64, state: i8) -> (u64, u64) {
    let (a, d) = (allow & !bit, deny & !bit);
    match state {
        1 => (a | bit, d),
        -1 => (a, d | bit),
        _ => (a, d),
    }
}

/// Same overwrites (order doesn't matter) = "synced with category".
pub(super) fn overwrites_synced(a: &[PermissionOverwrite], b: &[PermissionOverwrite]) -> bool {
    a.len() == b.len()
        && a.iter().all(|x| {
            b.iter().any(|y| y.id == x.id && y.is_member() == x.is_member() && y.allow_bits() == x.allow_bits() && y.deny_bits() == x.deny_bits())
        })
}

/// Text channel names the way Discord types them: lower case, dashes for spaces.
fn channel_slug(s: &str) -> String {
    s.chars().flat_map(|c| if c.is_whitespace() { vec!['-'] } else { c.to_lowercase().collect() }).collect()
}

fn valid_emoji_name(s: &str) -> bool {
    (2..=32).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An emoji name from a file name: "party parrot!.gif" → "party_parrot_".
fn emoji_name(stem: &str) -> String {
    let mut s: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    s.truncate(32);
    while s.len() < 2 {
        s.push('_');
    }
    s
}

/// "6:23:59:12" (days:hours:minutes:seconds) until an invite expires.
fn countdown(secs: i64) -> String {
    let secs = secs.max(0);
    let (d, h, m, s) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    if d > 0 {
        format!("{d}:{h:02}:{m:02}:{s:02}")
    } else {
        format!("{h:02}:{m:02}:{s:02}")
    }
}

fn expires_in(expires_at: &str) -> String {
    if expires_at.is_empty() {
        return "∞".into();
    }
    match chrono::DateTime::parse_from_rfc3339(expires_at) {
        Ok(at) => countdown(at.timestamp() - chrono::Utc::now().timestamp()),
        Err(_) => "—".into(),
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

/// An image file ready to send: a `data:` URI, plus the bytes for a preview.
pub(super) struct Picked {
    pub(super) data_uri: String,
    pub(super) bytes: Arc<[u8]>,
    stem: String,
}

/// Read an image for upload. PNG / JPEG / GIF up to `max_bytes` go as they
/// are; anything else (WEBP, too big) is shrunk to `max_dim` and re-encoded.
pub(super) fn prepare_image(path: &std::path::Path, max_dim: u32, max_bytes: usize) -> Result<Picked, String> {
    let bytes = std::fs::read(path).map_err(|e| trf("Couldn't read the file: {e}", &[("e", &e)]))?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mime = sniff_mime(&bytes);
    if let Some(mime) = mime {
        if bytes.len() <= max_bytes {
            let data_uri = format!("data:{mime};base64,{}", base64(&bytes));
            return Ok(Picked { data_uri, bytes: bytes.into(), stem });
        }
        if mime == "image/gif" {
            return Err(trf("Animated GIFs must be under {kb} KB.", &[("kb", &(max_bytes / 1024))]));
        }
    }
    let img = crate::net_images::decode_limited(&bytes).map_err(|e| trf("That file isn't an image QuizCord can read ({e}).", &[("e", &e)]))?;
    let img = if img.width() > max_dim || img.height() > max_dim {
        // A big photo: a fast shrink to twice the size first, then Lanczos3 for
        // the last step. (Lanczos3 over a whole 50-megapixel photo took seconds,
        // with the window stopped meanwhile; this looks the same.)
        let img = if img.width() > max_dim * 2 || img.height() > max_dim * 2 { img.thumbnail(max_dim * 2, max_dim * 2) } else { img };
        img.resize(max_dim, max_dim, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| trf("Couldn't convert the image: {e}", &[("e", &e)]))?;
    let (out, mime) = if png.len() <= max_bytes {
        (png, "image/png")
    } else {
        let mut jpg = Vec::new();
        image::DynamicImage::ImageRgb8(img.to_rgb8())
            .write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg)
            .map_err(|e| trf("Couldn't convert the image: {e}", &[("e", &e)]))?;
        if jpg.len() > max_bytes {
            return Err(trf("That image is too big (the limit is {kb} KB).", &[("kb", &(max_bytes / 1024))]));
        }
        (jpg, "image/jpeg")
    };
    let data_uri = format!("data:{mime};base64,{}", base64(&out));
    Ok(Picked { data_uri, bytes: out.into(), stem })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn hex_colours() {
        assert_eq!(parse_hex("#5865F2"), Some(0x5865f2));
        assert_eq!(parse_hex("5865f2"), Some(0x5865f2));
        assert_eq!(parse_hex(" #abc "), Some(0xaabbcc));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#zzzzzz"), None);
        assert_eq!(parse_hex("#+12345"), None);
        assert_eq!(hex_for(0), "");
        assert_eq!(hex_for(0x1abc9c), "#1ABC9C");
        assert_eq!(parse_hex(&hex_for(0x0000ff)), Some(0xff));
    }

    #[test]
    fn tri_state_bits() {
        let bit = 1 << 10;
        assert_eq!(tri_get(0, 0, bit), 0);
        let (a, d) = tri_set(0, 0, bit, 1);
        assert_eq!((a, d), (bit, 0));
        assert_eq!(tri_get(a, d, bit), 1);
        let (a, d) = tri_set(a, d, bit, -1);
        assert_eq!((a, d), (0, bit));
        assert_eq!(tri_get(a, d, bit), -1);
        let (a, d) = tri_set(a | 1, d | 2, bit, 0);
        assert_eq!((a, d), (1, 2));
    }

    #[test]
    fn synced_ignores_order() {
        let ow = |id: u64, allow: u64, deny: u64| PermissionOverwrite { id: Id(id), kind: json!(0), allow: allow.to_string(), deny: deny.to_string() };
        assert!(overwrites_synced(&[ow(1, 1, 0), ow(2, 0, 4)], &[ow(2, 0, 4), ow(1, 1, 0)]));
        assert!(!overwrites_synced(&[ow(1, 1, 0)], &[ow(1, 0, 1)]));
        assert!(!overwrites_synced(&[ow(1, 1, 0)], &[]));
    }

    #[test]
    fn names() {
        assert_eq!(channel_slug("General Chat"), "general-chat");
        assert_eq!(emoji_name("party parrot!"), "party_parrot_");
        assert_eq!(emoji_name("a"), "a_");
        assert_eq!(emoji_name(&"x".repeat(40)).len(), 32);
        assert!(valid_emoji_name("ok_hand"));
        assert!(!valid_emoji_name("a"));
        assert!(!valid_emoji_name("no-dash"));
    }

    #[test]
    fn countdowns() {
        assert_eq!(countdown(0), "00:00:00");
        assert_eq!(countdown(3661), "01:01:01");
        assert_eq!(countdown(7 * 86_400 - 1), "6:23:59:59");
        assert_eq!(countdown(-5), "00:00:00");
    }

    #[test]
    fn slider_snaps_to_nearest_stop() {
        let stops: Vec<u32> = SLOWMODE.iter().map(|(s, _)| *s).collect();
        assert_eq!(nearest(&stops, 0), 0);
        assert_eq!(nearest(&stops, 7), 1);
        assert_eq!(nearest(&stops, 21600), stops.len() - 1);
        assert_eq!(slowmode_label(120), "2 minutes");
    }

    #[test]
    fn permission_table_has_no_duplicates() {
        let mut seen = 0u64;
        for (_, defs) in PERM_GROUPS {
            for d in defs.iter() {
                assert_eq!(seen & d.bit, 0, "{} listed twice", d.name);
                seen |= d.bit;
            }
        }
    }
}
