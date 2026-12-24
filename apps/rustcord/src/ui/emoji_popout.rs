//! Discord's emoji popout: clicking an emoji in a message shows it at 48 px
//! with its name and where it's from. A custom emoji's server sits on the
//! darker strip ("This emoji is from" / "Get this emoji from"), with Join
//! Server for a public one and "Show More Emoji" from a server you aren't
//! in. Sizes, strings and the rules for what it says are Discord web's
//! (`emojiPopout`, `getEmojiPopoutData`, build 693686).

use super::guild_badge;
use crate::app::RustCord;
use crate::style::{bold_font, icon_font, medium, Theme};
use discord::model::{Guild, Id};
use eframe::egui::{
    self,
    text::{LayoutJob, TextFormat},
    pos2, vec2, Align2, Color32, Frame, Key, Label, Order, Rect, RichText, Sense, Stroke, Ui,
};

/// Discord's popout width (256 px of content and 16 px either side).
const W: f32 = 288.0;
const PAD: f32 = 16.0;
const INNER: f32 = W - 2.0 * PAD;
/// Where the clicked emoji is drawn this frame (the popout follows it).
pub const ANCHOR: &str = "emoji_popout_anchor";

/// The emoji clicked.
#[derive(Clone, PartialEq)]
pub enum Clicked {
    Custom { id: Id, name: String, animated: bool },
    /// A default (Unicode) emoji.
    Unicode(String),
}

/// The open popout.
pub struct EmojiPopout {
    pub emoji: Clicked,
    /// The message it's in (one emoji can be in many).
    pub message: Id,
    /// Its rect in the message, as last drawn.
    pub anchor: Rect,
    /// The frame it opened (that click doesn't close it).
    opened: u64,
    /// One of your servers has it (Discord's getCustomEmojiById).
    joined: Option<Id>,
    show_more: bool,
}

/// Where Discord says a custom emoji is from (`/emojis/{id}/source`).
enum Source {
    Loading,
    /// Not found or not public: only what your own servers say.
    Unknown,
    Guild { guild: Box<Guild>, online: Option<u64> },
    App(String),
}

/// What the popout's button does (Discord's GET_PREMIUM / JOIN_GUILD).
#[derive(Clone, Copy, PartialEq)]
enum Cta {
    None,
    GetNitro,
    Join,
}

/// Discord's getEmojiPopoutData for a server's emoji (role-subscription
/// emoji aside): the line under the name and the button.
fn describe(premium: bool, joined: bool, here: bool, discoverable: bool) -> (&'static str, Cta) {
    use crate::i18n::tr;
    let text = match (premium, joined, here, discoverable) {
        (true, true, true, _) => tr("This emoji is from this server. You can use it everywhere."),
        (true, true, false, _) => tr("This emoji is from one of your servers. Type its name in the chat bar to use it."),
        (true, false, _, true) => tr("Want to use this emoji everywhere? Join the server."),
        (true, false, _, false) => tr("This emoji is from a server that is either invite-only or unavailable."),
        (false, true, true, _) => tr("This emoji is from this server. Get Nitro to use it everywhere."),
        (false, true, false, _) => tr("This emoji is from one of your servers. Get Nitro to use it everywhere."),
        (false, false, _, true) => tr("Want to use this emoji everywhere? Get Nitro and join the server."),
        // (Shown with its "Learn more" link: see `learn_more_line`.)
        (false, false, _, false) => "",
    };
    let public_elsewhere = !joined && discoverable;
    let cta = if premium && public_elsewhere {
        Cta::Join
    } else if !premium && (joined || public_elsewhere) {
        Cta::GetNitro
    } else {
        Cta::None
    };
    (text, cta)
}

fn has_feature(g: &Guild, name: &str) -> bool {
    g.features.as_ref().is_some_and(|f| f.iter().any(|x| x == name))
}

impl RustCord {
    /// An emoji drawn in message `message` at `r`: clicking opens its
    /// popout; while open, the popout follows it (the copy nearest where it
    /// was, when a message has it more than once).
    pub(super) fn emoji_clickable(&self, r: &egui::Response, emoji: Clicked, message: Id, actions: &mut Vec<super::chat::UiAction>) {
        if let Some(p) = self.emoji_popout.as_ref().filter(|p| p.message == message && p.emoji == emoji) {
            let frame = r.ctx.cumulative_pass_nr();
            let key = egui::Id::new(ANCHOR);
            let to = p.anchor.center();
            r.ctx.data_mut(|d| {
                let nearer = match d.get_temp::<(Rect, u64)>(key) {
                    Some((old, f)) if f == frame => r.rect.center().distance(to) < old.center().distance(to),
                    _ => true,
                };
                if nearer {
                    d.insert_temp(key, (r.rect, frame));
                }
            });
        }
        if r.clone().on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            actions.push(super::chat::UiAction::OpenEmoji { emoji, message, anchor: r.rect });
        }
    }

    /// An emoji in a message was clicked: open its popout (or close it, if
    /// it's the one open). Discord asks where an emoji is from unless it's
    /// from one of your servers that isn't public.
    pub fn open_emoji_popout(&mut self, emoji: Clicked, message: Id, anchor: Rect) {
        if self.emoji_popout.as_ref().is_some_and(|p| p.emoji == emoji && p.message == message) {
            self.emoji_popout = None;
            return;
        }
        let mut joined = None;
        if let Clicked::Custom { id, .. } = &emoji {
            let mine = self.store.guilds.iter().find(|(g, gs)| !self.store.lurking.contains(*g) && gs.guild.emojis.iter().any(|e| e.id == Some(*id)));
            joined = mine.map(|(g, _)| *g);
            let public = mine.is_some_and(|(_, gs)| has_feature(&gs.guild, "DISCOVERABLE"));
            if joined.is_none() || public {
                let tag = format!("emoji-source:{id}");
                // (A failed lookup is asked again when the popout opens again.)
                if matches!(self.api_result(&tag), Some(Err(_))) {
                    self.api_take(&tag);
                }
                self.api_get_once(&tag, format!("/emojis/{id}/source"));
            }
        }
        self.emoji_popout = Some(EmojiPopout { emoji, message, anchor, opened: self.ctx.cumulative_pass_nr(), joined, show_more: false });
    }

    fn emoji_source(&self, id: Id, joined: Option<Id>) -> Source {
        let asked = joined.is_none() || joined.and_then(|g| self.store.guilds.get(&g)).is_some_and(|gs| has_feature(&gs.guild, "DISCOVERABLE"));
        let mine = || match joined.and_then(|g| self.store.guilds.get(&g)) {
            Some(gs) => Source::Guild { guild: Box::new(gs.guild.clone()), online: None },
            None => Source::Unknown,
        };
        if !asked {
            return mine();
        }
        match self.api_result(&format!("emoji-source:{id}")) {
            None => Source::Loading,
            Some(Ok(v)) if v["type"] == "GUILD" => match serde_json::from_value::<Guild>(v["guild"].clone()) {
                Ok(g) => Source::Guild { guild: Box::new(g), online: v["guild"]["approximate_presence_count"].as_u64() },
                Err(_) => mine(),
            },
            Some(Ok(v)) if v["type"] == "APPLICATION" => Source::App(v["application"]["name"].as_str().unwrap_or_default().to_string()),
            _ => mine(),
        }
    }

    pub fn emoji_popout_ui(&mut self, ctx: &egui::Context) {
        let Some(p) = self.emoji_popout.as_ref() else { return };
        let (emoji, opened, joined, show_more) = (p.emoji.clone(), p.opened, p.joined, p.show_more);
        // Follow the emoji as the chat scrolls; out of view: close.
        let frame = ctx.cumulative_pass_nr();
        let anchor = match ctx.data(|d| d.get_temp::<(Rect, u64)>(egui::Id::new(ANCHOR))) {
            Some((r, f)) if f + 1 >= frame => r,
            _ if frame <= opened + 2 => p.anchor,
            _ => {
                self.emoji_popout = None;
                return;
            }
        };
        if let Some(p) = self.emoji_popout.as_mut() {
            p.anchor = anchor;
        }
        let t = self.theme.clone();
        // Discord's isPremium: any Nitro, Basic included.
        let premium = self.store.me.as_ref().and_then(|u| u.premium_type).unwrap_or(0) > 0;
        let here = self.current_guild;

        let (mut cta_clicked, mut learn_more, mut go, mut preview, mut toggle_more) = (None, false, None, None, false);
        let area = egui::Area::new(egui::Id::new("emoji_popout"))
            .order(Order::Foreground)
            .pivot(Align2::LEFT_CENTER)
            .fixed_pos(pos2(anchor.right() + 8.0, anchor.center().y))
            .constrain(true)
            .show(ctx, |ui| {
                Frame::none().fill(t.bg_floating).rounding(8.0).stroke(Stroke::new(1.0_f32, t.border_subtle)).shadow(super::popups::popup_shadow()).show(ui, |ui| {
                    ui.set_width(W);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    match &emoji {
                        Clicked::Unicode(seq) => {
                            let name = crate::emoji::shortcode_of(seq).map_or_else(|| seq.clone(), |s| format!(":{s}:"));
                            Frame::none().inner_margin(PAD).show(ui, |ui| {
                                ui.set_width(INNER);
                                top_row(ui, &t, &crate::emoji::twemoji_url(seq), &name, crate::i18n::tr("A default emoji. You can use this emoji everywhere on Discord."));
                            });
                        }
                        Clicked::Custom { id, name, animated } => {
                            let source = self.emoji_source(*id, joined);
                            if matches!(source, Source::Loading) {
                                // Discord's loading card: 78 px of placeholder.
                                Frame::none().inner_margin(PAD).show(ui, |ui| {
                                    ui.set_width(INNER);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 16.0;
                                        super::chat_placeholder::block(ui, vec2(58.0, 58.0), t.text_normal, 4.0);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 8.0;
                                            super::chat_placeholder::block(ui, vec2(77.0, 18.0), t.text_normal, 4.0);
                                            super::chat_placeholder::block(ui, vec2(INNER - 74.0, 12.0), t.text_normal, 4.0);
                                        });
                                    });
                                });
                                return;
                            }
                            let url = super::emoji_img(*id, *animated, 96);
                            let label = format!(":{name}:");
                            let (guild, online) = match &source {
                                Source::Guild { guild, online } => (Some(guild.as_ref()), *online),
                                _ => (None, None),
                            };
                            let discoverable = guild.is_some_and(|g| has_feature(g, "DISCOVERABLE"));
                            let from_here = here.is_some() && (here == guild.map(|g| g.id) || here == joined);
                            let (text, cta) = describe(premium, joined.is_some(), from_here, discoverable);
                            Frame::none().inner_margin(PAD).show(ui, |ui| {
                                ui.set_width(INNER);
                                match &source {
                                    Source::App(app) => {
                                        top_row(ui, &t, &url, &label, &crate::i18n::trf("This emoji is from the {appName} app", &[("appName", app)]));
                                    }
                                    _ if text.is_empty() => {
                                        learn_more = top_row_with_link(ui, &t, &url, &label);
                                    }
                                    _ => top_row(ui, &t, &url, &label, text),
                                }
                                if cta != Cta::None && !matches!(source, Source::App(_)) {
                                    ui.add_space(16.0);
                                    let r = cta_button(ui, &t, cta);
                                    if r {
                                        cta_clicked = Some(cta);
                                    }
                                }
                            });
                            // The server, on the darker strip.
                            let Some(g) = guild else { return };
                            let bottom = egui::Rounding { nw: 0.0, ne: 0.0, sw: 8.0, se: 8.0 };
                            Frame::none().fill(t.bg_primary).rounding(bottom).inner_margin(PAD).show(ui, |ui| {
                                ui.set_width(INNER);
                                let title = if joined.is_some() { "This emoji is from" } else { "Get this emoji from" };
                                ui.label(RichText::new(crate::i18n::tr(title)).font(medium(14.0)).color(t.text_muted));
                                ui.add_space(8.0);
                                // (Discord: a server you're in opens; a public one you aren't in previews.)
                                let clickable = joined.is_some() || discoverable;
                                let open = |go: &mut Option<Id>, preview: &mut Option<Id>| match joined {
                                    Some(mine) => *go = Some(mine),
                                    None => *preview = Some(g.id),
                                };
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    let (r, icon_resp) = ui.allocate_exact_size(vec2(32.0, 32.0), if clickable { Sense::click() } else { Sense::hover() });
                                    match g.icon_url(64) {
                                        Some(u) if clickable => egui::Image::new(u).rounding(10.0).paint_at(ui, r),
                                        _ => {
                                            ui.painter().rect_filled(r, 10.0, t.bg_secondary_alt);
                                            ui.painter().with_clip_rect(r).text(r.center(), Align2::CENTER_CENTER, super::acronym(&g.name), egui::FontId::proportional(12.0), t.header_primary);
                                        }
                                    }
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let name_resp = ui
                                            .horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                let traits = guild_badge::Traits::of(g);
                                                if let Some(badge) = traits.badge() {
                                                    let (b, br) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                                    guild_badge::paint(ui.painter(), &t, b.center(), badge, false);
                                                    br.on_hover_ui(|ui| guild_badge::tooltip(ui, &t, &traits, badge));
                                                }
                                                ui.add(Label::new(RichText::new(&g.name).font(bold_font(16.0)).color(t.header_primary)).truncate().sense(if clickable { Sense::click() } else { Sense::hover() }))
                                            })
                                            .inner;
                                        if clickable {
                                            let a = icon_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                            let b = name_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if b.hovered() {
                                                ui.painter().hline(b.rect.x_range(), b.rect.bottom() - 1.0, Stroke::new(1.0_f32, t.header_primary));
                                            }
                                            if a.clicked() || b.clicked() {
                                                open(&mut go, &mut preview);
                                            }
                                        }
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            let small = |s: &str| RichText::new(s).size(12.0).color(t.text_normal);
                                            match online.filter(|_| discoverable) {
                                                Some(n) => {
                                                    ui.label(small(&crate::i18n::trf("{membersOnline} Online", &[("membersOnline", &super::popups::group_digits(n))])));
                                                    let (d, _) = ui.allocate_exact_size(vec2(20.0, 12.0), Sense::hover());
                                                    ui.painter().circle_filled(d.center(), 2.0, crate::style::rgba(151, 151, 159, 20));
                                                    // Join Server as a link, unless the button above already joins.
                                                    if cta != Cta::Join && joined.is_none() {
                                                        let l = ui.add(Label::new(RichText::new(crate::i18n::tr("Join Server")).size(12.0).color(t.text_link)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                                                        if l.hovered() {
                                                            ui.painter().hline(l.rect.x_range(), l.rect.bottom() - 1.0, Stroke::new(1.0_f32, t.text_link));
                                                        }
                                                        if l.clicked() {
                                                            open(&mut go, &mut preview);
                                                        }
                                                    } else {
                                                        ui.label(small(crate::i18n::tr("Discoverable Server")));
                                                    }
                                                }
                                                None => {
                                                    ui.label(small(crate::i18n::tr("Invite-only server")));
                                                }
                                            }
                                        });
                                    });
                                });
                                // Not one of yours, but public: up to 12 more of its emoji.
                                let more: Vec<_> = if joined.is_none() && discoverable { g.emojis.iter().take(13).filter(|e| e.id.is_some() && e.id != Some(*id)).take(12).collect() } else { Vec::new() };
                                if more.is_empty() {
                                    return;
                                }
                                ui.add_space(8.0);
                                toggle_more = ui
                                    .horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let l = ui.add(Label::new(RichText::new(crate::i18n::tr("Show More Emoji")).font(bold_font(12.0)).color(t.interactive_normal)).sense(Sense::click()));
                                        // Chevron down when open, right when closed.
                                        let chevron = if show_more { "\u{E70D}" } else { "\u{E76C}" };
                                        let c = ui.add(Label::new(RichText::new(chevron).font(icon_font(12.0)).color(t.interactive_normal)).sense(Sense::click()));
                                        l.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || c.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                                    })
                                    .inner;
                                if show_more {
                                    ui.add_space(4.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = vec2(4.0, 8.0);
                                        for e in more {
                                            let (Some(eid), name) = (e.id, e.name.as_deref().unwrap_or_default()) else { continue };
                                            let (r, resp) = ui.allocate_exact_size(vec2(36.0, 32.0), Sense::hover());
                                            egui::Image::new(super::emoji_img(eid, e.animated, 64)).paint_at(ui, Rect::from_center_size(r.center(), vec2(32.0, 32.0)));
                                            resp.on_hover_text(format!(":{name}:"));
                                        }
                                    });
                                }
                            });
                        }
                    }
                });
            });
        let mut close = false;
        if toggle_more {
            if let Some(p) = self.emoji_popout.as_mut() {
                p.show_more = !p.show_more;
            }
        }
        if let Some(cta) = cta_clicked {
            close = true;
            match cta {
                Cta::GetNitro => self.open_store_page(crate::features::StorePage::Nitro),
                Cta::Join => {
                    if let Some(Source::Guild { guild, .. }) = self.emoji_popout.as_ref().and_then(|p| match &p.emoji {
                        Clicked::Custom { id, .. } => Some(self.emoji_source(*id, p.joined)),
                        Clicked::Unicode(_) => None,
                    }) {
                        self.join_server(guild.id, None);
                        self.invites.open_when_joined = Some((guild.id, None));
                    }
                }
                Cta::None => {}
            }
        }
        if learn_more {
            close = true;
            self.open_store_page(crate::features::StorePage::Nitro);
        }
        if let Some(g) = go {
            close = true;
            self.select_guild(Some(g));
        }
        if let Some(g) = preview {
            close = true;
            self.preview_guild(g);
        }
        if close || (area.response.clicked_elsewhere() && frame > opened + 1) || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.emoji_popout = None;
        }
    }
}

/// Discord's top row: the emoji at 48 px (4 px down), then its name over a
/// line of text, 10 px to its right.
fn top_row(ui: &mut Ui, t: &Theme, url: &str, name: &str, text: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        emoji_48(ui, url);
        ui.vertical(|ui| {
            ui.set_width(INNER - 58.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add(Label::new(RichText::new(name).font(bold_font(16.0)).color(t.header_primary)).wrap());
            ui.add(Label::new(RichText::new(text).size(14.0).color(t.text_normal)).wrap());
        });
    });
}

fn emoji_48(ui: &mut Ui, url: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(48.0, 52.0), Sense::hover());
    egui::Image::new(url).paint_at(ui, Rect::from_min_size(pos2(r.left(), r.top() + 4.0), vec2(48.0, 48.0)));
}

/// The top row for an emoji from a server that's private or gone: "…
/// Learn more about using custom emoji." True when "Learn more" is clicked
/// (Discord opens Nitro).
fn top_row_with_link(ui: &mut Ui, t: &Theme, url: &str, name: &str) -> bool {
    const LINK: &str = "\u{1}";
    let mut clicked = false;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        emoji_48(ui, url);
        ui.vertical(|ui| {
            let width = INNER - 58.0;
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add(Label::new(RichText::new(name).font(bold_font(16.0)).color(t.header_primary)).wrap());
            let line = crate::i18n::trf("This emoji is from a server that is either invite-only or unavailable. {link} about using custom emoji.", &[("link", &LINK)]);
            let (before, after) = line.split_once(LINK).unwrap_or((&line, ""));
            let format = |color: Color32| TextFormat { font_id: egui::FontId::proportional(14.0), color, ..Default::default() };
            let mut job = LayoutJob::default();
            job.append(before, 0.0, format(t.text_normal));
            job.append(crate::i18n::tr("Learn more"), 0.0, format(t.text_link));
            job.append(after, 0.0, format(t.text_normal));
            job.wrap.max_width = width;
            let g = ui.fonts(|f| f.layout_job(job));
            let (rect, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            let mut link = Rect::NOTHING;
            for row in &g.rows {
                for gl in row.glyphs.iter().filter(|gl| gl.section_index == 1) {
                    link = link.union(Rect::from_min_size(pos2(rect.left() + gl.pos.x, rect.top() + row.rect.top()), vec2(gl.advance_width, row.rect.height())));
                }
            }
            ui.painter().galley(rect.min, g, t.text_normal);
            if link.is_positive() {
                let resp = ui.interact(link, ui.id().with("emoji_learn_more"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().hline(link.x_range(), link.bottom() - 1.0, Stroke::new(1.0_f32, t.text_link));
                }
                clicked = resp.clicked();
            }
        });
    });
    clicked
}

/// Discord's small full-width button: Nitro's purple "Get Nitro", or the
/// brand "Join Server".
fn cta_button(ui: &mut Ui, t: &Theme, cta: Cta) -> bool {
    let (label, normal, hover) = match cta {
        Cta::GetNitro => ("Get Nitro", Color32::from_rgb(0xa3, 0x5b, 0xdb), Color32::from_rgb(0x8f, 0x4a, 0xc9)),
        _ => ("Join Server", t.accent, t.accent_hover()),
    };
    let (r, _) = ui.allocate_exact_size(vec2(INNER, 32.0), Sense::hover());
    let b = ui.interact(r, ui.id().with(("emoji_popout_btn", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect_filled(r, 8.0, if b.hovered() { hover } else { normal });
    ui.painter().text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr(label), medium(14.0), Color32::WHITE);
    b.clicked()
}

#[cfg(test)]
mod tests {
    use super::{describe, Cta};

    #[test]
    fn popout_says_what_discord_says() {
        // Nitro, in a public server elsewhere: the button joins.
        assert!(matches!(describe(true, false, false, true), (_, Cta::Join)));
        // No Nitro: Get Nitro for your servers' emoji and public ones.
        assert!(matches!(describe(false, true, true, false), (s, Cta::GetNitro) if s.contains("this server")));
        assert!(matches!(describe(false, false, false, true), (_, Cta::GetNitro)));
        // A private server you aren't in: nothing to press, the linked line.
        assert!(matches!(describe(false, false, false, false), ("", Cta::None)));
        assert!(matches!(describe(true, true, false, false), (s, Cta::None) if s.contains("one of your servers")));
    }
}
