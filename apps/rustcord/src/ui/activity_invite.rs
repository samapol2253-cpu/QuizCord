//! Game and Spotify invites in chat, as Discord's web app draws them (read
//! 2026-12-14, `MessageActivityInvite` and the app card it uses).
//!
//! A message can carry an `activity`: "listen along with me on Spotify"
//! (party `spotify:<user id>`), "join my game" or "can I join yours". While
//! the party is still on (the sender's presence still has it, and the
//! message is under two hours old) it is a card shaded with its picture's
//! colours: a header ("Invite to Listen Along on Spotify", "Game
//! Invitation"), the picture, the song or game, how long it has been
//! playing, who's in the party, and for Spotify "Join". Once it's over,
//! Spotify says "The listening party is over!" and a game invite shrinks to
//! "This invite has expired".
//!
//! RustCord can't start or join someone else's game, so game invites carry
//! no Join button (web in a browser offers none either); Spotify's Join is
//! RustCord's Listen Along.

use super::chat::UiAction;
use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::style::{bold_font, icon, icon_font, medium};
use discord::model::{message_activity, Activity, AppInfo, Id, Message, MessageActivity, User};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Galley, Rect, Rounding, Sense, Stroke, Ui};
use std::sync::Arc;

/// How long a party's invite stays live (web's two hours).
const LIVE_FOR_MS: u64 = 2 * 60 * 60 * 1000;
/// Avatars in a party row at most.
const FACEPILE: usize = 8;
/// White at 70 %: the cards' secondary text (--app-message-embed-secondary-text).
const SECONDARY: Color32 = Color32::from_rgba_premultiplied(179, 179, 179, 179);

/// One line under a card's title.
enum Info {
    /// Plain text, up to `rows` lines.
    Text { text: String, rows: usize, font: FontId },
    /// An icon and how long it has been going (m:ss).
    Timer { glyph: &'static str, start: u64, end: Option<u64> },
    /// Who's in the party (avatars; `None` an empty seat) and "2/4 Playing".
    Party { seats: Vec<Seat>, text: String },
}

enum Seat {
    User(Option<String>, String),
    Unknown,
    Empty,
}

/// The card's picture.
enum Picture {
    Url(String),
    /// Spotify's white logo (the party is over).
    Spotify,
}

struct Card {
    header: Option<String>,
    title: String,
    picture: Option<Picture>,
    banner: Option<String>,
    info: Vec<Info>,
    /// Its label, whether it can be clicked, and what a click does.
    button: Option<(String, bool, Option<UiAction>)>,
    /// Clicking the title or picture (opens the song on Spotify).
    link: Option<String>,
    /// The game's platforms (`discord::model::platform` bits), in a footer
    /// strip along the bottom; 0 for none.
    platforms: u8,
}

impl RustCord {
    /// The invite card under `m`, if it carries one.
    pub(super) fn activity_invite_ui(&self, ui: &mut Ui, m: &Message, actions: &mut Vec<UiAction>) {
        let Some(act) = &m.activity else { return };
        let spotify_party = act.party_id.as_deref().is_some_and(|p| p.starts_with("spotify:"));
        // The game it's for (as the message gives it, or as looked up), or
        // Spotify for a Spotify party; nothing else gets a card.
        let app: Option<AppInfo> = match &m.application {
            Some(a) => Some(self.apps.get(&a.id).cloned().unwrap_or_else(|| a.as_ref().clone())),
            None if spotify_party => None,
            None => return,
        };
        let me = self.store.me_id();
        let presence = self.invite_presence(m, act, app.as_ref());
        let spotify = app.is_none() || presence.as_ref().and_then(|p| p.party.as_ref()?.id.as_deref()).is_some_and(|p| p.starts_with("spotify:"));
        let live = live(m, act, presence.as_ref(), app.as_ref());
        ui.add_space(4.0);
        if spotify {
            let card = self.spotify_card(m, act, presence.as_ref().filter(|_| live), me);
            self.paint_card(ui, m, card, actions);
            return;
        }
        let Some(app) = app else { return };
        let name = act.name_override.clone().unwrap_or_else(|| app.name.clone());
        let icon = act.icon_override.as_deref().and_then(|k| app_asset(app.id, k, 160)).or_else(|| app.icon_url());
        if !live {
            self.expired_card(ui, &name, icon);
            return;
        }
        let a = presence.as_ref().expect("a live invite has the party's presence");
        let header = if act.kind == message_activity::JOIN { tr("Game Invitation").to_string() } else { tr("Ask to Join").to_string() };
        let mut info = Vec::new();
        if let Some(d) = a.details.as_deref().filter(|d| !d.is_empty()) {
            info.push(Info::Text { text: d.to_string(), rows: 1, font: FontId::proportional(12.0) });
        }
        if act.kind == message_activity::JOIN_REQUEST {
            info.push(Info::Text { text: self.join_request_line(m, &name), rows: 2, font: FontId::proportional(12.0) });
        } else {
            if let Some(start) = a.timestamps.as_ref().and_then(|t| t.start) {
                info.push(Info::Timer { glyph: icon::GAME_CONTROLLER, start, end: a.timestamps.as_ref().and_then(|t| t.end) });
            }
            info.extend(self.party_row(a, act.kind));
        }
        // Already in that party: "Joined", greyed.
        let joined = self.my_activity_in(a);
        let cover = a.assets.as_ref().and_then(|s| s.invite_cover_image.as_deref()).and_then(|k| a.application_id.and_then(|id| app_asset(id, k, 1024))).or_else(|| app.cover_image.as_deref().map(|c| format!("https://cdn.discordapp.com/app-icons/{}/{c}.png?size=1024", app.id)));
        let card = Card {
            header: Some(header),
            title: name,
            picture: icon.map(Picture::Url),
            banner: cover,
            info,
            button: joined.then(|| (tr("Joined").to_string(), false, None)),
            link: None,
            // Discord's footer: the platforms the game is on, "Join From a
            // Supported Device" (RustCord can't start the game here; Discord
            // web can't either), unless you're in the party already.
            platforms: if joined { 0 } else { a.supported_platforms },
        };
        self.paint_card(ui, m, card, actions);
    }

    /// The presence an invite is about: for Spotify, the sender's listening
    /// activity; for a game, the sender's activity in that game (for "ask to
    /// join", yours, or in a DM you sent it in, theirs).
    fn invite_presence(&self, m: &Message, act: &MessageActivity, app: Option<&AppInfo>) -> Option<Activity> {
        let activities = |user: Id| self.store.presences.get(&user).map(|p| p.activities.as_slice()).unwrap_or_default();
        let Some(app) = app else {
            return activities(m.author.id).iter().find(|a| a.kind == 2).cloned();
        };
        let me = self.store.me_id();
        let user = if act.kind == message_activity::JOIN_REQUEST {
            let dm = self.store.channels.get(&m.channel_id).filter(|c| c.kind == discord::model::channel_kind::DM);
            match (Some(m.author.id) == me, dm) {
                (true, Some(c)) => c.recipients.first().map(|u| u.id),
                _ => me,
            }
        } else {
            Some(m.author.id)
        };
        activities(user?).iter().find(|a| a.application_id == Some(app.id)).cloned()
    }

    /// Spotify's card: the song while the party is on, else "The listening
    /// party is over!".
    fn spotify_card(&self, m: &Message, act: &MessageActivity, live: Option<&Activity>, me: Option<Id>) -> Card {
        let header = Some(header_for(act.kind, "Spotify"));
        let Some(a) = live else {
            return Card {
                header,
                title: "Spotify".into(),
                picture: Some(Picture::Spotify),
                banner: None,
                info: vec![Info::Text { text: tr("The listening party is over!").into(), rows: 1, font: medium(12.0) }],
                button: None,
                link: None,
                platforms: 0,
            };
        };
        let title = match (a.details.as_deref(), a.state.as_deref()) {
            (Some(track), Some(artist)) => trf("{track}\nby {artist}", &[("track", &track), ("artist", &artist)]).replace('\n', " "),
            _ => "Spotify".into(),
        };
        let mut info = Vec::new();
        if let Some(start) = a.timestamps.as_ref().and_then(|t| t.start) {
            info.push(Info::Timer { glyph: icon::MUSIC, start, end: a.timestamps.as_ref().and_then(|t| t.end) });
        }
        info.extend(self.party_row(a, act.kind));
        // Join, unless you're in that party already; greyed for your own
        // invite and while you're listening along with them.
        let button = (!self.my_activity_in(a)).then(|| {
            let along = self.listen_along.as_ref().is_some_and(|(u, _)| *u == m.author.id);
            let linked = match self.api_results.get("us:connections") {
                Some(Ok(serde_json::Value::Array(list))) => list.iter().any(|c| c["type"] == "spotify"),
                _ => true,
            };
            if !linked {
                (trf("Connect {platform}", &[("platform", &"Spotify")]), true, Some(UiAction::OpenConnections))
            } else if along {
                (tr("Joined").to_string(), false, None)
            } else {
                (tr("Join").to_string(), Some(m.author.id) != me, Some(UiAction::ListenAlong(m.author.id)))
            }
        });
        Card {
            header,
            title,
            picture: a.assets.as_ref().and_then(|s| s.large_image.as_deref()).and_then(|k| a.asset_url(k)).map(Picture::Url),
            banner: None,
            info,
            button,
            link: a.sync_id.as_deref().map(|id| format!("https://open.spotify.com/track/{id}")),
            platforms: 0,
        }
    }

    /// "Alex is asking to join your Minecraft party" and the like.
    fn join_request_line(&self, m: &Message, game: &str) -> String {
        if Some(m.author.id) != self.store.me_id() {
            return trf("{username} is asking to join your {game} party", &[("username", &m.author.display_name()), ("game", &game)]);
        }
        let dm = self.store.channels.get(&m.channel_id).filter(|c| c.kind == discord::model::channel_kind::DM);
        match dm.and_then(|c| c.recipients.first()) {
            Some(u) => trf("You are asking to join {username}'s {game} party", &[("username", &u.display_name()), ("game", &game)]),
            None => trf("You are asking to join a {game} party", &[("game", &game)]),
        }
    }

    /// Is your own activity in this party?
    fn my_activity_in(&self, theirs: &Activity) -> bool {
        let Some(party) = theirs.party.as_ref().and_then(|p| p.id.as_deref()) else { return false };
        self.store.my_activities.iter().any(|a| a.party.as_ref().and_then(|p| p.id.as_deref()) == Some(party))
    }

    /// Who's in the party (everyone whose presence has it) and "N Listening"
    /// / "N/M Playing".
    fn party_row(&self, a: &Activity, kind: u8) -> Option<Info> {
        let party = a.party.as_ref()?;
        let id = party.id.as_deref()?;
        let (size, max) = match party.size.as_deref() {
            Some([size, max, ..]) => (*size, *max),
            _ => (-1, -1),
        };
        let members: Vec<&User> = self
            .store
            .presences
            .iter()
            .filter(|(_, p)| p.activities.iter().any(|x| x.party.as_ref().and_then(|p| p.id.as_deref()) == Some(id)))
            .filter_map(|(u, _)| self.store.users.get(u))
            .take(FACEPILE)
            .collect();
        let shown = size.max(members.len() as i64);
        let text = match (kind == message_activity::LISTEN, max > 0) {
            (true, true) => trf("{partySize}/{maxPartySize} Listening", &[("partySize", &shown), ("maxPartySize", &max)]),
            (true, false) => trf("{partySize} Listening", &[("partySize", &shown)]),
            (false, true) => trf("{partySize}/{maxPartySize} Playing", &[("partySize", &shown), ("maxPartySize", &max)]),
            (false, false) => trf("{partySize} Playing", &[("partySize", &shown)]),
        };
        let mut seats: Vec<Seat> = members.iter().map(|u| Seat::User(u.avatar_url(32), u.display_name().to_string())).collect();
        while (seats.len() as i64) < size && seats.len() < FACEPILE {
            seats.push(Seat::Unknown);
        }
        while (seats.len() as i64) < max && seats.len() < FACEPILE {
            seats.push(Seat::Empty);
        }
        Some(Info::Party { seats, text })
    }

    /// Discord's app card: shaded with its picture's two colours (45°), 12 px
    /// corners, at most 343 wide; a 16:9 banner; the header, a 64 px picture
    /// beside the title and its lines; a full-width 40 px button.
    fn paint_card(&self, ui: &mut Ui, m: &Message, card: Card, actions: &mut Vec<UiAction>) {
        let w = ui.available_width().min(343.0);
        let pad = 12.0;
        let picture = card.picture.is_some() && w > 270.0;
        let text_x = pad + if picture { 64.0 + 12.0 } else { 0.0 };
        let text_w = (w - text_x - pad).max(1.0);
        let header = card.header.as_ref().map(|h| line(ui, h, bold_font(14.0), SECONDARY, w - 2.0 * pad));
        let title = line(ui, &card.title, bold_font(16.0), Color32::WHITE, text_w);
        let mut info_h = 0.0;
        let mut laid = Vec::new();
        for (i, row) in card.info.iter().enumerate() {
            let gap = if i == 0 { 2.0 } else { 4.0 };
            let (g, h) = match row {
                Info::Text { text, rows, font } => {
                    let g = lines(ui, text, font.clone(), SECONDARY, text_w, *rows);
                    let h = g.size().y.max(16.0);
                    (Some(g), h)
                }
                Info::Timer { .. } => (None, 16.0),
                Info::Party { .. } => (None, 16.0),
            };
            info_h += gap + h;
            laid.push((g, h, gap));
        }
        let content_h = (20.0 + info_h).max(if picture { 64.0 } else { 0.0 });
        let banner_h = card.banner.as_ref().map_or(0.0, |_| (w * 9.0 / 16.0).round());
        let mut h = banner_h + pad + content_h + pad;
        if header.is_some() {
            h += 18.0 + 12.0;
        }
        if card.button.is_some() {
            h += 12.0 + 40.0;
        }
        // The footer (Discord's: 12 px padding, black at 20 %, the icons and
        // the line side by side, or stacked when the card is 270 px or less).
        let glyphs = platform_icons(card.platforms);
        let foot = (!glyphs.is_empty()).then(|| line(ui, tr("Join From a Supported Device"), medium(14.0), SECONDARY, w - 2.0 * pad));
        let stacked = w <= 270.0;
        let foot_h = foot.as_ref().map_or(0.0, |g| 2.0 * pad + if stacked { 12.0 + 4.0 + g.size().y } else { g.size().y.max(12.0) });
        h += foot_h;
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let shade_src = match &card.picture {
            Some(Picture::Url(u)) => Some(u.as_str()),
            Some(Picture::Spotify) => None,
            None => card.banner.as_deref(),
        };
        let [a, b] = self.card_colours(shade_src, matches!(card.picture, Some(Picture::Spotify)));
        let p = ui.painter();
        super::gradient::rounded_rect(p, rect, 12.0, 45.0, &[(0.0, a), (1.0, b)]);
        let mut y = rect.top();
        if let Some(url) = &card.banner {
            let banner = Rect::from_min_size(rect.min, vec2(w, banner_h));
            super::paint_cover(ui, banner, url, Rounding { nw: 12.0, ne: 12.0, sw: 0.0, se: 0.0 });
            y += banner_h;
        }
        y += pad;
        if let Some(g) = header {
            ui.painter().galley(pos2(rect.left() + pad, y), g, SECONDARY);
            y += 18.0 + 12.0;
        }
        // The picture and title (a link to the song, underlined on hover).
        let row = Rect::from_min_size(pos2(rect.left() + pad, y), vec2(w - 2.0 * pad, content_h));
        let hovered = card.link.is_some() && {
            let r = ui.interact(row, ui.id().with(("activity_invite", m.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if r.clicked() {
                actions.push(UiAction::OpenUrl(card.link.clone().unwrap_or_default()));
            }
            r.hovered()
        };
        if picture {
            let pic = Rect::from_min_size(pos2(row.left(), row.center().y - 32.0), vec2(64.0, 64.0));
            ui.painter().rect_filled(pic, 12.0, Color32::from_black_alpha(163));
            match &card.picture {
                Some(Picture::Url(u)) => super::paint_cover(ui, pic, u, Rounding::same(12.0)),
                Some(Picture::Spotify) => {
                    egui::Image::new(super::add_server::tinted_svg("sp-logo-white", super::spotify_player::SPOTIFY, Color32::WHITE)).paint_at(ui, pic.shrink(12.0));
                }
                None => {}
            }
            ui.painter().rect_stroke(pic.shrink(0.5), 12.0, Stroke::new(1.0_f32, Color32::from_black_alpha(51)));
        }
        let x = rect.left() + text_x;
        let mut ty = row.center().y - (20.0 + info_h) / 2.0;
        let title_w = title.size().x;
        ui.painter().galley(pos2(x, ty + 1.0), title, Color32::WHITE);
        if hovered {
            ui.painter().hline(x..=x + title_w, ty + 18.5, Stroke::new(1.0_f32, Color32::WHITE));
        }
        ty += 20.0;
        let now = crate::app::now_ms();
        for (row, (g, h, gap)) in card.info.iter().zip(laid) {
            ty += gap;
            match row {
                Info::Text { .. } => {
                    if let Some(g) = g {
                        ui.painter().galley(pos2(x, ty), g, SECONDARY);
                    }
                }
                Info::Timer { glyph, start, end } => {
                    ui.painter().text(pos2(x, ty + 8.0), Align2::LEFT_CENTER, *glyph, icon_font(12.0), SECONDARY);
                    let elapsed = end.map_or(now, |e| e.min(now)).saturating_sub(*start) / 1000;
                    ui.painter().text(pos2(x + 16.0, ty + 8.0), Align2::LEFT_CENTER, clock(elapsed), FontId::proportional(12.0), SECONDARY);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(1000 - now % 1000));
                }
                Info::Party { seats, text } => {
                    let mut sx = x;
                    for seat in seats {
                        let r = Rect::from_min_size(pos2(sx, ty), vec2(16.0, 16.0));
                        match seat {
                            Seat::User(url, name) => super::paint_avatar(ui, r, url.clone(), name),
                            Seat::Unknown => {
                                ui.painter().circle_filled(r.center(), 8.0, Color32::from_black_alpha(102));
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, "?", FontId::proportional(10.0), SECONDARY);
                            }
                            Seat::Empty => {
                                ui.painter().circle_filled(r.center(), 8.0, Color32::from_black_alpha(51));
                            }
                        }
                        sx += 12.0;
                    }
                    if !seats.is_empty() {
                        sx += 4.0 + 4.0;
                    }
                    let g = line(ui, text, medium(12.0), SECONDARY, (rect.right() - pad - sx).max(1.0));
                    ui.painter().galley(pos2(sx, ty), g, SECONDARY);
                }
            }
            ty += h;
        }
        if let Some(g) = foot {
            let strip = Rect::from_min_max(pos2(rect.left(), rect.bottom() - foot_h), rect.max);
            ui.painter().rect_filled(strip, Rounding { nw: 0.0, ne: 0.0, sw: 12.0, se: 12.0 }, Color32::from_black_alpha(51));
            let icons_w = glyphs.len() as f32 * 12.0 + (glyphs.len() as f32 - 1.0) * 4.0;
            let (mut ix, iy, text_at) = if stacked {
                (strip.center().x - icons_w / 2.0, strip.top() + pad + 6.0, pos2(strip.center().x - g.size().x / 2.0, strip.top() + pad + 16.0))
            } else {
                let left = strip.center().x - (icons_w + 4.0 + g.size().x) / 2.0;
                (left, strip.center().y, pos2(left + icons_w + 4.0, strip.center().y - g.size().y / 2.0))
            };
            for glyph in glyphs {
                ui.painter().text(pos2(ix + 6.0, iy), Align2::CENTER_CENTER, glyph, icon_font(12.0), SECONDARY);
                ix += 16.0;
            }
            ui.painter().galley(text_at, g, SECONDARY);
        }
        if let Some((label, enabled, action)) = card.button {
            let b = Rect::from_min_size(pos2(rect.left() + pad, rect.bottom() - foot_h - pad - 40.0), vec2(w - 2.0 * pad, 40.0));
            let resp = super::button::Button::new(super::button::Look::OverlayPrimary, &label).enabled(enabled).show_at(ui, &self.theme, b, ui.id().with(("activity_invite_button", m.id)));
            if let Some(action) = action.filter(|_| resp.clicked()) {
                actions.push(action);
            }
        }
    }

    /// The small card for a game invite that's over: "Game Invitation", the
    /// game's 32 px icon and name, "This invite has expired".
    fn expired_card(&self, ui: &mut Ui, name: &str, icon: Option<String>) {
        let w = ui.available_width().min(350.0);
        let (rect, _) = ui.allocate_exact_size(vec2(w, 12.0 + 16.0 + 4.0 + 34.0 + 12.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let [a, b] = self.card_colours(icon.as_deref(), false);
        super::gradient::rounded_rect(ui.painter(), rect, 12.0, 45.0, &[(0.0, a), (1.0, b)]);
        let x = rect.left() + 12.0;
        let header = line(ui, tr("Game Invitation"), bold_font(12.0), SECONDARY, w - 24.0);
        ui.painter().galley(pos2(x, rect.top() + 12.0), header, SECONDARY);
        let row_top = rect.top() + 12.0 + 16.0 + 4.0;
        let pic = Rect::from_min_size(pos2(x, row_top + 1.0), vec2(32.0, 32.0));
        ui.painter().rect_filled(pic, 8.0, Color32::from_black_alpha(163));
        if let Some(u) = &icon {
            egui::Image::new(u.clone()).rounding(8.0).paint_at(ui, pic);
        }
        ui.painter().rect_stroke(pic.shrink(0.5), 8.0, Stroke::new(1.0_f32, Color32::from_black_alpha(51)));
        let tx = pic.right() + 8.0;
        let name = line(ui, name, bold_font(14.0), Color32::WHITE, rect.right() - 12.0 - tx);
        ui.painter().galley(pos2(tx, row_top), name, Color32::WHITE);
        let expired = line(ui, tr("This invite has expired"), FontId::proportional(12.0), SECONDARY, rect.right() - 12.0 - tx);
        ui.painter().galley(pos2(tx, row_top + 18.0), expired, SECONDARY);
    }

    /// The card's two colours: its picture's (darkened for white text), the
    /// card colour until it has loaded, black and purple for Spotify's
    /// white logo (whose white pixels Discord skips).
    fn card_colours(&self, picture: Option<&str>, spotify_logo: bool) -> [Color32; 2] {
        let pair = if spotify_logo {
            Some([[0, 0, 0], [38, 27, 50]])
        } else {
            picture.and_then(crate::palette::get_pair)
        };
        let base = self.theme.surface_high;
        let pair = pair.unwrap_or([[base.r(), base.g(), base.b()]; 2]);
        pair.map(|c| {
            let [r, g, b] = crate::palette::for_white_text(c);
            Color32::from_rgb(r, g, b)
        })
    }
}

/// Still on: under two hours old, the party in the presence, the same game.
fn live(m: &Message, act: &MessageActivity, presence: Option<&Activity>, app: Option<&AppInfo>) -> bool {
    if m.id.timestamp_ms() + LIVE_FOR_MS < crate::app::now_ms() {
        return false;
    }
    let Some(p) = presence else { return false };
    let party_matches = act.party_id.as_deref().is_none_or(|id| p.party.as_ref().and_then(|x| x.id.as_deref()) == Some(id));
    let app_matches = p.application_id.is_none() || p.application_id == app.map(|a| a.id);
    party_matches && app_matches
}

/// The footer's icons for a game's platforms, in Discord's order: phones
/// (one icon for both, else Android's or Apple's), PlayStation, Xbox, the
/// screen for desktop, the headset for VR.
fn platform_icons(bits: u8) -> Vec<&'static str> {
    use discord::model::platform as p;
    let mut out = Vec::new();
    match (bits & p::ANDROID != 0, bits & p::IOS != 0) {
        (true, true) => out.push(icon::MOBILE),
        (true, false) => out.push(icon::ANDROID),
        (false, true) => out.push(icon::APPLE),
        _ => {}
    }
    for (bit, glyph) in [(p::PLAYSTATION, icon::PLAYSTATION), (p::XBOX, icon::XBOX), (p::DESKTOP, icon::DESKTOP), (p::VR, icon::VR_HEADSET)] {
        if bits & bit != 0 {
            out.push(glyph);
        }
    }
    out
}

/// The card's header for an invite of `kind` to `name`.
fn header_for(kind: u8, name: &str) -> String {
    match kind {
        message_activity::LISTEN => trf("Invite to Listen Along on {name}", &[("name", &name)]),
        message_activity::WATCH => trf("Invite to Watch {name}", &[("name", &name)]),
        message_activity::JOIN => tr("Game Invitation").to_string(),
        _ => tr("Ask to Join").to_string(),
    }
}

/// An app's asset by key (`mp:` and platform keys as presences give them).
fn app_asset(app: Id, key: &str, size: u32) -> Option<String> {
    if key.chars().all(|c| c.is_ascii_digit()) && !key.is_empty() {
        return Some(format!("https://cdn.discordapp.com/app-assets/{app}/{key}.png?size={size}"));
    }
    Activity { application_id: Some(app), ..Default::default() }.asset_url(key)
}

/// m:ss, or h:mm:ss from an hour.
fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// One line, cut with "…" to `width`.
fn line(ui: &Ui, s: impl Into<String>, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    lines(ui, s, font, color, width, 1)
}

/// Up to `rows` lines, the last cut with "…".
fn lines(ui: &Ui, s: impl Into<String>, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple(s.into(), font, color, width.max(1.0));
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    ui.fonts(|f| f.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_reads_as_discord_reads_it() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(754), "12:34");
        assert_eq!(clock(3 * 3600 + 7 * 60 + 9), "3:07:09");
    }

    #[test]
    fn invites_are_headed_as_on_discord() {
        assert_eq!(header_for(message_activity::LISTEN, "Spotify"), "Invite to Listen Along on Spotify");
        assert_eq!(header_for(message_activity::JOIN, "Minecraft"), "Game Invitation");
        assert_eq!(header_for(message_activity::JOIN_REQUEST, "Minecraft"), "Ask to Join");
    }

    #[test]
    fn platforms_are_listed_in_discords_order() {
        let a: Activity = serde_json::from_value(serde_json::json!({ "name": "x", "supported_platforms": ["meta_quest", "desktop", "xbox", "ps4", "ios", "embedded"] })).unwrap();
        assert_eq!(platform_icons(a.supported_platforms), [icon::APPLE, icon::PLAYSTATION, icon::XBOX, icon::DESKTOP, icon::VR_HEADSET]);
        let both: Activity = serde_json::from_value(serde_json::json!({ "name": "x", "supported_platforms": ["android", "ios"] })).unwrap();
        assert_eq!(platform_icons(both.supported_platforms), [icon::MOBILE]);
        // No list, an empty one, null or only platforms without an icon: no footer.
        for v in [serde_json::json!({ "name": "x" }), serde_json::json!({ "name": "x", "supported_platforms": null }), serde_json::json!({ "name": "x", "supported_platforms": ["embedded", "samsung"] })] {
            let a: Activity = serde_json::from_value(v).unwrap();
            assert!(platform_icons(a.supported_platforms).is_empty());
        }
        // Never sent back.
        assert!(serde_json::to_value(&a).unwrap().get("supported_platforms").is_none());
    }
}
