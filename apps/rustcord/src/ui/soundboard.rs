//! Discord's soundboard: the picker (call bar / Voice Connected panel), sending
//! a sound to the call, and playing the sounds people send
//! (VOICE_CHANNEL_EFFECT_SEND). Sounds aren't part of the voice stream: every
//! client downloads and plays them itself, so without this RustCord users heard
//! nothing when someone used the soundboard.

use super::SizedOffScreen;
use crate::app::RustCord;
use crate::style::{bold_font, icon, icon_font, overlay, Theme};
use discord::model::Id;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Frame, Margin, Order, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Segoe Fluent "Audio" (a speaker with waves): the soundboard button.
pub const SOUNDBOARD: &str = "\u{E995}";
/// Temp data: the voice panel's soundboard button, as last drawn.
pub const BUTTON_RECT: &str = "voice_panel_soundboard_rect";
const PICKER_W: f32 = 500.0;
const PICKER_H: f32 = 480.0;
/// Discord's USE_EXTERNAL_SOUNDS: other servers' sounds in this server's calls.
const USE_EXTERNAL_SOUNDS: u64 = 1 << 45;

#[derive(Clone, Debug)]
pub struct Sound {
    pub id: Id,
    pub name: String,
    /// Discord's per-sound volume (0–1).
    pub volume: f32,
    pub emoji_id: Option<Id>,
    pub emoji_name: Option<String>,
    /// `None` for Discord's default sounds.
    pub guild: Option<Id>,
    pub available: bool,
}

impl Sound {
    fn parse(v: &Value, guild: Option<Id>) -> Option<Sound> {
        Some(Sound {
            id: Id::from_value(&v["sound_id"])?,
            name: v["name"].as_str().unwrap_or("Sound").to_string(),
            volume: v["volume"].as_f64().unwrap_or(1.0) as f32,
            emoji_id: Id::from_value(&v["emoji_id"]),
            emoji_name: v["emoji_name"].as_str().filter(|s| !s.is_empty()).map(String::from),
            guild: guild.or_else(|| Id::from_value(&v["guild_id"])),
            available: v["available"].as_bool().unwrap_or(true),
        })
    }

    pub fn url(id: Id) -> String {
        format!("https://cdn.discordapp.com/soundboard-sounds/{id}")
    }
}

#[derive(Default)]
pub struct Soundboard {
    /// The picker: the button it hangs from and the frame it opened.
    pub open: Option<(Rect, u64)>,
    pub search: String,
    /// Each server's sounds (SOUNDBOARD_SOUNDS), once asked for.
    pub guild_sounds: HashMap<Id, Vec<Sound>>,
    pub requested: bool,
    /// Downloads to play when they land: URL → volume.
    pub pending: HashMap<String, f32>,
    /// The last sound you sent, so its echo from the gateway doesn't play twice.
    last_sent: Option<(Id, Instant)>,
    volume_open: bool,
    /// Your entrance sound, waiting for the server's sounds to arrive:
    /// (call channel, sound, the server it's from (0: Discord's), asked at).
    entrance: Option<(Id, Id, Id, Instant)>,
    /// "Join Without Entrance Sound": the channel joined that way (Discord's
    /// tempMutedChannel), so its first connect stays quiet.
    pub quiet_join: Option<Id>,
    /// The picker is choosing an entrance sound for this server (0: All
    /// Servers) instead of playing one.
    choose_for: Option<Id>,
}

/// Look up a sound among Discord's (`from` 0) or a server's.
fn find_sound<'a>(defaults: &'a [Sound], guild_sounds: &'a HashMap<Id, Vec<Sound>>, id: Id, from: Id) -> Option<&'a Sound> {
    if from == Id(0) { defaults.iter().find(|s| s.id == id) } else { guild_sounds.get(&from)?.iter().find(|s| s.id == id) }
}

impl RustCord {
    pub fn soundboard_open(&self) -> bool {
        self.soundboard.open.is_some()
    }

    pub fn soundboard_anchor(&mut self, anchor: Rect) {
        if let Some(o) = self.soundboard.open.as_mut() {
            if o.0.center().distance(anchor.center()) < 400.0 {
                o.0 = anchor;
            }
        }
    }

    /// The soundboard button: open the picker above it (or close it).
    pub fn toggle_soundboard(&mut self, anchor: Rect) {
        if self.soundboard.open.take().is_some() {
            return;
        }
        self.soundboard.choose_for = None;
        self.soundboard.open = Some((anchor, self.ctx.cumulative_pass_nr()));
        self.soundboard.search.clear();
        self.api_get_once("soundboard-defaults", "/soundboard-default-sounds");
        self.request_guild_sounds();
    }

    /// Ask Discord for every server's sounds (gateway op 31), once.
    fn request_guild_sounds(&mut self) {
        if !self.soundboard.requested {
            self.soundboard.requested = true;
            let ids: Vec<String> = self.store.guilds.keys().map(|g| g.to_string()).collect();
            self.backend.send(crate::backend::Command::GatewaySend(serde_json::json!({ "op": 31, "d": { "guild_ids": ids } })));
        }
    }

    /// Your entrance sound (Nitro), when a call in a server first connects, as
    /// in Discord: the sound picked for that server, else the one for All
    /// Servers. "Join Without Entrance Sound" skips it once.
    pub fn entrance_sound(&mut self) {
        let Some((guild, channel)) = self.voice.as_ref().and_then(|v| Some((v.guild?, v.channel))) else { return };
        if self.soundboard.quiet_join.take() == Some(channel) || !self.can_use_entrance_sounds() {
            return;
        }
        let Some((sound, from)) = self.account_proto.join_sound(guild).or_else(|| self.account_proto.join_sound(Id(0))) else { return };
        if from == Id(0) {
            self.api_get_once("soundboard-defaults", "/soundboard-default-sounds");
        } else {
            self.request_guild_sounds();
        }
        self.soundboard.entrance = Some((channel, sound, from, Instant::now()));
        self.entrance_ready();
    }

    /// Play the waiting entrance sound once its server's sounds are known
    /// (Discord checks it's still there, usable here, and that you're not
    /// server-muted or suppressed), then show it to the call.
    fn entrance_ready(&mut self) {
        let Some((channel, id, from, asked)) = self.soundboard.entrance else { return };
        let in_call = self.voice.as_ref().is_some_and(|v| v.channel == channel && v.connected);
        if !in_call || asked.elapsed() > Duration::from_secs(15) {
            self.soundboard.entrance = None;
            return;
        }
        let sound = if from == Id(0) {
            match self.api_result("soundboard-defaults") {
                Some(Ok(Value::Array(list))) => list.iter().filter_map(|s| Sound::parse(s, None)).find(|s| s.id == id),
                Some(_) => None,
                None => return,
            }
        } else {
            match self.soundboard.guild_sounds.get(&from) {
                Some(list) => list.iter().find(|s| s.id == id).cloned(),
                None => return,
            }
        };
        self.soundboard.entrance = None;
        let Some(sound) = sound.filter(|s| s.available) else { return };
        let Some(ch) = self.store.channels.get(&channel) else { return };
        let own = sound.guild.is_none() || sound.guild == ch.guild_id;
        if !own && !self.store.channel_perms(ch).is_some_and(|p| p & USE_EXTERNAL_SOUNDS != 0) {
            return;
        }
        let me = self.store.me_id().unwrap_or_default();
        let flags = self.store.voice_flags_in(channel, me);
        if flags.server_mute || flags.suppress {
            return;
        }
        self.soundboard.last_sent = Some((sound.id, Instant::now()));
        self.play_sound(sound.id, sound.volume);
        // Discord's premium entrance animation, one of ids 10-15 at random.
        let body = serde_json::json!({ "animation_type": 0, "animation_id": 10 + rand::random::<u8>() % 6 });
        self.api("entrance-sound", reqwest::Method::POST, format!("/channels/{channel}/custom-call-sounds"), Some(body));
    }

    /// Entrance sounds are full Nitro's (Discord's CUSTOM_CALL_SOUNDS, tier 2
    /// only: not Nitro Basic or Classic).
    fn can_use_entrance_sounds(&self) -> bool {
        self.store.me.as_ref().and_then(|m| m.premium_type) == Some(2)
    }

    /// Discord's default sounds, once they've arrived.
    fn default_sounds(&self) -> Vec<Sound> {
        match self.api_result("soundboard-defaults") {
            Some(Ok(Value::Array(list))) => list.iter().filter_map(|s| Sound::parse(s, None)).collect(),
            _ => Vec::new(),
        }
    }

    /// Save the entrance sound for a server (0: All Servers) to your Discord
    /// settings, or take it away.
    fn set_entrance_sound(&mut self, guild: Id, sound: Option<(Id, Id)>) {
        match self.account_proto.set_join_sound(guild, sound) {
            Ok(patch) => {
                self.apply_proto_settings();
                self.api("us:proto", reqwest::Method::PATCH, "/users/@me/settings-proto/1", Some(serde_json::json!({ "settings": patch })));
            }
            Err(e) => self.toast(crate::i18n::trf("Couldn't change that setting: {e}", &[("e", &e)]), true),
        }
    }

    /// Settings → Voice & Video → Entrance Sounds, as in Discord: pick a
    /// server (or All Servers), then see, preview, change or remove its sound.
    pub fn entrance_sounds_setting(&mut self, ui: &mut Ui, t: &Theme) {
        super::settings::field_label(ui, t, "Entrance Sounds");
        super::settings::note(ui, t, "Choose a Soundboard sound to automatically play whenever you join a voice channel. Right-click on a voice channel to join without playing your entrance sound.");
        ui.add_space(8.0);
        // (Discord loads every sound when the setting shows, to name them.)
        self.api_get_once("soundboard-defaults", "/soundboard-default-sounds");
        self.request_guild_sounds();
        let defaults = self.default_sounds();
        let key_id = egui::Id::new("entrance_sound_guild");
        let mut key = Id(ui.data(|d| d.get_temp::<u64>(key_id)).unwrap_or(0));
        if key != Id(0) && !self.store.guilds.contains_key(&key) {
            key = Id(0);
        }
        let name_of = |g: Id| if g == Id(0) { crate::i18n::tr("All Servers").to_string() } else { self.store.guilds.get(&g).map(|s| s.guild.name.clone()).unwrap_or_default() };
        let mut guilds: Vec<Id> = self.store.guild_order.iter().copied().filter(|g| self.store.guilds.contains_key(g)).collect();
        guilds.extend(self.store.guilds.keys().copied().filter(|g| !self.store.guild_order.contains(g)));
        let w = ui.available_width().min(660.0);
        let mut picked = key;
        crate::ui::select::Select::from_id_salt("entrance_sound_guild").width(w).selected_text(name_of(key)).show_ui(ui, |ui| {
            for g in std::iter::once(Id(0)).chain(guilds.iter().copied()) {
                let r = crate::ui::select::option(ui, g == key, name_of(g));
                // The sound each server has, as a pill at the row's end.
                if let Some(s) = self.account_proto.join_sound(g).and_then(|(id, from)| find_sound(&defaults, &self.soundboard.guild_sounds, id, from)) {
                    sound_pill(ui, t, r.rect, s);
                }
                if r.clicked() {
                    picked = g;
                }
            }
        });
        if picked != key {
            ui.data_mut(|d| d.insert_temp(key_id, picked.0));
            key = picked;
        }
        ui.add_space(16.0);
        // "Choose a sound", with Nitro's wheel.
        let title = crate::i18n::tr("Choose a sound");
        let galley = ui.painter().layout_no_wrap(title.to_string(), bold_font(14.0), t.header_primary);
        let (head, _) = ui.allocate_exact_size(vec2(w, galley.size().y.max(16.0)), Sense::hover());
        let gw = galley.size().x;
        ui.painter().galley(pos2(head.left(), head.center().y - galley.size().y / 2.0), galley, t.header_primary);
        ui.painter().text(pos2(head.left() + gw + 4.0 + 8.0, head.center().y), Align2::CENTER_CENTER, icon::NITRO, icon_font(16.0), t.interactive_normal);
        ui.add_space(8.0);

        // The server's own sound, else the one for All Servers ("(All Servers)").
        let own = self.account_proto.join_sound(key);
        let global = (key != Id(0) && own.is_none()).then(|| self.account_proto.join_sound(Id(0))).flatten();
        let chosen = own.or(global);
        let sound = chosen.and_then(|(id, from)| find_sound(&defaults, &self.soundboard.guild_sounds, id, from)).cloned();
        // Gone from its server: Discord's warning, once the sounds are in.
        let fetched = chosen.is_some_and(|(_, from)| if from == Id(0) { !defaults.is_empty() } else { self.soundboard.guild_sounds.contains_key(&from) || !self.store.guilds.contains_key(&from) });
        let removed = chosen.is_some() && sound.is_none() && fetched;

        let (row, _) = ui.allocate_exact_size(vec2(w / 2.0, 40.0), Sense::hover());
        let p = ui.painter();
        p.rect(row, 8.0, crate::ui::select::field_fill(t), Stroke::new(1.0_f32, overlay(0.2)));
        let mut x = row.left() + 12.0;
        if let Some(s) = &sound {
            x += paint_sound_emoji(ui, s, pos2(x, row.center().y), 20.0) + 8.0;
        }
        let buttons = if sound.is_some() && global.is_none() { 2.0 } else { 1.0 };
        let text_right = row.right() - 12.0 - buttons * 28.0 - 28.0;
        let text = sound.as_ref().map_or_else(|| crate::i18n::tr("None").to_string(), |s| s.name.clone());
        let clip = ui.painter_at(Rect::from_min_max(row.min, pos2(text_right.min(x + 190.0), row.bottom())));
        let r = super::paint_text_emoji(ui, &clip, pos2(x, row.center().y), &text, FontId::proportional(16.0), t.header_primary);
        let mut after = r.right().min(text_right) + 4.0;
        if sound.is_some() && global.is_some() {
            let sub = format!("({})", crate::i18n::tr("All Servers"));
            let g = ui.painter().layout_no_wrap(sub, bold_font(12.0), t.text_normal);
            let sw = g.size().x;
            if after + sw < text_right {
                ui.painter().galley(pos2(after, row.center().y - g.size().y / 2.0), g, t.text_normal);
                after += sw + 4.0;
            }
        }
        // Preview (the waveform), dimmed without a sound.
        let wave = Rect::from_center_size(pos2(after + 4.0 + 10.0, row.center().y), vec2(20.0, 20.0));
        if let Some(s) = &sound {
            let resp = ui.interact(wave, egui::Id::new("entrance_preview"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().text(wave.center(), Align2::CENTER_CENTER, icon::AUDIO, icon_font(18.0), if resp.hovered() { t.header_primary } else { t.interactive_normal });
            let silent = self.voice_ui.prefs.soundboard_volume <= 0.0;
            let emoji = s.emoji_name.clone().unwrap_or_default();
            let tip = if silent { crate::i18n::tr("Increase your Soundboard volume setting to preview").to_string() } else { crate::i18n::trf("Preview {emojiName} {soundName}", &[("emojiName", &emoji), ("soundName", &s.name)]).split_whitespace().collect::<Vec<_>>().join(" ") };
            if resp.on_hover_text(tip).clicked() && !silent {
                self.play_sound(s.id, s.volume);
            }
        } else {
            ui.painter().text(wave.center(), Align2::CENTER_CENTER, icon::AUDIO, icon_font(18.0), t.text_muted);
        }
        // Change sound (the picker opens to its left) and Remove sound.
        let edit = Rect::from_center_size(pos2(row.right() - 12.0 - 14.0 - if buttons > 1.0 { 28.0 } else { 0.0 }, row.center().y), vec2(24.0, 24.0));
        let resp = ui.interact(edit, egui::Id::new("entrance_change"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        ui.painter().text(edit.center(), Align2::CENTER_CENTER, icon::EDIT, icon_font(18.0), if resp.hovered() { t.header_primary } else { t.interactive_normal });
        if resp.on_hover_text(crate::i18n::tr("Change sound")).clicked() {
            self.open_entrance_picker(edit, key);
        }
        if buttons > 1.0 {
            let bin = Rect::from_center_size(pos2(row.right() - 12.0 - 14.0, row.center().y), vec2(24.0, 24.0));
            let resp = ui.interact(bin, egui::Id::new("entrance_remove"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let red = Color32::from_rgb(0xf5, 0x73, 0x76);
            ui.painter().text(bin.center(), Align2::CENTER_CENTER, icon::DELETE, icon_font(18.0), if resp.hovered() { red } else { red.gamma_multiply(0.85) });
            if resp.on_hover_text(crate::i18n::tr("Remove sound")).clicked() {
                self.set_entrance_sound(key, None);
            }
        }
        if removed {
            ui.add_space(8.0);
            let yellow = Color32::from_rgb(0xf0, 0xb2, 0x32);
            Frame::none().fill(yellow.gamma_multiply(0.1)).stroke(Stroke::new(1.0_f32, yellow)).rounding(8.0).inner_margin(Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
                ui.set_width(w - 24.0);
                ui.add(egui::Label::new(egui::RichText::new(crate::i18n::tr("The sound used has been removed from the server it came from. Choose another sound.")).size(14.0).color(t.text_normal)).wrap());
            });
        }
    }

    /// "Change sound": the soundboard picker, choosing for `guild` (0: All
    /// Servers), beside the button.
    fn open_entrance_picker(&mut self, anchor: Rect, guild: Id) {
        if self.soundboard.open.take().is_some() && self.soundboard.choose_for.is_some() {
            self.soundboard.choose_for = None;
            return;
        }
        self.soundboard.choose_for = Some(guild);
        self.soundboard.open = Some((anchor, self.ctx.cumulative_pass_nr()));
        self.soundboard.search.clear();
    }

    /// SOUNDBOARD_SOUNDS and the sound create / update / delete dispatches.
    pub fn soundboard_dispatch(&mut self, name: &str, d: &Value) {
        match name {
            "SOUNDBOARD_SOUNDS" | "GUILD_SOUNDBOARD_SOUNDS_UPDATE" => {
                let Some(g) = Id::from_value(&d["guild_id"]) else { return };
                let list = d["soundboard_sounds"].as_array().into_iter().flatten().filter_map(|s| Sound::parse(s, Some(g))).collect();
                self.soundboard.guild_sounds.insert(g, list);
            }
            "GUILD_SOUNDBOARD_SOUND_CREATE" | "GUILD_SOUNDBOARD_SOUND_UPDATE" => {
                let Some(g) = Id::from_value(&d["guild_id"]) else { return };
                let Some(sound) = Sound::parse(d, Some(g)) else { return };
                let list = self.soundboard.guild_sounds.entry(g).or_default();
                match list.iter_mut().find(|s| s.id == sound.id) {
                    Some(s) => *s = sound,
                    None => list.push(sound),
                }
            }
            "GUILD_SOUNDBOARD_SOUND_DELETE" => {
                let (Some(g), Some(id)) = (Id::from_value(&d["guild_id"]), Id::from_value(&d["sound_id"])) else { return };
                if let Some(list) = self.soundboard.guild_sounds.get_mut(&g) {
                    list.retain(|s| s.id != id);
                }
            }
            // Someone (maybe you) played a sound in a call.
            "VOICE_CHANNEL_EFFECT_SEND" => {
                let Some(sound) = Id::from_value(&d["sound_id"]) else { return };
                let Some(channel) = Id::from_value(&d["channel_id"]) else { return };
                if self.voice.as_ref().map(|v| v.channel) != Some(channel) || self.self_deaf {
                    return;
                }
                let user = Id::from_value(&d["user_id"]);
                if user.is_some_and(|u| self.voice_ui.locally_muted(u) || self.voice_ui.soundboard_muted(u)) {
                    return;
                }
                let ours = user.is_some() && user == self.store.me_id();
                if ours && self.soundboard.last_sent.is_some_and(|(id, at)| id == sound && at.elapsed() < Duration::from_secs(4)) {
                    return;
                }
                let volume = d["sound_volume"].as_f64().unwrap_or(1.0) as f32;
                self.play_sound(sound, volume);
            }
            _ => {}
        }
    }

    /// Play a sound locally at Discord's volume × the soundboard and output volumes.
    pub fn play_sound(&mut self, id: Id, volume: f32) {
        let gain = volume.clamp(0.0, 1.0) * self.voice_ui.prefs.soundboard_volume / 100.0 * self.voice_ui.prefs.output_volume / 100.0;
        let url = Sound::url(id);
        match self.audio.cache.get(&url).cloned() {
            Some(bytes) => self.audio.play_effect(bytes, gain),
            None => {
                self.soundboard.pending.insert(url.clone(), gain);
                self.backend.send(crate::backend::Command::FetchBytes(url));
            }
        }
    }

    /// A download finished: true if it was a sound waiting to play.
    pub fn soundboard_bytes(&mut self, url: &str, bytes: Option<std::sync::Arc<[u8]>>) -> bool {
        let Some(gain) = self.soundboard.pending.remove(url) else { return false };
        if let Some(b) = bytes {
            self.audio.play_effect(b, gain);
        } else {
            log::warn!("soundboard: couldn't download {}", crate::net_images::log_url(url));
        }
        true
    }

    /// Play `sound` for everyone in the call.
    fn send_sound(&mut self, sound: &Sound) {
        let Some(v) = self.voice.as_ref().filter(|v| v.connected) else {
            self.toast(crate::i18n::tr("Join a voice channel to use the soundboard."), true);
            return;
        };
        if self.self_deaf {
            self.toast(crate::i18n::tr("You can't use the soundboard while deafened."), true);
            return;
        }
        let mut body = serde_json::json!({ "sound_id": sound.id.to_string() });
        if let Some(g) = sound.guild {
            body["source_guild_id"] = Value::String(g.to_string());
        }
        let channel = v.channel;
        self.api("soundboard-send", reqwest::Method::POST, format!("/channels/{channel}/send-soundboard-sound"), Some(body));
        self.soundboard.last_sent = Some((sound.id, Instant::now()));
        *self.voice_ui.prefs.sound_uses.entry(sound.id.0).or_default() += 1;
        self.voice_ui.changed();
        self.play_sound(sound.id, sound.volume);
    }

    /// The picker: search, Frequently Used, then each server's sounds and
    /// Discord's defaults, three to a row.
    pub fn soundboard_ui(&mut self, ctx: &egui::Context) {
        if let Some(Err(e)) = self.api_take("soundboard-send") {
            self.toast(crate::i18n::trf("Couldn't play the sound: {e}", &[("e", &e)]), true);
        }
        if let Some(Err(e)) = self.api_take("entrance-sound") {
            log::warn!("soundboard: the entrance sound wasn't shown to the call: {e}");
        }
        self.entrance_ready();
        let Some((anchor, opened)) = self.soundboard.open else { return };
        // Choosing an entrance sound (Settings) needs no call.
        let choosing = self.soundboard.choose_for;
        if self.voice.is_none() && choosing.is_none() {
            self.soundboard.open = None;
            return;
        }
        let t = self.theme.clone();
        let defaults: Vec<Sound> = match self.api_result("soundboard-defaults") {
            Some(Ok(Value::Array(list))) => list.iter().filter_map(|s| Sound::parse(s, None)).collect(),
            _ => Vec::new(),
        };
        let call_guild = if choosing.is_some() { None } else { self.voice.as_ref().and_then(|v| v.guild) };
        let nitro = self.store.me.as_ref().and_then(|m| m.premium_type).is_some_and(|p| p > 0);
        let entrance_nitro = self.can_use_entrance_sounds();
        // Sections: the call's server first, then the rest by name.
        let mut guilds: Vec<(Id, String, Option<String>)> = self
            .soundboard
            .guild_sounds
            .iter()
            .filter(|(_, s)| !s.is_empty())
            .filter_map(|(g, _)| self.store.guilds.get(g).map(|gs| (*g, gs.guild.name.clone(), gs.guild.icon_url(64))))
            .collect();
        guilds.sort_by(|a, b| (Some(a.0) != call_guild).cmp(&(Some(b.0) != call_guild)).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
        let query = self.soundboard.search.trim().to_lowercase();
        let matches = |s: &Sound| query.is_empty() || s.name.to_lowercase().contains(&query);
        // FakeNitro makes every sound available, as Vencord's does (other
        // servers' still need Nitro: Discord plays them, not RustCord).
        let all_available = self.fake_nitro().is_some();
        // (An entrance sound can come from any server, with Nitro; Discord
        // hides the sounds you couldn't play there.)
        let usable = |s: &Sound| match choosing {
            Some(_) => s.available && entrance_nitro,
            None => (s.available || all_available) && (s.guild.is_none() || s.guild == call_guild || nitro),
        };
        let hidden = |s: &Sound| choosing.is_some() && !s.available;
        let mut all: HashMap<Id, Sound> = HashMap::new();
        for s in self.soundboard.guild_sounds.values().flatten().chain(defaults.iter()) {
            all.insert(s.id, s.clone());
        }
        let mut frequent: Vec<(u32, Sound)> = self
            .voice_ui
            .prefs
            .sound_uses
            .iter()
            .filter_map(|(id, n)| all.get(&Id(*id)).filter(|s| usable(s)).map(|s| (*n, s.clone())))
            .collect();
        frequent.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        frequent.truncate(6);
        let loading = self.soundboard.guild_sounds.is_empty() && defaults.is_empty();
        // Your favourites (Discord's frecency settings), first in the picker.
        self.want_frecency();
        let fav_ids: Vec<Id> = self.compose.frecency.as_ref().map(|f| f.favorite_sounds.clone()).unwrap_or_default();
        let favourites: Vec<Sound> = fav_ids.iter().filter_map(|id| all.get(id).cloned()).collect();
        let can_favourite = self.compose.frecency.is_some() && !self.api_busy("expr:fav");
        let mut fav_click: Option<(Id, bool)> = None;

        let mut send: Option<Sound> = None;
        let mut preview: Option<Sound> = None;
        let mut search = std::mem::take(&mut self.soundboard.search);
        let mut volume = self.voice_ui.prefs.soundboard_volume;
        let mut volume_open = self.soundboard.volume_open;
        let mut volume_done = false;
        let screen = ctx.screen_rect();
        // min/max, not clamp: a window narrower than the picker (or minimized)
        // makes the range empty, and f32::clamp panics on that.
        let x = (anchor.center().x - PICKER_W / 2.0).min(screen.right() - PICKER_W - 8.0).max(screen.left() + 8.0);
        // Above the call bar's button, or to the left of Settings' "Change sound".
        let (pivot, pos) = match choosing {
            Some(_) => (Align2::RIGHT_CENTER, pos2(anchor.left() - 8.0, anchor.center().y)),
            None => (Align2::LEFT_BOTTOM, pos2(x, anchor.top() - 8.0)),
        };
        let mut get_nitro = false;
        let area = egui::Area::new(egui::Id::new("soundboard_picker")).order(Order::Foreground).pivot(pivot).fixed_pos(pos).constrain(true).sized_off_screen(ctx).show(ctx, |ui| {
            Frame::none()
                .fill(t.bg_floating)
                .rounding(8.0)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .shadow(egui::epaint::Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(90) })
                .inner_margin(Margin::same(10.0))
                .show(ui, |ui| {
                    ui.set_width(PICKER_W - 20.0);
                    ui.set_height(PICKER_H - 20.0);
                    // Search, and the soundboard volume.
                    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
                    let field = bar.with_max_x(bar.right() - 40.0);
                    let id = egui::Id::new("soundboard_search");
                    let focused = ui.memory(|m| m.has_focus(id));
                    ui.painter().rect(field, 8.0, t.bg_tertiary, Stroke::new(1.0_f32, if focused { t.accent } else { t.border_subtle }));
                    ui.painter().text(pos2(field.left() + 16.0, field.center().y), Align2::CENTER_CENTER, icon::SEARCH, icon_font(14.0), t.text_muted);
                    let edit = Rect::from_min_max(pos2(field.left() + 30.0, field.top()), pos2(field.right() - 8.0, field.bottom()));
                    let mut eui = ui.new_child(egui::UiBuilder::new().max_rect(edit).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    let r = eui.add(
                        TextEdit::singleline(&mut search)
                            .id(id)
                            .frame(false)
                            .hint_text(egui::RichText::new(crate::i18n::tr("Find the perfect sound")).color(t.text_muted))
                            .font(FontId::proportional(15.0))
                            .text_color(t.text_normal)
                            .desired_width(edit.width()),
                    );
                    if ctx.cumulative_pass_nr() <= opened + 1 {
                        r.request_focus();
                    }
                    let vb = Rect::from_center_size(pos2(bar.right() - 18.0, bar.center().y), vec2(32.0, 32.0));
                    let vr = ui.interact(vb, egui::Id::new("soundboard_volume"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                    if vr.hovered() || volume_open {
                        ui.painter().rect_filled(vb, 8.0, overlay(0.16));
                    }
                    ui.painter().text(vb.center(), Align2::CENTER_CENTER, icon::SPEAK, icon_font(18.0), if vr.hovered() || volume_open { t.header_primary } else { t.interactive_normal });
                    if vr.on_hover_text(crate::i18n::tr("Soundboard Volume")).clicked() {
                        volume_open = !volume_open;
                    }
                    if volume_open {
                        ui.add_space(6.0);
                        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                        ui.painter().text(pos2(row.left() + 4.0, row.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Soundboard Volume"), bold_font(13.0), t.text_normal);
                        let track = Rect::from_min_max(pos2(row.left() + 150.0, row.top() + 3.0), pos2(row.right() - 8.0, row.bottom() - 3.0));
                        let (_, done) = super::voice_menu::paint_slider(ui, &t, egui::Id::new("soundboard_volume_slider"), track, &mut volume, 100.0);
                        volume_done = done;
                    }
                    ui.add_space(8.0);
                    // Choosing an entrance sound without full Nitro: Discord's notice over the sounds.
                    if choosing.is_some() && !entrance_nitro {
                        let body = if nitro {
                            "Upgrade your Nitro to automatically play a Soundboard sound whenever you join a voice channel."
                        } else {
                            "Choose a Soundboard sound to automatically play whenever you join a voice channel. Only with Nitro."
                        };
                        Frame::none().fill(overlay(0.08)).rounding(8.0).inner_margin(Margin::same(12.0)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(icon::NITRO).font(icon_font(20.0)).color(Color32::from_rgb(0xff, 0x73, 0xfa)));
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(crate::i18n::tr("Drop into voice channels in style")).font(bold_font(15.0)).color(t.header_primary));
                            });
                            ui.add(egui::Label::new(egui::RichText::new(crate::i18n::tr(body)).size(14.0).color(t.text_normal)).wrap());
                            ui.add_space(8.0);
                            if super::button::Button::primary(crate::i18n::tr("Get Nitro")).show(ui, &t).clicked() {
                                get_nitro = true;
                            }
                        });
                        ui.add_space(8.0);
                    }
                    ScrollArea::vertical().id_salt("soundboard_scroll").auto_shrink([false, false]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        let mut section = |ui: &mut Ui, title: &str, icon_url: Option<String>, glyph: Option<&str>, sounds: Vec<&Sound>| {
                            let sounds: Vec<&Sound> = sounds.into_iter().filter(|s| matches(s) && !hidden(s)).collect();
                            if sounds.is_empty() {
                                return;
                            }
                            let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                            let mut x = h.left() + 4.0;
                            if let Some(url) = icon_url {
                                let r = Rect::from_center_size(pos2(x + 9.0, h.center().y), vec2(18.0, 18.0));
                                egui::Image::new(url).rounding(5.0).paint_at(ui, r);
                                x += 24.0;
                            } else if let Some(g) = glyph {
                                ui.painter().text(pos2(x + 8.0, h.center().y), Align2::CENTER_CENTER, g, icon_font(14.0), t.text_muted);
                                x += 22.0;
                            }
                            let clip = ui.painter_at(h);
                            super::paint_text_emoji(ui, &clip, pos2(x, h.center().y), crate::i18n::tr(title), bold_font(13.0), t.text_muted);
                            let cols = 3;
                            let gap = 8.0;
                            let w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
                            for chunk in sounds.chunks(cols) {
                                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                                for (i, s) in chunk.iter().enumerate() {
                                    let r = Rect::from_min_size(pos2(row.left() + i as f32 * (w + gap), row.top()), vec2(w, 32.0));
                                    let ok = usable(s);
                                    let resp = ui.interact(r, egui::Id::new(("sound", s.id.0, title)), Sense::click());
                                    let resp = if ok { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
                                    // Hover by position: the preview button on top would otherwise take the
                                    // tile's hover away, hide itself, and let the click play the sound.
                                    let over = ui.rect_contains_pointer(r);
                                    let fill = if over && ok { overlay(0.24) } else { overlay(0.12) };
                                    ui.painter().rect_filled(r, 8.0, fill);
                                    let fg = if ok { t.header_primary } else { t.text_muted };
                                    let mut x = r.left() + 10.0;
                                    if let Some(e) = s.emoji_id {
                                        let er = Rect::from_center_size(pos2(x + 9.0, r.center().y), vec2(18.0, 18.0));
                                        egui::Image::new(format!("https://cdn.discordapp.com/emojis/{e}.webp?size=48")).paint_at(ui, er);
                                        x += 24.0;
                                    } else if let Some(e) = &s.emoji_name {
                                        let er = super::paint_text_emoji(ui, &ui.painter_at(r), pos2(x, r.center().y), e, FontId::proportional(15.0), fg);
                                        x = er.right() + 6.0;
                                    }
                                    let preview_w = if over && ok { 26.0 } else { 0.0 };
                                    // Discord's star: on hover, and gold on a favourite.
                                    let fav = fav_ids.contains(&s.id);
                                    let star_w = if (over || fav) && can_favourite { 24.0 } else { 0.0 };
                                    let clip = ui.painter_at(Rect::from_min_max(r.min, pos2(r.right() - 6.0 - preview_w - star_w, r.bottom())));
                                    super::paint_text_emoji(ui, &clip, pos2(x, r.center().y), &s.name, bold_font(13.5), fg);
                                    // Preview: hear it yourself without playing it to the call.
                                    let mut previewed = false;
                                    if preview_w > 0.0 {
                                        let pr = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(22.0, 22.0));
                                        let p = ui.interact(pr, egui::Id::new(("sound_preview", s.id.0, title)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                                        ui.painter().text(pr.center(), Align2::CENTER_CENTER, icon::AUDIO, icon_font(13.0), if p.hovered() { t.header_primary } else { t.interactive_normal });
                                        if p.on_hover_text(crate::i18n::tr("Preview")).clicked() {
                                            preview = Some((*s).clone());
                                            previewed = true;
                                        }
                                    }
                                    if star_w > 0.0 {
                                        let sr = Rect::from_center_size(pos2(r.right() - 16.0 - preview_w, r.center().y), vec2(22.0, 22.0));
                                        let b = ui.interact(sr, egui::Id::new(("sound_fav", s.id.0, title)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                                        let c = if fav { Color32::from_rgb(0xf0, 0xb2, 0x32) } else if b.hovered() { t.header_primary } else { t.interactive_normal };
                                        ui.painter().text(sr.center(), Align2::CENTER_CENTER, icon::STAR, icon_font(13.0), c);
                                        let emoji = s.emoji_name.as_deref().unwrap_or_default();
                                        let tip = if fav { "Unfavorite {emojiName} {soundName}" } else { "Favorite {emojiName} {soundName}" };
                                        if b.on_hover_text(crate::i18n::trf(tip, &[("emojiName", &emoji), ("soundName", &s.name)]).trim().to_string()).clicked() {
                                            fav_click = Some((s.id, !fav));
                                            previewed = true;
                                        }
                                    }
                                    let resp = if ok {
                                        resp.on_hover_text(&s.name)
                                    } else if choosing.is_some() {
                                        resp
                                    } else {
                                        resp.on_hover_text(crate::i18n::tr("Get Nitro to use sounds from other servers"))
                                    };
                                    if resp.clicked() && ok && !previewed {
                                        send = Some((*s).clone());
                                    }
                                }
                            }
                            ui.add_space(6.0);
                        };
                        if !favourites.is_empty() {
                            section(ui, "Favourites", None, Some(icon::STAR), favourites.iter().collect());
                        }
                        if !frequent.is_empty() {
                            section(ui, "Frequently Used", None, Some("\u{E823}"), frequent.iter().map(|(_, s)| s).collect());
                        }
                        // Discord web's order: the call's server first. With Nitro every
                        // server's sounds can play, so they come next and Discord's own
                        // last; without it Discord's come before the servers you can't
                        // play from, which otherwise buried them.
                        let sounds_of = |g: &Id| -> Vec<&Sound> { self.soundboard.guild_sounds.get(g).map(|l| l.iter().collect()).unwrap_or_default() };
                        let (here, elsewhere): (Vec<_>, Vec<_>) = guilds.iter().partition(|(g, _, _)| Some(*g) == call_guild);
                        for (g, name, icon_url) in here {
                            section(ui, name, icon_url.clone(), None, sounds_of(g));
                        }
                        if !nitro && !defaults.is_empty() {
                            section(ui, "Discord", None, Some(SOUNDBOARD), defaults.iter().collect());
                        }
                        for (g, name, icon_url) in elsewhere {
                            section(ui, name, icon_url.clone(), None, sounds_of(g));
                        }
                        if nitro && !defaults.is_empty() {
                            section(ui, "Discord", None, Some(SOUNDBOARD), defaults.iter().collect());
                        }
                        if loading {
                            // Stand-in sounds, three to a row like the real ones.
                            ui.add_space(8.0);
                            super::chat_placeholder::tiles(ui, t.text_normal, vec2((ui.available_width() - 16.0) / 3.0, 32.0), 8.0, 6, 8.0);
                        }
                    });
                });
        });
        self.soundboard.search = search;
        self.soundboard.volume_open = volume_open;
        if (volume - self.voice_ui.prefs.soundboard_volume).abs() > f32::EPSILON || volume_done {
            self.voice_ui.prefs.soundboard_volume = volume;
            if volume_done {
                self.voice_ui.changed();
            }
        }
        if let Some(s) = preview {
            self.play_sound(s.id, s.volume);
        }
        if get_nitro {
            self.soundboard.open = None;
            self.open_store_page(crate::features::StorePage::Nitro);
            return;
        }
        if let (Some(guild), Some(s)) = (choosing, &send) {
            self.set_entrance_sound(guild, Some((s.id, s.guild.unwrap_or(Id(0)))));
            self.soundboard.open = None;
            self.soundboard.choose_for = None;
            return;
        }
        if let Some(s) = send {
            self.send_sound(&s);
        }
        if let Some((id, add)) = fav_click {
            self.edit_favorites(super::expression_favorites::FavEdit::Sound(id, add), false);
        }
        let rect = area.response.rect;
        let frame = ctx.cumulative_pass_nr();
        let outside = frame > opened && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !anchor.contains(p)));
        if outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.soundboard.open = None;
        }
    }
}

/// A sound's emoji (custom or Unicode) with its left edge at `left`, `size`
/// square; returns the width it took (0 without one).
fn paint_sound_emoji(ui: &Ui, s: &Sound, left: egui::Pos2, size: f32) -> f32 {
    if let Some(e) = s.emoji_id {
        let r = Rect::from_min_size(pos2(left.x, left.y - size / 2.0), vec2(size, size));
        egui::Image::new(format!("https://cdn.discordapp.com/emojis/{e}.webp?size=48")).paint_at(ui, r);
        size
    } else if let Some(e) = &s.emoji_name {
        let r = Rect::from_min_size(pos2(left.x, left.y - size / 2.0), vec2(size, size));
        egui::Image::new(crate::emoji::twemoji_url(e)).paint_at(ui, r);
        size
    } else {
        0.0
    }
}

/// The entrance sound a server has, as Discord's pill at the end of its row
/// in the server list: the sound's emoji (or a speaker) and its name.
fn sound_pill(ui: &Ui, t: &Theme, row: Rect, s: &Sound) {
    let g = ui.painter().layout_no_wrap(s.name.clone(), bold_font(12.0), t.text_normal);
    let text_w = g.size().x.min(150.0);
    let w = 8.0 + 16.0 + 4.0 + text_w + 8.0;
    let pill = Rect::from_min_size(pos2(row.right() - 36.0 - w, row.center().y - 12.0), vec2(w, 24.0));
    ui.painter().rect_filled(pill, 8.0, overlay(0.12));
    let left = pos2(pill.left() + 8.0, pill.center().y);
    if paint_sound_emoji(ui, s, left, 16.0) == 0.0 {
        ui.painter().text(pos2(left.x + 8.0, left.y), Align2::CENTER_CENTER, icon::SPEAK, icon_font(14.0), t.text_normal);
    }
    let clip = ui.painter_at(Rect::from_min_max(pos2(left.x + 20.0, pill.top()), pos2(left.x + 20.0 + text_w, pill.bottom())));
    clip.galley(pos2(left.x + 20.0, pill.center().y - g.size().y / 2.0), g, t.text_normal);
}

/// The soundboard button's colour in the panels.
pub fn button_fill(open: bool, hovered: bool, t: &Theme) -> Color32 {
    if open || hovered {
        overlay(0.2)
    } else {
        t.bg_tertiary.gamma_multiply(0.6)
    }
}
