//! Server Settings → Server Tag: the tag's letters, badge and badge colours,
//! with Discord's preview beside them. Sizes, colours and strings are
//! Discord web's (read 2026-11-22); the form loads from and saves to
//! `/guilds/{id}/profile`.

use super::*;
use crate::i18n::{tr, trf};
use crate::style::{bold_font, medium, rgb, rgba};
use crate::ui::tag_badges::{self, DEFAULT_BADGES, PACKS, PRESETS};
use crate::ui::SizedOffScreen;
use eframe::egui::{text::LayoutJob, Galley, Painter, Pos2};

/// The info box's blue.
const INFO: Color32 = Color32::from_rgb(136, 184, 247);
const TILE: f32 = 64.0;
const GAP: f32 = 8.0;
const GRID_W: f32 = 5.0 * TILE + 4.0 * GAP;
const SIDE_W: f32 = 288.0;
/// Discord's help article about Server Tags.
const LEARN_MORE: &str = "https://support.discord.com/hc/en-us/articles/31444248479639";

const LOCK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#fff" fill-rule="evenodd" d="M6 9h1V6a5 5 0 0 1 10 0v3h1a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3v-8a3 3 0 0 1 3-3Zm9-3v3H9V6a3 3 0 1 1 6 0Zm-1 8a2 2 0 0 1-1 1.73V18a1 1 0 1 1-2 0v-2.27A2 2 0 1 1 14 14Z" clip-rule="evenodd"/></svg>"##;
const REFRESH_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#fff" d="M21 2a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-6a1 1 0 1 1 0-2h3.93A8 8 0 0 0 6.97 5.78a1 1 0 0 1-1.26-1.56A9.98 9.98 0 0 1 20 6V3a1 1 0 0 1 1-1ZM3 22a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1h6a1 1 0 1 1 0 2H5.07a8 8 0 0 0 11.96 2.22 1 1 0 1 1 1.26 1.56A9.99 9.99 0 0 1 4 18v3a1 1 0 0 1-1 1Z"/></svg>"##;
const DROPPER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#fff" d="m15.93 3.04-1.82 1.83-.58-.58a2.74 2.74 0 0 0-3.87 0l-.78.78a.69.69 0 0 0 0 .97l9.08 9.08c.27.27.7.27.97 0l.78-.78a2.74 2.74 0 0 0 0-3.87l-.58-.58 1.83-1.82a3.55 3.55 0 0 0-5.03-5.03ZM9.58 9.85a.91.91 0 0 1 1.29 0l3.28 3.28c.35.36.35.94 0 1.3l-4.42 4.4a4.57 4.57 0 0 1-2.47 1.28 1.5 1.5 0 0 0-1 .75 2.28 2.28 0 1 1-3.12-3.12c.37-.22.68-.58.75-1 .16-.93.6-1.8 1.28-2.47l4.4-4.42Z"/></svg>"##;

/// The form: what `GET /guilds/{id}/profile` says about the tag.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct TagDraft {
    /// The switch: off = no tag (`tag: null`).
    pub enabled: bool,
    pub tag: String,
    /// None: never chosen (Discord shows its first badge).
    pub badge: Option<u8>,
    pub primary: Option<u32>,
    pub secondary: Option<u32>,
}

impl TagDraft {
    pub fn from_value(v: &Value) -> Self {
        let tag = v["tag"].as_str();
        let color = |k: &str| v[k].as_str().and_then(tag_badges::parse_color);
        Self {
            enabled: tag.is_some(),
            tag: tag.unwrap_or_default().to_string(),
            badge: v["badge"].as_u64().map(|b| b as u8),
            primary: color("badge_color_primary"),
            secondary: color("badge_color_secondary"),
        }
    }

    /// The `PATCH /guilds/{id}/profile` body: Discord sends all four each
    /// time, `null`s included.
    pub fn body(&self) -> Value {
        let color = |c: Option<u32>| c.map_or(Value::Null, |c| json!(format!("#{c:06x}")));
        json!({
            "tag": if self.enabled { json!(self.tag) } else { Value::Null },
            "badge": self.badge,
            "badge_color_primary": color(self.primary),
            "badge_color_secondary": color(self.secondary),
        })
    }

    fn kind(&self) -> u8 {
        self.badge.unwrap_or(DEFAULT_BADGES[0])
    }

    /// The letters as saved (None: no tag).
    fn letters(&self) -> Option<&str> {
        self.enabled.then_some(self.tag.as_str())
    }
}

/// What the page remembers that isn't the form.
#[derive(Clone, Default)]
pub(super) struct TagUi {
    /// "Show all badges": the locked packs are listed.
    pub all_badges: bool,
    /// The custom-colour pop-out is open.
    pub colors_open: bool,
    /// The name box took the keyboard once (Discord focuses it on opening).
    focused: bool,
    hex: [String; 2],
    /// The pop-out's hue / saturation / value per colour (a grey keeps its hue).
    hsv: [[f32; 3]; 2],
}

/// Unlocked and locked badges of a server: (kind, pack name).
fn badge_lists(guild: &discord::model::Guild) -> (Vec<u8>, Vec<(u8, &'static str)>) {
    let mut unlocked = DEFAULT_BADGES.to_vec();
    let mut locked = Vec::new();
    for (feature, name, kinds) in PACKS {
        if super::super::guild_pages::has_feature(guild, feature) {
            unlocked.extend(kinds);
        } else {
            locked.extend(kinds.iter().map(|k| (*k, name)));
        }
    }
    (unlocked, locked)
}

fn fade(c: Color32, a: f32) -> Color32 {
    if a >= 0.999 {
        c
    } else {
        c.gamma_multiply(a.clamp(0.0, 1.0))
    }
}

fn modc(a: f32) -> Color32 {
    rgba(151, 151, 159, (a * 255.0).round() as u8)
}

fn border_strong() -> Color32 {
    rgba(143, 143, 153, 112)
}

fn text_w(p: &Painter, text: &str, font: FontId) -> f32 {
    p.layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x
}

/// Text in parts (each its own colour), wrapped at `width`, `line` px rows.
fn wrapped(ui: &Ui, parts: &[(&str, Color32)], font: FontId, line: f32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    for (text, color) in parts {
        job.append(text, 0.0, TextFormat { font_id: font.clone(), color: *color, line_height: Some(line), ..Default::default() });
    }
    job.wrap.max_width = width;
    ui.fonts(|f| f.layout_job(job))
}

/// A wrapped text's height at `line` px a row (egui rounds its rows to
/// whole pixels; the layout under it keeps Discord's numbers).
fn rows_h(galley: &Galley, line: f32) -> f32 {
    galley.rows.len() as f32 * line
}

/// Where part `section` of a galley painted at `at` sits, row by row.
fn part_rects(galley: &Galley, at: Pos2, section: u32) -> Vec<Rect> {
    galley
        .rows
        .iter()
        .filter_map(|row| {
            let mut xs = row.glyphs.iter().filter(|g| g.section_index == section).map(|g| (g.pos.x, g.pos.x + g.size().x));
            let first = xs.next()?;
            let (l, r) = xs.fold(first, |a, b| (a.0.min(b.0), a.1.max(b.1)));
            Some(Rect::from_min_max(pos2(at.x + l, at.y + row.rect.top()), pos2(at.x + r, at.y + row.rect.bottom())))
        })
        .collect()
}

/// A link inside wrapped text: pointer, underline on hover, click.
fn text_link(ui: &Ui, rects: &[Rect], id: egui::Id, color: Color32) -> bool {
    let mut clicked = false;
    let mut hovered = false;
    for (i, r) in rects.iter().enumerate() {
        let resp = ui.interact(*r, id.with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        hovered |= resp.hovered();
        clicked |= resp.clicked();
    }
    if hovered {
        for r in rects {
            ui.painter().hline(r.x_range(), r.bottom() - 1.5, Stroke::new(1.0_f32, color));
        }
    }
    clicked
}

fn svg(ui: &Ui, uri: &'static str, src: &'static str, rect: Rect, color: Color32) {
    egui::Image::from_bytes(uri, src.as_bytes()).fit_to_exact_size(rect.size()).tint(color).paint_at(ui, rect);
}

/// A chevron in an 18px box (Discord's ChevronSmall icons).
fn chevron(p: &Painter, c: Pos2, up: bool, color: Color32) {
    let s = if up { -1.0 } else { 1.0 };
    let stroke = Stroke::new(1.6_f32, color);
    let tip = c + vec2(0.0, 2.4 * s);
    p.line_segment([c + vec2(-4.6, -2.4 * s), tip], stroke);
    p.line_segment([tip, c + vec2(4.6, -2.4 * s)], stroke);
}

/// One square of a picker grid. Returns its response (clickable when `live`).
#[allow(clippy::too_many_arguments)]
fn tile(ui: &Ui, p: &Painter, t: &Theme, rect: Rect, id: egui::Id, selected: bool, live: bool, form_on: bool) -> Response {
    let resp = ui.interact(rect, id, if live { Sense::click() } else { Sense::hover() });
    p.rect_filled(rect, 4.0, modc(0.08));
    let border = if selected {
        if form_on {
            t.accent_light()
        } else {
            border_strong()
        }
    } else if live && resp.hovered() {
        border_strong()
    } else {
        t.border_subtle
    };
    p.rect_stroke(rect.shrink(0.5), 4.0, Stroke::new(1.0_f32, border));
    if live {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn grid_cell(origin: Pos2, i: usize) -> Rect {
    let (col, row) = ((i % 5) as f32, (i / 5) as f32);
    Rect::from_min_size(origin + vec2(col * (TILE + GAP), row * (TILE + GAP)), vec2(TILE, TILE))
}

fn grid_height(n: usize) -> f32 {
    let rows = n.div_ceil(5) as f32;
    if rows == 0.0 {
        0.0
    } else {
        rows * TILE + (rows - 1.0) * GAP
    }
}

/// The tag as it shows next to a name: badge and letters on a grey chip.
/// Returns its width.
fn chip(p: &Painter, t: &Theme, at: Pos2, tag: &str, kind: u8, primary: Option<u32>, secondary: Option<u32>) -> f32 {
    let font = bold_font(12.0);
    let w = 20.0 + text_w(p, tag, font.clone()) + 4.0;
    let r = Rect::from_min_size(at, vec2(w, 16.0));
    p.rect_filled(r, 4.0, modc(0.2));
    tag_badges::paint(p, Rect::from_min_size(at + vec2(4.0, 2.0), vec2(12.0, 12.0)), kind, primary, secondary, 1.0);
    p.text(pos2(at.x + 20.0, r.center().y), Align2::LEFT_CENTER, tag, font, t.text_normal);
    w
}

/// Discord's blue info box around `text`. Returns where it is.
fn info_box(p: &Painter, t: &Theme, at: Pos2, width: f32, text: &Arc<Galley>) -> Rect {
    let h = rows_h(text, 16.0).max(24.0) + 18.0;
    let r = Rect::from_min_size(at, vec2(width, h));
    p.rect_filled(r, 4.0, rgba(13, 64, 140, 20));
    p.rect_stroke(r.shrink(0.5), 4.0, Stroke::new(1.0_f32, INFO));
    let c = pos2(r.left() + 21.0, r.center().y);
    p.circle_filled(c, 11.0, INFO);
    let ink = t.bg_primary;
    p.circle_filled(c + vec2(0.3, -4.7), 1.3, ink);
    p.line_segment([c + vec2(0.0, -1.2), c + vec2(-0.7, 4.4)], Stroke::new(2.0_f32, ink));
    p.galley(pos2(r.left() + 43.0, r.top() + 9.0), text.clone(), t.text_normal);
    r
}

/// A saturation / brightness square and a hue bar, 150 wide. `hsv` is the
/// picker's own memory of `color`. True when the colour changed.
fn color_square(ui: &mut Ui, hsv: &mut [f32; 3], color: &mut Color32) -> bool {
    use egui::ecolor::Hsva;
    let of = |h: &[f32; 3]| Color32::from(Hsva::new(h[0], h[1], h[2], 1.0));
    if of(hsv) != *color {
        let c = Hsva::from_srgb([color.r(), color.g(), color.b()]);
        // Greys and black have no hue of their own: keep the bar where it was.
        *hsv = [if c.s > 0.0 && c.v > 0.0 { c.h } else { hsv[0] }, c.s, c.v];
    }
    let mut changed = false;
    let (sq, resp) = ui.allocate_exact_size(vec2(150.0, 110.0), Sense::click_and_drag());
    if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()) {
        hsv[1] = ((pos.x - sq.left()) / sq.width()).clamp(0.0, 1.0);
        hsv[2] = 1.0 - ((pos.y - sq.top()) / sq.height()).clamp(0.0, 1.0);
        changed = true;
    }
    const N: u32 = 12;
    let mut mesh = egui::Mesh::default();
    for yi in 0..=N {
        for xi in 0..=N {
            let (sx, vy) = (xi as f32 / N as f32, yi as f32 / N as f32);
            mesh.colored_vertex(pos2(sq.left() + sx * sq.width(), sq.top() + vy * sq.height()), of(&[hsv[0], sx, 1.0 - vy]));
        }
    }
    for yi in 0..N {
        for xi in 0..N {
            let i = yi * (N + 1) + xi;
            mesh.add_triangle(i, i + 1, i + N + 1);
            mesh.add_triangle(i + 1, i + N + 1, i + N + 2);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let knob = pos2(sq.left() + hsv[1] * sq.width(), sq.top() + (1.0 - hsv[2]) * sq.height());
    ui.painter().circle(knob, 6.0, of(hsv), Stroke::new(2.0_f32, Color32::WHITE));
    ui.painter().circle_stroke(knob, 7.5, Stroke::new(1.0_f32, Color32::from_black_alpha(90)));

    let (bar, resp) = ui.allocate_exact_size(vec2(150.0, 12.0), Sense::click_and_drag());
    if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()) {
        hsv[0] = ((pos.x - bar.left()) / bar.width()).clamp(0.0, 0.999);
        changed = true;
    }
    let strip = bar.shrink2(vec2(0.0, 2.0));
    let mut mesh = egui::Mesh::default();
    const H: u32 = 24;
    for i in 0..=H {
        let f = i as f32 / H as f32;
        let c = of(&[f.min(0.999), 1.0, 1.0]);
        mesh.colored_vertex(pos2(strip.left() + f * strip.width(), strip.top()), c);
        mesh.colored_vertex(pos2(strip.left() + f * strip.width(), strip.bottom()), c);
    }
    for i in 0..H {
        mesh.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
        mesh.add_triangle(2 * i + 1, 2 * i + 2, 2 * i + 3);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let hk = pos2(bar.left() + hsv[0] * bar.width(), bar.center().y);
    ui.painter().circle(hk, 6.0, of(&[hsv[0], 1.0, 1.0]), Stroke::new(2.0_f32, Color32::WHITE));
    if changed {
        *color = of(hsv);
    }
    changed
}

impl RustCord {
    pub(super) fn ss_tag(&self, ui: &mut Ui, t: &Theme, st: &mut Ss, acts: &mut Vec<Act>, g: Id) {
        let origin = ui.cursor().min;
        let col_w = ui.available_width();
        let p = ui.painter().clone();
        p.text(pos2(origin.x, origin.y + 12.0), Align2::LEFT_CENTER, tr("Server Tag"), bold_font(20.0), t.header_primary);
        let Some(gs) = self.store.guilds.get(&g) else { return };
        // Without the Server Tag perk Discord shows the page with an
        // "Unlock with Boosting" prompt in place of the editor.
        if !super::super::guild_pages::has_feature(&gs.guild, "GUILD_TAGS") {
            ui.add_space(48.0);
            ui.add(egui::Label::new(RichText::new(tr("Create a tag that your server members can display next to their name! Anyone outside your server can view your Server Profile through the Server Tag and, if applications are enabled, they can apply to join.")).font(medium(14.0)).color(t.header_secondary)).wrap());
            ui.add_space(16.0);
            ui.label(RichText::new(tr("Server Tags are a Boost perk.")).font(medium(14.0)).color(t.text_normal));
            ui.add_space(10.0);
            if super::btn(ui, t, super::Btn::Primary, tr("Unlock with Boosting"), true).clicked() {
                acts.push(Act::BadgePacks);
            }
            return;
        }
        if st.tag.is_none() {
            ui.add_space(48.0);
            self.ss_loaded(ui, t, &tag_profile(g), &format!("/guilds/{g}/profile"), acts);
            return;
        }
        // 1 = public, 3 = public with applications: a tag can lead to the profile.
        let profile_visible = self.api_result(&tag_profile(g)).and_then(|r| r.as_ref().ok()).map_or(true, |v| matches!(v["visibility"].as_u64(), Some(1 | 3)));
        let me = self.store.me.as_ref();
        let wearing = me.and_then(|m| m.primary_guild.as_ref().or(m.clan.as_ref())).is_some_and(|pg| pg.identity_guild_id == Some(g) && pg.identity_enabled == Some(true));
        let my_name = me.map(|u| self.store.members.get(&(g, u.id)).and_then(|m| m.nick.clone()).unwrap_or_else(|| u.display_name().to_string())).unwrap_or_default();
        let (unlocked, locked) = badge_lists(&gs.guild);
        let adopting = self.api_busy("set_server_tag");

        let Ss { tag, tag_ui, .. } = st;
        let Some(edit) = tag.as_mut() else { return };
        let saved = edit.orig.clone();
        let d = &mut edit.cur;

        let subtle = t.header_secondary;
        let left_w = (col_w - SIDE_W - 40.0).clamp(200.0, GRID_W);
        let x0 = origin.x;
        let side_x = x0 + left_w + 40.0;
        let top = origin.y + 48.0;
        let mut y = top;

        // ---- what a Server Tag is ------------------------------------------------
        let intro = wrapped(
            ui,
            &[
                (tr("Create a tag that your server members can display next to their name! Anyone outside your server can view your "), subtle),
                (tr("Server Profile"), t.text_link),
                (tr(" through the Server Tag and, if applications are enabled, they can "), subtle),
                (tr("apply to join"), t.text_link),
                (".", subtle),
            ],
            medium(14.0),
            18.0,
            left_w,
        );
        p.galley(pos2(x0, y), intro.clone(), subtle);
        if text_link(ui, &part_rects(&intro, pos2(x0, y), 1), egui::Id::new("ss_tag_profile_link"), t.text_link) {
            acts.push(Act::Goto(Page::Overview));
        }
        if text_link(ui, &part_rects(&intro, pos2(x0, y), 3), egui::Id::new("ss_tag_access_link"), t.text_link) {
            acts.push(Act::Goto(Page::Access));
        }
        y += rows_h(&intro, 18.0);
        if !profile_visible {
            y += 16.0;
            let warn = wrapped(
                ui,
                &[(tr("Your Server Profile is private. Users will not be able to see it from a Server Tag. "), t.text_normal), (tr("Edit Setting"), t.text_link)],
                medium(12.0),
                16.0,
                left_w - 52.0,
            );
            let r = info_box(&p, t, pos2(x0, y), left_w, &warn);
            if text_link(ui, &part_rects(&warn, pos2(r.left() + 43.0, r.top() + 9.0), 1), egui::Id::new("ss_tag_visibility_link"), t.text_link) {
                acts.push(Act::Note(tr("QuizCord can't change a Server Profile's visibility yet.")));
            }
            y += r.height();
        }
        y += 24.0;

        // ---- Enable Server Tag ----------------------------------------------------
        let row = Rect::from_min_size(pos2(x0, y), vec2(left_w, 48.0));
        p.rect_filled(row, 4.0, t.bg_secondary);
        p.text(pos2(row.left() + 16.0, row.center().y), Align2::LEFT_CENTER, tr("Enable Server Tag"), bold_font(16.0), t.header_primary);
        let sw = Rect::from_min_size(pos2(row.right() - 16.0 - 48.0, row.top() + 12.0), vec2(48.0, 24.0));
        let sw_resp = ui.interact(sw, egui::Id::new("ss_tag_enable"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        if sw_resp.clicked() {
            if d.enabled {
                // Discord drops the letters with the tag.
                d.enabled = false;
                d.tag.clear();
                tag_ui.colors_open = false;
            } else {
                d.enabled = true;
                d.badge = Some(d.kind());
            }
        }
        let how_on = ui.ctx().animate_bool(sw_resp.id, d.enabled);
        let track = if d.enabled { t.accent } else { t.interactive_muted };
        p.rect_filled(sw, 12.0, track);
        p.rect_stroke(sw.shrink(0.5), 12.0, Stroke::new(1.0_f32, modc(0.12)));
        let knob = pos2(egui::lerp((sw.left() + 12.0)..=(sw.right() - 12.0), how_on), sw.center().y);
        p.circle_filled(knob, 8.0, Color32::WHITE);
        super::super::switch_mark(ui, knob, d.enabled, track);
        y += 48.0 + 40.0;

        // ---- the form (dim and inert while the tag is off) --------------------------
        let on = d.enabled;
        let alpha = if on { 1.0 } else { 0.3 };
        let mut fp = p.clone();
        if !on {
            fp.set_opacity(alpha);
        }
        let kind = d.kind();
        let two_colors = tag_badges::badge(kind).is_some_and(|b| b.colors >= 2);

        // Choose Name
        fp.text(pos2(x0, y + 10.0), Align2::LEFT_CENTER, tr("Choose Name"), medium(16.0), t.header_primary);
        y += 28.0;
        let name_box = Rect::from_min_size(pos2(x0, y), vec2(166.0, 70.0));
        fp.rect_filled(name_box, 4.0, t.bg_tertiary);
        tag_badges::paint(&fp, Rect::from_min_size(name_box.min + vec2(17.0, 13.0), vec2(40.0, 40.0)), kind, d.primary, d.secondary, 1.0);
        let input_rect = Rect::from_min_size(name_box.min + vec2(65.0, 13.0), vec2(84.0, 44.0));
        let name_resp = ui.put(
            input_rect,
            TextEdit::singleline(&mut d.tag)
                .id(egui::Id::new("ss_tag_name"))
                .frame(false)
                .margin(Margin::ZERO)
                .char_limit(4)
                .desired_width(84.0)
                .font(FontId::proportional(24.0))
                .text_color(fade(t.text_normal, alpha))
                .hint_text(RichText::new("WUMP").font(FontId::proportional(24.0)).color(fade(t.text_muted, alpha * 0.6)))
                .interactive(on),
        );
        if on && !tag_ui.focused {
            tag_ui.focused = true;
            name_resp.request_focus();
        }
        let box_hover = on && ui.rect_contains_pointer(name_box);
        let box_border = if on && name_resp.has_focus() {
            t.accent_light()
        } else if box_hover {
            border_strong()
        } else {
            t.border_subtle
        };
        fp.rect_stroke(name_box.shrink(0.5), 4.0, Stroke::new(1.0_f32, box_border));
        let hint = wrapped(ui, &[(tr("You may use max. 4 characters, alphabet and numbers."), t.text_muted)], medium(12.0), 16.0, (left_w - 178.0).max(60.0));
        fp.galley(pos2(name_box.right() + 12.0, name_box.center().y - rows_h(&hint, 16.0) / 2.0), hint, t.text_muted);
        y += 70.0;
        let letters_now = if on { d.tag.as_str() } else { "" };
        if saved.letters() != Some(letters_now) {
            y += 12.0;
            let note = wrapped(
                ui,
                &[
                    (tr("Updating your Server Tag will require all your members to manually reapply the tag to their profile. We do this to prevent abuse. "), t.text_normal),
                    (tr("Learn more"), t.text_link),
                ],
                medium(12.0),
                16.0,
                left_w - 52.0,
            );
            let r = info_box(&fp, t, pos2(x0, y), left_w, &note);
            if on && text_link(ui, &part_rects(&note, pos2(r.left() + 43.0, r.top() + 9.0), 1), egui::Id::new("ss_tag_learn_more"), t.text_link) {
                acts.push(Act::OpenUrl(LEARN_MORE));
            }
            y += r.height();
        }
        y += 40.0;

        // Choose Badge
        fp.text(pos2(x0, y + 10.0), Align2::LEFT_CENTER, tr("Choose Badge"), medium(16.0), t.header_primary);
        y += 24.0;
        let desc = wrapped(ui, &[(tr("Changing just the badge won’t remove the Server Tag from members."), subtle)], FontId::proportional(14.0), 18.0, left_w);
        let desc_h = rows_h(&desc, 18.0);
        fp.galley(pos2(x0, y), desc, subtle);
        y += desc_h + 8.0;
        let grid = pos2(x0, y);
        for (i, k) in unlocked.iter().enumerate() {
            let r = grid_cell(grid, i);
            let resp = tile(ui, &fp, t, r, egui::Id::new(("ss_tag_badge", *k)), *k == kind, on, on);
            tag_badges::paint(&fp, Rect::from_center_size(r.center(), vec2(32.0, 32.0)), *k, None, None, 1.0);
            if resp.clicked() {
                d.badge = Some(*k);
            }
        }
        y += grid_height(unlocked.len());
        if !locked.is_empty() && !tag_ui.all_badges {
            // A faded row of what's locked, and "Show all badges" over it.
            y += 8.0;
            let rowp = pos2(x0, y);
            for (i, (k, _)) in locked.iter().take(5).enumerate() {
                let r = grid_cell(rowp, i);
                tile(ui, &fp, t, r, egui::Id::new(("ss_tag_locked_preview", *k)), false, false, on);
                tag_badges::paint(&fp, Rect::from_center_size(r.center(), vec2(32.0, 32.0)), *k, None, None, 0.08);
            }
            // Discord: transparent at 10% to the page colour at 90% of a 96px
            // band whose lower 64px show.
            let band = Rect::from_min_size(rowp, vec2(GRID_W, TILE));
            let bg = t.bg_primary;
            let mut mesh = egui::Mesh::default();
            let stops = [(0.0, 0.29), (54.4, 1.0), (TILE + 1.0, 1.0)];
            for (dy, a) in stops {
                let c = fade(bg, a * alpha);
                mesh.colored_vertex(pos2(band.left(), band.top() + dy), c);
                mesh.colored_vertex(pos2(band.right(), band.top() + dy), c);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(1, 2, 3);
            mesh.add_triangle(2, 3, 4);
            mesh.add_triangle(3, 4, 5);
            p.add(egui::Shape::mesh(mesh));
            let label = tr("Show all badges");
            let w = text_w(&fp, label, bold_font(14.0));
            let lx = band.center().x - (w + 4.0 + 18.0) / 2.0;
            let line = Rect::from_min_size(pos2(lx, band.top() + 22.0), vec2(w + 22.0, 18.0));
            fp.text(line.left_center(), Align2::LEFT_CENTER, label, bold_font(14.0), subtle);
            chevron(&fp, pos2(line.right() - 9.0, line.center().y), false, subtle);
            if on && ui.interact(band, egui::Id::new("ss_tag_show_all"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                tag_ui.all_badges = true;
            }
            y += TILE;
        } else if !locked.is_empty() {
            y += 8.0;
            let lgrid = pos2(x0, y);
            for (i, (k, pack)) in locked.iter().enumerate() {
                let r = grid_cell(lgrid, i);
                let resp = tile(ui, &fp, t, r, egui::Id::new(("ss_tag_locked", *k)), false, on, on);
                let hot = on && resp.hovered();
                tag_badges::paint(&fp, Rect::from_center_size(r.center(), vec2(32.0, 32.0)), *k, None, None, if hot { 0.08 } else { 0.2 });
                if hot {
                    svg(ui, "bytes://ss-tag-lock.svg", LOCK_SVG, Rect::from_center_size(r.center(), vec2(24.0, 24.0)), subtle);
                }
                if resp.on_hover_text(trf("Unlock with the ‘{pack}’", &[("pack", &tr(pack))])).clicked() {
                    acts.push(Act::BadgePacks);
                }
            }
            y += grid_height(locked.len()) + 8.0;
            // "Stand out with exclusive badges" [Unlock with Boosting]
            let up = Rect::from_min_size(pos2(x0, y), vec2(GRID_W, 62.0));
            fp.rect_stroke(up.shrink(0.5), 8.0, Stroke::new(1.0_f32, t.border_subtle));
            let pitch = wrapped(ui, &[(tr("Stand out with exclusive badges"), t.text_normal)], FontId::proportional(14.0), 18.0, 150.5);
            fp.galley(pos2(up.left() + 13.0, up.center().y - rows_h(&pitch, 18.0) / 2.0), pitch, t.text_normal);
            let b = Rect::from_min_size(pos2(up.right() - 13.0 - 171.5, up.center().y - 16.0), vec2(171.5, 32.0));
            let b_resp = ui.interact(b, egui::Id::new("ss_tag_unlock"), if on { Sense::click() } else { Sense::hover() });
            fp.rect_filled(b, 8.0, if on && b_resp.hovered() { Color32::from_gray(225) } else { Color32::WHITE });
            fp.text(pos2(b.left() + 20.0, b.center().y), Align2::CENTER_CENTER, icon::BOOST, icon_font(16.0), Color32::BLACK);
            fp.text(pos2(b.left() + 32.0, b.center().y), Align2::LEFT_CENTER, tr("Unlock with Boosting"), medium(14.0), Color32::BLACK);
            if on && b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                acts.push(Act::BadgePacks);
            }
            y += 62.0 + 8.0;
            let label = tr("Hide locked badges");
            let w = text_w(&fp, label, bold_font(14.0));
            let line = Rect::from_min_size(pos2(x0 + (GRID_W - (w + 22.0)) / 2.0, y), vec2(w + 22.0, 18.0));
            fp.text(line.left_center(), Align2::LEFT_CENTER, label, bold_font(14.0), subtle);
            chevron(&fp, pos2(line.right() - 9.0, line.center().y), true, subtle);
            if on && ui.interact(line.expand(4.0), egui::Id::new("ss_tag_hide_locked"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                tag_ui.all_badges = false;
            }
            y += 18.0;
        }
        y += 40.0;

        // Choose Colour
        fp.text(pos2(x0, y + 10.0), Align2::LEFT_CENTER, tr("Choose Colour"), medium(16.0), t.header_primary);
        y += 28.0;
        let cgrid = pos2(x0, y);
        let unset = d.primary.is_none() && d.secondary.is_none();
        for (i, (pc, sc)) in PRESETS.iter().enumerate() {
            let r = grid_cell(cgrid, i);
            let selected = d.primary == Some(*pc) && d.secondary == Some(*sc);
            let resp = tile(ui, &fp, t, r, egui::Id::new(("ss_tag_color", i)), selected, on, on);
            tag_badges::paint(&fp, Rect::from_center_size(r.center(), vec2(32.0, 32.0)), kind, Some(*pc), Some(*sc), 1.0);
            if resp.clicked() {
                d.primary = Some(*pc);
                d.secondary = Some(*sc);
            }
        }
        {
            let r = grid_cell(cgrid, PRESETS.len());
            let resp = tile(ui, &fp, t, r, egui::Id::new("ss_tag_color_default"), unset, on, on);
            tag_badges::paint(&fp, Rect::from_center_size(r.center(), vec2(32.0, 32.0)), kind, None, None, 1.0);
            svg(ui, "bytes://ss-tag-refresh.svg", REFRESH_SVG, Rect::from_min_size(r.right_bottom() - vec2(18.0, 18.0), vec2(12.0, 12.0)), fade(t.text_normal, alpha));
            if resp.on_hover_text(tr("Reset to default colours")).clicked() {
                d.primary = None;
                d.secondary = None;
            }
        }
        let custom = grid_cell(cgrid, PRESETS.len() + 1);
        {
            let is_custom = !unset && !PRESETS.iter().any(|(pc, sc)| d.primary == Some(*pc) && d.secondary == Some(*sc));
            let resp = tile(ui, &fp, t, custom, egui::Id::new("ss_tag_color_custom"), is_custom, on, on);
            svg(ui, "bytes://ss-tag-dropper.svg", DROPPER_SVG, Rect::from_center_size(custom.center(), vec2(20.0, 20.0)), fade(subtle, alpha));
            if resp.clicked() {
                tag_ui.colors_open = !tag_ui.colors_open;
                tag_ui.hex = [String::new(), String::new()];
            }
        }
        y += grid_height(PRESETS.len() + 2) + 40.0;

        // ---- the preview beside the form --------------------------------------------
        let shown_tag = if d.tag.is_empty() { "WUMP" } else { d.tag.as_str() };
        let card = Rect::from_min_size(pos2(side_x, top), vec2(SIDE_W, crate::ui::tag_adopt::PREVIEW_H));
        // Covers what the form's grids put underneath it on a narrow window.
        ui.interact(card, egui::Id::new("ss_tag_preview_card"), Sense::hover());
        crate::ui::tag_adopt::chat_preview(ui, &p, t, card, |rp, at| {
            chip(rp, t, at, shown_tag, kind, d.primary, d.secondary);
        });
        let mut side_bottom = card.bottom();

        // "This is how people will see you" / "Would you like to adopt it?"
        if on && saved.letters().is_some() {
            let line = if wearing {
                tr("You're currently using this Server Tag. This is how people will see you.")
            } else {
                tr("You don't have this Server Tag on your own profile yet. Would you like to adopt it?")
            };
            let text = wrapped(ui, &[(line, t.text_muted)], medium(12.0), 16.0, SIDE_W - 32.0);
            let text_h = rows_h(&text, 16.0);
            let h = 16.0 + text_h + 12.0 + 1.0 + 12.0 + 40.0 + 12.0 + 40.0 + 16.0;
            let own = Rect::from_min_size(pos2(side_x, card.bottom() + 16.0), vec2(SIDE_W, h));
            ui.interact(own, egui::Id::new("ss_tag_adopt_card"), Sense::hover());
            p.rect_filled(own, 4.0, t.bg_tertiary);
            p.galley(own.min + vec2(16.0, 16.0), text, t.text_muted);
            let rule = own.top() + 16.0 + text_h + 12.0;
            p.rect_filled(Rect::from_min_size(pos2(own.left(), rule), vec2(SIDE_W, 1.0)), 0.0, t.bg_primary);
            let at = pos2(own.left() + 16.0, rule + 13.0);
            let av = Rect::from_min_size(at, vec2(40.0, 40.0));
            if let Some(me) = me {
                super::super::paint_avatar(ui, av, Some(me.avatar_or_default(80)), &my_name);
                if let Some(frame) = super::super::decoration_uri(me, false) {
                    egui::Image::new(frame).paint_at(ui, av.expand(4.0));
                }
            }
            let tx = at.x + 52.0;
            let nr = p.text(pos2(tx, at.y + 10.0), Align2::LEFT_CENTER, &my_name, bold_font(16.0), t.text_normal);
            chip(&p, t, pos2(nr.right() + 4.0, at.y + 2.0), &saved.tag, saved.kind(), saved.primary, saved.secondary);
            p.text(pos2(tx, at.y + 30.0), Align2::LEFT_CENTER, tr("wow, this looks so cool"), medium(16.0), t.text_normal);
            let b = Rect::from_min_size(pos2(own.left() + 16.0, at.y + 52.0), vec2(SIDE_W - 32.0, 40.0));
            let can = !wearing && !adopting;
            let b_resp = ui.interact(b, egui::Id::new("ss_tag_adopt"), if can { Sense::click() } else { Sense::hover() });
            let fill = if can && b_resp.hovered() { darken(t.accent, 0.85) } else { t.accent };
            let ba = if can { 1.0 } else { 0.5 };
            p.rect_filled(b, 8.0, fade(fill, ba));
            p.rect_stroke(b.shrink(0.5), 8.0, Stroke::new(1.0_f32, fade(crate::style::rgba(255, 255, 255, 20), ba)));
            p.text(b.center(), Align2::CENTER_CENTER, tr("Adopt Tag"), medium(16.0), fade(Color32::WHITE, ba));
            if can && b_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                acts.push(Act::AdoptTag);
            }
            side_bottom = own.bottom();
        }

        // ---- Custom Colours ------------------------------------------------------------
        if tag_ui.colors_open && on {
            let ctx = ui.ctx().clone();
            let mut close = false;
            let area = egui::Area::new(egui::Id::new("ss_tag_colors"))
                .order(Order::Foreground)
                .pivot(Align2::CENTER_BOTTOM)
                .fixed_pos(custom.center_top() - vec2(0.0, 8.0))
                .constrain(true)
                .sized_off_screen(&ctx)
                .show(&ctx, |ui| {
                    Frame::none().fill(t.surface_high).stroke(Stroke::new(1.0_f32, border_strong())).rounding(8.0).inner_margin(Margin::same(12.0)).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(16.0, 8.0);
                        ui.label(RichText::new(tr("Custom Colours")).font(medium(14.0)).color(t.text_normal));
                        ui.horizontal_top(|ui| {
                            let n = if two_colors { 2 } else { 1 };
                            for i in 0..n {
                                let slot = if i == 0 { &mut d.primary } else { &mut d.secondary };
                                let value = slot.unwrap_or(if i == 0 { PRESETS[0].0 } else { PRESETS[0].1 });
                                let mut c = rgb(value);
                                ui.vertical(|ui| {
                                    ui.set_width(150.0);
                                    let (sw, _) = ui.allocate_exact_size(vec2(150.0, 50.0), Sense::hover());
                                    ui.painter().rect_filled(sw, 3.0, c);
                                    ui.vertical_centered(|ui| ui.label(RichText::new(if i == 0 { tr("Primary") } else { tr("Accent") }).font(medium(12.0)).color(t.text_normal)));
                                    let mut changed = color_square(ui, &mut tag_ui.hsv[i], &mut c);
                                    // "#rrggbb", typed.
                                    let hex_id = egui::Id::new(("ss_tag_hex", i));
                                    let editing = ui.memory(|m| m.has_focus(hex_id));
                                    if !editing {
                                        tag_ui.hex[i] = format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
                                    }
                                    let resp = Frame::none()
                                        .fill(t.bg_tertiary)
                                        .stroke(Stroke::new(1.0_f32, t.border_subtle))
                                        .rounding(8.0)
                                        .inner_margin(Margin::symmetric(10.0, 6.0))
                                        .show(ui, |ui| {
                                            ui.add(
                                                TextEdit::singleline(&mut tag_ui.hex[i])
                                                    .id(hex_id)
                                                    .frame(false)
                                                    .char_limit(7)
                                                    .desired_width(128.0)
                                                    .font(FontId::proportional(14.0))
                                                    .text_color(t.text_normal),
                                            )
                                        })
                                        .inner;
                                    if resp.changed() {
                                        if let Some(v) = tag_badges::parse_color(&tag_ui.hex[i]) {
                                            c = rgb(v);
                                            changed = true;
                                        }
                                    }
                                    if changed {
                                        *slot = Some(((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32);
                                    }
                                });
                            }
                        });
                    });
                });
            ctx.move_to_top(area.response.layer_id);
            if ctx.input(|i| i.pointer.any_pressed()) {
                let at = ctx.input(|i| i.pointer.interact_pos());
                if at.is_some_and(|pos| !area.response.rect.contains(pos) && !custom.contains(pos)) {
                    close = true;
                }
            }
            if close {
                tag_ui.colors_open = false;
            }
        }

        ui.allocate_rect(Rect::from_min_max(origin, pos2(origin.x + col_w, y.max(side_bottom + 40.0))), Sense::hover());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_reads_the_profile_and_writes_discords_body() {
        let v = json!({ "id": "1", "tag": "SOL", "badge": 6, "badge_color_primary": "#0077ff", "badge_color_secondary": "#bd95ff", "badge_hash": "d3", "visibility": 1 });
        let mut d = TagDraft::from_value(&v);
        assert_eq!(d, TagDraft { enabled: true, tag: "SOL".into(), badge: Some(6), primary: Some(0x0077ff), secondary: Some(0xbd95ff) });
        // What Discord web sent for the same edit (captured 2026-11-22).
        d.tag.push('X');
        assert_eq!(d.body(), json!({ "tag": "SOLX", "badge": 6, "badge_color_primary": "#0077ff", "badge_color_secondary": "#bd95ff" }));
    }

    #[test]
    fn a_server_without_a_tag_saves_nulls() {
        let d = TagDraft::from_value(&json!({ "id": "1", "tag": null, "badge": null }));
        assert!(!d.enabled && d.badge.is_none());
        assert_eq!(d.kind(), 6);
        assert_eq!(d.body(), json!({ "tag": null, "badge": null, "badge_color_primary": null, "badge_color_secondary": null }));
        assert_eq!(d.letters(), None);
    }

    #[test]
    fn packs_a_server_lacks_are_locked() {
        let mut g = discord::model::Guild::default();
        g.features = Some(vec!["GUILD_TAGS".into(), "GUILD_TAGS_BADGE_PACK_FLEX".into()]);
        let (unlocked, locked) = badge_lists(&g);
        assert_eq!(unlocked, [6, 0, 7, 8, 1, 2, 4, 5, 9, 3, 26, 27, 28, 29, 30]);
        assert_eq!(locked.len(), 15);
        assert_eq!(locked[0], (21, "Pet Badge Pack"));
        assert_eq!(locked[14], (40, "Creepy Crawlies Badge Pack"));
        assert_eq!(grid_height(15), 208.0);
        assert_eq!(grid_height(0), 0.0);
    }
}
