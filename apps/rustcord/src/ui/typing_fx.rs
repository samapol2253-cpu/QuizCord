//! Typing effects (RustCord's own, not Discord's): the letters of the message
//! box move as you type and can have their own colours. Only the box you type
//! in: what you send looks normal to everyone.
//!
//! The box's own text is laid out invisible and its glyph quads are painted
//! again here, moved and recoloured. Nothing runs (and nothing repaints) while
//! the effects are off or the text is at rest.

use eframe::egui::{self, pos2, vec2, Color32, Pos2, Vec2};
use std::sync::{Arc, Mutex};

pub const ANIMATIONS: [&str; 7] = ["Off", "Bounce", "Wave", "Ripple", "Shake", "Pop", "Drop"];
pub const COLOR_MODES: [&str; 4] = ["Theme default", "Solid", "Gradient", "Animated"];
pub const COLOR_ANIMS: [&str; 3] = ["Rainbow", "Flowing gradient", "Pulse"];

/// A gradient runs from the first colour to the second and back over this many px.
const SPAN: f32 = 320.0;

#[derive(Clone, Copy, PartialEq)]
pub struct Style {
    /// Index into [`ANIMATIONS`].
    pub anim: u8,
    /// Index into [`COLOR_MODES`].
    pub color: u8,
    /// Index into [`COLOR_ANIMS`].
    pub color_anim: u8,
    pub a: Color32,
    pub b: Color32,
}

impl Style {
    pub fn from_prefs(p: &crate::features::LocalPrefs) -> Self {
        let c = |v: [u8; 3]| Color32::from_rgb(v[0], v[1], v[2]);
        Self { anim: p.typing_animation, color: p.typing_color_mode, color_anim: p.typing_color_anim, a: c(p.typing_color_a), b: c(p.typing_color_b) }
    }

    pub fn active(&self) -> bool {
        self.anim != 0 || self.color != 0
    }
}

/// What the box held last frame, when each character was typed and where the
/// last edit was.
#[derive(Default)]
pub struct State {
    seen: bool,
    text: Vec<char>,
    births: Vec<f64>,
    last: f64,
    caret: usize,
}

impl State {
    pub fn update(&mut self, text: &str, now: f64) {
        if self.seen && self.text.iter().copied().eq(text.chars()) {
            return;
        }
        let new: Vec<char> = text.chars().collect();
        if !self.seen {
            // A draft that was already there: nothing was typed just now.
            self.seen = true;
            self.births = vec![f64::MIN; new.len()];
            self.text = new;
            return;
        }
        let pre = self.text.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let most = self.text.len().min(new.len()) - pre;
        let suf = self.text.iter().rev().zip(new.iter().rev()).take(most).take_while(|(a, b)| a == b).count();
        let mut births = Vec::with_capacity(new.len());
        births.extend_from_slice(&self.births[..pre]);
        births.extend(std::iter::repeat(now).take(new.len() - pre - suf));
        births.extend_from_slice(&self.births[self.text.len() - suf..]);
        self.caret = new.len() - suf;
        self.last = now;
        self.text = new;
        self.births = births;
    }

    /// Forget everything (the settings preview starts its sentence again).
    pub fn clear(&mut self) {
        *self = Self { seen: true, ..Default::default() };
    }
}

pub fn state(ctx: &egui::Context, id: egui::Id) -> Arc<Mutex<State>> {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<State>>>(id.with("typing_fx")).clone())
}

/// One frame of the effects over one text.
pub struct Fx<'a> {
    pub style: Style,
    pub state: &'a State,
    pub now: f64,
    /// False with Reduced Motion, or while RustCord isn't the focused window:
    /// colours stay, nothing moves.
    pub motion: bool,
}

impl Fx<'_> {
    /// Seconds since the last keystroke.
    fn age(&self) -> f32 {
        (self.now - self.state.last) as f32
    }

    /// 1 while typing, fading out over about a second after the last key.
    fn energy(&self) -> f32 {
        let a = self.age();
        if a < 0.15 {
            1.0
        } else {
            (-(a - 0.15) * 4.0).exp()
        }
    }

    /// Is anything still moving (so: draw another frame)?
    pub fn moving(&self) -> bool {
        if !self.motion || !self.state.seen || self.state.last == 0.0 {
            return false;
        }
        match self.style.anim {
            1..=4 => self.age() < 1.4,
            5 | 6 => self.age() < 0.4,
            _ => false,
        }
    }

    /// Do the colours change over time?
    pub fn cycling(&self) -> bool {
        self.motion && self.style.color == 3
    }

    /// Character `i`'s offset, scale and opacity.
    pub fn transform(&self, i: usize) -> (Vec2, f32, f32) {
        let still = (Vec2::ZERO, 1.0, 1.0);
        if !self.moving() {
            return still;
        }
        // (Wrapped before the cast: an f32 of the raw clock loses its
        // fractions after a few days open and the letters stutter.)
        let t = (self.now % 1000.0) as f32;
        let n = i as f32;
        let e = self.energy();
        let born = || (self.now - self.state.births.get(i).copied().unwrap_or(f64::MIN)).min(10.0) as f32;
        match self.style.anim {
            // Bounce: the letters hop, one after another.
            1 => (vec2(0.0, -(t * 13.0 - n * 0.55).sin().abs() * 5.0 * e), 1.0, 1.0),
            // Wave: a sine runs through the line.
            2 => (vec2(0.0, (t * 9.0 - n * 0.5).sin() * 3.5 * e), 1.0, 1.0),
            // Ripple: each key sends a ring out from the caret.
            3 => {
                let age = self.age();
                let d = (n - self.state.caret as f32 + 0.5).abs();
                let front = age * 42.0;
                if d > front {
                    return still;
                }
                let amp = 5.5 * (-age * 3.2).exp() * (-d * 0.05).exp();
                (vec2(0.0, -amp * ((front - d) * 0.75).sin()), 1.0, 1.0)
            }
            // Shake: every letter rattles on its own.
            4 => {
                let step = (t * 32.0) as u32;
                let h = |salt: u32| {
                    let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ step.wrapping_mul(0x85EB_CA6B) ^ salt;
                    x ^= x >> 15;
                    x = x.wrapping_mul(0x2C1B_3C6D);
                    x ^= x >> 12;
                    (x & 0xFFFF) as f32 / 32767.5 - 1.0
                };
                (vec2(h(1) * 2.2 * e, h(2) * 2.2 * e), 1.0, 1.0)
            }
            // Pop: a new letter grows in, a little too far, and settles.
            5 => {
                let p = (born() / 0.28).clamp(0.0, 1.0);
                if p >= 1.0 {
                    return still;
                }
                let q = p - 1.0;
                let back = 1.0 + 3.2 * q * q * q + 2.2 * q * q;
                (Vec2::ZERO, 0.35 + 0.65 * back, (p * 3.0).min(1.0))
            }
            // Drop: a new letter falls into place.
            6 => {
                let p = (born() / 0.3).clamp(0.0, 1.0);
                if p >= 1.0 {
                    return still;
                }
                let ease = 1.0 - (1.0 - p).powi(3);
                (vec2(0.0, -16.0 * (1.0 - ease)), 1.0, p)
            }
            _ => still,
        }
    }

    /// The colour at `x` px into the text (`base`: the theme's text colour).
    pub fn color(&self, x: f32, base: Color32) -> Color32 {
        let s = &self.style;
        let t = if self.motion { (self.now % 3600.0) as f32 } else { 0.0 };
        // 0 → 1 → 0 as `v` grows by 1.
        let tri = |v: f32| 1.0 - (v.rem_euclid(1.0) * 2.0 - 1.0).abs();
        match s.color {
            1 => s.a,
            2 => mix(s.a, s.b, tri(x / (SPAN * 2.0))),
            3 => match s.color_anim {
                0 => egui::ecolor::Hsva::new((x / (SPAN * 1.5) - t * 0.22).rem_euclid(1.0), 0.62, 1.0, 1.0).into(),
                1 => mix(s.a, s.b, tri(x / (SPAN * 2.0) - t * 0.3)),
                _ => mix(s.a, s.b, 0.5 - 0.5 * (t * 2.6).cos()),
            },
            _ => base,
        }
    }

    /// Paint `galley`'s glyphs at `pos`, moved and coloured. `skip`: character
    /// ranges (first, count) that aren't text (the gaps emoji pictures go in).
    ///
    /// The letters go out as a copy of the galley (a text shape), not a mesh
    /// of RustCord's own: a glyph's texture coordinates are font-atlas pixels, and
    /// egui turns them into 0–1 only when it draws the frame, with the atlas
    /// size *then*. A mesh made here had to use the size at this moment, and
    /// when later text in the same frame grew the atlas (lots of new letters
    /// or emoji: heavy use) every letter in the box sampled the wrong place
    /// and turned to garbage until something drew again.
    pub fn paint(&self, painter: &egui::Painter, galley: &Arc<egui::Galley>, pos: Pos2, skip: &[(usize, usize)], base: Color32) {
        let mut moved = (**galley).clone();
        let mut ci = 0;
        for row in &mut moved.rows {
            let range = row.visuals.glyph_vertex_range.clone();
            // Backgrounds and underlines: the text box has drawn them already.
            for (k, v) in row.visuals.mesh.vertices.iter_mut().enumerate() {
                if !range.contains(&k) {
                    v.color = Color32::TRANSPARENT;
                }
            }
            let mut vi = range.start;
            let mut reach = 0.0f32;
            for g in &row.glyphs {
                let i = ci;
                ci += 1;
                if g.uv_rect.is_nothing() {
                    continue;
                }
                if vi + 4 > range.end {
                    break;
                }
                let quad = &mut row.visuals.mesh.vertices[vi..vi + 4];
                vi += 4;
                if skip.iter().any(|&(s, n)| i >= s && i < s + n) {
                    for v in quad.iter_mut() {
                        v.color = Color32::TRANSPARENT;
                    }
                    continue;
                }
                let (offset, scale, alpha) = self.transform(i);
                reach = reach.max(offset.length() + (scale - 1.0).abs() * 16.0);
                // Scaled about the middle of the letter's foot.
                let pivot = pos2((quad[2].pos.x + quad[3].pos.x) / 2.0, quad[2].pos.y);
                for v in quad.iter_mut() {
                    let mut color = self.color(v.pos.x, base);
                    if alpha < 1.0 {
                        color = color.gamma_multiply(alpha);
                    }
                    v.pos = pivot + (v.pos - pivot) * scale + offset;
                    v.color = color;
                }
            }
            if row.ends_with_newline {
                ci += 1;
            }
            // (Rows outside the clip are skipped by these bounds: letters
            // hopping above their line still count.)
            row.visuals.mesh_bounds = row.visuals.mesh_bounds.expand(reach.ceil());
        }
        painter.add(egui::epaint::TextShape::new(pos, Arc::new(moved), base));
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The moved letters go out as a text shape whose glyphs keep their
    /// font-atlas coordinates (egui scales them when it draws), and do move.
    #[test]
    fn paints_moved_text_shape() {
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let galley = ui.painter().layout_no_wrap("hello world".into(), egui::FontId::proportional(16.0), Color32::TRANSPARENT);
                let mut state = State::default();
                state.update("", 0.0);
                state.update("hello world", 10.0);
                let style = Style { anim: 2, color: 1, color_anim: 0, a: Color32::RED, b: Color32::BLUE };
                let fx = Fx { style, state: &state, now: 10.05, motion: true };
                assert!(fx.moving());
                let before = ui.ctx().graphics(|g| g.get(ui.layer_id()).map_or(0, |l| l.all_entries().len()));
                fx.paint(ui.painter(), &galley, pos2(0.0, 0.0), &[], Color32::WHITE);
                ui.ctx().graphics(|g| {
                    if let Some(list) = g.get(ui.layer_id()) {
                        shapes.extend(list.all_entries().skip(before).map(|c| c.shape.clone()));
                    }
                });
                let egui::Shape::Text(text) = shapes.last().expect("painted").clone() else { panic!("not a text shape") };
                let (old, new) = (&galley.rows[0].visuals.mesh.vertices, &text.galley.rows[0].visuals.mesh.vertices);
                assert_eq!(old.len(), new.len());
                assert!(old.iter().zip(new).all(|(a, b)| a.uv == b.uv), "uv stays in atlas pixels");
                assert!(old.iter().zip(new).any(|(a, b)| a.pos != b.pos), "letters move");
                assert!(new.iter().all(|v| v.color == Color32::RED || v.color.a() == 0));
            });
        });
    }
}
