//! Your own settings for each server (Discord's "user guild settings":
//! notifications, mutes, folded categories), saved the way Discord's web
//! client saves them (its UserGuildSettingsManager and CategoryCollapseStore,
//! read 2026-12-05). Every change goes out as one
//! `PATCH /users/@me/guilds/settings` with `{"guilds": {server: change}}`.
//! Folding or unfolding a category is sent 15 s after the last fold, only for
//! the categories that changed since the account last said, or along with
//! the next other change. The demo has no account: its folds stay in nav.json.

use crate::app::RustCord;
use crate::backend::Command;
use discord::model::Id;
use eframe::egui;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How long Discord waits after the last fold before saving.
const FOLD_SAVE_DELAY: Duration = Duration::from_secs(15);

impl RustCord {
    /// Keep a copy of a server's notification settings before changing them,
    /// to put back if Discord refuses the change. A copy taken while another
    /// change is on its way is the older one, kept.
    pub fn before_notify_change(&mut self, guild: Id) {
        let held = self.notify_undo.get(&guild).is_some_and(|(_, on_way)| *on_way > 0);
        if !held {
            let before = self.store.notify_snapshot(guild);
            self.notify_undo.insert(guild, (before, 0));
        }
    }

    /// Save a change to one server's settings (already shown, copied first
    /// with [`Self::before_notify_change`]), with any folding not sent yet.
    pub fn save_guild_settings(&mut self, guild: Id, change: Value) {
        let mut guilds = Map::new();
        guilds.insert(guild.to_string(), change);
        if let Some((_, on_way)) = self.notify_undo.get_mut(&guild) {
            *on_way += 1;
        }
        self.send_guild_settings(guilds, Some(guild));
    }

    /// Discord's answer to a notification change: on a refusal, and with no
    /// other change for that server still on its way, its settings go back.
    pub(crate) fn notify_saved(&mut self, guild: Id, error: Option<String>) {
        let last = self.notify_undo.get_mut(&guild).is_some_and(|(_, on_way)| {
            *on_way = on_way.saturating_sub(1);
            *on_way == 0
        });
        let before = if last { self.notify_undo.remove(&guild).map(|(before, _)| before) } else { None };
        if let Some(e) = error {
            log::warn!("settings: Discord refused a notification change: {e}");
            self.toast(crate::i18n::trf("Couldn't save the server setting: {e}", &[("e", &e)]), true);
            if let Some(before) = before {
                self.store.restore_notify(before);
            }
        }
    }

    /// Fold (or unfold) a category in its server's channel list: kept in
    /// nav.json, and on the account 15 s after the last change.
    pub(super) fn set_category_collapsed(&mut self, cat: Id, collapsed: bool) {
        if collapsed {
            self.collapsed.insert(cat);
        } else {
            self.collapsed.remove(&cat);
        }
        self.nav_dirty.set(Some(Instant::now()));
        if !self.demo {
            self.fold_save_at = Some(Instant::now() + FOLD_SAVE_DELAY);
        }
    }

    /// Every frame: send the folding changes once they're due.
    pub(crate) fn save_folds_when_due(&mut self, ctx: &egui::Context) {
        let Some(at) = self.fold_save_at else { return };
        let now = Instant::now();
        if now < at {
            ctx.request_repaint_after(at - now);
        } else {
            self.send_guild_settings(Map::new(), None);
        }
    }

    /// Send `guilds` (server → change) with the folds the account doesn't
    /// have yet merged in; nothing when there's neither. `notify`: the server
    /// whose notification change it carries.
    fn send_guild_settings(&mut self, mut guilds: Map<String, Value>, notify: Option<Id>) {
        self.fold_save_at = None;
        let server_of: HashMap<Id, Id> = self
            .collapsed
            .symmetric_difference(&self.collapsed_synced)
            .filter_map(|cat| Some((*cat, self.store.channels.get(cat)?.guild_id?)))
            .collect();
        add_fold_changes(&mut guilds, &self.collapsed, &self.collapsed_synced, &server_of);
        if guilds.is_empty() {
            return;
        }
        self.collapsed_synced = self.collapsed.clone();
        self.backend.send(Command::GuildSettings { guilds: Value::Object(guilds), notify });
    }

    /// The account's folded categories, from READY (`all`: every server's
    /// settings) or a settings update (only the servers in it), replace
    /// what's folded here, as in Discord.
    pub(crate) fn take_account_folds(&mut self, settings: &[Value], all: bool) {
        if self.demo {
            return;
        }
        let servers: HashSet<Id> = settings.iter().filter_map(|s| Id::from_value(&s["guild_id"])).collect();
        let before = self.collapsed.clone();
        let store = &self.store;
        self.collapsed.retain(|id| match store.channels.get(id).and_then(|c| c.guild_id) {
            Some(guild) => !all && !servers.contains(&guild),
            // Favourites folders, and channels RustCord doesn't know.
            None => true,
        });
        self.collapsed.extend(account_folds(settings));
        if self.collapsed != before {
            self.nav_dirty.set(Some(Instant::now()));
        }
        self.collapsed_synced = self.collapsed.clone();
    }
}

/// Add `{"channel_overrides": {category: {"collapsed": …}}}` to each
/// server's change for every category folded here but not on the account,
/// or the other way round. `server_of` maps those categories to their
/// servers (categories without one are skipped).
fn add_fold_changes(guilds: &mut Map<String, Value>, here: &HashSet<Id>, account: &HashSet<Id>, server_of: &HashMap<Id, Id>) {
    for cat in here.symmetric_difference(account) {
        let Some(guild) = server_of.get(cat) else { continue };
        let change = guilds.entry(guild.to_string()).or_insert_with(|| json!({}));
        change["channel_overrides"][cat.to_string()]["collapsed"] = json!(here.contains(cat));
    }
}

/// The categories user guild settings say are folded.
fn account_folds(settings: &[Value]) -> impl Iterator<Item = Id> + '_ {
    settings
        .iter()
        .flat_map(|s| s["channel_overrides"].as_array().into_iter().flatten())
        .filter(|o| o["collapsed"].as_bool() == Some(true))
        .filter_map(|o| Id::from_value(&o["channel_id"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[u64]) -> HashSet<Id> {
        ids.iter().map(|i| Id(*i)).collect()
    }

    #[test]
    fn only_changed_folds_are_sent_merged_into_the_servers_change() {
        // Category 11 folded here, 12 unfolded here, 13 folded on both,
        // 14 has no server; server 1 also has a mute change.
        let here = set(&[11, 13, 14]);
        let account = set(&[12, 13]);
        let server_of: HashMap<Id, Id> = [(Id(11), Id(1)), (Id(12), Id(2))].into_iter().collect();
        let mut guilds = Map::new();
        guilds.insert("1".into(), json!({ "muted": true, "channel_overrides": { "11": { "muted": false } } }));
        add_fold_changes(&mut guilds, &here, &account, &server_of);
        assert_eq!(
            Value::Object(guilds),
            json!({
                "1": { "muted": true, "channel_overrides": { "11": { "muted": false, "collapsed": true } } },
                "2": { "channel_overrides": { "12": { "collapsed": false } } },
            })
        );
    }

    #[test]
    fn nothing_changed_sends_nothing() {
        let mut guilds = Map::new();
        add_fold_changes(&mut guilds, &set(&[5]), &set(&[5]), &HashMap::new());
        assert!(guilds.is_empty());
    }

    #[test]
    fn folds_are_read_from_channel_overrides() {
        let settings = [
            json!({ "guild_id": "1", "channel_overrides": [
                { "channel_id": "11", "collapsed": true },
                { "channel_id": "12", "collapsed": false, "muted": true },
            ] }),
            json!({ "guild_id": null, "channel_overrides": [{ "channel_id": "50", "flags": 2048 }] }),
            json!({ "guild_id": "2" }),
        ];
        assert_eq!(account_folds(&settings).collect::<HashSet<_>>(), set(&[11]));
    }
}
