//! Forum and media channels (Discord's "thread-only" channels): the list of
//! posts under the "Search or create a post…" card, Sort & View, the tag
//! filters, the form that starts a post and, for whoever can manage the
//! forum, its "Get Started" checklist. A post is a thread; opening one
//! shows it in the chat view.
//!
//! Sizes are Discord web's: 12 px corners and a hairline border on the cards,
//! 16 px between posts, 24 px tag pills, a 20 px semibold title, the 14 px
//! "Author: message" line and a 72 px thumbnail on the right. Gallery cards
//! (read 2026-12-07) sit in columns 320 to 450 px wide, 16 px apart: the
//! author and title above a 3:2 picture (or the first message), the reply
//! count and reaction below.

use std::collections::HashMap;

use crate::app::RustCord;
use crate::features::ForumView;
use crate::sensitive::Scan;
use crate::store::Store;
use crate::style::{bold_font, icon, icon_font, medium, overlay, Theme};
use discord::model::permissions::{ADMINISTRATOR, MANAGE_CHANNELS, MANAGE_THREADS, SEND_MESSAGES, VIEW_CHANNEL};
use discord::model::{channel_kind, Channel, ForumTag, Id, Message};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, CentralPanel, Color32, FontId, Frame, Key, Margin, Rect, Response, RichText, ScrollArea, Sense,
    Stroke, TextEdit, Ui,
};
use serde::Deserialize;
use serde_json::json;

/// Posts per request (Discord's page size).
const PAGE: usize = 25;
/// Gallery columns: Discord's narrowest and widest, and the gap.
const GRID_MIN: f32 = 320.0;
const GRID_MAX: f32 = 450.0;
const GRID_GAP: f32 = 16.0;
/// How long a new forum shows its admins the checklist.
const SETUP_DAYS: u64 = 15;

/// The forum that's open: its posts as Discord last listed them.
#[derive(Default)]
pub struct ForumState {
    pub channel: Option<Id>,
    /// Active posts (Discord lists these first, latest activity on top).
    active: Vec<Id>,
    /// Archived posts, in Discord's order, a page at a time.
    posts: Vec<Id>,
    /// Each post's first message, for the preview line and thumbnail.
    first: HashMap<Id, Message>,
    /// Posts Discord listed for RustCord (so a missing first message means it was
    /// deleted, not that RustCord hasn't asked).
    listed: std::collections::HashSet<Id>,
    has_more: bool,
    loaded: bool,
    error: Option<String>,
    /// The lists were asked for sorted by creation date rather than latest
    /// activity, and for posts with all the picked tags rather than any.
    by_creation: bool,
    match_all: bool,
    /// Only posts with these tags.
    tags: Vec<Id>,
    /// The search box, which is also a new post's title.
    query: String,
    draft: Option<PostDraft>,
    /// What the box searches for, and the posts Discord found (None until
    /// it has answered).
    search: Option<(String, Option<Vec<Id>>)>,
    /// When to send the search (a pause in typing), and its request.
    search_due: Option<std::time::Instant>,
    search_tag: Option<String>,
    /// The Sort & View menu and the Select Tags popout: where, and the pass
    /// they opened in.
    view_menu: Option<(egui::Pos2, u64)>,
    tag_menu: Option<(egui::Pos2, u64)>,
    /// The request for archived posts in flight, and whether its posts add
    /// to the list.
    tag: Option<String>,
    append: bool,
    /// The request for active posts in flight (there are rarely more than
    /// a page of them; further pages follow by themselves).
    active_tag: Option<String>,
    active_loaded: bool,
    generation: u32,
    /// Requests whose answers no longer matter (dropped when they arrive).
    stale: Vec<String>,
    /// The checklist folded to its header (kept from forum to forum, as in
    /// Discord), and when all its steps were first seen done.
    setup_folded: bool,
    setup_done_at: Option<f64>,
}

impl ForumState {
    /// A post's first message, as its card shows it.
    pub(crate) fn first_message(&self, post: Id) -> Option<&Message> {
        self.first.get(&post)
    }

    pub(crate) fn first_message_mut(&mut self, post: Id) -> Option<&mut Message> {
        self.first.get_mut(&post)
    }
}

#[derive(Default)]
struct PostDraft {
    message: String,
    tags: Vec<Id>,
}

/// ">30d ago" as Discord's post cards put it.
fn ago(ms: u64) -> String {
    let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
    let mins = now.saturating_sub(ms) / 60_000;
    match mins {
        0 => crate::i18n::tr("just now").into(),
        1..=59 => crate::i18n::trf("{mins}m ago", &[("mins", &mins)]),
        60..=1439 => crate::i18n::trf("{h}h ago", &[("h", &(mins / 60))]),
        1440..=43_199 => crate::i18n::trf("{d}d ago", &[("d", &(mins / 1440))]),
        _ => crate::i18n::tr(">30d ago").into(),
    }
}

fn tag_emoji(tag: &ForumTag) -> Option<String> {
    match (tag.emoji_id, tag.emoji_name.as_deref()) {
        (Some(id), _) => Some(super::emoji_img(id, false, 48)),
        (None, Some(n)) if !n.is_empty() => Some(crate::emoji::twemoji_url(n)),
        _ => None,
    }
}

/// A picture from the post's first message, cut to `px` square, and
/// whether the sensitive content filters cover it (`mask`, `valid`: see
/// `crate::sensitive`).
fn thumbnail(m: &Message, px: u32, mask: u8, valid: i64) -> Option<(String, Scan)> {
    let picture = m.attachments.iter().find(|a| a.is_image()).filter(|a| !a.proxy_url.is_empty());
    let (url, scan) = match picture {
        Some(a) => (a.proxy_url.clone(), crate::sensitive::attachment(a, mask, valid)),
        None => {
            let e = m.embeds.iter().find(|e| e.thumbnail.as_ref().or(e.image.as_ref()).is_some_and(|i| i.proxy_url.is_some()))?;
            let url = e.thumbnail.as_ref().or(e.image.as_ref()).and_then(|i| i.proxy_url.clone())?;
            (url, crate::sensitive::embed(e, m.author.bot, mask, valid))
        }
    };
    Some((format!("{url}{}width={px}&height={px}", if url.contains('?') { '&' } else { '?' }), scan))
}

/// The reaction a post card shows: the forum's default one (with no count
/// while nobody has used it), else the first message's most used.
fn leading_reaction(forum: &Channel, m: &Message) -> Option<(Option<String>, u32, bool)> {
    let image = |id: Option<Id>, name: Option<&str>, animated: bool| match (id, name) {
        (Some(id), _) => Some(super::emoji_img(id, animated, 48)),
        (None, Some(n)) if !n.is_empty() => Some(crate::emoji::twemoji_url(n)),
        _ => None,
    };
    if let Some(d) = forum.default_reaction_emoji.as_ref().filter(|d| d.emoji_id.is_some() || d.emoji_name.as_deref().is_some_and(|n| !n.is_empty())) {
        let used = m.reactions.iter().find(|r| match d.emoji_id {
            Some(id) => r.emoji.id == Some(id),
            None => r.emoji.id.is_none() && r.emoji.name == d.emoji_name,
        });
        return Some((image(d.emoji_id, d.emoji_name.as_deref(), false), used.map_or(0, |r| r.count), used.is_some_and(|r| r.me)));
    }
    // (`max_by_key` keeps the last of equals; the first is the older reaction.)
    let top = m.reactions.iter().rev().max_by_key(|r| r.count)?;
    Some((image(top.emoji.id, top.emoji.name.as_deref(), top.emoji.animated), top.count, top.me))
}

/// Discord's tag pill at one of its sizes: 30 px in the filter row, 32 px
/// in the New Post form, 40 px in the Select Tags popout.
fn pill(ui: &mut Ui, t: &Theme, label: &str, emoji: Option<&str>, selected: bool, h: f32, sense: Sense) -> Response {
    let (pad, font, gap) = match h as u32 {
        40 => (12.0, FontId::proportional(16.0), 8.0),
        32 => (12.0, medium(14.0), 6.0),
        _ => (8.0, FontId::proportional(14.0), 4.0),
    };
    let fg = t.header_primary;
    let text = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let lead = if emoji.is_some() { 16.0 + gap } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(pad * 2.0 + lead + text.size().x, h), sense);
    let hovered = resp.hovered() && sense != Sense::hover();
    let (fill, border) = if selected {
        let a = t.accent;
        (crate::style::rgba(a.r(), a.g(), a.b(), if hovered { 82 } else { 38 }), a)
    } else {
        (if hovered { t.controls.hover } else { overlay(0.12) }, overlay(0.16))
    };
    ui.painter().rect(rect, h / 2.0, fill, Stroke::new(1.0_f32, border));
    if let Some(url) = emoji {
        egui::Image::new(url.to_string()).paint_at(ui, Rect::from_center_size(pos2(rect.left() + pad + 8.0, rect.center().y), vec2(16.0, 16.0)));
    }
    ui.painter().galley(pos2(rect.left() + pad + lead, rect.center().y - text.size().y / 2.0), text, fg);
    if sense == Sense::hover() {
        resp
    } else {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

/// Discord's grey pill button of the filter row ("Sort & View", "All"): a
/// 32 px control with a hairline edge.
fn filter_button(ui: &Ui, t: &Theme, r: Rect, id: &str, open: bool) -> Response {
    let resp = ui.interact(r, egui::Id::new(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if resp.is_pointer_button_down_on() {
        t.controls.active
    } else if resp.hovered() || open {
        t.controls.hover
    } else {
        overlay(0.12)
    };
    ui.painter().rect(r, r.height() / 2.0, fill, Stroke::new(1.0_f32, t.border_subtle));
    resp
}

/// Discord's sort icon: an arrow up beside an arrow down.
fn paint_sort_icon(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    let s = 16.0 / 24.0;
    let at = |x: f32, y: f32| c + vec2((x - 12.0) * s, (y - 12.0) * s);
    let w = Stroke::new(2.0 * s, color);
    p.line_segment([at(7.0, 3.0), at(7.0, 21.0)], w);
    p.line_segment([at(3.0, 7.0), at(7.0, 3.0)], w);
    p.line_segment([at(11.0, 7.0), at(7.0, 3.0)], w);
    p.line_segment([at(17.0, 3.0), at(17.0, 21.0)], w);
    p.line_segment([at(13.0, 17.0), at(17.0, 21.0)], w);
    p.line_segment([at(21.0, 17.0), at(17.0, 21.0)], w);
}

/// The white-on-blurple count Discord puts beside "Select Tags".
fn count_badge(p: &egui::Painter, center: egui::Pos2, n: usize, accent: Color32) {
    let text = n.to_string();
    let w = (8.0 + 7.0 * text.len() as f32).max(20.0);
    p.rect_filled(Rect::from_center_size(center, vec2(w, 20.0)), 10.0, accent);
    p.text(center, Align2::CENTER_CENTER, text, medium(12.0), Color32::WHITE);
}

/// Discord's radio in a menu row: a ring, or filled with a white dot.
fn paint_radio(p: &egui::Painter, c: egui::Pos2, on: bool, t: &Theme) {
    if on {
        p.circle_filled(c, 10.0, t.accent);
        p.circle_filled(c, 4.0, Color32::WHITE);
    } else {
        p.circle_stroke(c, 9.0, Stroke::new(2.0_f32, t.interactive_normal));
    }
}

/// A fade from clear at the top of `r` to `color` at its bottom.
fn paint_fade(p: &egui::Painter, r: Rect, color: Color32) {
    let mut mesh = egui::Mesh::default();
    let clear = Color32::TRANSPARENT;
    mesh.colored_vertex(r.left_top(), clear);
    mesh.colored_vertex(r.right_top(), clear);
    mesh.colored_vertex(r.right_bottom(), color);
    mesh.colored_vertex(r.left_bottom(), color);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(mesh);
}

/// What a post card shows.
struct Card<'a> {
    title: &'a str,
    tags: Vec<&'a ForumTag>,
    /// "Author" and the first message (inner None: it was deleted; outer
    /// None: not known yet).
    preview: Option<Option<(String, String)>>,
    /// The author's picture, for the gallery card.
    avatar: Option<String>,
    /// The picture, and whether it is covered (it isn't fetched then).
    thumb: Option<(String, Scan)>,
    /// The first message's leading reaction: picture and count.
    reaction: Option<(Option<String>, u32, bool)>,
    messages: u32,
    when: String,
    /// When the post was made, as the gallery card says it.
    posted: String,
    unread: bool,
    pinned: bool,
    locked: bool,
}

/// The tag pills on a card: at most three, then "+N".
fn paint_card_tags(ui: &Ui, clip: &egui::Painter, t: &Theme, tags: &[&ForumTag], at: egui::Pos2, lifted: bool) {
    let mut x = at.x;
    let shown = tags.len().min(3);
    let mut labels: Vec<(String, Option<String>)> = tags[..shown].iter().map(|tag| (tag.name.clone(), tag_emoji(tag))).collect();
    if tags.len() > shown {
        labels.push((format!("+{}", tags.len() - shown), None));
    }
    for (label, emoji) in labels {
        let text = clip.layout_no_wrap(label, bold_font(12.0), t.header_primary);
        let lead = if emoji.is_some() { 18.0 } else { 0.0 };
        let r = Rect::from_min_size(pos2(x, at.y), vec2(16.0 + lead + text.size().x, 24.0));
        if lifted {
            // (On a picture: the raised surface, so it reads over the image.)
            clip.add(egui::epaint::Shadow { offset: vec2(0.0, 1.0), blur: 4.0, spread: 0.0, color: Color32::from_black_alpha(60) }.as_shape(r, 12.0));
            clip.rect(r, 12.0, t.surface_high, Stroke::new(1.0_f32, t.border_subtle));
        } else {
            clip.rect(r, 12.0, overlay(0.12), Stroke::new(1.0_f32, t.border_subtle));
        }
        if let Some(url) = emoji {
            egui::Image::new(url).paint_at(ui, Rect::from_center_size(pos2(r.left() + 15.0, r.center().y), vec2(14.0, 14.0)));
        }
        clip.galley(pos2(r.left() + 8.0 + lead, r.center().y - text.size().y / 2.0), text, t.header_primary);
        x = r.right() + 8.0;
    }
}

/// The replies count and the leading reaction, centred on `mid`; returns
/// where the reaction chip ends.
fn paint_reaction(ui: &Ui, clip: &egui::Painter, t: &Theme, reaction: &(Option<String>, u32, bool), x: f32, mid: f32) -> f32 {
    let (image, count, mine) = reaction;
    // (Nobody has used the forum's reaction yet: just the emoji.)
    let text = clip.layout_no_wrap(if *count > 0 { count.to_string() } else { String::new() }, bold_font(14.0), t.interactive_normal);
    let w = if *count > 0 { 6.0 + 20.0 + 6.0 + text.size().x + 8.0 } else { 32.0 };
    let r = Rect::from_min_size(pos2(x, mid - 14.0), vec2(w, 28.0));
    let a = t.accent;
    let (fill, border) = if *mine { (crate::style::rgba(a.r(), a.g(), a.b(), 38), a) } else { (overlay(0.12), Color32::TRANSPARENT) };
    clip.rect(r, 8.0, fill, Stroke::new(1.0_f32, border));
    if let Some(url) = image {
        egui::Image::new(url.clone()).paint_at(ui, Rect::from_center_size(pos2(r.left() + 16.0, mid), vec2(20.0, 20.0)));
    }
    clip.galley(pos2(r.left() + 33.0, mid - text.size().y / 2.0), text, t.interactive_normal);
    r.right()
}

fn post_card(ui: &mut Ui, t: &Theme, c: &Card) -> Response {
    let has_tags = !c.tags.is_empty();
    let h = 2.0 + 24.0 + if has_tags { 32.0 } else { 0.0 } + 24.0 + 6.0 + 18.0 + 8.0 + 20.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let hovered = resp.hovered();
    // (A translucent lift, so a client theme's gradient still shows through.)
    let (fill, border) = if hovered { (overlay(0.08), t.interactive_muted) } else { (Color32::TRANSPARENT, t.border_subtle) };
    ui.painter().rect(rect, 12.0, fill, Stroke::new(1.0_f32, border));

    let left = rect.left() + 11.0;
    let right = rect.right() - 11.0 - if c.thumb.is_some() { 84.0 } else { 0.0 };
    let clip = ui.painter_at(Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom())));
    let dim = if c.unread { t.header_primary } else { t.text_muted };
    let mut y = rect.top() + 13.0;

    if has_tags {
        paint_card_tags(ui, &clip, t, &c.tags, pos2(left, y), false);
        y += 32.0;
    }

    // Title: 20 px semibold on one line, a pin or padlock before it.
    let mut x = left;
    for (on, glyph) in [(c.pinned, icon::PIN), (c.locked, icon::TEXT_LOCK)] {
        if on {
            super::paint_icon(&clip, Rect::from_center_size(pos2(x + 9.0, y + 12.0), vec2(18.0, 18.0)), glyph, t.interactive_normal);
            x += 24.0;
        }
    }
    let title_font = bold_font(20.0);
    let title = super::elide_text_emoji(ui, c.title, &title_font, right - x - 8.0);
    super::paint_text_emoji(ui, &clip, pos2(x, y + 12.0), &title, title_font, dim);
    y += 30.0;

    // "Author: the first message", on one line.
    match &c.preview {
        None => {}
        Some(Some((author, text))) => {
            let label = if text.is_empty() { author.clone() } else { format!("{author}:") };
            let r = super::paint_text_emoji(ui, &clip, pos2(left, y + 9.0), &label, bold_font(14.0), dim);
            if !text.is_empty() {
                let font = medium(14.0);
                let text = super::elide_text_emoji(ui, text, &font, right - r.right() - 4.0);
                super::paint_text_emoji(ui, &clip, pos2(r.right() + 4.0, y + 9.0), &text, font, dim);
            }
        }
        Some(None) => {
            clip.text(pos2(left, y + 9.0), Align2::LEFT_CENTER, crate::i18n::tr("Original message was deleted"), FontId::proportional(14.0), t.text_muted);
        }
    }
    y += 26.0;

    // Footer: the leading reaction, replies, "•", how long ago.
    let mid = y + 10.0;
    let mut x = left;
    if let Some(reaction) = &c.reaction {
        x = paint_reaction(ui, &clip, t, reaction, x, mid) + 12.0;
    }
    clip.text(pos2(x + 7.0, mid + 1.0), Align2::CENTER_CENTER, icon::MESSAGE, icon_font(14.0), t.text_normal);
    let r = clip.text(pos2(x + 18.0, mid), Align2::LEFT_CENTER, c.messages.to_string(), medium(14.0), t.text_normal);
    let r = clip.text(pos2(r.right() + 8.0, mid), Align2::LEFT_CENTER, "•", FontId::proportional(16.0), t.interactive_muted);
    clip.text(pos2(r.right() + 8.0, mid), Align2::LEFT_CENTER, &c.when, FontId::proportional(14.0), t.text_normal);

    if let Some((url, scan)) = &c.thumb {
        let r = Rect::from_min_size(pos2(rect.right() - 11.0 - 72.0, rect.top() + 13.0), vec2(72.0, 72.0));
        if *scan == Scan::Clear {
            ui.painter().rect_filled(r, 8.0, overlay(0.12));
            super::paint_cover(ui, r, url, egui::Rounding::same(8.0));
        } else {
            super::sensitive::covered_thumb(ui, t, r, *scan);
        }
    }
    resp
}

/// The height of a gallery card `w` wide (Discord's: 60 px above a 3:2
/// picture, 60 below).
fn grid_card_height(w: f32) -> f32 {
    60.0 + ((w - 26.0).max(1.0) * 2.0 / 3.0).ceil() + 60.0
}

/// A post in the gallery: author and title, the first picture (or the
/// first message) with the tags over its foot, replies and the reaction.
fn grid_card(ui: &mut Ui, t: &Theme, c: &Card, w: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, grid_card_height(w)), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let hovered = resp.hovered();
    let fill = t.page(t.bg_secondary_alt);
    ui.painter().rect(rect, 12.0, fill, Stroke::new(1.0_f32, t.border_subtle));
    if hovered {
        ui.painter().rect_filled(rect, 12.0, overlay(0.06));
    }
    let clip = ui.painter_at(rect.shrink(1.0));
    let left = rect.left() + 13.0;
    let right = rect.right() - 13.0;

    // Author and when, then the title.
    let mut y = rect.top() + 12.0;
    let name = c.preview.as_ref().and_then(|p| p.as_ref()).map(|p| p.0.clone()).unwrap_or_default();
    let mut x = left;
    if !name.is_empty() {
        let av = Rect::from_min_size(pos2(x, y + 1.0), vec2(16.0, 16.0));
        super::paint_avatar(ui, av, c.avatar.clone(), &name);
        x = av.right() + 6.0;
        let r = clip.text(pos2(x, y + 9.0), Align2::LEFT_CENTER, &name, bold_font(14.0), t.header_primary);
        x = r.right() + 8.0;
    }
    clip.text(pos2(x, y + 9.0), Align2::LEFT_CENTER, &c.posted, FontId::proportional(12.0), t.text_normal);
    y += 22.0;
    let mut x = left;
    for (on, glyph) in [(c.pinned, icon::PIN), (c.locked, icon::TEXT_LOCK)] {
        if on {
            super::paint_icon(&clip, Rect::from_center_size(pos2(x + 8.0, y + 10.0), vec2(16.0, 16.0)), glyph, t.interactive_normal);
            x += 20.0;
        }
    }
    let title_font = bold_font(16.0);
    let title = super::elide_text_emoji(ui, c.title, &title_font, right - x);
    super::paint_text_emoji(ui, &clip, pos2(x, y + 10.0), &title, title_font, if c.unread { t.header_primary } else { t.text_muted });

    // The picture, or the first message in a box that fades out.
    let media = Rect::from_min_size(pos2(left, rect.top() + 60.0), vec2(w - 26.0, ((w - 26.0).max(1.0) * 2.0 / 3.0).ceil()));
    if let Some((url, scan)) = &c.thumb {
        if *scan == Scan::Clear {
            clip.rect_filled(media, 8.0, overlay(0.12));
            super::paint_cover(ui, media, url, egui::Rounding::same(8.0));
        } else {
            super::sensitive::covered_thumb(ui, t, media, *scan);
        }
        if !c.tags.is_empty() {
            paint_card_tags(ui, &clip, t, &c.tags, pos2(rect.left() + 18.0, media.bottom() + 2.0 - 24.0), true);
        }
    } else {
        clip.rect(media, 8.0, fill, Stroke::new(1.0_f32, t.border_subtle));
        let inner = media.shrink(12.0);
        let body = ui.painter_at(inner.with_max_y(media.bottom()));
        let color = if c.unread { t.header_primary } else { t.text_muted };
        match &c.preview {
            Some(Some((_, text))) if !text.is_empty() => {
                let g = body.layout(text.clone(), FontId::proportional(14.0), color, inner.width());
                body.galley(inner.min, g, color);
            }
            Some(None) => {
                body.text(inner.min, Align2::LEFT_TOP, crate::i18n::tr("Original message was deleted"), FontId::proportional(14.0), t.text_muted);
            }
            _ => {}
        }
        let foot = if c.tags.is_empty() { 0.1 } else { 0.5 };
        let fade = Rect::from_min_max(pos2(media.left() + 1.0, media.bottom() - media.height() * foot), pos2(media.right() - 1.0, media.bottom() - 1.0));
        paint_fade(&clip, Rect::from_min_max(fade.min, pos2(fade.right(), fade.top() + fade.height() * 0.8)), fill);
        clip.rect_filled(Rect::from_min_max(pos2(fade.left(), fade.top() + fade.height() * 0.8), fade.max), egui::Rounding { nw: 0.0, ne: 0.0, sw: 7.0, se: 7.0 }, fill);
        if !c.tags.is_empty() {
            paint_card_tags(ui, &clip, t, &c.tags, pos2(media.left() + 12.0, media.bottom() - 8.0 - 24.0), false);
        }
    }

    // Replies on the left, the reaction on the right.
    let mid = media.bottom() + 36.0;
    clip.text(pos2(left + 8.0, mid + 1.0), Align2::CENTER_CENTER, icon::MESSAGE, icon_font(14.0), t.text_normal);
    clip.text(pos2(left + 20.0, mid), Align2::LEFT_CENTER, c.messages.to_string(), medium(14.0), t.text_normal);
    if let Some(reaction) = &c.reaction {
        let w = if reaction.1 > 0 { 6.0 + 20.0 + 6.0 + clip.layout_no_wrap(reaction.1.to_string(), bold_font(14.0), t.interactive_normal).size().x + 8.0 } else { 32.0 };
        paint_reaction(ui, &clip, t, reaction, right - w, mid);
    }
    resp
}

/// Discord's gallery columns for a list `w` wide: how many, and how wide.
fn grid_columns(w: f32) -> (usize, f32) {
    if w <= GRID_MIN {
        return (1, w);
    }
    let t = w / GRID_MAX;
    let n = ((t + (w / GRID_MIN - t) / 2.0).floor() as usize).max(1);
    (n, (w - GRID_GAP * (n - 1) as f32) / n as f32)
}

/// One step of the "Get Started" checklist.
struct Step {
    name: &'static str,
    about: &'static str,
    done: bool,
    /// Roles can post, but @everyone can't (Discord's red mark).
    warn: bool,
    /// The roles that can post here, under "Set recommended permissions".
    roles: Vec<(String, u32)>,
    go: SetupGo,
}

#[derive(Clone, Copy)]
enum SetupGo {
    Settings(super::server_settings::ForumSetup),
    /// "Make the first post!": the title box.
    Post,
}

/// What the Sort & View menu and the tag popout changed.
enum ViewChange {
    View(ForumView),
    ToggleTag(Id),
    ClearTags,
}

pub(super) fn post_tags(ui: &mut Ui, t: &Theme, channel: &Channel, can_moderate: bool, tags: &mut Vec<Id>) {
    let mut usable = channel.available_tags.iter().filter(|g| can_moderate || !g.moderated).peekable();
    if usable.peek().is_some() {
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for tag in usable {
                let on = tags.contains(&tag.id);
                // Discord allows five tags on a post.
                let full = !on && tags.len() >= 5;
                let emoji = tag_emoji(tag);
                let r = pill(ui, t, &tag.name, emoji.as_deref(), on, 32.0, if full { Sense::hover() } else { Sense::click() });
                if r.clicked() {
                    if on {
                        tags.retain(|i| *i != tag.id);
                    } else {
                        tags.push(tag.id);
                    }
                }
            }
        });
    }
}

impl RustCord {
    /// This forum's Sort & View choices, with its own defaults filled in:
    /// (sort by creation, gallery, match all tags).
    fn forum_view(&self, ch: &Channel) -> (bool, bool, bool) {
        let v = self.prefs.forum_views.get(&ch.id.to_string()).copied().unwrap_or_default();
        let media = ch.kind == channel_kind::GUILD_MEDIA;
        (
            v.by_creation.unwrap_or(ch.default_sort_order == Some(1)),
            media || v.gallery.unwrap_or(ch.default_forum_layout == Some(2)),
            v.match_all.unwrap_or(ch.default_tag_setting.as_deref() == Some("match_all")),
        )
    }

    /// Ask for a page of the forum's posts. Discord's search lists archived
    /// and active posts separately (asked for both at once, it misplaces
    /// active posts nobody has replied to), so each is its own request, as
    /// in Discord's client.
    fn forum_request(&mut self, ch: Id, archived: bool, offset: usize) -> String {
        let f = &mut self.forum;
        f.generation += 1;
        let mut path = format!(
            "/channels/{ch}/threads/search?archived={archived}&sort_by={}&sort_order=desc&limit={PAGE}&tag_setting={}&offset={offset}",
            if f.by_creation { "creation_time" } else { "last_message_time" },
            if f.match_all { "match_all" } else { "match_some" },
        );
        if !f.tags.is_empty() {
            path += "&tag=";
            path += &f.tags.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(",");
        }
        let tag = format!("forum:{ch}:{}", f.generation);
        self.api(&tag, reqwest::Method::GET, path, None);
        tag
    }

    /// Load the archived posts from `offset` on; from 0, the active ones too.
    fn forum_load(&mut self, ch: Id, offset: usize) {
        if let Some(old) = self.forum.tag.take() {
            self.forum.stale.push(old);
        }
        self.forum.append = offset > 0;
        self.forum.tag = Some(self.forum_request(ch, true, offset));
        if offset == 0 {
            if let Some(old) = self.forum.active_tag.take() {
                self.forum.stale.push(old);
            }
            self.forum.active_loaded = false;
            self.forum.active_tag = Some(self.forum_request(ch, false, 0));
        }
    }

    /// Keep a page of posts: the threads go to the store, their first
    /// messages here. Returns the post ids and whether more follow.
    fn forum_keep(&mut self, v: &serde_json::Value) -> (Vec<Id>, bool) {
        let mut ids = Vec::new();
        for t in v["threads"].as_array().into_iter().flatten() {
            self.store.upsert_channel(t);
            ids.extend(Id::from_value(&t["id"]));
        }
        let mut firsts = Vec::new();
        for m in v["first_messages"].as_array().into_iter().flatten() {
            if let Ok(m) = Message::deserialize(m) {
                firsts.push((m.channel_id, m.id));
                self.forum.first.insert(m.channel_id, m);
            }
        }
        // Their pictures not scanned yet are asked about together, as
        // Discord web does for the cards.
        for (post, id) in firsts {
            self.ask_scans(post, &[id], std::time::Duration::ZERO, true);
        }
        self.forum.listed.extend(ids.iter().copied());
        (ids, v["has_more"].as_bool().unwrap_or(false))
    }

    /// Posts by title, as Discord's box finds them: asked of Discord once
    /// the typing pauses. `needle` empty: no search.
    fn forum_search(&mut self, ch: Id, needle: &str) {
        if needle.is_empty() {
            if self.forum.search.take().is_some() {
                self.forum.stale.extend(self.forum.search_tag.take());
                self.forum.search_due = None;
            }
            return;
        }
        if self.forum.search.as_ref().is_none_or(|s| s.0 != needle) {
            self.forum.search = Some((needle.to_string(), None));
            self.forum.stale.extend(self.forum.search_tag.take());
            self.forum.search_due = Some(std::time::Instant::now() + std::time::Duration::from_millis(300));
        }
        let Some(due) = self.forum.search_due else { return };
        let now = std::time::Instant::now();
        if now < due {
            self.ctx.request_repaint_after(due - now);
            return;
        }
        self.forum.search_due = None;
        self.forum.generation += 1;
        let name: String = url::form_urlencoded::byte_serialize(needle.as_bytes()).collect();
        let mut path = format!("/channels/{ch}/threads/search?name={name}&tag_setting={}", if self.forum.match_all { "match_all" } else { "match_some" });
        if !self.forum.tags.is_empty() {
            path += "&tag=";
            path += &self.forum.tags.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(",");
        }
        let tag = format!("forum:{ch}:{}", self.forum.generation);
        self.api(&tag, reqwest::Method::GET, path, None);
        self.forum.search_tag = Some(tag);
    }

    /// Take the list request's answer (and drop answers nobody waits for).
    fn forum_poll(&mut self) {
        let stale = std::mem::take(&mut self.forum.stale);
        self.forum.stale = stale.into_iter().filter(|t| self.api_take(t).is_none() && self.api_busy(t)).collect();
        if let Some(result) = self.forum.search_tag.clone().and_then(|tag| self.api_take(&tag)) {
            self.forum.search_tag = None;
            let ids = match result {
                Ok(v) => self.forum_keep(&v).0,
                Err(e) => {
                    log::warn!("forum: search: {e}");
                    Vec::new()
                }
            };
            if let Some(s) = self.forum.search.as_mut() {
                s.1 = Some(ids);
            }
        }
        // Active posts: all of them, a page after another (up to 200).
        if let Some(result) = self.forum.active_tag.clone().and_then(|tag| self.api_take(&tag)) {
            self.forum.active_tag = None;
            self.forum.active_loaded = true;
            match result {
                Ok(v) => {
                    let (ids, more) = self.forum_keep(&v);
                    let known = self.forum.active.len();
                    for id in ids {
                        if !self.forum.active.contains(&id) {
                            self.forum.active.push(id);
                        }
                    }
                    let n = self.forum.active.len();
                    if let (true, Some(ch)) = (more && n > known && n < 200, self.forum.channel) {
                        self.forum.active_tag = Some(self.forum_request(ch, false, n));
                    }
                }
                // (The archived list's failure is the one that's shown.)
                Err(e) => log::warn!("forum: active posts: {e}"),
            }
        }
        let Some(tag) = self.forum.tag.clone() else { return };
        let Some(result) = self.api_take(&tag) else { return };
        self.forum.tag = None;
        self.forum.loaded = true;
        match result {
            Ok(v) => {
                if !self.forum.append {
                    self.forum.posts.clear();
                }
                let (ids, more) = self.forum_keep(&v);
                for id in ids {
                    if !self.forum.posts.contains(&id) {
                        self.forum.posts.push(id);
                    }
                }
                self.forum.has_more = more;
                self.forum.error = None;
            }
            Err(e) => {
                self.forum.has_more = false;
                self.forum.error = Some(e);
            }
        }
    }

    /// The "Get Started" steps for a forum you can manage (None: it isn't
    /// shown here).
    fn forum_setup_steps(&self, channel: &Channel, has_posts: bool) -> Option<Vec<Step>> {
        use super::server_settings::ForumSetup;
        if channel.kind != channel_kind::GUILD_FORUM || self.store.channel_perms(channel).unwrap_or(0) & MANAGE_CHANNELS == 0 {
            return None;
        }
        let id = channel.id.to_string();
        let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
        if self.prefs.forum_setup_hidden.contains(&id) || now.saturating_sub(channel.id.timestamp_ms()) > SETUP_DAYS * 86_400_000 {
            return None;
        }
        let g = channel.guild_id?;
        let guild = &self.store.guilds.get(&g)?.guild;
        // Roles that can post here and have their own say on this forum (or
        // are @everyone); Discord wants @everyone among them.
        let everyone_view_denied = channel.permission_overwrites.iter().any(|o| o.id == g && !o.is_member() && o.deny_bits() & VIEW_CHANNEL != 0);
        let need = if everyone_view_denied { VIEW_CHANNEL | SEND_MESSAGES } else { SEND_MESSAGES };
        let base = guild.roles.iter().find(|r| r.id == g).map_or(0, |r| r.permission_bits());
        let overwrite = |id: Id| channel.permission_overwrites.iter().find(|o| o.id == id && !o.is_member());
        let mut roles: Vec<&discord::model::Role> = guild
            .roles
            .iter()
            .filter(|r| r.id == g || overwrite(r.id).is_some())
            .filter(|r| {
                let mut p = base | r.permission_bits();
                if p & ADMINISTRATOR != 0 {
                    return true;
                }
                for o in [overwrite(g), overwrite(r.id).filter(|_| r.id != g)].into_iter().flatten() {
                    p = (p & !o.deny_bits()) | o.allow_bits();
                }
                p & need == need
            })
            .collect();
        roles.sort_by_key(|r| std::cmp::Reverse(r.position));
        let everyone = roles.iter().any(|r| r.id == g);
        let named = |r: &&discord::model::Role| (if r.id == g { "@everyone".to_string() } else { r.name.clone() }, r.color);
        Some(vec![
            Step {
                name: "Set recommended permissions",
                about: "Forums that let everyone post typically see more engagement.",
                done: !roles.is_empty() && everyone,
                warn: !roles.is_empty() && !everyone,
                roles: roles.iter().map(named).collect(),
                go: SetupGo::Settings(ForumSetup::Permissions),
            },
            Step {
                name: "Create post guidelines",
                about: "Make rules for posters to follow.",
                done: channel.topic.as_deref().is_some_and(|s| !s.is_empty()),
                warn: false,
                roles: Vec::new(),
                go: SetupGo::Settings(ForumSetup::Guidelines),
            },
            Step {
                name: "Create tags",
                about: "Help people organize their posts into subcategories and filter searches.",
                done: !channel.available_tags.is_empty(),
                warn: false,
                roles: Vec::new(),
                go: SetupGo::Settings(ForumSetup::Tags),
            },
            Step {
                name: "Set a default reaction for posts",
                about: "Choose the default emoji people will use to react to a post.",
                done: channel.default_reaction_emoji.as_ref().is_some_and(|d| d.emoji_id.is_some() || d.emoji_name.as_deref().is_some_and(|n| !n.is_empty())),
                warn: false,
                roles: Vec::new(),
                go: SetupGo::Settings(ForumSetup::Reaction),
            },
            Step { name: "Make the first post!", about: "Start the conversation and get things going.", done: has_posts, warn: false, roles: Vec::new(), go: SetupGo::Post },
        ])
    }

    /// What `post`'s card shows.
    fn forum_card<'a>(&'a self, forum: &'a Channel, post: &'a Channel, title: &'a str, by_creation: bool, thumb_px: u32) -> Card<'a> {
        let first = self.forum.first.get(&post.id);
        let last = if by_creation { post.id } else { post.last_message_id.unwrap_or(post.id).max(post.id) };
        let last_read = self.store.read_states.get(&post.id).and_then(|r| r.last_read);
        Card {
            title,
            tags: post.applied_tags.iter().filter_map(|id| forum.available_tags.iter().find(|g| g.id == *id)).collect(),
            preview: match first {
                Some(m) => Some(Some((m.display_name().to_string(), self.plain_mentions(m, &m.content).split_whitespace().collect::<Vec<_>>().join(" ")))),
                None if self.forum.listed.contains(&post.id) => Some(None),
                None => None,
            },
            avatar: first.map(|m| m.author.avatar_or_default(48)),
            thumb: first.and_then(|m| thumbnail(m, thumb_px, self.sensitive_mask(m), self.store.age.scan_version)),
            reaction: first.and_then(|m| leading_reaction(forum, m)),
            messages: post.message_count.unwrap_or(0),
            when: ago(last.timestamp_ms()),
            posted: ago(post.id.timestamp_ms()),
            unread: last_read.is_some_and(|r| post.last_message_id.is_some_and(|l| l > r)),
            pinned: post.flags & Channel::FLAG_PINNED != 0,
            locked: post.locked(),
        }
    }

    /// Hide the checklist on this forum for good.
    fn forum_setup_hide(&mut self, ch: Id) {
        let id = ch.to_string();
        if !self.prefs.forum_setup_hidden.contains(&id) {
            self.prefs.forum_setup_hidden.push(id);
            self.save_prefs();
        }
        self.forum.setup_done_at = None;
    }

    /// A forum or media channel: its posts, newest activity first.
    pub(super) fn forum_ui(&mut self, ui: &mut Ui, channel: &Channel) {
        let t = self.theme.clone();
        let ch = channel.id;
        let (by_creation, gallery, match_all) = self.forum_view(channel);
        if self.forum.channel != Some(ch) {
            let mut stale = std::mem::take(&mut self.forum.stale);
            stale.extend(self.forum.tag.take());
            stale.extend(self.forum.active_tag.take());
            stale.extend(self.forum.search_tag.take());
            self.forum = ForumState {
                channel: Some(ch),
                by_creation,
                match_all,
                generation: self.forum.generation,
                stale,
                setup_folded: self.forum.setup_folded,
                ..Default::default()
            };
            self.forum_load(ch, 0);
        }
        self.forum_poll();
        // (With no form open, the box searches the posts by title.)
        let needle = if self.forum.draft.is_none() { self.forum.query.trim().to_string() } else { String::new() };
        self.forum_search(ch, &needle);
        match self.api_take("forum:create") {
            Some(Ok(v)) => {
                self.store.upsert_channel(&v);
                self.forum.draft = None;
                self.forum.query.clear();
                if let Some(id) = Id::from_value(&v["id"]) {
                    self.store.joined_threads.insert(id);
                    self.select_channel(Some(id));
                }
                // (The list is fetched afresh when you come back to it.)
                self.forum.channel = None;
                return;
            }
            Some(Err(e)) => self.toast(crate::i18n::trf("Couldn't create the post: {e}", &[("e", &e)]), true),
            None => {}
        }

        let can_post = self.store.can_send(channel);
        let can_moderate = self.store.channel_perms(channel).is_none_or(|p| p & MANAGE_THREADS != 0);
        let posting = self.api_busy("forum:create");
        let title_id = egui::Id::new("forum_title");
        let mut thread_menu = None;
        let (mut open, mut reload, mut more, mut submit, mut cancel) = (None, false, false, false, false);
        let mut toggle_tag = None;
        let (mut view_at, mut tags_at) = (None, None);
        let mut setup_go = None;
        let mut setup_hide = false;
        let has_posts = !self.forum.active.is_empty()
            || !self.forum.posts.is_empty()
            || self.store.channels.values().any(|c| c.parent_id == Some(ch) && channel_kind::is_thread(c.kind));
        let steps = self.forum_setup_steps(channel, has_posts);
        let now = ui.input(|i| i.time);
        // All done: Discord puts the checklist away after a minute.
        match steps.as_ref().map(|s| s.iter().all(|s| s.done)) {
            Some(true) => match self.forum.setup_done_at {
                None => self.forum.setup_done_at = Some(now),
                Some(at) if now - at >= 60.0 => setup_hide = true,
                Some(at) => ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(60.0 - (now - at))),
            },
            _ => self.forum.setup_done_at = None,
        }

        CentralPanel::default().frame(Frame::none().fill(t.page(t.bg_primary))).show_inside(ui, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                Frame::none().inner_margin(Margin { left: 16.0, right: 24.0, top: 20.0, bottom: 24.0 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    ui.set_width(ui.available_width());

                    // ---- "Search or create a post…" and the New Post form ----
                    Frame::none()
                        .fill(t.page(t.bg_secondary))
                        .rounding(12.0)
                        .stroke(Stroke::new(1.0_f32, t.border_subtle))
                        .inner_margin(Margin::symmetric(0.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let drafting = self.forum.draft.is_some();
                            ui.horizontal(|ui| {
                                ui.set_height(32.0);
                                ui.add_space(12.0);
                                let (r, _) = ui.allocate_exact_size(vec2(26.0, 32.0), Sense::hover());
                                let glyph = if drafting { icon::FORUM } else { icon::SEARCH };
                                super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(22.0, 22.0)), glyph, t.interactive_normal);
                                ui.add_space(8.0);
                                let buttons = if can_post && !drafting { 117.0 } else { 12.0 };
                                let hint = crate::i18n::tr(if drafting {
                                    "Title"
                                } else if can_post {
                                    "Search or create a post…"
                                } else {
                                    "Search posts…"
                                });
                                let edit = ui.add_sized(
                                    vec2((ui.available_width() - buttons).max(60.0), 32.0),
                                    TextEdit::singleline(&mut self.forum.query)
                                        .id(title_id)
                                        .frame(false)
                                        .font(bold_font(20.0))
                                        .hint_text(RichText::new(hint).font(bold_font(20.0)).color(t.text_muted))
                                        .text_color(t.header_primary)
                                        .char_limit(100)
                                        .vertical_align(Align::Center)
                                        .margin(vec2(0.0, 0.0)),
                                );
                                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                                let mut start = enter && can_post && !drafting && !self.forum.query.trim().is_empty();
                                if can_post && !drafting {
                                    ui.add_space(8.0);
                                    let (r, resp) = ui.allocate_exact_size(vec2(101.0, 32.0), Sense::click());
                                    let fill = if resp.hovered() { t.accent.gamma_multiply(0.85) } else { t.accent };
                                    ui.painter().rect(r, 8.0, fill, Stroke::new(1.0_f32, crate::style::rgba(255, 255, 255, 20)));
                                    super::paint_icon(ui.painter(), Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(16.0, 16.0)), icon::FORUM, Color32::WHITE);
                                    ui.painter().text(pos2(r.left() + 34.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr("New Post"), medium(14.0), Color32::WHITE);
                                    start |= resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                                }
                                if start {
                                    self.forum.draft = Some(PostDraft::default());
                                    ui.memory_mut(|m| m.request_focus(if self.forum.query.trim().is_empty() { title_id } else { egui::Id::new("forum_message") }));
                                }
                            });
                            let Some(draft) = self.forum.draft.as_mut() else { return };
                            ui.add_space(8.0);
                            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, t.border_subtle));
                            Frame::none().inner_margin(Margin { left: 12.0, right: 12.0, top: 12.0, bottom: 4.0 }).show(ui, |ui| {
                                ui.add(
                                    TextEdit::multiline(&mut draft.message)
                                        .id(egui::Id::new("forum_message"))
                                        .frame(false)
                                        .desired_rows(4)
                                        .desired_width(ui.available_width())
                                        .hint_text(RichText::new(crate::i18n::tr("Enter a message…")).color(t.text_muted))
                                        .font(FontId::proportional(16.0))
                                        .text_color(t.text_normal)
                                        .char_limit(2000),
                                );
                                post_tags(ui, &t, channel, can_moderate, &mut draft.tags);
                                ui.add_space(12.0);
                                let need_tag = channel.flags & Channel::FLAG_REQUIRE_TAG != 0 && draft.tags.is_empty();
                                let ready = !self.forum.query.trim().is_empty() && !draft.message.trim().is_empty() && !need_tag && !posting;
                                ui.horizontal(|ui| {
                                    ui.set_height(32.0);
                                    if need_tag {
                                        ui.label(RichText::new(crate::i18n::tr("Posts here need at least one tag.")).size(14.0).color(t.text_muted));
                                    }
                                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                        let (r, resp) = ui.allocate_exact_size(vec2(64.0, 32.0), if ready { Sense::click() } else { Sense::hover() });
                                        let fill = if !ready { t.accent.gamma_multiply(0.5) } else if resp.hovered() { t.accent.gamma_multiply(0.85) } else { t.accent };
                                        ui.painter().rect_filled(r, 8.0, fill);
                                        let label = crate::i18n::tr(if posting { "Posting…" } else { "Post" });
                                        ui.painter().text(r.center(), Align2::CENTER_CENTER, label, medium(14.0), if ready { Color32::WHITE } else { crate::style::rgba(255, 255, 255, 140) });
                                        submit = ready && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                                        ui.add_space(8.0);
                                        let (r, resp) = ui.allocate_exact_size(vec2(72.0, 32.0), Sense::click());
                                        ui.painter().text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr("Cancel"), medium(14.0), if resp.hovered() { t.header_primary } else { t.interactive_normal });
                                        cancel = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                                    });
                                });
                            });
                        });
                    if self.forum.draft.is_some() && ui.input(|i| i.key_pressed(Key::Escape)) {
                        cancel = true;
                    }

                    // ---- Sort & View, then the tags to filter by ----
                    ui.add_space(16.0);
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                    let label = ui.painter().layout_no_wrap(crate::i18n::tr("Sort & View").into(), medium(14.0), t.interactive_normal);
                    let sort = Rect::from_min_size(row.min, vec2(12.0 + 16.0 + 8.0 + label.size().x + 4.0 + 20.0 + 8.0, 32.0));
                    let r = filter_button(ui, &t, sort, "forum_sort_view", self.forum.view_menu.is_some());
                    let fg = if r.hovered() || self.forum.view_menu.is_some() { t.interactive_hover } else { t.interactive_normal };
                    paint_sort_icon(ui.painter(), pos2(sort.left() + 20.0, sort.center().y), fg);
                    ui.painter().galley(pos2(sort.left() + 36.0, sort.center().y - label.size().y / 2.0), label, fg);
                    super::paint_icon(ui.painter(), Rect::from_center_size(pos2(sort.right() - 18.0, sort.center().y), vec2(20.0, 20.0)), icon::CHEVRON_DOWN, fg);
                    if r.clicked() {
                        view_at = Some(sort.left_bottom() + vec2(0.0, 8.0));
                    }
                    if !channel.available_tags.is_empty() {
                        let div = Rect::from_min_size(pos2(sort.right() + 16.0, row.center().y - 12.0), vec2(2.0, 24.0));
                        ui.painter().rect_filled(div, 4.0, t.border_subtle);
                        // The tags on one line, as many as fit before the "All" button.
                        let picked = self.forum.tags.len();
                        let all_w = if picked > 0 { 4.0 + 4.0 + 20.0 + 2.0 + 20.0 + 4.0 } else { 4.0 + 8.0 + 18.0 + 4.0 + 20.0 + 4.0 };
                        let start = div.right() + 16.0;
                        let stop = row.right() - all_w - 8.0;
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(Rect::from_min_max(pos2(start, row.top() + 1.0), pos2(stop.max(start), row.bottom())))
                                .layout(egui::Layout::left_to_right(Align::Center)),
                        );
                        child.spacing_mut().item_spacing = vec2(8.0, 0.0);
                        child.set_clip_rect(child.max_rect().intersect(ui.clip_rect()));
                        let mut x = start;
                        for tag in &channel.available_tags {
                            let emoji = tag_emoji(tag);
                            let width = 16.0 + if emoji.is_some() { 20.0 } else { 0.0 } + child.painter().layout_no_wrap(tag.name.clone(), FontId::proportional(14.0), t.header_primary).size().x;
                            if x + width > stop {
                                break;
                            }
                            if pill(&mut child, &t, &tag.name, emoji.as_deref(), self.forum.tags.contains(&tag.id), 30.0, Sense::click()).clicked() {
                                toggle_tag = Some(tag.id);
                            }
                            x += width + 8.0;
                        }
                        let all = Rect::from_min_size(pos2(x.min(stop + 8.0), row.top()), vec2(all_w, 32.0));
                        let r = filter_button(ui, &t, all, "forum_all_tags", self.forum.tag_menu.is_some()).on_hover_text(crate::i18n::tr("See all tags"));
                        let fg = if r.hovered() || self.forum.tag_menu.is_some() { t.interactive_hover } else { t.interactive_normal };
                        if picked > 0 {
                            count_badge(ui.painter(), pos2(all.left() + 8.0 + 10.0, all.center().y), picked, t.accent);
                        } else {
                            ui.painter().text(pos2(all.left() + 12.0, all.center().y), Align2::LEFT_CENTER, crate::i18n::tr("All"), medium(14.0), fg);
                        }
                        super::paint_icon(ui.painter(), Rect::from_center_size(pos2(all.right() - 14.0, all.center().y), vec2(20.0, 20.0)), icon::CHEVRON_DOWN, fg);
                        if r.clicked() {
                            tags_at = Some(all.right_bottom() + vec2(0.0, 8.0));
                        }
                    }
                    ui.add_space(4.0);

                    // ---- the admins' "Get Started" checklist ----
                    if let Some(steps) = &steps {
                        // (Nothing posted yet: always open.)
                        let folded = self.forum.setup_folded && has_posts;
                        ui.add_space(8.0);
                        Frame::none()
                            .fill(t.page(t.bg_secondary_alt))
                            .rounding(12.0)
                            .stroke(Stroke::new(1.0_f32, t.border_subtle))
                            .inner_margin(Margin::same(16.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                                let p = ui.painter();
                                let r = p.text(head.left_center(), Align2::LEFT_CENTER, crate::i18n::tr("Get Started"), bold_font(16.0), t.header_primary);
                                let done = steps.iter().filter(|s| s.done).count();
                                p.text(pos2(r.right() + 8.0, head.center().y), Align2::LEFT_CENTER, crate::i18n::trf("({done} of {total} Completed)", &[("done", &done), ("total", &steps.len())]), medium(16.0), t.header_primary);
                                // Collapse / expand and dismiss, 24 px each.
                                let dismiss = Rect::from_min_size(pos2(head.right() - 24.0, head.top()), vec2(24.0, 24.0));
                                let fold = dismiss.translate(vec2(-24.0, 0.0));
                                let note = p.text(pos2(fold.left(), head.center().y), Align2::RIGHT_CENTER, crate::i18n::tr("Only moderators can see this"), FontId::proportional(12.0), t.text_normal);
                                super::paint_icon(p, Rect::from_center_size(pos2(note.left() - 10.0, head.center().y), vec2(12.0, 12.0)), icon::CIRCLE_INFO, t.text_normal);
                                for (r, id, tip) in [(fold, "forum_setup_fold", if folded { "Expand" } else { "Collapse" }), (dismiss, "forum_setup_dismiss", "Dismiss")] {
                                    let resp = ui.interact(r, egui::Id::new(id), Sense::click()).on_hover_text(crate::i18n::tr(tip)).on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let c = if resp.hovered() { t.interactive_active } else { t.interactive_normal };
                                    let g = Rect::from_center_size(r.center() + vec2(4.0, 0.0), vec2(16.0, 16.0));
                                    if id == "forum_setup_dismiss" {
                                        super::paint_icon(ui.painter(), g, icon::CLOSE, c);
                                        setup_hide |= resp.clicked();
                                    } else {
                                        // Discord's minimise / maximise: arrows in or out of the corners.
                                        let s = Stroke::new(1.5_f32, c);
                                        let (a, b) = if folded { (g.shrink(2.0).left_bottom(), g.shrink(2.0).right_top()) } else { (g.center() + vec2(-1.5, 1.5), g.center() + vec2(1.5, -1.5)) };
                                        let (a2, b2) = if folded { (g.center() + vec2(-1.5, 1.5), g.center() + vec2(1.5, -1.5)) } else { (g.shrink(2.0).left_bottom(), g.shrink(2.0).right_top()) };
                                        ui.painter().line_segment([a2, a], s);
                                        ui.painter().line_segment([b2, b], s);
                                        let d = if folded { 4.0 } else { -4.0 };
                                        ui.painter().line_segment([a, a + vec2(d, 0.0)], s);
                                        ui.painter().line_segment([a, a + vec2(0.0, -d)], s);
                                        ui.painter().line_segment([b, b + vec2(-d, 0.0)], s);
                                        ui.painter().line_segment([b, b + vec2(0.0, d)], s);
                                        if resp.clicked() {
                                            self.forum.setup_folded = !folded;
                                        }
                                    }
                                }
                                if folded {
                                    return;
                                }
                                ui.add_space(8.0);
                                for (i, step) in steps.iter().enumerate() {
                                    ui.add_space(8.0);
                                    let w = ui.available_width();
                                    let text_w = w - 18.0 - 20.0 - 16.0 - 12.0 - 18.0 - 8.0;
                                    let about = ui.painter().layout(crate::i18n::tr(step.about).to_string(), FontId::proportional(14.0), t.text_normal, text_w);
                                    let h = 12.0 + 20.0 + 4.0 + about.size().y + if step.roles.is_empty() { 0.0 } else { 38.0 } + 12.0;
                                    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
                                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let p = ui.painter();
                                    p.rect_filled(r, 8.0, if resp.hovered() { t.bg_selected } else { t.page(t.bg_primary) });
                                    let c = pos2(r.left() + 28.0, r.top() + 32.0);
                                    if step.warn {
                                        p.circle_filled(c, 10.0, t.danger);
                                        p.text(c, Align2::CENTER_CENTER, "!", bold_font(14.0), Color32::WHITE);
                                    } else if step.done {
                                        p.circle_filled(c, 10.0, Color32::from_rgb(0, 128, 67));
                                        super::select::paint_tick(p, c, 16.0, Color32::WHITE);
                                    } else {
                                        p.circle_stroke(c, 10.5, Stroke::new(2.3_f32, t.interactive_normal));
                                    }
                                    let fade = if step.done { 0.5 } else { 1.0 };
                                    let x = r.left() + 18.0 + 20.0 + 16.0;
                                    let name_color = if step.done { t.text_normal } else { t.header_primary };
                                    p.text(pos2(x, r.top() + 22.0), Align2::LEFT_CENTER, crate::i18n::tr(step.name), medium(16.0), name_color.gamma_multiply(fade));
                                    p.galley(pos2(x, r.top() + 36.0), about.clone(), t.text_normal.gamma_multiply(fade));
                                    if !step.roles.is_empty() {
                                        let mut rx = x;
                                        let y = r.top() + 36.0 + about.size().y + 8.0;
                                        for (name, color) in &step.roles {
                                            let g = p.layout_no_wrap(name.clone(), medium(14.0), t.text_normal);
                                            let pill = Rect::from_min_size(pos2(rx, y), vec2(6.0 + 8.0 + 4.0 + g.size().x + 6.0, 30.0));
                                            p.rect(pill, 4.0, t.page(t.bg_secondary), Stroke::new(1.0_f32, t.border_subtle));
                                            let dot = if *color == 0 { Color32::from_rgb(196, 201, 206) } else { Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, *color as u8) };
                                            p.circle_filled(pos2(pill.left() + 10.0, pill.center().y), 4.0, dot);
                                            p.galley(pos2(pill.left() + 18.0, pill.center().y - g.size().y / 2.0), g, t.text_normal);
                                            rx = pill.right() + 4.0;
                                        }
                                    }
                                    super::paint_icon(p, Rect::from_center_size(pos2(r.right() - 24.0, r.top() + 28.0), vec2(12.0, 12.0)), icon::CHEVRON_SMALL_RIGHT, t.text_normal);
                                    if resp.clicked() {
                                        setup_go = Some(steps[i].go);
                                    }
                                }
                            });
                        ui.add_space(12.0);
                    } else {
                        ui.add_space(16.0);
                    }

                    // ---- the posts ----
                    // Active posts first: the ones Discord listed, and any the
                    // gateway has told RustCord of since (a post made just now).
                    let by_creation = self.forum.by_creation;
                    let tags = &self.forum.tags;
                    let wanted = |c: &Channel| {
                        tags.is_empty()
                            || if self.forum.match_all { tags.iter().all(|g| c.applied_tags.contains(g)) } else { c.applied_tags.iter().any(|g| tags.contains(g)) }
                    };
                    let mut posts: Vec<&Channel> = self
                        .store
                        .channels
                        .values()
                        .filter(|c| c.parent_id == Some(ch) && !c.archived() && channel_kind::is_thread(c.kind))
                        .filter(|c| (self.forum.active_loaded || self.forum.active.contains(&c.id)) && wanted(c))
                        .collect();
                    posts.sort_by_key(|c| std::cmp::Reverse(if by_creation { c.id } else { c.last_message_id.unwrap_or(c.id).max(c.id) }));
                    // Keep newly closed posts reachable while the archived pages are open.
                    posts.extend(self.forum.active.iter().filter_map(|id| self.store.channels.get(id))
                        .filter(|c| c.archived() && wanted(c) && !self.forum.posts.contains(&c.id)));
                    posts.extend(self.forum.posts.iter().filter_map(|id| self.store.channels.get(id)).filter(|c| c.archived() && wanted(c)));
                    // Searching: what Discord found instead, in its order.
                    let searching = self.forum.search.is_some();
                    let found = self.forum.search.as_ref().and_then(|s| s.1.as_ref());
                    if searching {
                        posts = found.into_iter().flatten().filter_map(|id| self.store.channels.get(id)).collect();
                    }
                    // Pinned posts lead, as in Discord.
                    posts.sort_by_key(|p| p.flags & Channel::FLAG_PINNED == 0);
                    let shown = posts.len();
                    let thumb_px = if gallery { 600 } else { 144 };
                    if gallery {
                        let (cols, w) = grid_columns(ui.available_width());
                        for row in posts.chunks(cols) {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing = vec2(GRID_GAP, 0.0);
                                for post in row {
                                    let title = Store::channel_label(post);
                                    let resp = grid_card(ui, &t, &self.forum_card(channel, post, &title, by_creation, thumb_px), w);
                                    if resp.secondary_clicked() {
                                        thread_menu = Some((post.id, resp.interact_pointer_pos().unwrap_or(resp.rect.center())));
                                    }
                                    if resp.clicked() {
                                        open = Some(post.id);
                                    }
                                }
                            });
                            ui.add_space(GRID_GAP);
                        }
                    } else {
                        for post in posts {
                            let title = Store::channel_label(post);
                            let resp = post_card(ui, &t, &self.forum_card(channel, post, &title, by_creation, thumb_px));
                            if resp.secondary_clicked() {
                                thread_menu = Some((post.id, resp.interact_pointer_pos().unwrap_or(resp.rect.center())));
                            }
                            if resp.clicked() {
                                open = Some(post.id);
                            }
                            ui.add_space(16.0);
                        }
                    }

                    // ---- what's below the last post ----
                    let note = |ui: &mut Ui, text: &str| {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| ui.label(RichText::new(text).size(16.0).color(t.text_muted)));
                        ui.add_space(24.0);
                    };
                    if searching {
                        if found.is_none() {
                            // Stand-in posts until the results arrive.
                            super::chat_placeholder::post_cards(ui, channel.id.0 ^ 2, 2, t.text_normal, t.border_subtle);
                        } else if shown == 0 {
                            note(ui, crate::i18n::tr("No posts match."));
                        }
                    } else if let Some(e) = &self.forum.error {
                        note(ui, &crate::i18n::trf("Couldn't load the posts: {e}", &[("e", &e)]));
                        ui.vertical_centered(|ui| {
                            if ui.link(crate::i18n::tr("Try again")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                reload = true;
                            }
                        });
                    } else if !self.forum.loaded || (shown == 0 && !self.forum.active_loaded) {
                        // Stand-in posts until the first page arrives.
                        super::chat_placeholder::post_cards(ui, channel.id.0, 4, t.text_normal, t.border_subtle);
                    } else if shown == 0 && !self.forum.has_more {
                        note(ui, crate::i18n::tr(if self.forum.tags.is_empty() { "There are no posts here yet." } else { "No posts match." }));
                    } else if self.forum.has_more {
                        // Stand-in posts at the end: reaching them brings the next page.
                        let top = ui.cursor().top();
                        super::chat_placeholder::post_cards(ui, channel.id.0 ^ 1, 2, t.text_normal, t.border_subtle);
                        let r = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
                        more = ui.is_rect_visible(r) && self.forum.tag.is_none();
                    }
                });
            });
        });

        // (A click on a button while its menu is open closes it.)
        let ctx = ui.ctx().clone();
        let (view_open, tags_open) = (self.forum.view_menu.is_some(), self.forum.tag_menu.is_some());
        let mut change = self.forum_view_menu(&ctx, &t, channel);
        change = change.or(self.forum_tag_menu(&ctx, &t, channel));
        if let Some(at) = view_at {
            self.forum.view_menu = if view_open { None } else { Some((at, ctx.cumulative_pass_nr())) };
            self.forum.tag_menu = None;
        }
        if let Some(at) = tags_at {
            self.forum.tag_menu = if tags_open { None } else { Some((at, ctx.cumulative_pass_nr())) };
            self.forum.view_menu = None;
        }
        match change {
            Some(ViewChange::View(v)) => {
                let key = ch.to_string();
                if v == ForumView::default() {
                    self.prefs.forum_views.remove(&key);
                } else {
                    self.prefs.forum_views.insert(key, v);
                }
                self.save_prefs();
            }
            Some(ViewChange::ToggleTag(id)) => toggle_tag = Some(id),
            Some(ViewChange::ClearTags) if !self.forum.tags.is_empty() => {
                self.forum.tags.clear();
                self.forum.search = None;
                reload = true;
            }
            Some(ViewChange::ClearTags) => {}
            None => {}
        }
        // A new sort or tag matching asks Discord again.
        let (by_creation, _, match_all) = self.forum_view(channel);
        if by_creation != self.forum.by_creation || match_all != self.forum.match_all {
            self.forum.by_creation = by_creation;
            self.forum.match_all = match_all;
            self.forum.search = None;
            reload = true;
        }
        if let Some(id) = toggle_tag {
            let tags = &mut self.forum.tags;
            match tags.iter().position(|i| *i == id) {
                Some(i) => {
                    tags.remove(i);
                }
                None => tags.push(id),
            }
            self.forum.search = None;
            reload = true;
        }
        if cancel {
            self.forum.draft = None;
            self.forum.query.clear();
        }
        if submit {
            if let Some(d) = &self.forum.draft {
                let body = json!({
                    "name": self.forum.query.trim(),
                    "auto_archive_duration": channel.default_auto_archive_duration.unwrap_or(4320),
                    "applied_tags": d.tags.iter().map(|i| i.to_string()).collect::<Vec<_>>(),
                    "message": { "content": d.message.trim() },
                });
                self.api("forum:create", reqwest::Method::POST, format!("/channels/{ch}/threads"), Some(body));
            }
        }
        if setup_hide {
            self.forum_setup_hide(ch);
        }
        match setup_go {
            Some(SetupGo::Settings(step)) => self.open_forum_setup(ch, step),
            Some(SetupGo::Post) => ctx.memory_mut(|m| m.request_focus(title_id)),
            None => {}
        }
        if reload {
            self.forum.loaded = false;
            self.forum.error = None;
            self.forum.active.clear();
            self.forum.posts.clear();
            self.forum_load(ch, 0);
        } else if more {
            self.forum_load(ch, self.forum.posts.len());
        }
        if let Some((id, at)) = thread_menu {
            self.open_channel_menu(id, at);
        }
        if let Some(id) = open {
            self.select_channel(Some(id));
        }
    }

    /// The Sort & View menu: Sort by, View as (forums), Tag Matching (when
    /// the forum has tags) and Reset to default, as Discord lays it out.
    fn forum_view_menu(&mut self, ctx: &egui::Context, t: &Theme, ch: &Channel) -> Option<ViewChange> {
        let (at, opened) = self.forum.view_menu?;
        let (by_creation, gallery, match_all) = self.forum_view(ch);
        let mut v = self.prefs.forum_views.get(&ch.id.to_string()).copied().unwrap_or_default();
        let mut changed = false;
        let mut reset = false;
        let forum = ch.kind == channel_kind::GUILD_FORUM;
        let area = egui::Area::new(egui::Id::new("forum_sort")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ctx, |ui| {
            super::voice_menu::menu_frame(t).stroke(Stroke::new(1.0_f32, t.border_subtle)).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let w = 162.0;
                ui.set_width(w);
                let label = |ui: &mut Ui, text: &str| {
                    let (r, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
                    ui.painter().text(pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr(text), medium(14.0), t.text_muted);
                };
                let radio = |ui: &mut Ui, text: &str, on: bool| -> bool {
                    let (r, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(r, 4.0, overlay(0.08));
                    }
                    ui.painter().text(pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr(text), medium(14.0), t.header_primary);
                    paint_radio(ui.painter(), pos2(r.right() - 18.0, r.center().y), on, t);
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                };
                label(ui, "Sort by");
                for (text, value) in [("Recently Active", false), ("Date Posted", true)] {
                    if radio(ui, text, by_creation == value) && by_creation != value {
                        v.by_creation = Some(value);
                        changed = true;
                    }
                }
                super::ctx_separator(ui, t);
                if forum {
                    label(ui, "View as");
                    for (text, value) in [("List", false), ("Gallery", true)] {
                        if radio(ui, text, gallery == value) && gallery != value {
                            v.gallery = Some(value);
                            changed = true;
                        }
                    }
                    super::ctx_separator(ui, t);
                }
                if !ch.available_tags.is_empty() {
                    label(ui, "Tag Matching");
                    for (text, value) in [("Match Some", false), ("Match All", true)] {
                        if radio(ui, text, match_all == value) && match_all != value {
                            v.match_all = Some(value);
                            changed = true;
                        }
                    }
                    super::ctx_separator(ui, t);
                }
                let (r, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 4.0, overlay(0.08));
                }
                ui.painter().text(pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Reset to default"), medium(14.0), t.header_primary);
                reset = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            });
        });
        let outside = area.response.clicked_elsewhere() && ctx.cumulative_pass_nr() > opened + 1;
        if changed || reset || outside || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.forum.view_menu = None;
        }
        if reset {
            Some(ViewChange::View(ForumView::default()))
        } else if changed {
            Some(ViewChange::View(v))
        } else {
            None
        }
    }

    /// The "All" button's popout: every tag to pick, how many are picked,
    /// and Clear all.
    fn forum_tag_menu(&mut self, ctx: &egui::Context, t: &Theme, ch: &Channel) -> Option<ViewChange> {
        let (at, opened) = self.forum.tag_menu?;
        let mut change = None;
        let w = 370.0;
        let area = egui::Area::new(egui::Id::new("forum_tags"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(at.x - w, at.y))
            .constrain(true)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(t.bg_floating)
                    .rounding(12.0)
                    .stroke(Stroke::new(1.0_f32, t.border_subtle))
                    .shadow(egui::epaint::Shadow { offset: vec2(0.0, 4.0), blur: 8.0, spread: 0.0, color: Color32::from_black_alpha(41) })
                    .inner_margin(Margin::same(16.0))
                    .show(ui, |ui| {
                        let inner = w - 34.0;
                        ui.set_width(inner);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        let (head, _) = ui.allocate_exact_size(vec2(inner, 28.0), Sense::hover());
                        let r = ui.painter().text(pos2(head.left() + 8.0, head.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Select Tags"), bold_font(16.0), t.interactive_normal);
                        count_badge(ui.painter(), pos2(r.right() + 8.0 + 10.0, head.center().y), self.forum.tags.len(), t.accent);
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                            for tag in &ch.available_tags {
                                let emoji = tag_emoji(tag);
                                if pill(ui, t, &tag.name, emoji.as_deref(), self.forum.tags.contains(&tag.id), 40.0, Sense::click()).clicked() {
                                    change = Some(ViewChange::ToggleTag(tag.id));
                                }
                            }
                        });
                        ui.add_space(16.0);
                        let y = ui.cursor().top() + 0.5;
                        ui.painter().hline(head.left() + 4.0..=head.right() - 4.0, y, Stroke::new(1.0_f32, t.border_subtle));
                        ui.add_space(9.0);
                        let g = ui.painter().layout_no_wrap(crate::i18n::tr("Clear all").into(), medium(16.0), t.text_link);
                        let (r, resp) = ui.allocate_exact_size(g.size(), Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.hovered() {
                            ui.painter().hline(r.x_range(), r.bottom() - 1.0, Stroke::new(1.0_f32, t.text_link));
                        }
                        ui.painter().galley(r.min, g, t.text_link);
                        if resp.clicked() {
                            change = Some(ViewChange::ClearTags);
                        }
                    });
            });
        let outside = area.response.clicked_elsewhere() && ctx.cumulative_pass_nr() > opened + 1;
        if outside || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.forum.tag_menu = None;
        }
        change
    }
}

