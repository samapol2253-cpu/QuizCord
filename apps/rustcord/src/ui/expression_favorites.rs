//! Favourite emoji and stickers, as Discord web keeps them: right-click one
//! in the picker for "Favorite Emoji" / "Unfavorite Emoji" (or Sticker), and
//! with Developer Mode on "Copy Emoji" / "Copy Emoji ID" / "Copy Sticker ID".
//! The lists live in Discord's frecency settings (settings-proto 2, fields 5
//! and 3), at most 250 each; a change sends that list whole.

use crate::app::RustCord;
use crate::style::icon;
use discord::model::Id;
use discord::settings_proto::{encode_favorite_emoji_patch, encode_favorite_sound_patch, encode_favorite_sticker_patch, FavoriteGif};
use eframe::egui::{self, Key, Order, Pos2};
use serde_json::json;

/// Discord's limit for each favourites list.
pub const MAX_FAVORITES: usize = 250;
const MENU: &str = "expr_fav_menu";

/// A favourites change waiting for Discord's answer.
pub enum FavEdit {
    Gif(FavoriteGif, bool),
    /// An emoji's key (a server emoji's ID, a Unicode emoji's name).
    Emoji(String, bool),
    Sticker(Id, bool),
    /// A soundboard sound.
    Sound(Id, bool),
}

/// What was right-clicked in a picker.
#[derive(Clone)]
pub enum FavTarget {
    /// `key`: Discord's favourites key; `copy`: the Unicode emoji itself, or
    /// a server emoji's (id, name, animated).
    Emoji { key: String, unicode: Option<String>, custom: Option<(Id, String, bool)> },
    Sticker(Id),
}

#[derive(Clone)]
struct FavMenu {
    at: Pos2,
    opened: u64,
    target: FavTarget,
}

/// The menu is open: the picker under it leaves presses and Esc to it.
pub fn menu_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<FavMenu>(egui::Id::new(MENU)).is_some())
}

/// Right-clicked in a picker (`resp` a cell): its menu opens at the pointer.
pub fn context_click(resp: &egui::Response, target: impl FnOnce() -> FavTarget) {
    if !resp.secondary_clicked() {
        return;
    }
    let at = resp.ctx.input(|i| i.pointer.interact_pos()).unwrap_or(resp.rect.center());
    let opened = resp.ctx.cumulative_pass_nr();
    let menu = FavMenu { at, opened, target: target() };
    resp.ctx.data_mut(|d| d.insert_temp(egui::Id::new(MENU), menu));
}

impl RustCord {
    /// The picker's right-click menu, if one is open.
    pub fn picker_favorites_menu_ui(&mut self, ctx: &egui::Context) {
        let Some(menu) = ctx.data(|d| d.get_temp::<FavMenu>(egui::Id::new(MENU))) else { return };
        // (Gone with the picker.)
        if self.compose.expression.is_none() && self.emoji_picker.is_none() {
            ctx.data_mut(|d| d.remove::<FavMenu>(egui::Id::new(MENU)));
            return;
        }
        let t = self.theme.clone();
        let frecency = self.compose.frecency.as_ref();
        let favourite = match &menu.target {
            FavTarget::Emoji { key, .. } => frecency.map(|f| f.favorite_emoji.contains(key)),
            FavTarget::Sticker(id) => frecency.map(|f| f.favorite_stickers.contains(id)),
        };
        let dev = self.developer_mode();
        let (mut toggle, mut copy) = (false, None);
        let area = egui::Area::new(egui::Id::new(MENU)).order(Order::Tooltip).fixed_pos(menu.at).constrain(true).show(ctx, |ui| {
            super::ctx_menu_frame(&t).show(ui, |ui| {
                ui.set_width(188.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                let sticker = matches!(menu.target, FavTarget::Sticker(_));
                // (Until Discord's frecency settings are in, there's nothing to edit.)
                if let Some(on) = favourite {
                    let label = match (sticker, on) {
                        (false, false) => "Favorite Emoji",
                        (false, true) => "Unfavorite Emoji",
                        (true, false) => "Favorite Sticker",
                        (true, true) => "Unfavorite Sticker",
                    };
                    toggle = super::ctx_row(ui, &t, Some(icon::STAR), label, None, false, !self.api_busy("expr:fav")).clicked();
                }
                if dev {
                    let shift = ui.input(|i| i.modifiers.shift);
                    match &menu.target {
                        FavTarget::Emoji { unicode: Some(e), .. } => {
                            if super::ctx_row(ui, &t, None, "Copy Emoji", None, false, true).clicked() {
                                copy = Some(e.clone());
                            }
                        }
                        FavTarget::Emoji { custom: Some((id, name, animated)), .. } => {
                            if super::ctx_row(ui, &t, Some(icon::ID), "Copy Emoji ID", None, false, true).clicked() {
                                // (Shift: Discord copies the emoji's markup.)
                                copy = Some(if shift { format!("<{}:{name}:{id}>", if *animated { "a" } else { "" }) } else { id.to_string() });
                            }
                        }
                        FavTarget::Sticker(id) => {
                            if super::ctx_row(ui, &t, Some(icon::ID), "Copy Sticker ID", None, false, true).clicked() {
                                copy = Some(id.to_string());
                            }
                        }
                        FavTarget::Emoji { .. } => {}
                    }
                }
            });
        });
        let frame = ctx.cumulative_pass_nr();
        let away = frame > menu.opened + 1 && (area.response.clicked_elsewhere() || ctx.input(|i| i.pointer.secondary_clicked() && !area.response.rect.contains(i.pointer.interact_pos().unwrap_or_default())));
        // (Discord: an empty menu doesn't open.)
        let empty = favourite.is_none() && !dev;
        let copied = copy.is_some();
        if let Some(text) = copy {
            ctx.copy_text(text);
        }
        if toggle {
            let edit = match menu.target {
                FavTarget::Emoji { key, .. } => FavEdit::Emoji(key, favourite != Some(true)),
                FavTarget::Sticker(id) => FavEdit::Sticker(id, favourite != Some(true)),
            };
            self.edit_favorites(edit, false);
        }
        let closed = toggle || copied || away || empty || ctx.input(|i| i.key_pressed(Key::Escape));
        // (A newer right-click replaced it: keep that one.)
        let replaced = ctx.data(|d| d.get_temp::<FavMenu>(egui::Id::new(MENU))).is_some_and(|m| m.opened != menu.opened);
        if closed && !replaced {
            ctx.data_mut(|d| d.remove::<FavMenu>(egui::Id::new(MENU)));
        }
    }

    /// Apply `edit` at once and PATCH Discord's frecency settings with that
    /// list whole (`retried`: once more after Discord said the copy RustCord
    /// had was out of date).
    pub fn edit_favorites(&mut self, edit: FavEdit, retried: bool) {
        if self.api_busy("expr:fav") {
            return;
        }
        let known = self.all_guilds_known();
        let Some(f) = self.compose.frecency.as_mut() else { return };
        let patch = match &edit {
            FavEdit::Gif(gif, add) => match discord::settings_proto::encode_favorite_gif_patch(f, gif, *add) {
                Ok(p) => {
                    f.set_favorite_gif(gif, *add);
                    p
                }
                Err(e) => {
                    self.toast(crate::i18n::trf("Couldn't update your favourite GIFs: {error}", &[("error", &e)]), true);
                    return;
                }
            },
            FavEdit::Emoji(key, add) => {
                let mut list = f.favorite_emoji.clone();
                // (Discord drops favourites that no longer exist when it
                // can tell: every server loaded.)
                if let Some(known) = &known {
                    list.retain(|k| known.contains(k) || super::emoji_frecency::unicode_from_key(k).is_some());
                }
                if !edit_list(&mut list, key.clone(), *add) {
                    self.favorites_full();
                    return;
                }
                f.favorite_emoji = list;
                encode_favorite_emoji_patch(&f.favorite_emoji)
            }
            FavEdit::Sticker(id, add) => {
                let mut list = f.favorite_stickers.clone();
                if !edit_list(&mut list, *id, *add) {
                    self.favorites_full();
                    return;
                }
                f.favorite_stickers = list;
                encode_favorite_sticker_patch(&f.favorite_stickers)
            }
            FavEdit::Sound(id, add) => {
                let mut list = f.favorite_sounds.clone();
                if !edit_list(&mut list, *id, *add) {
                    self.favorites_full();
                    return;
                }
                f.favorite_sounds = list;
                // (Discord takes an unfavourited sound out of its arranged order too.)
                if !add {
                    f.favorite_sounds_ordered.retain(|s| s != id);
                }
                encode_favorite_sound_patch(&f.favorite_sounds, &f.favorite_sounds_ordered)
            }
        };
        let version = f.version;
        self.compose.frecency_patch = Some((edit, retried));
        self.api("expr:fav", reqwest::Method::PATCH, super::expression::FRECENCY_PATH, Some(json!({ "settings": patch, "required_data_version": version })));
    }

    /// Every server emoji's ID as a key, when every server is loaded
    /// (None while one is unavailable: favourites are then kept as they are).
    fn all_guilds_known(&self) -> Option<std::collections::HashSet<String>> {
        if self.store.guilds.values().any(|g| g.guild.unavailable) {
            return None;
        }
        Some(self.store.guilds.values().flat_map(|g| g.guild.emojis.iter().filter_map(|e| e.id)).map(|id| id.to_string()).collect())
    }

    fn favorites_full(&mut self) {
        let body = crate::i18n::trf("You cannot have more than {count} favorites.", &[("count", &MAX_FAVORITES)]);
        self.toast(format!("{} {body}", crate::i18n::tr("Oh no!")), true);
    }
}

/// Add `item` at the end (Discord's order) or take it out. False when the
/// list is already full.
fn edit_list<T: PartialEq>(list: &mut Vec<T>, item: T, add: bool) -> bool {
    if !add {
        list.retain(|x| *x != item);
        return true;
    }
    if list.len() >= MAX_FAVORITES {
        return false;
    }
    if !list.contains(&item) {
        list.push(item);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{edit_list, MAX_FAVORITES};

    #[test]
    fn favourites_add_at_the_end_up_to_discords_limit() {
        let mut list = vec![1, 2];
        assert!(edit_list(&mut list, 3, true));
        assert!(edit_list(&mut list, 1, true));
        assert_eq!(list, [1, 2, 3]);
        assert!(edit_list(&mut list, 2, false));
        assert_eq!(list, [1, 3]);
        let mut full: Vec<usize> = (0..MAX_FAVORITES).collect();
        assert!(!edit_list(&mut full, 999, true));
        assert_eq!(full.len(), MAX_FAVORITES);
    }
}
