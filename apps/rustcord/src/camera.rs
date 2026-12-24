//! Your camera: turning it on in a call (its picture on your own tile), the
//! settings' camera list and test, and the preview asked for before turning
//! it on ("Always preview video"). Capture, encoding and sending are the voice
//! crate's (`voice::Camera`, `VoiceHandle::set_camera`).

use crate::app::RustCord;
use crate::backend::Command;
use eframe::egui::{self, vec2, Align2, Color32, Frame, Order, RichText, Sense};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// The camera glyph (Segoe icons' "Video").
pub const CAMERA: &str = "\u{E714}";

#[derive(Default)]
pub struct CameraState {
    /// The camera being sent to the call.
    pub on: Option<Arc<voice::Camera>>,
    /// Asked to turn on; the backend is opening it.
    pub pending: bool,
    texture: Option<egui::TextureHandle>,
    seq: u64,
    /// Connected cameras, listed (on a thread) the first time something asks.
    devices: Option<Vec<voice::CameraDevice>>,
    devices_rx: Option<Receiver<Vec<voice::CameraDevice>>>,
    /// A camera open only to look at (the settings' test, the preview dialog).
    test: Option<voice::Camera>,
    test_rx: Option<Receiver<Result<voice::Camera, String>>>,
    test_texture: Option<egui::TextureHandle>,
    test_seq: u64,
    pub test_error: Option<String>,
    /// The "turn on your camera?" preview dialog is open.
    pub confirm: bool,
    /// Other people's cameras in the running call, and their pictures as textures
    /// (with the number of the frame each one shows).
    feeds: Option<Arc<voice::CameraFeeds>>,
    remote: std::collections::HashMap<u64, (Option<egui::TextureHandle>, u64)>,
    /// The camera on the call's stage (clicking a camera tile, as in Discord).
    pub focused: Option<discord::model::Id>,
    /// That camera fills the screen.
    pub fullscreen: bool,
}

impl CameraState {
    pub fn testing(&self) -> bool {
        self.test.is_some() || self.test_rx.is_some()
    }

    /// A new call: its cameras replace the last call's.
    pub fn set_feeds(&mut self, feeds: Arc<voice::CameraFeeds>, hidden: &std::collections::HashSet<u64>) {
        feeds.set_hidden(hidden.iter().copied());
        self.feeds = Some(feeds);
        self.remote.clear();
    }

    /// Cameras hidden on this screen changed ("Disable Video"): those stop
    /// being decoded.
    pub fn set_hidden(&mut self, hidden: &std::collections::HashSet<u64>) {
        if let Some(f) = &self.feeds {
            f.set_hidden(hidden.iter().copied());
        }
        self.remote.retain(|user, _| !hidden.contains(user));
    }

    /// The call is over: its cameras' last pictures (3.5 MB apiece at 720p,
    /// and a texture each) go now, not when the next call replaces them.
    pub fn clear_call(&mut self) {
        if self.feeds.take().is_some() || !self.remote.is_empty() {
            self.remote.clear();
        }
    }

    /// `user`'s camera picture, while their camera is on and a picture has arrived.
    pub fn remote_texture(&mut self, ctx: &egui::Context, user: u64) -> Option<egui::TextureHandle> {
        let Some(frame) = self.feeds.as_ref().and_then(|f| f.latest(user)) else {
            self.remote.remove(&user);
            return None;
        };
        let slot = self.remote.entry(user).or_insert((None, u64::MAX));
        if slot.1 != frame.seq {
            slot.1 = frame.seq;
            crate::golive::upload(ctx, &mut slot.0, &format!("camera-{user}"), &frame);
        }
        slot.0.clone()
    }
}

impl RustCord {
    /// The camera button: on ↔ off (through the preview dialog when
    /// "Always preview video" is on).
    pub fn toggle_camera(&mut self) {
        if self.camera.on.is_some() || self.camera.pending {
            self.stop_camera();
        } else if self.voice_ui.prefs.always_preview_video {
            self.camera.confirm = true;
            self.start_camera_test();
        } else {
            self.start_camera();
        }
    }

    pub fn start_camera(&mut self) {
        if !self.voice.as_ref().is_some_and(|v| v.connected) {
            return;
        }
        // One program reads a camera at a time: the test lets go first.
        self.stop_camera_test();
        self.camera.pending = true;
        self.backend.send(Command::Camera(Some(self.voice_ui.prefs.camera_device.clone().unwrap_or_default())));
    }

    pub fn stop_camera(&mut self) {
        self.camera.on = None;
        self.camera.pending = false;
        self.camera.texture = None;
        self.backend.send(Command::Camera(None));
    }

    /// The backend's answer: the camera is on (its handle), off, or failed.
    pub fn on_camera(&mut self, result: Result<Option<Arc<voice::Camera>>, String>) {
        let wanted = std::mem::take(&mut self.camera.pending);
        match result {
            Ok(Some(camera)) if wanted => {
                log::info!("camera: on");
                self.camera.on = Some(camera);
                self.camera.seq = 0;
            }
            // Turned off again while it was opening.
            Ok(Some(_)) => self.backend.send(Command::Camera(None)),
            Ok(None) => {
                if self.camera.on.take().is_some() {
                    log::info!("camera: off");
                }
                self.camera.texture = None;
            }
            Err(e) => {
                log::warn!("camera: {e}");
                self.camera.on = None;
                self.camera.texture = None;
                self.toast(crate::i18n::trf("Couldn't turn on your camera: {e}", &[("e", &e)]), true);
            }
        }
    }

    /// Your camera's picture while it's on (for your tile in the call).
    pub fn camera_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let camera = self.camera.on.as_ref()?;
        if let Some(f) = camera.preview().filter(|f| f.seq != self.camera.seq) {
            self.camera.seq = f.seq;
            crate::golive::upload(ctx, &mut self.camera.texture, "camera-self", &f);
        }
        self.camera.texture.clone()
    }

    /// Connected cameras (empty until the first listing arrives).
    pub fn camera_devices(&mut self, ctx: &egui::Context) -> Vec<voice::CameraDevice> {
        if let Some(list) = self.camera.devices_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.camera.devices = Some(list);
            self.camera.devices_rx = None;
        }
        if self.camera.devices.is_none() && self.camera.devices_rx.is_none() {
            self.refresh_camera_devices(ctx);
        }
        self.camera.devices.clone().unwrap_or_default()
    }

    pub fn refresh_camera_devices(&mut self, ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(voice::cameras());
            ctx.request_repaint();
        });
        self.camera.devices_rx = Some(rx);
    }

    /// Forget the camera list, so it is listed again when next shown (cameras on macOS
    /// were turned on or off).
    pub fn forget_camera_devices(&mut self) {
        self.camera.devices = None;
        self.camera.devices_rx = None;
    }

    pub fn camera_listing(&self) -> bool {
        self.camera.devices.is_none()
    }

    /// Open the chosen camera just to look at it.
    pub fn start_camera_test(&mut self) {
        if self.camera.testing() || self.camera.on.is_some() {
            return;
        }
        self.camera.test_error = None;
        let device = self.voice_ui.prefs.camera_device.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let wake = ctx.clone();
            let opened = device
                .or_else(|| voice::cameras().into_iter().next().map(|c| c.id))
                .ok_or_else(|| crate::i18n::tr("No camera is connected").to_string())
                .and_then(|id| voice::Camera::open(&id, move || wake.request_repaint()));
            let _ = tx.send(opened);
            ctx.request_repaint();
        });
        self.camera.test_rx = Some(rx);
    }

    pub fn stop_camera_test(&mut self) {
        self.camera.test = None;
        self.camera.test_rx = None;
        self.camera.test_texture = None;
        self.camera.test_seq = 0;
    }

    /// The test camera's picture (None while it opens or when it isn't running).
    pub fn camera_test_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if let Some(result) = self.camera.test_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.camera.test_rx = None;
            match result {
                Ok(camera) => self.camera.test = Some(camera),
                Err(e) => self.camera.test_error = Some(e),
            }
        }
        let camera = self.camera.test.as_ref()?;
        if let Some(f) = camera.preview().filter(|f| f.seq != self.camera.test_seq) {
            self.camera.test_seq = f.seq;
            crate::golive::upload(ctx, &mut self.camera.test_texture, "camera-test", &f);
        }
        self.camera.test_texture.clone()
    }

    /// Each frame: a test nobody is looking at lets go of the camera, and a camera that
    /// stopped by itself (unplugged, or used by another app) says why.
    pub fn camera_tick(&mut self) {
        if let Some(e) = self.camera.on.as_ref().and_then(|c| c.failure()) {
            log::warn!("camera: {e}");
            self.stop_camera();
            self.toast(crate::i18n::tr(e).to_string(), true);
        }
        if let Some(e) = self.camera.test.as_ref().and_then(|c| c.failure()) {
            log::warn!("camera test: {e}");
            self.stop_camera_test();
            self.camera.test_error = Some(crate::i18n::tr(e).to_string());
        }
        let looking = self.camera.confirm || (self.settings_open && self.settings_tab == crate::app::SettingsTab::VoiceVideo);
        if self.camera.testing() && !looking {
            self.stop_camera_test();
        }
        if self.camera.confirm && !self.voice.as_ref().is_some_and(|v| v.connected) {
            self.camera.confirm = false;
        }
    }

    /// "Always preview video": your picture, and Turn On Camera / Cancel.
    pub fn camera_confirm_ui(&mut self, ctx: &egui::Context) {
        if !self.camera.confirm {
            return;
        }
        let t = self.theme.clone();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut turn_on = false;
        close |= crate::style::backdrop(ctx, "camera_confirm_bg", Order::Foreground, 170).clicked();
        let picture = self.camera_test_texture(ctx);
        let error = self.camera.test_error.clone();
        egui::Area::new(egui::Id::new("camera_confirm")).order(Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.ctx().move_to_top(ui.layer_id());
            Frame::none().fill(t.bg_primary).rounding(12.0).stroke(egui::Stroke::new(1.0_f32, t.border_subtle)).inner_margin(24.0).show(ui, |ui| {
                ui.set_width(440.0);
                ui.label(RichText::new(crate::i18n::tr("Camera Preview")).font(crate::style::medium(20.0)).color(t.header_primary));
                ui.add_space(4.0);
                ui.label(RichText::new(crate::i18n::tr("This is what others in the call will see.")).size(14.0).color(t.text_muted));
                ui.add_space(16.0);
                let (rect, _) = ui.allocate_exact_size(vec2(440.0, 247.5), Sense::hover());
                ui.painter().rect_filled(rect, 8.0, Color32::BLACK);
                match (&picture, &error) {
                    (Some(tex), _) => {
                        let size = tex.size_vec2();
                        let fit = (rect.width() / size.x).min(rect.height() / size.y);
                        egui::Image::new((tex.id(), size * fit)).rounding(8.0).paint_at(ui, egui::Rect::from_center_size(rect.center(), size * fit));
                    }
                    (None, Some(e)) => {
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, e, egui::FontId::proportional(14.0), t.text_muted);
                    }
                    (None, None) => {
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, crate::i18n::tr("Starting your camera…"), egui::FontId::proportional(14.0), t.text_muted);
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    }
                }
                ui.add_space(20.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    turn_on = crate::ui::button::Button::primary("Turn On Camera").enabled(error.is_none()).show(ui, &t).clicked();
                    if crate::ui::button::text_button(ui, "Cancel", 14.0, t.header_primary).clicked() {
                        close = true;
                    }
                });
            });
        });
        if turn_on {
            self.camera.confirm = false;
            self.start_camera();
        } else if close {
            self.camera.confirm = false;
            self.stop_camera_test();
        }
    }

    /// `user`'s camera picture in the call: yours from your camera (unless "Show My Own
    /// Camera" is off: Discord's "Disable Video" on yourself), others' as they arrive
    /// (none for someone whose video you disabled).
    pub(crate) fn camera_picture(&mut self, ctx: &egui::Context, user: discord::model::Id) -> Option<egui::TextureHandle> {
        if Some(user) == self.store.me_id() {
            if self.voice_ui.video_disabled(user) {
                None
            } else {
                self.camera_texture(ctx)
            }
        } else if self.voice_ui.video_disabled(user) {
            self.camera.remote.remove(&user.0);
            None
        } else {
            self.camera.remote_texture(ctx, user.0)
        }
    }

    /// Clicking a camera tile, or "Focus This Person": that person on the
    /// stage, as in Discord; the same tile (or "Unfocus This Person") again
    /// goes back to the grid.
    pub fn focus_camera(&mut self, user: discord::model::Id) {
        if self.camera.focused == Some(user) {
            self.camera.focused = None;
        } else {
            self.camera.focused = Some(user);
            // A stream on the stage makes room (it plays on in its tile).
            self.golive_ui.stream_grid = true;
        }
    }

    /// The focused camera, big, above a strip of the call's tiles (like a watched
    /// stream's stage). Double-click for full screen, right-click for their menu.
    /// Someone focused without a picture (camera off, or never on) gets their
    /// tile there instead. Returns the rect left for the tiles: all of `area`
    /// with nobody focused.
    pub fn camera_stage(&mut self, ui: &mut egui::Ui, area: egui::Rect) -> egui::Rect {
        let Some(user) = self.camera.focused else { return area };
        let strip = 118.0_f32.min(area.height() * 0.24);
        let stage = egui::Rect::from_min_max(area.min, egui::pos2(area.right(), area.bottom() - strip - 12.0));
        let strip_rect = egui::Rect::from_min_max(egui::pos2(area.left(), area.bottom() - strip), area.max);
        let Some(tex) = self.camera_picture(&ui.ctx().clone(), user) else {
            if self.person_stage(ui, stage, user) {
                return strip_rect;
            }
            // They left the call.
            self.camera.focused = None;
            return area;
        };
        let resp = ui.interact(stage, egui::Id::new("camera_stage"), Sense::click());
        let p = ui.painter_at(stage);
        p.rect_filled(stage, 12.0, Color32::BLACK);
        let video = crate::golive::fit(stage, tex.size_vec2().x, tex.size_vec2().y);
        egui::Image::new((tex.id(), video.size())).rounding(8.0).paint_at(ui, video);
        // Whose camera it is, bottom-left.
        let gid = self.current_channel.and_then(|c| self.store.channels.get(&c)).and_then(|c| c.guild_id);
        let name = self
            .store
            .nick_in(gid, self.current_channel, user)
            .or_else(|| self.store.users.get(&user).or(self.store.me.as_ref().filter(|m| m.id == user)).map(|u| u.display_name().to_string()))
            .unwrap_or_default();
        let g = p.layout_no_wrap(name, crate::style::bold_font(12.5), Color32::WHITE);
        let label = egui::Rect::from_min_size(egui::pos2(stage.left() + 8.0, stage.bottom() - 30.0), vec2(g.size().x + 16.0, 22.0));
        p.rect_filled(label, 6.0, Color32::from_black_alpha(170));
        p.galley(egui::pos2(label.left() + 8.0, label.center().y - g.size().y / 2.0), g, Color32::WHITE);
        if resp.double_clicked() {
            self.toggle_camera_fullscreen();
        }
        if let (true, Some(channel)) = (resp.secondary_clicked(), self.current_channel) {
            let at = resp.interact_pointer_pos().unwrap_or(stage.center());
            self.toggle_voice_menu(crate::ui::voice_menu::VoiceMenuKind::User(user, channel), egui::Rect::from_min_size(at, vec2(1.0, 1.0)));
        }
        strip_rect
    }

    /// Full screen for the focused camera (or back).
    pub fn toggle_camera_fullscreen(&mut self) {
        self.camera.fullscreen = !self.camera.fullscreen && self.camera.focused.is_some();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.camera.fullscreen));
    }

    /// Full screen: the focused camera over everything, Esc (or double-click) to leave.
    pub fn camera_fullscreen_ui(&mut self, ctx: &egui::Context) {
        if !self.camera.fullscreen {
            return;
        }
        let tex = self.camera.focused.and_then(|u| self.camera_picture(ctx, u));
        let mut leave = tex.is_none() || ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if let Some(tex) = tex {
            let screen = ctx.screen_rect();
            egui::Area::new(egui::Id::new("camera_fullscreen")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(r, 0.0, Color32::BLACK);
                let video = crate::golive::fit(r, tex.size_vec2().x, tex.size_vec2().y);
                egui::Image::new((tex.id(), video.size())).paint_at(ui, video);
                if ui.rect_contains_pointer(r) {
                    ui.painter().text(egui::pos2(r.right() - 20.0, r.top() + 20.0), Align2::RIGHT_TOP, "Esc to exit full screen", egui::FontId::proportional(13.0), crate::style::rgba(255, 255, 255, 140));
                }
                leave |= resp.double_clicked();
            });
        }
        if leave {
            self.camera.fullscreen = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }
}
