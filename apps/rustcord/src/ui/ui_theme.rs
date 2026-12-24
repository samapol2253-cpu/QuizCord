//! Whole-UI themes (Settings → Appearance → UI Themes): how RustCord's
//! interface is shaped and how it moves, on top of its colour theme.
//!
//! Classic is Discord's own look and the default. macOS turns the server
//! list into a Dock that magnifies under the pointer (see `dock.rs`), gives
//! buttons, rows and fields rounder corners (not the chat), and makes the
//! window see-through where the system can blur what is behind it (see
//! `backdrop.rs`), as see-through as its card's cog sets.

use std::sync::atomic::{AtomicU8, Ordering};

use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui};

use crate::style::{icon, icon_font, Theme};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiTheme {
    #[default]
    Classic,
    MacOs,
}

impl UiTheme {
    /// In the order Settings shows them.
    pub const ALL: [UiTheme; 2] = [UiTheme::Classic, UiTheme::MacOs];

    /// The name saved in prefs.json.
    fn key(self) -> &'static str {
        match self {
            UiTheme::Classic => "classic",
            UiTheme::MacOs => "macos",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "macos" => UiTheme::MacOs,
            _ => UiTheme::Classic,
        }
    }

    /// Its name in Settings ("macOS" is a name and stays as it is).
    pub fn name(self) -> String {
        match self {
            UiTheme::Classic => crate::i18n::tr("Classic").to_string(),
            UiTheme::MacOs => "macOS".to_string(),
        }
    }

    fn description(self) -> &'static str {
        match self {
            UiTheme::Classic => "Discord's own look.",
            UiTheme::MacOs => "A see-through window, pill-shaped controls and a server list that magnifies like the Dock.",
        }
    }

    /// The server list magnifies under the pointer like macOS's Dock.
    pub fn dock(self) -> bool {
        self == UiTheme::MacOs
    }

    /// Buttons, list rows and fields are rounder (the chat excepted).
    pub fn pills(self) -> bool {
        self == UiTheme::MacOs
    }

    /// The window is see-through where the system can blur what's behind it.
    pub fn see_through(self) -> bool {
        self == UiTheme::MacOs
    }
}

impl serde::Serialize for UiTheme {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.key())
    }
}

impl<'de> serde::Deserialize<'de> for UiTheme {
    /// A theme this version doesn't know (saved by a newer RustCord) reads as
    /// Classic instead of making the whole prefs file unreadable.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Ok(v.as_str().map(UiTheme::from_key).unwrap_or_default())
    }
}

/// The theme in use, for drawing code that has no preferences at hand.
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn current() -> UiTheme {
    match CURRENT.load(Ordering::Relaxed) {
        1 => UiTheme::MacOs,
        _ => UiTheme::Classic,
    }
}

pub fn set_current(theme: UiTheme) {
    CURRENT.store(theme as u8, Ordering::Relaxed);
}

/// The corners of a control with `short` as its short side under a pill
/// theme: a third of it (a 32 px row gets 11 px), never less round than it
/// was (`was`), at most a full pill.
fn soft_corner(short: f32, was: f32) -> f32 {
    (short / 3.0).max(was).min(short / 2.0)
}

/// The short side up to which a rounded box counts as a control (a button,
/// a list row, a field, a tab, a chip, a one-line tooltip).
const PILL_MAX: f32 = 44.0;

/// Where the pill pass leaves the shapes alone this frame: (layer, area).
fn kept_id() -> egui::Id {
    egui::Id::new("ui_theme_kept")
}

/// Keeps what `ui` draws on its layer within its clip rect as it is under
/// a pill theme: the chat (messages and message box) keeps Discord's
/// corners, only the rest of RustCord gets rounder.
pub fn keep_as_is(ui: &Ui) {
    if current().pills() {
        let area = (ui.layer_id(), ui.clip_rect());
        ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<(egui::LayerId, Rect)>>(kept_id()).push(area));
    }
}

/// Under a pill theme every control drawn this frame gets rounder: one pass
/// over the frame's shapes just before they are drawn, rather than the
/// theme in each of the few hundred places that round a corner. Left as
/// they are: the chat (`keep_as_is`), pictures, boxes with square corners
/// or only some corners rounded (they join something), small squares
/// (checkboxes) and anything bigger than a control (cards, dialogs, embeds).
pub fn round_into_pills(ctx: &egui::Context) {
    let kept: Vec<(egui::LayerId, Rect)> = ctx.data_mut(|d| d.remove_temp(kept_id())).unwrap_or_default();
    let mut layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    if !layers.contains(&egui::LayerId::background()) {
        layers.push(egui::LayerId::background());
    }
    ctx.graphics_mut(|g| {
        for layer in layers {
            let keep: Vec<Rect> = kept.iter().filter(|(l, _)| *l == layer).map(|(_, r)| *r).collect();
            let list = g.entry(layer);
            for i in 0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |s| pill(&mut s.shape, s.clip_rect, &keep));
            }
        }
    });
}

fn pill(shape: &mut egui::Shape, clip: Rect, keep: &[Rect]) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| pill(s, clip, keep)),
        egui::Shape::Rect(r) => {
            let c = r.rounding;
            if r.fill_texture_id != egui::TextureId::default() || c.nw <= 0.0 || c.nw != c.ne || c.nw != c.sw || c.nw != c.se {
                return;
            }
            let (short, long) = (r.rect.width().min(r.rect.height()), r.rect.width().max(r.rect.height()));
            if short > PILL_MAX || (long < 26.0 && long - short < 4.0) {
                return;
            }
            // In the chat when what shows of it lies there.
            let seen = r.rect.intersect(clip);
            if keep.iter().any(|k| k.contains_rect(seen)) {
                return;
            }
            r.rounding = egui::Rounding::same(soft_corner(short, c.nw));
        }
        _ => {}
    }
}

/// The macOS theme's transparency out of the box, in percent.
pub const TRANSPARENCY: f32 = 50.0;

/// What the UI Themes picker did this frame.
#[derive(Default)]
pub struct Picked {
    /// The card clicked.
    pub theme: Option<UiTheme>,
    /// The transparency slider moved (show it now) / was let go (save it).
    pub transparency_moved: bool,
    pub transparency_done: bool,
    /// "Stay see-through when unfocused" was flipped.
    pub unfocused_changed: bool,
}

/// The see-through theme's own settings, under its card's cog.
pub struct GlassSettings<'a> {
    /// How see-through, in percent.
    pub transparency: &'a mut f32,
    /// See-through while another window is active too.
    pub unfocused: &'a mut bool,
    /// This system can't show it.
    pub unavailable: bool,
}

/// Settings → Appearance → UI Themes: a card per theme with a picture of
/// RustCord in it, its name and what it changes. The see-through theme's
/// card has a cog for how see-through it is and whether it stays so while
/// another window is active (`glass`).
pub fn picker(ui: &mut Ui, t: &Theme, selected: UiTheme, mut glass: GlassSettings) -> Picked {
    const GAP: f32 = 16.0;
    // Three to a row, like the colour swatches leave room for more themes.
    let card_w = ((ui.available_width() - 2.0 * GAP) / 3.0).floor().max(120.0);
    let preview_h = (card_w * 0.66).round();
    let mut out = Picked::default();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for theme in UiTheme::ALL {
            let (resp, cog) = card(ui, t, theme, theme == selected, vec2(card_w, preview_h));
            if resp.clicked() && theme != selected {
                out.theme = Some(theme);
            }
            if let Some(cog) = cog {
                glass_popover(ui, t, &cog, &mut glass, &mut out);
            }
        }
    });
    out
}

/// One theme's card: the picture, then its name and description, centred.
/// Also returns its cog, on a see-through theme.
fn card(ui: &mut Ui, t: &Theme, theme: UiTheme, selected: bool, preview: egui::Vec2) -> (egui::Response, Option<egui::Response>) {
    let name = theme.name();
    let desc = crate::i18n::tr(theme.description());
    let name_galley = ui.painter().layout(name, crate::style::medium(16.0), t.header_primary, preview.x);
    let desc_galley = ui.painter().layout(desc.to_string(), egui::FontId::proportional(12.0), t.text_muted, preview.x - 8.0);
    let height = preview.y + 10.0 + name_galley.size().y + 2.0 + desc_galley.size().y;
    let (rect, resp) = ui.allocate_exact_size(vec2(preview.x, height), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return (resp, None);
    }
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
    let frame = Rect::from_min_size(rect.min, preview);
    let window = frame.shrink(8.0);
    // (Its own click target, on top of the card's.)
    let cog = theme.see_through().then(|| {
        let at = Rect::from_center_size(pos2(window.right() - 16.0, window.top() + 16.0), vec2(26.0, 26.0));
        ui.interact(at, resp.id.with("cog"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(crate::i18n::tr("Settings"))
    });
    let p = ui.painter();
    // The card, as the Default Themes swatches draw theirs: a hairline that
    // lightens on hover, the theme's accent with a check when picked.
    p.rect_filled(frame, 8.0, t.bg_secondary_alt);
    paint_picture(ui, theme, window);
    // Hovered: the picture brightens a touch.
    if hover > 0.0 && !selected {
        p.rect_filled(window, 6.0, Color32::from_white_alpha((10.0 * hover) as u8));
    }
    let stroke = if selected {
        Stroke::new(2.0_f32, t.accent)
    } else {
        Stroke::new(1.0_f32, crate::style::overlay(0.24).lerp_to_gamma(t.interactive_hover, hover))
    };
    p.rect_stroke(frame, 8.0, stroke);
    if selected {
        let c = frame.right_top() + vec2(-2.0, 2.0);
        p.circle_filled(c, 10.0, t.accent);
        p.text(c, Align2::CENTER_CENTER, icon::CHECK, icon_font(11.0), Color32::WHITE);
    }
    if let Some(cog) = &cog {
        let open = ui.memory(|m| m.is_popup_open(popover_id(cog)));
        let c = cog.rect.center();
        p.circle_filled(c, 13.0, Color32::from_black_alpha(if cog.hovered() || open { 210 } else { 150 }));
        p.text(c, Align2::CENTER_CENTER, icon::SETTINGS, icon_font(15.0), Color32::WHITE);
    }
    let name_at = pos2(rect.center().x - name_galley.size().x / 2.0, frame.bottom() + 10.0);
    let desc_at = pos2(rect.center().x - desc_galley.size().x / 2.0, name_at.y + name_galley.size().y + 2.0);
    p.galley(name_at, name_galley, t.header_primary);
    p.galley(desc_at, desc_galley, t.text_muted);
    (resp, cog)
}

/// The size of the theme pictures, in pixels (a 1300 × 800 window).
const PICTURE: egui::Vec2 = vec2(640.0, 394.0);

/// The theme's picture: RustCord with a blank account (`RUSTCORD_DEMO_BLANK`)
/// in the Dark theme, a 1300 × 800 window captured and scaled down; the
/// see-through one over a wallpaper (`RUSTCORD_DEV_WALLPAPER`), as a
/// capture never shows the system's blur. A card of another shape crops it
/// on the right or at the bottom, never the server list.
fn paint_picture(ui: &Ui, theme: UiTheme, window: Rect) {
    let (uri, bytes): (&str, &'static [u8]) = match theme {
        UiTheme::Classic => ("bytes://ui-theme-classic.webp", include_bytes!("../../assets/ui-themes/classic.webp")),
        UiTheme::MacOs => ("bytes://ui-theme-macos.webp", include_bytes!("../../assets/ui-themes/macos.webp")),
    };
    let (picture, shown) = (PICTURE.x / PICTURE.y, window.width() / window.height().max(1.0));
    let uv = if shown < picture { vec2(shown / picture, 1.0) } else { vec2(1.0, picture / shown) };
    egui::Image::new(egui::ImageSource::Bytes { uri: uri.into(), bytes: egui::load::Bytes::Static(bytes) })
        .uv(Rect::from_min_size(egui::Pos2::ZERO, uv))
        .rounding(6.0)
        .paint_at(ui, window);
}

fn popover_id(cog: &egui::Response) -> egui::Id {
    cog.id.with("transparency")
}

/// Under the cog: how see-through the window is, on Discord's slider, and
/// whether it stays see-through while another window is active. Closes on a
/// click elsewhere or Esc.
fn glass_popover(ui: &Ui, t: &Theme, cog: &egui::Response, glass: &mut GlassSettings, out: &mut Picked) {
    let id = popover_id(cog);
    if cog.clicked() {
        // (An egui popup, so the Settings window lets it stay on top.)
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    if !ui.memory(|m| m.is_popup_open(id)) {
        return;
    }
    const WIDTH: f32 = 280.0;
    let at = pos2(cog.rect.right() + 8.0 - WIDTH, cog.rect.bottom() + 8.0);
    let area = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ui.ctx(), |ui| {
        egui::Frame::none()
            .fill(t.bg_floating)
            .rounding(8.0)
            .stroke(Stroke::new(1.0_f32, t.border_subtle))
            .shadow(egui::epaint::Shadow { offset: vec2(0.0, 6.0), blur: 20.0, spread: 0.0, color: Color32::from_black_alpha(100) })
            .inner_margin(egui::Margin { left: 8.0, right: 8.0, top: 4.0, bottom: 12.0 })
            .show(ui, |ui| {
                ui.set_width(WIDTH - 16.0);
                let (moved, done) = super::voice_menu::slider_row(ui, t, id.with("slider"), "Transparency", glass.transparency, 100.0);
                out.transparency_moved |= moved;
                out.transparency_done |= done;
                let note = |ui: &mut Ui, text: &str| {
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(egui::RichText::new(crate::i18n::tr(text)).size(12.0).color(t.text_muted)).wrap());
                    });
                };
                note(ui, "How much of what is behind QuizCord shows through its window.");
                ui.add_space(14.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(8.0);
                    let text_w = ui.available_width() - 40.0 - 16.0;
                    ui.vertical(|ui| {
                        ui.set_width(text_w);
                        let label = egui::RichText::new(crate::i18n::tr("Stay see-through when unfocused")).font(crate::style::medium(14.0)).color(t.text_normal);
                        ui.add(egui::Label::new(label).wrap());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.add_space(8.0);
                        out.unfocused_changed |= super::settings::switch(ui, t, glass.unfocused).changed();
                    });
                });
                ui.add_space(4.0);
                note(ui, "When off, QuizCord turns solid while you use another window, like Windows' own see-through windows.");
                if glass.unavailable {
                    ui.add_space(6.0);
                    note(ui, "The see-through window needs Windows 11 22H2 or later, so here the panels stay opaque.");
                }
            });
    });
    let pressed_elsewhere = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p) && !cog.rect.contains(p)));
    if pressed_elsewhere || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ui.memory_mut(|m| m.close_popup());
    }
}

/// Dev aid (`RUSTCORD_DEV_WALLPAPER=1`): a soft wallpaper of four colours
/// behind the see-through window, which a window capture then shows (the
/// system's blur never reaches one). For the UI Themes picture.
pub fn dev_wallpaper(ctx: &egui::Context) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| crate::diagnostics::dev_var_os("RUSTCORD_DEV_WALLPAPER").is_some()) {
        return;
    }
    let r = ctx.screen_rect();
    let corners = [
        Color32::from_rgb(58, 92, 196),
        Color32::from_rgb(132, 74, 178),
        Color32::from_rgb(214, 112, 96),
        Color32::from_rgb(92, 64, 150),
    ];
    let mut mesh = egui::Mesh::default();
    for (i, q) in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()].into_iter().enumerate() {
        mesh.colored_vertex(q, corners[i]);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    ctx.layer_painter(egui::LayerId::background()).add(egui::Shape::mesh(mesh));
}
