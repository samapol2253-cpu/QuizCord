//! Home → Nitro Home for everyone without Nitro: Discord web's Nitro
//! marketing page, drawn natively. A bar with the page's sections and Gift
//! Nitro; the hero; What's New and Best of Nitro in Discord's boxes; the two
//! plans to pick from; the plan comparison; and the closing call, with
//! Subscribe and Gift Nitro floating along once the hero and the plans have
//! scrolled away. Paying happens on discord.com, as everywhere in RustCord.
//!
//! The boxes are the ones Discord shows without its experiments (RustCord
//! doesn't read them), so partner offers only some accounts get aren't here.
//! Discord plays clips in them; RustCord shows the clips' stills. Discord
//! keeps this page dark whatever the theme, and so does RustCord.
//!
//! The pictures are Discord's own files, loaded as the web client loads them
//! and let go of once the page is left.

use super::gradient;
use super::motion::{self, Spring};
use super::nitro::{Interval, Sku};
use super::settings_icons::icon;
use crate::app::{RustCord, SettingsTab};
use crate::i18n::{tr, trf};
use crate::style::{bold_font, medium};
use eframe::egui::{
    self,
    epaint::{tessellator::path::rounded_rectangle, PathShape, PathStroke, RectShape, Shadow},
    pos2,
    text::LayoutJob,
    vec2, Align, Align2, Color32, FontFamily, FontId, Galley, Id, Pos2, Rect, Response, Rounding, ScrollArea, Sense, Stroke, TextFormat, Ui, UiBuilder, Vec2,
};
use std::sync::Arc;

// Discord's dark colours (this page is always dark).
const PAGE: Color32 = Color32::from_rgb(32, 32, 36);
const BOX: Color32 = Color32::from_rgb(36, 36, 41);
const CARD: Color32 = Color32::from_rgb(40, 40, 45);
const BAR: Color32 = Color32::from_rgb(44, 45, 50);
const BASE_LOWER: Color32 = Color32::from_rgb(26, 26, 30);
const TEXT: Color32 = Color32::from_rgb(239, 239, 241);
const MUTED: Color32 = Color32::from_rgb(150, 151, 158);
const STRONG: Color32 = Color32::from_rgb(251, 251, 251);
/// `--border-subtle` and `--border-strong`.
const SUBTLE: Color32 = Color32::from_rgba_premultiplied(18, 18, 19, 31);
const RULE: Color32 = Color32::from_rgba_premultiplied(67, 67, 70, 112);
/// The glass buttons (`rgba(151, 151, 159, .12)`) and their edge (.04).
const GLASS: Color32 = Color32::from_rgba_premultiplied(18, 18, 19, 31);
const GLASS_HOVER: Color32 = Color32::from_rgba_premultiplied(30, 30, 32, 51);
const GLASS_EDGE: Color32 = Color32::from_rgba_premultiplied(6, 6, 6, 10);
/// A picked plan's row, and its edge (purple turning pink).
const PICKED: Color32 = Color32::from_rgba_premultiplied(12, 12, 12, 20);
const PICKED_EDGE: (Color32, Color32) = (Color32::from_rgb(130, 84, 196), Color32::from_rgb(200, 96, 178));
/// An unpicked radio's ring.
const RING: Color32 = Color32::from_rgb(111, 111, 118);
const PINK: Color32 = Color32::from_rgb(255, 79, 211);
const BLURPLE: Color32 = Color32::from_rgb(88, 101, 242);
const WHITE_HOVER: Color32 = Color32::from_rgb(224, 224, 227);
const WHITE_PRESSED: Color32 = Color32::from_rgb(194, 194, 199);

/// The sticky bar's height.
const NAV_H: f32 = 48.0;
/// Discord's column, and the gap between sections.
const COLUMN: f32 = 1105.0;
const SECTION_GAP: f32 = 80.0;

/// The page's sections, as its bar lists them.
const SECTIONS: [&str; 5] = ["Home", "What's New", "Best of Nitro", "Plans", "Compare"];
const HOME: usize = 0;
const PLANS: usize = 3;

/// Gift Nitro: Discord web's Nitro page, where its gift flow starts.
const GIFT_URL: &str = "https://discord.com/store";

fn checkout(sku: Sku) -> &'static str {
    match sku {
        Sku::Basic => "https://discord.com/store?checkout=nitro_basic",
        _ => "https://discord.com/store?checkout=nitro",
    }
}

/// The hero's backdrop (the still of Discord's clip, 2000 × 500).
const BACKDROP: &str = "https://cdn.discordapp.com/assets/content/acbc696c59f02098ff0014edaf0ded799884a3fefed7f20bcdb6cf038bba0542.png";
/// Wumpus flying in on the hero's right, and on the closing call.
pub(super) const HERO_WUMPUS: &str = "https://cdn.discordapp.com/assets/content/46e72137fc3631c8024b00c33dbab5cf45740d4ab35f77bd96517830e727d0c5.png";
const FOOTER_WUMPUS: &str = "https://cdn.discordapp.com/assets/content/30b4235a9a15735cae3f814c3389942356e6138fe5651945028afff3b421202b.png";
/// The astronaut on the Nitro plan.
const ASTRONAUT: &str = "https://cdn.discordapp.com/assets/content/3aa94cb4beecb43100d482e94a5a707f188e2e2315d9b15865689b51409c4d56.png";
/// The Nitro column's glow, top and middle.
const COLUMN_GLOW: [(&str, f32); 2] = [("https://discord.com/assets/7283b08487ecbea5.svg", 190.0), ("https://discord.com/assets/6162a665edda48d4.svg", 110.0)];

/// The bits floating around the hero and the closing call: the picture, its
/// size, and where it sits from the middle of the page and the top of its
/// part. (The far ones are blurred in their own files.)
struct Trinket {
    url: &'static str,
    size: Vec2,
    at: Vec2,
}

pub(super) const BOLT: &str = "https://cdn.discordapp.com/assets/content/ae5638c61a572593c6b03b92e80d3846e0cfe7a9e893f3faf05aecd670a4017d.png";
const PUCK: &str = "https://cdn.discordapp.com/assets/content/6cb761e3e97838c7927f738882b67bd825d5eeed89633e0af126bda5f9d4e71d.png";
pub(super) const ORB: &str = "https://cdn.discordapp.com/assets/content/b39a5f2755e6da320fce10c8a4a10bdebef9926b671256b1681976198c5656d4.png";
pub(super) const KEY: &str = "https://cdn.discordapp.com/assets/content/7c23a220a6f31150648930e2ebb435aa7cc89ad57895275bed6f1900869f4de0.png";
pub(super) const STAR: &str = "https://cdn.discordapp.com/assets/content/0b1a59149e615fc048010a3c7f109f8695c8b2004712e99417fcb0dec43fcb44.png";

const HERO_TRINKETS: [Trinket; 5] = [
    Trinket { url: BOLT, size: vec2(59.0, 83.0), at: vec2(586.0, 120.0) },
    Trinket { url: PUCK, size: vec2(70.0, 59.0), at: vec2(-358.0, 271.0) },
    Trinket { url: ORB, size: vec2(100.0, 103.0), at: vec2(214.0, 75.0) },
    Trinket { url: KEY, size: vec2(85.0, 79.0), at: vec2(-465.0, 367.0) },
    Trinket { url: STAR, size: vec2(87.0, 95.0), at: vec2(-531.0, 102.0) },
];
const FOOTER_TRINKETS: [Trinket; 5] = [
    Trinket { url: BOLT, size: vec2(61.0, 86.0), at: vec2(-401.0, 491.0) },
    Trinket { url: PUCK, size: vec2(70.0, 59.0), at: vec2(238.0, 209.0) },
    Trinket { url: ORB, size: vec2(100.0, 103.0), at: vec2(-462.0, 320.0) },
    Trinket { url: KEY, size: vec2(83.0, 77.0), at: vec2(262.0, 468.0) },
    Trinket { url: STAR, size: vec2(84.0, 91.0), at: vec2(-349.0, 80.0) },
];

/// Where a box's "Take me there" goes.
#[derive(Clone, Copy)]
enum Go {
    Profiles,
    Appearance,
}

/// One of Discord's boxes: its title, line, still and button.
struct Bento {
    title: &'static str,
    line: &'static str,
    still: &'static str,
    go: Option<Go>,
}

/// What's New without experiments: one big box, then a pair.
const WHATS_NEW: [Bento; 3] = [
    Bento {
        title: "Same name. New look.",
        line: "Mix and match fonts, effects, and colors to create a display name that stands out in style.",
        still: "https://cdn.discordapp.com/assets/content/2d403069b04f11e075362fc304c28dc72d50497780c0de07c63f894a7bc68332.png",
        go: Some(Go::Profiles),
    },
    Bento {
        title: "Your client. Any color.",
        line: "Discord doesn't have to be so black and white. Create your own custom theme to make Discord uniquely yours.",
        still: "https://cdn.discordapp.com/assets/content/707aa6cdb55e6cb15a47fb11adf8f2831a7ca23f014da397c787c6c1ed7ea0e0.png",
        go: Some(Go::Appearance),
    },
    Bento {
        title: "Elevate your per-server profile",
        line: "Personalize your presence in different servers with unique avatar decorations and profile effects.",
        still: "https://discord.com/assets/27e5bfe55cd9ceac.png",
        go: Some(Go::Profiles),
    },
];

/// Best of Nitro: two big boxes (the second with its picture on the left),
/// then a pair.
const BEST_OF_NITRO: [Bento; 4] = [
    Bento {
        title: "Show off your style",
        line: "Add an animated avatar, profile theme, banner image, and more.",
        still: "https://cdn.discordapp.com/assets/content/b1476d645dd5e91c5ce647dcaa93964348a69e91306f74d19384330afd07ad94.png",
        go: Some(Go::Profiles),
    },
    Bento {
        title: "Make this place your space",
        line: "Choose from 20+ color app themes and custom app icons.",
        still: "https://cdn.discordapp.com/assets/content/14a4e932f2091109eafab5febe77a0adb77ed2e811abdd59bd28c8b8ba0d50e8.png",
        go: Some(Go::Appearance),
    },
    Bento {
        title: "Up your emoji game",
        line: "Hype, roast, and meme with custom emoji anywhere.",
        still: "https://cdn.discordapp.com/assets/content/dd32ed38e28109d89cc6d785f682cb0791307c378333c9b022bfe6a69dd0f94b.png",
        go: None,
    },
    Bento {
        title: "No limits, all fun",
        line: "Upload larger files and stream in HD up to 4K 60FPS.",
        still: "https://cdn.discordapp.com/assets/content/4d379ffac2c0b98c7b2e790c9800a35916cea7915569758b57b3d1f7f9b91682.png",
        go: None,
    },
];

/// A plan card: its title, the line over its perks, the perks (icon, text).
struct Plan {
    sku: Sku,
    title: &'static str,
    lead: Option<&'static str>,
    perks: &'static [(&'static str, &'static str)],
}

const PLANS_ON_SALE: [Plan; 2] = [
    Plan {
        sku: Sku::Basic,
        title: "Nitro Basic",
        lead: None,
        perks: &[("upload", "50MB uploads"), ("emoji", "Custom emoji anywhere"), ("super-reaction", "Unlimited Super Reactions"), ("nitro", "Special Nitro badge on your profile")],
    },
    Plan {
        sku: Sku::Nitro,
        title: "Nitro",
        lead: Some("Everything in Basic, plus"),
        perks: &[
            ("upload", "1GB uploads"),
            ("emoji", "Custom emoji anywhere"),
            ("super-reaction", "Unlimited Super Reactions"),
            ("screen", "HD video streaming"),
            ("boost", "2 Server Boosts"),
            ("profile", "Custom profiles and more!"),
        ],
    },
];

/// A cell of the comparison.
#[derive(Clone, Copy)]
enum Cell {
    Yes,
    No,
    Text(&'static str),
}

use Cell::{No, Yes};

/// A comparison row: the perk, and what Basic and Nitro give.
type Row = (&'static str, Cell, Cell);

/// Compare Our Plans: its groups, each a title and rows of (perk, Basic,
/// Nitro). (Discord's Nitro Rewards group and Orbs row come from experiments.)
const COMPARE: [(&str, &[Row]); 3] = [
    ("Show off your style", &[("Nitro profile badge", Yes, Yes), ("Custom per-server profiles", No, Yes), ("Personalized entrance sounds", No, Yes), ("Display Name Styles", No, Yes)]),
    (
        "Make this place your space",
        &[
            ("Animated and custom emojis anywhere", Yes, Yes),
            ("Custom stickers anywhere", Yes, Yes),
            ("Custom app icons", Yes, Yes),
            ("Custom Soundboard sounds anywhere", No, Yes),
            ("20+ app color themes", No, Yes),
        ],
    ),
    (
        "No limits, all fun",
        &[
            ("Larger File Uploads", Cell::Text("50 MB"), Cell::Text("1 GB")),
            ("Custom video backgrounds", Yes, Yes),
            ("Super Reactions", Yes, Yes),
            ("Keep Quest avatar decorations rewards longer", No, Yes),
            ("HD streaming", No, Yes),
            ("2 Boosts + 30% off extra Boosts", No, Yes),
            ("3 Nitro friend passes", No, Yes),
            ("Shop member pricing, and exclusive items", No, Yes),
            ("Early Access", No, Yes),
            ("Longer messages up to 4000 characters", No, Yes),
            ("Join up to 200 servers", No, Yes),
        ],
    ),
];

/// The floating bar's spring.
const BAR_SPRING: Spring = Spring::new(120.0, 12.0);

/// What a click on the page asks for.
enum Act {
    Open(&'static str),
    Settings(SettingsTab),
}

/// A plan as priced for you.
struct Priced {
    yearly: Option<String>,
    monthly: Option<String>,
    /// The yearly price spread over its months.
    per_month: Option<String>,
}

/// Nitro Basic's and Nitro's.
type Prices = [Priced; 2];

/// egui memory: the pass the page was last drawn on.
fn shown_id() -> Id {
    Id::new("nitro_home_shown")
}

/// Every picture the page loads.
fn pictures() -> impl Iterator<Item = &'static str> {
    [BACKDROP, HERO_WUMPUS, FOOTER_WUMPUS, ASTRONAUT]
        .into_iter()
        .chain(COLUMN_GLOW.iter().map(|g| g.0))
        .chain(HERO_TRINKETS.iter().map(|t| t.url))
        .chain(WHATS_NEW.iter().chain(&BEST_OF_NITRO).map(|b| b.still))
}

/// Let go of the page's pictures once it hasn't been drawn for a frame
/// (opened again, they come from the disk cache). Called every frame.
pub(crate) fn let_go_unless_shown(ctx: &egui::Context) {
    let Some(pass) = ctx.data(|d| d.get_temp::<u64>(shown_id())) else { return };
    if pass + 1 < ctx.cumulative_pass_nr() {
        ctx.data_mut(|d| d.remove::<u64>(shown_id()));
        for url in pictures() {
            ctx.forget_image(url);
        }
    }
}

impl RustCord {
    /// Nitro Home's marketing page.
    pub(crate) fn nitro_marketing_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // (Read before `data_mut`: a context call inside it would lock up.)
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(shown_id(), pass));
        let prices: Prices =
            [Sku::Basic, Sku::Nitro].map(|sku| Priced { yearly: self.nitro_price(sku, Interval::Year), monthly: self.nitro_price(sku, Interval::Month), per_month: self.nitro_yearly_per_month(sku) });
        let page = ui.max_rect();
        ui.painter().rect_filled(page, 0.0, PAGE);

        let jump_id = Id::new("nitro_home_jump");
        let jump: Option<usize> = ctx.data_mut(|d| d.remove_temp(jump_id));
        let mut act = None;
        let mut tops = [0.0_f32; SECTIONS.len()];
        let mut hero = Rect::NOTHING;
        let mut plans = Rect::NOTHING;
        let mut rest = f32::INFINITY;
        let out = ScrollArea::vertical().id_salt("nitro_home").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let w = ui.available_width();
            let cx = ui.max_rect().center().x;
            let col = (w - 193.0).clamp(320.0, COLUMN);
            let left = cx - col / 2.0;
            let origin = ui.cursor().top();
            let mut mark = |ui: &mut Ui, i: usize| {
                let top = ui.cursor().top();
                tops[i] = top - origin;
                if jump == Some(i) {
                    // (Under the bar, with the heading's own room above it.)
                    let above = if i == HOME { 0.0 } else { NAV_H + 32.0 };
                    ui.scroll_to_rect(Rect::from_min_size(pos2(cx, top - above), vec2(1.0, 1.0)), Some(Align::TOP));
                }
            };

            mark(ui, HOME);
            hero = hero_ui(ui, cx, w, &mut act);
            ui.add_space(SECTION_GAP);
            mark(ui, 1);
            heading(ui, cx, w, "What's New");
            ui.add_space(32.0);
            big_box(ui, left, col, &WHATS_NEW[0], false, &mut act);
            ui.add_space(32.0);
            pair(ui, left, col, [&WHATS_NEW[1], &WHATS_NEW[2]], &mut act);
            ui.add_space(SECTION_GAP);
            mark(ui, 2);
            heading(ui, cx, w, "Best of Nitro");
            ui.add_space(32.0);
            big_box(ui, left, col, &BEST_OF_NITRO[0], false, &mut act);
            ui.add_space(32.0);
            big_box(ui, left, col, &BEST_OF_NITRO[1], true, &mut act);
            ui.add_space(32.0);
            pair(ui, left, col, [&BEST_OF_NITRO[2], &BEST_OF_NITRO[3]], &mut act);
            ui.add_space(164.0);
            mark(ui, PLANS);
            heading(ui, cx, w, "Pick Your Plan");
            ui.add_space(112.0);
            plans = plan_cards(ui, cx, w, &prices, &mut act);
            ui.add_space(180.0);
            mark(ui, 4);
            heading(ui, cx, w, "Compare Our Plans");
            ui.add_space(64.0);
            compare(ui, cx, col.min(1080.0), &prices);
            ui.add_space(59.0);
            rest = closing(ui, cx, w);
        });

        let view = out.inner_rect;
        let offset = out.state.offset.y;
        // The section in view: the last one starting above the upper third.
        let line = offset + view.height() / 3.0;
        let active = tops.iter().rposition(|top| *top <= line).unwrap_or(HOME);
        if let Some(i) = nav_bar(ui, view, offset, active, &mut act) {
            ctx.data_mut(|d| d.insert_temp(jump_id, i));
            ctx.request_repaint();
        }
        floating_bar(ui, view, hero, plans, rest, &mut act);

        match act {
            Some(Act::Open(url)) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            Some(Act::Settings(tab)) => {
                self.settings_tab = tab;
                self.settings_open = true;
            }
            None => {}
        }
    }
}

/// `s` in `font`, wrapped at `wrap`, lines `line_height` apart, letters
/// `spacing` further apart; centred lines are centred on x = 0.
#[allow(clippy::too_many_arguments)]
pub(super) fn text(ui: &Ui, s: &str, font: FontId, color: Color32, wrap: f32, line_height: f32, centered: bool, spacing: f32) -> Arc<Galley> {
    let format = TextFormat { font_id: font, color, line_height: Some(line_height), extra_letter_spacing: spacing, ..Default::default() };
    let mut job = LayoutJob::single_section(s.to_owned(), format);
    job.wrap.max_width = wrap.max(1.0);
    if centered {
        job.halign = Align::Center;
    }
    ui.fonts(|f| f.layout_job(job))
}

/// Discord's display face here: Ginto Nord, bold italic.
pub(super) fn ginto(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(crate::style::GINTO_BOLD_ITALIC.into()))
}

pub(super) fn picture(ui: &Ui, url: &str, rect: Rect) {
    if ui.is_rect_visible(rect) {
        egui::Image::new(url).show_loading_spinner(false).paint_at(ui, rect);
    }
}

/// A picture filling `rect` (cut to its shape, like CSS `cover`), rounded by `r`.
pub(super) fn cover(ui: &Ui, url: &str, rect: Rect, r: f32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let image = egui::Image::new(url).show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), rect.size()) else {
        ui.painter().rect_filled(rect, r, CARD);
        return;
    };
    let (img, want) = (texture.size.x / texture.size.y.max(1.0), rect.width() / rect.height().max(1.0));
    let uv = if img > want {
        let keep = want / img;
        Rect::from_min_max(pos2(0.5 - keep / 2.0, 0.0), pos2(0.5 + keep / 2.0, 1.0))
    } else {
        let keep = img / want;
        Rect::from_min_max(pos2(0.0, 0.5 - keep / 2.0), pos2(1.0, 0.5 + keep / 2.0))
    };
    let mut shape = RectShape::filled(rect, r, Color32::WHITE);
    shape.fill_texture_id = texture.id;
    shape.uv = uv;
    ui.painter().add(shape);
}

/// A picture `h` tall, its own shape wide, with its right edge at `right`.
pub(super) fn picture_tall(ui: &Ui, url: &str, right: f32, top: f32, h: f32) {
    let image = egui::Image::new(url).show_loading_spinner(false);
    if let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), vec2(h, h)) {
        let w = h * texture.size.x / texture.size.y.max(1.0);
        picture(ui, url, Rect::from_min_max(pos2(right - w, top), pos2(right, top + h)));
    }
}

fn trinkets(ui: &Ui, cx: f32, top: f32, list: &[Trinket]) {
    for t in list {
        let rect = Rect::from_min_size(pos2(cx + t.at.x, top + t.at.y), t.size);
        picture(ui, t.url, rect);
    }
}

/// A settings icon in `color`, `size` square, centred on `c`.
pub(super) fn glyph(ui: &Ui, name: &str, color: Color32, c: Pos2, size: f32) {
    if let Some(src) = icon(name, color) {
        egui::Image::new(src).paint_at(ui, Rect::from_center_size(c, vec2(size, size)));
    }
}

/// The page's buttons.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Look {
    /// White with black words (Subscribe).
    White,
    /// Grey glass with white words (Gift Nitro, Take me there).
    Glass,
    /// Dark glass (the bar's Gift Nitro).
    Dark,
}

/// A button at `rect`: an icon (name, size) before the label.
pub(super) fn button(ui: &mut Ui, rect: Rect, id: Id, look: Look, label: &str, lead: Option<(&str, f32)>, font: FontId) -> Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    paint_button(ui, rect, &resp, look, label, lead, font);
    resp
}

fn paint_button(ui: &Ui, rect: Rect, resp: &Response, look: Look, label: &str, lead: Option<(&str, f32)>, font: FontId) {
    let (pressed, hovered) = (resp.is_pointer_button_down_on(), resp.hovered());
    let (fill, edge, fg) = match look {
        Look::White => (
            match (pressed, hovered) {
                (true, _) => WHITE_PRESSED,
                (false, true) => WHITE_HOVER,
                _ => Color32::WHITE,
            },
            Color32::TRANSPARENT,
            Color32::BLACK,
        ),
        Look::Glass => (if hovered { GLASS_HOVER } else { GLASS }, GLASS_EDGE, STRONG),
        Look::Dark => (Color32::from_black_alpha(if hovered { 170 } else { 143 }), GLASS_EDGE, STRONG),
    };
    ui.painter().rect(rect, 8.0, fill, Stroke::new(1.0_f32, edge));
    let g = ui.painter().layout_no_wrap(tr(label).to_owned(), font, fg);
    let (lead_w, gap) = lead.map_or((0.0, 0.0), |(_, s)| (s, 8.0));
    let x = rect.center().x - (lead_w + gap + g.size().x) / 2.0;
    if let Some((name, size)) = lead {
        glyph(ui, name, fg, pos2(x + size / 2.0, rect.center().y), size);
    }
    ui.painter().galley(pos2(x + lead_w + gap, rect.center().y - g.size().y / 2.0), g, fg);
}

/// Subscribe (to Nitro) and Gift Nitro side by side from `x`.
fn subscribe_and_gift(ui: &mut Ui, x: f32, y: f32, key: &str, act: &mut Option<Act>) {
    let subscribe = Rect::from_min_size(pos2(x, y), vec2(125.0, 40.0));
    let gift = Rect::from_min_size(pos2(subscribe.right() + 16.0, y), vec2(121.0, 40.0));
    let tip = tr("Opens on discord.com");
    if button(ui, subscribe, Id::new((key, "subscribe")), Look::White, "Subscribe", Some(("nitro", 20.0)), medium(16.0)).on_hover_text(tip).clicked() {
        *act = Some(Act::Open(checkout(Sku::Nitro)));
    }
    if button(ui, gift, Id::new((key, "gift")), Look::Glass, "Gift Nitro", Some(("gift", 16.0)), medium(16.0)).on_hover_text(tip).clicked() {
        *act = Some(Act::Open(GIFT_URL));
    }
}

/// The hero: Discord's backdrop, the trinkets and Wumpus, "UNLOCK A WORLD
/// OF PERKS WITH NITRO", Subscribe and Gift Nitro. Its rect.
fn hero_ui(ui: &mut Ui, cx: f32, w: f32, act: &mut Option<Act>) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(w, 340.0), Sense::hover());
    let inner = 800.0_f32.min(w - 48.0);
    // (The backdrop runs on under the first heading, fading into the page.)
    picture(ui, BACKDROP, Rect::from_min_size(pos2(cx - 1000.0, rect.top()), vec2(2000.0, 500.0)));
    trinkets(ui, cx, rect.top(), &HERO_TRINKETS);
    picture_tall(ui, HERO_WUMPUS, cx + inner / 2.0 + 155.0, rect.top() + 200.0, 293.0);
    let title = text(ui, &tr("Unlock a World of Perks with Nitro").to_uppercase(), ginto(58.0), STRONG, inner, 58.0, true, -1.16);
    ui.painter().galley(pos2(cx, rect.top() + 120.0), title, STRONG);
    subscribe_and_gift(ui, cx - 131.0, rect.top() + 260.0, "nitro_home_hero", act);
    let note = text(ui, tr("Nitro is a recurring subscription. Cancel anytime in your settings."), medium(12.0), MUTED, inner, 16.0, true, 0.0);
    ui.painter().galley(pos2(cx, rect.top() + 324.0), note, MUTED);
    rect
}

/// A section's heading: Ginto, uppercase, centred, 34 tall.
fn heading(ui: &mut Ui, cx: f32, w: f32, english: &str) {
    let g = text(ui, &tr(english).to_uppercase(), ginto(32.0), STRONG, w - 48.0, 34.0, true, 0.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
    ui.painter().galley(pos2(cx, r.top()), g, STRONG);
}

/// A box's purple glow: Discord's gradient along it, showing at the top and
/// fading towards the bottom's middle.
pub(super) fn glow(ui: &Ui, rect: Rect, r: f32, from: Color32, to: Color32) {
    gradient::shaded(ui.painter(), rect, r, 24, 12, |q| {
        let x = ((q.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let y = ((q.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        // (CSS: radial-gradient(100% 100% at 50% 100%, transparent 60%, black).)
        let reach = ((x - 0.5).powi(2) + (1.0 - y).powi(2)).sqrt();
        let mask = ((reach - 0.6) / 0.4).clamp(0.0, 1.0);
        from.lerp_to_gamma(to, x).gamma_multiply(mask)
    });
}

/// The boxes' purple, left (159, 86, 242) and right (63, 23, 136): 30 % in
/// a layer at 30 %, so 9 % (as measured on Discord's page).
const BOX_GLOW: (Color32, Color32) = (Color32::from_rgba_premultiplied(14, 8, 22, 23), Color32::from_rgba_premultiplied(6, 2, 12, 23));

fn box_bg(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, 16.0, BOX);
    glow(ui, rect, 16.0, BOX_GLOW.0, BOX_GLOW.1);
}

/// "Take me there", from `at` (top left).
fn take_me_there(ui: &mut Ui, at: Pos2, b: &Bento, act: &mut Option<Act>) {
    let Some(go) = b.go else { return };
    let rect = Rect::from_min_size(at, vec2(129.0, 40.0));
    if button(ui, rect, Id::new(("nitro_home_go", b.title)), Look::Glass, "Take me there", None, medium(16.0)).clicked() {
        *act = Some(Act::Settings(match go {
            Go::Profiles => SettingsTab::Profiles,
            Go::Appearance => SettingsTab::Appearance,
        }));
    }
}

/// A big box: the still on one side (`media_left`), the words on the other,
/// in the middle.
fn big_box(ui: &mut Ui, left: f32, col: f32, b: &Bento, media_left: bool, act: &mut Option<Act>) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 424.0), Sense::hover());
    let rect = Rect::from_min_size(pos2(left, row.top()), vec2(col, 424.0));
    if !ui.is_rect_visible(rect) {
        return;
    }
    box_bg(ui, rect);
    let media_w = (col - 406.0).max(160.0);
    let (media_x, text_x) = if media_left { (rect.left() + 12.0, rect.left() + 12.0 + media_w + 24.0) } else { (rect.right() - 12.0 - media_w, rect.left() + 36.0) };
    cover(ui, b.still, Rect::from_min_size(pos2(media_x, rect.top() + 12.0), vec2(media_w, 400.0)), 16.0);
    let wrap = 334.0_f32.min(col - media_w - 60.0);
    let title = text(ui, tr(b.title), bold_font(32.0), STRONG, wrap, 40.0, false, 0.0);
    let line = text(ui, tr(b.line), medium(16.0), TEXT, wrap, 20.0, false, 0.0);
    let h = title.size().y + 12.0 + line.size().y + if b.go.is_some() { 24.0 + 40.0 } else { 0.0 };
    let top = rect.center().y - h / 2.0;
    let line_top = top + title.size().y + 12.0;
    let button_top = line_top + line.size().y + 24.0;
    ui.painter().galley(pos2(text_x, top), title, STRONG);
    ui.painter().galley(pos2(text_x, line_top), line, TEXT);
    take_me_there(ui, pos2(text_x, button_top), b, act);
}

/// Two boxes side by side: the still on top, the words under it.
fn pair(ui: &mut Ui, left: f32, col: f32, boxes: [&Bento; 2], act: &mut Option<Act>) {
    let w = ((col - 31.0) / 2.0).floor();
    let wrap = w - 88.0;
    let laid = boxes.map(|b| (text(ui, tr(b.title), bold_font(24.0), STRONG, wrap, 32.0, false, 0.0), text(ui, tr(b.line), medium(16.0), TEXT, wrap, 20.0, false, 0.0)));
    let media_h = ((w - 24.0) * 288.0 / 513.0).round();
    let h = boxes.iter().zip(&laid).map(|(b, (title, line))| 12.0 + media_h + 24.0 + title.size().y + 12.0 + line.size().y + if b.go.is_some() { 24.0 + 40.0 } else { 0.0 } + 56.0).fold(0.0, f32::max);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    if !ui.is_rect_visible(row) {
        return;
    }
    for (i, (b, (title, line))) in boxes.into_iter().zip(laid).enumerate() {
        let rect = Rect::from_min_size(pos2(left + i as f32 * (w + 31.0), row.top()), vec2(w, h));
        box_bg(ui, rect);
        cover(ui, b.still, Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(w - 24.0, media_h)), 16.0);
        let x = rect.left() + 44.0;
        let top = rect.top() + 12.0 + media_h + 24.0;
        let line_top = top + title.size().y + 12.0;
        let button_top = line_top + line.size().y + 24.0;
        ui.painter().galley(pos2(x, top), title, STRONG);
        ui.painter().galley(pos2(x, line_top), line, TEXT);
        take_me_there(ui, pos2(x, button_top), b, act);
    }
}

/// egui memory: the plan picked on each card (Nitro starts on yearly).
fn picked_id(sku: Sku) -> Id {
    Id::new(("nitro_home_picked", sku as u8))
}

/// The two plans to pick from. Their rect.
fn plan_cards(ui: &mut Ui, cx: f32, w: f32, prices: &Prices, act: &mut Option<Act>) -> Rect {
    let card_w = 400.0_f32.min(((w - 24.0 - 48.0) / 2.0).floor());
    let (row, _) = ui.allocate_exact_size(vec2(w, 620.0), Sense::hover());
    let left = cx - card_w - 12.0;
    for (i, plan) in PLANS_ON_SALE.iter().enumerate() {
        let rect = Rect::from_min_size(pos2(left + i as f32 * (card_w + 24.0), row.top()), vec2(card_w, 620.0));
        let nitro = plan.sku == Sku::Nitro;
        card_bg(ui, rect, nitro);
        if nitro {
            // (The astronaut leans out over the card's top.)
            picture(ui, ASTRONAUT, Rect::from_min_size(rect.min + vec2(card_w - 229.0, -55.0), vec2(380.0, 270.0)));
        }
        let painter = ui.painter();
        let title = text(ui, &tr(plan.title).to_uppercase(), ginto(32.0), STRONG, card_w - 48.0, 34.0, false, 0.0);
        painter.galley(rect.min + vec2(25.0, 25.0), title, STRONG);
        let mut y = rect.top() + 95.0;
        if let Some(lead) = plan.lead {
            painter.text(pos2(rect.left() + 25.0, y), Align2::LEFT_TOP, tr(lead), bold_font(14.0), STRONG);
            y += 34.0;
        }
        for (k, (name, label)) in plan.perks.iter().enumerate() {
            let top = y + k as f32 * 32.0;
            glyph(ui, name, STRONG, pos2(rect.left() + 34.0, top + 10.0), 18.0);
            let g = text(ui, tr(label), medium(16.0), TEXT, card_w - 78.0, 20.0, false, 0.0);
            ui.painter().galley(pos2(rect.left() + 53.0, top), g, TEXT);
        }
        ui.painter().hline(rect.left() + 1.0..=rect.right() - 1.0, rect.top() + 358.5, Stroke::new(1.0_f32, GLASS));

        // Yearly, then monthly: pick one.
        let id = picked_id(plan.sku);
        let mut picked: Option<Interval> = ui.data(|d| d.get_temp(id)).unwrap_or(if nitro { Some(Interval::Year) } else { None });
        let priced = &prices[i];
        // (Nitro's yearly plan also says what it comes to a month.)
        let per_month = priced.per_month.as_ref().filter(|_| nitro).map(|m| trf("{price}/month billed annually", &[("price", m)]));
        for (k, (every, label, price, note)) in [(Interval::Year, "Yearly", &priced.yearly, per_month), (Interval::Month, "Monthly", &priced.monthly, None)].into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.left() + 21.0, rect.top() + 379.0 + k as f32 * 84.0), vec2(card_w - 42.0, 76.0));
            let resp = ui.interact(r, Id::new((id, k)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = picked == Some(every);
            let p = ui.painter();
            if on || resp.hovered() {
                p.rect_filled(r, 16.0, PICKED);
            }
            if on {
                let mut edge = Vec::new();
                rounded_rectangle(&mut edge, r.shrink(0.5), Rounding::same(15.5));
                let (x0, w) = (r.left(), r.width());
                let stroke = PathStroke::new_uv(1.0_f32, move |_, q| PICKED_EDGE.0.lerp_to_gamma(PICKED_EDGE.1, ((q.x - x0) / w).clamp(0.0, 1.0)));
                p.add(PathShape { points: edge, closed: true, fill: Color32::TRANSPARENT, stroke });
            }
            // Discord's radio: a blurple disc with a white dot, or a grey ring.
            let c = pos2(r.left() + 29.0, r.center().y);
            if on {
                p.circle_filled(c, 12.0, BLURPLE);
                p.circle_filled(c, 4.5, Color32::WHITE);
            } else {
                p.circle_stroke(c, 11.0, Stroke::new(1.5_f32, RING));
            }
            let label = text(ui, tr(label), bold_font(16.0), STRONG, r.width() - 140.0, 20.0, false, 0.0);
            let note = note.map(|n| text(ui, &n, medium(14.0), MUTED, r.width() - 140.0, 18.0, false, 0.0));
            let h = label.size().y + note.as_ref().map_or(0.0, |n| n.size().y);
            let top = r.center().y - h / 2.0;
            let label_h = label.size().y;
            ui.painter().galley(pos2(r.left() + 53.0, top), label, STRONG);
            if let Some(n) = note {
                ui.painter().galley(pos2(r.left() + 53.0, top + label_h), n, MUTED);
            }
            if let Some(price) = price {
                ui.painter().text(pos2(r.right() - 17.0, r.center().y), Align2::RIGHT_CENTER, price, bold_font(20.0), STRONG);
            }
            if resp.clicked() {
                picked = Some(every);
            }
        }
        ui.data_mut(|d| d.insert_temp(id, picked));

        // (Like Discord's, a card's Subscribe waits for a plan to be picked.)
        let b = Rect::from_min_size(pos2(rect.left() + 21.0, rect.top() + 559.0), vec2(card_w - 42.0, 40.0));
        let id = Id::new(("nitro_home_plan", i));
        if picked.is_some() {
            if button(ui, b, id, Look::White, "Subscribe", Some(("nitro", 20.0)), medium(16.0)).on_hover_text(tr("Opens on discord.com")).clicked() {
                *act = Some(Act::Open(checkout(plan.sku)));
            }
        } else {
            let resp = ui.interact(b, id, Sense::hover());
            let mut faded = ui.new_child(UiBuilder::new().max_rect(b));
            faded.set_opacity(0.5);
            paint_button(&faded, b, &resp, Look::Glass, "Subscribe", Some(("nitro", 20.0)), medium(16.0));
        }
    }
    row
}

/// A plan card's ground: Nitro's with its pink glow.
fn card_bg(ui: &Ui, rect: Rect, nitro: bool) {
    ui.painter().rect_filled(rect, 24.0, CARD);
    if nitro {
        // (Discord's nitro-pink glow at 40 %: (140, 20, 130) → (20, 20, 202).)
        glow(ui, rect, 24.0, Color32::from_rgba_premultiplied(56, 8, 52, 102), Color32::from_rgba_premultiplied(8, 8, 81, 102));
    }
    ui.painter().rect_stroke(rect.shrink(0.5), 24.0, Stroke::new(1.0_f32, SUBTLE));
}

/// Compare Our Plans: a header with each plan and its price, then the
/// groups' rows, Nitro's column outlined under "Popular".
fn compare(ui: &mut Ui, cx: f32, w: f32, prices: &Prices) {
    const ROW: f32 = 69.0;
    let rows: usize = COMPARE.iter().map(|(_, rows)| rows.len()).sum();
    // (Header 42 + 16 and its rule, 42 to the first group; each group's title
    // 42 over its rows, 24 between groups.)
    let h = 59.0 + 42.0 + COMPARE.len() as f32 * 42.0 + rows as f32 * ROW + (COMPARE.len() - 1) as f32 * 24.0;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let table = Rect::from_min_size(pos2(cx - w / 2.0, row.top()), vec2(w, h));
    let centers = [table.right() - 270.0, table.right() - 90.0];
    let column = Rect::from_min_max(pos2(table.right() - 180.0, table.top() - 31.0), pos2(table.right(), table.bottom() - 3.0));
    if ui.is_rect_visible(column) {
        nitro_column(ui, column);
    }
    if ui.is_rect_visible(Rect::from_min_size(table.min, vec2(w, 59.0))) {
        let g = text(ui, tr("Pricing and Features"), bold_font(24.0), STRONG, w - 400.0, 32.0, false, 0.0);
        ui.painter().galley(table.min, g, STRONG);
        for (k, (name, sku)) in [("Basic", 0), ("Nitro", 1)].into_iter().enumerate() {
            let g = ui.painter().layout_no_wrap(tr(name).to_owned(), bold_font(14.0), STRONG);
            let x = centers[k] - (20.0 + 4.0 + g.size().x) / 2.0;
            glyph(ui, "nitro", STRONG, pos2(x + 10.0, table.top() + 10.0), 20.0);
            ui.painter().galley(pos2(x + 24.0, table.top() + 1.0), g, STRONG);
            if let Some(price) = &prices[sku].monthly {
                ui.painter().text(pos2(centers[k], table.top() + 24.0), Align2::CENTER_TOP, price, bold_font(14.0), STRONG);
            }
        }
        ui.painter().hline(table.x_range(), table.top() + 58.5, Stroke::new(1.0_f32, RULE));
    }
    let mut y = table.top() + 59.0 + 42.0;
    for (g, (title, items)) in COMPARE.iter().enumerate() {
        if g > 0 {
            y += 24.0;
        }
        if ui.is_rect_visible(Rect::from_min_size(pos2(table.left(), y), vec2(w, 24.0))) {
            ui.painter().text(pos2(table.left(), y), Align2::LEFT_TOP, tr(title), bold_font(20.0), STRONG);
        }
        y += 42.0;
        for (label, basic, nitro) in items.iter() {
            let r = Rect::from_min_size(pos2(table.left(), y), vec2(w, ROW));
            y += ROW;
            if !ui.is_rect_visible(r) {
                continue;
            }
            ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0_f32, RULE));
            let g = text(ui, tr(label), medium(16.0), TEXT, w - 400.0, 20.0, false, 0.0);
            ui.painter().galley(pos2(r.left(), r.top() + 24.0), g, TEXT);
            for (k, cell) in [basic, nitro].into_iter().enumerate() {
                let c = pos2(centers[k], r.top() + 34.0);
                match cell {
                    Cell::Yes => glyph(ui, "check", STRONG, c, 18.0),
                    Cell::No => glyph(ui, "cross", MUTED, c, 16.0),
                    Cell::Text(s) => {
                        ui.painter().text(c, Align2::CENTER_CENTER, tr(s), medium(16.0), STRONG);
                    }
                }
            }
        }
    }
}

/// Nitro's column: its glow, a 2 px edge running pink to blurple, and the
/// "Popular" pill across its top.
fn nitro_column(ui: &Ui, rect: Rect) {
    let p = ui.painter();
    // (The glow pictures are a pixel wider than the column: cut to it.)
    let inside = p.with_clip_rect(rect.intersect(p.clip_rect()));
    for (url, h) in COLUMN_GLOW {
        let r = Rect::from_min_size(rect.min, vec2(181.0, h));
        if let Ok(egui::load::TexturePoll::Ready { texture }) = egui::Image::new(url).load_for_size(ui.ctx(), r.size()) {
            inside.image(texture.id, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
    }
    let mut edge = Vec::new();
    rounded_rectangle(&mut edge, rect.expand(1.0), Rounding::same(11.0));
    let (top, h) = (rect.top(), rect.height());
    p.add(PathShape { points: edge, closed: true, fill: Color32::TRANSPARENT, stroke: PathStroke::new_uv(2.0_f32, move |_, q| PINK.lerp_to_gamma(BLURPLE, ((q.y - top) / h).clamp(0.0, 1.0))) });
    let label = ui.painter().layout_no_wrap(tr("Popular").to_uppercase(), bold_font(10.0), Color32::WHITE);
    let pill = Rect::from_center_size(pos2(rect.center().x, rect.top() + 1.5), vec2(label.size().x + 26.0, 29.0));
    p.rect_filled(pill, 16.0, BASE_LOWER);
    gradient::rounded_rect(p, pill, 14.5, 90.0, &[(0.0, Color32::from_rgb(133, 29, 143)), (1.0 / 1.2, Color32::from_rgb(29, 33, 74))]);
    p.galley(pill.center() - label.size() / 2.0, label, Color32::WHITE);
}

/// The closing call: Wumpus among the trinkets and "WHAT ARE YOU WAITING
/// FOR?". Where the floating bar rests (its bottom edge).
fn closing(ui: &mut Ui, cx: f32, w: f32) -> f32 {
    let (rect, _) = ui.allocate_exact_size(vec2(w, 294.0 + 144.0 + 317.0), Sense::hover());
    picture(ui, FOOTER_WUMPUS, Rect::from_min_size(pos2(cx - 137.5, rect.top()), vec2(275.0, 275.0)));
    trinkets(ui, cx, rect.top(), &FOOTER_TRINKETS);
    let g = text(ui, &tr("What are you waiting for?").to_uppercase(), ginto(72.0), STRONG, 800.0_f32.min(w - 48.0), 72.0, true, 0.0);
    ui.painter().galley(pos2(cx, rect.top() + 294.0), g, STRONG);
    rect.bottom() - 64.0
}

/// The sticky bar: the Nitro mark, the sections (the one in view
/// underlined), and Gift Nitro. The section clicked.
fn nav_bar(ui: &mut Ui, view: Rect, offset: f32, active: usize, act: &mut Option<Act>) -> Option<usize> {
    let bar = Rect::from_min_size(view.min, vec2(view.width(), NAV_H));
    let p = ui.painter();
    // Discord blurs what passes under it; RustCord darkens it as the page
    // scrolls under.
    let shade = (offset / 120.0).clamp(0.0, 1.0);
    if shade > 0.0 {
        p.rect_filled(bar, 0.0, PAGE.gamma_multiply(0.92 * shade));
    }
    p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0_f32, RULE));
    glyph(ui, "nitro", STRONG, pos2(bar.left() + 28.0, bar.center().y), 24.0);
    let mut clicked = None;
    let mut x = bar.left() + 64.0;
    for (i, label) in SECTIONS.iter().enumerate() {
        let g = ui.painter().layout_no_wrap(tr(label).to_owned(), FontId::proportional(16.0), TEXT);
        let r = Rect::from_min_size(pos2(x, bar.top()), vec2(g.size().x, NAV_H));
        let resp = ui.interact(r, Id::new(("nitro_home_tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = if i == active || resp.hovered() { STRONG } else { TEXT };
        ui.painter().galley(pos2(x, bar.center().y - g.size().y / 2.0), g, color);
        if i == active {
            ui.painter().rect_filled(Rect::from_min_max(pos2(r.left(), bar.bottom() - 2.0), r.right_bottom()), 1.0, STRONG);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
        x = r.right() + 20.0;
    }
    let gift = Rect::from_min_size(pos2(bar.right() - 16.0 - 101.0, bar.top() + 8.0), vec2(101.0, 32.0));
    if button(ui, gift, Id::new("nitro_home_bar_gift"), Look::Dark, "Gift Nitro", Some(("gift", 16.0)), medium(14.0)).on_hover_text(tr("Opens on discord.com")).clicked() {
        *act = Some(Act::Open(GIFT_URL));
    }
    clicked
}

/// How far the floating bar is in (0 hidden, 1 shown, past 1 while it
/// overshoots), heading for `show`.
fn bar_motion(ctx: &egui::Context, show: bool) -> f32 {
    let id = Id::new("nitro_home_bar");
    let now = ctx.input(|i| i.time);
    let (target, since, from) = ctx.data(|d| d.get_temp::<(bool, f64, f32)>(id)).unwrap_or((false, f64::NEG_INFINITY, 0.0));
    let goal = if target { 1.0 } else { 0.0 };
    let (p, done) = BAR_SPRING.progress((now - since) as f32);
    let at = if done || !motion::enabled() { goal } else { from + (goal - from) * p };
    if show != target {
        ctx.data_mut(|d| d.insert_temp(id, (show, now, at)));
        ctx.request_repaint();
    } else if !done {
        ctx.request_repaint();
    }
    at
}

/// Subscribe and Gift Nitro floating above the bottom while neither the hero
/// nor the plans are in view; at the page's end it rests in its own place.
fn floating_bar(ui: &mut Ui, view: Rect, hero: Rect, plans: Rect, rest: f32, act: &mut Option<Act>) {
    let plans_seen = plans.intersect(view);
    let plans_shown = plans_seen.is_positive() && plans_seen.area() >= plans.area() * 0.1;
    let at = bar_motion(ui.ctx(), !hero.intersects(view) && !plans_shown);
    if at <= 0.001 {
        return;
    }
    let bottom = view.bottom().min(rest) - 64.0 * at;
    let bar = Rect::from_min_size(pos2(view.center().x - 141.0, bottom - 64.0), vec2(282.0, 64.0));
    let mut bui = ui.new_child(UiBuilder::new().max_rect(bar));
    bui.set_opacity(at.min(1.0));
    let p = bui.painter();
    p.add(Shadow { offset: vec2(0.0, 1.0), blur: 4.0, spread: 0.0, color: Color32::from_black_alpha(36) }.as_shape(bar, 12.0));
    p.rect_filled(bar, 12.0, BAR);
    subscribe_and_gift(&mut bui, bar.left() + 12.0, bar.top() + 12.0, "nitro_home_float", act);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_the_page_uses_exists() {
        let names = PLANS_ON_SALE.iter().flat_map(|plan| plan.perks.iter().map(|(name, _)| *name)).chain(["nitro", "gift", "check", "cross"]);
        for name in names {
            assert!(icon(name, Color32::WHITE).is_some(), "{name}");
        }
    }

    #[test]
    fn the_comparison_lists_every_row_once() {
        let mut seen = std::collections::HashSet::new();
        for (_, rows) in COMPARE {
            for (label, ..) in rows {
                assert!(seen.insert(*label), "{label}");
            }
        }
        assert_eq!(seen.len(), 20);
    }
}
