//! Keyboard shortcuts: RustCord's list of them (User Settings → Keybinds and
//! Discord's "Keyboard Combos" dialog, Ctrl + / or ⌘ / on macOS) and the
//! app-wide keys themselves. Ctrl on Windows and Linux is ⌘ on macOS.

use crate::app::{RustCord, Screen, FAVORITES};
use crate::style::{bold_font, overlay, Theme};
use discord::model::{channel_kind, Id};
use eframe::egui::{
    self, load::Bytes, pos2, vec2, Align2, Color32, CursorIcon, FontId, ImageSource, Key, Modifiers, Order, Rect, Rounding, Sense, Stroke, Ui,
};
use std::collections::HashSet;
use std::time::{Duration, Instant};

pub const MAC: bool = cfg!(target_os = "macos");

/// One key of a combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyToken {
    /// Ctrl, or ⌘ on macOS (Discord's "mod").
    Mod,
    Alt,
    Shift,
    Enter,
    Esc,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Text(&'static str),
}
use KeyToken as K;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platforms {
    All,
    Mac,
    NotMac,
}

pub struct Shortcut {
    pub label: &'static str,
    /// Each combination on its own line (back, then forward).
    pub combos: &'static [&'static [KeyToken]],
    on: Platforms,
}

const fn all(label: &'static str, combos: &'static [&'static [KeyToken]]) -> Shortcut {
    Shortcut { label, combos, on: Platforms::All }
}

const fn mac(label: &'static str, combos: &'static [&'static [KeyToken]]) -> Shortcut {
    Shortcut { label, combos, on: Platforms::Mac }
}

const fn not_mac(label: &'static str, combos: &'static [&'static [KeyToken]]) -> Shortcut {
    Shortcut { label, combos, on: Platforms::NotMac }
}

/// What RustCord answers to, in Discord's groups and, where Discord has the
/// same shortcut, with its wording.
const GROUPS: &[(&str, &[Shortcut])] = &[
    // Discord's: the keys of a message focused with the keyboard (Tab in
    // the message box, then ↑).
    (
        "Messages",
        &[
            all("Edit Message", &[&[K::Text("E")]]),
            all("Delete Message", &[&[K::Text("BACKSPACE")]]),
            all("Pin Message", &[&[K::Text("P")]]),
            all("Add Reaction", &[&[K::Text("+")]]),
            all("Reply", &[&[K::Text("R")]]),
            all("Forward Message", &[&[K::Text("F")]]),
            all("Speak Message", &[&[K::Text("S")]]),
            all("Copy Text", &[&[K::Mod, K::Text("C")]]),
            all("Mark Unread", &[&[K::Alt, K::Enter], &[K::Alt, K::Text("CLICK")]]),
            all("Focus text area", &[&[K::Esc]]),
        ],
    ),
    (
        "Navigation",
        &[
            not_mac("Navigate between servers", &[&[K::Mod, K::Alt, K::Up], &[K::Mod, K::Alt, K::Down]]),
            not_mac("Navigate between channels", &[&[K::Alt, K::Up], &[K::Alt, K::Down]]),
            not_mac("Navigate forward and backward in page history", &[&[K::Alt, K::Left], &[K::Alt, K::Right]]),
            mac("Navigate forward and backward in page history", &[&[K::Mod, K::Text("[")], &[K::Mod, K::Text("]")]]),
            not_mac("Navigate between unread channels", &[&[K::Alt, K::Shift, K::Up], &[K::Alt, K::Shift, K::Down]]),
            not_mac(
                "Navigate between unread channels with mentions",
                &[&[K::Mod, K::Shift, K::Alt, K::Up], &[K::Mod, K::Shift, K::Alt, K::Down]],
            ),
            all("Navigate to current call", &[&[K::Mod, K::Shift, K::Alt, K::Text("V")]]),
            all("Toggle between last server and DMs", &[&[K::Mod, K::Alt, K::Right]]),
            all("Toggle QuickSwitcher", &[&[K::Mod, K::Text("K")]]),
            all("Create or join a server", &[&[K::Mod, K::Shift, K::Text("N")]]),
        ],
    ),
    (
        "Voice and Video",
        &[
            all("Toggle mute", &[&[K::Mod, K::Shift, K::Text("M")]]),
            all("Toggle deafen", &[&[K::Mod, K::Shift, K::Text("D")]]),
            all("Answer incoming call", &[&[K::Mod, K::Enter]]),
            all("Decline incoming call", &[&[K::Esc]]),
            all("Toggle soundboard", &[&[K::Mod, K::Shift, K::Text("B")]]),
        ],
    ),
    (
        "Chat",
        &[
            all("Send message", &[&[K::Enter]]),
            all("New line", &[&[K::Shift, K::Enter]]),
            all("Mark channel as read or cancel a reply", &[&[K::Esc]]),
            all("Mark server read", &[&[K::Shift, K::Esc]]),
            all("Toggle pins popout", &[&[K::Mod, K::Text("P")]]),
            all("Toggle inbox popout", &[&[K::Mod, K::Text("I")]]),
            all("Mark top inbox channel read", &[&[K::Mod, K::Shift, K::Text("E")]]),
            all("Toggle channel member list or voice text chat", &[&[K::Mod, K::Text("U")]]),
            all("Toggle emoji picker", &[&[K::Mod, K::Text("E")]]),
            all("Toggle GIF picker", &[&[K::Mod, K::Text("G")]]),
            all("Toggle sticker picker", &[&[K::Mod, K::Text("S")]]),
            all("Scroll chat up or down", &[&[K::Text("PAGE UP")], &[K::Text("PAGE DOWN")]]),
            all("Jump to oldest unread message", &[&[K::Shift, K::Text("PAGE UP")]]),
            all("Upload a file", &[&[K::Mod, K::Shift, K::Text("U")]]),
            all("Copy channel link", &[&[K::Mod, K::Shift, K::Text("L")]]),
            all("Pick from a mention, emoji or command list", &[&[K::Tab]]),
            all("Move in a mention, emoji or command list", &[&[K::Up], &[K::Down]]),
            all("Edit your last message (empty box)", &[&[K::Up]]),
            all("Save an edit", &[&[K::Enter]]),
            all("Cancel an edit", &[&[K::Esc]]),
            all("Select messages (MessageSelect plugin)", &[&[K::Mod, K::Shift, K::Text("CLICK")]]),
            all("Copy the selected messages", &[&[K::Mod, K::Text("C")]]),
        ],
    ),
    (
        "Miscellaneous",
        &[
            all("Get help", &[&[K::Mod, K::Shift, K::Text("H")], &[K::Text("F1")]]),
            all("Search", &[&[K::Mod, K::Text("F")]]),
            all("Open User Settings", &[&[K::Mod, K::Text(",")]]),
            all("Zoom in or out", &[&[K::Mod, K::Text("+")], &[K::Mod, K::Text("-")]]),
            all("Reset zoom", &[&[K::Mod, K::Text("0")]]),
            all("Reload QuizCord", &[&[K::Mod, K::Text("R")]]),
            all("Close a window or menu", &[&[K::Esc]]),
            mac("Close the window", &[&[K::Mod, K::Text("W")]]),
        ],
    ),
];

/// The line under a group's heading: Discord's for its message keys.
pub fn group_note(name: &str) -> Option<&'static str> {
    (name == "Messages").then_some("These shortcuts work when focused on a message.")
}

/// The groups as this platform has them.
pub fn groups(mac: bool) -> impl Iterator<Item = (&'static str, Vec<&'static Shortcut>)> {
    GROUPS
        .iter()
        .map(move |(name, list)| {
            let shown = list.iter().filter(|s| match s.on {
                Platforms::All => true,
                Platforms::Mac => mac,
                Platforms::NotMac => !mac,
            });
            (*name, shown.collect::<Vec<_>>())
        })
        .filter(|(_, list)| !list.is_empty())
}

/// A key's text, as Discord's key combos write it (upper case; macOS gets its
/// symbols).
pub fn key_text(k: KeyToken, mac: bool) -> &'static str {
    match (k, mac) {
        (K::Mod, false) => "CTRL",
        (K::Mod, true) => "⌘",
        (K::Alt, false) => "ALT",
        (K::Alt, true) => "⌥",
        (K::Shift, false) => "SHIFT",
        (K::Shift, true) => "⇧",
        (K::Enter, false) => "ENTER",
        (K::Enter, true) => "⏎",
        (K::Esc, _) => "ESC",
        (K::Tab, _) => "TAB",
        (K::Up, false) => "↑",
        (K::Up, true) => "▲",
        (K::Down, false) => "↓",
        (K::Down, true) => "▼",
        (K::Left, false) => "←",
        (K::Left, true) => "◀",
        (K::Right, false) => "→",
        (K::Right, true) => "▶",
        (K::Text(s), _) => s,
    }
}

/// A combination written inline: "Ctrl+/" (macOS: "⌘/").
pub fn hint(combo: &[KeyToken], mac: bool) -> String {
    let word = |k: KeyToken| match (k, mac) {
        (K::Mod, false) => "Ctrl",
        (K::Alt, false) => "Alt",
        (K::Shift, false) => "Shift",
        (K::Enter, false) => "Enter",
        (K::Esc, _) => "Esc",
        (K::Tab, _) => "Tab",
        _ => key_text(k, mac),
    };
    combo.iter().map(|&k| word(k)).collect::<Vec<_>>().join(if mac { "" } else { "+" })
}

/// The combination that opens and closes the Keyboard Combos dialog.
pub const COMBOS_TOGGLE: &[KeyToken] = &[K::Mod, K::Text("/")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Reload,
    QuickSwitcher,
    Settings,
    Combos,
    Search,
    Back,
    Forward,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Mute,
    Deafen,
    CloseWindow,
    /// Discord's Ctrl + Alt + ↑ / ↓: the server above / below (`true`: below).
    Server(bool),
    /// Alt + ↑ / ↓: the channel above / below.
    Channel(bool),
    /// Alt + Shift + ↑ / ↓: the next unread channel up / down.
    Unread(bool),
    /// Ctrl + Shift + Alt + ↑ / ↓: the next channel that mentions you.
    Mention(bool),
    /// Page Up / Page Down: the chat a page up / down (`true`: down).
    Page(bool),
    /// Shift + Esc: the open server read.
    MarkServerRead,
    /// Ctrl + P: the pins popout.
    Pins,
    /// Ctrl + U: the member list (a DM's profile panel).
    Members,
    /// Ctrl + E / G / S: the expression picker on that tab.
    Expression(crate::features::ExpressionTab),
    /// Shift + Page Up: the oldest message you haven't read.
    OldestUnread,
    /// Ctrl + Shift + U: the file dialog for an upload.
    Upload,
    /// Ctrl + Shift + L: the channel's link on the clipboard.
    CopyChannelLink,
    /// Ctrl + Shift + N: Discord's Create a Server dialog.
    CreateServer,
    /// Ctrl + Shift + B: the soundboard (in a call).
    Soundboard,
    /// Ctrl + Enter: the ringing call answered.
    AnswerCall,
    /// Ctrl + Shift + Alt + V: the call you're in.
    CurrentCall,
    /// Ctrl + Alt + →: the last server you were in, or Home from a server.
    LastServer,
    /// Ctrl + Shift + H or F1: Discord's help center.
    Help,
}

impl Action {
    /// Zoom and closing the window also work before you're signed in.
    const fn signed_in_only(self) -> bool {
        !matches!(self, Self::ZoomIn | Self::ZoomOut | Self::ZoomReset | Self::CloseWindow)
    }

    /// Holding the keys repeats it.
    const fn repeats(self) -> bool {
        matches!(self, Self::ZoomIn | Self::ZoomOut | Self::Page(_))
    }

    /// Only for the chat on screen: with a dialog, menu or list up, the key
    /// is left to it.
    const fn chat_only(self) -> bool {
        matches!(
            self,
            Self::Page(_) | Self::MarkServerRead | Self::Pins | Self::Members | Self::Expression(_) | Self::OldestUnread | Self::Upload | Self::CopyChannelLink
        )
    }
}

/// The app-wide action for a key press, if any. Never with Alt held (except
/// Discord's Alt + arrow keys off macOS), so AltGr letters still type and the
/// text box keeps Ctrl's text-editing keys on macOS.
pub(crate) fn action(key: Key, m: Modifiers, mac: bool) -> Option<Action> {
    // Discord's servers, channels, unread channels and channels with
    // mentions: ↑ / ↓ with Alt and Ctrl / Shift. (AltGr, Ctrl + Alt here,
    // types nothing with the arrows, so these stay safe.)
    if !mac && m.alt && matches!(key, Key::ArrowUp | Key::ArrowDown) {
        let down = key == Key::ArrowDown;
        return Some(match (m.ctrl, m.shift) {
            (true, false) => Action::Server(down),
            (false, false) => Action::Channel(down),
            (false, true) => Action::Unread(down),
            (true, true) => Action::Mention(down),
        });
    }
    // Ctrl + Alt + → and Ctrl + Shift + Alt + V (with AltGr, Ctrl + Alt here,
    // these type nothing).
    if m.alt && m.command {
        return match key {
            Key::ArrowRight if !m.shift => Some(Action::LastServer),
            Key::V if m.shift => Some(Action::CurrentCall),
            _ => None,
        };
    }
    if !mac && m.alt && !m.ctrl && !m.shift {
        return match key {
            Key::ArrowLeft => Some(Action::Back),
            Key::ArrowRight => Some(Action::Forward),
            _ => None,
        };
    }
    // Discord's chat keys: Page Up / Page Down, and Shift + Esc.
    match key {
        Key::PageUp | Key::PageDown if m.is_none() => return Some(Action::Page(key == Key::PageDown)),
        Key::PageUp if m.shift_only() => return Some(Action::OldestUnread),
        Key::F1 if m.is_none() => return Some(Action::Help),
        Key::Escape if m.shift && !m.alt && !m.command && !m.ctrl => return Some(Action::MarkServerRead),
        _ => {}
    }
    if !m.command || m.alt {
        return None;
    }
    let plain = !m.shift;
    Some(match key {
        Key::R => Action::Reload,
        Key::K if plain => Action::QuickSwitcher,
        Key::Comma if plain => Action::Settings,
        Key::Slash | Key::Questionmark => Action::Combos,
        Key::F if plain => Action::Search,
        Key::OpenBracket if mac && plain => Action::Back,
        Key::CloseBracket if mac && plain => Action::Forward,
        Key::Plus | Key::Equals => Action::ZoomIn,
        Key::Minus => Action::ZoomOut,
        Key::Num0 => Action::ZoomReset,
        Key::M if m.shift => Action::Mute,
        Key::D if m.shift => Action::Deafen,
        Key::P if plain => Action::Pins,
        Key::U if plain => Action::Members,
        Key::U => Action::Upload,
        Key::E if plain => Action::Expression(crate::features::ExpressionTab::Emoji),
        Key::G if plain => Action::Expression(crate::features::ExpressionTab::Gifs),
        Key::S if plain => Action::Expression(crate::features::ExpressionTab::Stickers),
        Key::L if m.shift => Action::CopyChannelLink,
        Key::N if m.shift => Action::CreateServer,
        Key::B if m.shift => Action::Soundboard,
        Key::H if m.shift => Action::Help,
        Key::Enter if plain => Action::AnswerCall,
        Key::W if mac && plain => Action::CloseWindow,
        _ => return None,
    })
}

/// The next of Discord's zoom levels up or down from `current` (the sign of
/// `delta`), within Settings → Appearance's 50–200%.
pub fn zoom_step(current: f32, delta: f32) -> f32 {
    // Discord's zoom levels (its Zoom Level slider's marks), not 10 % steps.
    const LEVELS: [f32; 11] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
    if delta > 0.0 {
        LEVELS.into_iter().find(|z| *z > current + 0.001).unwrap_or(2.0)
    } else {
        LEVELS.into_iter().rev().find(|z| *z < current - 0.001).unwrap_or(0.5)
    }
}

/// A keyboard zoom goes to prefs.json once the keys have rested this long
/// (held keys repeat).
const ZOOM_SAVE_DELAY: Duration = Duration::from_millis(500);

const COMBOS_DIM: &str = "keyboard_combos_dim";

/// Whether a dialog other than Keyboard Combos is up. Every RustCord dialog
/// dims the whole window with a layer of its own, so its covering layer
/// (as of the last frame) is enough: no list of dialogs to keep up to date.
pub(super) fn other_dialog_up(ctx: &egui::Context) -> bool {
    let screen = ctx.screen_rect().shrink(1.0);
    let combos_dim = egui::Id::new(COMBOS_DIM);
    ctx.memory(|m| {
        m.layer_ids().any(|l| {
            matches!(l.order, Order::Foreground | Order::Tooltip)
                && l.id != combos_dim
                && m.areas().visible_last_frame(&l)
                && m.area_rect(l.id).is_some_and(|r| r.contains_rect(screen))
        })
    })
}

/// The dance arrows' keys, left to right.
const ARROW_KEYS: [Key; 4] = [Key::ArrowLeft, Key::ArrowDown, Key::ArrowUp, Key::ArrowRight];

impl RustCord {
    /// The channels the navigation keys step through in a place (a server,
    /// the Favourites server, or Home's DMs), top to bottom as its list shows
    /// them: text channels and joined threads, a folded category's only while
    /// unread or open. The open channel counts whatever its kind.
    fn nav_channels(&self, place: Option<Id>) -> Vec<Id> {
        use crate::store::ChannelRow;
        let open = |id: Id| Some(id) == self.current_channel;
        let text = |id: Id| open(id) || self.store.channels.get(&id).is_some_and(|c| channel_kind::is_text(c.kind));
        let shown = |id: Id, category: Option<Id>| {
            !category.is_some_and(|p| self.collapsed.contains(&p)) || open(id) || self.store.is_unread(id) || self.store.mentions(id) > 0
        };
        match place {
            None => self.store.dm_list(),
            Some(FAVORITES) => self.store.favorite_channels().into_iter().filter(|f| !f.category && text(f.id)).map(|f| f.id).collect(),
            Some(g) => self
                .store
                .channel_rows(g)
                .into_iter()
                .filter_map(|r| match r {
                    ChannelRow::Channel { id, parent, .. } => (text(id) && self.store.can_open_unasked(id) && shown(id, parent)).then_some(id),
                    ChannelRow::Thread { id, category, .. } => shown(id, category).then_some(id),
                    ChannelRow::Category { .. } | ChannelRow::Pinned => None,
                })
                .collect(),
        }
    }

    /// Whether Home's Friends page is what's open.
    fn on_friends(&self) -> bool {
        self.current_guild.is_none() && self.current_channel.is_none() && !self.requests_open && self.store_page.is_none()
    }

    /// Opens a channel of `place` for the navigation keys, or Home's Friends
    /// page (`None`).
    fn nav_to(&mut self, place: Option<Id>, channel: Option<Id>) {
        self.guild_pages.open = None;
        self.current_guild = place;
        self.select_channel(channel);
        if channel.is_none() {
            self.friends_open = true;
            self.requests_open = false;
            self.store_page = None;
            // Home (and the next start) comes back to Friends, as in Discord.
            self.last_channel.remove(&None);
        }
    }

    /// Discord's Alt + ↑ / ↓: the channel above or below the open one, round
    /// the list (Home's starts with Friends, then your DMs).
    fn step_channel(&mut self, down: bool) {
        let place = self.current_guild;
        let mut list: Vec<Option<Id>> = Vec::new();
        if place.is_none() {
            list.push(None);
        }
        list.extend(self.nav_channels(place).into_iter().map(Some));
        let n = list.len();
        if n == 0 {
            return;
        }
        let at = if self.on_friends() { Some(0) } else { self.current_channel.and_then(|c| list.iter().position(|x| *x == Some(c))) };
        let next = match (at, down) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        if at != Some(next) {
            self.nav_to(place, list[next]);
        }
    }

    /// The servers as the rail shows them: the ones in no folder on top,
    /// then each folder's.
    fn rail_guilds(&self) -> Vec<Id> {
        let in_folders: Vec<Id> = self.store.folders.iter().flat_map(|f| f.guild_ids.iter().copied()).filter(|g| self.store.guilds.contains_key(g)).collect();
        let placed: HashSet<Id> = in_folders.iter().copied().collect();
        let mut order: Vec<Id> = self.store.guild_order.iter().copied().filter(|g| !placed.contains(g)).collect();
        order.extend(in_folders);
        order
    }

    /// The rail's places top to bottom: Home (`None`), the Favourites server
    /// if it shows, then the servers.
    fn rail_places(&self) -> Vec<Option<Id>> {
        let mut places = vec![None];
        if self.store.has_favorites_server() {
            places.push(Some(FAVORITES));
        }
        places.extend(self.rail_guilds().into_iter().map(Some));
        places
    }

    /// Discord's Ctrl + Alt + ↑ / ↓: the place above or below in the rail,
    /// round from the last server back to Home.
    fn step_server(&mut self, down: bool) {
        let places = self.rail_places();
        let n = places.len();
        let at = places.iter().position(|p| *p == self.current_guild);
        let next = match (at, down) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        if at != Some(next) {
            self.guild_pages.open = None;
            self.select_guild(places[next]);
        }
    }

    /// Discord's Alt + Shift + ↑ / ↓ (`mentions`: with Ctrl too): the next
    /// unread channel (or one that mentions you) down or up. As Discord does:
    /// the rest of the open place's list first, then every other place in
    /// the rail's order (Favourites, Home, the servers) round to the open
    /// one's start, skipping muted servers unless for mentions.
    fn step_unread(&mut self, down: bool, mentions: bool) {
        let here = self.current_guild;
        let hit = |c: Id| Some(c) != self.current_channel && (self.store.mentions(c) > 0 || !mentions && self.store.is_unread(c));
        let mut places = self.rail_places();
        if places.len() > 1 && places[1] == Some(FAVORITES) {
            places.swap(0, 1);
        }
        if !down {
            places.reverse();
        }
        let start = places.iter().position(|p| *p == here).unwrap_or(0);
        let n = places.len();
        for k in 0..=n {
            let place = places[(start + k) % n];
            if place != here && place.is_some_and(|g| g != FAVORITES && !mentions && self.store.guild_muted(g)) {
                continue;
            }
            let mut list = self.nav_channels(place);
            if !down {
                list.reverse();
            }
            // The open place's channels after the open one first (none when
            // going up from a channel not in the list, as in Discord).
            let from = match (k, self.current_channel.and_then(|c| list.iter().position(|x| *x == c))) {
                (0, Some(i)) => i + 1,
                (0, None) if !down => list.len(),
                _ => 0,
            };
            if let Some(&c) = list[from..].iter().find(|&&c| hit(c)) {
                self.nav_to(place, Some(c));
                return;
            }
        }
    }

    /// Discord's Shift + Esc (web module 795737): the open server read when
    /// it has unread channels (the Favourites server: its unread channels,
    /// forums and joined threads), and its chat down to the newest message.
    /// Nothing in DMs.
    fn mark_server_read(&mut self) {
        let Some(g) = self.current_guild else { return };
        if g == FAVORITES {
            let store = &self.store;
            let unread = |c: Id| store.is_unread(c) || store.mentions(c) > 0;
            let mut ids = Vec::new();
            for f in store.favorite_channels().into_iter().filter(|f| !f.category) {
                let Some(c) = store.channels.get(&f.id) else { continue };
                if matches!(c.kind, channel_kind::GUILD_FORUM | channel_kind::GUILD_MEDIA) || unread(c.id) {
                    ids.push(c.id);
                }
                if !channel_kind::is_thread(c.kind) {
                    ids.extend(
                        store
                            .channels
                            .values()
                            .filter(|t| t.parent_id == Some(c.id) && channel_kind::is_thread(t.kind) && !t.archived() && store.joined_threads.contains(&t.id) && unread(t.id))
                            .map(|t| t.id),
                    );
                }
            }
            if ids.is_empty() {
                return;
            }
            self.mark_channels_read(ids);
        } else if self.store.guild_has_unread(g) {
            self.mark_guild_read(g);
        } else {
            return;
        }
        if let Some(ch) = self.current_channel {
            self.scroll_to_present(ch);
        }
    }

    fn focus_search(&self, ctx: &egui::Context) {
        if self.settings_open {
            if !super::connections::dialog_open(ctx) {
                // (The Plugins page has a search of its own.)
                let id = if self.settings_tab == crate::app::SettingsTab::Plugins { super::plugin_search::edit_id() } else { egui::Id::new("settings_search_edit") };
                ctx.memory_mut(|m| m.request_focus(id));
            }
            return;
        }
        if self.shortcuts_open || other_dialog_up(ctx) {
            return;
        }
        let home = self.current_guild.is_none() && (self.friends_open || self.current_channel.is_none());
        if home {
            if !self.requests_open && self.store_page.is_none() && self.friends_tab != crate::features::FriendsTab::AddFriend {
                ctx.memory_mut(|m| m.request_focus(egui::Id::new("friends_search_edit")));
            }
        } else if self.current_channel.is_some() && !self.guild_page_active() && !self.showing_call_view() {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new("chat_search_input")));
        }
    }

    fn open_keyboard_combos(&mut self, ctx: &egui::Context) {
        self.shortcuts_open = true;
        self.close_switcher(ctx);
        // Keys belong to the dialog now, not to a text box behind it.
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }

    fn zoom_to(&mut self, ctx: &egui::Context, zoom: f32) {
        if (zoom - self.prefs.zoom).abs() > 0.001 {
            self.prefs.zoom = zoom;
            crate::features::apply_zoom(ctx, zoom);
            self.zoom_unsaved = Some(Instant::now());
        }
    }

    /// The app-wide keys, taken before any widget sees them. While Keyboard
    /// Combos is up it also takes Esc and the arrow keys (its dance arrows).
    /// The channel whose message box was drawn last frame (it takes
    /// expressions and uploads).
    fn composer_on_screen(&self, ctx: &egui::Context) -> Option<Id> {
        let anchor: Option<(Id, egui::Pos2, u64)> = ctx.data(|d| d.get_temp(egui::Id::new(super::chat::EXPRESSION_ANCHOR)));
        anchor.filter(|(ch, _, pass)| Some(*ch) == self.current_channel && pass + 1 >= ctx.cumulative_pass_nr()).map(|(ch, ..)| ch)
    }

    /// Discord's Ctrl + Alt + →: from a server to Home (its last DM or
    /// Friends); from Home to the server you were last in.
    fn last_server_or_home(&mut self) {
        if self.current_guild.is_some() {
            let dm = self.last_channel.get(&None).copied().filter(|c| self.store.channels.contains_key(c));
            self.nav_to(None, dm);
            return;
        }
        let last = self.nav_back.iter().rev().filter_map(|e| e.guild).find(|g| *g != FAVORITES && self.store.guilds.contains_key(g));
        if let Some(g) = last {
            let channel = self.last_channel.get(&Some(g)).copied().filter(|c| self.store.channels.contains_key(c));
            self.nav_to(Some(g), channel);
        }
    }

    pub fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if let Some(since) = self.zoom_unsaved {
            let left = ZOOM_SAVE_DELAY.saturating_sub(since.elapsed());
            if left.is_zero() {
                self.zoom_unsaved = None;
                self.save_prefs();
            } else {
                ctx.request_repaint_after(left);
            }
        }
        let signed_in = self.screen == Screen::Main && self.captcha.is_none();
        let combos = self.shortcuts_open;
        // The chat keys count only while the chat is what's in front (looked
        // into only when one of their keys went down).
        let chat_key = ctx.input(|i| {
            i.events.iter().any(|e| matches!(e, egui::Event::Key { key, modifiers, pressed: true, .. } if action(*key, *modifiers, MAC).is_some_and(|a| a.chat_only())))
        });
        // Ctrl + Enter is left alone unless a call is ringing.
        let ringing = self.incoming_call().is_some();
        let chat_free = chat_key
            && signed_in
            && !combos
            && self.current_channel.is_some()
            && self.switcher.is_none()
            && !self.settings_open
            && self.context_menu.is_none()
            && !ctx.memory(|m| m.any_popup_open())
            && !other_dialog_up(ctx);
        let mut close_combos = false;
        let mut actions = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let egui::Event::Key { key, pressed, repeat, modifiers, .. } = e else {
                    return true;
                };
                if combos && (*key == Key::Escape || (ARROW_KEYS.contains(key) && modifiers.is_none())) {
                    close_combos |= *pressed && *key == Key::Escape;
                    return false;
                }
                let Some(act) = action(*key, *modifiers, MAC)
                    .filter(|a| (signed_in || !a.signed_in_only()) && (chat_free || !a.chat_only()) && (ringing || *a != Action::AnswerCall))
                else {
                    return true;
                };
                if *pressed && (!*repeat || act.repeats()) {
                    actions.push(act);
                }
                false
            });
        });
        if close_combos {
            self.shortcuts_open = false;
        }
        for act in actions {
            match act {
                Action::Reload => self.refresh(ctx),
                Action::QuickSwitcher => {
                    if self.switcher.is_some() {
                        self.close_switcher(ctx);
                    } else if !other_dialog_up(ctx) {
                        self.shortcuts_open = false;
                        self.open_switcher(ctx);
                    }
                }
                Action::Settings => {
                    if self.settings_open {
                        self.close_settings(ctx);
                    } else if !other_dialog_up(ctx) {
                        self.shortcuts_open = false;
                        self.close_switcher(ctx);
                        self.settings_open = true;
                    }
                }
                Action::Combos => {
                    if self.shortcuts_open {
                        self.shortcuts_open = false;
                    } else {
                        self.open_keyboard_combos(ctx);
                    }
                }
                Action::Search => self.focus_search(ctx),
                Action::Back | Action::Forward => {
                    if !self.shortcuts_open && self.switcher.is_none() && !other_dialog_up(ctx) {
                        self.navigate_history(act == Action::Forward);
                    }
                }
                Action::Server(down) | Action::Channel(down) | Action::Unread(down) | Action::Mention(down) => {
                    if !self.shortcuts_open && self.switcher.is_none() && !other_dialog_up(ctx) {
                        match act {
                            Action::Server(_) => self.step_server(down),
                            Action::Channel(_) => self.step_channel(down),
                            _ => self.step_unread(down, matches!(act, Action::Mention(_))),
                        }
                    }
                }
                Action::ZoomIn => self.zoom_to(ctx, zoom_step(self.prefs.zoom, 0.1)),
                Action::ZoomOut => self.zoom_to(ctx, zoom_step(self.prefs.zoom, -0.1)),
                Action::ZoomReset => self.zoom_to(ctx, 1.0),
                Action::Mute => self.toggle_self_mute(),
                Action::Deafen => self.toggle_self_deaf(),
                Action::CloseWindow => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Action::Page(down) => {
                    if let Some(ch) = self.current_channel {
                        super::chat::page_chat(ctx, ch, if down { -1.0 } else { 1.0 });
                    }
                }
                Action::MarkServerRead => self.mark_server_read(),
                Action::Pins => {
                    if let Some(ch) = self.current_channel {
                        self.toggle_pins(ch);
                    }
                }
                Action::Members => {
                    if let Some(ch) = self.current_channel {
                        self.toggle_member_list(ch);
                    }
                }
                Action::Expression(tab) => {
                    if let Some(ch) = self.composer_on_screen(ctx) {
                        let anchor: Option<(Id, egui::Pos2, u64)> = ctx.data(|d| d.get_temp(egui::Id::new(super::chat::EXPRESSION_ANCHOR)));
                        if let Some((_, at, _)) = anchor {
                            self.toggle_expression(ch, tab, at);
                        }
                    }
                }
                Action::OldestUnread => {
                    if let Some(ch) = self.current_channel {
                        self.jump_to_new(ch);
                    }
                }
                Action::Upload => {
                    if let Some(ch) = self.composer_on_screen(ctx) {
                        self.pick_files(ch);
                    }
                }
                Action::CopyChannelLink => {
                    if let Some(c) = self.current_channel.and_then(|c| self.store.channels.get(&c)) {
                        let g = c.guild_id.map_or_else(|| "@me".to_string(), |g| g.to_string());
                        ctx.copy_text(format!("https://discord.com/channels/{g}/{}", c.id));
                        self.toast(crate::i18n::tr("Link copied."), false);
                    }
                }
                Action::CreateServer => {
                    if !other_dialog_up(ctx) && self.switcher.is_none() {
                        self.shortcuts_open = false;
                        self.open_add_server();
                    }
                }
                Action::Soundboard => {
                    let button: Option<Rect> = ctx.data(|d| d.get_temp(egui::Id::new(super::soundboard::BUTTON_RECT)));
                    if let Some(r) = button.filter(|_| self.voice.is_some()) {
                        self.toggle_soundboard(r);
                    }
                }
                Action::AnswerCall => {
                    if let Some(ch) = self.incoming_call() {
                        self.accept_call(ch);
                    }
                }
                Action::CurrentCall => {
                    if self.voice.is_some() && !other_dialog_up(ctx) {
                        self.open_call_view();
                    }
                }
                Action::LastServer => {
                    if !other_dialog_up(ctx) && self.switcher.is_none() {
                        self.last_server_or_home();
                    }
                }
                Action::Help => ctx.open_url(egui::OpenUrl::new_tab("https://support.discord.com")),
            }
        }
        if self.zoom_unsaved.is_some() {
            ctx.request_repaint_after(ZOOM_SAVE_DELAY);
        }
    }

    /// Discord's "Keyboard Combos" dialog (web module 453244), measured on
    /// Discord web (2026-12-04): 80% of the window's width within 800–950 px
    /// and at most 80% of its height, on --background-base-lower with 12 px
    /// corners. The 26/34 title 40 px in with its toggle combo 20 px after
    /// it; the 16/20 subtitle under it, 20 px above a hairline; the four dance
    /// arrows (50 px sprites 8 px apart, 40 px from the right) light up while
    /// their arrow key is held, or for 0.5 s after a click. Below, scrolling,
    /// each group: a 20/24 semibold heading, then cards 24 px apart in
    /// Discord's grid of columns at least 180 px wide, each on
    /// --background-mod-muted with 8 px corners and 12 px padding: the 14/18
    /// label, 8 px, then each combination on its own 23 px line, 8 px apart.
    /// Groups are 24 px apart with a hairline between. Esc, the toggle combo
    /// or a click outside closes it.
    pub fn keyboard_combos_ui(&mut self, ctx: &egui::Context) {
        if !self.shortcuts_open {
            if ctx.data(|d| d.get_temp::<[f64; 4]>(egui::Id::new("keyboard_combos_arrows")).is_some()) {
                // Closed: its pictures go too.
                ctx.data_mut(|d| d.remove::<[f64; 4]>(egui::Id::new("keyboard_combos_arrows")));
                for (name, _) in SPRITES {
                    ctx.forget_image(&sprite_uri(name));
                }
                let key_arrow = super::add_server::tinted_svg(KEYCAP_ARROW_KEY, KEYCAP_ARROW, self.theme.interactive_active);
                if let ImageSource::Bytes { uri, .. } = key_arrow {
                    ctx.forget_image(&uri);
                }
            }
            return;
        }
        let t = self.theme.clone();
        let screen = ctx.screen_rect();
        let w = (screen.width() * 0.8).clamp(800.0, 950.0).min(screen.width() - 32.0);
        let max_h = screen.height() * 0.8;
        let page = ctx.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, Key::PageDown) as f32 - i.count_and_consume_key(Modifiers::NONE, Key::PageUp) as f32);

        let dim = egui::Area::new(egui::Id::new(COMBOS_DIM)).order(Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
            let _ = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(170));
        });
        let area = egui::Area::new(egui::Id::new("keyboard_combos")).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            let shadow = egui::epaint::Shadow { offset: vec2(0.0, 4.0), blur: 8.0, spread: 0.0, color: Color32::from_black_alpha(41) };
            egui::Frame::none().fill(t.bg_primary).rounding(12.0).stroke(Stroke::new(1.0_f32, t.border_subtle)).shadow(shadow).show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let header_h = combos_header(ui, &t, w);
                let body = layout_groups(ui, &t, w);
                // Fixed, not "what's left": an area's first frame is laid out
                // in egui's small default size, which would otherwise stick.
                let list_h = body.1.min(max_h - header_h).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt("keyboard_combos_scroll")
                    .min_scrolled_height(list_h)
                    .max_height(list_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if page != 0.0 {
                            ui.scroll_with_delta(vec2(0.0, -page * ui.clip_rect().height()));
                        }
                        paint_groups(ui, &t, w, body);
                    });
            });
        });
        ctx.set_sublayer(dim.response.layer_id, area.response.layer_id);
        if super::pressed_outside(ctx, area.response.rect) {
            self.shortcuts_open = false;
        }
    }
}

const SPRITES: [(&str, &[u8]); 4] = [
    ("left", include_bytes!("../../assets/keyboard-combos/arrow-left.svg")),
    ("down", include_bytes!("../../assets/keyboard-combos/arrow-down.svg")),
    ("up", include_bytes!("../../assets/keyboard-combos/arrow-up.svg")),
    ("right", include_bytes!("../../assets/keyboard-combos/arrow-right.svg")),
];
/// Discord's arrow in a key (pointing down; turned for the others).
const KEYCAP_ARROW: &[u8] = include_bytes!("../../assets/keyboard-combos/keycap-arrow.svg");
const KEYCAP_ARROW_KEY: &str = "keycap-arrow";

fn sprite_uri(name: &str) -> String {
    format!("bytes://keyboard-combos-{name}.svg")
}

/// Title, subtitle and dance arrows; returns their height.
fn combos_header(ui: &mut Ui, t: &Theme, w: f32) -> f32 {
    let sub = ui.fonts(|f| {
        let mut job = egui::text::LayoutJob::single_section(
            crate::i18n::tr("Master these to be the greatest Discord Discord Revolution player").into(),
            egui::TextFormat { font_id: FontId::proportional(16.0), color: t.text_normal, line_height: Some(20.0), ..Default::default() },
        );
        job.wrap.max_width = w - 80.0;
        f.layout_job(job)
    });
    let h = 59.0 + sub.size().y + 21.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let title = ui.painter().layout_no_wrap(crate::i18n::tr("Keyboard Combos").into(), FontId::proportional(26.0), t.header_primary);
    let title_w = title.size().x;
    ui.painter().galley(pos2(r.left() + 40.0, r.top() + 37.0 - title.size().y / 2.0), title, t.header_primary);
    paint_combo(ui, t, pos2(r.left() + 40.0 + title_w + 20.0, r.top() + 25.0), COMBOS_TOGGLE);
    ui.painter().galley(pos2(r.left() + 40.0, r.top() + 59.0), sub, t.text_normal);
    // --opacity-black-8 under the subtitle.
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0_f32, Color32::from_black_alpha(20)));

    // The dance arrows: Discord's sprites, idle / flash (0.1 s) / lit.
    let now = ui.input(|i| i.time);
    let state_id = egui::Id::new("keyboard_combos_arrows");
    let mut lit_since: [f64; 4] = ui.data(|d| d.get_temp(state_id)).unwrap_or([f64::NAN; 4]);
    let clicked_until_id = egui::Id::new("keyboard_combos_clicked");
    let mut clicked_until: [f64; 4] = ui.data(|d| d.get_temp(clicked_until_id)).unwrap_or([0.0; 4]);
    for (i, (name, bytes)) in SPRITES.into_iter().enumerate() {
        let a = Rect::from_min_size(pos2(r.right() - 40.0 - 232.0 + 4.0 + i as f32 * 58.0, r.top() + 26.0), vec2(50.0, 50.0));
        let resp = ui.interact(a, state_id.with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        if resp.clicked() {
            clicked_until[i] = now + 0.5;
        }
        let lit = ui.input(|inp| inp.key_down(ARROW_KEYS[i])) || now < clicked_until[i];
        if !lit {
            lit_since[i] = f64::NAN;
        } else if lit_since[i].is_nan() {
            lit_since[i] = now;
        }
        let frame = match now - lit_since[i] {
            d if d.is_nan() => 0.0,
            d if d < 0.1 => {
                ui.ctx().request_repaint_after(Duration::from_secs_f64(0.1 - d));
                1.0
            }
            _ => 2.0,
        };
        if now < clicked_until[i] {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(clicked_until[i] - now));
        }
        let src = ImageSource::Bytes { uri: sprite_uri(name).into(), bytes: Bytes::Static(bytes) };
        egui::Image::new(src)
            .fit_to_exact_size(vec2(50.0, 150.0))
            .uv(Rect::from_min_max(pos2(0.0, frame / 3.0), pos2(1.0, (frame + 1.0) / 3.0)))
            .paint_at(ui, a);
    }
    ui.data_mut(|d| {
        d.insert_temp(state_id, lit_since);
        d.insert_temp(clicked_until_id, clicked_until);
    });
    h
}

/// A key's width in Discord's key combos.
fn key_width(ui: &Ui, k: KeyToken) -> f32 {
    if is_arrow(k) && !MAC {
        return 24.0;
    }
    let text = ui.fonts(|f| f.layout_no_wrap(key_text(k, MAC).into(), bold_font(12.0), Color32::WHITE).size().x);
    (text + 14.0).max(14.0)
}

fn is_arrow(k: KeyToken) -> bool {
    matches!(k, K::Up | K::Down | K::Left | K::Right)
}

fn combo_width(ui: &Ui, combo: &[KeyToken]) -> f32 {
    combo.iter().map(|&k| key_width(ui, k)).sum::<f32>() + 3.0 * combo.len().saturating_sub(1) as f32
}

/// Discord's key combo: 23 px keys 3 px apart on --background-mod-muted,
/// a 1 px --border-subtle edge, 4 px corners and a 4 px inset bottom edge;
/// 12 px semibold upper-case text.
fn paint_combo(ui: &Ui, t: &Theme, at: egui::Pos2, combo: &[KeyToken]) {
    let mut x = at.x;
    for &k in combo {
        let kw = key_width(ui, k);
        let r = Rect::from_min_size(pos2(x, at.y), vec2(kw, 23.0));
        let p = ui.painter();
        p.rect(r, 4.0, overlay(0.08), Stroke::new(1.0_f32, t.border_subtle));
        p.rect_filled(Rect::from_min_max(pos2(r.left() + 1.0, r.bottom() - 5.0), pos2(r.right() - 1.0, r.bottom() - 1.0)), Rounding { nw: 0.0, ne: 0.0, sw: 3.0, se: 3.0 }, overlay(0.08));
        if is_arrow(k) && !MAC {
            let turn = match k {
                K::Up => std::f32::consts::PI,
                K::Left => std::f32::consts::FRAC_PI_2,
                K::Right => -std::f32::consts::FRAC_PI_2,
                _ => 0.0,
            };
            egui::Image::new(super::add_server::tinted_svg(KEYCAP_ARROW_KEY, KEYCAP_ARROW, t.interactive_active))
                .fit_to_exact_size(vec2(10.0, 10.0))
                .rotate(turn, vec2(0.5, 0.5))
                .paint_at(ui, Rect::from_min_size(pos2(r.left() + 7.0, r.top() + 4.0), vec2(10.0, 10.0)));
        } else {
            p.text(pos2(r.center().x, r.top() + 10.0), Align2::CENTER_CENTER, key_text(k, MAC), bold_font(12.0), t.interactive_active);
        }
        x += kw + 3.0;
    }
}

/// How many of Discord's `repeat(auto-fill, minmax(180px, max-content))`
/// columns (24 px apart) fit in `avail`.
fn grid_columns(avail: f32) -> usize {
    (((avail + 24.0) / (180.0 + 24.0)).floor() as usize).max(1)
}

/// Their widths: 180 px each, then the room left shared out evenly, each
/// stopping at its widest card (CSS grid's "maximize tracks").
fn grid_widths(avail: f32, widest: &[f32]) -> Vec<f32> {
    let n = widest.len();
    let limit: Vec<f32> = widest.iter().map(|w| w.max(180.0).min(avail)).collect();
    let mut widths = vec![180.0_f32.min(avail); n];
    let mut free = avail - widths.iter().sum::<f32>() - 24.0 * n.saturating_sub(1) as f32;
    while free > 0.01 {
        let growing: Vec<usize> = (0..n).filter(|&c| widths[c] < limit[c] - 0.01).collect();
        if growing.is_empty() {
            break;
        }
        let share = free / growing.len() as f32;
        for c in growing {
            let add = share.min(limit[c] - widths[c]);
            widths[c] += add;
            free -= add;
        }
    }
    widths
}

struct Card {
    label: std::sync::Arc<egui::Galley>,
    combos: &'static [&'static [KeyToken]],
    rect: Rect,
}

struct Group {
    heading: std::sync::Arc<egui::Galley>,
    note: Option<std::sync::Arc<egui::Galley>>,
    top: f32,
    cards: Vec<Card>,
    bottom: f32,
}

/// Positions (from the list's top left) of every group and card, and the
/// list's height.
fn layout_groups(ui: &Ui, t: &Theme, w: f32) -> (Vec<Group>, f32) {
    let avail = w - 48.0;
    let label_job = |text: &str, wrap: f32| {
        let mut job = egui::text::LayoutJob::single_section(
            crate::i18n::tr(text).into(),
            egui::TextFormat { font_id: FontId::proportional(14.0), color: t.text_normal, line_height: Some(18.0), ..Default::default() },
        );
        job.wrap.max_width = wrap;
        job
    };
    let mut out = Vec::new();
    let mut y = 0.0;
    for (name, list) in groups(MAC) {
        let top = y;
        let heading = ui.painter().layout_no_wrap(crate::i18n::tr(name).into(), bold_font(20.0), t.header_primary);
        y += 24.0 + 24.0 + 8.0 + 8.0;
        let note = group_note(name).map(|n| ui.painter().layout(crate::i18n::tr(n).into(), FontId::proportional(14.0), t.text_muted, avail));
        if let Some(n) = &note {
            y += n.size().y + 4.0;
        }
        let n = grid_columns(avail);
        let widest: Vec<f32> = (0..n)
            .map(|c| {
                list.iter().skip(c).step_by(n).map(|s| {
                    let label = ui.fonts(|f| f.layout_job(label_job(s.label, f32::INFINITY)).size().x);
                    let keys = s.combos.iter().map(|combo| combo_width(ui, combo)).fold(0.0, f32::max);
                    label.max(keys) + 24.0
                })
                .fold(0.0, f32::max)
            })
            .collect();
        let widths = grid_widths(avail, &widest);
        let mut cards = Vec::new();
        for row in list.chunks(n) {
            let mut x = 24.0;
            let mut row_cards = Vec::new();
            for (c, s) in row.iter().enumerate() {
                let label = ui.fonts(|f| f.layout_job(label_job(s.label, widths[c] - 24.0)));
                let h = 12.0 + label.size().y + 8.0 + 31.0 * s.combos.len() as f32 + 12.0;
                row_cards.push(Card { label, combos: s.combos, rect: Rect::from_min_size(pos2(x, y), vec2(widths[c], h)) });
                x += widths[c] + 24.0;
            }
            // Grid rows stretch their cards to the tallest.
            let row_h = row_cards.iter().map(|c| c.rect.height()).fold(0.0, f32::max);
            for card in &mut row_cards {
                card.rect.set_height(row_h);
            }
            cards.extend(row_cards);
            y += row_h + 24.0;
        }
        // The last row's gap becomes the grid's 8 px padding, then the
        // group's 24 px.
        y += 8.0;
        out.push(Group { heading, note, top, cards, bottom: y });
        y += 1.0;
    }
    (out, y - 1.0)
}

fn paint_groups(ui: &mut Ui, t: &Theme, w: f32, (groups, h): (Vec<Group>, f32)) {
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let o = r.min.to_vec2();
    let last = groups.len().saturating_sub(1);
    for (i, g) in groups.into_iter().enumerate() {
        let heading_h = g.heading.size().y;
        ui.painter().galley(pos2(24.0, g.top + 36.0 - heading_h / 2.0) + o, g.heading, t.header_primary);
        if let Some(n) = g.note {
            ui.painter().galley(pos2(24.0, g.top + 52.0) + o, n, t.text_muted);
        }
        for card in g.cards {
            let cr = card.rect.translate(o);
            ui.painter().rect_filled(cr, 8.0, overlay(0.08));
            let label_h = card.label.size().y;
            ui.painter().galley(cr.min + vec2(12.0, 12.0), card.label, t.text_normal);
            for (j, combo) in card.combos.iter().enumerate() {
                paint_combo(ui, t, cr.min + vec2(12.0, 12.0 + label_h + 8.0 + 31.0 * j as f32), combo);
            }
        }
        if i < last {
            ui.painter().hline((r.left() + 16.0)..=(r.right() - 16.0), r.top() + g.bottom + 0.5, Stroke::new(1.0_f32, t.border_subtle));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_the_platform_way() {
        assert_eq!(key_text(K::Mod, false), "CTRL");
        assert_eq!(key_text(K::Mod, true), "⌘");
        assert_eq!(key_text(K::Enter, false), "ENTER");
        assert_eq!(key_text(K::Enter, true), "⏎");
        assert_eq!(hint(COMBOS_TOGGLE, false), "Ctrl+/");
        assert_eq!(hint(COMBOS_TOGGLE, true), "⌘/");
        assert_eq!(hint(&[K::Mod, K::Shift, K::Text("M")], false), "Ctrl+Shift+M");
        assert_eq!(hint(&[K::Mod, K::Shift, K::Text("M")], true), "⌘⇧M");
    }

    #[test]
    fn each_platform_lists_its_own_history_keys() {
        let label = "Navigate forward and backward in page history";
        let find = |mac: bool| groups(mac).flat_map(|(_, l)| l).filter(|s| s.label == label).map(|s| s.combos[0]).collect::<Vec<_>>();
        assert_eq!(find(false), [&[K::Alt, K::Left][..]]);
        assert_eq!(find(true), [&[K::Mod, K::Text("[")][..]]);
        assert!(groups(false).flat_map(|(_, l)| l).all(|s| s.label != "Close the window"));
    }

    #[test]
    fn shortcuts_leave_text_editing_and_altgr_alone() {
        let cmd_mac = Modifiers { command: true, mac_cmd: true, ..Default::default() };
        let ctrl_win = Modifiers { command: true, ctrl: true, ..Default::default() };
        for (m, mac) in [(cmd_mac, true), (ctrl_win, false)] {
            assert_eq!(action(Key::K, m, mac), Some(Action::QuickSwitcher));
            assert_eq!(action(Key::Comma, m, mac), Some(Action::Settings));
            assert_eq!(action(Key::Slash, m, mac), Some(Action::Combos));
            assert_eq!(action(Key::Questionmark, m, mac), Some(Action::Combos));
            assert_eq!(action(Key::F, m, mac), Some(Action::Search));
            assert_eq!(action(Key::R, m, mac), Some(Action::Reload));
            assert_eq!(action(Key::Equals, m, mac), Some(Action::ZoomIn));
            assert_eq!(action(Key::Minus, m, mac), Some(Action::ZoomOut));
            assert_eq!(action(Key::Num0, m, mac), Some(Action::ZoomReset));
            let shifted = Modifiers { shift: true, ..m };
            assert_eq!(action(Key::M, shifted, mac), Some(Action::Mute));
            assert_eq!(action(Key::D, shifted, mac), Some(Action::Deafen));
            // ⌘M (minimize on macOS) doesn't mute.
            assert_eq!(action(Key::M, m, mac), None);
            // The text box keeps copy, paste, cut, select all and undo.
            for k in [Key::A, Key::C, Key::V, Key::X, Key::Z] {
                assert_eq!(action(k, m, mac), None);
            }
        }
        // History: Alt + ← / → off macOS, ⌘ [ / ] on it (Alt + arrows move by word there).
        let alt = Modifiers { alt: true, ..Default::default() };
        assert_eq!(action(Key::ArrowLeft, alt, false), Some(Action::Back));
        assert_eq!(action(Key::ArrowRight, alt, false), Some(Action::Forward));
        assert_eq!(action(Key::ArrowLeft, alt, true), None);
        assert_eq!(action(Key::OpenBracket, cmd_mac, true), Some(Action::Back));
        assert_eq!(action(Key::OpenBracket, ctrl_win, false), None);
        // ⌘W closes the window on macOS only.
        assert_eq!(action(Key::W, cmd_mac, true), Some(Action::CloseWindow));
        assert_eq!(action(Key::W, ctrl_win, false), None);
        // macOS's Ctrl text-editing keys and AltGr (Ctrl + Alt) never count.
        let ctrl_mac = Modifiers { ctrl: true, ..Default::default() };
        let altgr = Modifiers { command: true, ctrl: true, alt: true, ..Default::default() };
        assert_eq!(action(Key::K, ctrl_mac, true), None);
        assert_eq!(action(Key::K, altgr, false), None);
        assert_eq!(action(Key::ArrowLeft, altgr, false), None);
        // Discord's channel and server keys (off macOS, where Alt + arrows edit text).
        assert_eq!(action(Key::ArrowUp, alt, false), Some(Action::Channel(false)));
        assert_eq!(action(Key::ArrowDown, alt, false), Some(Action::Channel(true)));
        assert_eq!(action(Key::ArrowDown, Modifiers { shift: true, ..alt }, false), Some(Action::Unread(true)));
        assert_eq!(action(Key::ArrowUp, altgr, false), Some(Action::Server(false)));
        assert_eq!(action(Key::ArrowDown, Modifiers { shift: true, ..altgr }, false), Some(Action::Mention(true)));
        assert_eq!(action(Key::ArrowDown, alt, true), None);
    }

    #[test]
    fn chat_keys_like_discord() {
        for mac in [false, true] {
            assert_eq!(action(Key::PageUp, Modifiers::NONE, mac), Some(Action::Page(false)));
            assert_eq!(action(Key::PageDown, Modifiers::NONE, mac), Some(Action::Page(true)));
            assert_eq!(action(Key::Escape, Modifiers::SHIFT, mac), Some(Action::MarkServerRead));
            // Plain Esc stays the chat box's and the menus'; Shift + Page Up
            // is Discord's "Jump to oldest unread message".
            assert_eq!(action(Key::Escape, Modifiers::NONE, mac), None);
            assert_eq!(action(Key::PageUp, Modifiers::SHIFT, mac), Some(Action::OldestUnread));
            assert_eq!(action(Key::Escape, Modifiers { shift: true, command: true, ctrl: !mac, mac_cmd: mac, ..Default::default() }, mac), None);
        }
        assert!(Action::Page(true).chat_only() && Action::MarkServerRead.chat_only() && !Action::Search.chat_only());
    }

    #[test]
    fn zoom_keys_with_alt_leave_the_zoom_alone() {
        let ctx = egui::Context::default();
        crate::features::own_zoom_keys(&ctx);
        let altgr = Modifiers { command: true, ctrl: true, alt: true, ..Default::default() };
        for key in [Key::Plus, Key::Equals, Key::Minus] {
            assert_eq!(action(key, altgr, false), None);
            let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: altgr };
            let _ = ctx.run(egui::RawInput { events: vec![event], ..Default::default() }, |_| {});
            let _ = ctx.run(Default::default(), |_| {});
            assert_eq!(ctx.zoom_factor(), 1.0, "{key:?}");
        }
    }

    #[test]
    fn zoom_steps_stay_in_the_settings_range() {
        assert_eq!(zoom_step(1.0, 0.1), 1.1);
        assert_eq!(zoom_step(1.0, -0.1), 0.9);
        assert_eq!(zoom_step(2.0, 0.1), 2.0);
        assert_eq!(zoom_step(0.5, -0.1), 0.5);
        // Discord's levels, from wherever the slider left it.
        assert_eq!(zoom_step(1.1, 0.1), 1.25);
        assert_eq!(zoom_step(0.9, -0.1), 0.8);
        assert_eq!(zoom_step(1.3, -0.1), 1.25);
    }

    #[test]
    fn grid_matches_discords_columns() {
        // Measured on Discord web: 902 px holds 4 columns; Navigation's are
        // 214, 187 and 214 px wide (the second card's widest is 187).
        assert_eq!(grid_columns(902.0), 4);
        assert_eq!(grid_columns(150.0), 1);
        let w = grid_widths(902.0, &[400.0, 187.0, 400.0, 400.0]);
        assert!((w[0] - 214.33).abs() < 0.05 && (w[1] - 187.0).abs() < 0.01 && (w[3] - 214.33).abs() < 0.05);
        // Short cards keep 180 px and the room stays on the right.
        assert_eq!(grid_widths(902.0, &[100.0; 4]), vec![180.0; 4]);
    }
}
