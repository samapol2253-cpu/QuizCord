//! The RGB colour choice (Settings → Appearance → Colour Themes): a colour
//! theme like Discord's Nitro ones (a gradient behind every surface, the
//! surfaces and text tinted toward it), except that its colours go round the
//! hue wheel, and the accent with them, along with every shade RustCord takes
//! from it (hover, pressed, brand text: `Theme::brand_shade`).
//!
//! It moves 15 times a second (each step well under what the eye can tell
//! apart, at half the frames of 30), and only while RustCord's window is in
//! front and on screen: unfocused, minimized or in the tray it keeps the
//! colours it reached and asks for no frames at all. Reduced Motion stops it
//! the same way. Each step builds the theme again (a few dozen colours) and
//! its gradient's small texture.

use eframe::egui::Color32;
use std::time::Duration;

/// `LocalPrefs::theme_color` with RGB picked.
pub const CHOICE: &str = "rgb";

/// One trip round the hue wheel takes this long, in seconds.
pub const PERIOD: f32 = 12.0;

/// How soon the accent's next colour is due: 15 frames a second.
pub const FRAME: Duration = Duration::from_millis(66);

/// The lightness every hue is held at (OKLab L, which follows how light a
/// colour looks): Discord's blurple's, so white text on the accent reads as
/// well on yellow as on blue.
const LIGHTNESS: f32 = 0.578;

/// How colourful it tries to be (OKLCH chroma). Where sRGB can't show that
/// much at this lightness (the yellows and cyans) it gives way, smoothly.
const CHROMA: f32 = 0.16;

/// Where the wheel starts: blurple's hue.
const START_HUE: f32 = 274.0;

/// The accent `phase` of the way (0–1) round the wheel.
pub fn accent(phase: f32) -> Color32 {
    oklch(LIGHTNESS, CHROMA, START_HUE + phase.rem_euclid(1.0) * 360.0)
}

/// The gradient's direction (CSS degrees: from the top left corner to the
/// bottom right one).
pub const ANGLE: f32 = 135.0;

/// How much of the gradient the surfaces cover: Discord's default for a
/// custom theme.
pub const BASE_MIX: f32 = 85.0;

/// The gradient's colours at `phase`: the accent and the hues a third and two
/// thirds of the way on (red, green and blue, turning).
pub fn gradient(phase: f32) -> [Color32; 3] {
    [accent(phase), accent(phase + 1.0 / 3.0), accent(phase + 2.0 / 3.0)]
}

/// OKLCH → linear sRGB (Björn Ottosson's OKLab).
fn linear_rgb(l: f32, c: f32, hue: f32) -> [f32; 3] {
    let (a, b) = (c * hue.to_radians().cos(), c * hue.to_radians().sin());
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_,
        -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_,
    ]
}

/// The colour at lightness `l` and hue `hue` (degrees), as close to chroma
/// `c` as sRGB can show it.
fn oklch(l: f32, c: f32, hue: f32) -> Color32 {
    let fits = |c: f32| linear_rgb(l, c, hue).iter().all(|v| (-1e-4..=1.0 + 1e-4).contains(v));
    let c = if fits(c) {
        c
    } else {
        let (mut lo, mut hi) = (0.0, c);
        for _ in 0..20 {
            let mid = (lo + hi) / 2.0;
            if fits(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    };
    let gamma = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round() as u8
    };
    let [r, g, b] = linear_rgb(l, c, hue);
    Color32::from_rgb(gamma(r), gamma(g), gamma(b))
}

/// Whether the accent moves this frame: RustCord is in front (`animating`:
/// focused, or the dev hook that plays animations anyway, and Reduced Motion
/// off) and its window is on screen.
pub fn moves(animating: bool, minimized: bool, in_tray: bool) -> bool {
    animating && !minimized && !in_tray
}

/// Where the accent is on the wheel. It only moves on frames where it may.
#[derive(Default)]
pub struct Clock {
    phase: f32,
    /// When it last moved (None: it's standing still).
    last: Option<f64>,
}

impl Clock {
    /// A frame at `now` (seconds): the accent moves on by the time since the
    /// last frame if it `moving`, and the next frame is wanted this soon
    /// (None while it stands still: no frames asked for).
    pub fn tick(&mut self, now: f64, moving: bool) -> Option<Duration> {
        if !moving {
            self.last = None;
            return None;
        }
        if let Some(last) = self.last {
            // (A long gap counts as one frame: it picks up where it was.)
            let dt = (now - last).clamp(0.0, 0.1) as f32;
            self.phase = (self.phase + dt / PERIOD).rem_euclid(1.0);
        }
        self.last = Some(now);
        Some(FRAME)
    }

    pub fn phase(&self) -> f32 {
        self.phase
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color32) -> f32 {
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn white_contrast(c: Color32) -> f32 {
        1.05 / (luminance(c) + 0.05)
    }

    /// Every hue keeps white text readable (at least what blurple gives it,
    /// near enough), and all of them look about as light.
    #[test]
    fn every_hue_keeps_white_text_readable() {
        let blurple = white_contrast(Color32::from_rgb(0x58, 0x65, 0xf2));
        let (mut lo, mut hi) = (f32::MAX, 0.0_f32);
        for i in 0..720 {
            let c = accent(i as f32 / 720.0);
            let k = white_contrast(c);
            assert!(k >= 4.0 && k >= blurple - 0.6, "{c:?}: {k:.2} (blurple {blurple:.2})");
            lo = lo.min(luminance(c));
            hi = hi.max(luminance(c));
        }
        assert!(hi / lo < 1.35, "{lo:.3}..{hi:.3}");
    }

    /// It really goes round: red, green and blue each lead somewhere, and
    /// it comes back to where it began.
    #[test]
    fn it_goes_round_the_wheel() {
        let lead = |f: fn(Color32) -> bool| (0..360).any(|i| f(accent(i as f32 / 360.0)));
        assert!(lead(|c| c.r() > c.g() + 60 && c.r() > c.b() + 60));
        assert!(lead(|c| c.g() > c.r() + 30 && c.g() > c.b() + 30));
        assert!(lead(|c| c.b() > c.r() + 60 && c.b() > c.g() + 60));
        assert_eq!(accent(0.0), accent(1.0));
        // It starts near blurple (#5865f2): blue well ahead, then green, then red.
        let start = accent(0.0);
        assert!(start.b() > start.g() + 80 && start.g() > start.r(), "{start:?}");
    }

    /// sRGB → OKLab (Björn Ottosson's), where equal steps look equal.
    fn oklab(c: Color32) -> [f32; 3] {
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let (r, g, b) = (lin(c.r()), lin(c.g()), lin(c.b()));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    /// No jumps: from one frame to the next the colour moves by well under
    /// what the eye can tell apart (OKLab 0.02), at the edges of what sRGB
    /// can show as much as anywhere else.
    #[test]
    fn it_moves_smoothly() {
        let step = FRAME.as_secs_f32() / PERIOD;
        let n = (1.0 / step).ceil() as usize;
        for i in 0..n {
            let (a, b) = (accent(i as f32 * step), accent((i + 1) as f32 * step));
            let (x, y) = (oklab(a), oklab(b));
            let d = ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2)).sqrt();
            assert!(d < 0.012, "{a:?} → {b:?}: {d:.4}");
        }
    }

    /// As a colour theme: three hues behind the surfaces, and the surfaces'
    /// tint moves a little from one frame to the next, never jumping to
    /// another hue (the darkest of the turning colours would).
    #[test]
    fn the_theme_turns_smoothly() {
        let theme = |p: f32| crate::style::Theme::preset("dark").with_turning_theme(&gradient(p), accent(p), ANGLE, BASE_MIX);
        assert_eq!(theme(0.0).gradient.map(|g| g.stops.len()), Some(3));
        let step = FRAME.as_secs_f32() / PERIOD;
        let n = (1.0 / step).ceil() as usize;
        for i in 0..n {
            let (a, b) = (theme(i as f32 * step), theme((i + 1) as f32 * step));
            for (x, y) in [(a.bg_primary, b.bg_primary), (a.bg_tertiary, b.bg_tertiary), (a.text_normal, b.text_normal)] {
                let (p, q) = (oklab(x), oklab(y));
                let d = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
                assert!(d < 0.02, "frame {i}: {x:?} → {y:?}: {d:.4}");
            }
        }
    }

    /// The shades taken from it behave as for any accent: hovered and
    /// pressed fills darker, brand text lighter.
    #[test]
    fn shades_follow_it() {
        for i in 0..36 {
            let t = crate::style::Theme { accent: accent(i as f32 / 36.0), ..Default::default() };
            let [rest, hovered, pressed] = t.accent_fills();
            assert!(luminance(pressed) < luminance(hovered) && luminance(hovered) < luminance(rest), "{rest:?}");
            assert!(luminance(t.accent_hover()) < luminance(rest));
            assert!(luminance(t.accent_text()) > luminance(rest));
        }
    }

    /// Standing still asks for no frames and keeps the colour; moving asks
    /// for the next one a frame on and goes by the time that passed; a long
    /// pause (unfocused, in the tray) doesn't make it jump.
    #[test]
    fn the_clock_only_runs_while_it_may() {
        let mut c = Clock::default();
        assert_eq!(c.tick(0.0, false), None);
        assert_eq!(c.tick(5.0, false), None);
        assert_eq!(c.phase(), 0.0);
        assert_eq!(c.tick(5.0, true), Some(FRAME));
        assert_eq!(c.phase(), 0.0);
        c.tick(5.0 + 1.2, true);
        // (Gaps over 0.1 s count as 0.1 s.)
        assert!((c.phase() - 0.1 / PERIOD).abs() < 1e-6, "{}", c.phase());
        let p = c.phase();
        c.tick(5.25, true);
        c.tick(5.25 + 1.0 / 30.0, true);
        assert!((c.phase() - p - 1.0 / 30.0 / PERIOD).abs() < 1e-5);
        // Unfocused for a minute: frozen, then on from the same colour.
        let p = c.phase();
        assert_eq!(c.tick(60.0, false), None);
        assert_eq!(c.tick(70.0, true), Some(FRAME));
        assert_eq!(c.phase(), p);
        assert!(moves(true, false, false));
        assert!(!moves(false, false, false));
        assert!(!moves(true, true, false));
        assert!(!moves(true, false, true));
    }
}
