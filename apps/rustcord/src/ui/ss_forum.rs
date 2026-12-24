//! Channel Settings → Overview for forum and media channels, as Discord
//! lays it out (read 2026-12-07): Post Guidelines with its formatting bar,
//! Tags (each saved at once from its own dialog) and "Require people to
//! select tags when posting", the Default Reaction beside a preview post,
//! Slowmode for posts and for the messages in them, Default Layout, Sort
//! Order, Tag Matching, Content Visibility and Hide After Inactivity. All
//! but the tags go through the page's save bar.
//!
//! Content Visibility and Hide After Inactivity are shared with text
//! channels' Overview.

use super::*;
use crate::features::{EmojiSlot, PickedEmoji, PickerTarget};
use discord::model::{Channel, ForumTag};

/// "Hide After Inactivity", in minutes.
pub(in crate::ui) const ARCHIVE_CHOICES: &[(u32, &str)] = &[(60, "1 Hour"), (1440, "24 Hours"), (4320, "3 Days"), (10080, "1 Week")];

/// Tags a forum may have.
const MAX_TAGS: usize = 20;

/// The post guidelines' box.
const GUIDELINES_ID: &str = "ss_channel_topic";

/// An emoji as forums store one: a server emoji's id, or a Unicode emoji.
pub(super) type ForumEmoji = (Option<Id>, Option<String>);

/// The Create / Edit Tag dialog's form.
#[derive(Clone)]
pub(super) struct TagForm {
    /// None: a new tag.
    pub id: Option<Id>,
    pub name: String,
    pub emoji: Option<ForumEmoji>,
    pub moderated: bool,
}

impl TagForm {
    pub(super) fn new() -> Self {
        Self { id: None, name: String::new(), emoji: None, moderated: false }
    }

    fn of(tag: &ForumTag) -> Self {
        Self { id: Some(tag.id), name: tag.name.clone(), emoji: tag_emoji(tag), moderated: tag.moderated }
    }
}

fn tag_emoji(tag: &ForumTag) -> Option<ForumEmoji> {
    Some((tag.emoji_id, tag.emoji_name.clone().filter(|n| !n.is_empty()))).filter(|e| e.0.is_some() || e.1.is_some())
}

/// The picture of a forum emoji.
fn emoji_url(e: &ForumEmoji) -> Option<String> {
    match e {
        (Some(id), _) => Some(super::super::emoji_img(*id, false, 48)),
        (None, Some(name)) => Some(crate::emoji::twemoji_url(name)),
        _ => None,
    }
}

fn picked(p: PickedEmoji) -> ForumEmoji {
    match p {
        PickedEmoji::Unicode(e) => (None, Some(crate::emoji::qualified(&e).into_owned())),
        PickedEmoji::Custom { id, .. } => (Some(id), None),
    }
}

/// The text the emoji goes into the guidelines as.
fn picked_text(p: &PickedEmoji) -> String {
    match p {
        PickedEmoji::Unicode(e) => e.clone(),
        PickedEmoji::Custom { id, name, animated } => format!("<{}:{name}:{id}>", if *animated { "a" } else { "" }),
    }
}

/// A forum's tag as a pill (Discord's 32 px pill in its settings).
fn tag_pill(ui: &mut Ui, t: &Theme, tag: &ForumTag) -> Response {
    let font = bold_font(14.0);
    let text = ui.painter().layout_no_wrap(tag.name.clone(), font, t.header_primary);
    let emoji = tag_emoji(tag).as_ref().and_then(emoji_url);
    let lead = if emoji.is_some() { 20.0 } else { 0.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(24.0 + lead + text.size().x, 32.0), Sense::click());
    let fill = overlay(if resp.hovered() { 0.2 } else { 0.12 });
    ui.painter().rect(r, 16.0, fill, Stroke::new(1.0_f32, t.border_subtle));
    if let Some(url) = emoji {
        egui::Image::new(url).paint_at(ui, Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(16.0, 16.0)));
    }
    ui.painter().galley(pos2(r.left() + 12.0 + lead, r.center().y - text.size().y / 2.0), text, t.header_primary);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Discord's checkbox: a 20 px box (18 in dialogs), ticked on the accent.
fn checkbox(ui: &mut Ui, t: &Theme, on: &mut bool, label: &str, size: f32, enabled: bool) -> bool {
    let font = FontId::proportional(16.0);
    let color = if enabled { t.header_primary } else { t.text_muted };
    let text = ui.painter().layout_no_wrap(crate::i18n::tr(label).to_string(), font, color);
    let (r, resp) = ui.allocate_exact_size(vec2(size + 12.0 + text.size().x, size.max(text.size().y)), if enabled { Sense::click() } else { Sense::hover() });
    let fade = if enabled { 1.0 } else { 0.5 };
    let b = Rect::from_min_size(pos2(r.left(), r.center().y - size / 2.0), vec2(size, size));
    if *on {
        ui.painter().rect_filled(b, 4.0, t.accent.gamma_multiply(fade));
        super::super::select::paint_tick(ui.painter(), b.center(), size * 0.8, Color32::WHITE.gamma_multiply(fade));
    } else {
        ui.painter().rect(b, 4.0, Color32::from_black_alpha(20), Stroke::new(1.0_f32, overlay(0.64).gamma_multiply(fade)));
    }
    ui.painter().galley(pos2(b.right() + 12.0, r.center().y - text.size().y / 2.0), text, color);
    let clicked = enabled && resp.clicked();
    if clicked {
        *on = !*on;
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    clicked
}

/// One of Content Visibility's choices: Discord's radio, a label and its
/// description beneath.
fn vis_radio(ui: &mut Ui, t: &Theme, label: &str, desc: &str, on: bool) -> bool {
    let w = ui.available_width();
    let desc_g = ui.painter().layout(crate::i18n::tr(desc).to_string(), FontId::proportional(14.0), t.text_muted, w - 32.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 25.0 + desc_g.size().y), Sense::click());
    let c = pos2(r.left() + 10.0, r.top() + 11.0);
    if on {
        ui.painter().circle_filled(c, 10.0, t.accent);
        ui.painter().circle_filled(c, 4.0, Color32::WHITE);
    } else {
        ui.painter().circle(c, 9.0, Color32::from_black_alpha(20), Stroke::new(1.5_f32, overlay(if resp.hovered() { 0.9 } else { 0.64 })));
    }
    ui.painter().text(pos2(r.left() + 32.0, c.y), Align2::LEFT_CENTER, crate::i18n::tr(label), FontId::proportional(16.0), t.header_primary);
    ui.painter().galley(pos2(r.left() + 32.0, r.top() + 25.0), desc_g, t.text_muted);
    ui.add_space(16.0);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A labelled dropdown over `choices`; `other` names a value not among them.
pub(in crate::ui) fn choice<V: PartialEq + Copy>(ui: &mut Ui, salt: &str, value: &mut V, choices: &[(V, &str)], other: impl Fn(V) -> String) {
    let shown = choices.iter().find(|(v, _)| v == value).map_or_else(|| other(*value), |(_, l)| crate::i18n::tr(l).to_string());
    crate::ui::select::Select::from_id_salt(salt).width(ui.available_width()).height(320.0).selected_text(shown).show_ui(ui, |ui| {
        for (v, l) in choices {
            crate::ui::select::option_value(ui, value, *v, crate::i18n::tr(l));
        }
    });
}

/// A smaller heading inside a section ("Posts", "Messages").
fn sub_label(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(RichText::new(crate::i18n::tr(text)).size(16.0).color(t.header_primary));
    ui.add_space(8.0);
}

fn small_help(ui: &mut Ui, t: &Theme, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(crate::i18n::tr(text)).size(12.0).color(t.text_muted));
}

/// Puts `insert` at the guidelines' caret.
fn insert_at_caret(ctx: &egui::Context, text: &mut String, insert: &str, limit: usize) {
    if text.chars().count() + insert.chars().count() > limit {
        return;
    }
    let id = egui::Id::new(GUIDELINES_ID);
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let len = text.chars().count();
    let at = state.cursor.char_range().map_or(len, |r| r.primary.index.max(r.secondary.index).min(len));
    let byte = text.char_indices().nth(at).map_or(text.len(), |(b, _)| b);
    text.insert_str(byte, insert);
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at + insert.chars().count()))));
    state.store(ctx, id);
}

/// Discord's Default Reaction preview: a post card in outline with the
/// reaction on it.
fn reaction_preview(ui: &mut Ui, t: &Theme, emoji: Option<&ForumEmoji>, w: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, 133.0), Sense::hover());
    let p = ui.painter();
    p.rect_stroke(r, 12.0, Stroke::new(1.0_f32, t.border_subtle));
    let bar = overlay(0.12);
    let line = |x: f32, y: f32, len: f32| p.rect_filled(Rect::from_min_size(pos2(r.left() + x, r.top() + y), vec2(len, 8.0)), 4.0, bar);
    let text_w = w - 13.0 - 65.0 - 26.0;
    line(13.0, 13.0, text_w.min(257.0));
    line(13.0, 30.0, (text_w * 0.8).min(205.0));
    line(13.0, 54.0, 128.0f32.min(text_w));
    line(13.0, 70.0, 154.0f32.min(text_w));
    p.rect_filled(Rect::from_min_size(pos2(r.right() - 13.0 - 65.0, r.top() + 13.0), vec2(65.0, 65.0)), 8.0, bar);
    let chip = Rect::from_min_size(pos2(r.left() + 13.0, r.top() + 94.0), vec2(45.0, 26.0));
    p.rect_filled(chip, 8.0, t.bg_secondary);
    match emoji.and_then(emoji_url) {
        Some(url) => egui::Image::new(url).paint_at(ui, Rect::from_min_size(pos2(chip.left() + 6.0, chip.center().y - 8.0), vec2(16.0, 16.0))),
        None => super::super::paint_icon(p, Rect::from_min_size(pos2(chip.left() + 6.0, chip.center().y - 8.0), vec2(16.0, 16.0)), icon::EMOJI, t.text_muted),
    }
    p.text(pos2(chip.left() + 27.0, chip.center().y), Align2::LEFT_CENTER, "17", bold_font(14.0), t.text_muted);
    let y = chip.center().y - 4.0;
    p.rect_filled(Rect::from_min_size(pos2(chip.right() + 8.0, y), vec2(24.0, 8.0)), 4.0, bar);
    p.circle_filled(pos2(chip.right() + 42.0, chip.center().y), 2.0, bar);
    p.rect_filled(Rect::from_min_size(pos2(chip.right() + 53.0, y), vec2(24.0, 8.0)), 4.0, bar);
}

/// The Default Layout's picture: two posts as a list, or two gallery cards.
fn layout_picture(ui: &mut Ui, t: &Theme, gallery: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(272.0, 143.0), Sense::hover());
    let p = ui.painter();
    let fill = overlay(0.12);
    let edge = Stroke::new(1.0_f32, overlay(0.3));
    let bar = |x: f32, y: f32, w: f32| p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(w, 8.0)), 4.0, overlay(0.24));
    if gallery {
        for i in 0..2 {
            let card = Rect::from_min_size(pos2(r.left() + i as f32 * 142.0, r.top()), vec2(130.0, 143.0));
            p.rect_stroke(card, 12.0, edge);
            let media = Rect::from_min_max(card.min, pos2(card.right(), card.top() + 83.0));
            p.rect_filled(media, egui::Rounding { nw: 12.0, ne: 12.0, sw: 0.0, se: 0.0 }, fill);
            super::super::paint_icon(p, Rect::from_center_size(media.center(), vec2(24.0, 24.0)), icon::FILE, t.text_muted);
            bar(card.left() + 12.0, card.top() + 99.0, 106.0);
            bar(card.left() + 12.0, card.top() + 123.0, 32.0);
            bar(card.left() + 64.0, card.top() + 123.0, 54.0);
        }
    } else {
        for i in 0..2 {
            let card = Rect::from_min_size(pos2(r.left(), r.top() + i as f32 * 76.0), vec2(272.0, 67.0));
            p.rect_stroke(card, 12.0, edge);
            bar(card.left() + 12.0, card.top() + 14.0, 150.0);
            bar(card.left() + 12.0, card.top() + 30.0, 110.0);
            bar(card.left() + 12.0, card.top() + 47.0, 32.0);
            bar(card.left() + 54.0, card.top() + 47.0, 54.0);
            p.rect_filled(Rect::from_min_size(pos2(card.right() - 12.0 - 43.0, card.top() + 12.0), vec2(43.0, 43.0)), 8.0, fill);
        }
    }
}

impl RustCord {
    /// A forum's (or media channel's) Overview below the name.
    pub(super) fn ss_forum_overview(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, ch: &Channel) {
        let c = ch.id;
        let ctx = ui.ctx().clone();
        let forum = ch.kind == channel_kind::GUILD_FORUM;
        let mut open_tag = None;
        let Some(edit) = st.chan.as_mut() else { return };
        let d = &mut edit.cur;
        let w = ui.available_width();

        // ---- Post Guidelines, with Discord's formatting bar ----
        section(ui, t, "POST GUIDELINES");
        let limit = 4096;
        let bar = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover()).0;
        ui.painter().rect_filled(bar, egui::Rounding { nw: 8.0, ne: 8.0, sw: 0.0, se: 0.0 }, overlay(0.2));
        let mut x = bar.left();
        for (i, f) in crate::ui::format_bar::ALL.into_iter().enumerate() {
            if i == 4 {
                // The gap between the text styles and the blocks.
                ui.painter().vline(x + 7.0, bar.center().y - 8.0..=bar.center().y + 8.0, Stroke::new(1.0_f32, overlay(0.3)));
                x += 14.0;
            }
            let r = Rect::from_min_size(pos2(x, bar.top()), vec2(32.0, 32.0));
            let resp = ui.interact(r, egui::Id::new(("ss_fmt", i)), Sense::click()).on_hover_text(crate::i18n::tr(f.tip())).on_hover_cursor(CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(r.shrink(2.0), 4.0, overlay(0.16));
            }
            super::super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(20.0, 20.0)), f.glyph(), if resp.hovered() { t.header_primary } else { t.interactive_normal });
            if resp.clicked() {
                crate::ui::format_bar::apply(&ctx, egui::Id::new(GUIDELINES_ID), &mut d.topic, f, limit);
            }
            x += 32.0;
        }
        let er = Rect::from_min_size(pos2(bar.right() - 32.0, bar.top()), vec2(32.0, 32.0));
        let eresp = ui.interact(er, egui::Id::new("ss_fmt_emoji"), Sense::click()).on_hover_text("Add Emoji").on_hover_cursor(CursorIcon::PointingHand);
        super::super::paint_icon(ui.painter(), Rect::from_center_size(er.center(), vec2(20.0, 20.0)), icon::EMOJI, if eresp.hovered() { t.header_primary } else { t.interactive_normal });
        if eresp.clicked() {
            let at = er.right_bottom() + vec2(8.0, 0.0);
            acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.open_emoji_picker(PickerTarget::Settings { channel: c, slot: EmojiSlot::Guidelines }, at))));
        }
        let field = Frame::none()
            .fill(crate::ui::select::field_fill(t))
            .rounding(egui::Rounding { nw: 0.0, ne: 0.0, sw: 8.0, se: 8.0 })
            .stroke(Stroke::new(1.0_f32, overlay(0.2)))
            .inner_margin(Margin { left: 16.0, right: 16.0, top: 12.0, bottom: 30.0 })
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut d.topic)
                        .id(egui::Id::new(GUIDELINES_ID))
                        .frame(false)
                        .hint_text(RichText::new(crate::i18n::tr("Let everyone know how to use this channel!")).color(t.text_muted))
                        .char_limit(limit)
                        .desired_rows(6)
                        .desired_width(w - 32.0)
                        .font(FontId::proportional(16.0))
                        .text_color(t.text_normal),
                )
            });
        let left = limit.saturating_sub(d.topic.chars().count());
        let fr = field.response.rect;
        ui.painter().text(fr.right_bottom() + vec2(-16.0, -14.0), Align2::RIGHT_CENTER, left.to_string(), bold_font(14.0), t.text_normal);

        // ---- Tags ----
        divider(ui, t);
        section(ui, t, "TAGS");
        help(ui, t, "Help people organize their posts into subcategories by creating a tag.");
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for tag in &ch.available_tags {
                if tag_pill(ui, t, tag).clicked() {
                    open_tag = Some(TagForm::of(tag));
                }
            }
            if ch.available_tags.len() < MAX_TAGS {
                let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                let resp = resp.on_hover_text(crate::i18n::tr("Create Tag")).on_hover_cursor(CursorIcon::PointingHand);
                let fill = if resp.hovered() { darken(t.accent, 0.82) } else { t.accent };
                ui.painter().circle_filled(r.center(), 15.0, fill);
                super::super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(20.0, 20.0)), icon::ADD, Color32::WHITE);
                if resp.clicked() {
                    open_tag = Some(TagForm::new());
                }
            }
        });
        ui.add_space(20.0);
        // (Discord greys it out until there's a tag anyone may use.)
        let usable = ch.available_tags.iter().any(|g| !g.moderated);
        let mut require = d.flags & Channel::FLAG_REQUIRE_TAG != 0;
        if checkbox(ui, t, &mut require, "Require people to select tags when posting", 20.0, usable) {
            d.flags ^= Channel::FLAG_REQUIRE_TAG;
        }

        // ---- Default Reaction ----
        divider(ui, t);
        section(ui, t, "DEFAULT REACTION");
        help(ui, t, "Pick a default emoji that your members will use to react to a post from this channel.");
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            // (Only the gaps below: egui's own would widen the page.)
            ui.spacing_mut().item_spacing.x = 0.0;
            let preview_w = 364.0f32.min(w * 0.55);
            ui.vertical(|ui| {
                ui.set_width(w - preview_w - 16.0);
                ui.horizontal(|ui| {
                    let r = btn(ui, t, Btn::Primary, "Select emoji", true);
                    if r.clicked() {
                        let at = r.rect.right_top() + vec2(8.0, -120.0);
                        acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.open_emoji_picker(PickerTarget::Settings { channel: c, slot: EmojiSlot::Reaction }, at))));
                    }
                    if d.reaction.is_some() {
                        ui.add_space(8.0);
                        if link(ui, "Remove", t.danger).clicked() {
                            d.reaction = None;
                        }
                    }
                });
            });
            ui.add_space(16.0);
            reaction_preview(ui, t, d.reaction.as_ref(), preview_w);
        });

        // ---- Slowmode: posts, and messages in them ----
        divider(ui, t);
        section(ui, t, "SLOWMODE");
        sub_label(ui, t, "Posts");
        choice(ui, "ss_post_slowmode", &mut d.slowmode, SLOWMODE, slowmode_label);
        small_help(ui, t, "Members will be restricted to creating one post per this interval, unless they have the Bypass Slowmode permission.");
        ui.add_space(20.0);
        sub_label(ui, t, "Messages");
        choice(ui, "ss_message_slowmode", &mut d.post_slowmode, SLOWMODE, slowmode_label);
        small_help(ui, t, "Members will be limited to one message per this interval for any new posts, unless they have the Bypass Slowmode permission.");

        // ---- Default Layout (forums; media channels are always a gallery) ----
        divider(ui, t);
        if forum {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.vertical(|ui| {
                    ui.set_width((w - 272.0 - 24.0).max(200.0));
                    section(ui, t, "DEFAULT LAYOUT");
                    help(ui, t, "Set the default layout view to a media-focused gallery or a text-focused list. Members will still be able to toggle between these options.");
                    ui.add_space(8.0);
                    // (Not set yet: Discord shows it as a list.)
                    let mut layout = if d.layout == 2 { 2 } else { 1 };
                    let before = layout;
                    choice(ui, "ss_forum_layout", &mut layout, &[(1u8, "List View"), (2, "Gallery View")], |_| String::new());
                    if layout != before {
                        d.layout = layout;
                    }
                });
                ui.add_space(24.0);
                layout_picture(ui, t, d.layout == 2);
            });
            divider(ui, t);
        }

        // ---- Sort Order, Tag Matching ----
        section(ui, t, "SORT ORDER");
        help(ui, t, "Set the default sort order for new posts. Members will still be able to toggle between these options.");
        ui.add_space(8.0);
        choice(ui, "ss_forum_sort", &mut d.sort, &[(0u8, "Recent Activity"), (1, "Creation Time")], |_| "Recent Activity".into());
        ui.add_space(24.0);
        section(ui, t, "TAG MATCHING");
        help(ui, t, "Set the default tag matching behaviour. Members will still be able to toggle between these options.");
        ui.add_space(8.0);
        let mut all = d.tag_matching == "match_all";
        choice(ui, "ss_forum_tag_matching", &mut all, &[(false, "Match Some"), (true, "Match All")], |_| String::new());
        let matching = if all { "match_all" } else { "match_some" };
        if d.tag_matching != matching {
            d.tag_matching = matching.into();
        }
        ui.add_space(24.0);

        let tag = st.chan.as_mut().map(|e| &mut e.cur);
        if let Some(d) = tag {
            content_visibility(ui, t, d);
            ui.add_space(8.0);
            hide_after(ui, t, d, true);
        }
        if open_tag.is_some() {
            st.modal = open_tag.map(Modal::ForumTag);
        }
    }

    // ---- the tag dialog ----

    /// Discord's Create Tag / Edit Tag dialog: the name with its emoji,
    /// "Only allow moderators to apply tag", and Remove / Cancel / Save.
    pub(super) fn ss_tag_modal(&self, ctx: &egui::Context, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>) {
        let Target::Channel(c) = st.target else { return };
        let busy = st.busy(|p| matches!(p, Pending::ForumTag { .. }));
        let screen = ctx.screen_rect();
        let mut close = false;
        egui::Area::new(egui::Id::new("ss_modal_dim")).order(Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(170));
            // A click that only closed the emoji picker leaves the dialog open.
            let picker_shut = ctx.data(|d| d.get_temp::<u64>(super::super::popups::dismissed_id())) == Some(ctx.cumulative_pass_nr());
            close |= resp.clicked() && !picker_shut;
        });
        let Some(Modal::ForumTag(form)) = st.modal.as_mut() else { return };
        egui::Area::new(egui::Id::new("ss_modal")).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.ctx().move_to_top(ui.layer_id());
            Frame::none()
                .fill(t.surface_high)
                .rounding(12.0)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .shadow(crate::style::POPOUT_SHADOW)
                .inner_margin(Margin { left: 22.0, right: 22.0, top: 22.0, bottom: 22.0 })
                .show(ui, |ui| {
                    let w = 387.0;
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    // Title and ×.
                    let (row, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
                    let heading = if form.id.is_some() { "Edit Tag" } else { "Create Tag" };
                    ui.painter().text(row.left_center(), Align2::LEFT_CENTER, crate::i18n::tr(heading), bold_font(20.0), t.header_primary);
                    let x = Rect::from_center_size(pos2(row.right() - 4.0, row.center().y - 1.0), vec2(36.0, 36.0));
                    let xr = ui.interact(x, egui::Id::new("ss_tag_close"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                    if xr.hovered() {
                        ui.painter().rect_filled(x, 8.0, overlay(0.12));
                    }
                    super::super::paint_icon(ui.painter(), Rect::from_center_size(x.center(), vec2(18.0, 18.0)), icon::CLOSE, if xr.hovered() { t.header_primary } else { t.interactive_normal });
                    close |= xr.clicked();
                    ui.add_space(7.0);
                    ui.add(Label::new(
                        RichText::new(crate::i18n::tr("Create a tag to help people organize their posts into subcategories. Maximum 20 characters.")).size(16.0).color(t.text_muted),
                    ));
                    ui.add_space(21.0);

                    // The name, the emoji button on its left and a clear button on its right.
                    let (field, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
                    let name_id = egui::Id::new("ss_tag_name");
                    let focused = ui.memory(|m| m.has_focus(name_id));
                    ui.painter().rect_filled(field, 8.0, crate::ui::select::field_fill(t));
                    if focused {
                        ui.painter().rect_stroke(field.shrink(1.0), 7.0, Stroke::new(2.0_f32, t.accent));
                    } else {
                        ui.painter().rect_stroke(field.shrink(0.5), 8.0, Stroke::new(1.0_f32, overlay(0.24)));
                    }
                    let eb = Rect::from_min_size(field.min + vec2(5.0, 4.5), vec2(27.0, 27.0));
                    let er = ui.interact(eb, egui::Id::new("ss_tag_emoji"), Sense::click()).on_hover_text("Select emoji").on_hover_cursor(CursorIcon::PointingHand);
                    if er.hovered() {
                        ui.painter().rect_filled(eb, 4.0, overlay(0.12));
                    }
                    match form.emoji.as_ref().and_then(emoji_url) {
                        Some(url) => egui::Image::new(url).paint_at(ui, Rect::from_center_size(eb.center(), vec2(18.0, 18.0))),
                        None => super::super::paint_icon(ui.painter(), Rect::from_center_size(eb.center(), vec2(18.0, 18.0)), icon::EMOJI, if er.hovered() { t.header_primary } else { t.text_muted }),
                    }
                    if er.clicked() {
                        let at = eb.left_bottom() + vec2(0.0, 6.0);
                        acts.push(Act::Run(Box::new(move |app: &mut RustCord| app.open_emoji_picker(PickerTarget::Settings { channel: c, slot: EmojiSlot::Tag }, at))));
                    }
                    if er.secondary_clicked() {
                        form.emoji = None;
                    }
                    let clear_w = if form.name.is_empty() { 0.0 } else { 33.0 };
                    let text_rect = Rect::from_min_max(pos2(eb.right() + 3.0, field.top()), pos2(field.right() - 4.0 - clear_w, field.bottom()));
                    let mut tui = ui.new_child(UiBuilder::new().max_rect(text_rect).layout(Layout::left_to_right(Align::Center)));
                    tui.add(
                        TextEdit::singleline(&mut form.name)
                            .id(name_id)
                            .frame(false)
                            .char_limit(20)
                            .desired_width(text_rect.width())
                            .vertical_align(Align::Center)
                            .margin(vec2(0.0, 0.0))
                            .font(FontId::proportional(16.0))
                            .text_color(t.header_primary)
                            .hint_text(RichText::new(crate::i18n::tr("Relationships, Advice, Art, Gear, Health, Recipes")).color(t.text_muted)),
                    );
                    if !form.name.is_empty() {
                        let cb = Rect::from_min_size(pos2(field.right() - 4.0 - 29.0, field.top() + 3.5), vec2(29.0, 29.0));
                        let cr = ui.interact(cb, egui::Id::new("ss_tag_clear"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                        super::super::paint_icon(ui.painter(), Rect::from_center_size(cb.center(), vec2(14.0, 14.0)), icon::CLOSE, if cr.hovered() { t.header_primary } else { t.interactive_normal });
                        if cr.clicked() {
                            form.name.clear();
                            ui.memory_mut(|m| m.request_focus(name_id));
                        }
                    }
                    ui.add_space(14.0);
                    checkbox(ui, t, &mut form.moderated, "Only allow moderators to apply tag", 18.0, true);
                    ui.add_space(21.0);

                    // Buttons: Remove Tag on the left when editing; Cancel and Save.
                    let ready = !form.name.trim().is_empty() && !busy;
                    let (row, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
                    let half = (w - 7.0) / 2.0;
                    let (cancel, save) = if form.id.is_some() {
                        (
                            Rect::from_min_size(pos2(row.right() - 187.0, row.top()), vec2(90.0, 36.0)),
                            Rect::from_min_size(pos2(row.right() - 90.0, row.top()), vec2(90.0, 36.0)),
                        )
                    } else {
                        (Rect::from_min_size(row.min, vec2(half, 36.0)), Rect::from_min_size(pos2(row.right() - half, row.top()), vec2(half, 36.0)))
                    };
                    let button = |ui: &mut Ui, r: Rect, id: &str, label: &str, primary: bool, text: Color32, enabled: bool| -> bool {
                        let resp = ui.interact(r, egui::Id::new(("ss_tag_btn", id)), if enabled { Sense::click() } else { Sense::hover() });
                        let hot = enabled && resp.hovered();
                        let (fill, edge) = if primary {
                            (if hot { darken(t.accent, 0.82) } else { t.accent }, crate::style::rgba(255, 255, 255, 20))
                        } else {
                            (if hot { t.controls.hover } else { overlay(0.12) }, t.controls.border)
                        };
                        let fade = if enabled { 1.0 } else { 0.5 };
                        ui.painter().rect(r, 8.0, fill.gamma_multiply(fade), Stroke::new(1.0_f32, edge));
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr(label), crate::style::medium(16.0), text.gamma_multiply(fade));
                        if enabled {
                            resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                        } else {
                            false
                        }
                    };
                    if let Some(id) = form.id {
                        let label_w = ui.painter().layout_no_wrap(crate::i18n::tr("Remove Tag").into(), crate::style::medium(16.0), t.header_primary).size().x;
                        let rr = Rect::from_min_size(row.min, vec2(label_w + 28.0, 36.0));
                        if button(ui, rr, "remove", "Remove Tag", false, t.controls.critical_text, !busy) {
                            acts.push(Act::DeleteForumTag(id));
                        }
                    }
                    if button(ui, cancel, "cancel", "Cancel", false, t.header_primary, true) {
                        close = true;
                    }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter)) && ready;
                    if button(ui, save, "save", if busy { "Saving…" } else { "Save" }, true, Color32::WHITE, ready) || enter {
                        acts.push(Act::SaveForumTag);
                    }
                });
        });
        if close {
            st.modal = None;
        }
    }
}

/// Default / Spoiler Channel / Age-Restricted Channel.
pub(super) fn content_visibility(ui: &mut Ui, t: &Theme, d: &mut ChanDraft) {
    section(ui, t, "CONTENT VISIBILITY");
    ui.add_space(4.0);
    let spoiler = d.flags & Channel::FLAG_SPOILER != 0;
    let now = if d.nsfw { 2 } else if spoiler { 1 } else { 0 };
    let options = [
        ("Default", "Channel content is always visible."),
        ("Spoiler Channel", "Mark this channel as containing spoilers, so that plot twists, heavy topics, or other sensitive discussions are hidden until users choose to view."),
        (
            "Age-Restricted Channel",
            "Users will need to confirm they are of over the legal age to view in the content in this channel. Age-restricted channels are exempt from the explicit content filter.",
        ),
    ];
    for (i, (label, desc)) in options.iter().enumerate() {
        if vis_radio(ui, t, label, desc, now == i) && now != i {
            d.nsfw = i == 2;
            if i == 1 {
                d.flags |= Channel::FLAG_SPOILER;
            } else {
                d.flags &= !Channel::FLAG_SPOILER;
            }
        }
    }
}

/// How long new threads (posts) stay in the channel list.
pub(super) fn hide_after(ui: &mut Ui, t: &Theme, d: &mut ChanDraft, posts: bool) {
    section(ui, t, "HIDE AFTER INACTIVITY");
    choice(ui, "ss_archive_after", &mut d.archive_after, ARCHIVE_CHOICES, |m| crate::i18n::trf("{m} minutes", &[("m", &m)]));
    small_help(
        ui,
        t,
        if posts {
            "New posts will not show in the channel list after being inactive for the specified duration."
        } else {
            "New threads will not show in the channel list after being inactive for the specified duration."
        },
    );
}

/// Applies an emoji picked for one of this screen's fields.
pub(super) fn take_emoji(ctx: &egui::Context, st: &mut Ss) {
    let Some((slot, pick)) = ctx.data(|d| d.get_temp::<(EmojiSlot, PickedEmoji)>(EmojiSlot::pick_id())) else { return };
    ctx.data_mut(|d| d.remove::<(EmojiSlot, PickedEmoji)>(EmojiSlot::pick_id()));
    match slot {
        EmojiSlot::Tag => {
            if let Some(Modal::ForumTag(form)) = st.modal.as_mut() {
                form.emoji = Some(picked(pick));
            }
        }
        EmojiSlot::Reaction => {
            if let Some(e) = st.chan.as_mut() {
                e.cur.reaction = Some(picked(pick));
            }
        }
        EmojiSlot::Guidelines => {
            if let Some(e) = st.chan.as_mut() {
                insert_at_caret(ctx, &mut e.cur.topic, &picked_text(&pick), 4096);
            }
        }
    }
}
