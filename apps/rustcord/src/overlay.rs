//! The in-game voice overlay (Windows only, off unless turned on in Voice &
//! Video > Game Overlay): who is in your call, who is talking, muted,
//! deafened or live, shown over the game you play.
//!
//! Discord draws its overlay inside the game. RustCord doesn't go near the
//! game: the overlay is a see-through, always-on-top window of RustCord's own
//! that clicks pass through. Nothing is injected into a game or hooked inside
//! it, so there is nothing for anti-cheat software to object to.
//!
//! What it costs:
//! - Off, or outside a call: nothing (no thread, no window).
//! - In a call: one thread asleep in its message loop. It wakes when another
//!   app comes to the front (to see whether it's a game: the program's path
//!   is looked up once per window), for the lock shortcut (registered with
//!   Windows only while the overlay is on screen) and for the pointer while
//!   the overlay is unlocked. RustCord's frame hashes what the overlay would
//!   show (no allocation) and draws a new picture only when that changed and
//!   the overlay is on screen.

use crate::app::RustCord;
use crate::style::{bold_font, icon, icon_font, medium};
use crate::voice_call::{OverlayNames, HANG_UP, VOICE_GREEN};
use discord::model::{Id, User};
use eframe::egui::{self, Color32, FontId, Galley};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// The overlay's layout, in points.
const PAD: f32 = 6.0;
const HEADER_H: f32 = 32.0;
const ROW_GAP: f32 = 4.0;
const MAX_PILL_W: f32 = 224.0;
const MAX_NAME_W: f32 = 156.0;
/// Unlocked, it is at least this wide (room for the header's buttons).
const MIN_UNLOCKED_W: f32 = 256.0;
/// Members shown at most; the rest are "+ N more".
const MAX_ROWS: usize = 10;
/// Where the overlay starts (screen pixels): the top left of the main screen.
const DEFAULT_POS: (i32, i32) = (20, 20);
/// Discord's red, for mute and deafen marks.
const RED: Color32 = Color32::from_rgb(0xf2, 0x3f, 0x43);
/// Members without an avatar yet: a tile in a colour picked by their id.
const TILE_COLORS: [u32; 8] = [0x3d4f9f, 0x2e7470, 0x6d3f86, 0x8a5130, 0x2f6497, 0x5d6e2e, 0x96405f, 0x4b5470];

/// RegisterHotKey's modifier bits, as the lock shortcut stores them.
pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;

/// The overlay as RustCord's frame sees it.
#[derive(Default)]
pub struct Overlay {
    /// Its thread and window: only while it's on and RustCord is in a call.
    window: Option<win::Handle>,
    /// It is on screen, so new pictures are worth drawing.
    showing: bool,
    /// Unlocked: it can be dragged and its buttons clicked.
    pub unlocked: bool,
    /// Another app has the lock shortcut.
    pub shortcut_taken: bool,
    /// The button or LIVE tag under the pointer (an index into the picture's hitboxes).
    hover: Option<usize>,
    /// Hash of what the picture on screen shows.
    drawn: Option<u64>,
    /// What the overlay's thread was last told.
    config: Option<win::Config>,
    /// Avatars, round and at the overlay's size, by user.
    avatars: HashMap<Id, Avatar>,
    /// Avatars still loading: (user, picture address, size in pixels).
    pending: Vec<(Id, String, u32)>,
    /// Counts avatars that arrived (part of the picture's hash).
    avatar_gen: u32,
}

impl Overlay {
    /// Lock or unlock it (Settings' button; the shortcut and the overlay's
    /// own lock button work on its thread).
    pub fn set_unlocked(&self, on: bool) {
        if let Some(w) = &self.window {
            w.send(win::Cmd::Unlock(on));
        }
    }
}

struct Avatar {
    url: String,
    px: u32,
    pixmap: Option<tiny_skia::Pixmap>,
}

/// What a click on the unlocked overlay does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Mute,
    Deafen,
    Disconnect,
    Lock,
    /// Watch this member's stream (their LIVE tag).
    Watch(Id),
}

/// Where a button is on the picture (pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hitbox {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    hit: Hit,
}

/// The lock shortcut being pressed right now (for recording it): a key held
/// with Shift, Ctrl or Alt, or an F key on its own, as (key, modifiers).
/// Windows hands a registered shortcut to RustCord only, so a key that types
/// on its own can't be one.
pub fn combo_pressed() -> Option<(u32, u32)> {
    use crate::hotkey::pressed;
    let mods = [(0x12, MOD_ALT), (0x11, MOD_CONTROL), (0x10, MOD_SHIFT)].into_iter().filter(|(vk, _)| pressed(*vk)).fold(0, |m, (_, bit)| m | bit);
    // Keyboard keys only (no mouse buttons), the modifiers and Windows keys aside.
    let key = (0x08..=0xfe_u32).filter(|vk| !matches!(vk, 0x10..=0x12 | 0x5b | 0x5c | 0xa0..=0xa5)).find(|vk| pressed(*vk))?;
    combo(key, mods)
}

/// `key` with `mods`, if that makes a shortcut (see [`combo_pressed`]).
fn combo(key: u32, mods: u32) -> Option<(u32, u32)> {
    let f_key = (0x70..=0x87).contains(&key);
    (mods != 0 || f_key).then_some((key, mods))
}

/// The keys of a shortcut, one keycap each ("SHIFT", "`").
pub fn shortcut_keys(key: u32, mods: u32) -> Vec<String> {
    let mut keys: Vec<String> = [(MOD_CONTROL, "CTRL"), (MOD_ALT, "ALT"), (MOD_SHIFT, "SHIFT")].into_iter().filter(|(bit, _)| mods & bit != 0).map(|(_, name)| name.to_string()).collect();
    keys.push(crate::hotkey::name(key).to_uppercase());
    keys
}

/// One member's row, borrowed from the store (hashed every frame).
#[derive(Hash)]
struct RowState<'a> {
    id: Id,
    name: &'a str,
    avatar: Option<&'a str>,
    speaking: bool,
    muted: bool,
    deafened: bool,
    streaming: bool,
    me: bool,
}

/// What a picture of the overlay shows (built only when that changed).
struct View {
    title: String,
    rows: Vec<Row>,
    /// Members left out ("+ N more").
    extra: usize,
    unlocked: bool,
    /// Your own mute and deafen (the header's buttons).
    muted: bool,
    deafened: bool,
    hover: Option<usize>,
    names: OverlayNames,
    large: bool,
    ppp: f32,
}

struct Row {
    id: Id,
    name: String,
    speaking: bool,
    muted: bool,
    deafened: bool,
    streaming: bool,
    me: bool,
}

impl View {
    fn avatar_size(&self) -> f32 {
        if self.large {
            32.0
        } else {
            24.0
        }
    }

    fn avatar_px(&self) -> u32 {
        (self.avatar_size() * self.ppp).round().max(16.0) as u32
    }
}

impl RustCord {
    /// Once a frame: start or stop the overlay, take what it reports, and
    /// hand it a new picture when what it shows has changed.
    pub fn overlay_tick(&mut self, ctx: &egui::Context) {
        let run = self.voice_ui.prefs.game_overlay && self.voice.is_some();
        if run != self.overlay.window.is_some() {
            // (Dropping the old one closes its window and ends its thread.)
            self.overlay = Overlay { window: run.then(|| win::Handle::start(ctx.clone())), ..Default::default() };
        }
        if !run {
            return;
        }
        while let Some(event) = self.overlay.window.as_ref().and_then(|w| w.events.try_recv().ok()) {
            self.overlay_event(ctx, event);
        }
        let prefs = &self.voice_ui.prefs;
        let config = win::Config {
            only_in_games: prefs.overlay_only_in_games,
            key: prefs.overlay_lock_key,
            mods: prefs.overlay_lock_mods,
            pos: prefs.overlay_pos.unwrap_or(DEFAULT_POS),
        };
        if self.overlay.config != Some(config) {
            self.overlay.config = Some(config);
            if let Some(w) = &self.overlay.window {
                w.send(win::Cmd::Config(config));
            }
        }
        if !self.overlay.pending.is_empty() {
            self.overlay_avatars_arrived(ctx);
        }
        if !self.overlay.showing {
            return;
        }
        let Some(hash) = self.overlay_hash(ctx) else { return };
        if self.overlay.drawn == Some(hash) {
            return;
        }
        self.overlay.drawn = Some(hash);
        let Some(view) = self.overlay_view(ctx) else { return };
        if let (Some(surface), Some(w)) = (render(ctx, &view, &self.overlay.avatars), &self.overlay.window) {
            w.send(win::Cmd::Surface(surface));
        }
    }

    fn overlay_event(&mut self, ctx: &egui::Context, event: win::Event) {
        match event {
            win::Event::Showing(on) => self.overlay.showing = on,
            win::Event::Unlocked(on) => self.overlay.unlocked = on,
            win::Event::Hover(hover) => self.overlay.hover = hover,
            win::Event::ShortcutTaken(taken) => self.overlay.shortcut_taken = taken,
            win::Event::Moved(x, y) => {
                self.voice_ui.prefs.overlay_pos = Some((x, y));
                self.voice_ui.changed();
            }
            win::Event::Clicked(hit) => match hit {
                Hit::Mute => self.toggle_self_mute(),
                Hit::Deafen => self.toggle_self_deaf(),
                Hit::Disconnect => self.leave_voice(),
                Hit::Watch(user) => {
                    if let Some(channel) = self.voice.as_ref().map(|v| v.channel) {
                        self.watch_from_list(user, channel);
                        self.show_window(ctx);
                    }
                }
                // (The overlay locks itself.)
                Hit::Lock => {}
            },
        }
    }

    /// The members the overlay lists, you first.
    fn overlay_members(&self, channel: Id) -> impl Iterator<Item = Id> + '_ {
        let me = self.store.me_id();
        let others = self.store.voice.get(&channel).into_iter().flatten().copied().filter(move |u| Some(*u) != me);
        // "Display Users: Only while speaking" (all of them while it's unlocked).
        let only_speaking = self.voice_ui.prefs.overlay_only_speaking && !self.overlay.unlocked;
        me.into_iter().chain(others).filter(move |u| !only_speaking || self.is_speaking(*u) || self.overlay_row(channel, *u).streaming)
    }

    /// A member's row as the store has it now.
    fn overlay_row(&self, channel: Id, user: Id) -> RowState<'_> {
        let me = self.store.me_id() == Some(user);
        let profile: Option<&User> = if me { self.store.me.as_ref() } else { self.store.users.get(&user) };
        let guild = self.voice.as_ref().and_then(|v| v.guild);
        // Their name where the call is (Store::nick_in, without a copy).
        let nick = match guild {
            Some(g) => self.store.members.get(&(g, user)).and_then(|m| m.nick.as_deref()).filter(|n| !n.is_empty()),
            None => self.store.friend_nickname(user).filter(|_| self.store.is_dm_channel(channel)),
        };
        let flags = self.store.voice_flags_in(channel, user);
        let (muted, deafened, streaming) = if me {
            (self.self_mute || self.self_deaf, self.self_deaf, self.go_live.as_ref().is_some_and(|g| g.channel == channel))
        } else {
            (flags.muted, flags.deafened, flags.streaming)
        };
        RowState {
            id: user,
            name: nick.or_else(|| profile.map(User::display_name)).unwrap_or(""),
            avatar: profile.and_then(|u| u.avatar.as_deref()),
            speaking: self.is_speaking(user),
            muted,
            deafened,
            streaming,
            me,
        }
    }

    /// A hash of everything the overlay's picture shows.
    fn overlay_hash(&self, ctx: &egui::Context) -> Option<u64> {
        let channel = self.voice.as_ref()?.channel;
        let mut h = std::hash::DefaultHasher::new();
        let prefs = &self.voice_ui.prefs;
        (channel, ctx.pixels_per_point().to_bits(), crate::i18n::locale()).hash(&mut h);
        (prefs.overlay_names, prefs.overlay_large_avatars, prefs.overlay_only_speaking).hash(&mut h);
        (self.overlay.unlocked, self.overlay.hover, self.overlay.avatar_gen, self.self_mute, self.self_deaf).hash(&mut h);
        if let Some(c) = self.store.channels.get(&channel) {
            c.name.hash(&mut h);
            for r in &c.recipients {
                (r.id, r.display_name()).hash(&mut h);
            }
        }
        for user in self.overlay_members(channel) {
            self.overlay_row(channel, user).hash(&mut h);
        }
        Some(h.finish())
    }

    /// What the overlay shows now; asks for the avatars it doesn't have yet.
    fn overlay_view(&mut self, ctx: &egui::Context) -> Option<View> {
        let channel = self.voice.as_ref()?.channel;
        let prefs = &self.voice_ui.prefs;
        let mut view = View {
            title: self.store.channels.get(&channel).map(|c| self.store.label(c)).unwrap_or_default(),
            rows: Vec::new(),
            extra: 0,
            unlocked: self.overlay.unlocked,
            muted: self.self_mute || self.self_deaf,
            deafened: self.self_deaf,
            hover: self.overlay.hover,
            names: prefs.overlay_names,
            large: prefs.overlay_large_avatars,
            ppp: ctx.pixels_per_point(),
        };
        let px = view.avatar_px();
        let mut wanted = Vec::new();
        for user in self.overlay_members(channel) {
            if view.rows.len() == MAX_ROWS {
                view.extra += 1;
                continue;
            }
            let row = self.overlay_row(channel, user);
            let profile = if row.me { self.store.me.as_ref() } else { self.store.users.get(&user) };
            // The size the voice channel list loads (already on hand), or a
            // bigger one for big avatars on a high-DPI screen.
            if let Some(url) = profile.map(|u| u.avatar_or_default(if px > 48 { 96 } else { 48 })) {
                wanted.push((user, url));
            }
            view.rows.push(Row {
                id: user,
                name: row.name.to_string(),
                speaking: row.speaking,
                muted: row.muted,
                deafened: row.deafened,
                streaming: row.streaming,
                me: row.me,
            });
        }
        for (user, url) in wanted {
            let have = self.overlay.avatars.get(&user).is_some_and(|a| a.url == url && a.px == px);
            if !have && !self.overlay.pending.iter().any(|(u, _, _)| *u == user) {
                self.overlay.pending.push((user, url, px));
            }
        }
        Some(view)
    }

    /// Avatars that finished loading: made round at the overlay's size.
    fn overlay_avatars_arrived(&mut self, ctx: &egui::Context) {
        let o = &mut self.overlay;
        let mut i = 0;
        while i < o.pending.len() {
            let (_, url, px) = &o.pending[i];
            let pixmap = match ctx.try_load_bytes(url) {
                Ok(egui::load::BytesPoll::Pending { .. }) => {
                    i += 1;
                    continue;
                }
                Ok(egui::load::BytesPoll::Ready { bytes, .. }) => round_avatar(&bytes, *px),
                Err(_) => None,
            };
            let (user, url, px) = o.pending.swap_remove(i);
            o.avatars.insert(user, Avatar { url, px, pixmap });
            o.avatar_gen = o.avatar_gen.wrapping_add(1);
        }
    }
}

/// An avatar picture as a circle `size` pixels wide (premultiplied, for tiny-skia).
fn round_avatar(bytes: &[u8], size: u32) -> Option<tiny_skia::Pixmap> {
    let img = crate::net_images::decode_limited(bytes).ok()?;
    let rgba = img.resize_exact(size, size, image::imageops::FilterType::Triangle).to_rgba8();
    let mut px = tiny_skia::Pixmap::new(size, size)?;
    let r = size as f32 / 2.0;
    let data = px.data_mut();
    for (i, p) in rgba.pixels().enumerate() {
        let (x, y) = ((i as u32 % size) as f32 + 0.5 - r, (i as u32 / size) as f32 + 0.5 - r);
        let edge = (r - (x * x + y * y).sqrt() + 0.5).clamp(0.0, 1.0);
        let a = f32::from(p[3]) / 255.0 * edge;
        data[i * 4..i * 4 + 4].copy_from_slice(&[(f32::from(p[0]) * a).round() as u8, (f32::from(p[1]) * a).round() as u8, (f32::from(p[2]) * a).round() as u8, (a * 255.0).round() as u8]);
    }
    Some(px)
}

/// Text to copy onto the picture once every shape is drawn: galley, top
/// left (points) and where it's cut off on the right.
struct Text {
    galley: Arc<Galley>,
    x: f32,
    y: f32,
    clip: Option<f32>,
}

/// A row's text, laid out before anything is drawn (rows are as wide as
/// their name and marks, like Discord's).
struct RowLayout {
    name: Option<Arc<Galley>>,
    mark: Option<Arc<Galley>>,
    live: Option<Arc<Galley>>,
    initial: Option<Arc<Galley>>,
    pill_w: f32,
}

/// Draw the overlay: premultiplied BGRA pixels for UpdateLayeredWindow, and
/// where its buttons are.
fn render(ctx: &egui::Context, view: &View, avatars: &HashMap<Id, Avatar>) -> Option<win::Surface> {
    let ppp = view.ppp;
    let av_size = view.avatar_size();
    let av_px = view.avatar_px();
    let (row_h, pill_h, font_size) = if view.large { (36.0, 28.0, 13.5) } else { (28.0, 24.0, 12.5) };
    let layout = |text: String, font: FontId, color: Color32| ctx.fonts(|f| f.layout_no_wrap(text, font, color));
    let avatar_of = |id: &Id| avatars.get(id).filter(|a| a.px == av_px).and_then(|a| a.pixmap.as_ref());
    let live_text = crate::i18n::tr("LIVE").to_uppercase();

    let mut width = if view.unlocked { MIN_UNLOCKED_W } else { 0.0_f32 };
    let mut rows = Vec::with_capacity(view.rows.len());
    for row in &view.rows {
        let show_name = match view.names {
            OverlayNames::Always => true,
            OverlayNames::Speaking => row.speaking || view.unlocked,
            OverlayNames::Never => view.unlocked,
        };
        let initial = avatar_of(&row.id).is_none().then(|| {
            let c = row.name.chars().next().map_or_else(|| "?".to_string(), |c| c.to_uppercase().to_string());
            layout(c, bold_font(if view.large { 13.5 } else { 11.5 }), Color32::WHITE)
        });
        let mark = (row.muted || row.deafened).then(|| layout((if row.deafened { icon::DEAFENED } else { icon::MIC_OFF }).into(), icon_font(12.0), RED));
        let live = row.streaming.then(|| layout(live_text.clone(), bold_font(9.5), Color32::WHITE));
        let name = (show_name && !row.name.is_empty()).then(|| layout(row.name.clone(), medium(font_size), if row.speaking { Color32::WHITE } else { Color32::from_rgb(0xdc, 0xdd, 0xde) }));
        let marks_w = mark.as_ref().map_or(0.0, |g| g.size().x + 6.0) + live.as_ref().map_or(0.0, |g| g.size().x + 16.0);
        let pill_w = match (&name, marks_w > 0.0) {
            (None, false) => 0.0,
            (Some(g), marks) => (8.0 + g.size().x.min(MAX_NAME_W) + if marks { 6.0 + marks_w + 2.0 } else { 8.0 }).min(MAX_PILL_W),
            (None, true) => 6.0 + marks_w + 2.0,
        };
        width = width.max(av_size + if pill_w > 0.0 { 6.0 + pill_w } else { 0.0 });
        rows.push(RowLayout { name, mark, live, initial, pill_w });
    }
    let more = (view.extra > 0).then(|| layout(crate::i18n::trf("+ {n} more", &[("n", &view.extra)]), medium(11.5), Color32::from_rgb(0xb5, 0xba, 0xc1)));
    if let Some(g) = &more {
        width = width.max(av_size + 6.0 + g.size().x + 16.0);
    }

    let header_h = if view.unlocked { HEADER_H + 6.0 } else { 0.0 };
    let rows_h = if rows.is_empty() { 0.0 } else { rows.len() as f32 * (row_h + ROW_GAP) - ROW_GAP };
    let more_h = if more.is_some() { 20.0 + ROW_GAP } else { 0.0 };
    let px_w = ((width + PAD * 2.0).max(64.0) * ppp).ceil() as u32;
    let px_h = ((PAD * 2.0 + header_h + rows_h + more_h).max(40.0) * ppp).ceil() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(px_w, px_h)?;
    let tf = tiny_skia::Transform::from_scale(ppp, ppp);
    let mut hitboxes = Vec::new();
    let mut texts = Vec::new();
    let hitbox = |hitboxes: &mut Vec<Hitbox>, (x, y, w, h): (f32, f32, f32, f32), hit: Hit| {
        hitboxes.push(Hitbox { x: (x * ppp).round() as i32, y: (y * ppp).round() as i32, w: (w * ppp).round() as i32, h: (h * ppp).round() as i32, hit });
        view.hover == Some(hitboxes.len() - 1)
    };

    let mut y = PAD;
    if view.unlocked {
        // The header: the channel, then lock, disconnect, deafen and mute (right to left).
        fill_rounded_rect(&mut pixmap, tf, (PAD, y, width, HEADER_H), 8.0, [17, 18, 20, 238]);
        stroke_rounded_rect(&mut pixmap, tf, (PAD, y, width, HEADER_H), 8.0, 1.0, [255, 255, 255, 38]);
        let size = 22.0;
        let mut x = PAD + width - 6.0 - size;
        let by = y + (HEADER_H - size) / 2.0;
        let (white, grey) = (Color32::WHITE, Color32::from_rgb(0xdb, 0xde, 0xe1));
        let quiet = ([255, 255, 255, 18], [255, 255, 255, 42]);
        let alarm = ([210, 45, 57, 50], [210, 45, 57, 90]);
        let buttons = [
            (Hit::Lock, icon::LOCK, grey, ([255, 255, 255, 16], [255, 255, 255, 42])),
            (Hit::Disconnect, HANG_UP, RED, ([210, 45, 57, 45], [210, 45, 57, 110])),
            (Hit::Deafen, if view.deafened { icon::DEAFENED } else { icon::HEADPHONES }, if view.deafened { RED } else { white }, if view.deafened { alarm } else { quiet }),
            (Hit::Mute, if view.muted { icon::MIC_OFF } else { icon::MIC }, if view.muted { RED } else { white }, if view.muted { alarm } else { quiet }),
        ];
        for (hit, glyph, fg, (fill, hover_fill)) in buttons {
            let hovered = hitbox(&mut hitboxes, (x, by, size, size), hit);
            fill_rounded_rect(&mut pixmap, tf, (x, by, size, size), 6.0, if hovered { hover_fill } else { fill });
            let g = layout(glyph.into(), icon_font(12.5), fg);
            texts.push(Text { x: x + (size - g.size().x) / 2.0, y: by + (size - g.size().y) / 2.0, galley: g, clip: None });
            x -= size + 4.0;
        }
        let title = layout(view.title.clone(), bold_font(12.5), Color32::WHITE);
        texts.push(Text { x: PAD + 10.0, y: y + (HEADER_H - title.size().y) / 2.0, galley: title, clip: Some(x + size - 6.0) });
        y += header_h;
    }

    for (row, l) in view.rows.iter().zip(rows) {
        let (cx, cy, r) = (PAD + av_size / 2.0, y + row_h / 2.0, av_size / 2.0);
        let green = [VOICE_GREEN.r(), VOICE_GREEN.g(), VOICE_GREEN.b()];
        if row.speaking {
            fill_circle(&mut pixmap, tf, cx, cy, r + 3.0, [green[0], green[1], green[2], 60]);
        }
        match avatar_of(&row.id) {
            Some(av) => pixmap.draw_pixmap(((cx - r) * ppp).round() as i32, ((cy - r) * ppp).round() as i32, av.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None),
            None => {
                let c = TILE_COLORS[(row.id.0 >> 22) as usize % TILE_COLORS.len()];
                fill_circle(&mut pixmap, tf, cx, cy, r, [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]);
            }
        }
        if row.speaking {
            stroke_circle(&mut pixmap, tf, cx, cy, r + 1.0, 2.0, [green[0], green[1], green[2], 255]);
        }
        if let Some(g) = l.initial {
            texts.push(Text { x: cx - g.size().x / 2.0, y: cy - g.size().y / 2.0, galley: g, clip: None });
        }
        if l.pill_w > 0.0 {
            let (px, py) = (PAD + av_size + 6.0, y + (row_h - pill_h) / 2.0);
            fill_rounded_rect(&mut pixmap, tf, (px, py, l.pill_w, pill_h), 6.0, if row.speaking { [11, 12, 14, 196] } else { [11, 12, 14, 150] });
            if row.speaking {
                stroke_rounded_rect(&mut pixmap, tf, (px, py, l.pill_w, pill_h), 6.0, 1.0, [green[0], green[1], green[2], 120]);
            }
            let mut right = px + l.pill_w - 6.0;
            if let Some(g) = l.live {
                let (lw, lh) = (g.size().x + 10.0, g.size().y + 3.0);
                let (lx, ly) = (right - lw, py + (pill_h - lh) / 2.0);
                // Unlocked, someone else's LIVE tag opens their stream.
                let hovered = view.unlocked && !row.me && hitbox(&mut hitboxes, (lx, ly, lw, lh), Hit::Watch(row.id));
                fill_rounded_rect(&mut pixmap, tf, (lx, ly, lw, lh), 4.0, if hovered { [255, 92, 95, 255] } else { [237, 66, 69, 255] });
                texts.push(Text { x: lx + 5.0, y: ly + 1.5, galley: g, clip: None });
                right = lx - 5.0;
            }
            if let Some(g) = l.mark {
                let gx = right - g.size().x;
                texts.push(Text { x: gx, y: py + (pill_h - g.size().y) / 2.0, galley: g, clip: None });
                right = gx - 4.0;
            }
            if let Some(g) = l.name {
                texts.push(Text { x: px + 8.0, y: py + (pill_h - g.size().y) / 2.0, galley: g, clip: Some(right) });
            }
        }
        y += row_h + ROW_GAP;
    }
    if let Some(g) = more {
        let x = PAD + av_size + 6.0;
        fill_rounded_rect(&mut pixmap, tf, (x, y, g.size().x + 14.0, 20.0), 6.0, [11, 12, 14, 150]);
        texts.push(Text { x: x + 7.0, y: y + (20.0 - g.size().y) / 2.0, galley: g, clip: None });
    }

    // Text last, read straight from egui's font atlas (locked once, not copied).
    let atlas = ctx.fonts(|f| f.texture_atlas());
    let atlas = atlas.lock();
    for t in &texts {
        draw_galley(&mut pixmap, atlas.image(), &t.galley, t.x, t.y, ppp, t.clip);
    }
    drop(atlas);

    // tiny-skia is premultiplied RGBA; UpdateLayeredWindow wants premultiplied BGRA.
    let mut bgra = pixmap.take();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(win::Surface { bgra, width: px_w as i32, height: px_h as i32, hitboxes })
}

/// Copy a galley's glyphs from egui's font atlas onto the picture, in their
/// own colour, cut off at `clip` (points) on the right.
fn draw_galley(px: &mut tiny_skia::Pixmap, atlas: &egui::FontImage, galley: &Galley, ox: f32, oy: f32, ppp: f32, clip: Option<f32>) {
    let [fw, fh] = atlas.size;
    let [pw, ph] = [px.width() as i32, px.height() as i32];
    let clip_x = clip.map_or(pw, |m| (m * ppp).floor() as i32).min(pw);
    let data = px.data_mut();
    for row in &galley.rows {
        let verts = &row.visuals.mesh.vertices;
        let Some(glyphs) = verts.get(row.visuals.glyph_vertex_range.clone()) else { continue };
        // Each glyph is a quad: left top, right top, left bottom, right bottom.
        for quad in glyphs.chunks_exact(4) {
            let (a, b) = (&quad[0], &quad[3]);
            // (RustCord's epaint marks some glyphs with a negative v.)
            let (u0, u1, v0, v1) = (a.uv.x, b.uv.x, a.uv.y.abs(), b.uv.y.abs());
            let x0 = ((ox + a.pos.x) * ppp).round() as i32;
            let y0 = ((oy + a.pos.y) * ppp).round() as i32;
            let (qw, qh) = ((((ox + b.pos.x) * ppp).round() as i32 - x0).max(1), (((oy + b.pos.y) * ppp).round() as i32 - y0).max(1));
            let [sr, sg, sb, sa] = a.color.to_srgba_unmultiplied().map(u32::from);
            for dy in 0..qh {
                let py = y0 + dy;
                if !(0..ph).contains(&py) {
                    continue;
                }
                let ty = ((v0 + (dy as f32 + 0.5) / qh as f32 * (v1 - v0)) as usize).min(fh - 1);
                for dx in 0..qw {
                    let px_x = x0 + dx;
                    if !(0..clip_x).contains(&px_x) {
                        continue;
                    }
                    let tx = ((u0 + (dx as f32 + 0.5) / qw as f32 * (u1 - u0)) as usize).min(fw - 1);
                    let coverage = u32::from(atlas.pixels[ty * fw + tx]);
                    if coverage == 0 {
                        continue;
                    }
                    let a = (sa * coverage + 127) / 255;
                    let i = ((py * pw + px_x) * 4) as usize;
                    let over = |src: u32, dst: u8| ((src * a + 127) / 255 + (u32::from(dst) * (255 - a) + 127) / 255).min(255) as u8;
                    data[i] = over(sr, data[i]);
                    data[i + 1] = over(sg, data[i + 1]);
                    data[i + 2] = over(sb, data[i + 2]);
                    data[i + 3] = (a + (u32::from(data[i + 3]) * (255 - a) + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

fn paint(c: [u8; 4]) -> tiny_skia::Paint<'static> {
    let mut p = tiny_skia::Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

fn rounded_rect((x, y, w, h): (f32, f32, f32, f32), r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = r * 0.552_284_8;
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill_rounded_rect(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, rect: (f32, f32, f32, f32), r: f32, c: [u8; 4]) {
    if let Some(path) = rounded_rect(rect, r) {
        px.fill_path(&path, &paint(c), tiny_skia::FillRule::Winding, tf, None);
    }
}

fn stroke_rounded_rect(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, rect: (f32, f32, f32, f32), r: f32, width: f32, c: [u8; 4]) {
    if let Some(path) = rounded_rect(rect, r) {
        px.stroke_path(&path, &paint(c), &tiny_skia::Stroke { width, ..Default::default() }, tf, None);
    }
}

fn fill_circle(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, cx: f32, cy: f32, r: f32, c: [u8; 4]) {
    if let Some(path) = tiny_skia::PathBuilder::from_circle(cx, cy, r) {
        px.fill_path(&path, &paint(c), tiny_skia::FillRule::Winding, tf, None);
    }
}

fn stroke_circle(px: &mut tiny_skia::Pixmap, tf: tiny_skia::Transform, cx: f32, cy: f32, r: f32, width: f32, c: [u8; 4]) {
    if let Some(path) = tiny_skia::PathBuilder::from_circle(cx, cy, r) {
        px.stroke_path(&path, &paint(c), &tiny_skia::Stroke { width, ..Default::default() }, tf, None);
    }
}

/// The overlay's window and the thread that owns it.
mod win {
    use super::{Hit, Hitbox};
    use eframe::egui;
    use std::cell::RefCell;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey, MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// "Commands are waiting" (posted by RustCord's frame).
    const WM_COMMANDS: u32 = WM_APP + 1;
    const HOTKEY: i32 = 1;
    /// A window that came to the front and wasn't a game is looked at once
    /// more this much later (a game's window often fills the screen only
    /// after it appears).
    const RECHECK: usize = 1;
    const RECHECK_MS: u32 = 2000;
    const EX_STYLE: u32 = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

    /// What the overlay's thread needs from the settings.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub struct Config {
        pub only_in_games: bool,
        /// The lock shortcut: a virtual key and RegisterHotKey's modifiers.
        pub key: u32,
        pub mods: u32,
        /// Where it goes (screen pixels; kept on the screen it's on).
        pub pos: (i32, i32),
    }

    /// A picture of the overlay: premultiplied BGRA rows, and where its buttons are.
    pub struct Surface {
        pub bgra: Vec<u8>,
        pub width: i32,
        pub height: i32,
        pub hitboxes: Vec<Hitbox>,
    }

    pub enum Cmd {
        Config(Config),
        Surface(Surface),
        Unlock(bool),
    }

    /// What the overlay tells RustCord.
    pub enum Event {
        /// It is on screen (or about to be), so pictures are worth drawing.
        Showing(bool),
        Unlocked(bool),
        /// The button or LIVE tag under the pointer.
        Hover(Option<usize>),
        /// Dragged here (screen pixels).
        Moved(i32, i32),
        /// Another app has the lock shortcut.
        ShortcutTaken(bool),
        Clicked(Hit),
    }

    /// RustCord's end: dropping it closes the window and ends the thread.
    pub struct Handle {
        commands: Sender<Cmd>,
        pub events: Receiver<Event>,
        shared: Arc<Shared>,
    }

    #[derive(Default)]
    struct Shared {
        /// The window, once it exists.
        hwnd: AtomicIsize,
        /// Asked to close (maybe before the window existed).
        quit: AtomicBool,
    }

    impl Handle {
        pub fn start(ctx: egui::Context) -> Self {
            let (commands, inbox) = mpsc::channel();
            let (outbox, events) = mpsc::channel();
            let shared = Arc::new(Shared::default());
            let theirs = shared.clone();
            if let Err(e) = std::thread::Builder::new().name("rustcord-overlay".into()).spawn(move || run(ctx, inbox, outbox, &theirs)) {
                log::warn!("overlay: couldn't start: {e}");
            }
            Self { commands, events, shared }
        }

        pub fn send(&self, cmd: Cmd) {
            if self.commands.send(cmd).is_ok() {
                self.post(WM_COMMANDS);
            }
        }

        /// (Before the window exists, nothing is posted: the thread reads its
        /// commands once it has made the window.)
        fn post(&self, msg: u32) {
            let hwnd = self.shared.hwnd.load(SeqCst);
            if hwnd != 0 {
                unsafe { PostMessageW(hwnd as HWND, msg, 0, 0) };
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            self.shared.quit.store(true, SeqCst);
            self.post(WM_CLOSE);
        }
    }

    thread_local! {
        static THREAD: RefCell<Option<Thread>> = const { RefCell::new(None) };
    }

    /// The thread's state, from its window procedure and event hook. (A call
    /// made while it's in use, by Windows calling back in, is left to Windows.)
    fn with<R>(f: impl FnOnce(&mut Thread) -> R) -> Option<R> {
        THREAD.with(|cell| {
            let mut guard = cell.try_borrow_mut().ok()?;
            guard.as_mut().map(f)
        })
    }

    fn run(ctx: egui::Context, commands: Receiver<Cmd>, events: Sender<Event>, shared: &Shared) {
        let Some(hwnd) = create_window() else {
            log::warn!("overlay: couldn't create its window");
            return;
        };
        THREAD.with(|t| *t.borrow_mut() = Some(Thread::new(hwnd, ctx, commands, events)));
        shared.hwnd.store(hwnd as isize, SeqCst);
        if shared.quit.load(SeqCst) {
            unsafe { DestroyWindow(hwnd) };
        } else {
            log::info!("overlay: started");
            // Told when another window comes to the front, on this thread
            // (out of context: nothing is loaded into other apps).
            let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
            with(|t| {
                t.foreground_changed(unsafe { GetForegroundWindow() });
                t.commands();
            });
            let mut msg: MSG = unsafe { zeroed() };
            while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if !hook.is_null() {
                unsafe { UnhookWinEvent(hook) };
            }
            log::info!("overlay: closed");
        }
        THREAD.with(|t| t.borrow_mut().take());
    }

    fn create_window() -> Option<HWND> {
        let class: Vec<u16> = "RustCordOverlay".encode_utf16().chain([0]).collect();
        unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wnd_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: class.as_ptr(),
                ..zeroed()
            };
            // (Fails harmlessly when an earlier call registered it.)
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(EX_STYLE | WS_EX_TRANSPARENT, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), instance, null());
            (!hwnd.is_null()).then_some(hwnd)
        }
    }

    /// The picture's pixels, kept in a DIB for UpdateLayeredWindow.
    struct Bitmap {
        dc: HDC,
        bitmap: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u8,
        width: i32,
        height: i32,
    }

    impl Bitmap {
        fn new(width: i32, height: i32) -> Option<Self> {
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                if dc.is_null() {
                    return None;
                }
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        // (Negative: rows top down.)
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..zeroed()
                    },
                    ..zeroed()
                };
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let old = SelectObject(dc, bitmap);
                Some(Self { dc, bitmap, old, bits: bits.cast(), width, height })
            }
        }
    }

    impl Drop for Bitmap {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bitmap);
                DeleteDC(self.dc);
            }
        }
    }

    #[derive(Clone, Copy)]
    struct Drag {
        cursor: POINT,
        window: (i32, i32),
    }

    struct Thread {
        hwnd: HWND,
        ctx: egui::Context,
        commands: Receiver<Cmd>,
        events: Sender<Event>,
        config: Option<Config>,
        unlocked: bool,
        /// The window in front, and whether it's a game.
        foreground: HWND,
        game: bool,
        /// It should be on screen (what RustCord was last told).
        showing: bool,
        /// The window is shown.
        shown: bool,
        /// The picture or its place changed since it was last put on screen.
        stale: bool,
        /// The lock shortcut as registered with Windows.
        hotkey: Option<(u32, u32)>,
        shortcut_taken: bool,
        bitmap: Option<Bitmap>,
        hitboxes: Vec<Hitbox>,
        hover: Option<usize>,
        /// Windows tells the window when the pointer leaves it.
        tracking: bool,
        drag: Option<Drag>,
        /// Program paths of windows that came to the front: ((window, process), lower-case path).
        programs: Vec<((isize, u32), Option<String>)>,
    }

    impl Thread {
        fn new(hwnd: HWND, ctx: egui::Context, commands: Receiver<Cmd>, events: Sender<Event>) -> Self {
            Self {
                hwnd,
                ctx,
                commands,
                events,
                config: None,
                unlocked: false,
                foreground: null_mut(),
                game: false,
                showing: false,
                shown: false,
                stale: false,
                hotkey: None,
                shortcut_taken: false,
                bitmap: None,
                hitboxes: Vec::new(),
                hover: None,
                tracking: false,
                drag: None,
                programs: Vec::new(),
            }
        }

        fn emit(&self, event: Event) {
            if self.events.send(event).is_ok() {
                self.ctx.request_repaint();
            }
        }

        fn commands(&mut self) {
            let mut surface = None;
            while let Ok(cmd) = self.commands.try_recv() {
                match cmd {
                    Cmd::Config(c) => {
                        let old = self.config.replace(c);
                        if old.map(|o| o.pos) != Some(c.pos) {
                            self.stale = true;
                        }
                        // "Only show in games" just turned on: look at what's in front.
                        if c.only_in_games && !old.is_some_and(|o| o.only_in_games) {
                            self.game = self.is_game(self.foreground);
                        }
                    }
                    // (Only the newest picture matters.)
                    Cmd::Surface(s) => surface = Some(s),
                    Cmd::Unlock(on) => self.set_unlocked(on),
                }
            }
            if let Some(s) = surface {
                self.take_surface(s);
            }
            self.update();
        }

        fn take_surface(&mut self, s: Surface) {
            let len = (s.width * s.height * 4) as usize;
            if s.bgra.len() != len {
                return;
            }
            if self.bitmap.as_ref().is_none_or(|b| (b.width, b.height) != (s.width, s.height)) {
                self.bitmap = Bitmap::new(s.width, s.height);
            }
            let Some(b) = &self.bitmap else { return };
            unsafe { std::ptr::copy_nonoverlapping(s.bgra.as_ptr(), b.bits, len) };
            self.hitboxes = s.hitboxes;
            if self.hover.is_some_and(|i| i >= self.hitboxes.len()) {
                self.set_hover(None);
            }
            self.stale = true;
        }

        /// Show, hide or redraw the window, and hold the lock shortcut only
        /// while it is on screen.
        fn update(&mut self) {
            let Some(config) = self.config else { return };
            let showing = self.unlocked || !config.only_in_games || self.game;
            if showing != self.showing {
                self.showing = showing;
                self.emit(Event::Showing(showing));
            }
            self.register_shortcut(showing.then_some((config.key, config.mods)));
            if !showing {
                self.hide();
            } else if self.stale || !self.shown {
                self.present();
            }
        }

        fn register_shortcut(&mut self, want: Option<(u32, u32)>) {
            if self.hotkey == want {
                return;
            }
            if self.hotkey.take().is_some() {
                unsafe { UnregisterHotKey(self.hwnd, HOTKEY) };
            }
            let Some((key, mods)) = want else { return };
            let ok = unsafe { RegisterHotKey(self.hwnd, HOTKEY, mods | MOD_NOREPEAT, key) } != 0;
            if ok {
                self.hotkey = want;
            }
            if self.shortcut_taken == ok {
                self.shortcut_taken = !ok;
                if !ok {
                    log::info!("overlay: another app has the lock shortcut");
                }
                self.emit(Event::ShortcutTaken(!ok));
            }
        }

        fn present(&mut self) {
            let (Some(config), Some(b)) = (self.config, &self.bitmap) else { return };
            let (x, y) = place(config.pos, (b.width, b.height));
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let ok = unsafe { UpdateLayeredWindow(self.hwnd, null_mut(), &POINT { x, y }, &SIZE { cx: b.width, cy: b.height }, b.dc, &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA) } != 0;
            if !ok {
                log::warn!("overlay: UpdateLayeredWindow failed");
            }
            self.stale = false;
            if !self.shown {
                self.shown = true;
                unsafe { ShowWindow(self.hwnd, SW_SHOWNA) };
                self.keep_on_top();
            }
        }

        fn hide(&mut self) {
            if self.shown {
                self.shown = false;
                unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            }
            if self.drag.take().is_some() {
                unsafe { ReleaseCapture() };
            }
            self.set_hover(None);
        }

        fn keep_on_top(&self) {
            unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER) };
        }

        /// Unlocked, the overlay takes the pointer (clicks no longer pass through).
        fn set_unlocked(&mut self, on: bool) {
            if on == self.unlocked {
                return;
            }
            self.unlocked = on;
            let ex = if on { EX_STYLE } else { EX_STYLE | WS_EX_TRANSPARENT };
            unsafe {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex as i32);
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
            }
            if !on {
                self.set_hover(None);
            }
            self.emit(Event::Unlocked(on));
        }

        fn set_hover(&mut self, hover: Option<usize>) {
            if hover != self.hover {
                self.hover = hover;
                self.emit(Event::Hover(hover));
            }
        }

        fn foreground_changed(&mut self, window: HWND) {
            self.foreground = window;
            unsafe { KillTimer(self.hwnd, RECHECK) };
            if self.config.is_some_and(|c| c.only_in_games) {
                self.game = self.is_game(window);
                if !self.game && !window.is_null() {
                    unsafe { SetTimer(self.hwnd, RECHECK, RECHECK_MS, None) };
                }
            }
            // (A game may have put itself on top.)
            if self.shown {
                self.keep_on_top();
            }
            self.update();
        }

        fn recheck(&mut self) {
            unsafe { KillTimer(self.hwnd, RECHECK) };
            if self.config.is_some_and(|c| c.only_in_games) && unsafe { GetForegroundWindow() } == self.foreground {
                self.game = self.is_game(self.foreground);
                self.update();
            }
        }

        fn is_game(&mut self, window: HWND) -> bool {
            if window.is_null() || window == self.hwnd {
                return false;
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            // RustCord itself (its window, the login page) isn't a game.
            if pid == 0 || pid == unsafe { GetCurrentProcessId() } || unsafe { IsWindowVisible(window) == 0 || IsIconic(window) != 0 } {
                return false;
            }
            let class = window_class(window);
            if SHELL_CLASSES.contains(&class.as_str()) {
                return false;
            }
            // A game engine's window: no need to look at the program.
            if GAME_CLASSES.contains(&class.as_str()) {
                return true;
            }
            let fills = fills_screen(window);
            classify(self.program(window, pid), fills)
        }

        /// The program behind a window, looked up once per window.
        fn program(&mut self, window: HWND, pid: u32) -> Option<&str> {
            let key = (window as isize, pid);
            let i = match self.programs.iter().position(|(k, _)| *k == key) {
                Some(i) => i,
                None => {
                    if self.programs.len() >= 16 {
                        self.programs.remove(0);
                    }
                    self.programs.push((key, program_path(pid)));
                    self.programs.len() - 1
                }
            };
            self.programs[i].1.as_deref()
        }

        fn mouse_move(&mut self, x: i32, y: i32) {
            if let Some(d) = self.drag {
                let mut cursor = POINT { x: 0, y: 0 };
                unsafe { GetCursorPos(&mut cursor) };
                let (Some(config), Some(b)) = (&mut self.config, &self.bitmap) else { return };
                config.pos = place((d.window.0 + cursor.x - d.cursor.x, d.window.1 + cursor.y - d.cursor.y), (b.width, b.height));
                unsafe { SetWindowPos(self.hwnd, null_mut(), config.pos.0, config.pos.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
                return;
            }
            if !self.tracking {
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                self.tracking = unsafe { TrackMouseEvent(&mut track) } != 0;
            }
            let hit = if self.unlocked { hit_at(&self.hitboxes, x, y) } else { None };
            self.set_hover(hit);
        }

        fn mouse_down(&mut self, x: i32, y: i32) {
            match hit_at(&self.hitboxes, x, y).map(|i| self.hitboxes[i].hit) {
                Some(Hit::Lock) => {
                    self.set_unlocked(false);
                    self.update();
                }
                Some(hit) => self.emit(Event::Clicked(hit)),
                None if self.unlocked => {
                    let mut cursor = POINT { x: 0, y: 0 };
                    let mut r: RECT = unsafe { zeroed() };
                    unsafe {
                        GetCursorPos(&mut cursor);
                        GetWindowRect(self.hwnd, &mut r);
                        SetCapture(self.hwnd);
                    }
                    self.drag = Some(Drag { cursor, window: (r.left, r.top) });
                }
                None => {}
            }
        }

        fn mouse_up(&mut self) {
            if self.drag.take().is_some() {
                unsafe { ReleaseCapture() };
                if let Some(c) = self.config {
                    self.emit(Event::Moved(c.pos.0, c.pos.1));
                }
            }
        }

        fn set_cursor(&self) -> bool {
            if !self.unlocked {
                return false;
            }
            unsafe { SetCursor(LoadCursorW(null_mut(), if self.hover.is_some() { IDC_HAND } else { IDC_SIZEALL })) };
            true
        }

        fn close(&mut self) {
            self.register_shortcut(None);
            unsafe { KillTimer(self.hwnd, RECHECK) };
        }
    }

    unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, window: HWND, _: i32, _: i32, _: u32, _: u32) {
        with(|t| t.foreground_changed(window));
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let (x, y) = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
        let handled = match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            WM_SETCURSOR if (lp & 0xffff) as u32 == HTCLIENT => with(|t| t.set_cursor()).unwrap_or(false),
            WM_COMMANDS => with(Thread::commands).is_some(),
            WM_HOTKEY if wp == HOTKEY as usize => with(|t| {
                t.set_unlocked(!t.unlocked);
                t.update();
            })
            .is_some(),
            WM_TIMER if wp == RECHECK => with(Thread::recheck).is_some(),
            WM_MOUSEMOVE => with(|t| t.mouse_move(x, y)).is_some(),
            WM_MOUSELEAVE => with(|t| {
                t.tracking = false;
                t.set_hover(None);
            })
            .is_some(),
            WM_LBUTTONDOWN => with(|t| t.mouse_down(x, y)).is_some(),
            WM_LBUTTONUP | WM_CAPTURECHANGED => with(Thread::mouse_up).is_some(),
            WM_CLOSE => {
                with(Thread::close);
                unsafe { DestroyWindow(hwnd) };
                true
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                true
            }
            _ => false,
        };
        match (handled, msg) {
            (true, WM_SETCURSOR) => 1,
            (true, _) => 0,
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    fn hit_at(hitboxes: &[Hitbox], x: i32, y: i32) -> Option<usize> {
        hitboxes.iter().position(|b| (b.x..b.x + b.w).contains(&x) && (b.y..b.y + b.h).contains(&y))
    }

    fn monitor_rect(monitor: HMONITOR) -> Option<RECT> {
        if monitor.is_null() {
            return None;
        }
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..unsafe { zeroed() } };
        (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info.rcMonitor)
    }

    /// Where a window of `size` at `pos` goes: kept on the screen it's on
    /// (or nearest to), whichever screen that is.
    fn place(pos: (i32, i32), size: (i32, i32)) -> (i32, i32) {
        let rect = RECT { left: pos.0, top: pos.1, right: pos.0 + size.0, bottom: pos.1 + size.1 };
        match monitor_rect(unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) }) {
            Some(screen) => keep_inside(pos, size, screen),
            None => pos,
        }
    }

    pub(super) fn keep_inside((x, y): (i32, i32), (w, h): (i32, i32), screen: RECT) -> (i32, i32) {
        (x.min(screen.right - w).max(screen.left), y.min(screen.bottom - h).max(screen.top))
    }

    fn window_class(window: HWND) -> String {
        let mut buf = [0u16; 128];
        let n = unsafe { GetClassNameW(window, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    /// A window that covers its whole screen without a frame (fullscreen or
    /// borderless), and isn't just a maximized app.
    fn fills_screen(window: HWND) -> bool {
        let mut r: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(window, &mut r) == 0 || IsZoomed(window) != 0 } {
            return false;
        }
        let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
        let framed = style & WS_THICKFRAME != 0 && style & WS_CAPTION != 0;
        let Some(m) = monitor_rect(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }) else { return false };
        !framed && r.left <= m.left + 2 && r.top <= m.top + 2 && r.right >= m.right - 2 && r.bottom >= m.bottom - 2
    }

    /// A process's program path, in lower case. (Only "limited information"
    /// is asked for, which Windows gives about any process.)
    fn program_path(pid: u32) -> Option<String> {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } != 0;
        unsafe { CloseHandle(process) };
        (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
    }

    /// The desktop, the taskbar and the like.
    const SHELL_CLASSES: &[&str] = &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "Windows.UI.Core.CoreWindow"];

    /// Windows of game engines.
    const GAME_CLASSES: &[&str] = &["SDL_app", "UnityWndClass", "UnrealWindow", "GLFW30", "LWJGL", "Valve001", "RiotWindowClass", "CryENGINE", "grcWindow", "RobloxWin", "Cocos2dx"];

    /// Apps that are no games, even fullscreen: browsers, editors, players,
    /// chat and game launchers.
    const NOT_GAMES: &[&str] = &[
        "explorer.exe", "discord.exe", "discordptb.exe", "discordcanary.exe", "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe",
        "opera_gx.exe", "vivaldi.exe", "arc.exe", "code.exe", "devenv.exe", "cursor.exe", "telegram.exe", "whatsapp.exe", "slack.exe", "teams.exe",
        "ms-teams.exe", "zoom.exe", "spotify.exe", "vlc.exe", "mpv.exe", "mpc-hc64.exe", "mpc-be64.exe", "potplayermini64.exe", "wmplayer.exe",
        "powerpnt.exe", "obs64.exe", "steam.exe", "steamwebhelper.exe", "epicgameslauncher.exe", "riotclientux.exe", "battle.net.exe",
        "galaxyclient.exe", "upc.exe", "eadesktop.exe", "taskmgr.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "windowsterminal.exe",
        "applicationframehost.exe", "lockapp.exe",
    ];

    /// Folders games are installed in.
    const GAME_FOLDERS: &[&str] = &[
        "\\steamapps\\", "\\epic games\\", "\\riot games\\", "\\xboxgames\\", "\\gog galaxy\\games\\", "\\ubisoft game launcher\\games\\",
        "\\ea games\\", "\\origin games\\", "\\roblox\\versions\\", "\\bloxstrap\\versions\\", "\\.minecraft\\", "\\hoyoplay\\games\\",
        "\\wargaming.net\\", "\\games\\",
    ];

    /// Games known by their program.
    const GAME_EXES: &[&str] = &[
        "javaw.exe", "robloxplayerbeta.exe", "geometrydash.exe", "cs2.exe", "dota2.exe", "osu!.exe", "minecraft.windows.exe", "gta5.exe",
        "r5apex.exe", "eldenring.exe", "overwatch.exe", "hl2.exe", "tf_win64.exe",
    ];

    /// Whether the app in front is a game, from its program's path (lower
    /// case; `None` when Windows won't say, as for some anti-cheat protected
    /// games) and whether its window fills the screen without a frame.
    pub(super) fn classify(path: Option<&str>, fills_screen: bool) -> bool {
        let exe = path.and_then(|p| p.rsplit(['\\', '/']).next()).unwrap_or("");
        if NOT_GAMES.contains(&exe) {
            return false;
        }
        path.is_some_and(|p| GAME_FOLDERS.iter().any(|d| p.contains(d))) || GAME_EXES.contains(&exe) || fills_screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_need_a_modifier_unless_an_f_key() {
        assert_eq!(combo(0xc0, MOD_SHIFT), Some((0xc0, MOD_SHIFT)));
        assert_eq!(combo(0x78, 0), Some((0x78, 0)));
        // A letter or Space alone would be taken from every app.
        assert_eq!(combo(0x41, 0), None);
        assert_eq!(combo(0x20, 0), None);
        assert_eq!(shortcut_keys(0xc0, MOD_SHIFT), ["SHIFT", "`"]);
        assert_eq!(shortcut_keys(0x4f, MOD_CONTROL | MOD_ALT), ["CTRL", "ALT", "O"]);
    }

    #[test]
    fn overlay_stays_on_its_screen() {
        use windows_sys::Win32::Foundation::RECT;
        let second = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };
        assert_eq!(win::keep_inside((2000, 100), (200, 300), second), (2000, 100));
        assert_eq!(win::keep_inside((3800, 1000), (200, 300), second), (3640, 780));
        assert_eq!(win::keep_inside((1800, -50), (200, 300), second), (1920, 0));
    }

    #[test]
    fn games_are_told_from_other_apps() {
        assert!(!win::classify(Some(r"c:\program files\google\chrome\application\chrome.exe"), true));
        assert!(!win::classify(Some(r"c:\program files (x86)\steam\steam.exe"), true));
        assert!(!win::classify(Some(r"c:\windows\notepad.exe"), false));
        assert!(win::classify(Some(r"d:\steamlibrary\steamapps\common\game\game.exe"), false));
        assert!(win::classify(Some(r"d:\games\mygame\game.exe"), false));
        assert!(win::classify(Some(r"c:\users\u\appdata\local\roblox\versions\v1\robloxplayerbeta.exe"), false));
        // Anti-cheat may hide the program: fullscreen without a frame counts.
        assert!(win::classify(None, true));
        assert!(!win::classify(None, false));
    }

    #[test]
    fn overlay_draws_text_on_a_see_through_picture() {
        let ctx = egui::Context::default();
        crate::style::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let row = |id, name: &str, speaking, muted, streaming, me| Row { id: Id(id), name: name.into(), speaking, muted, deafened: false, streaming, me };
        let view = View {
            title: "General".into(),
            rows: vec![row(1, "Alice", true, false, true, false), row(2, "Bob", false, true, false, true)],
            extra: 1,
            unlocked: true,
            muted: false,
            deafened: false,
            hover: None,
            names: OverlayNames::Always,
            large: false,
            ppp: 1.0,
        };
        let s = render(&ctx, &view, &HashMap::new()).expect("a picture");
        assert!(s.width > 200 && s.height > 100);
        assert_eq!(s.bgra.len(), (s.width * s.height * 4) as usize);
        // The corner is see-through.
        assert_eq!(s.bgra[3], 0);
        let white = s.bgra.chunks_exact(4).filter(|p| p[0] > 210 && p[1] > 210 && p[2] > 210 && p[3] > 200).count();
        assert!(white > 40, "text drawn: {white} white pixels");
        // The header's four buttons and Alice's LIVE tag.
        assert_eq!(s.hitboxes.len(), 5);
        assert_eq!(s.hitboxes[4].hit, Hit::Watch(Id(1)));
    }
}
