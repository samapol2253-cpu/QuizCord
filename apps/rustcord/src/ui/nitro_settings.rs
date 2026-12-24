//! Settings → Nitro, as Discord web draws it inside User Settings.
//!
//! Nitro subscribers get their plan: the Nitro card with its price, perks,
//! Learn More (Nitro Home) and Manage Plan (Subscriptions), Gift Nitro, and
//! What You've Got. Everyone else gets the marketing page: a hero with
//! Subscribe and Gift Nitro, the two plans at your prices, Favorite Nitro
//! Perks, the plan comparison, and a bar with both buttons once they have
//! scrolled away; Basic and Classic subscribers first get a line pointing at
//! their Subscriptions page. Which page, and when it's ready, is decided as
//! Discord decides it (see `ui::nitro`). Paying happens on discord.com, as
//! everywhere else in RustCord.
//!
//! The pictures are Discord's own files, loaded from discord.com as the web
//! client loads them, and let go of again when the page closes.

use super::gradient;
use super::motion::{self, Spring};
use super::nitro::{self, Gate, Interval, Sku};
use super::settings_icons::{icon, shape};
use crate::app::{RustCord, SettingsTab};
use crate::features::StorePage;
use crate::i18n::{tr, trf};
use crate::style::{bold_font, medium, Theme};
use eframe::egui::{
    self,
    epaint::{tessellator::path::rounded_rectangle, PathShape, PathStroke, Shadow},
    pos2,
    text::LayoutJob,
    vec2, Align, Align2, Color32, FontFamily, FontId, Galley, Id, Pos2, Rect, Response, Rounding, Sense, Stroke, TextFormat, Ui, UiBuilder,
};
use serde_json::Value;
use std::sync::Arc;

/// Discord's blurple: the text on the white buttons.
const BRAND: Color32 = Color32::from_rgb(88, 101, 242);
/// The white buttons hovered and pressed.
const WHITE_HOVER: Color32 = Color32::from_rgb(224, 224, 227);
const WHITE_PRESSED: Color32 = Color32::from_rgb(194, 194, 199);
/// The Nitro column's outline and the middle of its "Most Popular" pill.
const NITRO_PINK: Color32 = Color32::from_rgb(184, 69, 193);
/// Discord's status-warning colour (the subscriber line's icon).
const WARNING: Color32 = Color32::from_rgb(0xf0, 0xb2, 0x32);

/// The hero's background (Discord's `linear-gradient(192.85deg, …)`).
const HERO: [(f32, Color32); 5] = [
    (0.4231, Color32::from_rgb(55, 54, 187)),
    (0.7274, Color32::from_rgb(70, 112, 232)),
    (0.8645, Color32::from_rgb(131, 119, 235)),
    (0.9878, Color32::from_rgb(231, 130, 241)),
    (1.2301, Color32::from_rgb(223, 144, 175)),
];
const PILL: [(f32, Color32); 3] = [(0.0, Color32::from_rgb(133, 71, 198)), (0.4996, NITRO_PINK), (0.9593, Color32::from_rgb(171, 93, 138))];
/// Under Nitro's column in What You've Got: rgba(180, 115, 245, .1) to
/// rgba(226, 146, 170, .1), left to right (premultiplied as a browser does).
const COLUMN_TINT: [(f32, Color32); 2] = [(0.0, Color32::from_rgba_premultiplied(18, 12, 25, 26)), (1.0, Color32::from_rgba_premultiplied(23, 15, 17, 26))];

/// The two plans on sale.
#[derive(Clone, Copy, PartialEq)]
enum Tier {
    Basic,
    Nitro,
}

const TIERS: [Tier; 2] = [Tier::Basic, Tier::Nitro];

/// A plan's card: its gradient (left, right), Wumpus picture, wordmark and
/// its size, where the price sits, and what it lists (icon, text).
struct Card {
    from: Color32,
    to: Color32,
    art: &'static str,
    logo: &'static str,
    logo_size: egui::Vec2,
    price_top: f32,
    perks: &'static [(&'static str, &'static str)],
}

impl Tier {
    fn sku(self) -> Sku {
        match self {
            Tier::Basic => Sku::Basic,
            Tier::Nitro => Sku::Nitro,
        }
    }

    /// Discord web's checkout for it.
    fn checkout(self) -> &'static str {
        match self {
            Tier::Basic => "https://discord.com/store?checkout=nitro_basic",
            Tier::Nitro => "https://discord.com/store?checkout=nitro",
        }
    }

    fn card(self) -> Card {
        match self {
            Tier::Basic => Card {
                from: Color32::from_rgb(88, 101, 242),
                to: Color32::from_rgb(0, 124, 194),
                art: "https://discord.com/assets/dc589b1488adf4e7.svg",
                logo: LOGO_BASIC,
                logo_size: vec2(106.0, 40.0),
                price_top: 75.0,
                perks: &[("upload", "50MB uploads"), ("emoji", "Custom emoji anywhere"), ("super-reaction", "Unlimited Super Reactions"), ("nitro", "Special Nitro badge on your profile")],
            },
            Tier::Nitro => Card {
                from: Color32::from_rgb(133, 71, 198),
                to: Color32::from_rgb(171, 93, 138),
                art: "https://discord.com/assets/e958f5c07cd6f090.svg",
                logo: LOGO_NITRO,
                logo_size: vec2(98.0, 24.0),
                price_top: 56.0,
                perks: &[
                    ("upload", "1GB uploads"),
                    ("emoji", "Custom emoji anywhere"),
                    ("super-reaction", "Unlimited Super Reactions"),
                    ("screen", "HD video streaming"),
                    ("boost", "2 Server Boosts"),
                    ("profile", "Custom profiles and more!"),
                ],
            },
        }
    }
}

/// Gift Nitro: Discord web's Nitro page, where its gift flow starts.
const GIFT_URL: &str = "https://discord.com/store";

/// The plans' white wordmarks (drawn at half their size).
const LOGO_BASIC: &str = "https://discord.com/assets/8b472f9ec50bc47c.png";
const LOGO_NITRO: &str = "https://discord.com/assets/3638711ae67443ff.png";
/// The picture at the very bottom.
const FOOTER: &str = "https://discord.com/assets/cd2be35d285d4675.svg";
/// The subscriber page's Wumpus on the Nitro card, and the Gift Nitro card's present.
const TIER_ART: &str = "https://discord.com/assets/3aaa2c2d1874c196.svg";
const GIFT_ART: &str = "https://discord.com/assets/9f5bdd034cc313ae.svg";

/// A Favorite Nitro Perks card: title, line, picture and its size.
struct Perk(&'static str, &'static str, &'static str, f32, f32);

const PERKS: [Perk; 9] = [
    Perk("More Emoji Power", "Hype, roast, and meme with custom emoji anywhere.", "https://discord.com/assets/d8edaaf5cb32248f.svg", 210.0, 106.0),
    Perk("HD Video", "Better video resolutions for all your streams. Stream apps and games in sweet, sweet HD.", "https://discord.com/assets/3bcdc01b26c7f691.svg", 175.0, 116.0),
    Perk("1GB Uploads", "Upload what you want with increased 1GB upload size.", "https://discord.com/assets/010eae6a6dbacc63.svg", 220.0, 105.0),
    Perk(
        "Custom App Icons",
        "Choose a mobile and in-app desktop icon that fits your vibe.",
        "https://cdn.discordapp.com/assets/content/bca160c31fc5390dd2b41d90060edcc912a45f6ab3beab44ea79e16bf1f6530f.png",
        230.0,
        115.0,
    ),
    Perk("Use Custom Sounds", "Use custom sounds and personalized entrance sounds across voice channels.", "https://discord.com/assets/bd6751720573fb38.svg", 160.0, 132.0),
    Perk("Video Backgrounds", "Make video calls unique with your own backgrounds.", "https://discord.com/assets/1eb1b74667b4c0f0.svg", 222.0, 132.0),
    Perk("Unlimited Super Reactions", "We made Super Reactions unlimited so you can unleash the chaos in your chats.", "https://discord.com/assets/99b308eabe7fcfd2.svg", 220.0, 132.0),
    Perk("Special Sticker Access", "Use custom stickers anywhere.", "https://discord.com/assets/0838bda6ecd20d91.svg", 222.0, 110.0),
    Perk("Subscriber Badge", "Get this cool badge for being a Nitro subscriber.", "https://discord.com/assets/42e77ef3b6c4c1bb.svg", 151.0, 110.0),
];

/// A cell of the comparison.
#[derive(Clone, Copy)]
enum Cell {
    Yes,
    No,
    Text(&'static str),
    Price,
}

/// Pick the plan that works best for you: (row, Nitro Basic, Nitro).
const COMPARE: [(&str, Cell, Cell); 21] = [
    ("Price", Cell::Price, Cell::Price),
    ("Custom emoji anywhere and make them animated", Cell::Yes, Cell::Yes),
    ("Custom stickers anywhere", Cell::Yes, Cell::Yes),
    ("Custom App Icons", Cell::Yes, Cell::Yes),
    ("Super Reactions", Cell::Yes, Cell::Yes),
    ("Larger File Uploads", Cell::Text("50 MB"), Cell::Text("1 GB")),
    ("HD streaming", Cell::No, Cell::Text("Up to 4K and 60fps")),
    ("2 Boosts + 30% off extra Boosts", Cell::No, Cell::Yes),
    ("Animated avatar, banner, and profile theme", Cell::No, Cell::Yes),
    ("Display Name Styles", Cell::No, Cell::Yes),
    ("Custom per-server profiles", Cell::No, Cell::Yes),
    ("Shop member pricing, and exclusive items", Cell::No, Cell::Yes),
    ("Colors for your Discord theme", Cell::No, Cell::Yes),
    ("Nitro badge on your profile", Cell::Yes, Cell::Yes),
    ("Custom video backgrounds", Cell::Yes, Cell::Yes),
    ("Custom sounds anywhere", Cell::No, Cell::Yes),
    ("Custom entrance sounds", Cell::No, Cell::Yes),
    ("Join up to 200 servers", Cell::No, Cell::Yes),
    ("Longer messages up to 4000 characters", Cell::No, Cell::Yes),
    ("3 Nitro friend passes", Cell::No, Cell::Yes),
    ("Keep Quest avatar decorations rewards longer", Cell::No, Cell::Yes),
];

/// The hero's sparkle (25 × 48).
const SPARKLE: &[(bool, &str)] = &[(false, "M22.6014 22.1003C20.4432 20.6855 18.6067 18.8326 17.2112 16.6618C15.8157 14.4911 14.8925 12.0511 14.5014 9.50028L13.2014 0.700277C13.1553 0.497624 13.0404 0.317179 12.8764 0.189581C12.7123 0.0619821 12.5092 -0.00490199 12.3014 0.000279992C12.1055 -0.00125605 11.9158 0.0691675 11.7683 0.198194C11.6209 0.327221 11.5259 0.505874 11.5014 0.700277L10.1014 9.50028C9.74796 12.0629 8.8402 14.5177 7.44131 16.6938C6.04242 18.8698 4.18605 20.7148 2.00143 22.1003L0.901394 22.8003C0.770775 22.8872 0.665162 23.0067 0.594998 23.1471C0.524833 23.2874 0.49259 23.4436 0.501431 23.6003C0.49259 23.7569 0.524833 23.9132 0.594998 24.0535C0.665162 24.1938 0.770775 24.3134 0.901394 24.4003L2.00143 25.1003C4.18605 26.4857 6.04242 28.3307 7.44131 30.5068C8.8402 32.6828 9.74796 35.1376 10.1014 37.7003L11.5014 46.4003C11.5014 46.6125 11.5857 46.8159 11.7357 46.966C11.8858 47.116 12.0892 47.2003 12.3014 47.2003C12.5238 47.2017 12.7388 47.1207 12.9049 46.973C13.0711 46.8252 13.1767 46.6212 13.2014 46.4003L14.5014 37.7003C14.8925 35.1495 15.8157 32.7095 17.2112 30.5387C18.6067 28.368 20.4432 26.5151 22.6014 25.1003L23.8014 24.4003C24.0329 24.1951 24.1761 23.9085 24.2014 23.6003C24.1761 23.292 24.0329 23.0054 23.8014 22.8003L22.6014 22.1003Z")];

/// The floating bar's spring (Discord's: tension 120, friction 12).
const BAR_SPRING: Spring = Spring::new(120.0, 12.0);

/// egui memory: the page was drawn, so it has pictures to let go of.
fn shown_id() -> Id {
    Id::new("settings_nitro_shown")
}

/// What a click on the page asks for.
enum Act {
    Open(&'static str),
    Subscriptions,
    NitroHome,
    Gate(nitro::GateAct),
}

/// Everything the page loads from Discord.
fn pictures() -> impl Iterator<Item = &'static str> {
    TIERS.into_iter().map(|tier| tier.card().art).chain([LOGO_BASIC, LOGO_NITRO, FOOTER, TIER_ART, GIFT_ART]).chain(PERKS.iter().map(|p| p.2)).chain(nitro::PANEL_PICTURES)
}

impl RustCord {
    /// Settings → Nitro: Discord's `NITRO_SETTING`. Nitro subscribers get
    /// their plan, everyone else the marketing page, each once what it's
    /// drawn from is in.
    pub(super) fn nitro_tab(&mut self, ui: &mut Ui, t: &Theme) {
        // Opened: ask for what the page needs, as Discord web does on opening it.
        if ui.data(|d| d.get_temp::<bool>(shown_id())).is_none() {
            ui.data_mut(|d| d.insert_temp(shown_id(), true));
            self.load_nitro();
        }
        let tier2 = self.has_tier2();
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut act = None;
        // (Discord's page starts 73 px down; settings has given 64.)
        ui.add_space(9.0);
        match (self.nitro_gate(!tier2), tier2) {
            (Gate::Ready, true) => match self.premium_subscription().cloned() {
                Some(sub) => self.subscriber_page(ui, t, &sub, &mut act),
                // (Discord's, for Nitro without a subscription it knows of.)
                None => gate(ui, t, &Gate::Failed(String::new()), &mut act),
            },
            (Gate::Ready, false) => self.marketing_page(ui, t, &mut act),
            (other, _) => gate(ui, t, &other, &mut act),
        }
        ui.spacing_mut().item_spacing.y = spacing;

        match act {
            Some(Act::Open(url)) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            Some(Act::Subscriptions) => self.settings_tab = SettingsTab::Subscriptions,
            Some(Act::NitroHome) => {
                self.close_settings(ui.ctx());
                self.open_store_page(StorePage::Nitro);
            }
            Some(Act::Gate(a)) => self.apply_gate_act(a),
            None => {}
        }
    }

    /// The marketing page (Discord's `PremiumMarketingHomeSettingsPage`).
    fn marketing_page(&mut self, ui: &mut Ui, t: &Theme, act: &mut Option<Act>) {
        let prices = TIERS.map(|tier| self.nitro_price(tier.sku(), Interval::Month));
        let plan = self.premium_subscription().and_then(current_plan);
        let col = ui.available_width();
        let left = ui.cursor().left();
        if let Some(plan) = plan {
            if subscriber_line(ui, t, plan, col) {
                *act = Some(Act::Subscriptions);
            }
            ui.add_space(24.0);
        }
        let hero = hero(ui, col, prices[0].as_deref(), act);
        ui.add_space(24.0);
        let plans = plan_cards(ui, left, col, &prices, act);
        ui.add_space(60.0);
        heading(ui, t, col, "Favorite Nitro Perks");
        ui.add_space(32.0);
        perk_cards(ui, t, left, col);
        ui.add_space(60.0 + 32.0);
        heading(ui, t, col, "Pick the plan that works best for you");
        ui.add_space(44.0);
        compare(ui, t, left, col, &prices, false);
        // Discord's footer: 128 px, the bar's own place (72) and the page's
        // 60, its picture at the very bottom (settings adds the last 64).
        let (foot, _) = ui.allocate_exact_size(vec2(col, 128.0 + 72.0 + 60.0 - 64.0), Sense::hover());
        let end = foot.bottom() + 64.0;
        picture(ui, FOOTER, Rect::from_min_size(pos2(foot.center().x - 56.0, end - 85.0), vec2(112.0, 85.0)));
        floating_bar(ui, t, col, hero, plans, end - 60.0, act);
    }

    /// The subscriber page (Discord's `PremiumManagementSettings`): the Nitro
    /// card, Gift Nitro, and What You've Got.
    fn subscriber_page(&mut self, ui: &mut Ui, t: &Theme, sub: &Value, act: &mut Option<Act>) {
        let col = ui.available_width();
        let left = ui.cursor().left();
        let price = self.subscription_price(sub);
        tier_card(ui, col, price.as_ref(), act);
        ui.add_space(40.0);
        gift_card(ui, t, col, act);
        ui.add_space(40.0);
        heading(ui, t, col, "What You\u{2019}ve Got");
        ui.add_space(44.0);
        let prices = TIERS.map(|tier| self.nitro_price(tier.sku(), Interval::Month));
        compare(ui, t, left, col, &prices, true);
        ui.add_space(60.0);
    }

    /// "£7.99" and how often: the price of your Nitro plan, as its card
    /// shows it (Discord's plan list price, not what a discount made it).
    fn subscription_price(&self, sub: &Value) -> Option<(String, Interval)> {
        let plan = sub["items"].as_array()?.iter().filter_map(|i| i["plan_id"].as_str()).find(|id| NITRO_PLANS.contains(id))?;
        let every = if plan == NITRO_YEARLY { Interval::Year } else { Interval::Month };
        Some((self.nitro_price(Sku::Nitro, every)?, every))
    }

    /// Let go of the page's pictures once it's closed (opened again, they
    /// come from the disk cache).
    pub(super) fn let_go_of_nitro_pictures(&self, ctx: &egui::Context) {
        if ctx.data_mut(|d| d.remove_temp::<bool>(shown_id())).is_some() {
            for url in pictures() {
                ctx.forget_image(url);
            }
        }
    }
}

/// Nitro's plans by id (Discord's own, long-lived ids), and its yearly one.
const NITRO_PLANS: [&str; 3] = ["511651880837840896", NITRO_YEARLY, "642251038925127690"];
const NITRO_YEARLY: &str = "511651885459963904";

/// The plan of a running Nitro subscription, as the subscriber line names it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CurrentPlan {
    Named(&'static str),
    Classic,
}

/// `sub`: your Nitro subscription (`nitro::premium_subscription`).
fn current_plan(sub: &Value) -> Option<CurrentPlan> {
    let tier = sub["items"].as_array()?.iter().filter_map(|i| i["plan_id"].as_str()).find_map(|plan| match plan {
        p if NITRO_PLANS.contains(&p) => Some(CurrentPlan::Named("Nitro")),
        "978380692553465866" | "1024422698568122368" => Some(CurrentPlan::Named("Nitro Basic")),
        "511651871736201216" | "511651876987469824" => Some(CurrentPlan::Classic),
        _ => None,
    });
    // (One with only boosts in it.)
    Some(tier.unwrap_or(CurrentPlan::Named("Boost")))
}

/// `s` in `font`, wrapped at `wrap`, lines `line_height` apart; centred
/// lines are centred on x = 0.
fn text(ui: &Ui, s: &str, font: FontId, color: Color32, wrap: f32, line_height: f32, centered: bool) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(s.to_owned(), TextFormat { font_id: font, color, line_height: Some(line_height), ..Default::default() });
    job.wrap.max_width = wrap.max(1.0);
    if centered {
        job.halign = Align::Center;
    }
    ui.fonts(|f| f.layout_job(job))
}

/// One of Discord's pictures at `rect` (nothing while it loads).
fn picture(ui: &Ui, url: &str, rect: Rect) {
    if ui.is_rect_visible(rect) {
        egui::Image::new(url).show_loading_spinner(false).paint_at(ui, rect);
    }
}

/// A settings icon in `color`, `size` square, centred on `c`.
fn glyph(ui: &Ui, name: &str, color: Color32, c: Pos2, size: f32) {
    if let Some(src) = icon(name, color) {
        egui::Image::new(src).paint_at(ui, Rect::from_center_size(c, vec2(size, size)));
    }
}

/// Discord's two Nitro buttons: white with blurple text, or a white outline.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    White,
    Outline,
}

/// A Nitro button at `rect`, rounded by `r`: the label in `font`, with an
/// icon (name, its box's width, its size) before it.
#[allow(clippy::too_many_arguments)]
fn nitro_button(ui: &mut Ui, rect: Rect, id: Id, look: Look, label: &str, font: FontId, lead: Option<(&str, f32, f32)>, r: f32) -> Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr("Opens on discord.com"));
    let pressed = resp.is_pointer_button_down_on();
    let (fill, edge, fg) = match look {
        Look::White => (
            match (pressed, resp.hovered()) {
                (true, _) => WHITE_PRESSED,
                (false, true) => WHITE_HOVER,
                _ => Color32::WHITE,
            },
            Color32::from_white_alpha(20),
            BRAND,
        ),
        Look::Outline => (if pressed { Color32::from_white_alpha(26) } else { Color32::TRANSPARENT }, Color32::WHITE, Color32::WHITE),
    };
    ui.painter().rect(rect.shrink(0.5), r, fill, Stroke::new(1.0_f32, edge));
    let g = ui.painter().layout_no_wrap(tr(label).to_owned(), font, fg);
    let (box_w, gap) = lead.map_or((0.0, 0.0), |(_, w, _)| (w, 4.0));
    let x = rect.center().x - (box_w + gap + g.size().x) / 2.0;
    if let Some((name, w, size)) = lead {
        glyph(ui, name, fg, pos2(x + w / 2.0, rect.center().y), size);
    }
    ui.painter().galley(pos2(x + box_w + gap, rect.center().y - g.size().y / 2.0), g, fg);
    resp
}

/// The line subscribers get first: "Trying to manage your Nitro
/// subscription? Go to your Subscriptions page." True when its link is clicked.
fn subscriber_line(ui: &mut Ui, t: &Theme, plan: CurrentPlan, col: f32) -> bool {
    const LINK: &str = "\u{1}";
    let format = |color: Color32| TextFormat { font_id: medium(14.0), color, line_height: Some(18.0), ..Default::default() };
    let mut job = LayoutJob::default();
    match plan {
        CurrentPlan::Named(name) => {
            let line = trf("Trying to manage your {subscriptionName} subscription? Go to your {link} page.", &[("subscriptionName", &tr(name)), ("link", &LINK)]);
            let (before, after) = line.split_once(LINK).unwrap_or((&line, ""));
            job.append(before, 0.0, format(t.text_normal));
            job.append(tr("Subscriptions"), 0.0, format(t.text_link));
            job.append(after, 0.0, format(t.text_normal));
        }
        CurrentPlan::Classic => job.append(
            tr("Nitro Classic is no longer available for new purchases. As an existing Classic subscriber, you can keep your plan as long as your renewal is successful."),
            0.0,
            format(t.text_normal),
        ),
    }
    // (8 px of padding, the 13 px icon and its 6 px gap.)
    job.wrap.max_width = col - 8.0 - 13.0 - 6.0 - 8.0;
    let g = ui.fonts(|f| f.layout_job(job));
    let (rect, _) = ui.allocate_exact_size(vec2(col, g.size().y + 16.0), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, t.bg_primary);
    glyph(ui, "circle-error", WARNING, pos2(rect.left() + 14.5, rect.center().y), 13.0);
    let origin = pos2(rect.left() + 27.0, rect.top() + 8.0);
    let mut link = Rect::NOTHING;
    for row in &g.rows {
        for gl in row.glyphs.iter().filter(|gl| gl.section_index == 1) {
            link = link.union(Rect::from_min_size(pos2(origin.x + gl.pos.x, origin.y + row.rect.top()), vec2(gl.advance_width, row.rect.height())));
        }
    }
    ui.painter().galley(origin, g, t.text_normal);
    if !link.is_positive() {
        return false;
    }
    let resp = ui.interact(link, Id::new("settings_nitro_subscriptions"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().hline(link.x_range(), link.bottom() - 1.0, Stroke::new(1.0_f32, t.text_link));
    }
    resp.clicked()
}

/// The hero: "UNLOCK A WORLD OF PERKS WITH NITRO", the lowest price,
/// Subscribe and Gift Nitro. Its rect.
fn hero(ui: &mut Ui, col: f32, cheapest: Option<&str>, act: &mut Option<Act>) -> Rect {
    let wrap = 500.0_f32.min(col - 48.0);
    let title = text(ui, &tr("Unlock a World of Perks with Nitro").to_uppercase(), FontId::new(32.0, FontFamily::Name(crate::style::GINTO_BOLD.into())), Color32::WHITE, wrap, 34.0, true);
    // (Until the price is in, its line is left empty: nothing moves.)
    let price_top = 71.0 + title.size().y + 24.0;
    let buttons_top = price_top + 24.0 + 32.0;
    let (rect, _) = ui.allocate_exact_size(vec2(col, buttons_top + 40.0 + 71.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        gradient::rounded_rect(ui.painter(), rect, 16.0, 192.85, &HERO);
        let sparkle = shape("nitro-sparkle", "0 0 25 48", SPARKLE, Color32::WHITE);
        for (x, y, w) in [(76.0, 42.0, 18.0), (31.0, 80.0, 12.0), (col - 110.0, 220.0, 16.0), (col - 66.0, 268.0, 12.0)] {
            egui::Image::new(sparkle.clone()).paint_at(ui, Rect::from_min_size(rect.min + vec2(x, y), vec2(w, w * 2.0)));
        }
        ui.painter().galley(pos2(rect.center().x, rect.top() + 71.0), title, Color32::WHITE);
        if let Some(price) = cheapest {
            let line =
                text(ui, &trf("Plans start at only {cheapestMonthlyPrice}/month. Cancel anytime", &[("cheapestMonthlyPrice", &price)]), FontId::proportional(20.0), Color32::WHITE, wrap, 24.0, true);
            ui.painter().galley(pos2(rect.center().x, rect.top() + price_top), line, Color32::WHITE);
        }
    }
    let y = rect.top() + buttons_top;
    let subscribe = Rect::from_min_size(pos2(rect.center().x - 8.0 - 160.0, y), vec2(160.0, 40.0));
    let gift = Rect::from_min_size(pos2(rect.center().x + 8.0, y), vec2(160.0, 40.0));
    if nitro_button(ui, subscribe, Id::new("settings_nitro_hero_subscribe"), Look::White, "Subscribe", medium(16.0), Some(("nitro", 24.0, 20.0)), 8.0).clicked() {
        *act = Some(Act::Open(Tier::Nitro.checkout()));
    }
    if nitro_button(ui, gift, Id::new("settings_nitro_hero_gift"), Look::Outline, "Gift Nitro", medium(16.0), Some(("gift", 16.0, 16.0)), 8.0).clicked() {
        *act = Some(Act::Open(GIFT_URL));
    }
    rect
}

/// The two plans side by side. Their rect.
fn plan_cards(ui: &mut Ui, left: f32, col: f32, prices: &[Option<String>; 2], act: &mut Option<Act>) -> Rect {
    let (row, _) = ui.allocate_exact_size(vec2(col, 402.0), Sense::hover());
    let w = ((col - 24.0) / 2.0).floor();
    for (i, tier) in TIERS.into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(left + i as f32 * (w + 24.0), row.top()), vec2(w, row.height()));
        if ui.is_rect_visible(rect) {
            let card = tier.card();
            gradient::rounded_rect(ui.painter(), rect, 16.0, 90.0, &[(0.0, card.from), (1.0, card.to)]);
            picture(ui, card.art, Rect::from_min_size(pos2(rect.right() - 134.0, rect.top()), vec2(134.0, 120.0)));
            picture(ui, card.logo, Rect::from_min_size(rect.min + vec2(24.0, 24.0), card.logo_size));
            let x = rect.left() + 24.0;
            let y = rect.top() + card.price_top;
            match &prices[i] {
                Some(price) => {
                    let mut job = LayoutJob::default();
                    job.append(price, 0.0, TextFormat { font_id: FontId::new(16.0, FontFamily::Name(crate::style::STRONG.into())), color: Color32::WHITE, ..Default::default() });
                    job.append(tr(" / month"), 0.0, TextFormat { font_id: FontId::proportional(16.0), color: Color32::WHITE, ..Default::default() });
                    let g = ui.fonts(|f| f.layout_job(job));
                    ui.painter().galley(pos2(x, y + 10.0 - g.size().y / 2.0), g, Color32::WHITE);
                }
                None => loading_dots(ui, pos2(x, y + 10.0)),
            }
            for (k, (name, label)) in card.perks.iter().enumerate() {
                let top = y + 38.0 + k as f32 * 32.0;
                glyph(ui, name, Color32::WHITE, pos2(x + 12.0, top + 12.0), 24.0);
                let g = text(ui, tr(label), FontId::proportional(16.0), Color32::WHITE, w - 80.0, 20.0, false);
                ui.painter().galley(pos2(x + 32.0, top + 2.0), g, Color32::WHITE);
            }
        }
        let button = Rect::from_min_size(pos2(rect.left() + 24.0, rect.bottom() - 64.0), vec2(w - 48.0, 40.0));
        let look = if tier == Tier::Basic { Look::Outline } else { Look::White };
        if nitro_button(ui, button, Id::new(("settings_nitro_plan", i)), look, "Subscribe", medium(16.0), None, 8.0).clicked() {
            *act = Some(Act::Open(tier.checkout()));
        }
    }
    row
}

/// Discord's "•••" while a price is on its way, from `at` (left, middle).
fn loading_dots(ui: &Ui, at: Pos2) {
    for k in 0..3 {
        ui.painter().circle_filled(pos2(at.x + 3.0 + k as f32 * 8.0, at.y), 2.5, Color32::from_white_alpha(200));
    }
}

/// A heading of the page: 32 px semibold, centred, 40 tall.
fn heading(ui: &mut Ui, t: &Theme, col: f32, english: &str) {
    let g = text(ui, tr(english), bold_font(32.0), t.header_primary, col, 40.0, true);
    let (r, _) = ui.allocate_exact_size(vec2(col, g.size().y), Sense::hover());
    ui.painter().galley(pos2(r.center().x, r.top()), g, t.header_primary);
}

/// Favorite Nitro Perks: cards two by two, a picture over a title and a line.
fn perk_cards(ui: &mut Ui, t: &Theme, left: f32, col: f32) {
    let w = ((col - 16.0) / 2.0).floor();
    let wrap = w - 50.0;
    for (r, pair) in PERKS.chunks(2).enumerate() {
        if r > 0 {
            ui.add_space(16.0);
        }
        // (Pictures shrink to fit a narrow window.)
        let scale = |p: &Perk| (wrap / p.3).min(1.0);
        let art_h = pair.iter().map(|p| p.4 * scale(p)).fold(0.0, f32::max);
        let laid: Vec<_> =
            pair.iter().map(|p| (text(ui, tr(p.0), bold_font(20.0), t.header_primary, wrap, 24.0, true), text(ui, tr(p.1), FontId::proportional(14.0), t.text_normal, wrap, 18.0, true))).collect();
        let h = laid.iter().map(|(title, line)| 33.0 + art_h + 16.0 + title.size().y + 8.0 + line.size().y + 33.0).fold(0.0, f32::max);
        let (row, _) = ui.allocate_exact_size(vec2(col, h), Sense::hover());
        if !ui.is_rect_visible(row) {
            continue;
        }
        for (i, (perk, (title, line))) in pair.iter().zip(laid).enumerate() {
            let card = Rect::from_min_size(pos2(left + i as f32 * (w + 16.0), row.top()), vec2(w, h));
            ui.painter().rect(card.shrink(0.5), 16.0, t.surface_high, Stroke::new(1.0_f32, t.border_subtle));
            let s = scale(perk);
            picture(ui, perk.2, Rect::from_min_size(pos2(card.center().x - perk.3 * s / 2.0, card.top() + 33.0), vec2(perk.3 * s, perk.4 * s)));
            let y = card.top() + 33.0 + art_h + 16.0;
            let title_h = title.size().y;
            ui.painter().galley(pos2(card.center().x, y), title, t.header_primary);
            ui.painter().galley(pos2(card.center().x, y + title_h + 8.0), line, t.text_normal);
        }
    }
}

/// The comparison: a row per perk, Nitro's column outlined (under "Most
/// Popular" for those who could pick it, tinted under "What You've Got"
/// for those who have it).
fn compare(ui: &mut Ui, t: &Theme, left: f32, col: f32, prices: &[Option<String>; 2], owned: bool) {
    const HEAD: f32 = 82.0;
    const ROW: f32 = 68.0;
    // (Discord's columns: 276, 208 and 208 of 692, inside 2 px of padding.)
    let tier_w = ((col - 4.0) * 208.0 / 692.0).floor();
    let label_w = col - 4.0 - 2.0 * tier_w;
    let (table, _) = ui.allocate_exact_size(vec2(col, HEAD + COMPARE.len() as f32 * ROW + 22.0), Sense::hover());
    let x0 = left + 2.0;
    let centers = [x0 + label_w + tier_w / 2.0, x0 + label_w + tier_w * 1.5];
    let rule = Stroke::new(1.0_f32, t.border_subtle.gamma_multiply(1.0 / 3.0));
    // Nitro's column: tinted under the rows when it's yours, outlined over
    // them below.
    let nitro = Rect::from_min_max(pos2(centers[1] - tier_w / 2.0 - 2.0, table.top()), table.max);
    if owned {
        gradient::rounded_rect(ui.painter(), nitro.shrink(1.0), 15.0, 90.0, &COLUMN_TINT);
    }
    if ui.is_rect_visible(Rect::from_min_size(table.min, vec2(col, HEAD))) {
        let g = text(ui, tr("Pricing and Features"), bold_font(20.0), t.header_primary, label_w - 8.0, 24.0, false);
        ui.painter().galley(pos2(x0, table.top() + 26.0), g, t.header_primary);
        picture(ui, LOGO_BASIC, Rect::from_min_size(pos2(centers[0] - 50.0, table.top() + 26.0), vec2(100.0, 38.0)));
        picture(ui, LOGO_NITRO, Rect::from_min_size(pos2(centers[1] - 50.0, table.top() + 26.0), vec2(100.0, 25.0)));
    }
    for (i, (label, basic, nitro)) in COMPARE.iter().enumerate() {
        let row = Rect::from_min_size(pos2(x0, table.top() + HEAD + i as f32 * ROW), vec2(col - 4.0, ROW));
        if !ui.is_rect_visible(row) {
            continue;
        }
        ui.painter().hline(row.x_range(), row.bottom() - 0.5, rule);
        let g = text(ui, tr(label), FontId::proportional(14.0), t.text_normal, label_w, 18.0, false);
        ui.painter().galley(pos2(row.left(), row.center().y - g.size().y / 2.0), g, t.text_normal);
        for (k, cell) in [basic, nitro].into_iter().enumerate() {
            let c = pos2(centers[k], row.center().y);
            let words = match (cell, &prices[k]) {
                (Cell::Yes, _) => {
                    glyph(ui, "check", t.header_primary, c, 24.0);
                    continue;
                }
                (Cell::No, _) => {
                    glyph(ui, "cross", t.text_muted, c, 24.0);
                    continue;
                }
                (Cell::Text(s), _) => tr(s).to_owned(),
                (Cell::Price, Some(price)) => trf("{price}/month", &[("price", price)]),
                (Cell::Price, None) => {
                    loading_dots(ui, pos2(c.x - 11.0, c.y));
                    continue;
                }
            };
            ui.painter().text(c, Align2::CENTER_CENTER, words, bold_font(16.0), t.header_primary);
        }
    }
    // Nitro's column outlined, with its pill across the top edge.
    ui.painter().rect_stroke(nitro.shrink(1.0), 15.0, Stroke::new(2.0_f32, NITRO_PINK));
    let pill_rect = Rect::from_center_size(pos2(centers[1], table.top() + 2.0), vec2(112.0, 24.0));
    if !owned && ui.is_rect_visible(pill_rect) {
        gradient::rounded_rect(ui.painter(), pill_rect, 8.0, 95.07, &PILL);
        ui.painter().text(pill_rect.center(), Align2::CENTER_CENTER, tr("Most Popular").to_uppercase(), bold_font(12.0), Color32::WHITE);
    }
}

/// What stands before the page (`ui::nitro`), in the rest of the window.
fn gate(ui: &mut Ui, t: &Theme, gate: &Gate, act: &mut Option<Act>) {
    let top = ui.cursor().top();
    // The rest of the view, never more: if the longer page shown here before
    // was scrolled down (the plans, then Streamer Mode came on), the page
    // shrinks back to the top instead of keeping the panel out of sight. One
    // more frame lets it settle there.
    let view = ui.clip_rect();
    let h = (view.bottom() - top.max(view.top()) - 64.0).max(360.0);
    if top < view.top() && h > 360.0 {
        ui.ctx().request_repaint();
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    // (Discord's paused page hangs from the top: `ui::nitro` places it.)
    let rect = if *gate == Gate::Paused { Rect::from_min_max(pos2(rect.left(), top - 73.0), rect.max) } else { rect };
    if let Some(a) = nitro::gate_panel(ui, t, rect, gate) {
        *act = Some(Act::Gate(a));
    }
}

/// The subscriber's Nitro card: the wordmark, the price, the perks, Learn
/// More and Manage Plan, and Wumpus on the right.
fn tier_card(ui: &mut Ui, col: f32, price: Option<&(String, Interval)>, act: &mut Option<Act>) {
    let (rect, _) = ui.allocate_exact_size(vec2(col, 461.0), Sense::hover());
    let x = rect.left() + 40.0;
    let info_w = 320.0_f32.min(col - 80.0);
    if ui.is_rect_visible(rect) {
        gradient::rounded_rect(ui.painter(), rect, 16.0, 95.07, &PILL);
        // (Wumpus shrinks, then goes, as the window narrows.)
        let art_w = (col - 376.0).min(320.0);
        if art_w >= 160.0 {
            picture(ui, TIER_ART, Rect::from_min_size(pos2(rect.right() - art_w, rect.top() + 62.0), vec2(art_w, art_w * 336.0 / 320.0)));
        }
        picture(ui, LOGO_NITRO, Rect::from_min_size(rect.min + vec2(40.0, 40.0), vec2(160.0, 39.0)));
        if let Some((amount, every)) = price {
            let mut job = LayoutJob::default();
            let per = match every {
                Interval::Month => tr(" / month"),
                Interval::Year => tr(" / year"),
            };
            job.append(amount, 0.0, TextFormat { font_id: FontId::new(16.0, FontFamily::Name(crate::style::STRONG.into())), color: Color32::WHITE, line_height: Some(20.0), ..Default::default() });
            job.append(per, 0.0, TextFormat { font_id: FontId::proportional(16.0), color: Color32::WHITE, line_height: Some(20.0), ..Default::default() });
            let g = ui.fonts(|f| f.layout_job(job));
            ui.painter().galley(pos2(x, rect.top() + 86.0), g, Color32::WHITE);
        }
        for (k, (name, label)) in Tier::Nitro.card().perks.iter().enumerate() {
            let top = rect.top() + 125.0 + k as f32 * 32.0;
            glyph(ui, name, Color32::WHITE, pos2(x + 12.0, top + 12.0), 24.0);
            let g = text(ui, tr(label), FontId::proportional(16.0), Color32::WHITE, info_w - 32.0, 20.0, false);
            ui.painter().galley(pos2(x + 32.0, top + 2.0), g, Color32::WHITE);
        }
    }
    let learn = Rect::from_min_size(pos2(x, rect.top() + 333.0), vec2(info_w, 40.0));
    let manage = Rect::from_min_size(pos2(x, rect.top() + 381.0), vec2(info_w, 40.0));
    if card_button(ui, learn, Id::new("settings_nitro_learn_more"), true, "Learn More About My Nitro").clicked() {
        *act = Some(Act::NitroHome);
    }
    if card_button(ui, manage, Id::new("settings_nitro_manage_plan"), false, "Manage Plan in Subscriptions").clicked() {
        *act = Some(Act::Subscriptions);
    }
}

/// The Nitro card's two buttons: white with black words, or dark glass.
fn card_button(ui: &mut Ui, rect: Rect, id: Id, white: bool, label: &str) -> Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let (pressed, hovered) = (resp.is_pointer_button_down_on(), resp.hovered());
    let (fill, edge, fg) = if white {
        let fill = match (pressed, hovered) {
            (true, _) => WHITE_PRESSED,
            (false, true) => WHITE_HOVER,
            _ => Color32::WHITE,
        };
        (fill, Color32::from_rgba_unmultiplied(151, 151, 159, 31), Color32::BLACK)
    } else {
        let a = match (pressed, hovered) {
            (true, _) => 184,
            (false, true) => 163,
            _ => 143,
        };
        (Color32::from_black_alpha(a), Color32::from_rgba_unmultiplied(151, 151, 159, 10), Color32::WHITE)
    };
    ui.painter().rect(rect.shrink(0.5), 8.0, fill, Stroke::new(1.0_f32, edge));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, tr(label), medium(16.0), fg);
    resp
}

/// "Give the gift of Nitro": the present, a line, and Gift Nitro.
fn gift_card(ui: &mut Ui, t: &Theme, col: f32, act: &mut Option<Act>) {
    let (rect, _) = ui.allocate_exact_size(vec2(col, 240.0), Sense::hover());
    // (Discord's: inside 40 px of padding, the present and the words, at
    // most half the width, with equal room around each.)
    let info_w = ((col - 80.0) / 2.0).floor();
    let room = ((col - 80.0 - 147.0 - info_w) / 4.0).max(0.0);
    let x = rect.left() + 40.0 + 3.0 * room + 147.0;
    let title = text(ui, tr("Give the gift of Nitro"), bold_font(24.0), t.header_primary, info_w, 32.0, false);
    let line = text(ui, tr("Gift someone Nitro to give them access to profile customization, emojis and superpowered chat features."), FontId::proportional(14.0), t.text_normal, info_w, 18.0, false);
    let h = title.size().y + 16.0 + line.size().y + 16.0 + 40.0;
    let top = rect.center().y - h / 2.0;
    let line_top = top + title.size().y + 16.0;
    let button_top = line_top + line.size().y + 16.0;
    if ui.is_rect_visible(rect) {
        ui.painter().rect(rect.shrink(0.5), 16.0, t.surface_high, Stroke::new(1.0_f32, t.border_subtle));
        picture(ui, GIFT_ART, Rect::from_min_size(pos2(rect.left() + 40.0 + room, rect.center().y - 73.0), vec2(147.0, 146.0)));
        ui.painter().galley(pos2(x, top), title, t.header_primary);
        ui.painter().galley(pos2(x, line_top), line, t.text_normal);
    }
    let button = Rect::from_min_size(pos2(x, button_top), vec2(info_w, 40.0));
    if nitro_button(ui, button, Id::new("settings_nitro_gift_card"), Look::Outline, "Gift Nitro", FontId::new(14.0, FontFamily::Name(crate::style::STRONG.into())), Some(("gift", 16.0, 16.0)), 8.0)
        .clicked()
    {
        *act = Some(Act::Open(GIFT_URL));
    }
}

/// How far the floating bar is in (0 hidden, 1 shown, past 1 while it
/// overshoots), heading for `show`.
fn bar_motion(ctx: &egui::Context, show: bool) -> f32 {
    let id = Id::new("settings_nitro_bar");
    let now = ctx.input(|i| i.time);
    // (Where it's heading, since when, and from where.)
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

/// Subscribe and Gift Nitro, floating above the bottom while both the hero
/// and the plans are out of view. Like Discord's (CSS sticky), the bar stops
/// at its own place in the page, `rest` (its resting bottom edge), once that
/// scrolls into view.
fn floating_bar(ui: &mut Ui, t: &Theme, col: f32, hero: Rect, plans: Rect, rest: f32, act: &mut Option<Act>) {
    let view = ui.clip_rect();
    let plans_seen = plans.intersect(view);
    let plans_shown = plans_seen.is_positive() && plans_seen.area() >= plans.area() * 0.1;
    let at = bar_motion(ui.ctx(), !hero.intersects(view) && !plans_shown);
    if at <= 0.001 {
        return;
    }
    let w = 368.0_f32.min(col);
    let bar = Rect::from_min_size(pos2(hero.center().x - w / 2.0, view.bottom().min(rest) - 72.0 * at - 72.0), vec2(w, 72.0));
    let mut bui = ui.new_child(UiBuilder::new().max_rect(bar));
    bui.set_opacity(at.min(1.0));
    let p = bui.painter();
    p.add(Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(61) }.as_shape(bar, 12.0));
    p.rect_filled(bar, 12.0, t.bg_floating);
    // A 2 px edge, purple at the top turning blue at the bottom.
    let mut edge = Vec::new();
    rounded_rectangle(&mut edge, bar.shrink(1.0), Rounding::same(11.0));
    let (top, bottom) = (Color32::from_rgb(179, 119, 243), Color32::from_rgb(62, 112, 221));
    let (y0, h) = (bar.top(), bar.height());
    p.add(PathShape { points: edge, closed: true, fill: Color32::TRANSPARENT, stroke: PathStroke::new_uv(2.0_f32, move |_, q| top.lerp_to_gamma(bottom, ((q.y - y0) / h).clamp(0.0, 1.0))) });
    let bw = (w - 48.0) / 2.0;
    let subscribe = Rect::from_min_size(bar.min + vec2(16.0, 16.0), vec2(bw, 40.0));
    let gift = Rect::from_min_size(pos2(subscribe.right() + 16.0, subscribe.top()), vec2(bw, 40.0));
    if nitro_button(&mut bui, subscribe, Id::new("settings_nitro_bar_subscribe"), Look::White, "Subscribe", medium(16.0), Some(("nitro", 24.0, 20.0)), 4.0).clicked() {
        *act = Some(Act::Open(Tier::Nitro.checkout()));
    }
    if nitro_button(&mut bui, gift, Id::new("settings_nitro_bar_gift"), Look::Outline, "Gift Nitro", medium(16.0), Some(("gift", 16.0, 16.0)), 4.0).clicked() {
        *act = Some(Act::Open(GIFT_URL));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_subscriber_line_names_the_plan() {
        let sub = |plan: &str| json!({ "type": 1, "status": 1, "items": [{ "plan_id": plan }] });
        assert_eq!(current_plan(&sub("511651885459963904")), Some(CurrentPlan::Named("Nitro")));
        assert_eq!(current_plan(&sub("978380692553465866")), Some(CurrentPlan::Named("Nitro Basic")));
        assert_eq!(current_plan(&sub("511651871736201216")), Some(CurrentPlan::Classic));
        assert_eq!(current_plan(&sub("590665532894740483")), Some(CurrentPlan::Named("Boost")));
        assert_eq!(current_plan(&json!({})), None);
    }

    #[test]
    fn every_icon_the_page_uses_exists() {
        let names = TIERS.iter().flat_map(|tier| tier.card().perks.iter().map(|(name, _)| *name)).chain(["nitro", "gift", "check", "cross", "circle-error"]);
        for name in names {
            assert!(icon(name, Color32::WHITE).is_some(), "{name}");
        }
    }
}
