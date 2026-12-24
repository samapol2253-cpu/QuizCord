//! Super Reactions: Discord web's colours for a burst reaction's chip
//! (worked out from the `burst_colors` Discord sends with it, the emoji's
//! own colours, for the dark themes RustCord draws), its tooltip line and
//! its dialogs.

use crate::app::RustCord;
use eframe::egui::{self, Color32};

/// Discord's reaction tooltip line: ":tada: reacted by Ana, Ben, and 3
/// others" (`others`: how many more than `names`), or "Super reacted by"
/// for Super Reactions.
pub fn reactors_line(emoji: &str, names: &[String], others: usize, burst: bool) -> String {
    let n = if others == 1 { crate::i18n::tr("1 other").to_string() } else { crate::i18n::trf("{count} others", &[("count", &others)]) };
    let template = match (names.len().min(3), others) {
        (1, 0) => ["{emojiName} reacted by {a}", "{emojiName} Super reacted by {a}"],
        (2, 0) => ["{emojiName} reacted by {a} and {b}", "{emojiName} Super reacted by {a} and {b}"],
        (3, 0) => ["{emojiName} reacted by {a}, {b}, and {c}", "{emojiName} Super reacted by {a}, {b}, and {c}"],
        (1, _) => ["{emojiName} reacted by {a} and {n}", "{emojiName} Super reacted by {a} and {n}"],
        (2, _) => ["{emojiName} reacted by {a}, {b}, and {n}", "{emojiName} Super reacted by {a}, {b}, and {n}"],
        (3, _) => ["{emojiName} reacted by {a}, {b}, {c}, and {n}", "{emojiName} Super reacted by {a}, {b}, {c}, and {n}"],
        _ => ["{emojiName} reacted by {n}", "{emojiName} Super reacted by {n}"],
    }[usize::from(burst)];
    let name = |i: usize| names.get(i).map_or("", String::as_str);
    let (a, b, c) = (name(0), name(1), name(2));
    crate::i18n::trf(template, &[("emojiName", &emoji), ("a", &a), ("b", &b), ("c", &c), ("n", &n)])
}

fn upsell_id() -> egui::Id {
    egui::Id::new("super_reaction_upsell")
}

fn both_kinds_id() -> egui::Id {
    egui::Id::new("super_reaction_both_kinds")
}

/// Open Discord's Super Reactions upsell (a Super Reaction asked for
/// without Nitro).
pub fn open_upsell(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(upsell_id(), true));
}

/// Discord's "Oops!": a reaction and a Super Reaction with the same emoji.
pub fn open_both_kinds_refused(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(both_kinds_id(), true));
}

/// Discord's Super Reaction icon (its SuperReactionIcon, 24 × 24), drawn
/// in a tint.
pub const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="#fff" fill-rule="evenodd" clip-rule="evenodd" d="M14.61 2.26c.25-.34.16-.92-.25-1A11 11 0 0 0 1.4 14.98c.1.33.52.45.83.3 1.4-.68 3.3-.15 3.93 1.57l.14.38c.08.2.24.37.45.45l.38.14a2.85 2.85 0 0 1 1.58 3.93c-.16.31-.05.73.3.83A11.01 11.01 0 0 0 22.74 9.64c-.1-.41-.67-.5-1-.25a2.93 2.93 0 0 1-4.49-1.35l-.25-.61a.82.82 0 0 0-.47-.47l-.58-.22a2.93 2.93 0 0 1-1.35-4.48ZM6.5 11a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Zm9 3a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Zm-2.79.54c.27-.43.02-.95-.43-1.09l-4.06-1.23c-.45-.14-.94.15-.96.66a3.02 3.02 0 0 0 2.05 3.06c1.29.4 2.66-.21 3.4-1.4Z"/><path fill="#fff" d="M19.09.63a.97.97 0 0 1 1.82 0l.34.93a2 2 0 0 0 1.19 1.19l.93.34a.97.97 0 0 1 0 1.82l-.93.34a2 2 0 0 0-1.19 1.19l-.34.93a.97.97 0 0 1-1.82 0l-.34-.93a2 2 0 0 0-1.19-1.19l-.93-.34a.97.97 0 0 1 0-1.82l.93-.34a2 2 0 0 0 1.19-1.19l.34-.93ZM2.7 17.55a.85.85 0 0 1 1.6 0l.26.71a2 2 0 0 0 1.18 1.18l.7.26a.85.85 0 0 1 0 1.6l-.7.26a2 2 0 0 0-1.18 1.18l-.26.7a.85.85 0 0 1-1.6 0l-.26-.7a2 2 0 0 0-1.18-1.18l-.7-.26a.85.85 0 0 1 0-1.6l.7-.26a2 2 0 0 0 1.18-1.18l.26-.7Z"/></svg>"##;

/// The icon as an image source.
pub fn icon() -> egui::ImageSource<'static> {
    egui::ImageSource::Bytes { uri: "bytes://super-reaction.svg".into(), bytes: egui::load::Bytes::Static(ICON_SVG.as_bytes()) }
}

impl RustCord {
    /// Super Reactions' dialogs, while open: Discord's upsell ("Get Nitro"
    /// shows Nitro's page; RustCord buys nothing itself) and its "Oops!".
    pub fn super_reaction_dialogs_ui(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        if ctx.data(|d| d.get_temp::<bool>(both_kinds_id())).unwrap_or(false) {
            let body = crate::i18n::tr("You can’t react and super react with the same emoji. There’s a lot of emoji to choose from, so maybe try another one.");
            let answer = super::button::Alert::new("super_reaction_both_kinds", crate::i18n::tr("Oops!"), super::button::Button::primary("Got It")).subtitle(body).show(ctx, &t, |_| {});
            if answer.confirm || answer.cancel {
                ctx.data_mut(|d| d.remove::<bool>(both_kinds_id()));
            }
        }
        if !ctx.data(|d| d.get_temp::<bool>(upsell_id())).unwrap_or(false) {
            return;
        }
        let title = crate::i18n::tr("A better way to react on Discord");
        let body = crate::i18n::tr("Hype up the chat with Super Reactions! Get unlimited Super Reactions and other cool perks with Nitro.");
        let answer = super::button::Alert::new("super_reaction_upsell", title, super::button::Button::primary("Get Nitro")).subtitle(body).cancel("No thanks").show(ctx, &t, |_| {});
        if answer.confirm {
            self.open_store_page(crate::features::StorePage::Nitro);
        }
        if answer.confirm || answer.cancel {
            ctx.data_mut(|d| d.remove::<bool>(upsell_id()));
        }
    }
}

/// What a Super Reaction chip is painted with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BurstLook {
    /// The count and the glow.
    pub accent: Color32,
    /// The fill (at `opacity`) and, when it's yours, the border.
    pub background: Color32,
    pub opacity: f32,
}

/// Discord's dark-theme palette for `colors` (hex strings), or None when
/// there are none (the chip then looks like any other).
pub fn burst_look(colors: &[String]) -> Option<BurstLook> {
    // The most vivid of the first three: highest saturation + value.
    let pick = colors.iter().take(3).filter_map(|c| parse_hex(c)).max_by(|a, b| vividness(*a).total_cmp(&vividness(*b)))?;
    let (h, s, l) = hsl(pick);
    // Background: 60 % darker, then lightened until it stands out 5:1 on
    // Discord's #36393e; accent: the colour itself, lightened to 7:1.
    let darker = rgb_u8(hsl_to_rgb(h, s, if l - 0.6 < 0.0 { 0.1 } else { l - 0.6 })).map(|c| c as f64 / 255.0);
    let background = rgb_u8(contrasted(darker, 5.0));
    let accent = rgb_u8(contrasted(pick, 7.0));
    Some(BurstLook {
        accent: Color32::from_rgb(accent[0], accent[1], accent[2]),
        background: Color32::from_rgb(background[0], background[1], background[2]),
        // (Discord reads the saturation with green and blue swapped, which
        // doesn't change it.)
        opacity: if s < 0.1 { 0.5 } else { 0.2 },
    })
}

const DARK: [f64; 3] = [0x36 as f64 / 255.0, 0x39 as f64 / 255.0, 0x3e as f64 / 255.0];

fn parse_hex(s: &str) -> Option<[f64; 3]> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8].map(|c| c as f64 / 255.0))
}

/// HSV saturation + value, in percent, as Discord ranks them (each rounded
/// to two places).
fn vividness(c: [f64; 3]) -> f64 {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let s = if max == 0.0 { 0.0 } else { (max - min) / max };
    let round = |x: f64| (x * 100.0 * 100.0).round() / 100.0;
    round(s) + round(max)
}

fn hsl(c: [f64; 3]) -> (f64, f64, f64) {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == c[0] {
        (c[1] - c[2]) / d + if c[1] < c[2] { 6.0 } else { 0.0 }
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s == 0.0 {
        return [l; 3];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |t: f64| {
        let t = if t < 0.0 { t + 1.0 } else if t > 1.0 { t - 1.0 } else { t };
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let h = h / 360.0;
    [hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0)]
}

fn rgb_u8(c: [f64; 3]) -> [u8; 3] {
    c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn luminance(c: [f64; 3]) -> f64 {
    let lin = |x: f64| if x <= 0.03928 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `fg` lightened 5 % at a time (at most ten times, never past 95 %) until
/// it stands out `ratio`:1 on the dark background.
fn contrasted(mut fg: [f64; 3], ratio: f64) -> [f64; 3] {
    for _ in 0..10 {
        if contrast(fg, DARK) >= ratio {
            break;
        }
        let (h, s, l) = hsl(fg);
        if l >= 0.95 {
            break;
        }
        fg = hsl_to_rgb(h, s, l + 0.05);
    }
    fg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vivid_emoji_gets_a_bright_accent_on_a_dark_fill() {
        let look = burst_look(&["#ffcc4d".into(), "#664500".into(), "#f4900c".into()]).unwrap();
        // The most vivid of them, the orange, lightened until it reads 7:1
        // on Discord's dark grey.
        let accent = [look.accent.r(), look.accent.g(), look.accent.b()].map(|c| c as f64 / 255.0);
        assert!(look.accent.r() > look.accent.g() && look.accent.g() > look.accent.b() && contrast(accent, DARK) >= 7.0, "{:?}", look.accent);
        assert_eq!(look.opacity, 0.2);
        // One that reads already stays as it is.
        assert_eq!(burst_look(&["#ffcc4d".into()]).unwrap().accent, Color32::from_rgb(0xff, 0xcc, 0x4d));
        // A dark fill of its colour, lifted until it reads at 5:1.
        let bg = look.background;
        assert!(bg.r() > bg.b() && contrast([bg.r(), bg.g(), bg.b()].map(|c| c as f64 / 255.0), DARK) >= 5.0, "{bg:?}");
        // Grey emoji: a stronger fill.
        assert_eq!(burst_look(&["#888888".into()]).unwrap().opacity, 0.5);
        assert_eq!(burst_look(&[]), None);
    }

    #[test]
    fn the_tooltip_names_who_reacted_like_discord() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(reactors_line(":tada:", &names(&["Ana"]), 0, false), ":tada: reacted by Ana");
        assert_eq!(reactors_line(":tada:", &names(&["Ana", "Ben"]), 1, false), ":tada: reacted by Ana, Ben, and 1 other");
        assert_eq!(reactors_line(":tada:", &names(&["Ana", "Ben", "Cy"]), 4, true), ":tada: Super reacted by Ana, Ben, Cy, and 4 others");
    }

    #[test]
    fn the_icon_parses() {
        let img = egui_extras::image::load_svg_bytes_with_size(ICON_SVG.as_bytes(), Some(egui::SizeHint::Size(24, 24))).unwrap();
        assert_eq!(img.size, [24, 24]);
    }
}
