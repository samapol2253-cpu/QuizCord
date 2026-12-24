//! A server member's right-click menu (Discord's user context menu) and the
//! moderation dialogs it opens: change nickname, roles, timeout, kick, ban,
//! plus Server Settings → Members' Prune.
//!
//! One menu and at most one dialog are open at a time (`ModState`). Rows show
//! only when you may use them: your permissions, and for the moderator
//! actions the role hierarchy (never yourself or the owner; their highest
//! role must be below yours unless you own the server). What the menu needs
//! to know about the member (roles, timeout) comes from the store, the
//! Members page's search results or, once per member, `GET …/members/{id}`.

use super::button::Look as Btn;
use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::store::Store;
use crate::style::{bold, bold_font, icon, icon_font, medium, overlay, POPOUT_SHADOW, Theme};
use discord::model::{channel_kind, permissions, Channel, Id, User};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CursorIcon, FontId, Frame, Key, Label, Layout, Margin, Modifiers, Order, Pos2, Rect, Response,
    RichText, ScrollArea, Sense, Stroke, TextEdit, Ui,
};
use eframe::egui::text::{LayoutJob, TextFormat};
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

// Discord's permission bits the menu needs that `permissions` doesn't name.
const KICK_MEMBERS: u64 = 1 << 1;
const BAN_MEMBERS: u64 = 1 << 2;
const MANAGE_NICKNAMES: u64 = 1 << 27;
const MODERATE_MEMBERS: u64 = 1 << 40;

/// Discord's user menu is 220 px wide; the Roles submenu a little narrower.
const MENU_W: f32 = 220.0;
const SUB_W: f32 = 200.0;

/// "Timeout" lengths, as Discord offers them (its maximum is 28 days).
const TIMEOUTS: [(i64, &str); 6] = [(60, "60 secs"), (300, "5 mins"), (600, "10 mins"), (3600, "1 hour"), (86_400, "1 day"), (604_800, "1 week")];
/// "Reason for Ban": the last one ("Other") asks for your own words.
const BAN_REASONS: [&str; 4] = ["Suspicious or spam account", "Compromised or hacked account", "Breaking server rules", "Other"];
/// "Delete Message History": seconds of their messages to remove.
const BAN_HISTORY: [(u32, &str); 7] = [
    (0, "Don't Delete Any"),
    (3600, "Previous Hour"),
    (21_600, "Previous 6 Hours"),
    (43_200, "Previous 12 Hours"),
    (86_400, "Previous 24 Hours"),
    (259_200, "Previous 3 Days"),
    (604_800, "Previous 7 Days"),
];
/// Prune: members not seen for this many days.
const PRUNE_DAYS: [u32; 3] = [1, 7, 30];

/// The api tag of the Members page's search for a server (the moderation
/// actions keep that list up to date).
pub fn member_search_tag(guild: Id) -> String {
    format!("ss:members:{guild}")
}

/// What the member menu and its dialogs remember between frames.
#[derive(Default)]
pub struct ModState {
    menu: Option<Menu>,
    dialog: Option<Dialog>,
    /// Requests on their way: (api tag, what to do with the answer).
    pending: Vec<(String, Op)>,
    /// Numbers the api tags.
    seq: u64,
    /// When a member's timeout ends (unix seconds), by (server, user).
    timeouts: HashMap<(Id, Id), i64>,
    /// Members already looked up this session.
    fetched: HashSet<(Id, Id)>,
    /// Mod View, when open (mod_view.rs).
    pub view: Option<ModView>,
}

/// Mod View: one member as a moderator sees them, beside the chat (Discord's
/// member mod view sidebar). Drawn by mod_view.rs; what it shows comes with
/// it as it opens and on Refresh.
pub struct ModView {
    pub guild: Id,
    pub user: User,
    /// The overview, every permission they hold, or their audit log.
    pub panel: ModPanel,
    /// Their member object: None until it comes, and once they've left
    /// (`gone`).
    pub member: Option<Value>,
    pub gone: bool,
    /// How they joined (`/members/supplemental`).
    pub join: Option<Value>,
    /// Messages, links and media they sent here (None while counting).
    pub counts: Option<[u64; 3]>,
    /// The search is still indexing: ask again at this time (tries so far).
    pub recount: Option<(f64, u8)>,
    /// Audit log entries about them (None while loading).
    pub audit: Option<Result<Value, String>>,
    /// Refresh's spinner turns until this time.
    pub refreshing_until: f64,
    /// The permissions page's search box.
    pub perm_search: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ModPanel {
    Info,
    Permissions,
    AuditLog,
}

struct Menu {
    guild: Id,
    thread: Option<Id>,
    user: User,
    pos: Pos2,
    /// Frame it opened (the opening click doesn't close it).
    opened: u64,
    /// The open submenu, beside the row with this top.
    sub: Option<(Sub, f32)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Sub {
    Roles,
    MoveTo,
    /// Apps' user commands.
    Apps,
}

enum Dialog {
    Nickname { guild: Id, user: User, nick: String },
    Timeout { guild: Id, user: User, secs: i64, reason: String },
    Kick { guild: Id, user: User, reason: String },
    /// `reason` indexes `BAN_REASONS`; `error` once Ban was pressed without one.
    Ban { guild: Id, user: User, reason: Option<usize>, other: String, history: u32, history_open: bool, error: bool },
    /// `count`: how many would go, for `days` (None while counting).
    Prune { guild: Id, days: u32, count: Option<Result<u64, String>> },
    /// Transfer Ownership; `ack` is Discord's "I acknowledge…" box.
    Transfer { guild: Id, user: User, ack: bool },
    /// The code Discord emailed you to confirm the transfer (an owner
    /// without two-factor).
    TransferCode { guild: Id, user: User, code: String, error: Option<String> },
    /// Discord's "verify it's you" for the transfer (an owner with
    /// two-factor): the ticket, the ways RustCord can answer, the one picked
    /// and what was typed. `code` is the emailed one, when there was one.
    TransferMfa { guild: Id, user: User, code: Option<String>, ticket: String, methods: Vec<String>, kind: String, typed: String, error: Option<String> },
}

/// A request in flight and what its answer changes.
enum Op {
    /// The member's roles and timeout, for the menu.
    Fetch { guild: Id },
    Nick { guild: Id, user: Id },
    /// A role given or taken (already shown; put back if it fails).
    Role { guild: Id, user: Id, role: Id, add: bool },
    Timeout { guild: Id, user: Id, until: Option<i64>, name: String },
    Kick { guild: Id, user: Id, name: String },
    Ban { guild: Id, user: Id, name: String },
    /// Server mute / deafen / disconnect, block: only failures are told.
    Quiet(&'static str),
    PruneCount { guild: Id, days: u32 },
    Prune { guild: Id, count: u64 },
    /// The server handed to `user` (with the emailed `code`, if any).
    Transfer { guild: Id, user: User, code: Option<String> },
    /// The email with the code for that (sent again with `resend`).
    TransferCode { guild: Id, user: User, resend: bool },
}

/// A menu row that was clicked (carried out after drawing).
#[derive(Clone, Copy)]
enum Pick {
    RemoveFromThread(Id),
    Profile,
    Mention,
    Message,
    AddNote,
    FriendNickname,
    Volume(f32, bool),
    StreamVolume(f32, bool),
    LocalMute,
    SoundboardMute,
    DisableVideo,
    MoveTo(Id),
    SelfDeafen,
    Nickname,
    Block(bool),
    Role(Id, bool),
    ServerMute(bool),
    ServerDeaf(bool),
    Disconnect,
    Timeout,
    RemoveTimeout,
    Kick,
    Ban,
    CopyId,
    ModView,
    Transfer,
}

/// The menu's rows in groups, with Discord's separators between the groups
/// that have something in them.
struct Rows<'a> {
    t: &'a Theme,
    pick: Option<Pick>,
    /// A row without a submenu is hovered: the open submenu closes.
    other_hovered: bool,
    any: bool,
    new_group: bool,
}

impl Rows<'_> {
    fn group(&mut self) {
        self.new_group = true;
    }

    fn begin(&mut self, ui: &mut Ui) {
        if self.new_group && self.any {
            super::ctx_separator(ui, self.t);
        }
        self.new_group = false;
        self.any = true;
    }

    fn item(&mut self, ui: &mut Ui, glyph: Option<&str>, label: &str, danger: bool, pick: Pick) {
        self.begin(ui);
        let r = super::ctx_row(ui, self.t, glyph, label, None, danger, true);
        self.other_hovered |= r.hovered();
        if r.clicked() {
            self.pick = Some(pick);
        }
    }

    /// A row with a chevron, highlighted while its submenu is open, like Discord's.
    fn submenu(&mut self, ui: &mut Ui, label: &str, open: bool) -> Response {
        self.begin(ui);
        let fill = ui.painter().add(egui::Shape::Noop);
        let r = super::ctx_row(ui, self.t, None, label, Some(icon::CHEVRON), false, true);
        if open && !r.hovered() {
            ui.painter().set(fill, egui::Shape::rect_filled(r.rect, 4.0, self.t.bg_hover));
        }
        r
    }

    fn check(&mut self, ui: &mut Ui, label: &str, on: bool, pick: Pick) {
        self.begin(ui);
        let r = check_row(ui, self.t, None, tr(label), on, true);
        self.other_hovered |= r.hovered();
        if r.clicked() {
            self.pick = Some(pick);
        }
    }
}

/// Whether you may move people out of (or into) `channel`.
pub(crate) fn can_move_members(store: &Store, channel: &Channel) -> bool {
    store.channel_perms(channel).is_some_and(|p| p & permissions::MOVE_MEMBERS != 0)
}

/// Where someone in voice channel `from` can be moved: the server's other voice
/// and stage channels you can view, connect to and move members in, in sidebar order.
pub(crate) fn move_targets(store: &Store, from: Id) -> Vec<Id> {
    const CONNECT: u64 = 1 << 20;
    const NEEDED: u64 = permissions::VIEW_CHANNEL | CONNECT | permissions::MOVE_MEMBERS;
    let Some(source) = store.channels.get(&from).filter(|c| can_move_members(store, c)) else { return Vec::new() };
    let Some(guild) = source.guild_id.and_then(|g| store.guilds.get(&g)) else { return Vec::new() };
    let mut targets: Vec<&Channel> = guild
        .channels
        .iter()
        .filter_map(|id| store.channels.get(id))
        .filter(|c| c.id != from && channel_kind::is_voice(c.kind) && store.channel_perms(c).is_some_and(|p| p & NEEDED == NEEDED))
        .collect();
    targets.sort_by_key(|c| (c.parent_id.and_then(|p| store.channels.get(&p)).map(|p| (p.position, p.id)), c.position, c.id));
    targets.into_iter().map(|c| c.id).collect()
}

/// A channel in a "Move To" submenu: its name as written (never translated).
pub(super) fn channel_pick_row(ui: &mut Ui, t: &Theme, name: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), super::dense(34.0)), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 4.0, t.bg_hover);
    }
    let p = ui.painter().with_clip_rect(r.with_max_x(r.right() - 8.0).intersect(ui.clip_rect()));
    super::paint_text_emoji(ui, &p, pos2(r.left() + 8.0, r.center().y), name, medium(14.0), t.header_primary);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A menu row with Discord's checkbox on the right (and, for roles, the
/// role's colour as a dot before the label).
pub(crate) fn check_row(ui: &mut Ui, t: &Theme, dot: Option<Color32>, label: &str, checked: bool, enabled: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), super::dense(34.0)), if enabled { Sense::click() } else { Sense::hover() });
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.painter().rect_filled(r, 4.0, t.bg_hover);
    }
    let fg = if enabled { t.header_primary } else { t.text_muted.gamma_multiply(0.6) };
    let mut x = r.left() + 8.0;
    if let Some(c) = dot {
        ui.painter().circle_filled(pos2(x + 5.0, r.center().y), 5.0, if enabled { c } else { c.gamma_multiply(0.5) });
        x += 18.0;
    }
    ui.painter()
        .with_clip_rect(r.with_max_x(r.right() - 34.0).intersect(ui.clip_rect()))
        .text(pos2(x, r.center().y), Align2::LEFT_CENTER, label, medium(14.0), fg);
    let b = Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(18.0, 18.0));
    let brand = if enabled { t.accent } else { t.accent.gamma_multiply(0.5) };
    if checked {
        ui.painter().rect_filled(b, 4.0, brand);
        ui.painter().text(b.center(), Align2::CENTER_CENTER, icon::CHECK, icon_font(11.0), Color32::WHITE);
    } else {
        ui.painter().rect_stroke(b.shrink(0.75), 4.0, Stroke::new(1.5_f32, if enabled { t.interactive_normal } else { fg }));
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Discord's medium button (40 px, a 16 px label).
fn button(ui: &mut Ui, t: &Theme, kind: Btn, text: &str, enabled: bool) -> Response {
    super::button::Button::new(kind, text).enabled(enabled).show(ui, t)
}

/// A form label above a field ("Reason for Kick").
fn label(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(RichText::new(tr(text)).font(medium(15.0)).color(t.header_primary));
    ui.add_space(8.0);
}

/// Discord's text field: input fill, hairline border (link blue while typing).
fn text_box(ui: &mut Ui, t: &Theme, id: egui::Id, text: &mut String, hint: &str, rows: usize, limit: usize) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    Frame::none()
        .fill(t.input_bg)
        .rounding(8.0)
        .stroke(Stroke::new(1.0_f32, if focused { t.text_link } else { overlay(0.2) }))
        .inner_margin(Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            let edit = if rows > 1 { TextEdit::multiline(text).desired_rows(rows) } else { TextEdit::singleline(text) };
            ui.add(edit.id(id).frame(false).hint_text(tr(hint)).char_limit(limit).desired_width(ui.available_width()).font(FontId::proportional(15.0)).text_color(t.text_normal))
        })
        .inner
}

/// A row of pill choices (timeout lengths, prune days); returns the one clicked.
fn pills<T: Copy + PartialEq>(ui: &mut Ui, t: &Theme, choices: &[(T, &str)], selected: T) -> Option<T> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for &(value, text) in choices {
            let on = value == selected;
            let galley = ui.painter().layout_no_wrap(tr(text).to_string(), medium(14.0), t.header_primary);
            let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 32.0), Sense::click());
            let fill = if on {
                t.accent
            } else if resp.hovered() {
                overlay(0.16)
            } else {
                overlay(0.08)
            };
            ui.painter().rect_filled(r, 16.0, fill);
            let fg = if on { Color32::WHITE } else { t.header_primary };
            ui.painter().galley(r.center() - galley.size() / 2.0, galley, fg);
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
                picked = Some(value);
            }
        }
    });
    picked
}

/// A radio row (Ban's reasons).
fn radio_row(ui: &mut Ui, t: &Theme, text: &str, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6.0, overlay(0.06));
    }
    let c = pos2(r.left() + 14.0, r.center().y);
    if on {
        ui.painter().circle_filled(c, 9.0, t.accent);
        ui.painter().circle_filled(c, 3.5, Color32::WHITE);
    } else {
        ui.painter().circle_stroke(c, 8.25, Stroke::new(1.5_f32, t.interactive_normal));
    }
    ui.painter().text(pos2(r.left() + 34.0, c.y), Align2::LEFT_CENTER, tr(text), FontId::proportional(15.0), if on { t.header_primary } else { t.text_normal });
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// What happened in a dialog this frame.
#[derive(Default)]
struct Answer {
    /// The action button ("Kick", "Ban"…).
    go: bool,
    /// Cancel, or a click on the dimmed app.
    cancel: bool,
}

/// Discord's modal over a dimmed app: title, body, then Cancel and the
/// action button on the right. Both layers go above Server Settings.
fn modal(ctx: &egui::Context, t: &Theme, title: &str, action: (&str, Btn, bool), body: impl FnOnce(&mut Ui)) -> Answer {
    let mut answer = Answer::default();
    let screen = ctx.screen_rect();
    let dim = egui::Area::new(egui::Id::new("mod_dialog_dim")).order(Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(170));
        resp.clicked()
    });
    ctx.move_to_top(dim.response.layer_id);
    let card = egui::Area::new(egui::Id::new("mod_dialog")).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
        Frame::none()
            .fill(t.surface_high)
            .rounding(12.0)
            .stroke(Stroke::new(1.0_f32, super::modal_border(t)))
            .shadow(POPOUT_SHADOW)
            .show(ui, |ui| {
                ui.set_width(440.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::none().inner_margin(Margin { left: 24.0, right: 24.0, top: 24.0, bottom: 8.0 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(bold(tr(title)).size(20.0).color(t.header_primary)).wrap());
                    ui.add_space(16.0);
                    body(ui);
                });
                Frame::none().inner_margin(Margin { left: 24.0, right: 24.0, top: 16.0, bottom: 24.0 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, kind, enabled) = action;
                        answer.go = button(ui, t, kind, text, enabled).clicked();
                        answer.cancel = button(ui, t, Btn::Secondary, "Cancel", true).clicked();
                    });
                });
            });
    });
    ctx.move_to_top(card.response.layer_id);
    answer.cancel |= dim.inner;
    answer
}

/// Discord's help article linked from Transfer Ownership on a server with
/// Server Monetization.
const MONETIZED_TRANSFER_ARTICLE: &str = "https://creator-support.discord.com/hc/en-us/articles/12653663868823";

/// `template` (English, translated here) laid out with each `{key}` of
/// `parts` in its own format. Returns the job and, per part, the char index
/// where it starts (to paint over it, or to know what was clicked).
fn styled_sentence(template: &str, base: &TextFormat, parts: &[(&str, &str, TextFormat)], wrap: f32) -> (LayoutJob, Vec<usize>) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let mut starts = vec![0; parts.len()];
    let mut rest = tr(template);
    let mut chars = 0;
    loop {
        let next = parts.iter().enumerate().filter_map(|(i, (key, ..))| rest.find(&format!("{{{key}}}")).map(|at| (at, i))).min();
        let Some((at, i)) = next else { break };
        job.append(&rest[..at], 0.0, base.clone());
        chars += rest[..at].chars().count();
        starts[i] = chars;
        let (key, text, format) = &parts[i];
        job.append(text, 0.0, format.clone());
        chars += text.chars().count();
        rest = &rest[at + key.len() + 2..];
    }
    job.append(rest, 0.0, base.clone());
    (job, starts)
}

/// "This will transfer ownership of [icon] Server to user. This cannot be
/// undone!", with Discord's AKA tag and nickname when they have one here.
fn transfer_sentence(ui: &mut Ui, t: &Theme, guild: &str, icon_url: Option<String>, tag: &str, nick: Option<&str>) {
    let base = TextFormat { font_id: FontId::proportional(14.0), color: t.text_normal, line_height: Some(18.0), ..Default::default() };
    let strong = TextFormat { font_id: bold_font(14.0), color: t.header_primary, ..base.clone() };
    // A space widened for the server's 16 px icon, before its name.
    let gap = TextFormat { extra_letter_spacing: 16.0, ..base.clone() };
    let aka = TextFormat { font_id: bold_font(12.0), color: t.header_primary, background: overlay(0.12), ..base.clone() };
    let guild_text = format!(" {guild}");
    let mut parts = vec![("guild", guild_text.as_str(), strong.clone()), ("user", tag, strong.clone())];
    let nick_text = nick.map(|n| format!(" {} {n}", tr("AKA")));
    let template = match &nick_text {
        Some(n) => {
            parts.push(("nick", n.as_str(), base.clone()));
            "This will transfer ownership of {guild} to {user}, {nick}. This cannot be undone!"
        }
        None => "This will transfer ownership of {guild} to {user}. This cannot be undone!",
    };
    let (mut job, starts) = styled_sentence(template, &base, &parts, ui.available_width());
    // The icon's gap is the guild part's first char; the AKA tag the nick's first word.
    let byte_of = |job: &LayoutJob, ch: usize| job.text.char_indices().nth(ch).map_or(job.text.len(), |(b, _)| b);
    let gap_at = byte_of(&job, starts[0]);
    split_section(&mut job, gap_at, gap_at + 1, gap);
    if let Some(n) = &nick_text {
        let at = byte_of(&job, starts[2]) + 1;
        split_section(&mut job, at, at + n.len() - 1 - n.split_whitespace().last().map_or(0, |w| w.len() + 1), aka);
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    let (r, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    let p = galley.pos_from_ccursor(egui::text::CCursor::new(starts[0]));
    let icon = Rect::from_min_size(pos2(r.left() + p.min.x + 2.0, r.top() + p.center().y - 8.0), vec2(16.0, 16.0));
    ui.painter().galley(r.min, galley, t.text_normal);
    super::paint_avatar(ui, icon, icon_url, guild);
}

/// Give `job.text[from..to]` its own format (it must lie inside one section).
fn split_section(job: &mut LayoutJob, from: usize, to: usize, format: TextFormat) {
    let Some(i) = job.sections.iter().position(|s| s.byte_range.start <= from && to <= s.byte_range.end) else { return };
    let s = job.sections.remove(i);
    let mut put = Vec::new();
    if s.byte_range.start < from {
        put.push(egui::text::LayoutSection { byte_range: s.byte_range.start..from, ..s.clone() });
    }
    put.push(egui::text::LayoutSection { leading_space: 0.0, byte_range: from..to, format });
    if to < s.byte_range.end {
        put.push(egui::text::LayoutSection { leading_space: 0.0, byte_range: to..s.byte_range.end, ..s });
    }
    for (k, p) in put.into_iter().enumerate() {
        job.sections.insert(i + k, p);
    }
}

/// Discord's checkbox with "I acknowledge that by transferring ownership of
/// this server to user, it officially belongs to them." Returns a click.
fn acknowledge_row(ui: &mut Ui, t: &Theme, tag: &str, on: bool, enabled: bool) -> bool {
    let base = TextFormat { font_id: FontId::proportional(14.0), color: if enabled { t.text_normal } else { t.text_muted }, line_height: Some(18.0), ..Default::default() };
    let strong = TextFormat { font_id: bold_font(14.0), ..base.clone() };
    let template = "I acknowledge that by transferring ownership of this server to {user}, it officially belongs to them.";
    let (job, _) = styled_sentence(template, &base, &[("user", tag, strong)], ui.available_width() - 32.0);
    let galley = ui.fonts(|f| f.layout_job(job));
    let height = galley.size().y.max(20.0);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), if enabled { Sense::click() } else { Sense::hover() });
    let b = Rect::from_min_size(pos2(r.left(), r.top() + (18.0 - 20.0f32).max(0.0)), vec2(20.0, 20.0));
    let brand = if enabled { t.accent } else { t.accent.gamma_multiply(0.5) };
    if on {
        ui.painter().rect_filled(b, 4.0, brand);
        ui.painter().text(b.center(), Align2::CENTER_CENTER, icon::CHECK, icon_font(12.0), Color32::WHITE);
    } else {
        let edge = if enabled && resp.hovered() { t.header_primary } else { t.interactive_normal };
        ui.painter().rect_stroke(b.shrink(0.75), 4.0, Stroke::new(1.5_f32, if enabled { edge } else { t.text_muted }));
    }
    ui.painter().galley(pos2(r.left() + 32.0, r.top() + 1.0), galley, t.text_normal);
    enabled && resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Discord's inline notice (info blue, or warning yellow) with one link in
/// its text: `template` has `{link}` where `link` goes, opening `url`.
fn transfer_notice(ui: &mut Ui, t: &Theme, warning: bool, template: &str, link: &str, url: &str) {
    let (r, g, b) = if warning { (240, 178, 50) } else { (88, 101, 242) };
    Frame::none()
        .fill(crate::style::rgba(r, g, b, 20))
        .stroke(Stroke::new(1.0_f32, crate::style::rgba(r, g, b, 82)))
        .rounding(8.0)
        .inner_margin(Margin { left: 12.0 + 16.0 + 12.0, right: 12.0, top: 12.0, bottom: 12.0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let base = TextFormat { font_id: FontId::proportional(14.0), color: t.header_primary, line_height: Some(18.0), ..Default::default() };
            let linked = TextFormat { color: t.text_link, ..base.clone() };
            let link_text = tr(link);
            let (job, starts) = styled_sentence(template, &base, &[("link", link_text, linked)], ui.available_width());
            let galley = ui.fonts(|f| f.layout_job(job));
            let (area, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
            // The icon in the margin, on the first line.
            let c = pos2(area.left() - 20.0, area.top() + 9.0);
            let colour = Color32::from_rgb(r, g, b);
            if warning {
                let tri = vec![pos2(c.x, c.y - 7.0), pos2(c.x + 8.0, c.y + 6.5), pos2(c.x - 8.0, c.y + 6.5)];
                ui.painter().add(egui::Shape::convex_polygon(tri, colour, Stroke::NONE));
                ui.painter().text(pos2(c.x, c.y + 1.5), Align2::CENTER_CENTER, "!", bold_font(10.0), Color32::from_rgb(40, 30, 0));
            } else {
                ui.painter().circle_filled(c, 8.0, colour);
                ui.painter().text(c, Align2::CENTER_CENTER, "i", bold_font(11.0), Color32::WHITE);
            }
            let range = starts[0]..starts[0] + link_text.chars().count();
            let at = resp.hover_pos().map(|p| galley.cursor_from_pos(p - area.min).ccursor.index);
            let on_link = at.is_some_and(|i| range.contains(&i));
            ui.painter().galley(area.min, galley, t.header_primary);
            if on_link {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                if resp.clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            }
        });
}

/// [`text_box`]'s look for one line that may be a password.
fn secret_box(ui: &mut Ui, t: &Theme, id: egui::Id, text: &mut String, secret: bool) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    Frame::none()
        .fill(t.input_bg)
        .rounding(8.0)
        .stroke(Stroke::new(1.0_f32, if focused { t.text_link } else { overlay(0.2) }))
        .inner_margin(Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| ui.add(TextEdit::singleline(text).id(id).password(secret).frame(false).char_limit(128).desired_width(ui.available_width()).font(FontId::proportional(15.0)).text_color(t.text_normal)))
        .inner
}

/// Unix seconds from Discord's ISO-8601 time (None for null / unparsable).
pub(super) fn unix_of(v: &Value) -> Option<i64> {
    v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp())
}

fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

impl RustCord {
    /// Open the member menu for `user` in `guild` at `pos` (a right-click on
    /// them in the member list, in chat, in voice or on the Members page).
    pub fn open_member_menu(&mut self, guild: Id, user: User, pos: Pos2) {
        let key = (guild, user.id);
        if !self.moderation.fetched.contains(&key) {
            // The Members page may have them already.
            let hit = self.member_search_hit(guild, user.id).cloned();
            if let Some(m) = hit {
                self.mod_remember(guild, &m);
                self.moderation.fetched.insert(key);
            } else if Some(user.id) != self.store.me_id()
                && self.store.has_perm(guild, MODERATE_MEMBERS | KICK_MEMBERS | BAN_MEMBERS | permissions::MANAGE_ROLES | MANAGE_NICKNAMES)
            {
                // Their roles decide what you may do; the timeout, which row shows.
                self.moderation.fetched.insert(key);
                self.mod_send(Op::Fetch { guild }, Method::GET, format!("/guilds/{guild}/members/{}", user.id), None, "");
            }
        }
        self.context_menu = None;
        self.voice_ui.menu = None;
        self.moderation.menu = Some(Menu { guild, user, pos, thread: None, opened: self.ctx.cumulative_pass_nr(), sub: None });
    }

    pub(super) fn thread_member_menu(&mut self, guild: Id, thread: Id, user: User, pos: Pos2) {
        self.open_member_menu(guild, user, pos);
        if let Some(menu) = &mut self.moderation.menu {
            menu.thread = Some(thread);
        }
    }

    /// Chat: a right-click on a server message's author (avatar or name)
    /// opens the member menu. DMs and webhook authors keep the message menu.
    pub(super) fn author_menu(&self, m: &discord::model::Message, guild: Option<Id>, resp: &Response, actions: &mut Vec<super::chat::UiAction>) {
        let Some(guild) = guild.filter(|_| resp.secondary_clicked() && m.webhook_id.is_none()) else { return };
        let pos = resp.interact_pointer_pos().unwrap_or(resp.rect.right_top());
        actions.push(super::chat::UiAction::MemberMenu { guild, user: Box::new(m.author.clone()), pos });
    }

    /// Server Settings → Members → Prune: the dialog, counting at once.
    pub fn open_prune(&mut self, guild: Id) {
        let days = 7;
        self.moderation.dialog = Some(Dialog::Prune { guild, days, count: None });
        self.mod_send(Op::PruneCount { guild, days }, Method::GET, format!("/guilds/{guild}/prune?days={days}"), None, "");
    }

    /// /kick, /ban and /timeout: the same requests as their dialogs,
    /// answered the same way (`delete_seconds` of their messages go with a
    /// ban; `secs` is the timeout's length).
    pub fn mod_command(&mut self, guild: Id, user: Id, cmd: &str, secs: i64, reason: &str) {
        let name = self.store.users.get(&user).map_or_else(|| user.to_string(), |u| u.display_name().to_string());
        let member = format!("/guilds/{guild}/members/{user}");
        match cmd {
            "kick" => self.mod_send(Op::Kick { guild, user, name }, Method::DELETE, member, None, reason),
            "ban" => self.mod_send(Op::Ban { guild, user, name }, Method::PUT, format!("/guilds/{guild}/bans/{user}"), Some(json!({ "delete_message_seconds": secs })), reason),
            "timeout" => {
                let until = now_unix() + secs;
                let iso = chrono::DateTime::from_timestamp(until, 0).map(|d| d.to_rfc3339()).unwrap_or_default();
                self.mod_send(Op::Timeout { guild, user, until: Some(until), name }, Method::PATCH, member, Some(json!({ "communication_disabled_until": iso })), reason);
            }
            _ => {}
        }
    }

    /// A moderation dialog (kick, ban, timeout…) is up.
    pub(crate) fn mod_dialog_open(&self) -> bool {
        self.moderation.dialog.is_some()
    }

    /// The member menu and the open dialog (called once per frame).
    pub fn moderation_ui(&mut self, ctx: &egui::Context) {
        self.mod_poll();
        if self.moderation.menu.is_some() {
            self.member_menu_ui(ctx);
        }
        if self.moderation.dialog.is_some() {
            self.mod_dialog_ui(ctx);
        }
    }

    // ---- requests ----------------------------------------------------------------------

    /// Send a request (with an audit-log reason when there is one) and
    /// remember what its answer is for.
    fn mod_send(&mut self, op: Op, method: Method, path: String, body: Option<Value>, reason: &str) {
        self.moderation.seq += 1;
        let tag = format!("mod:{}", self.moderation.seq);
        self.api_reason(&tag, method, path, body, reason);
        self.moderation.pending.push((tag, op));
    }

    /// [`Self::mod_send`] for a change Discord may want verified first.
    fn mod_send_verified(&mut self, op: Op, method: Method, path: String, body: Option<Value>, mfa: Option<(String, String, String)>) {
        self.moderation.seq += 1;
        let tag = format!("mod:{}", self.moderation.seq);
        self.api_verified(&tag, method, path, body, mfa);
        self.moderation.pending.push((tag, op));
    }

    /// Transfer Ownership as Discord web does it: with two-factor (or no
    /// email to send a code to) the PATCH goes at once, and Discord asks for
    /// the second factor; otherwise an emailed code comes first.
    fn mod_transfer(&mut self, guild: Id, user: User) {
        if self.store.account_mfa || self.store.account_email.is_none() {
            self.mod_transfer_send(guild, user, None, None);
        } else {
            self.mod_send_verified(Op::TransferCode { guild, user, resend: false }, Method::PUT, format!("/guilds/{guild}/pincode"), None, None);
        }
    }

    fn mod_transfer_send(&mut self, guild: Id, user: User, code: Option<String>, mfa: Option<(String, String, String)>) {
        let body = json!({ "owner_id": user.id.to_string(), "code": code });
        self.mod_send_verified(Op::Transfer { guild, user, code }, Method::PATCH, format!("/guilds/{guild}"), Some(body), mfa);
    }

    /// A transfer request is on its way (the dialog's button waits).
    fn mod_transfer_busy(&self) -> bool {
        self.moderation.pending.iter().any(|(_, op)| matches!(op, Op::Transfer { .. } | Op::TransferCode { .. }))
    }

    fn mod_poll(&mut self) {
        if self.moderation.pending.is_empty() {
            return;
        }
        for (tag, op) in std::mem::take(&mut self.moderation.pending) {
            match self.api_take(&tag) {
                None => self.moderation.pending.push((tag, op)),
                Some(Ok(v)) => self.mod_done(op, v),
                Some(Err(e)) => self.mod_failed(op, e),
            }
        }
    }

    fn mod_done(&mut self, op: Op, v: Value) {
        match op {
            Op::Fetch { guild } => self.mod_remember(guild, &v),
            Op::Nick { guild, user } => {
                if v.get("user").is_some() {
                    self.store.remember_member(guild, &v);
                }
                let nick = v["nick"].clone();
                self.mod_edit_search(guild, user, |m| m["nick"] = nick);
                self.toast(tr("Nickname changed"), false);
            }
            Op::Role { guild, user, role, add } => {
                self.mod_edit_search(guild, user, |m| {
                    let Some(roles) = m["roles"].as_array_mut() else { return };
                    roles.retain(|r| Id::from_value(r) != Some(role));
                    if add {
                        roles.push(json!(role.to_string()));
                    }
                });
            }
            Op::Timeout { guild, user, until, name } => {
                match until {
                    Some(t) => self.moderation.timeouts.insert((guild, user), t),
                    None => self.moderation.timeouts.remove(&(guild, user)),
                };
                let iso = until.and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.to_rfc3339());
                self.mod_edit_search(guild, user, |m| m["communication_disabled_until"] = json!(iso));
                let text = if until.is_some() { trf("{name} timed out", &[("name", &name)]) } else { trf("Removed timeout from {name}", &[("name", &name)]) };
                self.toast(text, false);
            }
            Op::Kick { guild, user, name } => {
                self.mod_view_left(guild, user);
                self.mod_drop_from_search(guild, user);
                self.toast(trf("Kicked {name}", &[("name", &name)]), false);
            }
            Op::Ban { guild, user, name } => {
                self.mod_view_left(guild, user);
                self.mod_drop_from_search(guild, user);
                // Bans page: fetched again when it next shows.
                self.api_results.remove(&format!("ss:bans:{guild}"));
                self.toast(trf("Banned {name}", &[("name", &name)]), false);
            }
            Op::Quiet(_) => {}
            Op::PruneCount { guild, days } => {
                if let Some(Dialog::Prune { guild: g, days: d, count }) = self.moderation.dialog.as_mut() {
                    if *g == guild && *d == days {
                        *count = Some(Ok(v["pruned"].as_u64().unwrap_or(0)));
                    }
                }
            }
            Op::Prune { guild, count } => {
                // The Members page searches again.
                self.api_results.remove(&member_search_tag(guild));
                self.toast(trf(if count == 1 { "Pruned {count} member" } else { "Pruned {count} members" }, &[("count", &count)]), false);
            }
            Op::Transfer { guild, user, code } => {
                if let Some(mfa) = v.get("__mfa") {
                    // The ways RustCord can answer (a security key or a texted code needs discord.com).
                    let methods: Vec<String> = mfa["methods"].as_array().into_iter().flatten().filter_map(|m| m["type"].as_str()).filter(|k| matches!(*k, "totp" | "password" | "backup")).map(String::from).collect();
                    let Some(kind) = methods.first().cloned() else {
                        self.moderation.dialog = None;
                        self.toast(tr("Discord wants a security key or a texted code for this, which QuizCord can't do: make this change on discord.com."), true);
                        return;
                    };
                    let ticket = mfa["ticket"].as_str().unwrap_or_default().to_string();
                    self.moderation.dialog = Some(Dialog::TransferMfa { guild, user, code, ticket, methods, kind, typed: String::new(), error: None });
                    return;
                }
                // Discord closes the dialogs and Server Settings; the crown
                // moves now (GUILD_UPDATE says the same a moment later).
                self.moderation.dialog = None;
                if let Some(gs) = self.store.guilds.get_mut(&guild) {
                    gs.guild.owner_id = Some(user.id);
                }
                self.close_server_settings();
            }
            Op::TransferCode { guild, user, resend } => {
                if resend {
                    self.toast(tr("Verification code sent."), false);
                } else {
                    self.moderation.dialog = Some(Dialog::TransferCode { guild, user, code: String::new(), error: None });
                }
            }
        }
    }

    fn mod_failed(&mut self, op: Op, e: String) {
        let what = match op {
            Op::Fetch { guild } => {
                // Mod View: no member object, so they aren't in the server.
                if let Some(v) = self.moderation.view.as_mut().filter(|v| v.guild == guild && v.member.is_none()) {
                    v.gone = true;
                }
                log::debug!("member lookup failed: {e}");
                return;
            }
            Op::Nick { .. } => "change the nickname",
            Op::Role { guild, user, role, add } => {
                // Put the checkbox back.
                if let Some(m) = self.store.members.get_mut(&(guild, user)) {
                    m.roles.retain(|r| *r != role);
                    if !add {
                        m.roles.push(role);
                    }
                }
                if add {
                    "give that role"
                } else {
                    "remove that role"
                }
            }
            Op::Timeout { until: Some(_), .. } => "time them out",
            Op::Timeout { until: None, .. } => "remove the timeout",
            Op::Kick { .. } => "kick them",
            Op::Ban { .. } => "ban them",
            Op::Quiet(what) => what,
            Op::PruneCount { guild, days } => {
                if let Some(Dialog::Prune { guild: g, days: d, count }) = self.moderation.dialog.as_mut() {
                    if *g == guild && *d == days {
                        *count = Some(Err(e));
                    }
                }
                return;
            }
            Op::Prune { .. } => "prune members",
            Op::Transfer { .. } => match self.moderation.dialog.as_mut() {
                // Told in the dialog that asked; a refused verification needs a fresh one.
                Some(Dialog::TransferCode { error, .. }) => {
                    *error = Some(e);
                    return;
                }
                Some(Dialog::TransferMfa { error, typed, .. }) => {
                    *error = Some(e);
                    typed.clear();
                    return;
                }
                _ => "transfer ownership",
            },
            Op::TransferCode { resend: true, .. } => {
                self.toast(e, true);
                return;
            }
            Op::TransferCode { .. } => "send the verification code",
        };
        self.toast(trf("Couldn't {what}: {e}", &[("what", &tr(what)), ("e", &e)]), true);
    }

    /// Take a member object's roles, nickname and timeout.
    fn mod_remember(&mut self, guild: Id, m: &Value) {
        let Some(user) = Id::from_value(&m["user"]["id"]) else { return };
        self.store.remember_member(guild, m);
        if let Some(v) = self.moderation.view.as_mut().filter(|v| v.guild == guild && v.user.id == user) {
            v.member = Some(m.clone());
        }
        match unix_of(&m["communication_disabled_until"]) {
            Some(t) => self.moderation.timeouts.insert((guild, user), t),
            None => self.moderation.timeouts.remove(&(guild, user)),
        };
    }

    /// Someone's member object in the Members page's search results.
    pub(crate) fn member_search_hit(&self, guild: Id, user: Id) -> Option<&Value> {
        let Some(Ok(v)) = self.api_result(&member_search_tag(guild)) else { return None };
        v["members"].as_array()?.iter().map(|e| &e["member"]).find(|m| Id::from_value(&m["user"]["id"]) == Some(user))
    }

    /// Kicked or banned while Mod View shows them: its member parts go, as
    /// Discord's do.
    fn mod_view_left(&mut self, guild: Id, user: Id) {
        if let Some(v) = self.moderation.view.as_mut().filter(|v| v.guild == guild && v.user.id == user) {
            v.member = None;
            v.gone = true;
        }
    }

    /// Mod View: ask for the member object (their roles, timeout, join date).
    pub(crate) fn mod_view_fetch(&mut self, guild: Id, user: Id) {
        self.moderation.fetched.insert((guild, user));
        self.mod_send(Op::Fetch { guild }, Method::GET, format!("/guilds/{guild}/members/{user}"), None, "");
    }

    /// What you may do to `user` in `guild`: (kick, ban, time out, timed out
    /// now), by the same rules as the member menu.
    pub(crate) fn mod_abilities(&self, guild: Id, user: &User) -> (bool, bool, bool, bool) {
        let perms = self.store.guild_perms(guild);
        let outranks = self.mod_outranks(guild, user.id);
        let timed_out = self.moderation.timeouts.get(&(guild, user.id)).is_some_and(|until| *until > now_unix());
        (
            perms & KICK_MEMBERS != 0 && outranks,
            perms & BAN_MEMBERS != 0 && outranks && !user.bot,
            perms & MODERATE_MEMBERS != 0 && outranks && !self.mod_is_admin(guild, user.id),
            timed_out,
        )
    }

    /// When `user`'s timeout in `guild` ends (unix seconds), if they're in one.
    pub(crate) fn mod_timeout_until(&self, guild: Id, user: Id) -> Option<i64> {
        self.moderation.timeouts.get(&(guild, user)).copied().filter(|until| *until > now_unix())
    }

    /// Mod View's Kick, Ban and Timeout buttons: the member menu's dialogs
    /// (Remove Timeout straight away, as the menu's row does).
    pub(crate) fn mod_view_action(&mut self, guild: Id, user: User, action: &str) {
        let uid = user.id;
        match action {
            "kick" => self.moderation.dialog = Some(Dialog::Kick { guild, user, reason: String::new() }),
            "ban" => self.moderation.dialog = Some(Dialog::Ban { guild, user, reason: None, other: String::new(), history: 3600, history_open: false, error: false }),
            "timeout" => self.moderation.dialog = Some(Dialog::Timeout { guild, user, secs: 60, reason: String::new() }),
            "untimeout" => {
                let op = Op::Timeout { guild, user: uid, until: None, name: user.display_name().to_string() };
                self.mod_send(op, Method::PATCH, format!("/guilds/{guild}/members/{uid}"), Some(json!({ "communication_disabled_until": null })), "");
            }
            _ => {}
        }
    }

    /// Give `user` a role (or take it), shown at once and put back if Discord
    /// says no: the member menu's Roles rows.
    pub(crate) fn mod_set_role(&mut self, guild: Id, user: Id, role: Id, add: bool) {
        // Shown at once; put back if Discord says no. (Only on a member
        // RustCord has: a made-up one with just this role would hide
        // their nick and other roles until Discord sends them.)
        if let Some(m) = self.store.members.get_mut(&(guild, user)) {
            m.roles.retain(|r| *r != role);
            if add {
                m.roles.push(role);
            }
        }
        let method = if add { Method::PUT } else { Method::DELETE };
        self.mod_send(Op::Role { guild, user, role, add }, method, format!("/guilds/{guild}/members/{user}/roles/{role}"), None, "");
    }

    /// Whether the role hierarchy lets you hand out `role` (managed roles and
    /// ones not below your highest never).
    pub(crate) fn mod_can_give(&self, guild: Id, role: &discord::model::Role) -> bool {
        role.id != guild && !role.managed && (role.position as i64) < self.store.my_top_role(guild) && self.store.has_perm(guild, permissions::MANAGE_ROLES)
    }

    /// Change someone's member object in the Members page's search results.
    fn mod_edit_search(&mut self, guild: Id, user: Id, edit: impl FnOnce(&mut Value)) {
        let Some(Ok(v)) = self.api_results.get_mut(&member_search_tag(guild)) else { return };
        let Some(list) = v["members"].as_array_mut() else { return };
        if let Some(m) = list.iter_mut().map(|e| &mut e["member"]).find(|m| Id::from_value(&m["user"]["id"]) == Some(user)) {
            edit(m);
        }
    }

    /// Someone left (kicked, banned): off the Members page's list.
    fn mod_drop_from_search(&mut self, guild: Id, user: Id) {
        let Some(Ok(v)) = self.api_results.get_mut(&member_search_tag(guild)) else { return };
        let Some(list) = v["members"].as_array_mut() else { return };
        let before = list.len();
        list.retain(|e| Id::from_value(&e["member"]["user"]["id"]) != Some(user));
        if list.len() < before {
            if let Some(n) = v["total_result_count"].as_u64() {
                v["total_result_count"] = json!(n.saturating_sub(1));
            }
        }
    }

    // ---- who may do what ---------------------------------------------------------------

    /// Whether the role hierarchy lets you act on `user`: not yourself, never
    /// the owner, and their highest role below yours unless you own the server.
    fn mod_outranks(&self, guild: Id, user: Id) -> bool {
        let (Some(gs), Some(me)) = (self.store.guilds.get(&guild), self.store.me_id()) else { return false };
        if user == me || gs.guild.owner_id == Some(user) {
            return false;
        }
        if gs.guild.owner_id == Some(me) {
            return true;
        }
        let theirs = self.store.members.get(&(guild, user)).map(|m| m.roles.as_slice()).unwrap_or(&[]);
        let top = gs.guild.roles.iter().filter(|r| theirs.contains(&r.id)).map(|r| r.position as i64).max().unwrap_or(0);
        self.store.my_top_role(guild) > top
    }

    /// Administrators can't be timed out (Discord refuses).
    fn mod_is_admin(&self, guild: Id, user: Id) -> bool {
        let Some(gs) = self.store.guilds.get(&guild) else { return false };
        let theirs = self.store.members.get(&(guild, user)).map(|m| m.roles.as_slice()).unwrap_or(&[]);
        gs.guild.roles.iter().filter(|r| theirs.contains(&r.id)).any(|r| r.permission_bits() & permissions::ADMINISTRATOR != 0)
    }

    /// The voice channel `user` is in on `guild`, if any.
    fn mod_voice_channel(&self, guild: Id, user: Id) -> Option<Id> {
        self.store
            .voice
            .iter()
            .find(|(ch, users)| users.contains(&user) && self.store.channels.get(ch).and_then(|c| c.guild_id) == Some(guild))
            .map(|(ch, _)| *ch)
    }

    // ---- the menu ------------------------------------------------------------------------

    fn member_menu_ui(&mut self, ctx: &egui::Context) {
        let Some(menu) = self.moderation.menu.as_ref() else { return };
        let thread = menu.thread;
        let (g, user, pos, opened, open_sub) = (menu.guild, menu.user.clone(), menu.pos, menu.opened, menu.sub);
        if !self.store.guilds.contains_key(&g) {
            self.moderation.menu = None;
            return;
        }
        let t = self.theme.clone();
        let uid = user.id;
        let me = self.store.me_id();
        let is_me = me == Some(uid);
        let perms = self.store.guild_perms(g);
        let has = |p: u64| perms & p != 0;
        let outranks = self.mod_outranks(g, uid);
        // Discord's "Kick {user}" / "Ban {user}" rows name the username.
        let name = user.username.clone();
        let timed_out = self.moderation.timeouts.get(&(g, uid)).is_some_and(|until| *until > now_unix());
        let blocked = self.store.relationships.get(&uid).is_some_and(|r| r.kind == 2);
        let nickname_row = self.friend_nickname_row(uid);
        let can_nick = if is_me { has(permissions::CHANGE_NICKNAME) || has(MANAGE_NICKNAMES) } else { has(MANAGE_NICKNAMES) && outranks };
        let can_timeout = has(MODERATE_MEMBERS) && outranks && !self.mod_is_admin(g, uid);
        // Voice: moderator rows while they're in one of this server's
        // channels; volume and local mute while they're in your call.
        let their_voice = self.mod_voice_channel(g, uid);
        let my_call = self.voice.as_ref().filter(|v| v.connected).map(|v| v.channel);
        let in_my_call = their_voice.is_some() && their_voice == my_call;
        let flags = their_voice.map(|ch| self.store.voice_flags_in(ch, uid)).unwrap_or_default();
        let volume = self.voice_ui.user_volume(uid);
        let stream_volume = self.watched_stream_volume(uid);
        let local_mute = self.voice_ui.locally_muted(uid);
        let soundboard_mute = self.voice_ui.soundboard_muted(uid);
        let video_disabled = self.voice_ui.video_disabled(uid);
        let move_rows: Vec<(Id, String)> = their_voice.map(|from| move_targets(&self.store, from)).unwrap_or_default().into_iter().map(|c| (c, self.store.channel_name(c))).collect();
        let deaf = self.self_deaf;
        let gs = &self.store.guilds[&g];
        let has_roles = gs.guild.roles.iter().any(|r| r.id != g);
        // Discord: only the owner, to anyone but a bot.
        let can_transfer = me.is_some() && gs.guild.owner_id == me && !is_me && !user.bot;
        // The Roles submenu: every role but @everyone, highest first; the ones
        // you can't hand out (managed, or not below your top role) greyed.
        let role_rows: Vec<(Id, String, u32, bool, bool)> = if open_sub.is_some_and(|(s, _)| s == Sub::Roles) {
            let mine = self.store.members.get(&(g, uid)).map(|m| m.roles.as_slice()).unwrap_or(&[]);
            let top = self.store.my_top_role(g);
            let mut v: Vec<_> = gs.guild.roles.iter().filter(|r| r.id != g).collect();
            v.sort_by_key(|r| (std::cmp::Reverse(r.position), r.id));
            v.into_iter().map(|r| (r.id, r.name.clone(), r.color, mine.contains(&r.id), !r.managed && (r.position as i64) < top)).collect()
        } else {
            Vec::new()
        };

        // "Apps" ▸ runs an app's user command in the chat you're in.
        let apps_channel = self.current_channel.filter(|c| self.store.channels.get(c).is_some_and(|c| c.guild_id == Some(g) && channel_kind::is_text(c.kind) && c.kind != channel_kind::GUILD_MEDIA));
        let app_commands = (apps_channel.is_some() && open_sub.is_some_and(|(s, _)| s == Sub::Apps)).then(|| self.context_commands(apps_channel.unwrap_or(g), super::context_apps::USER_COMMAND));
        let mut rows = Rows { t: &t, pick: None, other_hovered: false, any: false, new_group: false };
        let mut roles_row: Option<Response> = None;
        let mut move_to_row: Option<Response> = None;
        let mut apps_row: Option<Response> = None;
        let area = egui::Area::new(egui::Id::new("member_menu")).order(Order::Foreground).fixed_pos(pos).constrain(true).show(ctx, |ui| {
            super::ctx_menu_frame(&t).show(ui, |ui| {
                ui.set_width(MENU_W - 16.0);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                rows.item(ui, None, "Profile", false, Pick::Profile);
                rows.item(ui, None, "Mention", false, Pick::Mention);
                if !is_me {
                    rows.item(ui, None, "Message", false, Pick::Message);
                    rows.item(ui, None, "Add Note", false, Pick::AddNote);
                    if let Some(label) = nickname_row {
                        rows.item(ui, None, label, false, Pick::FriendNickname);
                    }
                }
                if in_my_call {
                    rows.group();
                    if is_me {
                        rows.check(ui, "Deafen", deaf, Pick::SelfDeafen);
                    } else {
                        rows.begin(ui);
                        let top = ui.cursor().top();
                        let mut v = volume;
                        let (changed, done) = super::voice_menu::slider_row(ui, rows.t, egui::Id::new(("member_menu_volume", uid.0)), "User Volume", &mut v, 200.0);
                        let slider = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
                        rows.other_hovered |= ui.rect_contains_pointer(slider);
                        if changed || done {
                            rows.pick = Some(Pick::Volume(v, done));
                        }
                        if let Some(mut v) = stream_volume {
                            let top = ui.cursor().top();
                            let (changed, done) = super::voice_menu::slider_row(ui, rows.t, egui::Id::new(("member_menu_stream_volume", uid.0)), "Stream Volume", &mut v, 200.0);
                            let slider = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
                            rows.other_hovered |= ui.rect_contains_pointer(slider);
                            if changed || done {
                                rows.pick = Some(Pick::StreamVolume(v, done));
                            }
                        }
                        rows.check(ui, "Mute", local_mute, Pick::LocalMute);
                        rows.check(ui, "Mute Soundboard", soundboard_mute, Pick::SoundboardMute);
                        rows.check(ui, "Disable Video", video_disabled, Pick::DisableVideo);
                    }
                }
                rows.group();
                if apps_channel.is_some() {
                    apps_row = Some(rows.submenu(ui, "Apps", open_sub.is_some_and(|(s, _)| s == Sub::Apps)));
                }
                if can_nick {
                    rows.item(ui, None, "Change Nickname", false, Pick::Nickname);
                }
                if !is_me {
                    rows.item(ui, None, if blocked { "Unblock" } else { "Block" }, false, Pick::Block(!blocked));
                }
                if has(permissions::MANAGE_ROLES) && has_roles {
                    rows.group();
                    roles_row = Some(rows.submenu(ui, "Roles", open_sub.is_some_and(|(s, _)| s == Sub::Roles)));
                }
                if their_voice.is_some() {
                    rows.group();
                    if has(permissions::MUTE_MEMBERS) {
                        rows.check(ui, "Server Mute", flags.server_mute, Pick::ServerMute(!flags.server_mute));
                    }
                    if has(permissions::DEAFEN_MEMBERS) {
                        rows.check(ui, "Server Deafen", flags.server_deaf, Pick::ServerDeaf(!flags.server_deaf));
                    }
                    if !move_rows.is_empty() {
                        move_to_row = Some(rows.submenu(ui, "Move To", open_sub.is_some_and(|(s, _)| s == Sub::MoveTo)));
                    }
                    if has(permissions::MOVE_MEMBERS) || is_me {
                        rows.item(ui, None, "Disconnect", true, Pick::Disconnect);
                    }
                }
                rows.group();
                if self.can_mod_view(g) {
                    rows.item(ui, None, "Open in Mod View", false, Pick::ModView);
                }
                if let Some(ch) = thread.filter(|&ch| self.can_remove_thread_member(ch, uid)) {
                    rows.item(ui, None, if self.is_post(ch) { "Remove from Post" } else { "Remove from Thread" }, true, Pick::RemoveFromThread(ch));
                }
                if can_timeout {
                    if timed_out {
                        rows.item(ui, None, &trf("Remove timeout from {name}", &[("name", &name)]), true, Pick::RemoveTimeout);
                    } else {
                        rows.item(ui, None, &trf("Timeout {name}", &[("name", &name)]), true, Pick::Timeout);
                    }
                }
                if has(KICK_MEMBERS) && outranks {
                    rows.item(ui, None, &trf("Kick {name}", &[("name", &name)]), true, Pick::Kick);
                }
                // Discord: bot accounts can be kicked but not banned.
                if has(BAN_MEMBERS) && outranks && !user.bot {
                    rows.item(ui, None, &trf("Ban {name}", &[("name", &name)]), true, Pick::Ban);
                }
                if can_transfer {
                    rows.group();
                    rows.item(ui, None, "Transfer Ownership", true, Pick::Transfer);
                }
                rows.group();
                rows.item(ui, Some(icon::ID), "Copy User ID", false, Pick::CopyId);
            });
        });
        ctx.move_to_top(area.response.layer_id);
        let main_rect = area.response.rect;
        let mut pick = rows.pick;

        // A submenu opens on hover and stays until another row is.
        let mut sub_at = open_sub;
        for (which, row) in [(Sub::Roles, &roles_row), (Sub::MoveTo, &move_to_row), (Sub::Apps, &apps_row)] {
            if let Some(r) = row.as_ref().filter(|r| r.hovered() || r.clicked()) {
                sub_at = Some((which, r.rect.top()));
            }
        }
        if rows.other_hovered {
            sub_at = None;
        }
        if sub_at.map(|(s, _)| s) != open_sub.map(|(s, _)| s) {
            ctx.request_repaint();
        }
        // (Roles is drawn from the frame after it opens: the role list is built then.)
        let mut sub_rect = None;
        let filled = |s: Sub| match s {
            Sub::Roles => !role_rows.is_empty(),
            Sub::MoveTo => !move_rows.is_empty(),
            Sub::Apps => app_commands.is_some(),
        };
        // Apps: Discord's own menus (an app's commands in a submenu of its own).
        let mut apps_rects = Vec::new();
        let mut app_command = None;
        if let (Some((Sub::Apps, top)), Some(commands)) = (sub_at, app_commands.as_ref()) {
            // Opening now: no app's submenu is open yet.
            if open_sub.is_none_or(|(s, _)| s != Sub::Apps) {
                ctx.data_mut(|d| d.remove::<Vec<usize>>(super::guild_menu::sub_path_id()));
            }
            let at = pos2(main_rect.right() + 8.0, top - 9.0);
            app_command = super::context_apps::apps_menu(ctx, &t, egui::Id::new("member_menu_apps"), at, commands, &mut apps_rects);
        } else if open_sub.is_some_and(|(s, _)| s == Sub::Apps) {
            ctx.data_mut(|d| d.remove::<Vec<usize>>(super::guild_menu::sub_path_id()));
        }
        if let Some((which, top)) = sub_at.filter(|(s, _)| *s != Sub::Apps && filled(*s)) {
            let right = main_rect.right() - 4.0 + SUB_W <= ctx.screen_rect().right();
            let (pivot, at) = if right { (Align2::LEFT_TOP, pos2(main_rect.right() - 4.0, top - 9.0)) } else { (Align2::RIGHT_TOP, pos2(main_rect.left() + 4.0, top - 9.0)) };
            let sub = egui::Area::new(egui::Id::new(("member_menu_sub", which == Sub::Roles))).order(Order::Foreground).pivot(pivot).fixed_pos(at).constrain(true).show(ctx, |ui| {
                super::ctx_menu_frame(&t).show(ui, |ui| {
                    ui.set_width(SUB_W - 16.0);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        if which == Sub::MoveTo {
                            for (id, channel_name) in &move_rows {
                                if channel_pick_row(ui, &t, channel_name).clicked() {
                                    pick = Some(Pick::MoveTo(*id));
                                }
                            }
                            return;
                        }
                        for (id, role_name, color, on, enabled) in &role_rows {
                            let dot = if *color == 0 { t.interactive_normal } else { Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, *color as u8) };
                            let r = check_row(ui, &t, Some(dot), role_name, *on, *enabled);
                            if r.clicked() {
                                pick = Some(Pick::Role(*id, !on));
                            }
                        }
                    });
                });
            });
            ctx.move_to_top(sub.response.layer_id);
            sub_rect = Some(sub.response.rect);
        }

        // Click elsewhere or Escape closes it.
        let frame = ctx.cumulative_pass_nr();
        let inside = |p: Pos2| main_rect.contains(p) || sub_rect.is_some_and(|r| r.contains(p)) || apps_rects.iter().any(|r| r.contains(p));
        let outside = frame > opened && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !inside(p)));
        let escape = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(m) = self.moderation.menu.as_mut() {
            m.sub = sub_at;
        }
        // Volume, mute and role ticks keep the menu open, like Discord's.
        let keep = matches!(pick, Some(Pick::Volume(..) | Pick::StreamVolume(..) | Pick::LocalMute | Pick::SoundboardMute | Pick::DisableVideo | Pick::Role(..) | Pick::ServerMute(_) | Pick::ServerDeaf(_) | Pick::SelfDeafen));
        if outside || escape || (pick.is_some() && !keep) || app_command.is_some() {
            self.moderation.menu = None;
        }
        if let (Some(cmd), Some(ch)) = (app_command, apps_channel) {
            ctx.data_mut(|d| d.remove::<Vec<usize>>(super::guild_menu::sub_path_id()));
            self.run_context_command(ch, &cmd, uid);
        }
        if let Some(p) = pick {
            self.mod_pick(p, g, user, pos);
        }
    }

    /// Move someone from one voice channel to another. Yourself in your own call:
    /// an ordinary switch of channel.
    pub(crate) fn move_member(&mut self, g: Id, uid: Id, from: Id, to: Id) {
        if Some(uid) == self.store.me_id() && self.voice.as_ref().is_some_and(|v| v.channel == from) {
            self.join_voice(to);
        } else {
            self.mod_send(Op::Quiet("move them"), Method::PATCH, format!("/guilds/{g}/members/{uid}"), Some(json!({ "channel_id": to.to_string() })), "");
        }
    }

    /// Block `user`, or unblock them.
    pub(crate) fn set_blocked(&mut self, user: Id, on: bool) {
        let path = format!("/users/@me/relationships/{user}");
        if on {
            self.mod_send(Op::Quiet("block them"), Method::PUT, path, Some(json!({ "type": 2 })), "");
        } else {
            self.mod_send(Op::Quiet("unblock them"), Method::DELETE, path, None, "");
        }
    }

    /// Carry out a menu row.
    fn mod_pick(&mut self, pick: Pick, g: Id, user: User, pos: Pos2) {
        let uid = user.id;
        let member = format!("/guilds/{g}/members/{uid}");
        match pick {
            Pick::Profile => self.open_profile(user, Some(g), pos),
            Pick::Mention => {
                // Into the chat you're looking at, like the voice menu's.
                if let Some(ch) = self.current_channel {
                    let draft = self.drafts.entry(ch).or_default();
                    if !draft.is_empty() && !draft.ends_with(' ') {
                        draft.push(' ');
                    }
                    draft.push_str(&format!("<@{uid}> "));
                    self.compose.focus_composer = true;
                }
            }
            Pick::Message => self.open_dm_with(uid, String::new()),
            // The full profile holds the note ("Only visible to you").
            Pick::AddNote => self.open_full_profile(user, Some(g)),
            Pick::FriendNickname => self.open_friend_nickname(uid),
            Pick::Volume(v, done) => self.set_user_volume(uid, v, done),
            Pick::StreamVolume(v, done) => self.set_watch_volume(uid, v / 100.0, done),
            Pick::LocalMute => self.toggle_local_mute(uid),
            Pick::SoundboardMute => self.toggle_soundboard_mute(uid),
            Pick::DisableVideo => self.toggle_user_video(uid),
            Pick::MoveTo(to) => {
                if let Some(from) = self.mod_voice_channel(g, uid) {
                    self.move_member(g, uid, from, to);
                }
            }
            Pick::SelfDeafen => self.toggle_self_deaf(),
            Pick::Nickname => {
                let nick = self.store.members.get(&(g, uid)).and_then(|m| m.nick.clone()).unwrap_or_default();
                self.moderation.dialog = Some(Dialog::Nickname { guild: g, user, nick });
            }
            Pick::Block(on) => self.set_blocked(uid, on),
            Pick::Role(role, add) => self.mod_set_role(g, uid, role, add),
            Pick::ServerMute(on) => self.mod_send(Op::Quiet("change their server mute"), Method::PATCH, member, Some(json!({ "mute": on })), ""),
            Pick::ServerDeaf(on) => self.mod_send(Op::Quiet("change their server deafen"), Method::PATCH, member, Some(json!({ "deaf": on })), ""),
            Pick::Disconnect => {
                if Some(uid) == self.store.me_id() {
                    self.leave_voice();
                } else {
                    self.mod_send(Op::Quiet("disconnect them"), Method::PATCH, member, Some(json!({ "channel_id": null })), "");
                }
            }
            Pick::Timeout => self.moderation.dialog = Some(Dialog::Timeout { guild: g, user, secs: 60, reason: String::new() }),
            Pick::RemoveTimeout => {
                let name = user.display_name().to_string();
                let op = Op::Timeout { guild: g, user: uid, until: None, name };
                self.mod_send(op, Method::PATCH, member, Some(json!({ "communication_disabled_until": null })), "");
            }
            Pick::RemoveFromThread(ch) => self.remove_thread_member(ch, uid),
            Pick::Kick => self.moderation.dialog = Some(Dialog::Kick { guild: g, user, reason: String::new() }),
            Pick::Ban => self.moderation.dialog = Some(Dialog::Ban { guild: g, user, reason: None, other: String::new(), history: 3600, history_open: false, error: false }),
            Pick::CopyId => self.ctx.copy_text(uid.to_string()),
            Pick::ModView => self.open_mod_view(g, user),
            Pick::Transfer => self.moderation.dialog = Some(Dialog::Transfer { guild: g, user, ack: false }),
        }
    }

    // ---- the dialogs ---------------------------------------------------------------------

    fn mod_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.moderation.dialog.take() else { return };
        let t = self.theme.clone();
        // Escape is the dialog's while one is up (Server Settings would close too).
        let mut close = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        // What the action button sends: (op, method, path, body, audit-log reason).
        let mut send: Option<(Op, Method, String, Option<Value>, String)> = None;
        let mut recount: Option<(Id, u32)> = None;
        // Transfer Ownership: start it, send it (code, verification), or email the code again.
        let mut transfer_start: Option<(Id, User)> = None;
        let mut transfer_send: Option<(Id, User, Option<String>, Option<(String, String, String)>)> = None;
        let mut transfer_resend: Option<(Id, User)> = None;
        let busy = self.mod_transfer_busy();
        match &mut dialog {
            Dialog::Nickname { guild, user, nick } => {
                let (g, uid) = (*guild, user.id);
                let mut enter = false;
                let a = modal(ctx, &t, "Change Nickname", ("Save", Btn::Primary, true), |ui| {
                    label(ui, &t, "Nickname");
                    let r = text_box(ui, &t, egui::Id::new(("mod_nick", uid.0)), nick, user.display_name(), 1, 32);
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.add_space(8.0);
                    let reset = ui.add(Label::new(RichText::new(tr("Reset Nickname")).size(14.0).color(t.text_link)).sense(Sense::click()));
                    if reset.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        nick.clear();
                    }
                });
                close |= a.cancel;
                if a.go || enter {
                    let n = nick.trim();
                    let value = if n.is_empty() { Value::Null } else { json!(n) };
                    // Yours goes through @me (Change Nickname); others' need Manage Nicknames.
                    let who = if Some(uid) == self.store.me_id() { "@me".to_string() } else { uid.to_string() };
                    send = Some((Op::Nick { guild: g, user: uid }, Method::PATCH, format!("/guilds/{g}/members/{who}"), Some(json!({ "nick": value })), String::new()));
                }
            }
            Dialog::Timeout { guild, user, secs, reason } => {
                let (g, uid) = (*guild, user.id);
                let name = user.display_name().to_string();
                let a = modal(ctx, &t, &trf("Timeout {name}", &[("name", &name)]), ("Timeout", Btn::Critical, true), |ui| {
                    let text = tr("Members in timeout can't send messages, react or join voice and Stage channels until it ends.");
                    ui.add(Label::new(RichText::new(text).size(15.0).color(t.text_normal)).wrap());
                    ui.add_space(20.0);
                    label(ui, &t, "Duration");
                    if let Some(s) = pills(ui, &t, &TIMEOUTS, *secs) {
                        *secs = s;
                    }
                    ui.add_space(20.0);
                    label(ui, &t, "Reason");
                    text_box(ui, &t, egui::Id::new(("mod_timeout_reason", uid.0)), reason, "", 3, 512);
                });
                close |= a.cancel;
                if a.go {
                    let until = now_unix() + *secs;
                    let iso = chrono::DateTime::from_timestamp(until, 0).map(|d| d.to_rfc3339()).unwrap_or_default();
                    let op = Op::Timeout { guild: g, user: uid, until: Some(until), name };
                    send = Some((op, Method::PATCH, format!("/guilds/{g}/members/{uid}"), Some(json!({ "communication_disabled_until": iso })), reason.clone()));
                }
            }
            Dialog::Kick { guild, user, reason } => {
                let (g, uid) = (*guild, user.id);
                let name = user.display_name().to_string();
                let a = modal(ctx, &t, &trf("Kick {name} from Server", &[("name", &name)]), ("Kick", Btn::Critical, true), |ui| {
                    let text = trf("Are you sure you want to kick {name} from the server? They will be able to re-join again with a new invite.", &[("name", &name)]);
                    ui.add(Label::new(RichText::new(text).size(15.0).color(t.text_normal)).wrap());
                    ui.add_space(20.0);
                    label(ui, &t, "Reason for Kick");
                    text_box(ui, &t, egui::Id::new(("mod_kick_reason", uid.0)), reason, "", 3, 512);
                });
                close |= a.cancel;
                if a.go {
                    send = Some((Op::Kick { guild: g, user: uid, name }, Method::DELETE, format!("/guilds/{g}/members/{uid}"), None, reason.clone()));
                }
            }
            Dialog::Ban { guild, user, reason, other, history, history_open, error } => {
                let (g, uid) = (*guild, user.id);
                let mut field: Option<Rect> = None;
                let a = modal(ctx, &t, &trf("Ban @{name}?", &[("name", &user.username)]), ("Ban", Btn::Critical, true), |ui| {
                    label(ui, &t, "Reason for Ban");
                    for (i, text) in BAN_REASONS.iter().enumerate() {
                        if radio_row(ui, &t, text, *reason == Some(i)) {
                            *reason = Some(i);
                            *error = false;
                        }
                    }
                    // "Other": in your own words.
                    if *reason == Some(BAN_REASONS.len() - 1) {
                        ui.add_space(8.0);
                        if text_box(ui, &t, egui::Id::new(("mod_ban_reason", uid.0)), other, "", 3, 512).changed() {
                            *error = false;
                        }
                    }
                    if *error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(tr("Ban reason must be provided")).size(13.0).color(t.danger));
                    }
                    ui.add_space(20.0);
                    label(ui, &t, "Delete Message History");
                    // Discord's select: the choice and a chevron; its list opens below.
                    let current = BAN_HISTORY.iter().find(|(s, _)| s == history).map_or("", |(_, l)| *l);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
                    ui.painter().rect(r, 8.0, t.input_bg, Stroke::new(1.0_f32, if *history_open { t.text_link } else { overlay(0.2) }));
                    ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, tr(current), FontId::proportional(15.0), t.text_normal);
                    let chevron = if *history_open { super::voice_menu::CHEVRON_UP } else { icon::CHEVRON_DOWN };
                    ui.painter().text(pos2(r.right() - 16.0, r.center().y), Align2::CENTER_CENTER, chevron, icon_font(12.0), t.interactive_normal);
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        *history_open = !*history_open;
                    }
                    field = Some(r);
                });
                // The open select's list, over the dialog.
                if let (Some(field), true) = (field, *history_open) {
                    let list = egui::Area::new(egui::Id::new("mod_ban_history")).order(Order::Tooltip).fixed_pos(field.left_bottom() + vec2(0.0, 4.0)).constrain(true).show(ctx, |ui| {
                        super::ctx_menu_frame(&t).show(ui, |ui| {
                            ui.set_width(field.width() - 16.0);
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            for (s, text) in BAN_HISTORY {
                                if super::ctx_row(ui, &t, None, text, (s == *history).then_some(icon::CHECK), false, true).clicked() {
                                    *history = s;
                                    *history_open = false;
                                }
                            }
                        });
                    });
                    ctx.move_to_top(list.response.layer_id);
                    if ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !list.response.rect.contains(p) && !field.contains(p))) {
                        *history_open = false;
                    }
                }
                close |= a.cancel;
                if a.go {
                    let why = match *reason {
                        Some(i) if i + 1 < BAN_REASONS.len() => Some(BAN_REASONS[i].to_string()),
                        Some(_) => Some(other.trim().to_string()).filter(|s| !s.is_empty()),
                        None => None,
                    };
                    match why {
                        Some(why) => {
                            let op = Op::Ban { guild: g, user: uid, name: user.display_name().to_string() };
                            send = Some((op, Method::PUT, format!("/guilds/{g}/bans/{uid}"), Some(json!({ "delete_message_seconds": *history })), why));
                        }
                        None => *error = true,
                    }
                }
            }
            Dialog::Prune { guild, days, count } => {
                let g = *guild;
                let n = match count {
                    Some(Ok(n)) => Some(*n),
                    _ => None,
                };
                let a = modal(ctx, &t, "Prune Members", ("Prune", Btn::Critical, n.is_some_and(|n| n > 0)), |ui| {
                    label(ui, &t, "Last seen");
                    let choices = PRUNE_DAYS.map(|d| (d, if d == 1 { "1 day" } else if d == 7 { "7 days" } else { "30 days" }));
                    if let Some(d) = pills(ui, &t, &choices, *days) {
                        *days = d;
                        *count = None;
                        recount = Some((g, d));
                    }
                    ui.add_space(20.0);
                    let text = match count {
                        None => tr("Counting members…").to_string(),
                        Some(Err(e)) => trf("Couldn't count them: {e}", &[("e", &*e)]),
                        Some(Ok(n)) => trf(
                            match (*n == 1, *days == 1) {
                                (true, true) => "{n} member not seen for {days} day and without a role will be kicked. They can join again with a new invite.",
                                (true, false) => "{n} member not seen for {days} days and without a role will be kicked. They can join again with a new invite.",
                                (false, true) => "{n} members not seen for {days} day and without a role will be kicked. They can join again with a new invite.",
                                (false, false) => "{n} members not seen for {days} days and without a role will be kicked. They can join again with a new invite.",
                            },
                            &[("n", &*n), ("days", &*days)],
                        ),
                    };
                    ui.add(Label::new(RichText::new(text).size(15.0).color(t.text_normal)).wrap());
                });
                close |= a.cancel;
                if let (true, Some(n)) = (a.go, n) {
                    let body = json!({ "days": *days, "compute_prune_count": false, "include_roles": [] });
                    send = Some((Op::Prune { guild: g, count: n }, Method::POST, format!("/guilds/{g}/prune"), Some(body), String::new()));
                }
            }
            Dialog::Transfer { guild, user, ack } => match self.store.guilds.get(guild) {
                None => close = true,
                Some(gs) => {
                    let g = *guild;
                    let name = gs.guild.name.clone();
                    let icon_url = gs.guild.icon_url(32);
                    // Discord: Partnered and Verified servers go through support (the box stays off).
                    let programme = gs.guild.has_feature("VERIFIED") || gs.guild.has_feature("PARTNERED");
                    let monetized = gs.guild.has_feature("CREATOR_MONETIZABLE") || gs.guild.has_feature("CREATOR_MONETIZABLE_PROVISIONAL");
                    let nick = self.store.nick_in(Some(g), None, user.id);
                    let me = self.store.me.clone();
                    let tag = super::mentions::user_tag(user);
                    let a = modal(ctx, &t, "Transfer Ownership", ("Transfer Ownership", Btn::Critical, *ack && !programme), |ui| {
                        transfer_sentence(ui, &t, &name, icon_url, &tag, nick.as_deref());
                        ui.add_space(16.0);
                        // Your avatar and theirs, side by side, an arrow between.
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 80.0), Sense::hover());
                        let from = Rect::from_center_size(pos2(r.center().x - 64.0, r.center().y), vec2(80.0, 80.0));
                        let to = Rect::from_center_size(pos2(r.center().x + 64.0, r.center().y), vec2(80.0, 80.0));
                        if let Some(me) = &me {
                            super::paint_avatar(ui, from, Some(me.avatar_or_default(160)), me.display_name());
                        }
                        super::paint_avatar(ui, to, Some(user.avatar_or_default(160)), user.display_name());
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::ARROW_RIGHT, icon_font(20.0), t.interactive_normal);
                        ui.add_space(16.0);
                        if monetized {
                            transfer_notice(ui, &t, false, "You are transferring a server with Server Monetization enabled. Please also read our {link}.", "Support Article", MONETIZED_TRANSFER_ARTICLE);
                            ui.add_space(16.0);
                        }
                        if acknowledge_row(ui, &t, &tag, *ack, !programme) {
                            *ack = !*ack;
                        }
                        if programme {
                            ui.add_space(16.0);
                            let url = format!("https://support.discord.com/hc/{}/requests/new?ticket_form_id=360000168511", crate::i18n::locale().to_lowercase());
                            transfer_notice(ui, &t, true, "Partnered or Verified servers must reach out to the {link} for ownership transfer requests. However, our Partner and Verified Server Programs are currently paused and not able to handle any requests.", "Community team", &url);
                        }
                    });
                    close |= a.cancel;
                    if a.go {
                        // Discord closes this dialog as the request goes.
                        transfer_start = Some((g, user.clone()));
                        close = true;
                    }
                }
            },
            Dialog::TransferCode { guild, user, code, error } => {
                let (g, uid) = (*guild, user.id);
                let mut enter = false;
                let mut resend = false;
                let a = modal(ctx, &t, "Transfer Ownership", ("Transfer Ownership", Btn::Critical, !busy), |ui| {
                    let text = tr("Check your email: we sent you a verification code. Enter it here to verify you’re really you.");
                    ui.add(Label::new(RichText::new(text).size(15.0).color(t.text_normal)).wrap());
                    ui.add_space(20.0);
                    label(ui, &t, "Verification Code");
                    let r = text_box(ui, &t, egui::Id::new(("mod_transfer_code", uid.0)), code, "", 1, 64);
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if let Some(e) = error.as_deref() {
                        ui.add_space(6.0);
                        ui.add(Label::new(RichText::new(e).size(13.0).color(t.danger)).wrap());
                    }
                    ui.add_space(8.0);
                    let link = ui.add(Label::new(RichText::new(tr("Didn’t receive a code or it expired? Resend it.")).size(14.0).color(t.text_link)).sense(Sense::click()));
                    resend = link.on_hover_cursor(CursorIcon::PointingHand).clicked();
                });
                // Discord's Cancel waits while the code is being checked.
                close = (close || a.cancel) && !busy;
                if (a.go || enter) && !busy {
                    *error = None;
                    transfer_send = Some((g, user.clone(), Some(code.trim().to_string()), None));
                }
                if resend && !busy {
                    transfer_resend = Some((g, user.clone()));
                }
            }
            Dialog::TransferMfa { guild, user, code, ticket, methods, kind, typed, error } => {
                let (g, uid) = (*guild, user.id);
                let mut enter = false;
                let a = modal(ctx, &t, "Verify it's you", ("Confirm", Btn::Primary, !busy && !typed.trim().is_empty()), |ui| {
                    if methods.len() > 1 {
                        for m in methods.iter() {
                            let title = match m.as_str() {
                                "totp" => "Authenticator app code",
                                "backup" => "Backup code",
                                _ => "Password",
                            };
                            if radio_row(ui, &t, title, kind == m) && kind != m {
                                *kind = m.clone();
                                typed.clear();
                            }
                        }
                        ui.add_space(12.0);
                    }
                    let (title, secret) = match kind.as_str() {
                        "totp" => ("6-DIGIT CODE FROM YOUR AUTHENTICATOR APP", false),
                        "backup" => ("8-DIGIT BACKUP CODE", false),
                        _ => ("PASSWORD", true),
                    };
                    label(ui, &t, title);
                    let r = secret_box(ui, &t, egui::Id::new(("mod_transfer_mfa", uid.0)), typed, secret);
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if let Some(e) = error.as_deref() {
                        ui.add_space(6.0);
                        ui.add(Label::new(RichText::new(e).size(13.0).color(t.danger)).wrap());
                    }
                });
                close = (close || a.cancel) && !busy;
                if (a.go || enter) && !busy && !typed.trim().is_empty() {
                    *error = None;
                    let answer = super::settings::mfa_answer(kind, typed);
                    transfer_send = Some((g, user.clone(), code.clone(), Some((ticket.clone(), kind.clone(), answer))));
                }
            }
        }
        if let Some((g, user)) = transfer_start {
            self.mod_transfer(g, user);
        }
        if let Some((g, user, code, mfa)) = transfer_send {
            self.mod_transfer_send(g, user, code, mfa);
        }
        if let Some((g, user)) = transfer_resend {
            self.mod_send_verified(Op::TransferCode { guild: g, user, resend: true }, Method::PUT, format!("/guilds/{g}/pincode"), None, None);
        }
        if let Some((g, days)) = recount {
            self.mod_send(Op::PruneCount { guild: g, days }, Method::GET, format!("/guilds/{g}/prune?days={days}"), None, "");
        }
        if let Some((op, method, path, body, reason)) = send {
            self.mod_send(op, method, path, body, &reason);
            close = true;
        }
        if !close {
            self.moderation.dialog = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Move To" and dragging offer the other voice and stage channels you can
    /// view and connect to, in sidebar order, and only with Move Members.
    #[test]
    fn move_targets_follow_your_permissions() {
        const CONNECT: u64 = 1 << 20;
        let mut store = Store::default();
        store.me = Some(User { id: Id(1), ..Default::default() });
        let everyone = (permissions::VIEW_CHANNEL | CONNECT).to_string();
        let deny = |bit: u64| json!([{ "id": "500", "type": 0, "allow": "0", "deny": bit.to_string() }]);
        let gid = store
            .upsert_guild(&json!({
                "id": "500", "name": "Server",
                "roles": [
                    { "id": "500", "name": "@everyone", "permissions": everyone, "position": 0 },
                    { "id": "600", "name": "Mods", "permissions": permissions::MOVE_MEMBERS.to_string(), "position": 1 },
                ],
                "channels": [
                    { "id": "5", "type": 4, "name": "Rooms", "position": 0 },
                    { "id": "14", "type": 13, "name": "stage", "position": 5, "parent_id": "5" },
                    { "id": "10", "type": 2, "name": "lounge", "position": 0 },
                    { "id": "11", "type": 2, "name": "hidden", "position": 1, "permission_overwrites": deny(permissions::VIEW_CHANNEL) },
                    { "id": "12", "type": 2, "name": "locked", "position": 2, "permission_overwrites": deny(CONNECT) },
                    { "id": "13", "type": 0, "name": "general", "position": 0 },
                    { "id": "15", "type": 2, "name": "no-moving", "position": 3, "permission_overwrites": deny(permissions::MOVE_MEMBERS) },
                    { "id": "16", "type": 2, "name": "games", "position": 4 },
                ],
            }))
            .unwrap();
        store.my_roles.insert(gid, vec![]);
        assert!(move_targets(&store, Id(10)).is_empty(), "without Move Members");
        store.my_roles.insert(gid, vec![Id(600)]);
        assert_eq!(move_targets(&store, Id(10)), [Id(16), Id(14)]);
        assert_eq!(move_targets(&store, Id(16)), [Id(10), Id(14)]);
        assert!(move_targets(&store, Id(15)).is_empty(), "no Move Members where they are");
    }
}
