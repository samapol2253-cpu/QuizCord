//! Discord's select: the pick-one dropdown of its settings pages (Voice's
//! Microphone, a forum's Sort Order, a server's Inactive Channel…).
//!
//! Sizes and colours are Discord web's (read 2026-12-07): a 40 px field with
//! 8 px corners, a translucent black fill and a 1 px edge (2 px of accent
//! while open), the text 12 px in and a 20 px chevron on the right. The list
//! opens 4 px below on the higher surface: 8 px corners, a 1 px subtle edge,
//! a `0 2px 8px` shadow, 4 px padding and 40 px rows with 4 px corners, the
//! picked row tinted and ticked on the right.
//!
//! The API follows egui's `ComboBox` (long text ends in "…"), with
//! [`option`] / [`option_value`] for the rows.

use crate::style::{icon, Theme};
use eframe::egui::{
    self, pos2, vec2, Color32, CursorIcon, FontId, Frame, InnerResponse, Key, Order, Rect, Response, ScrollArea, Sense, Shadow, Stroke,
    Ui, WidgetText,
};
use std::sync::Arc;

/// A row's height (and the field's, by default).
const ROW: f32 = 40.0;

/// Where `Theme::apply` leaves the theme for widgets nobody hands one to.
pub fn theme_id() -> egui::Id {
    egui::Id::new("rustcord_theme")
}

/// The theme in use (Discord's Dark until one is applied).
pub fn theme(ctx: &egui::Context) -> Theme {
    ctx.data(|d| d.get_temp::<Theme>(theme_id())).unwrap_or_default()
}

/// Set while the list draws its first frame open, so the picked row scrolls
/// into view.
fn scroll_flag() -> egui::Id {
    egui::Id::new("select_scroll_to_picked")
}

/// The field's fill (Discord's --input-background-default).
pub fn field_fill(t: &Theme) -> Color32 {
    Color32::from_black_alpha(if t.light { 10 } else { 31 })
}

/// Lays `text` out on one line at most `max_w` wide, 16 px unless it says
/// otherwise, in the strong text colour unless it has its own.
fn one_line(ui: &Ui, t: &Theme, text: WidgetText, max_w: f32) -> Arc<egui::Galley> {
    let mut style = (**ui.style()).clone();
    style.override_font_id = Some(FontId::proportional(16.0));
    style.visuals.override_text_color = Some(t.header_primary);
    let mut job = text.into_layout_job(&style, egui::FontSelection::Default, egui::Align::Center);
    job.wrap.max_width = max_w.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    ui.fonts(|f| f.layout_job(job))
}

/// Discord's tick (its 24 px check path, drawn as a stroke).
pub fn paint_tick(painter: &egui::Painter, center: egui::Pos2, size: f32, color: Color32) {
    let s = size / 24.0;
    let at = |x: f32, y: f32| center + vec2((x - 12.0) * s, (y - 12.0) * s);
    let w = 3.0 * s;
    let pts = [at(5.5, 12.0), at(10.0, 16.5), at(18.0, 8.5)];
    painter.line_segment([pts[0], pts[1]], Stroke::new(w, color));
    painter.line_segment([pts[1], pts[2]], Stroke::new(w, color));
    for p in pts {
        painter.circle_filled(p, w / 2.0, color);
    }
}

/// A dropdown: build it like egui's `ComboBox`.
pub struct Select {
    salt: egui::Id,
    width: Option<f32>,
    list_height: f32,
    field_height: f32,
    text: WidgetText,
    emoji: Option<String>,
}

impl Select {
    pub fn from_id_salt(salt: impl std::hash::Hash) -> Self {
        Self { salt: egui::Id::new(salt), width: None, list_height: 5.0 * ROW, field_height: ROW, text: WidgetText::default(), emoji: None }
    }

    /// The field's width (default: all there is).
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    /// How tall the open list grows before it scrolls.
    pub fn height(mut self, h: f32) -> Self {
        self.list_height = h;
        self
    }

    /// A shorter field, for toolbars.
    pub fn field_height(mut self, h: f32) -> Self {
        self.field_height = h;
        self
    }

    pub fn selected_text(mut self, text: impl Into<WidgetText>) -> Self {
        self.text = text.into();
        self
    }

    /// An emoji drawn before the field's text (a language's flag).
    pub fn selected_emoji(mut self, emoji: &str) -> Self {
        self.emoji = Some(emoji.to_string());
        self
    }

    /// Draws the field and, while open, the list `add_contents` fills with
    /// [`option`] rows.
    pub fn show_ui<R>(self, ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<Option<R>> {
        let t = theme(ui.ctx());
        let id = ui.make_persistent_id(self.salt);
        let w = self.width.unwrap_or_else(|| ui.available_width()).max(48.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, self.field_height), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let opening = resp.clicked() && !ui.memory(|m| m.is_popup_open(id));
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        let open = ui.memory(|m| m.is_popup_open(id));

        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            p.rect_filled(rect, 8.0, field_fill(&t));
            if open {
                // Discord's focus ring: 2 px of accent drawn inside the edge.
                p.rect_stroke(rect.shrink(1.0), 7.0, Stroke::new(2.0_f32, t.accent));
            } else {
                p.rect_stroke(rect.shrink(0.5), 8.0, Stroke::new(1.0_f32, crate::style::overlay(0.2)));
            }
            let x = rect.left() + 13.0 + self.emoji.as_deref().map_or(0.0, |e| paint_emoji(ui, e, pos2(rect.left() + 13.0, rect.center().y)));
            let galley = one_line(ui, &t, self.text, rect.right() - 40.0 - x);
            ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, t.header_primary);
            super::paint_icon(p, Rect::from_center_size(pos2(rect.right() - 21.0, rect.center().y), vec2(20.0, 20.0)), icon::CHEVRON_DOWN, t.header_primary);
        }
        if !open {
            return InnerResponse::new(None, resp);
        }

        let ctx = ui.ctx().clone();
        let screen = ctx.screen_rect();
        let below = rect.left_bottom() + vec2(0.0, 4.0);
        // Opens upward when there's no room below (once its size is known).
        let pos = match ctx.memory(|m| m.area_rect(id)) {
            Some(r) if below.y + r.height() > screen.bottom() - 8.0 && rect.top() - 4.0 - r.height() >= screen.top() => {
                pos2(rect.left(), rect.top() - 4.0 - r.height())
            }
            _ => below,
        };
        ctx.data_mut(|d| d.insert_temp(scroll_flag(), opening));
        let list_height = self.list_height;
        // Over dialogs: on their own level when that's above Foreground (a
        // dialog drawn at Tooltip level, such as the custom status one).
        let order = ui.layer_id().order.max(Order::Foreground);
        let area = egui::Area::new(id).order(order).fixed_pos(pos).constrain(true).show(&ctx, |ui| {
            Frame::none()
                .fill(t.bg_floating)
                .stroke(Stroke::new(1.0_f32, t.border_subtle))
                .rounding(8.0)
                .shadow(Shadow { offset: vec2(0.0, 2.0), blur: 8.0, spread: 0.0, color: Color32::from_black_alpha(41) })
                .inner_margin(4.0)
                .show(ui, |ui| {
                    let inner_w = w - 10.0;
                    ui.set_width(inner_w);
                    ScrollArea::vertical()
                        .max_height(list_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            ui.set_width(inner_w);
                            add_contents(ui)
                        })
                        .inner
                })
                .inner
        });
        ctx.data_mut(|d| d.remove::<bool>(scroll_flag()));
        // The list stays directly above the dialog it opened from. Pressing
        // on that dialog to click off the list puts the dialog on top (egui
        // raises a pressed area), and the list blinked out under it for a
        // frame before it closed.
        let (host, list) = (ui.layer_id(), area.response.layer_id);
        if host.order == list.order {
            ctx.set_sublayer(host, list);
        }
        let elsewhere = area.response.clicked_elsewhere() && !resp.clicked();
        if elsewhere || ctx.input(|i| i.key_pressed(Key::Escape)) {
            ui.memory_mut(|m| m.close_popup());
        }
        InnerResponse::new(Some(area.inner), resp)
    }
}

/// A 20 px colour emoji with its left edge at `left` (vertically centred
/// there); returns the room it takes, gap included.
fn paint_emoji(ui: &Ui, emoji: &str, left: egui::Pos2) -> f32 {
    let r = Rect::from_min_size(pos2(left.x, left.y - 10.0), vec2(20.0, 20.0));
    if ui.is_rect_visible(r) {
        egui::Image::new(crate::emoji::twemoji_url(emoji)).paint_at(ui, r);
    }
    20.0 + 8.0
}

/// One row of an open [`Select`]; clicking it closes the list.
pub fn option(ui: &mut Ui, selected: bool, text: impl Into<WidgetText>) -> Response {
    option_row(ui, selected, None, text.into())
}

/// A row with an emoji before its text (a language's flag).
pub fn option_emoji(ui: &mut Ui, selected: bool, emoji: &str, text: impl Into<WidgetText>) -> Response {
    option_row(ui, selected, Some(emoji), text.into())
}

fn option_row(ui: &mut Ui, selected: bool, emoji: Option<&str>, text: WidgetText) -> Response {
    let t = theme(ui.ctx());
    let w = ui.available_width();
    let lead = if emoji.is_some() { 28.0 } else { 0.0 };
    let galley = one_line(ui, &t, text, w - 8.0 - lead - 32.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, ROW), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            t.controls.active
        } else if resp.hovered() {
            t.bg_selected
        } else {
            Color32::TRANSPARENT
        };
        let p = ui.painter();
        p.rect_filled(rect, 4.0, fill);
        if let Some(e) = emoji {
            paint_emoji(ui, e, pos2(rect.left() + 8.0, rect.center().y));
        }
        p.galley(pos2(rect.left() + 8.0 + lead, rect.center().y - galley.size().y / 2.0), galley, t.header_primary);
        if selected {
            paint_tick(p, pos2(rect.right() - 14.0, rect.center().y), 20.0, t.header_primary);
        }
    }
    if selected && ui.ctx().data(|d| d.get_temp::<bool>(scroll_flag())).unwrap_or(false) {
        resp.scroll_to_me(Some(egui::Align::Center));
    }
    if resp.clicked() {
        ui.memory_mut(|m| m.close_popup());
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A row that sets `current` to `value` when clicked (egui's `selectable_value`).
pub fn option_value<V: PartialEq>(ui: &mut Ui, current: &mut V, value: V, text: impl Into<WidgetText>) -> Response {
    let mut r = option(ui, *current == value, text);
    if r.clicked() && *current != value {
        *current = value;
        r.mark_changed();
    }
    r
}

/// A note in an open list (no row behind it): "Looking for devices…".
pub fn note(ui: &mut Ui, text: &str) {
    let t = theme(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    ui.painter().text(pos2(rect.left() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, crate::i18n::tr(text), FontId::proportional(14.0), t.text_muted);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Area, Context, Event, Modifiers, PointerButton, Pos2, RawInput};

    /// One frame of a dialog (a layer of its own, as Settings is) holding a
    /// select at its top left, with the pointer at `at` and the button going
    /// down or up there when `pressed` says so.
    fn frame(ctx: &Context, at: Pos2, pressed: Option<bool>) {
        frame_at(ctx, Order::Foreground, at, pressed);
    }

    /// [`frame`] with the dialog on layer level `order`.
    fn frame_at(ctx: &Context, order: Order, at: Pos2, pressed: Option<bool>) {
        let mut events = vec![Event::PointerMoved(at)];
        if let Some(pressed) = pressed {
            events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| {
            Area::new(egui::Id::new("dialog")).order(order).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
                ui.set_min_size(vec2(600.0, 500.0));
                Select::from_id_salt("pick").width(200.0).selected_text("One").show_ui(ui, |ui| {
                    option(ui, true, "One");
                    option(ui, false, "Two");
                });
            });
        });
    }

    /// Clicking off an open list, on the dialog behind it: while the button
    /// is down the list is still on top (it used to blink out under the
    /// dialog), and the click closes it.
    #[test]
    fn clicking_off_keeps_the_list_on_top_until_it_closes() {
        let ctx = Context::default();
        crate::style::install_fonts(&ctx);
        let field = pos2(100.0, 20.0);
        // (A new area sizes itself unseen for a frame before it takes clicks.)
        frame(&ctx, field, None);
        frame(&ctx, field, None);
        frame(&ctx, field, Some(true));
        frame(&ctx, field, Some(false));
        frame(&ctx, field, None);
        assert!(ctx.memory(|m| m.any_popup_open()), "the click opened the list");
        let on_list = pos2(100.0, 70.0);
        let list = ctx.layer_id_at(on_list).filter(|l| l.id != egui::Id::new("dialog"));
        assert!(list.is_some(), "the list is on top of the dialog");

        let off = pos2(500.0, 400.0);
        frame(&ctx, off, Some(true));
        assert_eq!(ctx.layer_id_at(on_list), list, "pressing the dialog left the list on top");
        frame(&ctx, off, Some(false));
        frame(&ctx, off, None);
        assert!(!ctx.memory(|m| m.any_popup_open()), "the click closed the list");
    }

    /// A dialog drawn at Tooltip level (the custom status one): its list
    /// opens over it, not under it.
    #[test]
    fn the_list_opens_over_a_tooltip_level_dialog() {
        let ctx = Context::default();
        crate::style::install_fonts(&ctx);
        let field = pos2(100.0, 20.0);
        for pressed in [None, None, Some(true), Some(false), None] {
            frame_at(&ctx, Order::Tooltip, field, pressed);
        }
        assert!(ctx.memory(|m| m.any_popup_open()), "the click opened the list");
        let on_list = pos2(100.0, 70.0);
        assert!(ctx.layer_id_at(on_list).is_some_and(|l| l.id != egui::Id::new("dialog")), "the list is on top of the dialog");
    }
}
