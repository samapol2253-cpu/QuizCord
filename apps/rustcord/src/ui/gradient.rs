//! Rounded rects filled like CSS `linear-gradient(<angle>deg, <stops>)`,
//! for Discord's Nitro banners and cards, and shaded point by point for the
//! glows CSS draws with masked gradients.

use eframe::egui::{
    epaint::{tessellator::path::rounded_rectangle, PathShape, PathStroke},
    Color32, Mesh, Painter, Pos2, Rect, Rounding, Vec2,
};

/// Where a point falls along a CSS gradient line: 0 at its start, 1 at its end.
#[derive(Clone, Copy)]
struct Line {
    center: Pos2,
    dir: Vec2,
    len: f32,
}

impl Line {
    /// CSS's line for `rect` at `angle_deg` (0 points up, 90 right): through
    /// the centre, as long as the corners need.
    fn new(rect: Rect, angle_deg: f32) -> Self {
        let (sin, cos) = angle_deg.to_radians().sin_cos();
        let len = (rect.width() * sin.abs() + rect.height() * cos.abs()).max(1.0);
        Self { center: rect.center(), dir: Vec2::new(sin, -cos), len }
    }

    fn at(self, q: Pos2) -> f32 {
        (q - self.center).dot(self.dir) / self.len + 0.5
    }
}

/// Where `q` falls along CSS's gradient line for `rect` at `angle_deg`: 0
/// at its start, 1 at its end (past them outside).
pub fn along(rect: Rect, angle_deg: f32, q: Pos2) -> f32 {
    Line::new(rect, angle_deg).at(q)
}

/// The colour at `t` on the line: each stop's colour up to it, mixed
/// between two stops (in sRGB, like CSS).
fn color_at(stops: &[(f32, Color32)], t: f32) -> Color32 {
    let Some(&(first_at, first)) = stops.first() else { return Color32::TRANSPARENT };
    if t <= first_at {
        return first;
    }
    for w in stops.windows(2) {
        let ((a_at, a), (b_at, b)) = (w[0], w[1]);
        if t <= b_at {
            return a.lerp_to_gamma(b, (t - a_at) / (b_at - a_at).max(1e-6));
        }
    }
    stops.last().map_or(first, |s| s.1)
}

/// `rect`, rounded by `r`, filled with `stops` ((position 0–1, colour), in
/// order) along `angle_deg`. (With translucent stops the outermost pixel
/// comes out a little stronger, where the smoothing hairline lies over it.)
///
/// The shape is cut into one band per pair of stops; across a band the
/// colour changes linearly, so its vertices carry it exactly.
pub fn rounded_rect(p: &Painter, rect: Rect, r: f32, angle_deg: f32, stops: &[(f32, Color32)]) {
    let line = Line::new(rect, angle_deg);
    let mut outline = Vec::new();
    rounded_rectangle(&mut outline, rect, Rounding::same(r));
    let mut mesh = Mesh::default();
    let mut from = f32::NEG_INFINITY;
    for to in stops.iter().map(|s| s.0).chain([f32::INFINITY]) {
        let band = clip(&clip(&outline, |q| line.at(q) - from), |q| to - line.at(q));
        from = to;
        if band.len() < 3 {
            continue;
        }
        let base = mesh.vertices.len() as u32;
        for &q in &band {
            mesh.colored_vertex(q, color_at(stops, line.at(q)));
        }
        for i in 1..band.len() as u32 - 1 {
            mesh.add_triangle(base, base + i, base + i + 1);
        }
    }
    p.add(mesh);
    // A mesh has hard edges: a hairline of the same colours smooths them.
    let mut edge = Vec::new();
    rounded_rectangle(&mut edge, rect.shrink(0.5), Rounding::same((r - 0.5).max(0.0)));
    let stops = stops.to_vec();
    p.add(PathShape { points: edge, closed: true, fill: Color32::TRANSPARENT, stroke: PathStroke::new_uv(1.0_f32, move |_, q| color_at(&stops, line.at(q))) });
}

/// `rect`, rounded by `r`, coloured point by point by `color`: sampled on a
/// `cols` × `rows` grid and mixed linearly in between (a glow CSS draws as a
/// gradient under a radial mask). Cells at the corners are cut to the
/// rounding.
pub fn shaded(p: &Painter, rect: Rect, r: f32, cols: usize, rows: usize, color: impl Fn(Pos2) -> Color32) {
    p.add(shaded_mesh(rect, r, cols, rows, color));
}

fn shaded_mesh(rect: Rect, r: f32, cols: usize, rows: usize, color: impl Fn(Pos2) -> Color32) -> Mesh {
    let mut outline = Vec::new();
    rounded_rectangle(&mut outline, rect, Rounding::same(r));
    let centre = rect.center();
    let mut mesh = Mesh::default();
    let (cols, rows) = (cols.max(1), rows.max(1));
    let at = |i: usize, j: usize| Pos2::new(rect.left() + rect.width() * i as f32 / cols as f32, rect.top() + rect.height() * j as f32 / rows as f32);
    for j in 0..rows {
        for i in 0..cols {
            let cell = Rect::from_min_max(at(i, j), at(i + 1, j + 1));
            let quad = [cell.left_top(), cell.right_top(), cell.right_bottom(), cell.left_bottom()];
            // (Only cells reaching into a corner's square need cutting.)
            let clear = (cell.left() >= rect.left() + r && cell.right() <= rect.right() - r) || (cell.top() >= rect.top() + r && cell.bottom() <= rect.bottom() - r);
            let poly = if clear {
                quad.to_vec()
            } else {
                let mut poly = quad.to_vec();
                for (k, &a) in outline.iter().enumerate() {
                    let edge = outline[(k + 1) % outline.len()] - a;
                    let inside = edge.x * (centre - a).y - edge.y * (centre - a).x;
                    poly = clip(&poly, |q| (edge.x * (q - a).y - edge.y * (q - a).x) * inside.signum());
                    if poly.len() < 3 {
                        break;
                    }
                }
                poly
            };
            if poly.len() < 3 {
                continue;
            }
            let base = mesh.vertices.len() as u32;
            for &q in &poly {
                mesh.colored_vertex(q, color(q));
            }
            for k in 1..poly.len() as u32 - 1 {
                mesh.add_triangle(base, base + k, base + k + 1);
            }
        }
    }
    mesh
}

/// The part of convex polygon `poly` where `side` is 0 or more (one
/// Sutherland–Hodgman step against a straight line).
fn clip(poly: &[Pos2], side: impl Fn(Pos2) -> f32) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(poly.len() + 2);
    for (i, &a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let (sa, sb) = (side(a), side(b));
        if sa >= 0.0 {
            out.push(a);
        }
        if (sa >= 0.0) != (sb >= 0.0) {
            out.push(a + (b - a) * (sa / (sa - sb)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn a_band_stays_between_its_stops() {
        let square = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 10.0), pos2(0.0, 10.0)];
        let band = clip(&clip(&square, |q| q.x - 2.5), |q| 7.5 - q.x);
        assert_eq!(band.len(), 4);
        assert!(band.iter().all(|q| (2.5 - 1e-4..=7.5 + 1e-4).contains(&q.x)));
        // (An open end keeps everything.)
        assert_eq!(clip(&square, |q| q.x - f32::NEG_INFINITY).len(), 4);
    }

    #[test]
    fn a_shaded_corner_stays_inside_the_rounding() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(100.0, 50.0));
        let mesh = shaded_mesh(rect, 16.0, 10, 5, |_| Color32::WHITE);
        assert!(!mesh.indices.is_empty());
        // Nothing beyond the corner's arc (its centre is 16 px in from both edges).
        for v in &mesh.vertices {
            let d = v.pos - pos2(16.0, 16.0);
            assert!(v.pos.x >= 16.0 || v.pos.y >= 16.0 || d.length() <= 16.0 + 1e-3, "{:?}", v.pos);
        }
    }

    #[test]
    fn css_angles_run_the_css_way() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(200.0, 100.0));
        // 90deg: left to right; 180deg: top to bottom.
        let right = Line::new(rect, 90.0);
        assert!(right.at(pos2(0.0, 50.0)).abs() < 1e-4 && (right.at(pos2(200.0, 50.0)) - 1.0).abs() < 1e-4);
        let down = Line::new(rect, 180.0);
        assert!(down.at(pos2(100.0, 0.0)).abs() < 1e-4 && (down.at(pos2(100.0, 100.0)) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn colours_hold_past_the_ends_and_mix_between_stops() {
        let (a, b) = (Color32::from_rgb(0, 0, 0), Color32::from_rgb(200, 100, 50));
        let stops = [(0.25, a), (0.75, b)];
        assert_eq!(color_at(&stops, 0.0), a);
        assert_eq!(color_at(&stops, 1.0), b);
        assert_eq!(color_at(&stops, 0.5), Color32::from_rgb(100, 50, 25));
    }
}
