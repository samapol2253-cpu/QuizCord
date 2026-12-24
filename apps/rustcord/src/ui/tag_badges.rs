//! Server Tag badges: Discord's 16x16 pixel art, tinted the way Discord
//! tints it, drawn without asking the CDN for an image.
//!
//! A badge has shades of a primary and (some) a secondary colour. A server
//! picks those two colours; each shade is the picked colour moved to a
//! luminance between the shade's own and the picked colour's (Discord does
//! this with chroma.js; `with_luminance` is its `luminance` setter).

use eframe::egui::{self, Color32, ColorImage, Painter, Rect, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct Badge {
    pub kind: u8,
    /// Discord's name for it ("WATER_DROP").
    #[cfg_attr(not(test), allow(dead_code))]
    pub name: &'static str,
    /// How many colours can be chosen: 1 (primary) or 2 (and an accent).
    pub colors: u8,
    pal: &'static str,
    grid: &'static str,
    /// Checksum of the grid, taken where the art was read.
    #[cfg_attr(not(test), allow(dead_code))]
    sum: u32,
}

const fn b(kind: u8, name: &'static str, colors: u8, pal: &'static str, grid: &'static str, sum: u32) -> Badge {
    Badge { kind, name, colors, pal, grid, sum }
}

include!("tag_badges_data.rs");

/// The badges every server with a tag can use, in Discord's order.
pub const DEFAULT_BADGES: [u8; 10] = [6, 0, 7, 8, 1, 2, 4, 5, 9, 3];

/// Badge packs: the server feature that unlocks one, its name and its badges.
pub const PACKS: [(&str, &str, [u8; 5]); 4] = [
    ("GUILD_TAGS_BADGE_PACK_PETS", "Pet Badge Pack", [21, 22, 23, 24, 25]),
    ("GUILD_TAGS_BADGE_PACK_FLEX", "Flex Badge Pack", [26, 27, 28, 29, 30]),
    ("GUILD_TAGS_BADGE_PACK_PLANT", "Plant Badge Pack", [31, 32, 33, 34, 35]),
    ("GUILD_TAGS_BADGE_PACK_CREEPY_CRAWLIES", "Creepy Crawlies Badge Pack", [36, 37, 38, 39, 40]),
];

/// Discord's colour pairs (primary, secondary), in its order.
pub const PRESETS: [(u32, u32); 13] = [
    (0xff1c90, 0xff7fc0),
    (0xff8f1c, 0xffae77),
    (0xeebe1a, 0xfffc7f),
    (0x32a070, 0x57b59e),
    (0x32839a, 0x71c2d9),
    (0x8a43ff, 0xbd95ff),
    (0x9b3fe5, 0xcc8dff),
    (0x942e8f, 0xd46cb5),
    (0xd14242, 0xff8989),
    (0x814300, 0xa88a6c),
    (0x717224, 0xc3c3c3),
    (0x5d1d47, 0xc58fbb),
    (0x222222, 0xcccccc),
];

pub fn badge(kind: u8) -> Option<&'static Badge> {
    DATA.iter().find(|b| b.kind == kind)
}

// ---- colour ------------------------------------------------------------------

fn channel_luminance(x: f64) -> f64 {
    let x = x / 255.0;
    if x <= 0.03928 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(c: [f64; 3]) -> f64 {
    0.2126 * channel_luminance(c[0]) + 0.7152 * channel_luminance(c[1]) + 0.0722 * channel_luminance(c[2])
}

/// `c` moved to relative luminance `lum`: halfway steps toward black or
/// white until it is there (chroma.js, 20 steps at most).
fn with_luminance(c: [u8; 3], lum: f64) -> [u8; 3] {
    if lum == 0.0 {
        return [0, 0, 0];
    }
    if lum == 1.0 {
        return [255, 255, 255];
    }
    let c = [c[0] as f64, c[1] as f64, c[2] as f64];
    let (mut low, mut high) = if luminance(c) > lum { ([0.0; 3], c) } else { (c, [255.0; 3]) };
    let mut left = 20;
    loop {
        let mid = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0, (low[2] + high[2]) / 2.0];
        let lm = luminance(mid);
        if (lum - lm).abs() < 1e-7 || left == 0 {
            return [mid[0].round() as u8, mid[1].round() as u8, mid[2].round() as u8];
        }
        left -= 1;
        if lm > lum {
            high = mid;
        } else {
            low = mid;
        }
    }
}

fn rgb_of(hex: u32) -> [u8; 3] {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

/// A shade's weights as Discord has them (whole numbers base : tint), from
/// the rounded share stored with the art.
fn weights(share: f64) -> (f64, f64) {
    for tint in 1..=4 {
        for base in 1..=12 {
            if (tint as f64 / (base + tint) as f64 - share).abs() < 2e-5 {
                return (base as f64, tint as f64);
            }
        }
    }
    (1.0 - share, share)
}

/// One palette entry as RGBA (not premultiplied).
fn entry(e: &str, done: &[[u8; 4]], primary: Option<u32>, secondary: Option<u32>) -> [u8; 4] {
    let p: Vec<&str> = e.split(':').collect();
    let hex = |s: &str| {
        let c = rgb_of(u32::from_str_radix(s, 16).unwrap_or(0));
        [c[0], c[1], c[2], 255]
    };
    match p.as_slice() {
        [role @ ("p" | "s"), lum, share, default] => {
            let Some(tint) = (if *role == "p" { primary } else { secondary }) else { return hex(default) };
            let tint = rgb_of(tint);
            let (base, w) = weights(share.parse().unwrap_or(0.25));
            let own: f64 = lum.parse().unwrap_or(0.5);
            let of_tint = luminance([tint[0] as f64, tint[1] as f64, tint[2] as f64]);
            let c = with_luminance(tint, (own * base + of_tint * w) / (base + w));
            [c[0], c[1], c[2], 255]
        }
        ["m", under, over, t] => {
            let t: f32 = t.parse().unwrap_or(0.5);
            let over = over.parse::<usize>().ok().and_then(|i| done.get(i)).copied().unwrap_or([0, 0, 0, 255]);
            match under.parse::<usize>().ok().and_then(|i| done.get(i)) {
                Some(u) => {
                    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                    [mix(u[0], over[0]), mix(u[1], over[1]), mix(u[2], over[2]), 255]
                }
                None => [over[0], over[1], over[2], (t * 255.0).round() as u8],
            }
        }
        [fixed] => hex(fixed),
        _ => [0, 0, 0, 0],
    }
}

fn palette(b: &Badge, primary: Option<u32>, secondary: Option<u32>) -> Vec<[u8; 4]> {
    let mut out: Vec<[u8; 4]> = Vec::new();
    for e in b.pal.split(',') {
        let c = entry(e, &out, primary, secondary);
        out.push(c);
    }
    out
}

/// The grid: per cell 0 (empty) or a palette index + 1.
fn cells(b: &Badge) -> [u8; 256] {
    let mut out = [0u8; 256];
    let (mut i, mut run) = (0usize, 0usize);
    for ch in b.grid.chars() {
        if let Some(d) = ch.to_digit(10) {
            run = run * 10 + d as usize;
            continue;
        }
        let v = match ch {
            '.' => 0,
            'a'..='z' => ch as u8 - b'a' + 1,
            'A'..='Z' => ch as u8 - b'A' + 27,
            _ => 0,
        };
        for _ in 0..run.max(1) {
            if i < 256 {
                out[i] = v;
                i += 1;
            }
        }
        run = 0;
    }
    out
}

/// The badge as 16x16 RGBA (not premultiplied), row by row.
pub fn pixels(kind: u8, primary: Option<u32>, secondary: Option<u32>) -> Option<[[u8; 4]; 256]> {
    let b = badge(kind)?;
    let pal = palette(b, primary, if b.colors >= 2 { secondary } else { None });
    let mut out = [[0u8; 4]; 256];
    for (o, c) in out.iter_mut().zip(cells(b)) {
        if c > 0 {
            *o = pal.get(c as usize - 1).copied().unwrap_or([0; 4]);
        }
    }
    Some(out)
}

/// The badge scaled to `px` x `px` device pixels: each device pixel is the
/// average of the art under it (what a browser does with the SVG).
fn image(src: &[[u8; 4]; 256], px: usize) -> ColorImage {
    let px = px.max(1);
    let scale = 16.0 / px as f32;
    let mut out = Vec::with_capacity(px * px);
    // How much of art cell `i` lies under device pixel `d` (0..=1 each).
    let cover = |d: usize, i: usize| ((d as f32 + 1.0) * scale).min(i as f32 + 1.0) - (d as f32 * scale).max(i as f32);
    for y in 0..px {
        let (y0, y1) = ((y as f32 * scale) as usize, (((y + 1) as f32 * scale).ceil() as usize).min(16));
        for x in 0..px {
            let (x0, x1) = ((x as f32 * scale) as usize, (((x + 1) as f32 * scale).ceil() as usize).min(16));
            let (mut acc, mut total) = ([0.0f32; 4], 0.0f32);
            for sy in y0..y1 {
                let wy = cover(y, sy);
                if wy <= 0.0 {
                    continue;
                }
                for sx in x0..x1 {
                    let w = wy * cover(x, sx);
                    if w <= 0.0 {
                        continue;
                    }
                    let c = src[sy * 16 + sx];
                    let a = c[3] as f32 / 255.0;
                    acc[0] += c[0] as f32 * a * w;
                    acc[1] += c[1] as f32 * a * w;
                    acc[2] += c[2] as f32 * a * w;
                    acc[3] += a * w;
                    total += w;
                }
            }
            let t = total.max(1e-6);
            let q = |v: f32| (v / t).round().clamp(0.0, 255.0) as u8;
            out.push(Color32::from_rgba_premultiplied(q(acc[0]), q(acc[1]), q(acc[2]), q(acc[3] * 255.0)));
        }
    }
    ColorImage { size: [px, px], pixels: out }
}

type Key = (u8, Option<u32>, Option<u32>, usize);

#[derive(Clone, Default)]
struct Cache(Arc<Mutex<HashMap<Key, TextureHandle>>>);

/// Paint badge `kind` in `rect` (a square) with the server's colours, if any.
pub fn paint(painter: &Painter, rect: Rect, kind: u8, primary: Option<u32>, secondary: Option<u32>, opacity: f32) {
    if !painter.clip_rect().intersects(rect) {
        return;
    }
    let ctx = painter.ctx();
    let px = (rect.width() * ctx.pixels_per_point()).round().max(1.0) as usize;
    let key: Key = (kind, primary, secondary, px);
    let cache: Cache = ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(egui::Id::new("tag_badge_textures")).clone());
    let found = cache.0.lock().ok().and_then(|m| m.get(&key).cloned());
    let tex = match found {
        Some(t) => t,
        None => {
            let Some(src) = pixels(kind, primary, secondary) else { return };
            let tex = ctx.load_texture(format!("tag-badge-{kind}-{primary:?}-{secondary:?}-{px}"), image(&src, px), TextureOptions::LINEAR);
            if let Ok(mut m) = cache.0.lock() {
                // Dragging through custom colours makes a texture per colour.
                if m.len() > 300 {
                    m.clear();
                }
                m.insert(key, tex.clone());
            }
            tex
        }
    };
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(tex.id(), rect, uv, Color32::WHITE.gamma_multiply(opacity.clamp(0.0, 1.0)));
}

/// "#rrggbb" → 0xrrggbb.
pub fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pal_hex(kind: u8, p: Option<u32>, s: Option<u32>) -> Vec<String> {
        let b = badge(kind).unwrap();
        palette(b, p, if b.colors >= 2 { s } else { None }).iter().map(|c| format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect()
    }

    #[test]
    fn every_badge_grid_is_intact() {
        assert_eq!(DATA.len(), 41);
        for (i, b) in DATA.iter().enumerate() {
            assert_eq!(b.kind as usize, i);
            // 256 cells, the checksum taken in Discord's page, and no cell
            // naming a palette entry that isn't there.
            let mut n = 0usize;
            let mut run = 0usize;
            let mut text = String::new();
            for ch in b.grid.chars() {
                if let Some(d) = ch.to_digit(10) {
                    run = run * 10 + d as usize;
                    continue;
                }
                for _ in 0..run.max(1) {
                    text.push(ch);
                    n += 1;
                }
                run = 0;
            }
            assert_eq!(n, 256, "{}: cells", b.name);
            let sum = text.bytes().fold(0u32, |s, c| (s * 31 + c as u32) % 65521);
            assert_eq!(sum, b.sum, "{}: checksum", b.name);
            let entries = b.pal.split(',').count();
            assert!(cells(b).iter().all(|&c| (c as usize) <= entries), "{}: palette", b.name);
            assert!(matches!(b.colors, 1 | 2));
        }
    }

    #[test]
    fn tints_match_discord() {
        // Palettes computed by Discord web for these colours (2026-11-22).
        assert_eq!(pal_hex(6, Some(0x0077ff), Some(0xbd95ff)), ["88c0ff", "0076fd", "ffffff", "000000", "005dc8"]);
        assert_eq!(pal_hex(6, Some(0xff1c90), Some(0xff7fc0)), ["ffa0d1", "f01a87", "ffffff", "000000", "c0156c"]);
        assert_eq!(pal_hex(9, Some(0xeebe1a), Some(0xfffc7f)), ["bebb5e", "c29b15", "000000", "fffedd", "9c9a4d", "9b7c11", "c7c7c7", "707070", "ffffff"]);
        assert_eq!(pal_hex(0, Some(0x222222), Some(0xcccccc)), ["eaeaea", "9a9a9a", "000000", "a2a2a2", "535353", "fafafa", "c0c0c0"]);
        assert_eq!(pal_hex(2, Some(0xffffff), None), ["dedede", "000000", "8d8d8d", "555555", "ffffff"]);
        assert_eq!(pal_hex(4, Some(0x000000), None), ["9d9d9d", "000000", "e1e1e1", "636363"]);
        let toadstool = pal_hex(3, Some(0x5d1d47), Some(0xc58fbb));
        assert_eq!(&toadstool[..5], ["ead6e6", "9a728c", "000000", "ffffff", "7e4b6d"]);
        assert_eq!(toadstool[6], "ca99c1");
    }

    #[test]
    fn untinted_badges_keep_their_own_colours() {
        assert_eq!(pal_hex(6, None, None), ["bcef42", "7fb134", "ffffff", "000000", "4a8359"]);
        // A one-colour badge ignores the accent.
        assert_eq!(pal_hex(6, None, Some(0xff0000)), pal_hex(6, None, None));
        // The heart's shine: white at 60% over its pink.
        let px = pixels(7, None, None).unwrap();
        assert!(px.iter().any(|c| *c == [255, 204, 230, 255]));
    }

    #[test]
    fn scaling_keeps_whole_pixels_crisp() {
        let src = pixels(6, None, None).unwrap();
        let img = image(&src, 32);
        assert_eq!(img.size, [32, 32]);
        // Art cell (9, 0) is black; at 2x it covers device pixels (18..20, 0..2).
        assert_eq!(img.pixels[18], Color32::from_rgb(0, 0, 0));
        assert_eq!(img.pixels[32 + 19], Color32::from_rgb(0, 0, 0));
        assert_eq!(img.pixels[0], Color32::TRANSPARENT);
    }

    #[test]
    fn colours_parse() {
        assert_eq!(parse_color("#0077ff"), Some(0x0077ff));
        assert_eq!(parse_color("nope"), None);
    }
}
