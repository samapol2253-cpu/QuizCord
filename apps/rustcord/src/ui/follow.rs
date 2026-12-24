//! Following a server's announcement channel, as in Discord. Where you can't
//! post in one, the message box gives way to Discord's "Follow to get this
//! channel's updates in your own server." (web module 678655), and Follow
//! opens its Follow window (web module 464035): one of your servers and one
//! of its text channels where you may manage webhooks, then
//! `POST /channels/{id}/followers` with `{"webhook_channel_id"}`, as Discord
//! web sends it. Discord then posts the channel's published messages there.

use super::settings::{action_button, ButtonKind};
use crate::app::RustCord;
use crate::style::{bold, medium, overlay};
use discord::model::{channel_kind, permissions, Channel, Id};
use eframe::egui::{self, pos2, vec2, Align, Align2, FontId, Key, Layout, Rect, RichText, Sense, Ui};
use serde_json::{json, Value};

/// The window's width (Discord's small modal).
const W: f32 = 440.0;
/// Discord's Manage Webhooks permission.
const MANAGE_WEBHOOKS: u64 = 1 << 29;
/// Discord's error code for a channel holding too many webhooks.
const TOO_MANY_WEBHOOKS: u64 = 30007;
const TAG: &str = "follow-channel";

/// The titles of Discord's "followed" window; it shows one at random.
const CHEERS: [&str; 10] = [
    "What a nice addition to your server. Lookin' real spiffy in here.",
    "What a nice addition to your server. Lookin' real good in here.",
    "What a nice addition to your server. Lookin' real dapper in here.",
    "What a nice addition to your server. Lookin' real swanky in here.",
    "What a nice addition to your server. Lookin' real snazzy in here.",
    "What a nice addition to your server. Lookin' real dandy in here.",
    "What a nice addition to your server. Lookin' real cozy in here.",
    "What a nice addition to your server. Lookin' real nifty in here.",
    "What a nice addition to your server. Lookin' real neato in here",
    "What a nice addition to your server. Lookin' real lively in here.",
];

/// The Follow window.
pub struct Follow {
    /// The announcement channel to follow.
    channel: Id,
    /// The window's top: its server's icon and name, its own name; and
    /// whether it's age-restricted.
    icon_url: Option<String>,
    guild_name: String,
    channel_name: String,
    nsfw: bool,
    /// Your servers with text channels you may manage webhooks in, and those
    /// channels: listed once, when the window opens.
    places: Vec<Place>,
    guild: Option<Id>,
    target: Option<Id>,
    /// Why the last try failed (Discord's words).
    error: Option<&'static str>,
    /// Followed: the title the window now shows.
    done: Option<&'static str>,
}

/// A server you may send the updates to.
struct Place {
    guild: Id,
    name: String,
    /// Its text channels where you may manage webhooks: (id, "# name").
    channels: Vec<(Id, String)>,
    /// Picked when the server is: the one named "general", else the first.
    first: Option<Id>,
}

/// Where the last follow went, offered first the next time (Discord's
/// `lastChannelFollowingDestination`).
fn last_destination() -> egui::Id {
    egui::Id::new("follow_last_destination")
}

impl RustCord {
    /// May the channel be followed? A server's announcement channel, in a
    /// server with Discord's NEWS feature (Discord's `isFollowable`).
    pub(super) fn followable(&self, ch: &Channel) -> bool {
        ch.kind == channel_kind::GUILD_ANNOUNCEMENT && ch.guild_id.and_then(|g| self.store.guilds.get(&g)).is_some_and(|g| super::guild_pages::has_feature(&g.guild, "NEWS"))
    }

    /// Open the Follow window for `channel`.
    pub(super) fn open_follow(&mut self, channel: Id) {
        let Some(ch) = self.store.channels.get(&channel) else { return };
        let (icon_url, guild_name) = ch.guild_id.and_then(|g| self.store.guilds.get(&g)).map_or((None, String::new()), |g| (g.guild.icon_url(96), g.guild.name.clone()));
        let (channel_name, nsfw) = (self.store.label(ch), ch.nsfw);
        let places = self.follow_places();
        let last: Option<(Id, Id)> = self.ctx.data(|d| d.get_temp(last_destination()));
        let last = last.filter(|(g, c)| places.iter().any(|p| p.guild == *g && p.channels.iter().any(|(id, _)| id == c)));
        let (guild, target) = (last.map(|l| l.0), last.map(|l| l.1));
        self.follow = Some(Follow { channel, icon_url, guild_name, channel_name, nsfw, places, guild, target, error: None, done: None });
    }

    /// Discord's choices: the text channels you can see and manage webhooks
    /// in, in channel-list order, grouped by server in your server-list order.
    fn follow_places(&self) -> Vec<Place> {
        const NEED: u64 = permissions::VIEW_CHANNEL | MANAGE_WEBHOOKS;
        self.store
            .guild_order
            .iter()
            .filter_map(|&g| {
                let gs = self.store.guilds.get(&g)?;
                let base = self.store.base_perms(g)?;
                let mut list: Vec<(Option<i32>, i32, Id, String)> = gs
                    .channels
                    .iter()
                    .filter_map(|c| self.store.channels.get(c))
                    .filter(|c| c.kind == channel_kind::GUILD_TEXT && self.store.channel_perms_from(c, base).is_some_and(|p| p & NEED == NEED))
                    .map(|c| (c.parent_id.and_then(|p| self.store.channels.get(&p)).map(|p| p.position), c.position, c.id, self.store.label(c)))
                    .collect();
                list.sort();
                let first = list.iter().find(|c| c.3 == "general").or(list.first()).map(|c| c.2);
                let channels: Vec<(Id, String)> = list.into_iter().map(|(_, _, id, name)| (id, format!("# {name}"))).collect();
                (!channels.is_empty()).then(|| Place { guild: g, name: gs.guild.name.clone(), channels, first })
            })
            .collect()
    }

    /// Discord's answer to Follow.
    fn follow_answer(&mut self, answer: Result<Value, String>) {
        let Some(f) = self.follow.as_mut() else { return };
        match answer {
            Ok(v) if v["status"].as_u64().is_some_and(|s| (200..300).contains(&s)) => {
                if let (Some(g), Some(c)) = (f.guild, f.target) {
                    self.ctx.data_mut(|d| d.insert_temp(last_destination(), (g, c)));
                }
                let pick = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize);
                f.done = Some(CHEERS[pick % CHEERS.len()]);
            }
            Ok(v) if v["body"]["code"].as_u64() == Some(TOO_MANY_WEBHOOKS) => {
                f.error = Some("The selected channel has too many webhooks. Please remove a webhook or select another channel.");
            }
            _ => f.error = Some("Failed to follow the channel, please try again."),
        }
    }

    /// The Follow window, while it's open. Escape, Cancel or a click on the
    /// dimmed app closes it (only the list, while one is open).
    pub fn follow_ui(&mut self, ctx: &egui::Context) {
        if let Some(answer) = self.api_take(TAG) {
            self.follow_answer(answer);
        }
        if self.follow.is_none() {
            return;
        }
        let t = self.theme.clone();
        let sending = self.api_busy(TAG);
        let list_open = ctx.memory(|m| m.any_popup_open());
        let mut close = !list_open && ctx.input(|i| i.key_pressed(Key::Escape));
        let mut send = None;
        let Some(f) = self.follow.as_mut() else { return };
        let dim_clicked = super::guild_pages::modal_frame(ctx, &t, "follow_channel", W, |ui| {
            egui::Frame::none().inner_margin(24.0).show(ui, |ui| {
                ui.set_width(W - 48.0);
                if let Some(title) = f.done {
                    // Discord's "followed" window.
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Label::new(bold(crate::i18n::tr(title)).size(24.0).color(t.header_primary)).wrap());
                        ui.add_space(8.0);
                        let text = crate::i18n::tr("The most important updates from this channel will now show up directly in your server. Enjoy!");
                        ui.add(egui::Label::new(RichText::new(text).font(medium(16.0)).color(t.text_muted)).wrap());
                        ui.add_space(24.0);
                        close |= action_button(ui, &t, "Got it!", ButtonKind::Primary).clicked();
                    });
                    return;
                }
                header(ui, &t, f);
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Label::new(bold(crate::i18n::tr("Add this channel's updates to your server!")).size(20.0).color(t.header_primary)).wrap());
                    ui.add_space(8.0);
                    let text = crate::i18n::tr("Select where you want these updates to go. You can remove this at any time in Server Settings > Integrations > Channels Followed.");
                    ui.add(egui::Label::new(RichText::new(text).size(14.0).color(t.text_muted)).wrap());
                    if f.nsfw {
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(RichText::new(crate::i18n::tr("Note: This is an age-restricted channel.")).size(14.0).color(t.danger)).wrap());
                    }
                });
                ui.add_space(20.0);

                let none = f.places.is_empty();
                field_label(ui, &t, "Send to");
                let shown = f.places.iter().find(|p| Some(p.guild) == f.guild).map_or_else(|| crate::i18n::tr("Select...").to_string(), |p| p.name.clone());
                let before = f.guild;
                ui.add_enabled_ui(!none, |ui| {
                    super::select::Select::from_id_salt("follow_guild").height(240.0).selected_text(shown).show_ui(ui, |ui| {
                        for p in &f.places {
                            super::select::option_value(ui, &mut f.guild, Some(p.guild), p.name.as_str());
                        }
                    });
                });
                if f.guild != before {
                    f.target = f.places.iter().find(|p| Some(p.guild) == f.guild).and_then(|p| p.first);
                    f.error = None;
                }
                ui.add_space(16.0);
                field_label(ui, &t, "Select channel");
                let channels: &[(Id, String)] = f.places.iter().find(|p| Some(p.guild) == f.guild).map_or(&[], |p| p.channels.as_slice());
                let shown = channels.iter().find(|c| Some(c.0) == f.target).map_or_else(|| crate::i18n::tr("Select...").to_string(), |c| c.1.clone());
                let before = f.target;
                ui.add_enabled_ui(!channels.is_empty(), |ui| {
                    super::select::Select::from_id_salt("follow_target").height(240.0).selected_text(shown).show_ui(ui, |ui| {
                        for (id, name) in channels {
                            super::select::option_value(ui, &mut f.target, Some(*id), name.as_str());
                        }
                    });
                });
                if f.target != before {
                    f.error = None;
                }
                ui.add_space(16.0);
                let (note, critical) = match f.error {
                    Some(e) => (e, true),
                    None if none => ("Uh oh, you don't have webhook permissions in any server you're in. Ask your server admin to give you the permission or ask them to come follow themselves!", true),
                    None => ("Only servers and channels you have webhook permissions in are shown.", false),
                };
                ui.add(egui::Label::new(RichText::new(crate::i18n::tr(note)).size(14.0).color(if critical { t.danger } else { t.text_muted })).wrap());
                ui.add_space(24.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let ready = f.guild.is_some() && f.target.is_some() && !sending;
                    if ui.add_enabled_ui(ready, |ui| action_button(ui, &t, "Follow", ButtonKind::Primary)).inner.clicked() {
                        send = f.target;
                    }
                    close |= action_button(ui, &t, "Cancel", ButtonKind::Secondary).clicked();
                });
            });
        });
        close |= dim_clicked && !list_open;
        if let Some(to) = send {
            let source = f.channel;
            self.api_raw(TAG, reqwest::Method::POST, format!("/channels/{source}/followers"), Some(json!({ "webhook_channel_id": to.to_string() })));
        } else if close {
            self.follow = None;
        }
    }
}

/// The window's top: the server's icon beside the channel's name.
fn header(ui: &mut Ui, t: &crate::style::Theme, f: &Follow) {
    let font = medium(16.0);
    let name = super::elide_text_emoji(ui, &f.channel_name, &font, W - 48.0 - 48.0 - 12.0 - 48.0);
    let pill = vec2(super::text_emoji_width(ui, &name, &font) + 8.0 + 20.0 + 6.0 + 12.0, 32.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let left = row.center().x - (48.0 + 12.0 + pill.x) / 2.0;
    let icon = Rect::from_min_size(pos2(left, row.top()), vec2(48.0, 48.0));
    match f.icon_url.as_deref() {
        Some(u) => egui::Image::new(u).rounding(16.0).paint_at(ui, icon),
        None => {
            ui.painter().rect_filled(icon, 16.0, overlay(0.16));
            ui.painter().with_clip_rect(icon).text(icon.center(), Align2::CENTER_CENTER, super::acronym(&f.guild_name), FontId::proportional(16.0), t.text_normal);
        }
    }
    let pill = Rect::from_min_size(pos2(icon.right() + 12.0, row.center().y - pill.y / 2.0), pill);
    ui.painter().rect_filled(pill, 8.0, overlay(0.08));
    let glyph = Rect::from_center_size(pos2(pill.left() + 8.0 + 10.0, pill.center().y), vec2(20.0, 20.0));
    super::paint_icon(ui.painter(), glyph, super::channel_icon(channel_kind::GUILD_ANNOUNCEMENT), t.interactive_normal);
    super::paint_text_emoji(ui, ui.painter(), pos2(glyph.right() + 6.0, pill.center().y), &name, font, t.header_primary);
}

/// A select's label above it.
fn field_label(ui: &mut Ui, t: &crate::style::Theme, text: &str) {
    ui.label(RichText::new(crate::i18n::tr(text)).font(medium(14.0)).color(t.header_primary));
    ui.add_space(8.0);
}
