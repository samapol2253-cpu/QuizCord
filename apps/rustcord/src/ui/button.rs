//! Discord's buttons and its confirm dialog, as its web client draws them
//! today (read from its CSS and JS on 2026-12-11). Every button RustCord
//! draws like one of Discord's comes from here, so they all look and answer
//! the same.
//!
//! Discord's `Button` (its Mana design system's, CSS module `_F7qvhY`) comes
//! in three sizes ([`Size`]):
//! - `Xs`: 24 px tall, a 12 px label, 8 px either side, 60 px wide at
//!   least, 4 px corners;
//! - `Sm`: 32 px, a 14 px label, 12 px either side, 60 px, 8 px corners;
//! - `Md`, its default (settings rows, dialogs): 40 px, a 16 px label,
//!   16 px either side, 100 px, 8 px corners.
//!
//! Labels are gg sans Medium on one line, ending in "…" when they don't fit;
//! an icon sits 4 px before the label (12, 16 or 20 px). Every look has a
//! 1 px edge inside that size. Its older `Button` (`lookFilled`) uses the
//! same colours and the same 32 / 40 px sizes.
//!
//! The looks ([`Look`], Discord's --control-* tokens, at rest / hovered /
//! pressed):
//! - Primary: the theme's accent (#5865F2 / #4452BB / #3A48A3 for Discord's
//!   blurple), a white label, an 8 % white edge;
//! - Secondary: the grey "mod" fill at 12 / 16 / 20 % (the theme's
//!   `controls`), its faint edge, the strong text colour;
//! - Critical: red #D22D39 / #A9232E / #971D28, white label, 8 % white edge;
//! - CriticalSecondary: the grey one with a red label;
//! - Positive: green #008545 / #006C37 / #005F30 ("connected"), white
//!   label, 8 % white edge.
//!
//! A disabled button is drawn at half opacity and takes no hover or click;
//! a loading one shows Discord's dots in place of its label and takes no
//! click. The macOS UI theme rounds these like everything else at the end
//! of the frame, and the press look (`press.rs`) shrinks them while held.

use crate::style::{bold_font, overlay, rgba, Theme};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Frame, Galley, Id, Key, Margin, Order, Rect, Response, Sense, Stroke, Ui};
use std::sync::Arc;

/// A button's colours.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Primary,
    Secondary,
    Critical,
    CriticalSecondary,
    Positive,
    /// White on a picture or a coloured card (Discord's overlay-primary):
    /// a black label.
    OverlayPrimary,
}

/// A button's size (see the module's notes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Xs,
    Sm,
    Md,
}

impl Size {
    pub const fn height(self) -> f32 {
        match self {
            Size::Xs => 24.0,
            Size::Sm => 32.0,
            Size::Md => 40.0,
        }
    }

    /// The label's size.
    pub const fn text(self) -> f32 {
        match self {
            Size::Xs => 12.0,
            Size::Sm => 14.0,
            Size::Md => 16.0,
        }
    }

    /// Room either side of the label, the edge included.
    const fn pad(self) -> f32 {
        match self {
            Size::Xs => 8.0,
            Size::Sm => 12.0,
            Size::Md => 16.0,
        }
    }

    const fn min_width(self) -> f32 {
        match self {
            Size::Md => 100.0,
            _ => 60.0,
        }
    }

    pub const fn rounding(self) -> f32 {
        match self {
            Size::Xs => 4.0,
            _ => 8.0,
        }
    }

    const fn icon(self) -> f32 {
        match self {
            Size::Xs => 12.0,
            Size::Sm => 16.0,
            Size::Md => 20.0,
        }
    }
}

/// White at 8 % (--opacity-white-8): the edge of the solid buttons.
fn white_edge() -> Color32 {
    rgba(255, 255, 255, 20)
}

/// Discord's red buttons (--control-critical-primary-*), the same in every theme.
pub const CRITICAL: [Color32; 3] = [Color32::from_rgb(210, 45, 57), Color32::from_rgb(169, 35, 46), Color32::from_rgb(151, 29, 40)];

/// Discord's white buttons over pictures (--control-overlay-primary-*).
pub const OVERLAY_PRIMARY: [Color32; 3] = [Color32::WHITE, Color32::from_rgb(224, 224, 227), Color32::from_rgb(194, 194, 199)];

/// Discord's green buttons (--control-connected-*), the same in every theme.
pub const POSITIVE: [Color32; 3] = [Color32::from_rgb(0, 133, 69), Color32::from_rgb(0, 108, 55), Color32::from_rgb(0, 95, 48)];

impl Look {
    /// (fill, edge, label) at rest (0), hovered (1) and pressed (2).
    pub fn colors(self, t: &Theme, state: usize) -> (Color32, Color32, Color32) {
        let state = state.min(2);
        let c = &t.controls;
        let grey = [overlay(0.12), c.hover, c.active][state];
        match self {
            Look::Primary => (t.accent_fills()[state], white_edge(), Color32::WHITE),
            Look::Secondary => (grey, c.border, t.header_primary),
            Look::Critical => (CRITICAL[state], white_edge(), Color32::WHITE),
            Look::CriticalSecondary => (grey, c.border, c.critical_text),
            Look::Positive => (POSITIVE[state], white_edge(), Color32::WHITE),
            Look::OverlayPrimary => (OVERLAY_PRIMARY[state], rgba(151, 151, 159, 31), Color32::BLACK),
        }
    }
}

/// One of Discord's buttons: build it, then [`Button::show`] it where the
/// layout puts it or [`Button::show_at`] in a rect of your own.
#[must_use]
#[derive(Clone, Copy)]
pub struct Button<'a> {
    label: &'a str,
    look: Look,
    size: Size,
    enabled: bool,
    loading: bool,
    width: Option<f32>,
    icon: Option<&'a str>,
}

impl<'a> Button<'a> {
    /// A `look` button reading `label` (English: it's translated here), `Md`.
    pub fn new(look: Look, label: &'a str) -> Self {
        Self { label, look, size: Size::Md, enabled: true, loading: false, width: None, icon: None }
    }

    pub fn primary(label: &'a str) -> Self {
        Self::new(Look::Primary, label)
    }

    pub fn secondary(label: &'a str) -> Self {
        Self::new(Look::Secondary, label)
    }

    pub fn critical(label: &'a str) -> Self {
        Self::new(Look::Critical, label)
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Dots in place of the label, and no clicks.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// A set width (a row of buttons sharing a dialog's width) rather than
    /// the label's.
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    /// An icon-font glyph before the label.
    pub fn icon(mut self, glyph: &'a str) -> Self {
        self.icon = Some(glyph);
        self
    }

    /// The width it takes unless told otherwise: its label and padding, at
    /// least the size's minimum.
    pub fn measure(&self, ui: &Ui) -> f32 {
        let g = label_galley(ui, crate::i18n::tr(self.label), self.size, f32::INFINITY);
        self.natural_width(&g)
    }

    fn natural_width(&self, label: &Galley) -> f32 {
        let icon = self.icon.map_or(0.0, |_| self.size.icon() + if label.is_empty() { 0.0 } else { 4.0 });
        (label.size().x + icon + 2.0 * self.size.pad()).max(self.size.min_width()).ceil()
    }

    /// Lay it out where the layout puts it.
    pub fn show(self, ui: &mut Ui, t: &Theme) -> Response {
        let text = crate::i18n::tr(self.label);
        let natural = label_galley(ui, text, self.size, f32::INFINITY);
        let w = self.width.unwrap_or_else(|| self.natural_width(&natural));
        let galley = if w < self.natural_width(&natural) { label_galley(ui, text, self.size, self.label_room(w)) } else { natural };
        let (rect, resp) = ui.allocate_exact_size(vec2(w, self.size.height()), self.sense());
        self.finish(ui, t, rect, resp, galley, text)
    }

    /// Draw it over `rect`, answering as `id`. (Its size's height should be
    /// `rect`'s.)
    pub fn show_at(self, ui: &mut Ui, t: &Theme, rect: Rect, id: Id) -> Response {
        let text = crate::i18n::tr(self.label);
        let galley = label_galley(ui, text, self.size, self.label_room(rect.width()));
        let resp = ui.interact(rect, id, self.sense());
        self.finish(ui, t, rect, resp, galley, text)
    }

    /// Lay it out over `rect`, taking that room in the layout.
    pub fn put(self, ui: &mut Ui, t: &Theme, rect: Rect) -> Response {
        let text = crate::i18n::tr(self.label);
        let galley = label_galley(ui, text, self.size, self.label_room(rect.width()));
        let resp = ui.allocate_rect(rect, self.sense());
        self.finish(ui, t, rect, resp, galley, text)
    }

    /// Room for the label in a button `w` wide.
    fn label_room(&self, w: f32) -> f32 {
        (w - 2.0 * self.size.pad() - self.icon.map_or(0.0, |_| self.size.icon() + 4.0)).max(1.0)
    }

    fn sense(&self) -> Sense {
        if self.enabled && !self.loading {
            Sense::click()
        } else {
            Sense::hover()
        }
    }

    fn finish(self, ui: &Ui, t: &Theme, rect: Rect, resp: Response, galley: Arc<Galley>, text: &str) -> Response {
        // (A button in a disabled `Ui` is faded by egui's painter already.)
        let live = self.enabled && resp.enabled() && !self.loading;
        super::a11y(&resp, egui::WidgetType::Button, text);
        if ui.is_rect_visible(rect) {
            let state = if !live {
                0
            } else if resp.is_pointer_button_down_on() {
                2
            } else if resp.hovered() {
                1
            } else {
                0
            };
            let (fill, edge, label) = self.look.colors(t, state);
            let (fill, edge, label) = if self.enabled { (fill, edge, label) } else { (fill.gamma_multiply(0.5), edge.gamma_multiply(0.5), label.gamma_multiply(0.5)) };
            paint(ui.painter(), rect, self.size, fill, edge);
            if self.loading {
                super::interactions::loading_dots(ui, rect.center(), label);
            } else {
                paint_label(ui, rect, self.size, self.icon, galley, label);
            }
        }
        if live {
            resp.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            resp
        }
    }
}

/// `text` in a button's label font, on one line at most `max_w` wide
/// ("…" past that). Laid out in egui's placeholder colour, so one galley
/// serves every state.
fn label_galley(ui: &Ui, text: &str, size: Size, max_w: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), crate::style::medium(size.text()), Color32::PLACEHOLDER);
    if max_w.is_finite() {
        job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    }
    ui.fonts(|f| f.layout_job(job))
}

/// A button's body: the fill and its 1 px edge inside `rect`.
pub fn paint(p: &egui::Painter, rect: Rect, size: Size, fill: Color32, edge: Color32) {
    let r = size.rounding();
    p.rect_filled(rect, r, fill);
    if edge.a() > 0 {
        p.rect_stroke(rect.shrink(0.5), r - 0.5, Stroke::new(1.0_f32, edge));
    }
}

/// The icon and label, centred together.
fn paint_label(ui: &Ui, rect: Rect, size: Size, icon: Option<&str>, galley: Arc<Galley>, color: Color32) {
    let icon_w = icon.map_or(0.0, |_| size.icon() + if galley.is_empty() { 0.0 } else { 4.0 });
    let w = icon_w + galley.size().x;
    let left = rect.center().x - w / 2.0;
    let p = ui.painter();
    if let Some(g) = icon {
        let r = Rect::from_center_size(pos2(left + size.icon() / 2.0, rect.center().y), vec2(size.icon(), size.icon()));
        super::paint_icon(p, r, g, color);
    }
    // (Whole pixels, a hair up: gg sans's line box sits low.)
    let at = pos2(left + icon_w, rect.center().y - galley.size().y / 2.0 - 0.5).round();
    p.galley(at, galley, color);
}

/// Discord's TextButton: just its label in `size` px gg sans Medium,
/// underlined while hovered. `color`: the brand text, the strong text or the
/// red one, as the place has it.
pub fn text_button(ui: &mut Ui, label: &str, size: f32, color: Color32) -> Response {
    let text = crate::i18n::tr(label);
    let g = ui.painter().layout_no_wrap(text.to_owned(), crate::style::medium(size), color);
    let (rect, resp) = ui.allocate_exact_size(g.size(), Sense::click());
    super::a11y(&resp, egui::WidgetType::Button, text);
    let enabled = resp.enabled();
    let color = if enabled { color } else { color.gamma_multiply(0.5) };
    if enabled && resp.hovered() {
        ui.painter().hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.0_f32, color));
    }
    ui.painter().galley(rect.min, g, color);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Discord's icon-only button: a `size` square with no fill until hovered
/// (the grey 16 %, 20 % pressed), its icon (12, 16 or 20 px) in the
/// interactive colour, brighter while hovered. `name` (English) is what a
/// screen reader says.
pub fn icon_button(ui: &mut Ui, t: &Theme, glyph: &str, size: Size, name: &str) -> Response {
    let side = size.height();
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    super::a11y(&resp, egui::WidgetType::Button, crate::i18n::tr(name));
    if ui.is_rect_visible(rect) {
        let live = resp.enabled();
        let fill = if !live {
            Color32::TRANSPARENT
        } else if resp.is_pointer_button_down_on() {
            t.controls.active
        } else if resp.hovered() {
            t.controls.hover
        } else {
            Color32::TRANSPARENT
        };
        if fill.a() > 0 {
            ui.painter().rect_filled(rect, size.rounding(), fill);
        }
        let color = if live && resp.hovered() { t.interactive_hover } else { t.interactive_normal };
        super::paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(size.icon(), size.icon())), glyph, color);
    }
    if resp.enabled() {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// The button on one of Discord's notice bars (its nagbar's, as
/// `voice_notice.rs` draws it): 24 px tall, 11 px either side of a 14 px
/// medium label, a 1 px edge in the bar's text colour `fg`, 3 px corners,
/// `hover` behind it while hovered.
pub fn notice_button(ui: &mut Ui, label: &str, fg: Color32, hover: Color32) -> Response {
    let text = crate::i18n::tr(label);
    let g = ui.painter().layout_no_wrap(text.to_owned(), crate::style::medium(14.0), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2((g.size().x + 22.0).round(), 24.0), Sense::click());
    super::a11y(&resp, egui::WidgetType::Button, text);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 3.0, hover);
    }
    p.rect_stroke(rect.shrink(0.5), 3.0, Stroke::new(1.0_f32, fg));
    p.galley(rect.center() - g.size() / 2.0, g, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// What happened in an [`Alert`] this frame.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Answer {
    /// The action button (or Enter, when it takes it).
    pub confirm: bool,
    /// Cancel, ✕, Esc, or a click on the dimmed app around it.
    pub cancel: bool,
}

/// Discord's confirm dialog (its alert modal, CSS `_dvN-MP`; measured on
/// Discord web 2026-11-23 and read from its CSS 2026-12-11): 400 px wide
/// (the usual modal card: higher surface, 1 px subtle edge, 12 px corners),
/// 24 px in from each side; a 20/24 semibold title 24 px from the top with
/// a 40 px close button 8 px from the corner; an optional 16/20 subtitle
/// 8 px under the title in the subtle text colour; then the body, and 24 px
/// under that Cancel (secondary) and the action, 40 px tall and 8 px apart,
/// sharing the width, 24 px from the bottom.
#[must_use]
pub struct Alert<'a> {
    id: &'a str,
    title: &'a str,
    subtitle: Option<&'a str>,
    cancel: &'a str,
    action: Button<'a>,
    order: Order,
    enter: bool,
}

/// The card's width inside its 1 px edge, and its padding.
const ALERT_W: f32 = 398.0;
const ALERT_PAD: f32 = 24.0;

impl<'a> Alert<'a> {
    /// `title` (shown as given: translate it first), with Cancel and
    /// `action` (drawn `Md`, as wide as Cancel).
    pub fn new(id: &'a str, title: &'a str, action: Button<'a>) -> Self {
        Self { id, title, subtitle: None, cancel: "Cancel", action, order: Order::Foreground, enter: false }
    }

    /// Text under the title (shown as given, like the title).
    pub fn subtitle(mut self, text: &'a str) -> Self {
        self.subtitle = Some(text);
        self
    }

    /// The cancel button's label, in English ("Cancel" by default).
    pub fn cancel(mut self, label: &'a str) -> Self {
        self.cancel = label;
        self
    }

    /// The layer level it's drawn on (Foreground by default).
    pub fn order(mut self, order: Order) -> Self {
        self.order = order;
        self
    }

    /// The action button holds the keyboard focus, so Enter presses it (as
    /// in Discord, where it's focused when the dialog opens).
    pub fn enter_confirms(mut self) -> Self {
        self.enter = true;
        self
    }

    /// Show it, with `body` between the title and the buttons (`|_| {}` for
    /// none).
    pub fn show(self, ctx: &egui::Context, t: &Theme, body: impl FnOnce(&mut Ui)) -> Answer {
        let ok_id = Id::new((self.id, "ok"));
        let mut answer = Answer { cancel: ctx.input(|i| i.key_pressed(Key::Escape)), confirm: self.enter && ctx.memory(|m| m.has_focus(ok_id)) && ctx.input(|i| i.key_pressed(Key::Enter)) };
        let inner = ALERT_W - 2.0 * ALERT_PAD;
        answer.cancel |= super::guild_pages::modal_frame_on(ctx, t, self.id, self.order, ALERT_W, |ui| {
            // The title keeps clear of the close button.
            let title = wrapped(ui, self.title, bold_font(20.0), 24.0, t.header_primary, inner - 36.0);
            let sub = self.subtitle.map(|s| wrapped(ui, s, FontId::proportional(16.0), 20.0, t.header_secondary, inner));
            let head_h = ALERT_PAD + title.size().y + sub.as_ref().map_or(0.0, |g| 8.0 + g.size().y);
            let (head, _) = ui.allocate_exact_size(vec2(ALERT_W, head_h), Sense::hover());
            let x = Rect::from_min_size(pos2(head.right() - 8.0 - 40.0, head.top() + 8.0), vec2(40.0, 40.0));
            let title_h = title.size().y;
            ui.painter().galley(pos2(head.left() + ALERT_PAD, head.top() + ALERT_PAD), title, t.header_primary);
            if let Some(g) = sub {
                ui.painter().galley(pos2(head.left() + ALERT_PAD, head.top() + ALERT_PAD + title_h + 8.0), g, t.header_secondary);
            }
            let xr = ui.interact(x, Id::new((self.id, "close")), Sense::click());
            super::a11y(&xr, egui::WidgetType::Button, crate::i18n::tr("Close"));
            if xr.hovered() {
                ui.painter().rect_filled(x, 8.0, t.bg_hover);
            }
            ui.painter().text(x.center(), Align2::CENTER_CENTER, crate::style::icon::CLOSE, crate::style::icon_font(14.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
            answer.cancel |= xr.on_hover_cursor(CursorIcon::PointingHand).clicked();
            ui.add_space(24.0);
            let shown = Frame::none().inner_margin(Margin::symmetric(ALERT_PAD, 0.0)).show(ui, |ui| {
                ui.set_width(inner);
                body(ui);
            });
            if shown.response.rect.height() > 0.5 {
                ui.add_space(24.0);
            }
            let (foot, _) = ui.allocate_exact_size(vec2(ALERT_W, 40.0 + ALERT_PAD), Sense::hover());
            let bw = (inner - 8.0) / 2.0;
            let no = Rect::from_min_size(pos2(foot.left() + ALERT_PAD, foot.top()), vec2(bw, 40.0));
            answer.cancel |= Button::secondary(self.cancel).show_at(ui, t, no, Id::new((self.id, "cancel"))).clicked();
            answer.confirm |= self.action.size(Size::Md).show_at(ui, t, no.translate(vec2(bw + 8.0, 0.0)), ok_id).clicked();
        });
        if self.enter {
            if answer.confirm || answer.cancel {
                ctx.memory_mut(|m| m.surrender_focus(ok_id));
            } else {
                ctx.memory_mut(|m| m.request_focus(ok_id));
            }
        }
        answer
    }
}

/// `text` wrapped at `width`, lines `line_h` apart.
fn wrapped(ui: &Ui, text: &str, font: FontId, line_h: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat { font_id: font, color, line_height: Some(line_h), ..Default::default() });
    job.wrap.max_width = width;
    ui.fonts(|f| f.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput};

    fn run(ctx: &Context, events: Vec<Event>, f: impl FnMut(&egui::Context)) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), events, ..Default::default() };
        let _ = ctx.run(input, f);
    }

    #[test]
    fn sizes_are_discords() {
        let ctx = Context::default();
        crate::style::install_fonts(&ctx);
        let t = Theme::default();
        let mut sizes = Vec::new();
        run(&ctx, vec![], |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for size in [Size::Xs, Size::Sm, Size::Md] {
                    sizes.push(Button::secondary("OK").size(size).show(ui, &t).rect.size());
                }
                sizes.push(Button::primary("A label long enough to be wider than the least").show(ui, &t).rect.size());
            });
        });
        assert_eq!(sizes[0], vec2(60.0, 24.0));
        assert_eq!(sizes[1], vec2(60.0, 32.0));
        assert_eq!(sizes[2], vec2(100.0, 40.0));
        assert!(sizes[3].x > 100.0 && sizes[3].y == 40.0);
    }

    /// Whether each of two buttons, a disabled one above an enabled one,
    /// took a click (press and release) at `at`.
    fn click_at(at: Pos2) -> (bool, bool) {
        let ctx = Context::default();
        crate::style::install_fonts(&ctx);
        let t = Theme::default();
        let mut clicked = (false, false);
        // (A new area sizes itself unseen for a frame before it takes clicks.)
        for pressed in [None, None, Some(true), Some(false)] {
            let mut events = vec![Event::PointerMoved(at)];
            if let Some(pressed) = pressed {
                events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            }
            run(&ctx, events, |ctx| {
                egui::Area::new(Id::new("buttons")).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
                    // (`show_at` takes no room: the area is given its size.)
                    ui.set_min_size(vec2(100.0, 90.0));
                    let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
                    clicked.0 |= Button::primary("Go").enabled(false).show_at(ui, &t, r, Id::new("off")).clicked();
                    clicked.1 |= Button::primary("Go").show_at(ui, &t, r.translate(vec2(0.0, 50.0)), Id::new("on")).clicked();
                });
            });
        }
        clicked
    }

    #[test]
    fn a_disabled_button_takes_no_click() {
        assert_eq!(click_at(pos2(30.0, 20.0)), (false, false), "the disabled one ignored the click");
        assert_eq!(click_at(pos2(30.0, 70.0)), (false, true), "the enabled one took it");
    }
}
