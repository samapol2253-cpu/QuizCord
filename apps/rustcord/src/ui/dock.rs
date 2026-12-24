//! The macOS UI theme's server list: icons grow as the pointer nears them and
//! push their neighbours apart, the way macOS's Dock magnifies.
//!
//! Everything follows one scale curve along the list, s(y): `MAX` at the
//! magnified spot, falling to 1 over `REACH` on either side (a raised
//! cosine, so it has no corners). The list grows from its top edge, like a
//! Dock fixed at one end: a row laid out at height y is drawn at
//! Y(y) = top + ∫ s from the top, so what is at the top stays put and the
//! rows below the pointer move down. The magnified spot is chosen so that it
//! is drawn right under the pointer, and rows answer the pointer where they
//! are drawn (`row`), so what is under the pointer is what a click picks.
//! Only the drawing and the hit areas move; the list's layout, scrolling
//! and dragging are the same as in Classic.

use std::f32::consts::PI;

use eframe::egui::{self, emath::TSTransform, Rect, Ui};

/// How big an icon gets right under the pointer (40 px icons grow to 60).
pub const MAX: f32 = 1.5;
/// How far above and below the pointer icons still grow, in points (two
/// rows of the server list).
const REACH: f32 = 96.0;
/// How much longer the list gets at most while magnified: the room it
/// keeps free at its end, so the last rows can still be reached.
pub const GROWTH: f32 = (MAX - 1.0) * REACH;
/// How long the magnification takes to come and go as the pointer enters
/// and leaves the list.
const EASE: f32 = 0.16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dock {
    /// The magnified spot, in layout coordinates.
    at: f32,
    /// The list's top edge (it doesn't move).
    top: f32,
    /// How much bigger than 1 the scale gets: (MAX - 1) × how far eased in.
    grow: f32,
    reach: f32,
}

impl Dock {
    /// The list from `top` magnified under the pointer at height `pointer`,
    /// `amount` (0–1) of the way to full size.
    pub fn new(pointer: f32, top: f32, amount: f32) -> Self {
        Self::with_reach(pointer, top, amount, REACH)
    }

    /// The same with a different reach (the small preview in Settings).
    pub fn with_reach(pointer: f32, top: f32, amount: f32, reach: f32) -> Self {
        let mut dock = Self { at: pointer, top, grow: (MAX - 1.0) * amount.clamp(0.0, 1.0), reach: reach.max(1.0) };
        // The spot drawn under the pointer: Y(at) = at + grow·∫ from the top
        // rises steadily with `at`, so halving finds it (well under a
        // point after 24 steps over the most it can be off).
        let (mut lo, mut hi) = (pointer - dock.grow * dock.reach - 1.0, pointer);
        for _ in 0..24 {
            dock.at = 0.5 * (lo + hi);
            if dock.map(dock.at) < pointer {
                lo = dock.at;
            } else {
                hi = dock.at;
            }
        }
        dock.at = 0.5 * (lo + hi);
        dock
    }

    /// 1 at the magnified spot, 0 from `reach` away.
    fn falloff(&self, d: f32) -> f32 {
        let x = (d.abs() / self.reach).min(1.0);
        0.5 * (1.0 + (PI * x).cos())
    }

    /// ∫ falloff from the magnified spot to `d` past it (x/2 + R/2π ·
    /// sin(πx/R), and as far as it goes beyond the reach).
    fn grown(&self, d: f32) -> f32 {
        let x = d.abs().min(self.reach);
        (0.5 * x + self.reach / (2.0 * PI) * (PI * x / self.reach).sin()) * d.signum()
    }

    /// How much bigger than at rest a row at height `y` is drawn.
    pub fn scale(&self, y: f32) -> f32 {
        1.0 + self.grow * self.falloff(y - self.at)
    }

    /// Where a row laid out at height `y` is drawn.
    pub fn map(&self, y: f32) -> f32 {
        y + self.grow * (self.grown(y - self.at) - self.grown(self.top - self.at))
    }

    /// The height in `range` closest to the magnified spot (where things
    /// there are biggest).
    pub fn nearest(&self, range: egui::Rangef) -> f32 {
        self.at.clamp(range.min, range.max)
    }

    /// An icon laid out at `rest`, as drawn: moved and grown about its centre.
    pub fn icon(&self, rest: Rect) -> Rect {
        let c = rest.center();
        Rect::from_center_size(egui::pos2(c.x, self.map(c.y)), rest.size() * self.scale(c.y))
    }

    /// A row laid out at `rest`, as drawn: where it answers the pointer.
    /// Rows drawn this way meet edge to edge, as they are laid out.
    pub fn row(&self, rest: Rect) -> Rect {
        Rect::from_x_y_ranges(rest.x_range(), self.map(rest.top())..=self.map(rest.bottom()))
    }

    /// This frame's Dock for the server list shown in `rail`, or None while
    /// it rests. `on` is false when the theme has no Dock or a server is
    /// being dragged.
    pub fn update(ui: &Ui, rail: Rect, on: bool) -> Option<Dock> {
        let id = egui::Id::new("server_dock");
        let pointer = ui.ctx().pointer_hover_pos().filter(|_| on && ui.rect_contains_pointer(rail));
        if let Some(p) = pointer {
            ui.data_mut(|d| d.insert_temp(id, p.y));
        }
        let ease = if crate::ui::REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed) { 0.0 } else { EASE };
        let t = ui.ctx().animate_bool_with_time(id, pointer.is_some(), ease);
        if t <= 0.0 {
            return None;
        }
        // Eased at both ends, like the Dock's own.
        let amount = t * t * (3.0 - 2.0 * t);
        let y = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(rail.center().y);
        Some(Dock::new(y, rail.top(), amount))
    }

    /// The Dock the server list set for this frame.
    pub fn current(ctx: &egui::Context) -> Option<Dock> {
        ctx.data(|d| d.get_temp::<Option<Dock>>(egui::Id::new("server_dock_frame"))).flatten()
    }

    pub fn set_current(ctx: &egui::Context, dock: Option<Dock>) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("server_dock_frame"), dock));
    }
}

/// The size an icon grown `scale` times has its glyphs, letters and
/// pictures made at: the next quarter step up (1, 1.25 or 1.5). Made at
/// about the size they're shown, they stay sharp, and there are only a few
/// sizes of each (not one for every step of the magnification).
pub fn sharp_step(scale: f32) -> f32 {
    (scale.max(1.0) * 4.0).ceil() / 4.0
}

/// Paints what `paint` draws for an icon at `rest` grown onto `drawn`. Its
/// shapes are moved and grown as drawn; text (glyphs and a server's
/// letters) is laid out again at [`sharp_step`] times its size and shrunk
/// to fit, so it isn't blown up from small pixels. A picture in it should
/// be loaded at `sharp_step` times its size for the same reason. The list's
/// clip stays as it is; a tighter clip of the icon's own (a server's letters
/// are cut off at its tile) grows and moves with it, inside the list's.
pub fn scaled<R>(ui: &mut Ui, rest: Rect, drawn: Rect, paint: impl FnOnce(&mut Ui) -> R) -> R {
    if drawn == rest {
        return paint(ui);
    }
    let s = drawn.width() / rest.width().max(1.0);
    let transform = TSTransform::new(drawn.center().to_vec2() - rest.center().to_vec2() * s, s);
    let step = sharp_step(s);
    // (A handle of their own: laying text out takes the fonts' lock, not the context's.)
    let fonts = ui.fonts(|f| f.clone());
    let layer = ui.layer_id();
    let list_clip = ui.clip_rect();
    let start = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0));
    let out = paint(ui);
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in start..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |clipped| {
                match &mut clipped.shape {
                    egui::Shape::Text(text) if step > 1.0 => {
                        text.galley = fonts.layout_job(bigger(&text.galley.job, step));
                        // Where `transform` puts it, at `step` times the size already.
                        let shrink = s / step;
                        let at = transform * text.pos;
                        let pos = text.pos;
                        clipped.shape.transform(TSTransform::new(at.to_vec2() - pos.to_vec2() * shrink, shrink));
                    }
                    shape => shape.transform(transform),
                }
                if clipped.clip_rect != list_clip {
                    clipped.clip_rect = (transform * clipped.clip_rect).intersect(list_clip);
                }
            });
        }
    });
    out
}

/// `job` laid out `step` times as big.
fn bigger(job: &egui::text::LayoutJob, step: f32) -> egui::text::LayoutJob {
    let mut job = job.clone();
    for section in &mut job.sections {
        section.leading_space *= step;
        section.format.font_id.size *= step;
        section.format.extra_letter_spacing *= step;
        section.format.line_height = section.format.line_height.map(|h| h * step);
    }
    job.wrap.max_width *= step;
    job.first_row_min_height *= step;
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The server list: 40 px icons, one every 48 px, from the top.
    fn icon(row: usize) -> Rect {
        Rect::from_min_size(egui::pos2(16.0, row as f32 * 48.0), egui::vec2(40.0, 40.0))
    }

    #[test]
    fn the_top_stays_and_the_spot_is_under_the_pointer() {
        for p in [5.0, 60.0, 200.0, 333.0, 470.0] {
            let d = Dock::new(p, 0.0, 1.0);
            assert!(d.map(0.0).abs() < 1e-4);
            assert!((d.map(d.at) - p).abs() < 0.01, "pointer {p}: drawn at {}", d.map(d.at));
            assert!((d.scale(d.at) - MAX).abs() < 1e-5);
        }
        // Far below, rows have moved down by everything that grew.
        let d = Dock::new(300.0, 0.0, 1.0);
        assert!((d.map(2000.0) - (2000.0 + GROWTH)).abs() < 0.01);
    }

    #[test]
    fn rows_keep_their_order_and_never_overlap() {
        for p in (0..480).map(|i| i as f32) {
            let d = Dock::new(p, 0.0, 1.0);
            let mut last_bottom = f32::MIN;
            for row in 0..10 {
                let drawn = d.icon(icon(row));
                assert!(drawn.top() >= last_bottom, "row {row} overlaps the one above with the pointer at {p}");
                last_bottom = drawn.bottom();
            }
        }
    }

    #[test]
    fn what_is_under_the_pointer_is_what_gets_clicked() {
        for p in (0..470).map(|i| i as f32 + 0.5) {
            let d = Dock::new(p, 0.0, 1.0);
            let rows: Vec<Rect> = (0..12).map(|r| d.row(Rect::from_min_size(egui::pos2(0.0, r as f32 * 48.0), egui::vec2(72.0, 48.0)))).collect();
            let hit = rows.iter().position(|r| (r.top()..r.bottom()).contains(&p)).expect("a row under the pointer");
            // Over an icon as drawn, it's that icon's row that answers.
            if let Some(under) = (0..12).find(|i| (d.icon(icon(*i)).top()..d.icon(icon(*i)).bottom()).contains(&p)) {
                assert_eq!(hit, under, "pointer at {p}");
            }
        }
    }

    #[test]
    fn at_rest_nothing_moves() {
        let d = Dock::new(120.0, 0.0, 0.0);
        assert_eq!(d.icon(icon(3)), icon(3));
    }

    #[test]
    fn grown_icons_are_made_at_a_few_sizes_at_least_as_big() {
        for (scale, step) in [(1.0, 1.0), (1.01, 1.25), (1.25, 1.25), (1.3, 1.5), (MAX, MAX)] {
            assert_eq!(sharp_step(scale), step, "{scale}");
        }
    }
}
