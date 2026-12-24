//! Settings → Account → Account Standing, as Discord's: the row on the
//! Account page, and the page it opens with your standing on Discord's five
//! steps (All good … Suspended) and the violations Discord lists. Read-only:
//! a violation's details and its appeal stay on discord.com.

use crate::app::RustCord;
use crate::style::{bold_font, icon, icon_font, medium, overlay, Theme};
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align, Color32, CursorIcon, FontId, Galley, Rect, Sense, Shape, Stroke, TextFormat, Ui};
use serde_json::Value;
use std::sync::Arc;

const CHECK: &[u8] = include_bytes!("../../assets/standing/circle-check.svg");
const ERROR: &[u8] = include_bytes!("../../assets/standing/circle-error.svg");
const CROSS: &[u8] = include_bytes!("../../assets/standing/circle-x.svg");
const QUESTION: &[u8] = include_bytes!("../../assets/standing/circle-question.svg");
const WARNING: &[u8] = include_bytes!("../../assets/standing/warning.svg");
const TROPHY: &[u8] = include_bytes!("../../assets/standing/trophy.svg");
const STARS: &[u8] = include_bytes!("../../assets/standing/stars.svg");

/// Your standing and violations (`GET /safety-hub/@me`, as Discord web asks).
const TAG: &str = "us:standing";
const PATH: &str = "/safety-hub/@me";
const TOS: &str = "https://discord.com/terms";
const GUIDELINES: &str = "https://discord.com/guidelines";
/// Discord's All good text (its links: `[text](target)`).
const ALL_GOOD_TEXT: &str = "Thank you for upholding Discord's [Terms of Service](termsOfService) and [Community Guidelines](communityGuidelines). If you have a violation, it will appear here.";
/// Violations a group shows at first, and more at a time.
const PAGE: usize = 3;

/// Discord's five standings (`account_standing.state`: 100 … 500).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Standing {
    AllGood,
    Limited,
    VeryLimited,
    AtRisk,
    Suspended,
}

impl Standing {
    const ALL: [Standing; 5] = [Standing::AllGood, Standing::Limited, Standing::VeryLimited, Standing::AtRisk, Standing::Suspended];

    fn of(state: u64) -> Standing {
        match state {
            ..=199 => Standing::AllGood,
            200..=299 => Standing::Limited,
            300..=399 => Standing::VeryLimited,
            400..=499 => Standing::AtRisk,
            _ => Standing::Suspended,
        }
    }

    /// The page's title; `[…]` is the word drawn in the standing's colour.
    fn title(self) -> &'static str {
        match self {
            Standing::AllGood => "Your account is [all good]",
            Standing::Limited => "Your account is [limited]",
            Standing::VeryLimited => "Your account is [very limited]",
            Standing::AtRisk => "Your account is [at risk]",
            Standing::Suspended => "Your account is [suspended]",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Standing::AllGood => ALL_GOOD_TEXT,
            Standing::Limited => "You may lose access to some parts of Discord if you break the rules again.",
            Standing::VeryLimited => "You can't use some parts of Discord. You may be suspended if you break the rules again.",
            Standing::AtRisk => "You broke Discord's rules. You will be permanently suspended if you break them again.",
            Standing::Suspended => "Due to serious policy violations, your account is permanently suspended. You can no longer use Discord.",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Standing::AllGood => "All good",
            Standing::Limited => "Limited",
            Standing::VeryLimited => "Very limited",
            Standing::AtRisk => "At risk",
            Standing::Suspended => "Suspended",
        }
    }

    /// Discord's colour for it (status-positive, status-warning, orange-345,
    /// icon-feedback-critical, icon-muted).
    fn color(self) -> Color32 {
        match self {
            Standing::AllGood => Color32::from_rgb(61, 158, 96),
            Standing::Limited => Color32::from_rgb(253, 184, 51),
            Standing::VeryLimited => Color32::from_rgb(218, 123, 67),
            Standing::AtRisk => Color32::from_rgb(248, 126, 122),
            Standing::Suspended => Color32::from_rgb(150, 151, 158),
        }
    }

    /// The meter's mark for it.
    fn icon(self) -> (&'static str, &'static [u8]) {
        match self {
            Standing::AllGood => ("standing-check", CHECK),
            Standing::Suspended => ("standing-x", CROSS),
            _ => ("standing-error", ERROR),
        }
    }

    /// The Account page's tile: icon colour, tile colour, icon (Discord's
    /// icon-feedback-* on background-feedback-mod-*).
    fn tile(self) -> (Color32, Color32, (&'static str, &'static [u8])) {
        match self {
            Standing::AllGood => (Color32::from_rgb(94, 180, 121), crate::style::rgba(0, 128, 64, 20), ("standing-check", CHECK)),
            Standing::Limited => (Color32::from_rgb(234, 152, 0), crate::style::rgba(242, 166, 0, 20), ("standing-warning", WARNING)),
            Standing::VeryLimited => (Color32::from_rgb(218, 123, 67), crate::style::rgba(189, 82, 0, 31), ("standing-warning", WARNING)),
            Standing::AtRisk => (Color32::from_rgb(248, 126, 122), crate::style::rgba(204, 51, 51, 20), ("standing-error", ERROR)),
            Standing::Suspended => (Color32::from_rgb(150, 151, 158), crate::style::rgba(153, 153, 153, 20), ("standing-x", CROSS)),
        }
    }
}

/// One of Discord's classifications (yours, or a server's you own or joined).
#[derive(Clone, Debug, PartialEq)]
struct Violation {
    id: u64,
    description: String,
    /// The server's name, and whether you own it.
    guild: Option<(String, bool)>,
    /// When it stops counting (`max_expiration_time`).
    expires: Option<chrono::DateTime<chrono::Utc>>,
}

impl Violation {
    fn parse(v: &Value) -> Option<Violation> {
        let id = v["id"].as_str().and_then(|s| s.parse().ok()).or_else(|| v["id"].as_u64())?;
        let guild = v["guild_metadata"].as_object().map(|g| (g.get("name").and_then(Value::as_str).unwrap_or_default().to_string(), g.get("member_type").and_then(Value::as_u64) == Some(1)));
        let expires = v["max_expiration_time"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&chrono::Utc));
        Some(Violation { id, description: v["description"].as_str().unwrap_or_default().to_string(), guild, expires })
    }

    /// When Discord made it (its id is a snowflake), in Unix milliseconds.
    fn created_ms(&self) -> i64 {
        ((self.id >> 22) + 1_420_070_400_000) as i64
    }

    /// Its line: "You broke the rules for [Spam]." (`[…]` in semibold).
    fn line(&self) -> String {
        let d = self.description.as_str();
        match &self.guild {
            Some((name, true)) => crate::i18n::trf("Your server {guildName} broke Discord's rules for [{description}].", &[("guildName", name), ("description", &d)]),
            Some((name, false)) => crate::i18n::trf("A server you joined, {guildName}, broke Discord's rules for [{classification_type}]", &[("guildName", name), ("classification_type", &d)]),
            None => crate::i18n::trf("You broke the rules for [{description}].", &[("description", &d)]),
        }
    }
}

/// What Discord said: your standing and the violations, newest first,
/// split into those still counting and those expired.
#[derive(Debug, PartialEq)]
struct Report {
    standing: Standing,
    active: Vec<Violation>,
    expired: Vec<Violation>,
}

impl Report {
    fn parse(v: &Value, now: chrono::DateTime<chrono::Utc>) -> Report {
        let standing = Standing::of(v["account_standing"]["state"].as_u64().unwrap_or(100));
        // (Discord web lists the server ones after yours, then sorts by date.)
        let mut all: Vec<Violation> = ["classifications", "guild_classifications"].iter().filter_map(|k| v[k].as_array()).flatten().filter_map(Violation::parse).collect();
        all.sort_by_key(|c| std::cmp::Reverse(c.created_ms()));
        let (active, expired) = all.into_iter().partition(|c| c.expires.is_some_and(|t| t > now));
        Report { standing, active, expired }
    }
}

/// `text` with Discord's marks: `[word]` drawn in `hook`, `[word](target)` as
/// a link. The galley, and each link's char range and target.
fn marked(ui: &Ui, text: &str, width: f32, plain: TextFormat, hook: TextFormat, link: Color32, hovered: Option<usize>) -> (Arc<Galley>, Vec<(std::ops::Range<usize>, String)>) {
    let mut job = LayoutJob { halign: Align::Min, ..Default::default() };
    job.wrap.max_width = width.max(1.0);
    let mut links = Vec::new();
    let mut chars = 0usize;
    let push = |job: &mut LayoutJob, s: &str, f: TextFormat, chars: &mut usize| {
        if !s.is_empty() {
            job.append(s, 0.0, f);
            *chars += s.chars().count();
        }
    };
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']').map(|c| open + c) else { break };
        push(&mut job, &rest[..open], plain.clone(), &mut chars);
        let inner = &rest[open + 1..close];
        rest = &rest[close + 1..];
        let target = rest.strip_prefix('(').and_then(|r| r.find(')').map(|end| (r[..end].to_string(), end + 2)));
        match target {
            Some((target, used)) => {
                rest = &rest[used..];
                let i = links.len();
                let start = chars;
                let mut f = TextFormat { color: link, ..plain.clone() };
                if hovered == Some(i) {
                    f.underline = Stroke::new(1.0_f32, link);
                }
                push(&mut job, inner, f, &mut chars);
                links.push((start..chars, target));
            }
            None => push(&mut job, inner, hook.clone(), &mut chars),
        }
    }
    push(&mut job, rest, plain, &mut chars);
    (ui.fonts(|f| f.layout_job(job)), links)
}

fn format(font: FontId, color: Color32, line: f32) -> TextFormat {
    TextFormat { font_id: font, color, line_height: Some(line), ..Default::default() }
}

/// Marked text drawn at `at` (`width` wide), its links clickable: their
/// targets are `urls` (by name). Its height, and whether it was clicked
/// outside its links.
#[allow(clippy::too_many_arguments)]
fn marked_text(ui: &mut Ui, id: egui::Id, at: egui::Pos2, text: &str, width: f32, plain: TextFormat, hook: TextFormat, link: Color32, urls: &[(&str, &str)]) -> (f32, bool) {
    let hovered: Option<usize> = ui.data(|d| d.get_temp(id));
    let (galley, links) = marked(ui, text, width, plain.clone(), hook.clone(), link, hovered);
    let rect = Rect::from_min_size(at, galley.size());
    let mut now_hovered = None;
    let mut elsewhere = false;
    if !links.is_empty() {
        let resp = ui.interact(rect, id, Sense::click());
        if let Some(p) = resp.hover_pos() {
            let at_char = galley.cursor_from_pos(p - at).ccursor.index;
            // (Past a line's end the cursor lands on the next char: only a
            // glyph under the pointer counts.)
            let on_glyph = galley.rows.iter().any(|r| r.rect.translate(at.to_vec2()).contains(p) && p.x <= at.x + r.rect.right());
            now_hovered = links.iter().position(|(range, _)| on_glyph && range.contains(&at_char));
        }
        if let Some(i) = now_hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            if resp.clicked() {
                if let Some((_, url)) = urls.iter().find(|(name, _)| *name == links[i].1) {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(*url));
                }
            }
        } else {
            elsewhere = resp.clicked();
        }
    }
    if now_hovered != hovered {
        ui.data_mut(|d| d.insert_temp(id, now_hovered));
        ui.ctx().request_repaint();
    }
    let h = galley.size().y;
    ui.painter().galley(at, galley, plain.color);
    (h, elsewhere)
}

fn svg(ui: &Ui, key: &str, bytes: &'static [u8], color: Color32, rect: Rect) {
    egui::Image::new(super::add_server::tinted_svg(key, bytes, color)).paint_at(ui, rect);
}

/// Which group a violation is in.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Group {
    Active,
    Expired,
}

fn page_id() -> egui::Id {
    egui::Id::new("settings_standing")
}

/// Is Account Standing's page open (instead of the Account page)?
pub(super) fn page_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(page_id())).unwrap_or(false)
}

/// Back to the Account page (or anywhere else in Settings).
pub(super) fn close_page(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<bool>(page_id()));
}

impl RustCord {
    /// What Discord said, if it has answered: Ok(report) or Err(why).
    fn standing(&self) -> Option<Result<Report, String>> {
        if self.demo {
            static STATE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
            let state = *STATE.get_or_init(|| std::env::var("RUSTCORD_DEV_STANDING").ok().and_then(|v| v.parse().ok()).unwrap_or(100));
            return Some(Ok(Report::parse(&demo_report(state), chrono::Utc::now())));
        }
        match self.api_results.get(TAG)? {
            Ok(v) => Some(Ok(Report::parse(v, chrono::Utc::now()))),
            Err(e) => Some(Err(e.clone())),
        }
    }

    /// The Account page's row: the standing's tile, "Account Standing" and
    /// what it means, the standing on the right; it opens the page.
    pub(super) fn standing_row(&mut self, ui: &mut Ui, t: &Theme) {
        if !self.demo {
            self.api_get_once(TAG, PATH);
        }
        let standing = match self.standing() {
            Some(Ok(r)) => Some(r.standing),
            _ => None,
        };
        let (fg, bg, (key, bytes)) = standing.map_or((t.text_muted, crate::style::rgba(153, 153, 153, 20), ("standing-question", QUESTION)), Standing::tile);
        let label = crate::i18n::tr(standing.map_or("Loading", Standing::label));
        let about = standing.map_or("Loading your account standing...", Standing::about);

        // Discord's row: 12 px padding (out into the margin), a 48 px tile,
        // 12 px gaps, and on the right the standing and a chevron.
        let left = ui.cursor().left();
        let top = ui.cursor().top();
        let full = ui.available_width();
        let label_w = ui.fonts(|f| f.layout_no_wrap(label.to_string(), medium(16.0), t.text_normal).size().x);
        let trailing = label_w + 12.0 + 24.0;
        let text_x = left + 60.0;
        let text_w = (full - 60.0 - 12.0 - trailing).max(120.0);
        let plain = format(FontId::proportional(14.0), t.interactive_normal, 18.0);
        let (desc, _) = marked(ui, crate::i18n::tr(about), text_w, plain.clone(), plain.clone(), t.text_link, None);
        let content_h = (20.0 + 4.0 + desc.size().y).max(48.0);
        let row = Rect::from_min_size(pos2(left - 12.0, top), vec2(full + 24.0, content_h + 24.0));
        let resp = ui.interact(row, ui.id().with("standing-row"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(row, 16.0, t.controls.hover);
        }
        let mid = row.center().y;
        let tile = Rect::from_min_size(pos2(left, mid - 24.0), vec2(48.0, 48.0));
        ui.painter().rect_filled(tile, 8.0, bg);
        svg(ui, key, bytes, fg, Rect::from_center_size(tile.center(), vec2(24.0, 24.0)));
        let text_top = mid - content_h / 2.0 + (content_h - (24.0 + desc.size().y)) / 2.0;
        ui.painter().text(pos2(text_x, text_top), egui::Align2::LEFT_TOP, crate::i18n::tr("Account Standing"), medium(16.0), t.header_primary);
        let (_, text_clicked) = marked_text(ui, ui.id().with("standing-row-links"), pos2(text_x, text_top + 24.0), crate::i18n::tr(about), text_w, plain.clone(), plain, t.text_link, &[("termsOfService", TOS), ("communityGuidelines", GUIDELINES)]);
        let right = left + full;
        ui.painter().text(pos2(right - 24.0 - 12.0, mid), egui::Align2::RIGHT_CENTER, label, medium(16.0), t.text_normal);
        ui.painter().text(pos2(right - 12.0, mid), egui::Align2::CENTER_CENTER, icon::CHEVRON_SMALL_RIGHT, icon_font(24.0), t.text_normal);
        // (The links inside take their own clicks.)
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() || text_clicked {
            // Discord web reads it again as the page opens.
            if !self.demo {
                self.api_results.remove(TAG);
            }
            ui.ctx().data_mut(|d| d.insert_temp(page_id(), true));
        }
        ui.allocate_rect(Rect::from_min_size(pos2(left, top), vec2(full, row.height())), Sense::hover());
        ui.add_space(8.0);
    }

    /// The header's breadcrumb on the page: "Account / Account Standing".
    pub(super) fn standing_breadcrumb(&mut self, ui: &mut Ui, t: &Theme, at: egui::Pos2) {
        let account = crate::i18n::tr("Account");
        let back = ui.fonts(|f| f.layout_no_wrap(account.to_string(), FontId::proportional(16.0), t.interactive_normal));
        let back_rect = Rect::from_min_size(pos2(at.x, at.y - 10.0), back.size());
        let resp = ui.interact(back_rect, egui::Id::new("standing-breadcrumb"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let color = if resp.hovered() { t.interactive_hover } else { t.interactive_normal };
        ui.painter().galley(back_rect.min, back, color);
        let slash = ui.painter().text(pos2(back_rect.right() + 8.0, at.y), egui::Align2::LEFT_CENTER, "/", FontId::proportional(16.0), color);
        ui.painter().text(pos2(slash.right() + 8.0, at.y), egui::Align2::LEFT_CENTER, crate::i18n::tr("Account Standing"), medium(16.0), t.text_normal);
        if resp.clicked() {
            close_page(ui.ctx());
        }
    }

    /// Account Standing's page.
    pub(super) fn standing_page(&mut self, ui: &mut Ui, t: &Theme) {
        if !self.demo {
            self.api_get_once(TAG, PATH);
        }
        match self.standing() {
            None => {
                ui.add_space(48.0);
                ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(32.0).color(t.text_muted)));
            }
            Some(Err(_)) => {
                // Discord's red notice with its Retry button.
                let mut retry = false;
                egui::Frame::none().fill(t.danger.gamma_multiply(0.1)).stroke(Stroke::new(1.0_f32, t.danger)).rounding(8.0).inner_margin(egui::Margin::symmetric(16.0, 10.0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(crate::i18n::tr("Something went wrong...")).size(14.0).color(t.text_normal));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            retry = super::button::Button::critical("Retry").show(ui, t).clicked();
                        });
                    });
                });
                if retry {
                    self.api_results.remove(TAG);
                }
            }
            Some(Ok(report)) => {
                self.standing_card(ui, t, report.standing);
                if !report.active.is_empty() || !report.expired.is_empty() {
                    self.violations(ui, t, Group::Active, &report.active);
                    self.violations(ui, t, Group::Expired, &report.expired);
                }
            }
        }
    }

    /// Your avatar, "Your account is …", what it means, and Discord's meter.
    fn standing_card(&self, ui: &mut Ui, t: &Theme, standing: Standing) {
        let left = ui.cursor().left();
        let top = ui.cursor().top() + 8.0;
        let w = ui.available_width();
        // A 92 px circle round the 80 px avatar, 16 px in.
        let ring = Rect::from_min_size(pos2(left + 16.0, top), vec2(92.0, 92.0));
        ui.painter().circle_filled(ring.center(), 46.0, overlay(0.2));
        if let Some(me) = self.store.me.as_ref() {
            super::paint_avatar(ui, Rect::from_center_size(ring.center(), vec2(80.0, 80.0)), Some(me.avatar_or_default(80)), me.display_name());
        }
        let x = ring.right() + 16.0;
        let tw = (left + w - x).max(160.0);
        let title = format(medium(20.0), t.header_primary, 24.0);
        let hook = format(bold_font(20.0), standing.color(), 24.0);
        let (g, _) = marked(ui, crate::i18n::tr(standing.title()), tw, title, hook, t.text_link, None);
        let title_h = g.size().y;
        ui.painter().galley(pos2(x, top), g, t.header_primary);
        let body = format(FontId::proportional(14.0), t.text_normal, 18.0);
        let (desc_h, _) = marked_text(ui, ui.id().with("standing-card-links"), pos2(x, top + title_h + 8.0), crate::i18n::tr(standing.about()), tw, body.clone(), body, t.text_link, &[("termsOfService", TOS), ("communityGuidelines", GUIDELINES)]);

        // The meter: a 4 px line through five 28 px marks, the first at the
        // start, the last at the end, the others at a quarter, a half and
        // three quarters; each label 8 px under its mark.
        let meter = top + title_h + 8.0 + desc_h + 24.0;
        ui.painter().rect_filled(Rect::from_min_size(pos2(x, meter + 12.0), vec2(tw, 4.0)), 0.0, overlay(0.2));
        let col_w = tw * 0.15;
        let mut label_bottom = meter + 28.0;
        for (i, step) in Standing::ALL.iter().enumerate() {
            let current = *step == standing;
            // (The end marks, unless current, stand 6 px out past the line.)
            let mark_x = match i {
                0 => x - if current { 0.0 } else { 6.0 },
                4 => x + tw - 28.0 + if current { 0.0 } else { 6.0 },
                _ => x + tw * 0.25 * i as f32 - 14.0,
            };
            let mark = Rect::from_min_size(pos2(mark_x, meter), vec2(28.0, 28.0));
            ui.painter().circle_filled(mark.center(), 14.0, t.bg_secondary_alt);
            if current {
                let (key, bytes) = standing.icon();
                svg(ui, key, bytes, standing.color(), mark);
            } else {
                ui.painter().circle_filled(mark.center(), 8.0, overlay(0.2));
            }
            let label = crate::i18n::tr(step.label());
            let mut job = LayoutJob::single_section(label.to_string(), format(FontId::proportional(14.0), t.text_normal, 18.0));
            job.wrap = egui::text::TextWrapping { max_width: col_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let g = ui.fonts(|f| f.layout_job(job));
            let gx = match i {
                0 => x,
                4 => x + tw - g.size().x,
                _ => x + tw * 0.25 * i as f32 - g.size().x / 2.0,
            };
            label_bottom = label_bottom.max(meter + 36.0 + g.size().y);
            ui.painter().galley(pos2(gx, meter + 36.0), g, t.text_normal);
        }
        let bottom = label_bottom.max(top + 92.0);
        ui.allocate_rect(Rect::from_min_max(pos2(left, top - 8.0), pos2(left + w, bottom)), Sense::hover());
        ui.add_space(32.0);
    }

    /// A group of violations, as Discord's dropdown: closed at first; open,
    /// three at a time with "See 3 more".
    fn violations(&self, ui: &mut Ui, t: &Theme, group: Group, list: &[Violation]) {
        let open_id = ui.id().with(("standing-open", group as u8));
        let shown_id = ui.id().with(("standing-shown", group as u8));
        let open: bool = ui.data(|d| d.get_temp(open_id)).unwrap_or(false);
        let left = ui.cursor().left();
        let top = ui.cursor().top();
        let w = ui.available_width();
        let bg = ui.painter().add(Shape::Noop);

        // Header: a 40 px icon well, the title and what it means, the caret.
        let header = Rect::from_min_size(pos2(left, top), vec2(w, 66.0));
        let resp = ui.interact(header, open_id.with("header"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let well = Rect::from_min_size(pos2(left + 13.0, top + 13.0), vec2(40.0, 40.0));
        ui.painter().rect_filled(well, 16.0, t.bg_secondary);
        svg(ui, "standing-warning", WARNING, if group == Group::Active { t.header_primary } else { t.text_muted }, Rect::from_center_size(well.center(), vec2(24.0, 24.0)));
        let count = list.len().to_string();
        let (title, about) = match group {
            Group::Active => (crate::i18n::trf("Active violations — {count}", &[("count", &count)]), crate::i18n::tr("These affect your account status until they expire.")),
            Group::Expired => (crate::i18n::trf("Expired violations — {count}", &[("count", &count)]), crate::i18n::tr("These no longer affect your account status.")),
        };
        let tx = well.right() + 15.0;
        ui.painter().text(pos2(tx, top + 14.0), egui::Align2::LEFT_TOP, title, bold_font(16.0), t.text_normal);
        ui.painter().text(pos2(tx, top + 34.0), egui::Align2::LEFT_TOP, about, FontId::proportional(14.0), t.text_muted);
        let caret = if open { super::voice_menu::CHEVRON_UP } else { icon::CHEVRON_DOWN };
        ui.painter().text(pos2(left + w - 25.0, header.center().y), egui::Align2::CENTER_CENTER, caret, icon_font(18.0), t.interactive_normal);
        if resp.clicked() {
            ui.data_mut(|d| d.insert_temp(open_id, !open));
        }
        let mut bottom = header.bottom();
        if open {
            ui.painter().hline(left..=left + w, bottom, Stroke::new(1.0_f32, t.border_subtle));
            let shown: usize = ui.data(|d| d.get_temp(shown_id)).unwrap_or(PAGE).min(list.len());
            let mut y = bottom + 8.0;
            let now_ms = chrono::Utc::now().timestamp_millis();
            for (i, v) in list.iter().take(shown).enumerate() {
                y += 8.0;
                let card_x = left + 12.0;
                let card_w = w - 24.0;
                let body = format(medium(20.0), t.text_normal, 24.0);
                let hook = format(bold_font(20.0), t.text_normal, 24.0);
                let (line, _) = marked(ui, &v.line(), card_w - 32.0, body, hook, t.text_link, None);
                let card = Rect::from_min_size(pos2(card_x, y), vec2(card_w, 16.0 + 22.0 + 8.0 + line.size().y + 16.0));
                let new = (now_ms - v.created_ms()).abs() < 86_400_000;
                let cr = ui.interact(card, open_id.with(("violation", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                ui.painter().rect_filled(card, 8.0, overlay(0.2));
                if new {
                    ui.painter().rect_stroke(card, 8.0, Stroke::new(1.0_f32, t.accent));
                }
                // "NEW" within a day, else how long ago, in a 22 px tag.
                let (tag, tag_bg, tag_fg, font) = if new {
                    (crate::i18n::tr("NEW").to_string(), t.accent, Color32::WHITE, bold_font(12.0))
                } else {
                    (super::relative_time((v.created_ms() - now_ms) / 1000), t.bg_secondary, t.text_normal, FontId::proportional(12.0))
                };
                let tg = ui.fonts(|f| f.layout_no_wrap(tag, font, tag_fg));
                let tag_rect = Rect::from_min_size(pos2(card.left() + 16.0, card.top() + 16.0), vec2(tg.size().x + 12.0, 22.0));
                ui.painter().rect_filled(tag_rect, 8.0, tag_bg);
                ui.painter().galley(pos2(tag_rect.left() + 6.0, tag_rect.center().y - tg.size().y / 2.0), tg, tag_fg);
                ui.painter().galley(pos2(card.left() + 16.0, tag_rect.bottom() + 8.0), line, t.text_normal);
                // Its details and appeal are on discord.com.
                if cr.clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab("https://discord.com/channels/@me"));
                }
                y = card.bottom();
            }
            if shown < list.len() {
                // "See 3 more", on a strip under the last card.
                let more = (list.len() - shown).min(PAGE);
                y += 8.0;
                ui.painter().hline(left..=left + w, y, Stroke::new(1.0_f32, t.border_subtle));
                let text = crate::i18n::trf("See {nextPageSize} more", &[("nextPageSize", &more)]);
                let g = ui.fonts(|f| f.layout_no_wrap(text, FontId::proportional(13.0), Color32::WHITE));
                let strip = Rect::from_center_size(pos2(left + w / 2.0, y + 8.0 + (g.size().y + 16.0) / 2.0 - 8.0), vec2(g.size().x + 128.0, g.size().y + 16.0));
                let sr = ui.interact(strip, open_id.with("more"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                ui.painter().rect_filled(strip, egui::Rounding { nw: 0.0, ne: 0.0, sw: 8.0, se: 8.0 }, overlay(if sr.hovered() { 0.16 } else { 0.12 }));
                ui.painter().galley(pos2(strip.center().x - g.size().x / 2.0, strip.center().y - g.size().y / 2.0), g, Color32::WHITE);
                if sr.clicked() {
                    ui.data_mut(|d| d.insert_temp(shown_id, shown + more));
                }
                y = strip.bottom();
            }
            if list.is_empty() {
                y = self.no_violations(ui, t, group, left, w, y);
            }
            bottom = y + 8.0;
        }
        let rect = Rect::from_min_max(pos2(left, top), pos2(left + w, bottom));
        ui.painter().set(bg, Shape::rect_filled(rect, 8.0, t.bg_primary));
        ui.allocate_rect(rect, Sense::hover());
        ui.add_space(8.0);
    }

    /// An open group with nothing in it: for active ones Discord's trophy
    /// under its stars; for expired ones a line. Where it ends.
    fn no_violations(&self, ui: &Ui, t: &Theme, group: Group, left: f32, w: f32, y: f32) -> f32 {
        let cx = left + w / 2.0;
        let mut y = y + 12.0;
        if group == Group::Active {
            // A 66 px well with the 42 px trophy (4 px down), the stars
            // over it from 18 px to its left.
            let well = Rect::from_min_size(pos2(cx - 33.0, y), vec2(66.0, 66.0));
            ui.painter().rect_filled(well, 36.0, t.bg_secondary);
            svg(ui, "standing-trophy", TROPHY, t.text_normal, Rect::from_min_size(pos2(well.left() + 12.0, well.top() + 14.0), vec2(42.0, 42.0)));
            egui::Image::new(egui::ImageSource::Bytes { uri: "bytes://standing-stars.svg".into(), bytes: STARS.into() }).paint_at(ui, Rect::from_min_size(pos2(well.left() - 18.0, well.top()), vec2(104.0, 80.0)));
            y = well.bottom() + 16.0;
            let g = ui.painter().text(pos2(cx, y), egui::Align2::CENTER_TOP, crate::i18n::tr("Your account doesn't have any active violations."), bold_font(16.0), t.text_normal);
            y = g.bottom() + 8.0;
            let g = ui.painter().text(pos2(cx, y), egui::Align2::CENTER_TOP, crate::i18n::tr("If you break Discord's rules, we'll let you know about it here."), FontId::proportional(12.0), t.text_normal);
            y = g.bottom();
        } else {
            let g = ui.painter().text(pos2(cx, y), egui::Align2::CENTER_TOP, crate::i18n::tr("Your account doesn't have any expired violations."), FontId::proportional(12.0), t.text_normal);
            y = g.bottom();
        }
        y + 12.0
    }
}

/// The demo's standing: all good, or with `RUSTCORD_DEV_STANDING=<state>`
/// (200 … 500) that standing with some violations to look at.
fn demo_report(state: u64) -> Value {
    if state < 200 {
        return serde_json::json!({ "account_standing": { "state": 100 }, "classifications": [], "guild_classifications": [] });
    }
    // Snowflakes of a few hours, a few weeks and a year ago.
    let now = chrono::Utc::now();
    let flake = |ago: chrono::Duration| ((((now - ago).timestamp_millis() - 1_420_070_400_000) as u64) << 22).to_string();
    let until = |d: chrono::Duration| (now + d).to_rfc3339();
    serde_json::json!({
        "account_standing": { "state": state },
        "classifications": [
            { "id": flake(chrono::Duration::hours(3)), "description": "Spam", "max_expiration_time": until(chrono::Duration::days(90)) },
            { "id": flake(chrono::Duration::days(20)), "description": "Harassment", "max_expiration_time": until(chrono::Duration::days(70)) },
            { "id": flake(chrono::Duration::days(400)), "description": "Spam", "max_expiration_time": until(-chrono::Duration::days(300)) },
        ],
        "guild_classifications": [
            { "id": flake(chrono::Duration::days(40)), "description": "Violent Extremism", "max_expiration_time": until(chrono::Duration::days(50)), "guild_metadata": { "name": "Rustacean Station", "member_type": 1 } },
            { "id": flake(chrono::Duration::days(60)), "description": "Spam", "max_expiration_time": until(chrono::Duration::days(30)), "guild_metadata": { "name": "Ferris Fan Club", "member_type": 2 } },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standings_and_groups() {
        assert_eq!(Standing::of(100), Standing::AllGood);
        assert_eq!(Standing::of(300), Standing::VeryLimited);
        assert_eq!(Standing::of(500), Standing::Suspended);
        let now = chrono::Utc::now();
        let r = Report::parse(&demo_report(400), now);
        assert_eq!(r.standing, Standing::AtRisk);
        assert_eq!((r.active.len(), r.expired.len()), (4, 1));
        // Newest first, the servers' among yours.
        assert!(r.active.windows(2).all(|p| p[0].created_ms() >= p[1].created_ms()));
        assert_eq!(r.active[0].description, "Spam");
        assert_eq!(r.active[2].guild, Some(("Rustacean Station".into(), true)));
    }
}
