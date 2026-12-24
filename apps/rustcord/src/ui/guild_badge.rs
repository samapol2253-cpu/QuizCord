//! The badge before a server's name in the channel list's header (and on
//! Discover's cards): Discord's "flower star" with an icon, picked and drawn
//! the way Discord web does it (its `GuildBadge` and the header's boost gem,
//! read 2026-12-11). The shapes are Discord's own SVG paths, rasterised once
//! per size and kept as a texture.

use crate::style::{bold_font, Theme};
use discord::model::Guild;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, TextureHandle, TextureOptions, Ui};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// What Discord shows before a server's name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GuildBadge {
    Verified,
    Partnered,
    VerifiedPartnered,
    /// A Community server: a house in the star, Discord's purple-to-pink
    /// star once anyone boosts it.
    Community { boosted: bool },
    /// A Community server anyone can find in Discover: Discord's globe.
    Discoverable,
    /// Neither of those but boosted: the server's level as a gem
    /// (0 = boosts below Level 1).
    Boosted { tier: u8 },
}

/// The badge's size in the header (Discord: 18 px).
pub const SIZE: f32 = 18.0;

/// Who can join, as Discord's badge tooltip says it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Visibility {
    Public,
    InviteOnly,
    ApplyToJoin,
}

/// What Discord reads off a server for its badge (`getGuildTraits`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Traits {
    pub verified: bool,
    pub partnered: bool,
    pub community: bool,
    pub visibility: Visibility,
    /// Anyone boosts it (or it has a level).
    pub premium: bool,
    pub boosts: u32,
    pub tier: u8,
}

impl Traits {
    pub fn of(g: &Guild) -> Self {
        let has = |f: &str| g.features.as_ref().is_some_and(|fs| fs.iter().any(|x| x == f));
        let visibility = if has("COMMUNITY") && has("DISCOVERABLE") {
            Visibility::Public
        } else if has("MEMBER_VERIFICATION_MANUAL_APPROVAL") && has("MEMBER_VERIFICATION_GATE_ENABLED") {
            Visibility::ApplyToJoin
        } else {
            Visibility::InviteOnly
        };
        let (boosts, tier) = (g.premium_subscription_count.unwrap_or(0), g.premium_tier.unwrap_or(0));
        Self { verified: has("VERIFIED"), partnered: has("PARTNERED"), community: has("COMMUNITY"), visibility, premium: boosts > 0 || tier > 0, boosts, tier }
    }

    /// The badge the header shows, if any.
    pub fn badge(&self) -> Option<GuildBadge> {
        Some(match (self.verified, self.partnered) {
            (true, true) => GuildBadge::VerifiedPartnered,
            (true, false) => GuildBadge::Verified,
            (false, true) => GuildBadge::Partnered,
            _ if self.community && self.visibility == Visibility::Public => GuildBadge::Discoverable,
            _ if self.community => GuildBadge::Community { boosted: self.premium },
            _ if self.premium => GuildBadge::Boosted { tier: self.tier.min(3) },
            _ => return None,
        })
    }
}

/// Discord's FlowerStar (16 × 16, even-odd).
const STAR: &str = "M5.52995 0.431867C6.27995 0.181867 7.2 1.23199 8 1.23199C8.8 1.23199 9.75007 0.231867 10.4701 0.431867C11.19 0.631965 11.38 2.07173 12 2.52171C12.62 2.9717 14.0003 2.70184 14.4603 3.32184C14.9199 3.94191 14.2303 5.16178 14.4603 5.91169C14.6903 6.66159 15.9998 7.21166 16 8.00153C16 8.79146 14.72 9.38146 14.4798 10.0914C14.2398 10.8014 14.9198 12.0919 14.4798 12.6819C14.0397 13.2716 12.6401 13.0321 12.0202 13.482C11.4002 13.932 11.2298 15.3219 10.4798 15.5719C9.72987 15.8216 8.80967 14.7717 8.00973 14.7717C7.2098 14.7719 6.25964 15.7718 5.53971 15.5719C4.81995 15.3716 4.61982 13.9321 4 13.482C3.38 13.032 1.99971 13.3019 1.53971 12.6819C1.07975 12.0619 1.76971 10.8414 1.53971 10.0914C1.30939 9.34159 0 8.79139 0 8.00153C0.000177681 7.21159 1.2802 6.62163 1.52018 5.91169C1.76012 5.20167 1.08021 3.91183 1.52018 3.32184C1.96018 2.73184 3.36999 3.0017 4 2.52171C4.62997 2.04173 4.78003 0.681954 5.52995 0.431867Z";
/// HomeIcon (24 × 24): a Community server.
const HOUSE: &str = "m2.4 8.4 8.38-6.46a2 2 0 0 1 2.44 0l8.39 6.45a2 2 0 0 1-.79 3.54l-.32.07-.82 8.2a2 2 0 0 1-1.99 1.8H16a1 1 0 0 1-1-1v-5a3 3 0 1 0-6 0v5a1 1 0 0 1-1 1H6.31a2 2 0 0 1-1.99-1.8L3.5 12l-.32-.07a2 2 0 0 1-.79-3.54Z";
/// CheckmarkSmallIcon (24 × 24, even-odd): verified.
const CHECK: &str = "M18.7 7.3a1 1 0 0 1 0 1.4l-8 8a1 1 0 0 1-1.4 0l-4-4a1 1 0 1 1 1.4-1.4l3.3 3.29 7.3-7.3a1 1 0 0 1 1.4 0Z";
/// The partner handshake (16 × 16).
const PARTNER: [&str; 2] = [
    "M10.5906 6.39993L9.19223 7.29993C8.99246 7.39993 8.89258 7.39993 8.69281 7.29993C8.59293 7.19993 8.39317 7.09993 8.29328 6.99993C7.89375 6.89993 7.5941 6.99993 7.29445 7.19993L6.79504 7.49993L4.29797 9.19993C3.69867 9.49993 2.99949 9.39993 2.69984 8.79993C2.30031 8.29993 2.50008 7.59993 2.99949 7.19993L5.99598 5.19993C6.79504 4.69993 7.79387 4.49993 8.69281 4.69993C9.49188 4.89993 10.0912 5.29993 10.5906 5.89993C10.7904 6.09993 10.6905 6.29993 10.5906 6.39993Z",
    "M13.4871 7.79985C13.4871 8.19985 13.2874 8.59985 12.9877 8.79985L9.89135 10.7999C9.29206 11.1999 8.69276 11.3999 7.99358 11.3999C7.69393 11.3999 7.49417 11.3999 7.19452 11.2999C6.39545 11.0999 5.79616 10.6999 5.29674 10.0999C5.19686 9.89985 5.29674 9.69985 5.39663 9.59985L6.79499 8.69985C6.89487 8.59985 7.09463 8.59985 7.19452 8.69985C7.39428 8.79985 7.59405 8.89985 7.69393 8.99985C8.09346 8.99985 8.39311 8.99985 8.69276 8.79985L9.39194 8.39985L11.3896 6.99985L11.6892 6.79985C12.1887 6.49985 12.9877 6.59985 13.2874 7.09985C13.4871 7.39985 13.4871 7.59985 13.4871 7.79985Z",
];
/// ExperimentalWebBadgeIcon (24 × 24): its own star, then the globe.
const WEB_STAR: &str = "M24 12c0 1.2-1.95 2.1-2.25 3.15-.3 1.05.6 3 0 3.9-.6.9-2.85.45-3.75 1.2-.9.75-1.2 2.7-2.25 3.15-1.05.45-2.55-1.2-3.75-1.2-1.2 0-2.7 1.5-3.75 1.2C7.2 23.1 6.9 20.85 6 20.25c-.9-.6-3-.3-3.75-1.2-.75-.9.3-2.7 0-3.9C1.95 13.95 0 13.2 0 12s1.95-2.1 2.25-3.15c.3-1.05-.6-3 0-3.9.6-.9 2.85-.45 3.75-1.2C6.9 3 7.2 1.05 8.25.6 9.3.15 10.8 1.8 12 1.8c1.2 0 2.7-1.5 3.75-1.2C16.8.9 17.1 3 18 3.75c.9.75 3 .3 3.75 1.2.75.9-.3 2.7 0 3.9.3 1.2 2.25 1.95 2.25 3.15Z";
const WEB_GLOBE: [&str; 3] = [
    "M17.69 12A5.69 5.69 0 1 0 12 17.69V19a7 7 0 1 1 0-14 7 7 0 0 1 0 14v-1.31A5.69 5.69 0 0 0 17.69 12Z",
    "M13.87 12c0-1.79-.33-3.35-.81-4.4C12.52 6.41 12.05 6.3 12 6.3c-.05 0-.52.1-1.05 1.28a11.03 11.03 0 0 0-.82 4.41c0 1.79.33 3.35.82 4.4.53 1.18 1 1.29 1.05 1.29V19c-1.76 0-3.18-3.13-3.18-7S10.24 5 12 5c1.76 0 3.18 3.13 3.18 7s-1.42 7-3.18 7v-1.31c.05 0 .52-.1 1.06-1.28.48-1.06.8-2.62.8-4.41Z",
    "M17.73 11.32v1.32H6.27v-1.32h11.46Z",
];
/// BoostTier1/2/3SimpleIcon (24 × 24): Level 1 (and below, even-odd), 2, 3.
const GEM_1: &str = "M13.05 1.4a1.59 1.59 0 0 0-2.1 0l-4.9 4A3.37 3.37 0 0 0 5 8v8c0 1.07.4 2.06 1.05 2.6l4.9 4c.65.53 1.45.53 2.1 0l4.9-4A3.37 3.37 0 0 0 19 16V8c0-1.07-.4-2.06-1.05-2.6l-4.9-4ZM12 3.12 7.32 6.95C7.25 7.01 7 7.35 7 8v8c0 .65.25 1 .32 1.05L12 20.88l4.68-3.83c.07-.06.32-.4.32-1.05V8c0-.65-.25-1-.32-1.05L12 3.12Z";
const GEM_2: &str = "M10.95 1.4a1.59 1.59 0 0 1 2.1 0l4.9 4A3.37 3.37 0 0 1 19 8v8c0 1.07-.4 2.06-1.05 2.6l-4.9 4c-.65.53-1.45.53-2.1 0l-4.9-4A3.37 3.37 0 0 1 5 16V8c0-1.07.4-2.06 1.05-2.6l4.9-4Z";
const GEM_3: [&str; 2] = [
    "M20.14.8a1.21 1.21 0 0 0-2.28 0l-.5 1.37a2 2 0 0 1-1.19 1.18l-1.38.51a1.21 1.21 0 0 0 0 2.28l1.38.5a2 2 0 0 1 1.18 1.19l.51 1.38c.13.34.37.57.65.7.6.24 1.36.01 1.63-.7l.5-1.38a2 2 0 0 1 1.19-1.18l1.38-.51a1.21 1.21 0 0 0 0-2.28l-1.38-.5a2 2 0 0 1-1.18-1.19L20.14.79Z",
    "M13.25 1.56c.3.24.23.7-.06.93a3.22 3.22 0 0 0 .9 5.52l1.17.43a.5.5 0 0 1 .3.3l.43 1.16a3.14 3.14 0 0 0 2.51 2.06c.27.04.5.26.5.54V16c0 1.07-.4 2.06-1.05 2.6l-4.9 4c-.65.53-1.45.53-2.1 0l-4.9-4A3.37 3.37 0 0 1 5 16V8c0-1.07.4-2.06 1.05-2.6l4.9-4a1.59 1.59 0 0 1 2.1 0l.2.16Z",
];

/// Discord's colours for the badges (its raw palette).
const GREEN_360: &str = "#23a55a";
const BRAND_500: &str = "#5865f2";
const PRIMARY_500: &str = "#4e5058";
/// PREMIUM_GUILD_BADGE_V2_BACKGROUND: PREMIUM_TIER_2_PURPLE to _PINK at 45°.
const BOOSTED_STAR: &str = r##"<defs><linearGradient id="b" gradientTransform="rotate(45)"><stop offset="0" stop-color="#b473f5"/><stop offset="1" stop-color="#e292aa"/></linearGradient></defs>"##;

/// How a badge looks in one theme: what sets its texture apart.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Look {
    badge: GuildBadge,
    light: bool,
    /// Discord's --icon-muted (a boosted server's star).
    muted: [u8; 3],
    /// Over the server's banner (a boosted server's star turns white).
    banner: bool,
}

fn css(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn path(d: &str, fill: &str, evenodd: bool) -> String {
    format!(r#"<path fill="{fill}"{} d="{d}"/>"#, if evenodd { r#" fill-rule="evenodd""# } else { "" })
}

/// `inner` (paths in a `view` × `view` box) centred in the star at `size` px,
/// as Discord's FlowerStar centres its child.
fn centred(size: f32, view: f32, inner: &str) -> String {
    let at = (SIZE - size) / 2.0;
    format!(r#"<g transform="translate({at} {at}) scale({})">{inner}</g>"#, size / view)
}

impl Look {
    /// The badge as an SVG, SIZE × SIZE (Discord's markup for it).
    fn svg(&self) -> String {
        let star = |fill: &str| format!(r#"<path transform="scale({})" fill="{fill}" fill-rule="evenodd" d="{STAR}"/>"#, SIZE / 16.0);
        // Discord: icons take 3/4 of the star, the house 2 px less.
        let icon = (0.75 * SIZE).floor();
        let body = match self.badge {
            GuildBadge::Verified | GuildBadge::VerifiedPartnered => star(GREEN_360) + &centred(icon, 24.0, &path(CHECK, "#fff", true)),
            GuildBadge::Partnered => star(BRAND_500) + &centred(icon, 16.0, &(path(PARTNER[0], "#fff", false) + &path(PARTNER[1], "#fff", false))),
            GuildBadge::Community { boosted } => {
                let (fill, fg) = match (boosted, self.light) {
                    (true, _) => ("url(#b)", "#fff"),
                    (false, false) => ("#fff", PRIMARY_500),
                    (false, true) => (PRIMARY_500, "#fff"),
                };
                star(fill) + &centred(icon - 2.0, 24.0, &path(HOUSE, fg, false))
            }
            GuildBadge::Discoverable => {
                // BADGE_INVERTED_BACKGROUND / _TEXT: white and black, the other way round in Light.
                let (bg, fg) = if self.light { ("#000", "#fff") } else { ("#fff", "#000") };
                let globe: String = WEB_GLOBE.iter().map(|d| path(d, fg, false)).collect();
                centred(SIZE, 24.0, &(path(WEB_STAR, bg, false) + &globe))
            }
            GuildBadge::Boosted { tier } => {
                // The star in --icon-muted (white over a banner); the gem
                // 20 % white below Level 1, white, or pink at Level 3.
                let back = if self.banner { "#fff".to_string() } else { css(Color32::from_rgb(self.muted[0], self.muted[1], self.muted[2])) };
                let gem_fill = match tier {
                    0 => r#"#fff" fill-opacity="0.2"#,
                    3 => "#ff73fa",
                    _ => "#fff",
                };
                let gem = match tier {
                    2 => path(GEM_2, gem_fill, false),
                    3 => GEM_3.iter().map(|d| path(d, gem_fill, false)).collect(),
                    _ => path(GEM_1, gem_fill, true),
                };
                star(&back) + &centred(12.0, 24.0, &gem)
            }
        };
        let defs = if self.badge == (GuildBadge::Community { boosted: true }) { BOOSTED_STAR } else { "" };
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{SIZE}" height="{SIZE}" viewBox="0 0 {SIZE} {SIZE}">{defs}{body}</svg>"#)
    }
}

/// The badges' textures, by what they show and their size in pixels.
#[derive(Clone, Default)]
struct Cache(Arc<Mutex<HashMap<(String, u32), TextureHandle>>>);

/// Paint the SVG `svg` makes (once per `key` and size) filling `rect`.
fn paint_svg(p: &Painter, key: &str, rect: Rect, svg: impl FnOnce() -> String) {
    if !p.clip_rect().intersects(rect) {
        return;
    }
    let ctx = p.ctx();
    let px = (rect.width() * ctx.pixels_per_point()).round().max(1.0) as u32;
    let cache: Cache = ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(egui::Id::new("guild_badge_textures")).clone());
    let Ok(mut textures) = cache.0.lock() else { return };
    let tex = match textures.get(&(key.to_string(), px)) {
        Some(t) => t.clone(),
        None => {
            let image = match egui_extras::image::load_svg_bytes_with_size(svg().as_bytes(), Some(egui::SizeHint::Size(px, px))) {
                Ok(i) => i,
                Err(e) => {
                    log::warn!("guild badge {key}: {e}");
                    return;
                }
            };
            let tex = ctx.load_texture(format!("guild-badge-{key}-{px}"), image, TextureOptions::LINEAR);
            textures.insert((key.to_string(), px), tex.clone());
            tex
        }
    };
    drop(textures);
    p.image(tex.id(), rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// Paint `badge` centred on `c`, SIZE points across, as `t` shows it
/// (`banner`: over the server's banner).
pub fn paint(p: &Painter, t: &Theme, c: Pos2, badge: GuildBadge, banner: bool) {
    let muted = t.text_muted;
    let look = Look { badge, light: t.light, muted: [muted.r(), muted.g(), muted.b()], banner: banner && matches!(badge, GuildBadge::Boosted { .. }) };
    // (On whole pixels, so its edges stay as sharp as they were drawn.)
    let rect = p.round_rect_to_pixels(Rect::from_center_size(c, egui::vec2(SIZE, SIZE)));
    paint_svg(p, &format!("{look:?}"), rect, || look.svg());
}

/// What the badge's tooltip says (Discord's `getTooltipContent`).
pub struct Tip {
    pub title: String,
    pub subtitle: Option<&'static str>,
    pub description: Option<&'static str>,
}

pub fn tip(traits: &Traits, badge: GuildBadge) -> Tip {
    use crate::i18n::tr;
    let joins = match traits.visibility {
        Visibility::Public => "Anyone can join this server.",
        Visibility::ApplyToJoin => "People must submit an application to join.",
        Visibility::InviteOnly => "People with an invite link can join.",
    };
    let kind = if traits.visibility == Visibility::Public { "Discoverable Server" } else { "Community Server" };
    let (title, subtitle, description) = match badge {
        GuildBadge::Verified => (tr(kind).to_string(), Some("Verified"), Some(joins)),
        GuildBadge::Partnered => (tr(kind).to_string(), Some("Discord Partner"), Some(joins)),
        GuildBadge::VerifiedPartnered => (tr(kind).to_string(), Some("Verified & Partnered"), Some(joins)),
        GuildBadge::Community { .. } => (tr("Community Server").to_string(), None, Some(joins)),
        GuildBadge::Discoverable => (tr("Discoverable Server").to_string(), None, Some("Anyone can join this server.")),
        GuildBadge::Boosted { tier } => (tr(level(tier)).to_string(), None, None),
    };
    Tip { title, subtitle, description }
}

/// A server's level as Discord names it.
fn level(tier: u8) -> &'static str {
    match tier {
        0 => "No Level",
        1 => "Level 1",
        2 => "Level 2",
        _ => "Level 3",
    }
}

/// The badge's tooltip, laid out like Discord's: centred lines in 12 px,
/// then (for a boosted Community or verified server) the level and its
/// Boosts on Discord's purple-to-pink footer.
pub fn tooltip(ui: &mut Ui, t: &Theme, traits: &Traits, badge: GuildBadge) {
    use crate::i18n::{tr, trf};
    use egui::{Align, Layout, RichText};
    let tip = tip(traits, badge);
    ui.set_max_width(220.0);
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(&tip.title).font(bold_font(12.0)).color(t.header_primary));
        for line in [tip.subtitle, tip.description].into_iter().flatten() {
            ui.label(RichText::new(tr(line)).font(crate::style::medium(12.0)).color(t.text_muted));
        }
        if let GuildBadge::Boosted { .. } = badge {
            ui.label(RichText::new(trf("{n} Boosts", &[("n", &traits.boosts)])).font(crate::style::medium(12.0)).color(t.text_muted));
        }
    });
    if traits.premium && !matches!(badge, GuildBadge::Boosted { .. }) {
        footer(ui, t, traits);
    }
}

/// [`tooltip`] where Discord puts it: under the badge, centred on it.
pub fn tooltip_below(ui: &Ui, badge_rect: Rect, t: &Theme, traits: &Traits, badge: GuildBadge) {
    egui::Area::new(egui::Id::new("guild_badge_tooltip"))
        .order(egui::Order::Tooltip)
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2(badge_rect.center().x, badge_rect.bottom() + 8.0))
        .constrain(true)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| tooltip(ui, t, traits, badge));
        });
}

/// Discord's purple-to-pink footer under a boosted server's badge tooltip,
/// edge to edge: the gem and the level | the Boosts, split by a hairline.
fn footer(ui: &mut Ui, t: &Theme, traits: &Traits) {
    use crate::i18n::{tr, trf};
    let margin = ui.style().spacing.menu_margin;
    ui.add_space(margin.bottom);
    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.min_rect().width(), 26.0), egui::Sense::hover());
    let row = Rect::from_min_max(egui::pos2(row.left() - margin.left, row.top()), egui::pos2(row.right() + margin.right, row.bottom() + margin.bottom));
    let r = ui.visuals().window_rounding;
    let mut mesh = egui::Mesh::default();
    egui::epaint::Tessellator::new(ui.ctx().pixels_per_point(), Default::default(), [1, 1], Vec::new())
        .tessellate_shape(egui::Shape::rect_filled(row, egui::Rounding { nw: 0.0, ne: 0.0, sw: r.sw, se: r.se }, Color32::WHITE), &mut mesh);
    // (90°: purple on the left, pink on the right.)
    let (purple, pink) = (Color32::from_rgb(0xb4, 0x73, 0xf5), Color32::from_rgb(0xe2, 0x92, 0xaa));
    for v in &mut mesh.vertices {
        let k = ((v.pos.x - row.left()) / row.width()).clamp(0.0, 1.0);
        v.color = purple.lerp_to_gamma(pink, k).gamma_multiply(v.color.a() as f32 / 255.0);
    }
    let p = ui.painter().with_clip_rect(row.expand(1.0));
    p.add(egui::Shape::mesh(mesh));
    p.line_segment([egui::pos2(row.center().x, row.top()), egui::pos2(row.center().x, row.bottom())], egui::Stroke::new(1.0_f32, t.surface_high));
    let font = bold_font(12.0);
    let left = Rect::from_min_max(row.min, egui::pos2(row.center().x, row.max.y));
    let label = p.layout_no_wrap(tr(level(traits.tier)).to_string(), font.clone(), Color32::WHITE);
    // The 18 px gem, 4 px pulled in and 2 px down (Discord's .gemIcon).
    let gem = 18.0;
    let x = left.center().x - (gem - 4.0 + label.size().x) / 2.0;
    paint_svg(&p, "tooltip-gem", Rect::from_min_size(egui::pos2(x, left.center().y - gem / 2.0 + 2.0), egui::vec2(gem, gem)), gem_svg);
    p.galley(egui::pos2(x + gem - 4.0, left.center().y - label.size().y / 2.0), label, Color32::WHITE);
    let right = Rect::from_min_max(egui::pos2(row.center().x, row.min.y), row.max);
    let boosts = p.layout_no_wrap(trf("{n} Boosts", &[("n", &traits.boosts)]), font, Color32::WHITE);
    p.galley(right.center() - boosts.size() / 2.0, boosts, Color32::WHITE);
    ui.add_space(-margin.bottom);
}

/// The footer's gem: Discord's 17 × 22 three-tone white gem with its soft
/// shadow, at 18 × 18.
fn gem_svg() -> String {
    const PATHS: [(&str, &str); 3] = [
        ("0.55", "M8.49999 3.7998L4.85999 7.4398V12.5598L8.49999 16.1998L12.14 12.5598V7.4398L8.49999 3.7998ZM10.32 11.7998L8.49999 13.6265L6.67999 11.8065V8.19314L8.49999 6.37314L10.32 8.19314V11.7998Z"),
        ("0.8", "M6.67999 8.19354V11.8069L8.49999 13.6269L10.32 11.8069V8.19354L8.49999 6.37354L6.67999 8.19354Z"),
        ("1", "M8.5 3.7998V6.37314L10.32 8.19314L12.14 7.4398L8.5 3.7998Z"),
    ];
    let paths: String = PATHS.iter().map(|(o, d)| format!(r##"<path opacity="{o}" fill="#fff" d="{d}"/>"##)).collect();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18" viewBox="0 0 17 22"><defs><filter id="s" x="-3.5" y="-1" width="24" height="24" filterUnits="userSpaceOnUse"><feOffset in="SourceAlpha" dy="1"/><feGaussianBlur stdDeviation="2"/><feColorMatrix values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0.14 0"/><feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><g filter="url(#s)">{paths}</g></svg>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traits(features: &[&str], boosts: u32, tier: u8) -> Traits {
        let g = Guild {
            features: Some(features.iter().map(|f| f.to_string()).collect()),
            premium_subscription_count: Some(boosts),
            premium_tier: Some(tier),
            ..Default::default()
        };
        Traits::of(&g)
    }

    /// Discord's order: verified and partnered first, then Community
    /// (Discoverable when anyone can join), then a boosted server's gem.
    #[test]
    fn badges_follow_discord() {
        assert_eq!(traits(&["VERIFIED", "PARTNERED", "COMMUNITY"], 0, 0).badge(), Some(GuildBadge::VerifiedPartnered));
        assert_eq!(traits(&["VERIFIED", "COMMUNITY", "DISCOVERABLE"], 9, 2).badge(), Some(GuildBadge::Verified));
        assert_eq!(traits(&["PARTNERED"], 0, 0).badge(), Some(GuildBadge::Partnered));
        assert_eq!(traits(&["COMMUNITY", "DISCOVERABLE"], 0, 0).badge(), Some(GuildBadge::Discoverable));
        assert_eq!(traits(&["COMMUNITY"], 0, 0).badge(), Some(GuildBadge::Community { boosted: false }));
        assert_eq!(traits(&["COMMUNITY"], 1, 0).badge(), Some(GuildBadge::Community { boosted: true }));
        assert_eq!(traits(&[], 3, 1).badge(), Some(GuildBadge::Boosted { tier: 1 }));
        assert_eq!(traits(&["NEWS"], 0, 0).badge(), None);
        // Discoverable alone (no Community) doesn't count as public.
        assert_eq!(traits(&["DISCOVERABLE"], 0, 0).badge(), None);
        let apply = traits(&["COMMUNITY", "MEMBER_VERIFICATION_MANUAL_APPROVAL", "MEMBER_VERIFICATION_GATE_ENABLED"], 0, 0);
        assert_eq!(apply.visibility, Visibility::ApplyToJoin);
        assert_eq!(tip(&apply, apply.badge().unwrap()).description, Some("People must submit an application to join."));
    }

    /// Every badge is an SVG resvg draws, in both themes, with something
    /// opaque in its middle (the icon or the star around it).
    #[test]
    fn every_badge_rasterises() {
        let all = [
            GuildBadge::Verified,
            GuildBadge::Partnered,
            GuildBadge::VerifiedPartnered,
            GuildBadge::Community { boosted: false },
            GuildBadge::Community { boosted: true },
            GuildBadge::Discoverable,
            GuildBadge::Boosted { tier: 0 },
            GuildBadge::Boosted { tier: 2 },
            GuildBadge::Boosted { tier: 3 },
        ];
        for badge in all {
            for light in [false, true] {
                let look = Look { badge, light, muted: [0x96, 0x97, 0x9e], banner: false };
                let img = egui_extras::image::load_svg_bytes_with_size(look.svg().as_bytes(), Some(egui::SizeHint::Size(36, 36))).unwrap_or_else(|e| panic!("{badge:?}: {e}"));
                assert_eq!(img.size, [36, 36]);
                let opaque = img.pixels.iter().filter(|p| p.a() > 250).count();
                assert!(opaque > 36 * 36 / 3, "{badge:?} light {light}: {opaque} opaque pixels");
                // The corners are outside the star.
                assert_eq!(img.pixels[0].a(), 0, "{badge:?}");
            }
        }
    }

    /// Dark themes: a white star with a grey house; Light: the other way round.
    #[test]
    fn community_badge_colours() {
        let centre = |light: bool| {
            let look = Look { badge: GuildBadge::Community { boosted: false }, light, muted: [0; 3], banner: false };
            let img = egui_extras::image::load_svg_bytes_with_size(look.svg().as_bytes(), Some(egui::SizeHint::Size(18, 18))).unwrap();
            // Inside the star, beside the house: (2, 9); the house's wall: (9, 7).
            (img.pixels[9 * 18 + 2], img.pixels[7 * 18 + 9])
        };
        let (star, house) = centre(false);
        assert_eq!((star.r(), star.g(), star.b()), (255, 255, 255));
        assert_eq!((house.r(), house.g(), house.b()), (0x4e, 0x50, 0x58));
        let (star, house) = centre(true);
        assert_eq!((star.r(), star.g(), star.b()), (0x4e, 0x50, 0x58));
        assert_eq!((house.r(), house.g(), house.b()), (255, 255, 255));
    }
}
