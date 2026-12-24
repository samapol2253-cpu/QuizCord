//! Discord's Discover → Servers, in the app (measured side by side with
//! Discord, 2026-12-05): the left column's Discover nav, a bar of categories
//! and Search, each tab's banner, and the servers as cards four to a row. A
//! card opens the server in Discord's preview mode (one you're in opens as
//! usual), with its bar to go Back or Join.
//!
//! The requests are Discord web's (modules 808097, 449054 and the Discover
//! page's chunk): Home is `GET /discoverable-guilds?offset=0&limit=30` and a
//! category `?categories={id}`, each fetched again when shown 10 minutes
//! later; a search is `GET /discoverable-guilds/search`, 12 servers at a
//! time. A preview is `PUT /guilds/{id}/members/@me?lurker=true&…`, and it
//! ends with `DELETE /users/@me/guilds/{id}` `{"lurking": true}` once you go
//! anywhere else, as Discord's client ends it.

use super::GuildBadge;
use crate::app::RustCord;
use crate::i18n::{tr, trf};
use crate::store::Store;
use crate::style::{bold_font, icon, medium, Theme};
use discord::model::Id;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Frame, Key, Margin, Pos2, Rect, ScrollArea, Sense, Stroke, TextEdit, TopBottomPanel, Ui};
use reqwest::Method;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// A tab of Discover's bar: its label, its banner's title and line, the
/// heading over its servers, and Discord's category for it (none: Home).
struct Tab {
    label: &'static str,
    title: &'static str,
    blurb: &'static str,
    heading: &'static str,
    category: Option<u32>,
}

/// Discord's tabs, its categories by id (its Student Hubs isn't here).
const TABS: [Tab; 6] = [
    Tab { label: "Home", title: "Find your community on Discord", blurb: "From gaming, to music, to learning, there's a place for you.", heading: "Featured Servers", category: None },
    Tab { label: "Gaming", title: "Gaming", blurb: "Get updates, connect with developers, and chat with other players.", heading: "Popular Gaming Servers", category: Some(1) },
    Tab { label: "Music", title: "Music", blurb: "Get updates, connect with artists, and chat with other music fans.", heading: "Popular Music Servers", category: Some(2) },
    Tab { label: "Entertainment", title: "Entertainment", blurb: "Connect with your favorite creators and their fans.", heading: "Popular Entertainment Servers", category: Some(3) },
    Tab { label: "Science & Tech", title: "Science & Tech", blurb: "Connect with developers, aficionados, and technology brands.", heading: "Popular Science & Tech Servers", category: Some(5) },
    Tab { label: "Education", title: "Education", blurb: "Connect with students, teachers, and learning centers.", heading: "Popular Education Servers", category: Some(6) },
];
const LIST_TAGS: [&str; 6] = ["discover:list:0", "discover:list:1", "discover:list:2", "discover:list:3", "discover:list:4", "discover:list:5"];
const SEARCH_TAG: &str = "discover:search:";
const PREVIEW_TAG: &str = "discover:preview";
const JOIN_TAG: &str = "discover:join";
const LEAVE_TAG: &str = "discover:leave";

const BAR_H: f32 = 49.0;
const HERO_H: f32 = 299.0;
/// The cards' column, centred: 4 × 302 px and the gaps.
const GRID_MAX: f32 = 1260.0;
const GAP: f32 = 16.0;
const CARD_MIN: f32 = 248.0;
/// Discord web fetches a tab's servers again when it's shown this long after.
const FRESH_FOR: Duration = Duration::from_secs(10 * 60);
/// Search results come this many at a time, as on Discord web.
const SEARCH_PAGE: usize = 12;

/// A server as Discover lists it.
struct Server {
    id: Id,
    name: String,
    description: String,
    icon: Option<String>,
    splash: Option<String>,
    online: Option<u64>,
    members: Option<u64>,
    badge: Option<GuildBadge>,
}

/// Discord's list (`{"guilds": [...]}`) as cards, parsed once when it
/// arrives. Pictures are asked for at the size they're drawn (`px`: pixels
/// per point), as Discord web asks for them.
fn parse(v: &Value, px: f32) -> Vec<Server> {
    let Some(list) = v["guilds"].as_array() else { return Vec::new() };
    let (splash, icon) = (super::cdn_size(300.0 * px), super::cdn_size(48.0 * px));
    list.iter()
        .filter_map(|g| {
            let id = Id::from_value(&g["id"])?;
            let has = |f: &str| g["features"].as_array().is_some_and(|l| l.iter().any(|x| x.as_str() == Some(f)));
            let badge = if has("VERIFIED") {
                Some(GuildBadge::Verified)
            } else if has("PARTNERED") {
                Some(GuildBadge::Partnered)
            } else if has("COMMUNITY") {
                // (Level 1 takes two boosts.)
                Some(GuildBadge::Community { boosted: g["premium_subscription_count"].as_u64().unwrap_or(0) >= 2 })
            } else {
                None
            };
            Some(Server {
                id,
                name: g["name"].as_str()?.to_string(),
                description: g["description"].as_str().unwrap_or_default().replace('\n', " "),
                icon: g["icon"].as_str().map(|h| format!("https://cdn.discordapp.com/icons/{id}/{h}.png?size={icon}")),
                // (Without a discovery splash Discord shows a picture of its own.)
                splash: g["discovery_splash"].as_str().map(|h| format!("https://cdn.discordapp.com/discovery-splashes/{id}/{h}.jpg?size={splash}")),
                online: g["approximate_presence_count"].as_u64(),
                members: g["approximate_member_count"].as_u64(),
                badge,
            })
        })
        .collect()
}

/// `encodeURIComponent`, as Discord web writes its query strings.
fn uri_component(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => out.push(b as char),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// A version 4 UUID without its dashes: Discord's `recommendation_load_id`
/// for a visit to Discover.
fn load_id() -> String {
    let mut id = rand::random::<u128>();
    id = (id & !(0xf << 76)) | (0x4 << 76);
    id = (id & !(0x3 << 62)) | (0x2 << 62);
    format!("{id:032x}")
}

/// Home's or a category's servers as Discord last sent them.
struct Listing {
    at: Instant,
    servers: Result<Vec<Server>, String>,
}

/// What Discover keeps while RustCord runs: each tab's servers and the
/// server being previewed.
#[derive(Default)]
pub struct Discovery {
    lists: [Option<Listing>; 6],
    /// The server previewed from Discover, and whether it has been opened.
    lurk: Option<(Id, bool)>,
    /// The server whose Join is on its way.
    joining: Option<Id>,
    /// Discord's "join first" prompt, open over what was tried.
    prompt: Option<JoinPrompt>,
    /// A preview started outside Discover (an emoji's popout): the channel
    /// open then, so it opens only if you're still there when it arrives.
    from: Option<Option<Id>>,
}

impl Discovery {
    /// A new gateway session: Discord has ended any preview.
    pub fn session_ended(&mut self) {
        self.lurk = None;
        self.from = None;
        self.prompt = None;
    }

    /// In a server you only preview, Discord's client sends nothing and asks
    /// you to join instead. True (and the prompt open) when `channel` is in one.
    fn ask_to_join(&mut self, store: &Store, channel: Id, ask: JoinAsk, at: Option<Pos2>, frame: u64) -> bool {
        let Some(guild) = store.channels.get(&channel).and_then(|c| c.guild_id).filter(|g| store.lurking.contains(g)) else { return false };
        self.prompt = Some(JoinPrompt { guild, ask, at, opened: frame });
        true
    }
}

/// What needs you to join a server you're previewing, and so which of
/// Discord's prompts asks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinAsk {
    /// Clicking a reaction: a popout over it (web module 698405).
    React,
    /// Voting in a poll, or taking your vote back: an alert (the poll
    /// actions of web's poll chunk).
    Vote,
    SeeVotes,
    RemoveVote,
}

impl JoinAsk {
    fn title(self) -> &'static str {
        match self {
            JoinAsk::React => "You can't react until you join!",
            JoinAsk::Vote => "You can't vote on this poll yet!",
            JoinAsk::SeeVotes => "You can't see votes on this poll yet!",
            JoinAsk::RemoveVote => "You can't remove your vote unless you're a member.",
        }
    }

    fn body(self) -> &'static str {
        match self {
            JoinAsk::React => "You have to join the community first before you can interact.",
            JoinAsk::Vote | JoinAsk::SeeVotes => "You have to join the community before you can use polls.",
            JoinAsk::RemoveVote => "You have to re-join the community before you can use polls again.",
        }
    }

    /// Where its Join says it was pressed (Discord's join sources).
    fn source(self) -> &'static str {
        match self {
            JoinAsk::React => "Chat Input Blocker - Lurker Mode",
            JoinAsk::Vote | JoinAsk::SeeVotes | JoinAsk::RemoveVote => "Poll Alert",
        }
    }
}

/// The open prompt: its server, what was tried, where (a popout's point;
/// none for an alert), and the frame it opened in.
struct JoinPrompt {
    guild: Id,
    ask: JoinAsk,
    at: Option<Pos2>,
    opened: u64,
}

/// A search and its results so far.
struct Search {
    /// As typed: Discord web sends it so.
    query: String,
    /// Its answers' tag, unlike any earlier search's.
    tag: String,
    servers: Vec<Server>,
    total: usize,
    /// A page came back short: there are no more.
    done: bool,
    error: Option<String>,
}

/// Discover while it's open.
pub struct Discover {
    tab: usize,
    /// The tab this visit last made sure was fresh.
    checked: Option<usize>,
    input: String,
    search: Option<Search>,
    searches: u64,
    load_id: String,
}

/// What was clicked in Discover's bar.
#[derive(Default)]
struct BarAct {
    tab: Option<usize>,
    submit: bool,
    clear: bool,
}

/// Columns and card width for a page `w` wide: as many 248+ px cards as fit, at most four.
fn grid(w: f32) -> (usize, f32) {
    let w = w.min(GRID_MAX);
    let cols = (((w + GAP) / (CARD_MIN + GAP)).floor() as usize).clamp(1, 4);
    (cols, (w - GAP * (cols as f32 - 1.0)) / cols as f32)
}

impl RustCord {
    /// Discord's Discover, on Servers (the rail's compass, and Add Friend's
    /// "Explore Discoverable Servers").
    pub fn open_discover(&mut self) {
        self.current_guild = None;
        self.select_channel(None);
        self.add_server = None;
        // (Answers to an earlier visit's searches aren't wanted any more.)
        self.api_results.retain(|k, _| !k.starts_with(SEARCH_TAG));
        self.discover = Some(Discover { tab: 0, checked: None, input: String::new(), search: None, searches: 0, load_id: load_id() });
    }

    /// The left column on Discover: Discord's Servers, the page that's open.
    pub fn discover_nav(&self, ui: &mut Ui, t: &Theme) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
        let r = r.shrink2(vec2(8.0, 0.0));
        ui.painter().rect_filled(r, 8.0, crate::style::overlay(0.12));
        let glyph = Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(20.0, 20.0));
        egui::Image::new(super::add_server::tinted_svg("discover-nav", super::add_server::RAIL_DISCOVER, t.header_primary)).paint_at(ui, glyph);
        ui.painter().text(pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, tr("Servers"), medium(16.0), t.header_primary);
    }

    /// Discover's page: the bar, then the tab's banner and servers, or a
    /// search's results.
    pub fn discover_ui(&mut self, ui: &mut Ui) {
        let Some(mut d) = self.discover.take() else { return };
        let t = self.theme.clone();
        self.discover_answers(&mut d);
        let page = ui.max_rect();
        let act = bar(ui, &t, page, &mut d);
        let body = Rect::from_min_max(pos2(page.left(), page.top() + BAR_H), page.max);
        let opening = self.discovery.lurk.filter(|(_, opened)| !opened).map(|(g, _)| g);
        let (mut open, mut more) = (None, false);
        let searching = d.search.as_ref().is_some_and(|s| self.api_busy(&s.tag));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(body), |ui| {
            let salt = ("discover_page", d.tab, d.search.as_ref().map(|s| s.tag.clone()));
            ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show(ui, |ui| match &d.search {
                Some(s) => (open, more) = search_page(ui, &t, s, searching, opening),
                None => open = tab_page(ui, &t, &TABS[d.tab], self.discovery.lists[d.tab].as_ref(), opening),
            });
        });

        if let Some(i) = act.tab {
            d.tab = i;
        }
        if act.clear {
            d.search = None;
            d.input.clear();
        }
        // Discord web searches on Enter, once per query.
        if act.submit && !d.input.trim().is_empty() && d.search.as_ref().map_or(true, |s| s.query != d.input) {
            d.searches += 1;
            self.api_results.retain(|k, _| !k.starts_with(SEARCH_TAG));
            let s = Search { query: d.input.clone(), tag: format!("{SEARCH_TAG}{}", d.searches), servers: Vec::new(), total: 0, done: false, error: None };
            self.search_request(&s);
            d.search = Some(s);
        } else if let Some(s) = d.search.as_ref().filter(|_| more && !searching) {
            self.search_request(s);
        }
        let load_id = d.load_id.clone();
        self.discover = Some(d);
        if let Some(id) = open {
            self.preview(id, Some(&load_id));
        }
    }

    /// Discord's answers for the tab or search showing, parsed once; and the
    /// tab's servers fetched as it's shown, unless they're fresh.
    fn discover_answers(&mut self, d: &mut Discover) {
        let px = self.ctx.pixels_per_point();
        let tag = LIST_TAGS[d.tab];
        if let Some(r) = self.api_take(tag) {
            self.discovery.lists[d.tab] = Some(Listing { at: Instant::now(), servers: r.map(|v| parse(&v, px)) });
        }
        // (Like Discord web, not before the gateway is connected.)
        if d.checked != Some(d.tab) && self.gateway_session.is_some() {
            d.checked = Some(d.tab);
            let fresh = self.discovery.lists[d.tab].as_ref().is_some_and(|l| l.servers.is_ok() && l.at.elapsed() < FRESH_FOR);
            if !fresh && !self.api_busy(tag) {
                let path = match TABS[d.tab].category {
                    None => "/discoverable-guilds?offset=0&limit=30".to_string(),
                    Some(c) => format!("/discoverable-guilds?categories={c}"),
                };
                self.api(tag, Method::GET, path, None);
            }
        }
        if let Some(s) = d.search.as_mut() {
            match self.api_take(&s.tag) {
                Some(Ok(v)) => {
                    let page = parse(&v, px);
                    s.done = page.len() < SEARCH_PAGE;
                    s.total = v["total_count"].as_u64().unwrap_or(0) as usize;
                    s.servers.extend(page);
                }
                Some(Err(e)) => s.error = Some(e),
                None => {}
            }
        }
    }

    /// A search's next page (the first also asks for each category's count, as on Discord web).
    fn search_request(&mut self, s: &Search) {
        let offset = s.servers.len();
        let path = format!("/discoverable-guilds/search?query={}&offset={offset}&limit={SEARCH_PAGE}&with_counts={}", uri_component(&s.query), offset == 0);
        self.api(&s.tag, Method::GET, path, None);
    }

    /// A card clicked: a server you're in opens; any other opens in Discord's
    /// preview mode once the gateway brings it.
    fn preview(&mut self, id: Id, load_id: Option<&str>) {
        if self.store.guilds.contains_key(&id) {
            if self.store.lurking.contains(&id) {
                self.discovery.lurk = Some((id, true));
            }
            self.select_guild(Some(id));
            return;
        }
        if self.api_busy(PREVIEW_TAG) {
            return;
        }
        let Some(session) = self.gateway_session.clone() else { return };
        // (From elsewhere Discord web sends neither the load id nor a location.)
        let from_discover = load_id.map(|l| format!("&recommendation_load_id={l}&location=Guild%20Discovery")).unwrap_or_default();
        let path = format!("/guilds/{id}/members/@me?lurker=true&session_id={session}{from_discover}");
        self.api_context(PREVIEW_TAG, Method::PUT, path, Some(json!({})), json!({}));
        self.store.lurking.insert(id);
        self.discovery.lurk = Some((id, false));
    }

    /// Preview a server from outside Discover, as an emoji's "Join Server"
    /// does (Discord web's `startLurking` without a load id).
    pub fn preview_guild(&mut self, id: Id) {
        self.discovery.from = (!self.store.guilds.contains_key(&id)).then_some(self.current_channel);
        self.preview(id, None);
    }

    /// End a preview as Discord's client does.
    pub fn stop_lurking(&mut self, guild: Id) {
        if self.discovery.lurk.is_some_and(|(g, _)| g == guild) {
            self.discovery.lurk = None;
        }
        self.api(LEAVE_TAG, Method::DELETE, format!("/users/@me/guilds/{guild}"), Some(json!({ "lurking": true })));
    }

    /// Every frame: the preview's answers; the previewed server opened once
    /// it arrives, and left once you've gone anywhere else.
    pub fn discover_tick(&mut self) {
        let _ = self.api_take(LEAVE_TAG);
        if let Some(r) = self.api_take(JOIN_TAG) {
            let joined = self.discovery.joining.take();
            match r {
                Ok(_) => {
                    if let Some(g) = joined {
                        // (Its rules screening opens once it arrives, as on Discord web.)
                        self.gate.joined = Some(g);
                        self.store.lurking.remove(&g);
                        if self.discovery.lurk.is_some_and(|(l, _)| l == g) {
                            self.discovery.lurk = None;
                        }
                    }
                }
                Err(e) => {
                    log::warn!("discover: join failed: {e}");
                    self.toast(tr("Unable to join this server.").to_string(), true);
                }
            }
        }
        let Some((g, opened)) = self.discovery.lurk else { return };
        if let Some(Err(e)) = self.api_take(PREVIEW_TAG) {
            self.discovery.lurk = None;
            self.store.lurking.remove(&g);
            self.toast(trf("Couldn't load this server: {error}", &[("error", &e)]), true);
            return;
        }
        if !opened {
            if self.store.guilds.contains_key(&g) {
                let from = self.discovery.from.take();
                if self.discover.is_some() || from.is_some_and(|c| c == self.current_channel) {
                    self.select_guild(Some(g));
                    self.discovery.lurk = Some((g, true));
                } else {
                    // (Gone elsewhere while it loaded.)
                    self.stop_lurking(g);
                }
            }
        } else if self.current_guild != Some(g) {
            self.stop_lurking(g);
        }
    }

    /// Discord's bar over a server you're previewing: Back (leave it, back
    /// to Discover), "You are currently in preview mode…", and Join. True
    /// while it shows.
    pub fn preview_bar(&mut self, ctx: &egui::Context) -> bool {
        let Some(g) = self.current_guild.filter(|g| self.store.lurking.contains(g)) else { return false };
        let Some(name) = self.store.guilds.get(&g).map(|gs| gs.guild.name.clone()) else { return false };
        let busy = self.api_busy(JOIN_TAG);
        let (mut back, mut join) = (false, false);
        TopBottomPanel::top("preview_bar").exact_height(40.0).show_separator_line(false).frame(Frame::none().fill(self.theme.accent)).show(ctx, |ui| {
            let r = ui.max_rect();
            back = outline_button(ui, pos2(r.left() + 8.0, r.center().y), Some(icon::ARROW_LEFT), tr("Back"), "preview_back", false).clicked();
            let line = ui.painter().layout_no_wrap(tr("You are currently in preview mode. Join this server to start chatting!").to_string(), medium(14.0), Color32::WHITE);
            let label = trf("Join {guild}", &[("guild", &name)]);
            let join_w = ui.painter().layout_no_wrap(label.clone(), medium(14.0), Color32::WHITE).size().x + 20.0;
            let x = (r.center().x - (line.size().x + 12.0 + join_w) / 2.0).max(r.left() + 120.0);
            ui.painter().galley(pos2(x, r.center().y - line.size().y / 2.0), line.clone(), Color32::WHITE);
            join = outline_button(ui, pos2(x + line.size().x + 12.0, r.center().y), None, &label, "preview_join", busy).clicked() && !busy;
        });
        if back {
            self.stop_lurking(g);
            self.open_discover();
        } else if join {
            self.join_previewed(g, "Notice - Lurker Mode");
        }
        true
    }

    /// Join the server you're previewing, as Discord's client does from
    /// `source` (its bar, a reaction's popout, a poll's alert).
    fn join_previewed(&mut self, g: Id, source: &str) {
        self.join_server(g, Some(source));
    }

    /// Join `g` (from a preview or an emoji's popout); Discord web's
    /// `joinGuild` sends an empty context without a source.
    pub fn join_server(&mut self, g: Id, source: Option<&str>) {
        if self.api_busy(JOIN_TAG) {
            return;
        }
        self.discovery.joining = Some(g);
        let context = source.map_or_else(|| json!({}), |s| json!({ "source": s }));
        self.api_context(JOIN_TAG, Method::PUT, format!("/guilds/{g}/members/@me?lurker=false"), Some(json!({})), context);
    }

    /// Before anything that writes in `channel`: in a server you only
    /// preview, Discord's prompt to join opens instead (a reaction's over the
    /// pointer) and nothing is sent. True when it did.
    pub fn join_first(&mut self, channel: Id, ask: JoinAsk) -> bool {
        // A member still at the rules screening: the form (Discord web's
        // reaction click opens it).
        if ask == JoinAsk::React && self.screening_stops(self.store.channels.get(&channel).and_then(|c| c.guild_id)) {
            return true;
        }
        let at = if ask == JoinAsk::React { self.ctx.input(|i| i.pointer.interact_pos()) } else { None };
        let frame = self.ctx.cumulative_pass_nr();
        self.discovery.ask_to_join(&self.store, channel, ask, at, frame)
    }

    /// The open "join first" prompt: Discord's popout over a reaction, or its
    /// alert for polls. "Join this server" joins; "I'm not ready yet", Esc or
    /// a click outside closes it.
    pub fn join_prompt_ui(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.discovery.prompt else { return };
        // Joined or gone meanwhile: nothing to ask.
        if !self.store.lurking.contains(&p.guild) {
            self.discovery.prompt = None;
            return;
        }
        let (guild, ask, at, opened) = (p.guild, p.ask, p.at, p.opened);
        let t = self.theme.clone();
        let (mut join, mut close) = (false, ctx.input(|i| i.key_pressed(Key::Escape)));
        let rect = match at {
            Some(at) => {
                let area = egui::Area::new(egui::Id::new("join_first")).order(egui::Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(at - vec2(0.0, 12.0)).constrain(true).show(ctx, |ui| {
                    Frame::none()
                        .fill(t.bg_floating)
                        .rounding(8.0)
                        .stroke(Stroke::new(1.0_f32, t.border_subtle))
                        .shadow(egui::epaint::Shadow { offset: vec2(0.0, 8.0), blur: 16.0, spread: 0.0, color: Color32::from_black_alpha(60) })
                        .inner_margin(Margin::same(16.0))
                        .show(ui, |ui| prompt_body(ui, &t, ask, 288.0, bold_font(16.0), 14.0, &mut join, &mut close));
                });
                Some(area.response.rect)
            }
            None => {
                let dimmed = super::guild_pages::modal_frame(ctx, &t, "join_first", 440.0, |ui| {
                    Frame::none().inner_margin(Margin::same(24.0)).show(ui, |ui| prompt_body(ui, &t, ask, 392.0, bold_font(20.0), 16.0, &mut join, &mut close));
                });
                close |= dimmed;
                None
            }
        };
        let pressed_off = rect.is_some_and(|r| ctx.cumulative_pass_nr() > opened + 1 && super::pressed_outside(ctx, r));
        if join {
            self.join_previewed(guild, ask.source());
        }
        if join || close || pressed_off {
            self.discovery.prompt = None;
        }
    }
}

/// The prompt's title, line and buttons, `width` wide.
#[allow(clippy::too_many_arguments)]
fn prompt_body(ui: &mut Ui, t: &Theme, ask: JoinAsk, width: f32, title: FontId, body: f32, join: &mut bool, close: &mut bool) {
    ui.set_width(width);
    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
    ui.add(egui::Label::new(egui::RichText::new(tr(ask.title())).font(title).color(t.header_primary)).wrap());
    ui.add_space(8.0);
    ui.add(egui::Label::new(egui::RichText::new(tr(ask.body())).size(body).color(t.text_normal)).wrap());
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        *join |= prompt_button(ui, t, "Join this server", true).clicked();
        *close |= prompt_button(ui, t, "I'm not ready yet", false).clicked();
    });
}

/// Discord's primary button, or its blank one (just the label).
fn prompt_button(ui: &mut Ui, t: &Theme, label: &str, primary: bool) -> egui::Response {
    let g = ui.painter().layout_no_wrap(tr(label).to_string(), medium(14.0), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 32.0, 32.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let fg = if primary {
        ui.painter().rect_filled(r, 8.0, if resp.hovered() { t.accent_hover() } else { t.accent });
        Color32::WHITE
    } else {
        if resp.hovered() {
            ui.painter().hline(r.x_range().shrink(16.0), r.center().y + g.size().y / 2.0, Stroke::new(1.0_f32, t.text_normal));
        }
        t.text_normal
    };
    ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.center().y - g.size().y / 2.0), g, fg);
    resp
}

/// Discord's white-outlined button on its coloured bars, from `left`
/// (centre line); dimmed while `busy`.
fn outline_button(ui: &mut Ui, left: egui::Pos2, glyph: Option<&str>, label: &str, id: &str, busy: bool) -> egui::Response {
    let color = if busy { Color32::from_white_alpha(140) } else { Color32::WHITE };
    let g = ui.painter().layout_no_wrap(label.to_string(), medium(14.0), color);
    let lead = if glyph.is_some() { 18.0 } else { 0.0 };
    let r = Rect::from_min_size(pos2(left.x, left.y - 12.0), vec2(g.size().x + lead + 20.0, 24.0));
    let resp = ui.interact(r, egui::Id::new(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() && !busy {
        ui.painter().rect_filled(r, 4.0, Color32::from_white_alpha(26));
    }
    ui.painter().rect_stroke(r, 4.0, Stroke::new(1.0_f32, color));
    if let Some(glyph) = glyph {
        super::paint_icon(ui.painter(), Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(14.0, 14.0)), glyph, color);
    }
    ui.painter().galley(pos2(r.left() + 10.0 + lead, r.center().y - g.size().y / 2.0), g, color);
    resp
}

/// Discover's bar: its icon, the tabs (a search's heading instead while one
/// shows), and Search at the right; over the banner's top on a tab.
fn bar(ui: &mut Ui, t: &Theme, page: Rect, d: &mut Discover) -> BarAct {
    let mut act = BarAct::default();
    let bar = Rect::from_min_size(page.min, vec2(page.width(), BAR_H));
    if d.search.is_none() {
        hero_fill(ui.painter(), bar, false);
    }
    ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0_f32, t.border_subtle));
    let glyph = Rect::from_center_size(pos2(bar.left() + 28.0, bar.center().y), vec2(22.0, 22.0));
    egui::Image::new(super::add_server::tinted_svg("discover-bar", super::add_server::RAIL_DISCOVER, t.header_primary)).paint_at(ui, glyph);
    let mut x = bar.left() + 60.0;
    match &d.search {
        Some(s) => {
            let heading = trf("Search results for \"{query}\"", &[("query", &s.query)]);
            let clip = Rect::from_min_max(pos2(x, bar.top()), pos2(bar.right() - 280.0, bar.bottom()));
            ui.painter().with_clip_rect(clip).text(pos2(x, bar.center().y), Align2::LEFT_CENTER, heading, medium(15.0), t.header_primary);
        }
        None => {
            for (i, tab) in TABS.iter().enumerate() {
                let selected = d.tab == i;
                let g = ui.painter().layout_no_wrap(tr(tab.label).to_string(), medium(15.0), Color32::WHITE);
                let r = Rect::from_min_size(pos2(x, bar.top()), vec2(g.size().x, BAR_H - 1.0));
                let resp = ui.interact(r, egui::Id::new(("discover_tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let color = if selected || resp.hovered() { t.header_primary } else { t.header_secondary };
                ui.painter().galley_with_override_text_color(pos2(x, bar.center().y - g.size().y / 2.0), g.clone(), color);
                if selected {
                    ui.painter().rect_filled(Rect::from_min_max(pos2(x, bar.bottom() - 3.0), pos2(x + g.size().x, bar.bottom() - 1.0)), 1.0, t.header_primary);
                }
                if resp.clicked() {
                    act.tab = Some(i);
                }
                x += g.size().x + 24.0;
            }
        }
    }
    let field = Rect::from_min_size(pos2(bar.right() - 16.0 - 240.0, bar.center().y - 16.0), vec2(240.0, 32.0));
    ui.painter().rect(field, 8.0, Color32::from_black_alpha(60), Stroke::new(1.0_f32, crate::style::rgba(151, 151, 159, 51)));
    ui.painter().text(pos2(field.left() + 16.0, field.center().y), Align2::CENTER_CENTER, icon::SEARCH, crate::style::icon_font(14.0), t.interactive_normal);
    let clear_w = if d.search.is_some() { 24.0 } else { 0.0 };
    let edit = TextEdit::singleline(&mut d.input)
        .id(egui::Id::new("discover_search"))
        .frame(false)
        .margin(Margin::symmetric(0.0, 0.0))
        .hint_text(egui::RichText::new(tr("Search")).color(t.text_muted))
        .font(FontId::proportional(15.0))
        .text_color(t.text_normal)
        .vertical_align(egui::Align::Center);
    let resp = ui.put(Rect::from_min_max(pos2(field.left() + 32.0, field.top() + 1.0), pos2(field.right() - 8.0 - clear_w, field.bottom() - 1.0)), edit);
    act.submit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if d.search.is_some() {
        let r = Rect::from_center_size(pos2(field.right() - 18.0, field.center().y), vec2(20.0, 20.0));
        let x = ui.interact(r, egui::Id::new("discover_search_clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        super::paint_icon(ui.painter(), r.shrink(3.0), icon::CLOSE, if x.hovered() { t.header_primary } else { t.interactive_normal });
        act.clear = x.clicked();
    }
    act
}

/// Where the cards go on this page: columns, card width, the column's left.
fn columns(ui: &Ui) -> (usize, f32, f32) {
    let (cols, card_w) = grid(ui.available_width() - 64.0);
    let grid_w = card_w * cols as f32 + GAP * (cols as f32 - 1.0);
    (cols, card_w, ui.max_rect().left() + (ui.available_width() - grid_w) / 2.0)
}

/// A tab: its banner, its heading, and its servers. Returns the card clicked.
fn tab_page(ui: &mut Ui, t: &Theme, tab: &Tab, list: Option<&Listing>, opening: Option<Id>) -> Option<Id> {
    let (cols, card_w, left) = columns(ui);
    let (hero, _) = ui.allocate_exact_size(vec2(ui.available_width(), HERO_H), Sense::hover());
    hero_fill(ui.painter(), hero, true);
    hero_text(ui, hero, left + 11.0, tab);
    ui.add_space(24.0);
    let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(pos2(left + 11.0, hr.center().y), Align2::LEFT_CENTER, tr(tab.heading), bold_font(20.0), t.header_primary);
    ui.add_space(16.0);
    let open = match list.map(|l| &l.servers) {
        None => {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(28.0)));
            None
        }
        Some(Err(e)) => {
            message(ui, t, &trf("Couldn't load this: {e}", &[("e", e)]), None);
            None
        }
        Some(Ok(servers)) if servers.is_empty() => {
            message(ui, t, tr("No results found"), None);
            None
        }
        Some(Ok(servers)) => cards(ui, t, servers, cols, card_w, left, opening),
    };
    ui.add_space(32.0);
    open
}

/// A search's results. Returns the card clicked and whether the end of the
/// list is in view (time for the next page).
fn search_page(ui: &mut Ui, t: &Theme, s: &Search, busy: bool, opening: Option<Id>) -> (Option<Id>, bool) {
    let (cols, card_w, left) = columns(ui);
    ui.add_space(24.0);
    let mut open = None;
    let mut more = false;
    if s.servers.is_empty() {
        if busy {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(28.0)));
        } else if let Some(e) = &s.error {
            message(ui, t, &trf("Couldn't load this: {e}", &[("e", e)]), None);
        } else {
            message(ui, t, tr("No results found"), Some(tr("Try searching for something else.")));
        }
    } else {
        open = cards(ui, t, &s.servers, cols, card_w, left, opening);
        if !s.done && s.error.is_none() && s.servers.len() < s.total {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
            if ui.is_rect_visible(row) {
                more = true;
                egui::Spinner::new().size(24.0).paint_at(ui, Rect::from_center_size(row.center(), vec2(24.0, 24.0)));
            }
        }
    }
    ui.add_space(32.0);
    (open, more)
}

/// A line (and a second under it) in the page's middle: empty or failed lists.
fn message(ui: &mut Ui, t: &Theme, text: &str, sub: Option<&str>) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(text).font(bold_font(20.0)).color(t.header_primary));
        if let Some(sub) = sub {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(sub).size(15.0).color(t.text_muted));
        }
    });
}

/// The servers as cards, `cols` to a row. Returns the one clicked.
fn cards(ui: &mut Ui, t: &Theme, servers: &[Server], cols: usize, card_w: f32, left: f32, opening: Option<Id>) -> Option<Id> {
    let card_h = (card_w * 146.0 / 302.0).round() + 174.0;
    let mut open = None;
    for row in servers.chunks(cols) {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), card_h), Sense::hover());
        if ui.is_rect_visible(line) {
            for (i, s) in row.iter().enumerate() {
                let rect = Rect::from_min_size(pos2(left + i as f32 * (card_w + GAP), line.top()), vec2(card_w, card_h));
                if server_card(ui, t, rect, s, opening == Some(s.id)).clicked() {
                    open = Some(s.id);
                }
            }
        }
        ui.add_space(GAP);
    }
    open
}

/// The banner's title (Ginto Nord capitals) and the line under it, from `left`.
fn hero_text(ui: &Ui, hero: Rect, left: f32, tab: &Tab) {
    let font = FontId::new(46.0, egui::FontFamily::Name(crate::style::GINTO_BOLD.into()));
    let width = (hero.right() - left - 32.0).min(640.0);
    let head = ui.painter().layout(tr(tab.title).to_uppercase(), font, Color32::WHITE, width);
    let top = hero.top() + 88.0;
    let below = top + head.size().y;
    ui.painter().galley(pos2(left, top), head, Color32::WHITE);
    let sub = ui.painter().layout(tr(tab.blurb).to_string(), FontId::proportional(16.0), crate::style::rgba(219, 222, 225, 255), width);
    ui.painter().galley(pos2(left, below + 12.0), sub, Color32::WHITE);
}

/// Discord's banner: blue at the left fading to near black at the right,
/// and with `fade` a little darker at the bottom (the bar over its top has
/// the top's colours).
fn hero_fill(p: &egui::Painter, r: Rect, fade: bool) {
    let stops = [(0.0, Color32::from_rgb(0x20, 0x43, 0x82)), (0.45, Color32::from_rgb(0x15, 0x12, 0x55)), (1.0, Color32::from_rgb(0x08, 0x07, 0x21))];
    let mut mesh = egui::Mesh::default();
    for (i, (at, c)) in stops.iter().enumerate() {
        let x = r.left() + r.width() * at;
        mesh.colored_vertex(pos2(x, r.top()), *c);
        mesh.colored_vertex(pos2(x, r.bottom()), if fade { c.gamma_multiply(0.85).to_opaque() } else { *c });
        if i > 0 {
            let k = (i as u32) * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}

/// Text in at most `rows` lines of `width`, cut short with "…".
fn clipped(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, width);
    job.wrap.max_rows = rows;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

/// One server's card: its picture, icon, badge and name, description (three
/// lines at most) and counts. `opening`: its preview is on its way.
fn server_card(ui: &mut Ui, t: &Theme, rect: Rect, s: &Server, opening: bool) -> egui::Response {
    let resp = ui.interact(rect, egui::Id::new(("discover_card", s.id.0)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let bg = if resp.hovered() { t.bg_hover } else { t.bg_secondary };
    ui.painter().rect(rect, 8.0, bg, Stroke::new(1.0_f32, crate::style::overlay(0.08)));
    let banner = Rect::from_min_size(rect.min, vec2(rect.width(), (rect.width() * 146.0 / 302.0).round()));
    let round = egui::Rounding { nw: 8.0, ne: 8.0, sw: 0.0, se: 0.0 };
    ui.painter().rect_filled(banner, round, t.bg_tertiary);
    if let Some(url) = &s.splash {
        super::paint_cover(ui, banner, url, round);
    }
    // The icon in a squircle ringed in the card's colour, or its initials.
    let icon_r = Rect::from_min_size(pos2(rect.left() + 16.0, banner.bottom() - 28.0), vec2(48.0, 48.0));
    super::fill_squircle(ui.painter(), icon_r.expand(4.0), bg);
    if !s.icon.as_deref().is_some_and(|url| super::paint_squircle_image(ui, icon_r, url)) {
        super::fill_squircle(ui.painter(), icon_r, t.bg_tertiary);
        ui.painter().with_clip_rect(icon_r).text(icon_r.center(), Align2::CENTER_CENTER, super::acronym(&s.name), medium(16.0), t.header_primary);
    }
    let x = rect.left() + 16.0;
    let width = rect.width() - 32.0;
    let name_y = banner.bottom() + 40.0;
    let mut name_x = x;
    if let Some(badge) = s.badge {
        super::guild_badge::paint(ui.painter(), t, pos2(x + 9.0, name_y), badge, false);
        name_x += 24.0;
    }
    let name = clipped(ui, &s.name, bold_font(16.0), t.header_primary, x + width - name_x, 1);
    ui.painter().galley(pos2(name_x, name_y - name.size().y / 2.0), name, t.header_primary);
    let about = clipped(ui, &s.description, FontId::proportional(14.0), t.text_normal, width, 3);
    ui.painter().galley(pos2(x, name_y + 16.0), about, t.text_normal);
    paint_counts(ui, t, pos2(x, rect.bottom() - 24.0), s);
    if opening {
        ui.painter().rect_filled(rect, 8.0, Color32::from_black_alpha(120));
        egui::Spinner::new().size(24.0).paint_at(ui, Rect::from_center_size(rect.center(), vec2(24.0, 24.0)));
    }
    resp
}

/// "● 1,036,048 Online   ● 4,621,884 Members", from `at` (left, centre line).
fn paint_counts(ui: &Ui, t: &Theme, at: egui::Pos2, s: &Server) {
    let mut x = at.x;
    let online = s.online.map(|n| (Color32::from_rgb(0x23, 0xa5, 0x5a), trf("{n} Online", &[("n", &super::popups::group_digits(n))])));
    let members = s.members.map(|n| (crate::style::rgba(128, 132, 142, 255), trf("{n} Members", &[("n", &super::popups::group_digits(n))])));
    for (dot, text) in online.into_iter().chain(members) {
        ui.painter().circle_filled(pos2(x + 4.0, at.y), 4.0, dot);
        let r = ui.painter().text(pos2(x + 12.0, at.y), Align2::LEFT_CENTER, text, FontId::proportional(12.0), t.header_secondary);
        x = r.right() + 16.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preview mode's gate: in a server you only preview (its channels and
    /// threads) a reaction or vote asks you to join first, and nothing is
    /// sent; elsewhere, and once you've joined, nothing is asked.
    #[test]
    fn preview_mode_asks_to_join_before_anything_is_sent() {
        let mut store = Store::default();
        for c in [
            json!({ "id": "20", "guild_id": "500", "type": 0 }),
            json!({ "id": "30", "guild_id": "500", "type": 11, "parent_id": "20" }),
            json!({ "id": "40", "guild_id": "600", "type": 0 }),
            json!({ "id": "50", "type": 1 }),
        ] {
            let c: discord::model::Channel = serde_json::from_value(c).unwrap();
            store.channels.insert(c.id, c);
        }
        store.lurking.insert(Id(500));
        let mut d = Discovery::default();
        assert!(store.lurking_in(Id(20)) && store.lurking_in(Id(30)));
        assert!(d.ask_to_join(&store, Id(30), JoinAsk::React, None, 1));
        assert!(d.prompt.as_ref().is_some_and(|p| p.guild == Id(500) && p.ask == JoinAsk::React));
        d.prompt = None;
        for other in [Id(40), Id(50), Id(99)] {
            assert!(!store.lurking_in(other));
            assert!(!d.ask_to_join(&store, other, JoinAsk::Vote, None, 1));
        }
        assert!(d.prompt.is_none());
        // Joined: Discord's own rules again.
        store.lurking.remove(&Id(500));
        assert!(!store.lurking_in(Id(20)) && !d.ask_to_join(&store, Id(20), JoinAsk::RemoveVote, None, 1));
    }

    #[test]
    fn grid_is_four_wide_at_most_and_shrinks() {
        assert_eq!(grid(1481.0).0, 4);
        assert!((grid(1481.0).1 - 303.0).abs() < 0.5, "Discord's 302 px cards at 1920 px");
        assert_eq!(grid(600.0).0, 2);
        assert_eq!(grid(200.0).0, 1);
    }

    #[test]
    fn servers_read_from_discords_list() {
        let v = json!({ "guilds": [{ "id": "1", "name": "Midjourney", "description": "d", "icon": "abc", "discovery_splash": "s", "approximate_presence_count": 765352, "approximate_member_count": 18110899, "features": ["VERIFIED"] }] });
        let s = &parse(&v, 1.0)[0];
        assert_eq!((s.name.as_str(), s.online, s.members, s.badge), ("Midjourney", Some(765352), Some(18110899), Some(GuildBadge::Verified)));
        assert_eq!(s.splash.as_deref(), Some("https://cdn.discordapp.com/discovery-splashes/1/s.jpg?size=300"));
        assert_eq!(s.icon.as_deref(), Some("https://cdn.discordapp.com/icons/1/abc.png?size=48"));
        assert!(parse(&json!({}), 1.0).is_empty());
    }

    #[test]
    fn queries_are_encoded_as_discord_web_encodes_them() {
        assert_eq!(uri_component("rock & roll"), "rock%20%26%20roll");
        assert_eq!(uri_component("it's (fun)!*~"), "it's%20(fun)!*~");
        assert_eq!(uri_component("é"), "%C3%A9");
    }

    #[test]
    fn load_ids_are_version_4_uuids() {
        let id = load_id();
        assert_eq!(id.len(), 32);
        assert_eq!(&id[12..13], "4");
        assert!(matches!(&id[16..17], "8" | "9" | "a" | "b"));
    }
}
