//! Settings → Registered Games, listed while Detect Running Games is on
//! (Settings → Experimental), as in Discord's desktop app: the game detected
//! now, "Add it!" for a running program Discord's list doesn't know, and the
//! games added or detected here, each with a switch. The detection itself
//! is `crate::games`.

use super::select::{field_fill, option, Select};
use super::settings::{action_button, heading, note, primary_button, related, secondary_button, subheading, switch, ButtonKind};
use crate::app::{RustCord, SettingsTab};
use crate::backend::Command;
use crate::games::{Playing, Registered};
use crate::i18n::tr;
use crate::style::{medium, overlay, Theme};
use eframe::egui::{self, Align, Color32, Frame, Layout, Margin, RichText, Sense, Stroke, TextEdit, Ui};

/// Discord's green ("Now playing!").
const GREEN: Color32 = Color32::from_rgb(0x23, 0xa5, 0x5a);

impl RustCord {
    /// Game detection, each frame: started or stopped with the experiment
    /// (never in the demo), and what its thread found.
    pub fn games_tick(&mut self) {
        let on = self.prefs.experiments.game_detection && !self.demo;
        if on != self.games.on {
            if on {
                self.games.start(&self.ctx);
            } else {
                self.games.stop();
            }
            self.sync_detected_game();
        }
        if !on {
            return;
        }
        let polled = self.games.poll();
        if let Some(etag) = polled.list_due {
            self.backend.send(Command::FetchDetectables(etag));
        }
        if polled.playing {
            self.sync_detected_game();
        }
    }

    /// Put the game detected running in your presence, unless "Share my
    /// activity" is off. Only sends when it changed.
    pub fn sync_detected_game(&mut self) {
        let share = self.sharing_activity();
        let now = self.games.playing.as_ref().filter(|_| share).map(Playing::activity);
        if self.games.sent.as_ref() == Some(&now) {
            return;
        }
        // (Nothing to clear on a fresh session.)
        let fresh = self.games.sent.is_none() && now.is_none();
        self.games.sent = Some(now.clone());
        if !fresh {
            self.backend.send(Command::DetectedGame(now));
        }
    }

    pub(super) fn registered_games_tab(&mut self, ui: &mut Ui, t: &Theme) {
        if !self.prefs.experiments.game_detection {
            self.settings_tab = SettingsTab::Experimental;
            return;
        }
        heading(ui, t, "Registered Games");
        self.current_game(ui, t);
        ui.add_space(12.0);
        self.add_game(ui, t);
        if !self.discord_setting("show_current_game", true) {
            ui.add_space(8.0);
            note(ui, t, "Share my activity is off in Activity Privacy, so the game you're playing isn't shown to others.");
        }
        ui.add_space(24.0);
        subheading(ui, t, "Added Games");
        self.added_games(ui, t);
        ui.add_space(16.0);
        if related(ui, t, "activity", "Activity Privacy", "Control how your game and app activity is shared – what's visible and who sees it.") {
            self.settings_tab = SettingsTab::ActivityPrivacy;
        }
    }

    /// The game detected now, or "No game detected".
    fn current_game(&self, ui: &mut Ui, t: &Theme) {
        let playing = self.games.playing.as_ref();
        let (fill, edge) = if playing.is_some() { (GREEN.gamma_multiply(0.1), GREEN.gamma_multiply(0.6)) } else { (overlay(0.04), t.border_subtle) };
        Frame::none().fill(fill).stroke(Stroke::new(1.0_f32, edge)).rounding(8.0).inner_margin(Margin::same(16.0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match playing {
                Some(p) => {
                    ui.label(RichText::new(tr("Now playing!")).font(medium(12.0)).color(GREEN));
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new(&p.name).font(medium(16.0)).color(t.header_primary)).wrap());
                    ui.label(RichText::new(&p.exe).size(13.0).color(t.text_muted));
                }
                None => {
                    ui.label(RichText::new(tr("No game detected")).font(medium(16.0)).color(t.header_primary));
                    ui.add_space(2.0);
                    ui.label(RichText::new(tr("What are you playing?!")).size(14.0).color(t.text_muted));
                }
            }
        });
    }

    /// "Not seeing your game? Add it!": a running program, and the name it shows as.
    fn add_game(&mut self, ui: &mut Ui, t: &Theme) {
        let Some((picked, name)) = self.games.adding.as_mut() else {
            let mut open = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Not seeing your game?")).size(14.0).color(t.text_muted));
                let link = ui.add(egui::Label::new(RichText::new(tr("Add it!")).size(14.0).color(t.text_link)).selectable(false).sense(Sense::click()));
                open = link.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            });
            if open {
                self.games.adding = Some((None, String::new()));
                self.games.ask_programs();
            }
            return;
        };
        let programs = self.games.programs.as_deref().unwrap_or_default();
        let (mut add, mut cancel) = (false, false);
        ui.horizontal_wrapped(|ui| {
            let shown = picked.as_ref().and_then(|exe| programs.iter().find(|p| &p.exe == exe)).map_or_else(|| tr("Select...").to_string(), |p| format!("{} ({})", p.title, p.exe));
            Select::from_id_salt("registered_games_program").width(260.0).selected_text(shown).show_ui(ui, |ui| {
                for p in programs {
                    if option(ui, picked.as_deref() == Some(p.exe.as_str()), format!("{} ({})", p.title, p.exe)).clicked() {
                        *picked = Some(p.exe.clone());
                        *name = p.title.clone();
                    }
                }
            });
            Frame::none().fill(field_fill(t)).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
                ui.add(TextEdit::singleline(name).frame(false).hint_text(tr("Name")).desired_width(160.0));
            });
            add = primary_button(ui, t, "Add Game").clicked() && picked.is_some() && !name.trim().is_empty();
            cancel = secondary_button(ui, t, "Cancel").clicked();
        });
        if add {
            let exe = picked.take().unwrap_or_default();
            let name = name.trim().to_string();
            let games = &mut self.games;
            games.registered.retain(|g| g.application_id.is_some() || g.exe != exe);
            games.registered.insert(0, Registered { exe, name, application_id: None, off: false });
            games.changed();
        }
        if add || cancel {
            self.games.adding = None;
            self.games.programs = None;
        }
    }

    /// The games added or detected here: name and program, a switch for
    /// whether it's detected, and Remove.
    fn added_games(&mut self, ui: &mut Ui, t: &Theme) {
        if self.games.registered.is_empty() {
            note(ui, t, "No games added");
            return;
        }
        let (mut toggled, mut removed) = (None, None);
        for (i, g) in self.games.registered.iter().enumerate() {
            Frame::none().fill(overlay(0.04)).stroke(Stroke::new(1.0_f32, t.border_subtle)).rounding(8.0).inner_margin(Margin::same(14.0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 170.0).max(80.0);
                    ui.vertical(|ui| {
                        ui.set_width(text_w);
                        ui.add(egui::Label::new(RichText::new(&g.name).font(medium(16.0)).color(t.header_primary)).truncate());
                        ui.add(egui::Label::new(RichText::new(&g.exe).size(13.0).color(t.text_muted)).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if action_button(ui, t, "Remove", ButtonKind::CriticalSecondary).clicked() {
                            removed = Some(i);
                        }
                        ui.add_space(12.0);
                        let mut on = !g.off;
                        if switch(ui, t, &mut on).changed() {
                            toggled = Some((i, !on));
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
        if let Some((i, off)) = toggled {
            self.games.registered[i].off = off;
            self.games.changed();
        }
        if let Some(i) = removed {
            self.games.registered.remove(i);
            self.games.changed();
        }
    }
}
