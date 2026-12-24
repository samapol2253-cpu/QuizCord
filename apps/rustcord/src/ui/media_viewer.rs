//! Discord's media viewer (web, read 2026-12-14): the picture over a dark
//! scrim; the author and time at the top left; Zoom, Forward, Save, Open in
//! Browser and More at the top right beside Close; Previous / Next and a
//! strip of thumbnails when the message has more than one picture.
//!
//! Discord draws it in its Midnight colours whatever the app's theme, and
//! so does RustCord.

use super::guild_menu::{draw_menu_at, item, Row};
use crate::app::RustCord;
use crate::features::MediaView;
use crate::style::{icon, Theme};
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Key, Order, Pos2, Rect, Rounding, Sense, Stroke, Ui};

/// Discord's Midnight `--background-surface-highest`, `--interactive-text-*`,
/// `--text-muted`, `--border-muted` and `--background-mod-muted / -subtle`.
const SURFACE: Color32 = Color32::from_rgb(23, 24, 27);
const ICON: Color32 = Color32::from_rgb(150, 151, 158);
const ICON_HOVER: Color32 = Color32::from_rgb(220, 220, 223);
const TIME: Color32 = Color32::from_rgb(129, 130, 138);

fn border() -> Color32 {
    Color32::from_rgba_unmultiplied(151, 151, 159, 41)
}

fn hover_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(151, 151, 159, 20)
}

fn press_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(151, 151, 159, 31)
}

/// How much bigger "Zoom In" (or a click on the picture) shows it: Discord's 2.5×.
const ZOOM: f32 = 2.5;

/// The attachment ID in a Discord CDN link
/// (`…/attachments/{channel}/{attachment}/{file}`).
fn attachment_id(link: &str) -> Option<u64> {
    let rest = link.split_once("/attachments/")?.1;
    let mut parts = rest.split('/');
    parts.next()?.parse::<u64>().ok()?;
    parts.next()?.parse().ok()
}

#[test]
fn attachment_ids_come_from_the_link() {
    assert_eq!(attachment_id("https://cdn.discordapp.com/attachments/12/34/cat.png?ex=1"), Some(34));
    assert_eq!(attachment_id("https://media.discordapp.net/attachments/12/34/cat.png"), Some(34));
    assert_eq!(attachment_id("https://example.com/cat.png"), None);
}

/// "View Details" › Size: Discord hands its file-size formatter kilobytes
/// where it expects megabytes, so the viewer counts whole megabytes, rounded
/// up ("1 MB" for a 5 KB picture), and gigabytes from 1000 MB.
fn details_size(bytes: u64) -> String {
    let mb = bytes.div_ceil(1_000_000);
    if mb < 1000 {
        crate::i18n::trf("{n} MB", &[("n", &mb)])
    } else {
        crate::i18n::trf("{n} GB", &[("n", &((mb as f64 / 1000.0).round() as u64))])
    }
}

#[test]
fn details_sizes_read_like_discord() {
    assert_eq!(details_size(4_635), "1 MB");
    assert_eq!(details_size(1_500_000), "2 MB");
    assert_eq!(details_size(15_000_000), "15 MB");
    assert_eq!(details_size(2_400_000_000), "2 GB");
}

/// What the More menu picked.
#[derive(Clone, Copy)]
enum MoreAct {
    CopyImage,
    CopyLink,
    /// A "View Details" row: copies its value (0 file name, 1 size, 2 alt text).
    CopyDetail(u8),
    CopyId,
}

/// The toolbar's buttons, left to right.
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Zoom,
    Forward,
    Save,
    Open,
    More,
}

/// Where the More menu is open: its top left and the pass it opened on.
type MoreMenu = (Pos2, u64);

thread_local! {
    /// The menu's colours (Midnight), made once.
    static MIDNIGHT: Theme = Theme::preset("onyx");
}

/// A 40 px round-cornered button (Close, Previous, Next): the surface, a
/// 1 px border inside it, and the 20 px icon brightening on hover.
fn round_button(ui: &Ui, rect: Rect, id: egui::Id, glyph: &str, tip: &str) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    super::a11y(&resp, egui::WidgetType::Button, crate::i18n::tr(tip));
    let p = ui.painter();
    p.rect_filled(rect, 12.0, SURFACE);
    let inner = rect.shrink(1.0);
    if resp.is_pointer_button_down_on() {
        p.rect_filled(inner, 11.0, press_fill());
    } else if resp.hovered() {
        p.rect_filled(inner, 11.0, hover_fill());
    }
    p.rect_stroke(inner, 11.0, Stroke::new(1.0_f32, border()));
    super::paint_icon(p, Rect::from_center_size(rect.center(), vec2(20.0, 20.0)), glyph, if resp.hovered() { ICON_HOVER } else { ICON });
    resp.on_hover_text(crate::i18n::tr(tip))
}

/// One line of text cut to `width` with "…".
fn elided(ui: &Ui, text: &str, font: egui::FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.fonts(|f| f.layout_job(job))
}

impl RustCord {
    pub fn media_viewer_ui(&mut self, ctx: &egui::Context) {
        let Some(mut viewer) = self.viewer.take() else { return };
        let count = viewer.items.len();
        viewer.index = viewer.index.min(count.saturating_sub(1));
        let v: MediaView = viewer.current().clone();
        let screen = ctx.screen_rect();
        // Discord's 5 × 3 grid, 24 px in from the sides and 36 px from the top
        // and bottom: 40 px rows and columns round the picture, 12 px gaps.
        let grid = Rect::from_min_max(screen.min + vec2(24.0, 36.0), screen.max - vec2(24.0, 36.0));
        let room = Rect::from_min_max(grid.min + vec2(52.0, 52.0), grid.max - vec2(52.0, 52.0));
        let zoom_id = egui::Id::new("media_viewer_zoom");
        let more_id = egui::Id::new("media_viewer_more");
        let mut zoom = ctx.data(|d| d.get_temp::<(String, f32)>(zoom_id)).filter(|(link, _)| *link == v.link).map_or(0.0, |z| z.1);
        let was_zoomed = zoom > 0.0;
        let mut more: Option<MoreMenu> = ctx.data(|d| d.get_temp(more_id));
        let (esc, back, ahead) = ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
        let mut close = false;
        let mut go: Option<usize> = None;
        let mut tool: Option<Tool> = None;
        let mut more_button = Rect::NOTHING;
        // The message the pictures are from: its author and time at the top, Forward.
        let source = viewer.from.and_then(|(ch, msg)| self.store.message(ch, msg)).cloned();
        let http = v.link.starts_with("https://") || v.link.starts_with("http://");

        let uri = v
            .video
            .as_deref()
            .and_then(|clip| crate::video::current_frame(ctx, clip, super::animating()))
            .unwrap_or_else(|| super::anim(&v.image));
        let natural = match egui::Image::new(uri.clone()).load_for_size(ctx, room.size()) {
            Ok(egui::load::TexturePoll::Ready { texture }) => Some(texture.size),
            _ => v.size.map(|(w, h)| vec2(w, h)),
        };
        // Shrunk to fit, never blown up (a 256 px avatar stays 256 px).
        let fitted = natural.map(|n| n * (room.width() / n.x).min(room.height() / n.y).min(1.0));

        egui::Area::new(egui::Id::new("media_viewer")).order(Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
            let (_, scrim) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(235));

            // The picture.
            match fitted {
                Some(fitted) if was_zoomed => {
                    // Zoomed: it slides under the pointer, so every corner can be
                    // reached without dragging; the wheel zooms further.
                    let wheel = ui.input(|i| i.smooth_scroll_delta.y);
                    if wheel != 0.0 {
                        // About ×1.13 per wheel notch, however far a notch scrolls.
                        let notch = ui.ctx().options(|o| o.line_scroll_speed);
                        zoom = (zoom * (wheel / notch * 0.12).exp()).clamp(1.25, 12.0);
                    }
                    let size = fitted * zoom;
                    let at = ui.input(|i| i.pointer.hover_pos()).unwrap_or(screen.center());
                    let place = |size: f32, lo: f32, hi: f32, p: f32| {
                        if size <= hi - lo {
                            (lo + hi - size) / 2.0
                        } else {
                            lo - (size - (hi - lo)) * ((p - lo) / (hi - lo)).clamp(0.0, 1.0)
                        }
                    };
                    let min = pos2(place(size.x, screen.left(), screen.right(), at.x), place(size.y, screen.top(), screen.bottom(), at.y));
                    egui::Image::new(uri.clone()).paint_at(ui, Rect::from_min_size(min, size));
                    if scrim.clicked() {
                        zoom = 0.0;
                    }
                    scrim.on_hover_cursor(CursorIcon::ZoomOut);
                }
                Some(fitted) => {
                    let rect = Rect::from_center_size(room.center(), fitted);
                    egui::Image::new(uri.clone()).paint_at(ui, rect);
                    let picture = ui.interact(rect, egui::Id::new("media_viewer_picture"), Sense::click()).on_hover_cursor(CursorIcon::ZoomIn);
                    if picture.clicked() {
                        zoom = ZOOM;
                    }
                    close |= scrim.clicked();
                }
                None => {
                    // A stand-in picture until it arrives.
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(room.center(), vec2(320.0, 240.0))));
                    super::chat_placeholder::block(&mut child, vec2(320.0, 240.0), self.theme.text_normal, 6.0);
                    close |= scrim.clicked();
                }
            }

            // Top left: who sent it, and when (not clickable, like Discord's).
            if let Some(m) = &source {
                let avatar = Rect::from_min_size(grid.min, vec2(40.0, 40.0));
                super::paint_avatar(ui, avatar, Some(super::avatar_uri(&m.author, 80, false)), m.display_name());
                let name = elided(ui, &self.author_name(m), crate::style::medium(16.0), ICON_HOVER, 184.0);
                ui.painter().galley(pos2(avatar.right() + 12.0, grid.top() + 1.0 + (22.0 - name.size().y) / 2.0), name, ICON_HOVER);
                let time = elided(ui, &super::format_timestamp(&m.timestamp), crate::style::medium(12.0), TIME, 184.0);
                ui.painter().galley(pos2(avatar.right() + 12.0, grid.top() + 23.0 + (16.0 - time.size().y) / 2.0), time, TIME);
            }

            // Top right: the toolbar, then Close.
            let mut tools = vec![Tool::Zoom];
            let forwardable = source.as_ref().is_some_and(|m| !m.meta.deleted && !m.meta.pending && !m.meta.failed);
            if v.file.is_some() && forwardable {
                tools.push(Tool::Forward);
            }
            if v.video.is_none() {
                tools.push(Tool::Save);
            }
            if http {
                tools.push(Tool::Open);
            }
            tools.push(Tool::More);
            let n = tools.len() as f32;
            let bar = Rect::from_min_size(pos2(grid.right() - 52.0 - (n * 32.0 + (n - 1.0) * 4.0 + 8.0), grid.top()), vec2(n * 32.0 + (n - 1.0) * 4.0 + 8.0, 40.0));
            ui.painter().rect_filled(bar, 12.0, SURFACE);
            ui.painter().rect_stroke(bar.shrink(0.5), 11.5, Stroke::new(1.0_f32, border()));
            for (i, &which) in tools.iter().enumerate() {
                let rect = Rect::from_min_size(pos2(bar.left() + 4.0 + i as f32 * 36.0, bar.top() + 4.0), vec2(32.0, 32.0));
                let (glyph, tip) = match which {
                    Tool::Zoom if was_zoomed => (icon::ZOOM_OUT, "Zoom Out"),
                    Tool::Zoom => (icon::ZOOM_IN, "Zoom In"),
                    Tool::Forward => (icon::FORWARD, "Forward"),
                    Tool::Save => (icon::SAVE_MEDIA, "Save Image"),
                    Tool::Open => (icon::WINDOW_LAUNCH, "Open in Browser"),
                    Tool::More => (icon::MORE, "More"),
                };
                let resp = ui.interact(rect, egui::Id::new(("media_viewer_tool", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                super::a11y(&resp, egui::WidgetType::Button, crate::i18n::tr(tip));
                let open = which == Tool::More && more.is_some();
                if resp.is_pointer_button_down_on() || open {
                    ui.painter().rect_filled(rect, 8.0, press_fill());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 8.0, hover_fill());
                }
                let color = if resp.hovered() || open { ICON_HOVER } else { ICON };
                super::paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(16.0, 16.0)), glyph, color);
                if which == Tool::More {
                    more_button = rect;
                }
                let resp = resp.on_hover_text(crate::i18n::tr(tip));
                // (Open in Browser asks first about a link RustCord doesn't trust.)
                if which == Tool::Open {
                    if super::leaving::link_clicked(&resp, &v.link) {
                        tool = Some(Tool::Open);
                    }
                } else if resp.clicked() {
                    tool = Some(which);
                }
            }
            let close_rect = Rect::from_min_size(pos2(grid.right() - 40.0, grid.top()), vec2(40.0, 40.0));
            close |= round_button(ui, close_rect, egui::Id::new("media_viewer_close"), icon::CLOSE, "Close").clicked();

            // More than one picture: Previous / Next (going round), and the strip.
            if count > 1 {
                let y = grid.center().y - 20.0;
                if round_button(ui, Rect::from_min_size(pos2(grid.left(), y), vec2(40.0, 40.0)), egui::Id::new("media_viewer_prev"), icon::ARROW_LEFT, "Previous").clicked() {
                    go = Some((viewer.index + count - 1) % count);
                }
                if round_button(ui, Rect::from_min_size(pos2(grid.right() - 40.0, y), vec2(40.0, 40.0)), egui::Id::new("media_viewer_next"), icon::ARROW_RIGHT, "Next").clicked() {
                    go = Some((viewer.index + 1) % count);
                }
                // 40 px thumbnails 2 px apart, 8 px corners at the strip's ends.
                let width = count as f32 * 42.0 - 2.0;
                let left = (grid.center().x - width / 2.0).max(grid.left() + 52.0);
                for (i, item) in viewer.items.iter().enumerate() {
                    let rect = Rect::from_min_size(pos2(left + i as f32 * 42.0, grid.bottom() - 40.0), vec2(40.0, 40.0));
                    let rounding = Rounding {
                        nw: if i == 0 { 8.0 } else { 2.0 },
                        sw: if i == 0 { 8.0 } else { 2.0 },
                        ne: if i + 1 == count { 8.0 } else { 2.0 },
                        se: if i + 1 == count { 8.0 } else { 2.0 },
                    };
                    let resp = ui.interact(rect, egui::Id::new(("media_viewer_thumb", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                    let current = i == viewer.index;
                    let label = if current { "Item {pageNumber} of {totalPages} (current)" } else { "Item {pageNumber} of {totalPages}" };
                    super::a11y(&resp, egui::WidgetType::Button, crate::i18n::trf(label, &[("pageNumber", &(i + 1)), ("totalPages", &count)]));
                    ui.painter().rect_filled(rect, rounding, Color32::BLACK);
                    let thumb = item.file.as_ref().map_or(item.image.as_str(), |f| f.thumb.as_str());
                    super::paint_cover(ui, rect, thumb, rounding);
                    if !current {
                        ui.painter().rect_filled(rect, rounding, Color32::from_black_alpha(128));
                    }
                    if resp.clicked() {
                        go = Some(i);
                    }
                }
            }
        });

        // The keys: Escape closes the menu, then zooms out, then closes;
        // the arrows go round the pictures.
        if esc {
            if more.is_some() {
                more = None;
            } else if was_zoomed {
                zoom = 0.0;
            } else {
                close = true;
            }
        }
        if count > 1 && more.is_none() {
            if back {
                go = Some((viewer.index + count - 1) % count);
            } else if ahead {
                go = Some((viewer.index + 1) % count);
            }
        }

        match tool {
            Some(Tool::Zoom) => zoom = if was_zoomed { 0.0 } else { ZOOM },
            Some(Tool::Forward) => {
                if let (Some((ch, msg)), Some(file)) = (viewer.from, &v.file) {
                    self.start_forward_attachment(ch, msg, file.id);
                    close = true;
                }
            }
            Some(Tool::Save) => crate::media_copy::request(&v.image, crate::media_copy::Kind::Save),
            Some(Tool::Open) => ctx.open_url(egui::OpenUrl::new_tab(&v.link)),
            Some(Tool::More) => {
                more = match more {
                    Some(_) => None,
                    // 18 px under the button (kept on screen by the menu).
                    None => Some((pos2(more_button.left(), more_button.bottom() + 18.0), ctx.cumulative_pass_nr())),
                };
            }
            None => {}
        }

        // The More menu: Copy Image, Copy Media Link, View Details › and,
        // with Developer Mode, Copy Attachment ID.
        if let Some((at, opened)) = more {
            let file = v.file.as_ref();
            let mut rows: Vec<Row<MoreAct>> = Vec::new();
            if v.video.is_none() {
                rows.push(item(Some(icon::COPY), "Copy Image", MoreAct::CopyImage));
            }
            if http {
                rows.push(item(Some(icon::LINK), "Copy Media Link", MoreAct::CopyLink));
            }
            if let Some(f) = file {
                let detail = |label: &str, value: String, which: u8| Row::Item { glyph: None, label: label.into(), sub: Some(value), act: MoreAct::CopyDetail(which), danger: false, enabled: true };
                let (w, h) = v.size.unwrap_or_default();
                let size = crate::i18n::trf("{width}x{height} ({fileSize})", &[("width", &(w as u32)), ("height", &(h as u32)), ("fileSize", &details_size(f.bytes))]);
                let mut details = vec![detail("Filename", f.name.clone(), 0), detail("Size", size, 1)];
                if let Some(alt) = &f.alt {
                    details.push(detail("Description (Alt Text)", alt.clone(), 2));
                }
                rows.push(Row::Sub { glyph: None, label: "View Details".into(), sub: None, rows: details });
            }
            let id = file.map(|f| f.id.0).or_else(|| attachment_id(&v.link));
            if id.is_some() && self.developer_mode() {
                rows.push(item(Some(icon::ID), "Copy Attachment ID", MoreAct::CopyId));
            }
            let mut picked = None;
            let mut rects = vec![more_button];
            MIDNIGHT.with(|t| draw_menu_at(ctx, t, more_id.with("menu"), at, &rows, 0, &mut picked, &mut rects, Order::Tooltip));
            let outside = ctx.cumulative_pass_nr() > opened + 1
                && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rects.iter().any(|r| r.contains(p))));
            if picked.is_some() || outside {
                more = None;
            }
            match picked {
                Some(MoreAct::CopyImage) => crate::media_copy::request(&v.image, crate::media_copy::Kind::Copy),
                Some(MoreAct::CopyLink) => {
                    ctx.copy_text(v.link.clone());
                    self.toast(crate::i18n::tr("Link Copied!"), false);
                }
                Some(MoreAct::CopyDetail(which)) => {
                    let value = rows.iter().find_map(|r| match r {
                        Row::Sub { rows, .. } => rows.iter().find_map(|r| match r {
                            Row::Item { sub, act: MoreAct::CopyDetail(w), .. } if *w == which => sub.clone(),
                            _ => None,
                        }),
                        _ => None,
                    });
                    if let Some(value) = value {
                        ctx.copy_text(value);
                        self.toast(crate::i18n::tr("Copied to clipboard."), false);
                    }
                }
                Some(MoreAct::CopyId) => {
                    if let Some(id) = id {
                        ctx.copy_text(id.to_string());
                    }
                }
                None => {}
            }
        }

        if let Some(i) = go {
            viewer.index = i;
            zoom = 0.0;
            more = None;
        }
        let link = viewer.current().link.clone();
        ctx.data_mut(|d| {
            d.insert_temp(zoom_id, (link, zoom));
            match more {
                Some(m) if !close => d.insert_temp(more_id, m),
                _ => d.remove::<MoreMenu>(more_id),
            }
        });
        if !close {
            self.viewer = Some(viewer);
        }
    }
}
