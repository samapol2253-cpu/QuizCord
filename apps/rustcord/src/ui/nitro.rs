//! Which Nitro page you're shown, and what both Nitro pages are drawn from:
//! Discord web's `PremiumMarketingHome` logic, shared by Home → Nitro Home,
//! Settings → Nitro and Settings → Subscriptions.
//!
//! The check is your account's own Nitro tier (`premium_type` 2 is Nitro),
//! as Discord's is, not a guess from whatever has loaded. Opening a page asks
//! for what Discord web asks for when it opens one: your subscriptions, your
//! payment methods (the default one's country can pause purchases) and the
//! plans on sale. Until those are in, the page is a spinner, so nothing on it
//! pops in or changes its mind; asked for again, what's loaded stays on
//! screen. The plans are asked for once a session (prices don't move), where
//! Discord web asks every time.

use super::button::Button;
use crate::app::{RustCord, SettingsTab};
use crate::i18n::tr;
use crate::style::{bold_font, Theme};
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align, Color32, FontId, Id, Rect, Sense, Stroke, TextFormat, Ui};
use serde_json::Value;
use std::time::{Duration, Instant};

/// Your subscriptions (the tag they're kept under in `api_results`).
pub(crate) const SUBSCRIPTIONS: &str = "us:subscriptions";
/// Settings → Subscriptions' "Try again".
pub(crate) const SUBSCRIPTIONS_AGAIN: &str = "/users/@me/billing/subscriptions?sync_level=1&with_gift_subscription=true";
/// Your payment methods.
const PAYMENT_SOURCES: (&str, &str) = ("us:payment-sources", "/users/@me/billing/payment-sources");
/// Discord web has Discord look for perks it hasn't granted yet
/// (`sync_level=2`) on the first look of a session and then hourly; in
/// between it only asks to add the ones it finds (1).
const FULL_SYNC_EVERY: Duration = Duration::from_secs(60 * 60);

/// The products with plans on sale.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Sku {
    Basic,
    Classic,
    Nitro,
    Boost,
}

impl Sku {
    /// The ones Discord web loads, in its order.
    const ALL: [Sku; 4] = [Sku::Basic, Sku::Classic, Sku::Nitro, Sku::Boost];

    /// Its plans' tag in `api_results`.
    fn tag(self) -> &'static str {
        match self {
            Sku::Basic => "us:plans-basic",
            Sku::Classic => "us:plans-classic",
            Sku::Nitro => "us:plans-nitro",
            Sku::Boost => "us:plans-boost",
        }
    }

    fn path(self) -> String {
        let id = match self {
            Sku::Basic => "978380684370378762",
            Sku::Classic => "521846918637420545",
            Sku::Nitro => "521847234246082599",
            Sku::Boost => "590663762298667008",
        };
        format!("/store/published-listings/skus/{id}/subscription-plans?revenue_surface=0")
    }
}

/// How often a plan renews.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Interval {
    Month,
    Year,
}

impl Interval {
    fn of(plan: &Value) -> Option<Interval> {
        match (plan["interval"].as_u64(), plan["interval_count"].as_u64()) {
            (Some(1), Some(1)) => Some(Interval::Month),
            (Some(2), Some(1)) => Some(Interval::Year),
            _ => None,
        }
    }
}

/// What stands before a Nitro page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Gate {
    /// Streamer Mode is on: the page would show your plan and payments.
    StreamerMode,
    /// Purchases are paused in your country.
    Paused,
    Loading,
    /// Something the page needs didn't load.
    Failed(String),
    Ready,
}

/// A click on one of the gate's panels.
pub(crate) enum GateAct {
    StreamerSettings,
    Retry,
    Open(&'static str),
}

/// The panels' pictures (let go of with the page's own).
pub(crate) const PANEL_PICTURES: [&str; 2] = [STREAMER_PICTURE, PAUSED_PICTURE];
const STREAMER_PICTURE: &str = "https://cdn.discordapp.com/assets/content/5324ca0a8264aa1122411939df44225b50d340cec24eb1bde824e850cb32e379.svg";
const PAUSED_PICTURE: &str = "https://discord.com/assets/72378d7e29e72358.svg";
const PAUSED_ARTICLE: &str = "https://support.discord.com/hc/en-us/articles/4708041338391";

impl RustCord {
    /// A Nitro page opened: ask for what it's drawn from.
    pub(crate) fn load_nitro(&mut self) {
        self.refresh_subscriptions();
        self.api_refresh(PAYMENT_SOURCES.0, PAYMENT_SOURCES.1);
        for sku in Sku::ALL {
            self.api_get_once(sku.tag(), sku.path());
        }
    }

    /// Your subscriptions, unless they're loaded or loading (Settings →
    /// Subscriptions).
    pub(crate) fn want_subscriptions(&mut self) {
        if !self.api_results.contains_key(SUBSCRIPTIONS) {
            self.refresh_subscriptions();
        }
    }

    fn refresh_subscriptions(&mut self) {
        if self.api_pending.contains(SUBSCRIPTIONS) {
            return;
        }
        let full = self.nitro_perk_sync.is_none_or(|at| at.elapsed() >= FULL_SYNC_EVERY);
        if full {
            self.nitro_perk_sync = Some(Instant::now());
        }
        let level = if full { 2 } else { 1 };
        self.api_refresh(SUBSCRIPTIONS, format!("/users/@me/billing/subscriptions?sync_level={level}&with_gift_subscription=true"));
    }

    /// "Try again": ask once more for whatever failed.
    pub(crate) fn retry_nitro(&mut self) {
        let failed = |s: &Self, tag: &str| matches!(s.api_results.get(tag), Some(Err(_)));
        if failed(self, SUBSCRIPTIONS) {
            self.api_results.remove(SUBSCRIPTIONS);
            self.nitro = None;
        }
        if failed(self, PAYMENT_SOURCES.0) {
            self.api_results.remove(PAYMENT_SOURCES.0);
        }
        for sku in Sku::ALL {
            if failed(self, sku.tag()) {
                self.api_results.remove(sku.tag());
            }
        }
        self.load_nitro();
    }

    /// Nitro by your account: Discord's `isPremiumExactly(user, TIER_2)`.
    pub(crate) fn has_tier2(&self) -> bool {
        self.store.me.as_ref().and_then(|u| u.premium_type) == Some(2)
    }

    /// What stands before a Nitro page. Discord's subscriber settings page
    /// doesn't look at Streamer Mode (`streamer`: whether this one does).
    pub(crate) fn nitro_gate(&self, streamer: bool) -> Gate {
        if streamer && self.prefs.streamer_mode {
            return Gate::StreamerMode;
        }
        if self.payment_sources().is_some_and(purchases_paused) {
            return Gate::Paused;
        }
        let mut failed = None;
        for tag in [SUBSCRIPTIONS, PAYMENT_SOURCES.0, Sku::Basic.tag(), Sku::Nitro.tag()] {
            match self.api_results.get(tag) {
                Some(Ok(_)) => {}
                Some(Err(e)) if !self.api_pending.contains(tag) => failed = failed.or_else(|| Some(e.clone())),
                _ => return Gate::Loading,
            }
        }
        failed.map_or(Gate::Ready, Gate::Failed)
    }

    fn payment_sources(&self) -> Option<&[Value]> {
        match self.api_results.get(PAYMENT_SOURCES.0) {
            Some(Ok(Value::Array(a))) => Some(a),
            _ => None,
        }
    }

    fn plans(&self, sku: Sku) -> &[Value] {
        match self.api_results.get(sku.tag()) {
            Some(Ok(Value::Array(a))) => a,
            _ => &[],
        }
    }

    /// "£7.99": a plan's price in your currency, by how often it renews.
    pub(crate) fn nitro_price(&self, sku: Sku, every: Interval) -> Option<String> {
        price(self.plans(sku), every)
    }

    /// "£6.25": a yearly plan's price spread over its twelve months.
    pub(crate) fn nitro_yearly_per_month(&self, sku: Sku) -> Option<String> {
        per_month(self.plans(sku))
    }

    /// Your Nitro subscription (Basic, Classic or Nitro, with any Boosts in
    /// it): Discord's `getPremiumTypeSubscription`.
    pub(crate) fn premium_subscription(&self) -> Option<&Value> {
        match self.api_results.get(SUBSCRIPTIONS) {
            Some(Ok(Value::Array(subs))) => premium_subscription(subs),
            _ => None,
        }
    }

    /// Act on a click on a gate panel.
    pub(crate) fn apply_gate_act(&mut self, act: GateAct) {
        match act {
            GateAct::StreamerSettings => {
                self.settings_tab = SettingsTab::Appearance;
                self.settings_open = true;
                super::settings::jump_to_streamer_mode(&self.ctx);
            }
            GateAct::Retry => self.retry_nitro(),
            GateAct::Open(url) => self.ctx.open_url(egui::OpenUrl::new_tab(url)),
        }
    }
}

/// Your Nitro subscription among `subs`: one of type 1 that hasn't ended.
pub(crate) fn premium_subscription(subs: &[Value]) -> Option<&Value> {
    subs.iter().find(|s| s["type"].as_u64() == Some(1) && !matches!(s["status"].as_u64(), Some(4 | 5)))
}

fn price(plans: &[Value], every: Interval) -> Option<String> {
    let plan = plans.iter().find(|p| Interval::of(p) == Some(every))?;
    Some(super::settings::money(plan["price"].as_i64()?, plan["currency"].as_str()?))
}

fn per_month(plans: &[Value]) -> Option<String> {
    let plan = plans.iter().find(|p| Interval::of(p) == Some(Interval::Year))?;
    let month = (plan["price"].as_i64()? as f64 / 12.0).round() as i64;
    Some(super::settings::money(month, plan["currency"].as_str()?))
}

/// Discord pauses purchases where payments can't go through: Russia, by your
/// default payment method's country. (Discord can also pause them by an
/// experiment, which RustCord doesn't read.)
fn purchases_paused(sources: &[Value]) -> bool {
    let Some(source) = sources.iter().find(|s| s["default"].as_bool() == Some(true)).or(sources.first()) else { return false };
    let country = source["country"].as_str().filter(|c| !c.is_empty()).or_else(|| source["billing_address"]["country"].as_str());
    country == Some("RU")
}

/// What stands before a page, drawn in `rect` (the page's own area). Nothing
/// for `Gate::Ready`.
pub(crate) fn gate_panel(ui: &mut Ui, t: &Theme, rect: Rect, gate: &Gate) -> Option<GateAct> {
    let mut act = None;
    match gate {
        Gate::Ready => {}
        Gate::Loading => {
            let size = 32.0;
            ui.put(Rect::from_center_size(rect.center(), vec2(size, size)), egui::Spinner::new().size(size).color(t.text_muted));
        }
        // Discord's: its picture and a button to Streamer Mode's settings,
        // in the middle.
        Gate::StreamerMode => {
            let label = tr("Streamer Mode Enabled");
            let button = Button::primary(label);
            let w = button.measure(ui);
            let top = rect.center().y - (162.0 + 24.0 + 40.0) / 2.0;
            picture(ui, STREAMER_PICTURE, Rect::from_min_size(pos2(rect.center().x - 144.0, top), vec2(288.0, 162.0)));
            let at = Rect::from_min_size(pos2(rect.center().x - w / 2.0, top + 162.0 + 24.0), vec2(w, 40.0));
            if Button::primary(label).show_at(ui, t, at, Id::new("nitro_streamer_mode")).clicked() {
                act = Some(GateAct::StreamerSettings);
            }
        }
        // "Billing is paused in your country", why, and its picture: 96 px
        // down, centred.
        Gate::Paused => {
            let wrap = (rect.width() - 32.0).min(560.0);
            let title = centred(ui, tr("Billing is paused in your country"), bold_font(24.0), t.header_primary, wrap, 30.0);
            let body =
                centred(ui, tr("Payments and gift redemptions are temporarily suspended in Russia, but the rest of Discord will stay online."), FontId::proportional(16.0), t.text_normal, wrap, 20.0);
            let link = centred(ui, tr("Why am I seeing this?"), FontId::proportional(16.0), t.text_link, wrap, 20.0);
            let mut y = rect.top() + 96.0;
            for (g, gap) in [(title, 24.0), (body, 0.0)] {
                let h = g.size().y;
                ui.painter().galley(pos2(rect.center().x, y), g, Color32::PLACEHOLDER);
                y += h + gap;
            }
            let link_rect = Rect::from_center_size(pos2(rect.center().x, y + link.size().y / 2.0), link.size());
            let resp = ui.interact(link_rect, Id::new("nitro_paused_why"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().hline(link_rect.x_range(), link_rect.bottom() - 1.0, Stroke::new(1.0_f32, t.text_link));
            }
            if resp.clicked() {
                act = Some(GateAct::Open(PAUSED_ARTICLE));
            }
            y += link.size().y + 40.0;
            ui.painter().galley(pos2(rect.center().x, link_rect.top()), link, Color32::PLACEHOLDER);
            picture_wide(ui, PAUSED_PICTURE, pos2(rect.center().x, y), 223.0);
        }
        Gate::Failed(e) => {
            let wrap = (rect.width() - 32.0).min(480.0);
            let title = centred(ui, tr("Something went wrong, try again."), bold_font(20.0), t.header_primary, wrap, 24.0);
            // (Discord's own "Something went wrong" has no reason under it.)
            let why = (!e.is_empty()).then(|| centred(ui, e, FontId::proportional(14.0), t.text_muted, wrap, 18.0));
            let why_h = why.as_ref().map_or(0.0, |g| 8.0 + g.size().y);
            let top = rect.center().y - (title.size().y + why_h + 24.0 + 32.0) / 2.0;
            let button_top = top + title.size().y + why_h + 24.0;
            let title_h = title.size().y;
            ui.painter().galley(pos2(rect.center().x, top), title, Color32::PLACEHOLDER);
            if let Some(why) = why {
                ui.painter().galley(pos2(rect.center().x, top + title_h + 8.0), why, Color32::PLACEHOLDER);
            }
            let again = Button::secondary(tr("Try again"));
            let w = again.measure(ui);
            if again.show_at(ui, t, Rect::from_min_size(pos2(rect.center().x - w / 2.0, button_top), vec2(w, 32.0)), Id::new("nitro_try_again")).clicked() {
                act = Some(GateAct::Retry);
            }
        }
    }
    act
}

/// `s` centred on x = 0, wrapped at `wrap`.
fn centred(ui: &Ui, s: &str, font: FontId, color: Color32, wrap: f32, line_height: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(s.to_owned(), TextFormat { font_id: font, color, line_height: Some(line_height), ..Default::default() });
    job.wrap.max_width = wrap.max(1.0);
    job.halign = Align::Center;
    ui.fonts(|f| f.layout_job(job))
}

/// A picture `w` wide, as tall as its own shape makes it, hanging from `top`
/// (its middle). Its height (0 while it loads).
pub(crate) fn picture_wide(ui: &Ui, url: &str, top: egui::Pos2, w: f32) -> f32 {
    let image = egui::Image::new(url).show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), vec2(w, w)) else { return 0.0 };
    let h = w * texture.size.y / texture.size.x.max(1.0);
    let rect = Rect::from_min_size(pos2(top.x - w / 2.0, top.y), vec2(w, h));
    if ui.is_rect_visible(rect) {
        image.paint_at(ui, rect);
    }
    h
}

fn picture(ui: &Ui, url: &str, rect: Rect) {
    if ui.is_rect_visible(rect) {
        egui::Image::new(url).show_loading_spinner(false).paint_at(ui, rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_price_is_the_plan_that_renews_that_often() {
        let plans = json!([
            { "interval": 2, "interval_count": 1, "price": 7999, "currency": "gbp" },
            { "interval": 1, "interval_count": 1, "price": 799, "currency": "gbp" },
            { "interval": 1, "interval_count": 3, "price": 2199, "currency": "gbp" },
        ]);
        let plans = plans.as_array().unwrap();
        assert_eq!(price(plans, Interval::Month).as_deref(), Some("£7.99"));
        assert_eq!(price(plans, Interval::Year).as_deref(), Some("£79.99"));
        assert_eq!(price(&[], Interval::Month), None);
        // (£79.99 a year is £6.67 a month.)
        assert_eq!(per_month(plans).as_deref(), Some("£6.67"));
    }

    #[test]
    fn purchases_pause_by_the_default_payment_methods_country() {
        let paused = |v: Value| purchases_paused(v.as_array().unwrap());
        assert!(!paused(json!([])));
        assert!(paused(json!([{ "default": true, "country": "RU", "billing_address": { "country": "GB" } }])));
        // (An empty country falls back to the billing address's.)
        assert!(paused(json!([{ "default": true, "country": "", "billing_address": { "country": "RU" } }])));
        // Only the default one counts; with none marked, the first.
        assert!(!paused(json!([{ "country": "GB" }, { "default": true, "country": "DE" }, { "country": "RU" }])));
        assert!(paused(json!([{ "country": "RU" }, { "country": "GB" }])));
    }

    #[test]
    fn the_premium_subscription_is_a_running_nitro_one() {
        let subs = json!([
            { "id": "1", "type": 2, "status": 1 },
            { "id": "2", "type": 1, "status": 4 },
            { "id": "3", "type": 1, "status": 3 },
        ]);
        assert_eq!(premium_subscription(subs.as_array().unwrap()).map(|s| &s["id"]), Some(&json!("3")));
        assert_eq!(premium_subscription(&[]), None);
    }
}
