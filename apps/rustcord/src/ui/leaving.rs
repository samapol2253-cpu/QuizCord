//! "Leaving QuizCord": before a link to a site that isn't Discord's opens in
//! the browser, a dialog shows where it really goes (a link's text can say
//! anything), as Discord's own "Leaving Discord" does. Sites you trust skip
//! it from then on. A Discord link to a place RustCord can show (a server,
//! a channel, a message, a profile, a server's events) goes there instead,
//! as in Discord's app, and so does an invite (discord.gg, discord.com/invite):
//! its server when you're in it, else the invite window. The middle button
//! and the message menu's "Open Link" still open the browser.

use crate::app::RustCord;
use discord::model::Id;
use super::button::{Alert, Button};
use eframe::egui::{self, vec2, Color32, FontId, Order, RichText, Sense, Stroke};

/// Discord's own sites: their links open straight away.
const DISCORD_HOSTS: [&str; 10] = ["discord.com", "discord.gg", "discord.gift", "discord.new", "discord.media", "discord.co", "discordapp.com", "discordapp.net", "discordstatus.com", "dis.gd"];

/// The host of a web link, lowercase.
pub fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase())
}

/// `host` is `domain` or one of its subdomains.
fn under(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Where a link the middle button opened waits for the end of the frame.
const AT_ONCE: &str = "link_opened_at_once";

/// How a web link answers the mouse, as a browser's links do: a click opens
/// it (asking first when it leaves Discord), a middle click opens it in a new
/// tab of the browser straight away. True for either: the caller opens
/// `url` as it always does. While the pointer is on it, the middle button
/// is the link's rather than autoscroll's, unless it's the Push-to-Talk key.
pub fn link_clicked(resp: &egui::Response, url: &str) -> bool {
    if crate::hotkey::is_push_to_talk(crate::hotkey::MIDDLE_BUTTON) {
        return resp.clicked();
    }
    if resp.hovered() {
        super::autoscroll::leave_middle_button(&resp.ctx, resp.interact_rect);
    }
    if resp.middle_clicked() {
        resp.ctx.data_mut(|d| d.insert_temp(egui::Id::new(AT_ONCE), url.to_owned()));
        return true;
    }
    resp.clicked()
}

/// The link a middle click opened this frame, if any (taken: it's asked once a frame).
pub fn take_opened_at_once(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(egui::Id::new(AT_ONCE)))
}

/// Where a Discord web link goes in the app, as Discord's own client
/// follows it rather than opening the website.
#[derive(Debug, PartialEq)]
pub enum InApp {
    /// discord.com/channels/@me: Home.
    Home,
    Guild(Id),
    /// A channel (a DM's has no server), at a message when it names one.
    Channel { channel: Id, message: Option<Id> },
    User(Id),
    Event { guild: Id },
    /// An invite, as `invites::invite_keys` names it (code, then the event,
    /// channel and message the link names).
    Invite(String),
}

/// [`InApp`] for an invite link (the ones Discord web's parser counts:
/// discord.gg/<code>, discord.com/invite/<code>, discordapp.com/invite/<code>)
/// or a link to Discord's web app (discord.com, discordapp.com or one of
/// their subdomains, as Discord counts them) that names a channel, a
/// message, a server, a profile or an event; None for anything else.
pub fn in_app(url: &str) -> Option<InApp> {
    if let Some(key) = crate::invites::invite_of_link(url) {
        return Some(InApp::Invite(key));
    }
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "https" | "http") {
        return None;
    }
    let h = host(url)?;
    if !["discord.com", "discordapp.com"].iter().any(|d| under(&h, d)) {
        return None;
    }
    let seg: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    let id = |s: &str| s.parse::<u64>().ok().filter(|n| *n > 0).map(Id);
    match seg.as_slice() {
        ["channels", "@me"] => Some(InApp::Home),
        ["channels", g] => Some(InApp::Guild(id(g)?)),
        ["channels", g, c, rest @ ..] => {
            if *g != "@me" {
                id(g)?;
            }
            let message = match rest {
                [] => None,
                [m] => Some(id(m)?),
                _ => return None,
            };
            Some(InApp::Channel { channel: id(c)?, message })
        }
        ["users", user, ..] => Some(InApp::User(id(user)?)),
        ["events", g, e, ..] => {
            id(e)?;
            Some(InApp::Event { guild: id(g)? })
        }
        _ => None,
    }
}

/// Where a Discord link clicked in a message waits for the end of the frame.
const IN_APP: &str = "link_opened_in_app";

/// Open a link clicked in an embed, a bio or a bot's link button (once
/// `link_clicked` said so). A Discord link to a place RustCord may show goes
/// there at the end of the frame, as Discord's app follows it; any other
/// link, or one the middle button opened, goes to the browser as before.
pub fn open_link(ctx: &egui::Context, url: &str) {
    open_message_link(ctx, url, None);
}

/// [`open_link`] for a link in the text of `message`: an invite remembers
/// the message it was clicked in (Discord's `invite_instance_id`).
pub fn open_message_link(ctx: &egui::Context, url: &str, message: Option<Id>) {
    let middle = ctx.data(|d| d.get_temp::<String>(egui::Id::new(AT_ONCE))).is_some_and(|a| a == url);
    if !middle && in_app(url).is_some() {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(IN_APP), (url.to_owned(), message)));
    } else {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
}

/// The Discord link `open_link` kept for RustCord this frame, if any (taken),
/// with the message it was in.
pub fn take_in_app(ctx: &egui::Context) -> Option<(String, Option<Id>)> {
    ctx.data_mut(|d| d.remove_temp::<(String, Option<Id>)>(egui::Id::new(IN_APP)))
}

/// The open link waiting for the person's answer, and the "trust" tick.
pub struct Leaving {
    url: String,
    host: String,
    trust: bool,
}

impl RustCord {
    /// Follow a Discord link inside RustCord: to a server you're in, a
    /// channel you can see (at the message, when it names one), the profile
    /// of someone RustCord knows, a server's events, or an invite (clicked
    /// in `message`). False for anything else, which then opens on the web.
    pub fn open_in_app(&mut self, url: &str, message: Option<Id>) -> bool {
        match in_app(url) {
            Some(InApp::Invite(key)) => self.follow_invite(key, message),
            Some(InApp::Home) => self.select_guild(None),
            Some(InApp::Guild(g)) if self.store.guilds.contains_key(&g) => self.select_guild(Some(g)),
            Some(InApp::Channel { channel, message }) if self.store.can_open_unasked(channel) => match message {
                Some(m) => self.jump_to(channel, m),
                None => {
                    self.current_guild = self.store.channels.get(&channel).and_then(|c| c.guild_id);
                    self.select_channel(Some(channel));
                }
            },
            Some(InApp::User(id)) => match self.store.users.get(&id) {
                Some(user) => self.open_full_profile(user.clone(), None),
                None => return false,
            },
            Some(InApp::Event { guild }) if self.store.guilds.contains_key(&guild) => {
                self.select_guild(Some(guild));
                self.open_events(guild, false);
            }
            _ => return false,
        }
        true
    }

    /// May `url` open without asking? Discord's sites and trusted ones may,
    /// and so may RustCord's own pages (its About and update buttons), as
    /// Discord's own links do, and the login screen's WebView2 download.
    /// Those match exactly: anything else on GitHub still asks.
    pub fn link_trusted(&self, url: &str) -> bool {
        use crate::updater::{LATEST_PAGE, RELEASES_PAGE, REPO_PAGE};
        if [REPO_PAGE, RELEASES_PAGE, LATEST_PAGE, crate::login_view::RUNTIME_DOWNLOAD].contains(&url) || crate::updater::is_release_page(url) {
            return true;
        }
        let Some(h) = host(url) else { return false };
        if self.rencord.enabled("AlwaysTrust").is_some() {
            return true;
        }
        DISCORD_HOSTS.iter().any(|d| under(&h, d)) || self.prefs.trusted_domains.iter().any(|d| under(&h, d))
    }

    /// A link that would leave RustCord: hold it and ask first.
    pub fn ask_before_leaving(&mut self, url: String) {
        let host = host(&url).unwrap_or_default();
        self.leaving = Some(Leaving { url, host, trust: false });
    }

    pub fn leaving_ui(&mut self, ctx: &egui::Context) {
        let Some(l) = self.leaving.as_mut() else { return };
        let t = self.theme.clone();
        // Discord's confirm dialog, above any other (links open from profiles
        // and other dialogs too).
        let alert = Alert::new("leaving", crate::i18n::tr("Leaving QuizCord"), Button::primary("Visit Site")).subtitle(crate::i18n::tr("This link is taking you to the following website")).cancel("Go Back").order(Order::Tooltip);
        let answer = alert.show(ctx, &t, |ui| {
            egui::Frame::none().fill(Color32::from_black_alpha(46)).rounding(6.0).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(&l.url).font(crate::style::medium(14.0)).color(t.header_primary)).wrap());
            });
            if !l.host.is_empty() {
                ui.add_space(12.0);
                // A box with its label, the whole row clickable.
                let label = ui.painter().layout_no_wrap(crate::i18n::trf("Trust {host} links from now on", &[("host", &l.host)]), FontId::proportional(14.0), t.text_normal);
                let (row, resp) = ui.allocate_exact_size(vec2(24.0 + 8.0 + label.size().x, 24.0), Sense::click());
                let b = egui::Rect::from_min_size(row.min + vec2(2.0, 2.0), vec2(20.0, 20.0));
                if l.trust {
                    ui.painter().rect_filled(b, 4.0, t.accent);
                    let p = |x: f32, y: f32| b.min + vec2(x, y);
                    ui.painter().line_segment([p(5.0, 10.5), p(8.5, 14.0)], Stroke::new(2.0_f32, Color32::WHITE));
                    ui.painter().line_segment([p(8.5, 14.0), p(15.0, 6.5)], Stroke::new(2.0_f32, Color32::WHITE));
                } else {
                    ui.painter().rect_stroke(b, 4.0, Stroke::new(1.5_f32, t.interactive_normal));
                }
                ui.painter().galley(egui::pos2(b.right() + 10.0, row.center().y - label.size().y / 2.0), label, t.text_normal);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    l.trust = !l.trust;
                }
            }
        });
        let (go, back) = (answer.confirm, answer.cancel);
        if go {
            let Some(l) = self.leaving.take() else { return };
            if l.trust && !l.host.is_empty() && !self.prefs.trusted_domains.contains(&l.host) {
                self.prefs.trusted_domains.push(l.host.clone());
                self.save_prefs();
            }
            self.allowed_link = Some(l.url.clone());
            ctx.open_url(egui::OpenUrl::new_tab(l.url));
        } else if back {
            self.leaving = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_subdomains() {
        assert_eq!(host("https://Support.Discord.com/hc").as_deref(), Some("support.discord.com"));
        assert!(under("support.discord.com", "discord.com"));
        assert!(!under("discord.com.evil.example", "discord.com"));
        assert!(!under("notdiscord.com", "discord.com"));
        assert_eq!(host("not a url"), None);
    }

    #[test]
    fn discord_links_go_where_discords_app_goes() {
        assert_eq!(in_app("https://discord.com/channels/1/2/3"), Some(InApp::Channel { channel: Id(2), message: Some(Id(3)) }));
        assert_eq!(in_app("https://ptb.discord.com/channels/@me/5"), Some(InApp::Channel { channel: Id(5), message: None }));
        assert_eq!(in_app("https://discordapp.com/channels/7"), Some(InApp::Guild(Id(7))));
        assert_eq!(in_app("https://canary.discord.com/channels/@me"), Some(InApp::Home));
        assert_eq!(in_app("https://discord.com/users/42?tab=1"), Some(InApp::User(Id(42))));
        assert_eq!(in_app("https://Discord.com./events/8/9"), Some(InApp::Event { guild: Id(8) }));
        assert_eq!(in_app("https://discord.com/channels/x/2"), None);
        assert_eq!(in_app("https://discord.com/channels/1/2/3/4"), None);
        assert_eq!(in_app("https://discord.com/channels/1/shop"), None);
        assert_eq!(in_app("https://notdiscord.com/channels/1/2"), None);
        assert_eq!(in_app("https://discord.com.evil.example/channels/1/2"), None);
        assert_eq!(in_app("ftp://discord.com/channels/1/2"), None);
        // Invites, as Discord web's parser reads them.
        assert_eq!(in_app("https://discord.gg/abc"), Some(InApp::Invite("abc".into())));
        assert_eq!(in_app("https://discord.com/invite/abc"), Some(InApp::Invite("abc".into())));
        assert_eq!(in_app("https://www.discordapp.com/invite/abc/"), Some(InApp::Invite("abc".into())));
        assert_eq!(in_app("https://discord.gg/abc?event=12"), Some(InApp::Invite("abc?event=12".into())));
        assert_eq!(in_app("https://discord.gg/abc/def"), None);
        assert_eq!(in_app("https://discord.gg.evil.example/abc"), None);
        assert_eq!(in_app("ftp://discord.gg/abc"), None);
    }
}
