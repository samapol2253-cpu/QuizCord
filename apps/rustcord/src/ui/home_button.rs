//! The Home (Direct Messages) button at the top of the server list:
//! RustCord's logo on a tile that stands out from it in every state.
//!
//! Discord puts its white logo on a grey tile that turns blurple. RustCord's
//! logo is orange with black eyes, about as light as blurple, so the tile
//! never takes the theme's accent: on blurple (or a theme's own orange) the
//! logo would all but disappear. [`TILE`] picks the tile, in one place.

use crate::style::Theme;
use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, Ui};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// RustCord's logo (assets/icon-256.png).
const LOGO: &[u8] = include_bytes!("../../assets/icon-256.png");

/// The logo's box on the 40 px tile (Discord's logo is 24 px there too).
const LOGO_SIZE: f32 = 24.0;

/// The tiles behind the logo RustCord can use. ([`TILE`] picks one; the
/// others stay to swap in.)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum Tile {
    /// White while hovered or selected (near-black in the Light theme).
    Inverse,
    /// Royal navy while hovered or selected, orange's opposite on the wheel.
    Night,
    /// Black while hovered or selected, with a faint white edge.
    Ink,
}

/// The tile RustCord uses.
pub const TILE: Tile = Tile::Night;

impl Tile {
    /// The tile's colour: at rest, or hovered / selected (`hot`).
    pub fn fill(self, t: &Theme, hot: bool) -> Color32 {
        if !hot {
            return resting(t);
        }
        match self {
            Tile::Inverse if t.light => Color32::from_rgb(0x1f, 0x20, 0x23),
            Tile::Inverse => Color32::WHITE,
            Tile::Night => Color32::from_rgb(0x09, 0x2a, 0x6c),
            Tile::Ink => Color32::BLACK,
        }
    }

    /// An edge drawn just inside the tile while it's hot, where the fill
    /// alone would melt into a dark rail.
    pub fn edge(self, t: &Theme, hot: bool) -> Option<Color32> {
        (hot && self == Tile::Ink && !t.light).then(|| crate::style::rgba(255, 255, 255, 41))
    }
}

/// The tile at rest: Discord's grey tile, as long as it stays dark enough
/// for the orange (3:1). Over a lighter rail (Ash) it would not, so there a
/// shade darker than the rail instead; over the Light theme's pale rail,
/// white. On see-through glass whatever is behind the window would show
/// through a translucent tile, so there it's solid.
fn resting(t: &Theme) -> Color32 {
    if t.light {
        return Color32::WHITE;
    }
    if t.glass {
        return Color32::from_rgb(0x2b, 0x2b, 0x30);
    }
    let grey = crate::style::rgba(150, 150, 160, 51);
    let under = t.bg_tertiary;
    let k = 1.0 - grey.a() as f32 / 255.0;
    let on = |g: u8, u: u8| (g as f32 + u as f32 * k).round() as u8;
    let landed = Color32::from_rgb(on(grey.r(), under.r()), on(grey.g(), under.g()), on(grey.b(), under.b()));
    if crate::style::luminance(landed) <= 0.05 { grey } else { crate::style::rgba(0, 0, 0, 64) }
}

/// The logo's textures by size in pixels: one per zoom, and the bigger
/// ones the macOS theme's Dock grows it to.
#[derive(Clone, Default)]
struct Textures(Arc<Mutex<HashMap<u32, TextureHandle>>>);

/// The logo `px` pixels square, rasterised the first time it's asked for.
fn logo(ctx: &egui::Context, px: u32) -> Option<TextureHandle> {
    let cache: Textures = ctx.data_mut(|d| d.get_temp_mut_or_default::<Textures>(egui::Id::new("home_logo_textures")).clone());
    let mut textures = cache.0.lock().ok()?;
    if let Some(t) = textures.get(&px) {
        return Some(t.clone());
    }
    let img = image::load_from_memory(LOGO)
        .map_err(|e| log::warn!("home logo: {e}"))
        .ok()?;
    let rgba = if img.width() != px || img.height() != px {
        img.resize_exact(px, px, image::imageops::FilterType::Lanczos3).to_rgba8()
    } else {
        img.to_rgba8()
    };
    let image = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
    let tex = ctx.load_texture(format!("rustcord-logo-{px}"), image, TextureOptions::LINEAR);
    textures.insert(px, tex.clone());
    Some(tex)
}

/// The size the logo is drawn at, in pixels: `scale` (how much the Dock
/// grows the tile) in quarter steps, so the few sizes it passes through are
/// each rasterised once and never scaled up.
fn logo_px(pixels_per_point: f32, scale: f32) -> u32 {
    (LOGO_SIZE * pixels_per_point * super::dock::sharp_step(scale)).round().max(1.0) as u32
}

/// Paint the Home tile at `rest` (as laid out; the Dock's transform, if any,
/// is applied around this), drawn `scale` times its size, `hot` while
/// hovered or selected.
pub fn paint(ui: &Ui, t: &Theme, rest: Rect, scale: f32, hot: bool) {
    super::fill_squircle(ui.painter(), rest, TILE.fill(t, hot));
    if let Some(edge) = TILE.edge(t, hot) {
        ui.painter().add(egui::Shape::closed_line(super::squircle(rest.shrink(0.5)), egui::Stroke::new(1.0_f32, edge)));
    }
    let Some(tex) = logo(ui.ctx(), logo_px(ui.ctx().pixels_per_point(), scale)) else { return };
    let r = ui.painter().round_rect_to_pixels(Rect::from_center_size(rest.center(), egui::vec2(LOGO_SIZE, LOGO_SIZE)));
    ui.painter().image(tex.id(), r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of two opaque colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let lin = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// A translucent fill as it lands on `under`.
    fn over(fill: Color32, under: Color32) -> Color32 {
        let a = fill.a() as f32 / 255.0;
        let mix = |f: u8, u: u8| (f as f32 + u as f32 * (1.0 - a)).round() as u8;
        Color32::from_rgb(mix(fill.r(), under.r()), mix(fill.g(), under.g()), mix(fill.b(), under.b()))
    }

    /// The logo's orange stands out (3:1, WCAG's bar for graphics) from the
    /// tile in every theme, at rest and hot, whatever the accent: the tile
    /// never takes it. (Every tile, so any of them can be swapped in.)
    #[test]
    fn the_tile_contrasts_with_the_logo() {
        let orange = Color32::from_rgb(0xf7, 0x4c, 0x00);
        for tile in [Tile::Inverse, Tile::Night, Tile::Ink] {
            for (base, glass) in [("dark", false), ("ash", false), ("onyx", false), ("light", false), ("dark", true)] {
                for accent in [Color32::from_rgb(0x58, 0x65, 0xf2), orange, Color32::from_rgb(0xff, 0x8c, 0x1a)] {
                    let t = Theme { accent, glass, ..Theme::preset(base) };
                    for hot in [false, true] {
                        let fill = tile.fill(&t, hot);
                        assert_ne!(fill, t.accent);
                        let c = contrast(orange, over(fill, t.bg_tertiary));
                        assert!(c >= 3.0, "{tile:?} {base} glass {glass} hot {hot}: {c:.2}");
                    }
                }
            }
        }
    }

    /// Whole sizes per zoom, quarter steps while the Dock grows it, never
    /// smaller than drawn.
    #[test]
    fn logo_sizes() {
        assert_eq!(logo_px(1.0, 1.0), 24);
        assert_eq!(logo_px(1.25, 1.0), 30);
        assert_eq!(logo_px(1.0, 1.1), 30);
        assert_eq!(logo_px(1.0, 1.5), 36);
        assert_eq!(logo_px(2.0, 1.5), 72);
        for s in [1.0, 1.01, 1.2, 1.26, 1.49, 1.5] {
            assert!(logo_px(1.5, s) as f32 >= 24.0 * 1.5 * s - 0.5, "{s}");
        }
    }

    /// The logo decodes and downscales cleanly with transparent corners.
    #[test]
    fn logo_rasterises() {
        let img = image::load_from_memory(LOGO).unwrap().resize_exact(48, 48, image::imageops::FilterType::Lanczos3).to_rgba8();
        assert_eq!((img.width(), img.height()), (48, 48));
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        assert_eq!(img.get_pixel(24, 24)[3], 255);
    }
}
