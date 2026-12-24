//! Discord's App Directory, natively (the server menu's "App Directory"):
//! Discord's featured collections, search, an app's page, and adding it to
//! the server through Discord's own authorize call.

use crate::app::RustCord;
use crate::style::{bold, icon, Theme};
use discord::model::Id;
use eframe::egui::{self, pos2, vec2, Align, Align2, FontId, Frame, Key, Layout, Margin, Order, Rect, RichText, ScrollArea, Sense, Stroke, Ui};
use reqwest::Method;
use serde_json::{json, Value};

/// What the App Directory remembers between frames.
#[derive(Clone, Default)]
struct Dir {
    guild: Option<Id>,
    query: String,
    /// The query the results showing belong to, and when it was typed.
    sent: String,
    typed_at: f64,
    /// The app whose page is open.
    app: Option<Value>,
}

fn state_id() -> egui::Id {
    egui::Id::new("app_directory")
}

const COLLECTIONS: &str = "ad:collections";
const SEARCH: &str = "ad:search";
const AUTHORIZE: &str = "ad:authorize";

impl RustCord {
    /// Open the App Directory (`guild`: the server it was opened from).
    pub fn open_app_directory(&mut self, guild: Option<Id>) {
        self.api_get_once(COLLECTIONS, "/application-directory-static/collections?surface=1&active_state=1&platform=4&locale=en-GB");
        self.ctx.data_mut(|d| d.insert_temp(state_id(), Dir { guild, ..Default::default() }));
    }

    /// Draws the App Directory while it's open (called every frame).
    pub fn app_directory_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dir) = ctx.data(|d| d.get_temp::<Dir>(state_id())) else { return };
        match self.api_take(AUTHORIZE) {
            Some(Ok(v)) if v["location"].is_string() || v.is_object() => self.toast(crate::i18n::tr("App added to the server."), false),
            Some(Err(e)) => {
                // Captcha or anything else Discord wants a browser for: its own page.
                self.toast(format!("Couldn't add the app here ({e}); opening Discord's page for it."), true);
                if let (Some(app), Some(g)) = (&dir.app, dir.guild) {
                    ctx.open_url(egui::OpenUrl::new_tab(install_url(app, g)));
                }
            }
            _ => {}
        }
        // Search a moment after typing stops, not on every key.
        let now = ctx.input(|i| i.time);
        let q = dir.query.trim().to_string();
        if q != dir.sent && now - dir.typed_at > 0.4 {
            dir.sent = q.clone();
            if !q.is_empty() {
                let enc: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
                let guild = dir.guild.map(|g| format!("&guild_id={g}")).unwrap_or_default();
                self.api(SEARCH, Method::GET, format!("/application-directory-static/search?query={enc}&page=1&page_size=30&locale=en-GB{guild}"), None);
            }
        } else if q != dir.sent {
            ctx.request_repaint_after(std::time::Duration::from_millis(450));
        }

        let t = self.theme.clone();
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape)) && dir.app.is_none();
        let mut back = ctx.input(|i| i.key_pressed(Key::Escape)) && dir.app.is_some();
        let mut open: Option<Value> = None;
        let mut add = false;
        let screen = ctx.screen_rect();
        crate::style::backdrop(ctx, "app_directory_dim", Order::Foreground, 150);
        let size = vec2((screen.width() - 96.0).clamp(360.0, 860.0), (screen.height() - 96.0).clamp(300.0, 720.0));
        let area = egui::Area::new(state_id()).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            Frame::none()
                .fill(t.surface_high)
                .rounding(12.0)
                .stroke(Stroke::new(1.0_f32, super::modal_border(&t)))
                .inner_margin(Margin::same(24.0))
                .show(ui, |ui| {
                    ui.set_width(size.x);
                    ui.set_height(size.y);
                    ui.horizontal(|ui| {
                        if dir.app.is_some() {
                            back |= super::button::icon_button(ui, &t, icon::BACK, super::button::Size::Sm, "Back").clicked();
                        }
                        ui.label(bold(crate::i18n::tr("App Directory")).size(20.0).color(t.header_primary));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close |= super::button::icon_button(ui, &t, icon::CLOSE, super::button::Size::Sm, "Close").clicked();
                        });
                    });
                    ui.add_space(14.0);
                    if let Some(app) = &dir.app {
                        add = app_page(ui, &t, app, dir.guild.is_some(), self.api_busy(AUTHORIZE));
                        return;
                    }
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut dir.query)
                            .hint_text(crate::i18n::tr("Search apps"))
                            .desired_width(f32::INFINITY)
                            .margin(vec2(10.0, 8.0))
                            .font(FontId::proportional(15.0)),
                    );
                    if search.changed() {
                        dir.typed_at = now;
                    }
                    ui.add_space(14.0);
                    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        if dir.sent.is_empty() {
                            match self.api_result(COLLECTIONS) {
                                Some(Ok(v)) => {
                                    let mut sections: Vec<&Value> = v.as_array().into_iter().flatten().collect();
                                    sections.sort_by_key(|c| c["position"].as_i64().unwrap_or(0));
                                    for c in sections {
                                        let apps: Vec<&Value> = c["application_directory_collection_items"].as_array().into_iter().flatten().map(|i| &i["application"]).filter(|a| a["id"].is_string()).collect();
                                        if apps.is_empty() {
                                            continue;
                                        }
                                        ui.label(bold(c["title"].as_str().unwrap_or_default()).size(16.0).color(t.header_primary));
                                        ui.add_space(8.0);
                                        for a in apps {
                                            if app_row(ui, &t, a) {
                                                open = Some(a.clone());
                                            }
                                        }
                                        ui.add_space(16.0);
                                    }
                                }
                                Some(Err(e)) => {
                                    ui.label(RichText::new(crate::i18n::trf("Couldn't load the App Directory: {e}", &[("e", &e)])).color(t.danger));
                                }
                                None => {
                                    super::chat_placeholder::tiles(ui, t.text_normal, vec2(ui.available_width(), 64.0), 8.0, 5, 8.0);
                                }
                            }
                        } else {
                            match self.api_result(SEARCH) {
                                Some(Ok(v)) => {
                                    let results: Vec<&Value> = v["results"].as_array().into_iter().flatten().filter(|r| r["type"] == 1).map(|r| &r["data"]).collect();
                                    if results.is_empty() {
                                        ui.label(RichText::new(crate::i18n::tr("No apps found. Try a different search.")).color(t.text_muted));
                                    }
                                    for a in results {
                                        if app_row(ui, &t, a) {
                                            open = Some(a.clone());
                                        }
                                    }
                                }
                                Some(Err(e)) => {
                                    ui.label(RichText::new(crate::i18n::trf("Couldn't search: {e}", &[("e", &e)])).color(t.danger));
                                }
                                None => {
                                    super::chat_placeholder::tiles(ui, t.text_normal, vec2(ui.available_width(), 64.0), 8.0, 5, 8.0);
                                }
                            }
                        }
                    });
                });
        });
        close |= super::pressed_outside(ctx, area.response.rect);
        if back {
            dir.app = None;
        }
        if let Some(a) = open {
            dir.app = Some(a);
        }
        if add {
            if let (Some(app), Some(g)) = (&dir.app, dir.guild) {
                self.authorize_app(app, g);
            }
        }
        if close {
            ctx.data_mut(|d| d.remove::<Dir>(state_id()));
        } else {
            ctx.data_mut(|d| d.insert_temp(state_id(), dir));
        }
    }

    /// "Add App": Discord's authorize call for a server install, with the
    /// scopes and permissions the app asks for. Apps that install from their
    /// own website open it instead.
    fn authorize_app(&mut self, app: &Value, guild: Id) {
        if let Some(url) = app["custom_install_url"].as_str() {
            self.ctx.open_url(egui::OpenUrl::new_tab(url));
            return;
        }
        let (scopes, perms) = install_params(app);
        let id = app["id"].as_str().unwrap_or_default();
        let scope: String = url::form_urlencoded::byte_serialize(scopes.as_bytes()).collect();
        let body = json!({ "permissions": perms, "authorize": true, "guild_id": guild.to_string(), "integration_type": 0 });
        self.api(AUTHORIZE, Method::POST, format!("/oauth2/authorize?client_id={id}&scope={scope}&integration_type=0"), Some(body));
    }
}

/// The scopes and permissions an app installs with to a server.
fn install_params(app: &Value) -> (String, String) {
    let p = if app["integration_types_config"]["0"]["oauth2_install_params"].is_object() {
        &app["integration_types_config"]["0"]["oauth2_install_params"]
    } else {
        &app["install_params"]
    };
    let scopes: Vec<&str> = p["scopes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let scopes = if scopes.is_empty() { "bot applications.commands".to_string() } else { scopes.join(" ") };
    (scopes, p["permissions"].as_str().unwrap_or("0").to_string())
}

/// Discord's install page for an app (when it can't be added from here).
fn install_url(app: &Value, guild: Id) -> String {
    let (scopes, perms) = install_params(app);
    let scope: String = url::form_urlencoded::byte_serialize(scopes.as_bytes()).collect();
    format!("https://discord.com/oauth2/authorize?client_id={}&scope={scope}&permissions={perms}&guild_id={guild}", app["id"].as_str().unwrap_or_default())
}

fn app_icon(app: &Value) -> Option<String> {
    Some(format!("https://cdn.discordapp.com/app-icons/{}/{}.png?size=64", app["id"].as_str()?, app["icon"].as_str()?))
}

/// One app in a list: icon, name and a line of its description.
fn app_row(ui: &mut Ui, t: &Theme, app: &Value) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 8.0, t.bg_hover);
    }
    let icon_r = Rect::from_min_size(r.min + vec2(8.0, 10.0), vec2(44.0, 44.0));
    match app_icon(app) {
        Some(url) => egui::Image::new(url).rounding(10.0).paint_at(ui, icon_r),
        None => {
            ui.painter().rect_filled(icon_r, 10.0, t.accent);
        }
    }
    let x = icon_r.right() + 12.0;
    let name = app["name"].as_str().unwrap_or_default();
    ui.painter().text(pos2(x, r.top() + 20.0), Align2::LEFT_CENTER, name, crate::style::medium(15.0), t.header_primary);
    let desc: String = app["description"].as_str().unwrap_or_default().lines().next().unwrap_or_default().chars().take(110).collect();
    let clip = ui.painter().with_clip_rect(r.with_max_x(r.right() - 8.0));
    clip.text(pos2(x, r.top() + 42.0), Align2::LEFT_CENTER, desc, FontId::proportional(13.0), t.text_muted);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// An app's page: icon, name, description, links, "Add App". True when
/// "Add App" is clicked.
fn app_page(ui: &mut Ui, t: &Theme, app: &Value, can_add: bool, busy: bool) -> bool {
    let mut add = false;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
        if let Some(url) = app_icon(app) {
            egui::Image::new(url).rounding(16.0).paint_at(ui, r);
        }
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.label(bold(app["name"].as_str().unwrap_or_default()).size(22.0).color(t.header_primary));
            if app["is_verified"].as_bool() == Some(true) {
                ui.label(RichText::new(crate::i18n::tr("Verified app")).size(13.0).color(t.text_muted));
            }
            ui.add_space(6.0);
            if can_add {
                add = super::button::Button::primary(if busy { "Adding…" } else { "Add App" }).enabled(!busy).show(ui, t).clicked();
            }
        });
    });
    ui.add_space(16.0);
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.add(egui::Label::new(RichText::new(app["description"].as_str().unwrap_or_default()).size(14.0).color(t.text_normal)).wrap());
        ui.add_space(14.0);
        for (key, label) in [("terms_of_service_url", "Terms of Service"), ("privacy_policy_url", "Privacy Policy")] {
            if let Some(url) = app[key].as_str() {
                let r = ui.link(RichText::new(crate::i18n::tr(label)).color(t.text_link));
                if super::leaving::link_clicked(&r, url) {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            }
        }
    });
    add
}
