//! The grey stand-in messages Discord shows where history hasn't loaded yet:
//! above the oldest message while there is more, and in a channel opening
//! for the first time. Discord web draws them (modules 114212 and 730276,
//! read 2026-12-02) as random groups of one to four lines, each group with
//! a round avatar, a name blob and a line blob per message, and a few groups
//! carrying an attachment box. The block's height is decided up front, so
//! the list doesn't move when it's replaced by real messages.
//!
//! RustCord adds a soft shine sweeping across the blobs while they show
//! (Discord web's are still; off with Reduced Motion).
//!
//! The same stand-ins fill the other lists that wait on Discord (pins, the
//! inbox, search results), and lists of people and forum posts get their own
//! (Discord's member placeholder: 44 px rows of a round avatar and a 14 px
//! name bar under a 12 px heading bar 40 % wide), so nothing shows a spinner
//! where a skeleton fits.

use eframe::egui::{self, epaint, pos2, vec2, Color32, Pos2, Rect, Shape, Stroke, Ui};

/// Discord's default chat text size, which its placeholder sizes are for.
const FONT_DEFAULT: f32 = 16.0;

/// One group of placeholder messages.
#[derive(Clone, Debug)]
struct Group {
    /// Width of each message's line blob (rem × 16, before scaling).
    lines: Vec<f32>,
    /// The name blob's width (the same units) and strength.
    name_w: f32,
    name_alpha: f32,
    /// An attachment box under one of the messages: (which, size in px).
    attachment: Option<(usize, egui::Vec2)>,
}

/// A block of placeholder messages and the height it takes.
#[derive(Clone, Debug)]
pub struct Placeholder {
    groups: Vec<Group>,
    /// The chat text size and group spacing it was made for.
    font: f32,
    spacing: f32,
    pub height: f32,
}

/// A small, fast, seeded random source (SplitMix64): the same channel gets
/// the same stand-ins every time it's drawn.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A whole number in `lo..=hi`, as lodash's `random(lo, hi)`.
    fn int(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }

    /// A number in `lo..hi`.
    fn float(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() >> 40) as f32 / (1u64 << 24) as f32 * (hi - lo)
    }
}

impl Placeholder {
    /// Discord's `generateMessageSpecs` for a window `window_h` tall, at
    /// chat text size `font` and group spacing `spacing` (cozy messages):
    /// 10 to 30 groups for the window's height (87 % of them in cozy mode),
    /// one to four messages each, and an attachment for about every fourth
    /// group.
    pub fn generate(seed: u64, window_h: f32, font: f32, spacing: f32) -> Self {
        let mut rng = Rng(seed);
        let r = font / FONT_DEFAULT;
        let room = (window_h - 145.0).max(400.0);
        let per_screen = ((1.05 * (room / (91.0 * r)).ceil()).ceil()).clamp(10.0, 30.0);
        let count = (0.87 * per_screen).round().max(1.0) as usize;
        let attachments = ((count as f32 / 30.0 * 8.0).round() as usize).clamp(1, count);
        let mut height = 0.0;
        let mut groups: Vec<Group> = (0..count)
            .map(|_| {
                let n = rng.int(1, 4) as usize;
                height += spacing * r + 44.0 * r + (n - 1) as f32 * 22.0 * r;
                Group::with_lines(n)
            })
            .collect();
        // Attachments go to groups picked at random, one each.
        let mut free: Vec<usize> = (0..count).collect();
        for _ in 0..attachments {
            let size = vec2(rng.int(140, 400) as f32, rng.int(100, 320) as f32);
            let g = free.remove(rng.int(0, free.len() as u32 - 1) as usize);
            let n = groups[g].lines.len();
            groups[g].attachment = Some((rng.int(0, n as u32 - 1) as usize, size));
            height += size.y + 6.0 * r;
        }
        for g in &mut groups {
            g.name_w = rng.int(80, 120) as f32;
            g.name_alpha = rng.float(0.1, 0.2);
            for w in &mut g.lines {
                *w = rng.int(120, 320) as f32;
            }
        }
        Self { groups, font, spacing, height }
    }

    /// Whether it was made for this text size and spacing.
    pub fn fits(&self, font: f32, spacing: f32) -> bool {
        self.font == font && self.spacing == spacing
    }

    /// Paints it with its top-left at `at`, in the chat's text colour
    /// `ink`; only what's inside the painter's clip. `shine` is the time,
    /// for the sweeping highlight (None: still). Returns whether any of it
    /// was on screen.
    pub fn paint(&self, ui: &Ui, at: Pos2, width: f32, ink: Color32, shine: Option<f64>) -> bool {
        let r = self.font / FONT_DEFAULT;
        let clip = ui.clip_rect();
        let mut shapes = Vec::new();
        let tint = |alpha: f32| ink.gamma_multiply(alpha);
        let blob = |x: f32, y: f32, w: f32, alpha: f32| Shape::rect_filled(Rect::from_min_size(pos2(x, y + 3.0 * r), vec2(w * r, 16.0 * r)), 8.0 * r, tint(alpha));
        let mut y = at.y;
        let left = at.x + 72.0 * r;
        for g in &self.groups {
            y += self.spacing * r;
            let group_top = y;
            let group_h = 44.0 * r + (g.lines.len() - 1) as f32 * 22.0 * r + g.attachment.map_or(0.0, |(_, s)| s.y + 6.0 * r);
            if group_top > clip.bottom() {
                break;
            }
            if group_top + group_h < clip.top() {
                y += group_h;
                continue;
            }
            // The avatar (40 px at most) and the name, then a line per message.
            let avatar = (40.0 * r).min(40.0);
            shapes.push(Shape::circle_filled(pos2(at.x + 16.0 * r + avatar / 2.0, y + 4.0 * r + avatar / 2.0), avatar / 2.0, tint(0.08)));
            shapes.push(blob(left, y, g.name_w, g.name_alpha));
            y += 22.0 * r;
            for (i, w) in g.lines.iter().enumerate() {
                shapes.push(blob(left, y, w.min((width - 88.0 * r).max(40.0) / r), 0.06));
                y += 22.0 * r;
                if let Some((_, size)) = g.attachment.filter(|(at_line, _)| *at_line == i) {
                    let w = size.x.min((width - 88.0 * r).max(40.0));
                    shapes.push(Shape::rect_filled(Rect::from_min_size(pos2(left, y + 4.0 * r), vec2(w, size.y)), 6.0, tint(0.03)));
                    y += size.y + 6.0 * r;
                }
            }
        }
        if shapes.is_empty() {
            return false;
        }
        match shine {
            None => ui.painter().extend(shapes),
            Some(time) => {
                ui.painter().add(shine_mesh(ui, shapes, at.x, width, time));
            }
        }
        true
    }
}

impl Group {
    fn with_lines(n: usize) -> Self {
        Self { lines: vec![0.0; n], name_w: 0.0, name_alpha: 0.0, attachment: None }
    }
}

/// The shine's clock for skeletons painted now: `None` with Reduced Motion.
pub fn shine_clock(ui: &Ui) -> Option<f64> {
    (!super::REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed)).then(|| ui.input(|i| i.time))
}

/// Paints skeleton `shapes` spanning `left..left + width`, shining when
/// `shine` is set, and asks for the next frame (30 a second) while the
/// shine moves and RustCord is in front.
fn paint_blobs(ui: &Ui, shapes: Vec<Shape>, left: f32, width: f32, shine: Option<f64>) {
    if shapes.is_empty() {
        return;
    }
    match shine {
        None => ui.painter().extend(shapes),
        Some(time) => {
            ui.painter().add(shine_mesh(ui, shapes, left, width, time));
            if super::animating() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            }
        }
    }
}

/// Stand-in messages filling `height` of `ui` (a popout's list while it
/// loads: pins, the inbox, search results), seeded by `seed`.
pub fn message_block(ui: &mut Ui, seed: u64, height: f32, ink: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    let block = Placeholder::generate(seed, ui.ctx().screen_rect().height(), FONT_DEFAULT, 16.0);
    let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(r));
    clipped.set_clip_rect(ui.clip_rect().intersect(r));
    let shine = shine_clock(ui);
    if block.paint(&clipped, pos2(r.left(), r.top() - 16.0), r.width(), ink, shine) && shine.is_some() && super::animating() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// Stand-in people filling `ui` while a list of them loads: 44 px rows of
/// an `avatar`-wide circle 16 px in and a name bar 12 px after it, lined up
/// with the real rows; under a heading bar for the member list.
pub fn user_rows(ui: &mut Ui, seed: u64, ink: Color32, avatar: f32, heading: bool) {
    let most = ui.ctx().screen_rect().height().max(44.0 * 4.0);
    let height = ui.available_height().clamp(44.0 * 4.0, most);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let mut rng = Rng(seed);
    let tint = |alpha: f32| ink.gamma_multiply(alpha);
    let mut shapes = Vec::new();
    let mut y = r.top();
    if heading {
        // (The member list's "Role — 3": 20 px above, 18 tall, 4 below.)
        shapes.push(Shape::rect_filled(Rect::from_min_size(pos2(r.left() + 16.0, y + 23.0), vec2((r.width() - 32.0) * 0.4, 12.0)), 8.0, tint(0.1)));
        y += 20.0 + 18.0 + 4.0;
    }
    let name_x = r.left() + 16.0 + avatar + 12.0;
    while y < r.bottom() {
        let mid = y + 22.0;
        shapes.push(Shape::circle_filled(pos2(r.left() + 16.0 + avatar / 2.0, mid), avatar / 2.0, tint(0.08)));
        let w = rng.float(0.35, 0.75) * (r.right() - 16.0 - name_x);
        shapes.push(Shape::rect_filled(Rect::from_min_size(pos2(name_x, mid - 7.0), vec2(w, 14.0)), 8.0, tint(rng.float(0.08, 0.14))));
        y += 44.0;
    }
    paint_blobs(ui, shapes, r.left(), r.width(), shine_clock(ui));
}

/// `rows` stand-in lines of text, 28 px apart (a settings page, a dialog or
/// a profile tab whose data is on its way).
pub fn text_rows(ui: &mut Ui, seed: u64, ink: Color32, rows: usize) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, rows as f32 * 28.0), egui::Sense::hover());
    let mut rng = Rng(seed);
    let shapes = (0..rows)
        .map(|i| {
            let bar = Rect::from_min_size(pos2(r.left(), r.top() + 7.0 + i as f32 * 28.0), vec2(w * rng.float(0.35, 0.9), 14.0));
            Shape::rect_filled(bar, 7.0, ink.gamma_multiply(rng.float(0.06, 0.12)))
        })
        .collect();
    paint_blobs(ui, shapes, r.left(), r.width(), shine_clock(ui));
}

/// `count` stand-in tiles of `tile`, `gap` apart, wrapping to the width
/// (soundboard sounds, apps, shop items on their way).
pub fn tiles(ui: &mut Ui, ink: Color32, tile: egui::Vec2, gap: f32, count: usize, rounding: f32) {
    let w = ui.available_width();
    let per_row = (((w + gap) / (tile.x + gap) + 1e-3).floor() as usize).max(1);
    let rows = count.div_ceil(per_row);
    let (r, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (tile.y + gap) - gap), egui::Sense::hover());
    let shapes = (0..count)
        .map(|i| {
            let at = r.min + vec2((i % per_row) as f32 * (tile.x + gap), (i / per_row) as f32 * (tile.y + gap));
            Shape::rect_filled(Rect::from_min_size(at, tile), rounding, ink.gamma_multiply(0.06))
        })
        .collect();
    paint_blobs(ui, shapes, r.left(), r.width(), shine_clock(ui));
}

/// One stand-in box of `size` (a picture or a card on its way).
pub fn block(ui: &mut Ui, size: egui::Vec2, ink: Color32, rounding: f32) {
    let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    paint_blobs(ui, vec![Shape::rect_filled(r, rounding, ink.gamma_multiply(0.06))], r.left(), r.width(), shine_clock(ui));
}

/// A stand-in name, `width` wide, centred on `left_mid` (a voice user whose
/// name hasn't arrived).
pub fn name_bar(ui: &Ui, left_mid: Pos2, width: f32, ink: Color32) {
    let bar = Rect::from_min_size(pos2(left_mid.x, left_mid.y - 6.0), vec2(width, 12.0));
    paint_blobs(ui, vec![Shape::rect_filled(bar, 6.0, ink.gamma_multiply(0.12))], bar.left(), bar.width(), shine_clock(ui));
}

/// `count` stand-in forum post cards (the list layout's 102 px card: a
/// title bar, a line of the first message, and the footer), 16 px apart.
pub fn post_cards(ui: &mut Ui, seed: u64, count: usize, ink: Color32, border: Color32) {
    let mut rng = Rng(seed);
    let tint = |alpha: f32| ink.gamma_multiply(alpha);
    let mut shapes = Vec::new();
    let (mut left, mut width) = (0.0f32, 0.0f32);
    for i in 0..count {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 102.0), egui::Sense::hover());
        (left, width) = (rect.left(), rect.width());
        ui.painter().rect_stroke(rect, 12.0, Stroke::new(1.0_f32, border));
        let inner = rect.width() - 22.0;
        let x = rect.left() + 11.0;
        let blob = |y: f32, w: f32, h: f32, alpha: f32| Shape::rect_filled(Rect::from_min_size(pos2(x, y), vec2(w, h)), h / 2.0, tint(alpha));
        shapes.push(blob(rect.top() + 15.0, inner * rng.float(0.35, 0.6), 18.0, 0.12));
        shapes.push(blob(rect.top() + 47.0, inner * rng.float(0.5, 0.85), 14.0, 0.07));
        shapes.push(blob(rect.top() + 73.0, 72.0, 14.0, 0.06));
        if i + 1 < count {
            ui.add_space(16.0);
        }
    }
    paint_blobs(ui, shapes, left, width, shine_clock(ui));
}

/// How long one sweep of the shine takes, and how wide its bright part is.
const SHINE_PERIOD: f64 = 1.8;
const SHINE_WIDTH: f32 = 110.0;
/// How much brighter the blobs get at the shine's middle.
const SHINE_GAIN: f32 = 1.6;

/// The shapes as one mesh whose corners are brightened where the shine
/// passes: a soft band moving left to right.
fn shine_mesh(ui: &Ui, shapes: Vec<Shape>, left: f32, width: f32, time: f64) -> Shape {
    let ctx = ui.ctx();
    let options = ctx.tessellation_options(|o| *o);
    let mut tessellator = epaint::Tessellator::new(ctx.pixels_per_point(), options, ctx.fonts(|f| f.font_image_size()), Vec::new());
    let mut mesh = epaint::Mesh::default();
    for shape in shapes {
        tessellator.tessellate_shape(shape, &mut mesh);
    }
    let span = width + 4.0 * SHINE_WIDTH;
    let centre = left - 2.0 * SHINE_WIDTH + (time.rem_euclid(SHINE_PERIOD) / SHINE_PERIOD) as f32 * span;
    for v in &mut mesh.vertices {
        let d = (v.pos.x - centre) / SHINE_WIDTH;
        let gain = 1.0 + SHINE_GAIN * (-d * d).exp();
        let c = v.color;
        let lift = |x: u8| (x as f32 * gain).min(255.0) as u8;
        // (Premultiplied: colour and alpha scale together.)
        v.color = Color32::from_rgba_premultiplied(lift(c.r()), lift(c.g()), lift(c.b()), lift(c.a()));
    }
    Shape::mesh(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_channel_same_stand_ins() {
        let a = Placeholder::generate(42, 900.0, 16.0, 16.0);
        let b = Placeholder::generate(42, 900.0, 16.0, 16.0);
        assert_eq!(a.height, b.height);
        assert_eq!(a.groups.len(), b.groups.len());
    }

    #[test]
    fn sized_like_discords() {
        // A 900 px window: ceil(755 / 91) = 9 → ceil(9.45) = 10 groups, 87 %
        // of them (9), and one attachment for every ~4 groups (2).
        let p = Placeholder::generate(7, 900.0, 16.0, 16.0);
        assert_eq!(p.groups.len(), 9);
        assert_eq!(p.groups.iter().filter(|g| g.attachment.is_some()).count(), 2);
        assert!(p.groups.iter().all(|g| (1..=4).contains(&g.lines.len())));
        // Height: each group's spacing, first message (44) and the rest (22),
        // plus each attachment and its 6 px.
        let expect: f32 = p.groups.iter().map(|g| 16.0 + 44.0 + (g.lines.len() - 1) as f32 * 22.0 + g.attachment.map_or(0.0, |(_, s)| s.y + 6.0)).sum();
        assert!((p.height - expect).abs() < 0.01, "{} vs {expect}", p.height);
        // A tall window gets more, up to 30 × 87 %.
        assert_eq!(Placeholder::generate(7, 5000.0, 16.0, 16.0).groups.len(), 26);
    }

    #[test]
    fn widths_stay_in_discords_ranges() {
        let p = Placeholder::generate(99, 1200.0, 16.0, 16.0);
        for g in &p.groups {
            assert!((80.0..=120.0).contains(&g.name_w));
            assert!((0.1..0.2).contains(&g.name_alpha));
            assert!(g.lines.iter().all(|w| (120.0..=320.0).contains(w)));
            if let Some((i, s)) = g.attachment {
                assert!(i < g.lines.len() && (140.0..=400.0).contains(&s.x) && (100.0..=320.0).contains(&s.y));
            }
        }
    }
}
