//! The "Apps ▸" submenu of the message and user menus: apps' context menu
//! commands (Discord's MESSAGE and USER commands), grouped by app, each run
//! on the message or person right-clicked, as Discord web does.

use super::guild_menu::{draw_menu, Row};
use crate::app::RustCord;
use crate::style::Theme;
use discord::model::Id;
use eframe::egui::{self, Pos2, Rect};
use serde_json::{json, Value};

/// A user command (runs on a person).
pub(crate) const USER_COMMAND: u64 = 2;
/// A message command (runs on a message).
pub(crate) const MESSAGE_COMMAND: u64 = 3;

/// The commands of one kind there are here, by app.
pub(crate) struct AppCommands {
    /// A command index is still on its way.
    pub loading: bool,
    /// (app name, its icon, its commands), in the index's order.
    pub apps: Vec<(String, Option<String>, Vec<Value>)>,
    /// The command keys you use most here, best first (your frecency).
    pub frequent: Vec<String>,
}

/// The command indexes for `channel`: the server's (or the DM's) and your own
/// apps', the same lists the slash command picker reads.
fn index_tags(guild: Option<Id>, channel: Id) -> [(String, String); 2] {
    let here = match guild {
        Some(g) => (format!("apps:g:{g}"), format!("/guilds/{g}/application-command-index")),
        None => (format!("apps:c:{channel}"), format!("/channels/{channel}/application-command-index")),
    };
    [here, ("apps:me".to_string(), "/users/@me/application-command-index".to_string())]
}

/// `index`'s commands of `kind`, added to `apps` by app (each command once).
fn collect(index: &Value, kind: u64, apps: &mut Vec<(String, Option<String>, Vec<Value>)>) {
    let known: Vec<(&str, &str, Option<&str>)> = index["applications"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| Some((a["id"].as_str()?, a["name"].as_str().unwrap_or("App"), a["icon"].as_str())))
        .collect();
    for cmd in index["application_commands"].as_array().into_iter().flatten().filter(|c| c["type"].as_u64() == Some(kind)) {
        let app_id = cmd["application_id"].as_str().unwrap_or("");
        let (app, icon) = known.iter().find(|(id, ..)| *id == app_id).map_or(("App", None), |(_, n, i)| (*n, *i));
        let i = match apps.iter().position(|(a, ..)| a == app) {
            Some(i) => i,
            None => {
                let icon = icon.map(|h| format!("https://cdn.discordapp.com/app-icons/{app_id}/{h}.png?size=64"));
                apps.push((app.to_string(), icon, Vec::new()));
                apps.len() - 1
            }
        };
        if !apps.iter().any(|(.., cmds)| cmds.iter().any(|c| c["id"] == cmd["id"])) {
            apps[i].2.push(cmd.clone());
        }
    }
}

/// What a command is called in the menu (its name in your language).
fn label(cmd: &Value) -> &str {
    cmd["name_localized"].as_str().or_else(|| cmd["name"].as_str()).unwrap_or("")
}

impl RustCord {
    /// Commands of `kind` usable in `channel`, asking for the command lists
    /// the first time (as opening Discord's submenu does).
    pub(crate) fn context_commands(&mut self, channel: Id, kind: u64) -> AppCommands {
        let guild = self.store.channels.get(&channel).and_then(|c| c.guild_id);
        // Your Frequently Used commands come from your frecency settings.
        if self.compose.frecency.is_none() {
            self.want_frecency();
        }
        let frequent = self.frequent_commands(guild);
        let mut out = AppCommands { loading: false, apps: Vec::new(), frequent };
        for (tag, path) in index_tags(guild, channel) {
            self.api_get_once(&tag, path);
            match self.api_result(&tag) {
                Some(Ok(v)) => collect(v, kind, &mut out.apps),
                Some(Err(_)) => {}
                None => out.loading = true,
            }
        }
        out
    }

    /// Run a context menu command on `target` (a message or a user id): the
    /// interaction Discord web sends, with no options.
    pub(crate) fn run_context_command(&mut self, channel: Id, cmd: &Value, target: Id) {
        let Some(session_id) = self.store.session_id.clone() else {
            self.toast(crate::i18n::tr("Not connected yet, try again in a moment."), true);
            return;
        };
        let guild = self.store.channels.get(&channel).and_then(|c| c.guild_id);
        let mut data = json!({
            "version": cmd["version"],
            "id": cmd["id"],
            "name": cmd["name"],
            "type": cmd["type"],
            "options": [],
            "application_command": cmd,
            "target_id": target.to_string(),
            "attachments": [],
        });
        if let Some(g) = cmd["guild_id"].as_str() {
            data["guild_id"] = json!(g);
        }
        let body = json!({
            "type": 2,
            "application_id": cmd["application_id"],
            "guild_id": guild.map(|g| g.to_string()),
            "channel_id": channel.to_string(),
            "session_id": session_id,
            "nonce": Id::from_timestamp_ms(crate::app::now_ms()).0.to_string(),
            "analytics_location": "slash_ui",
            "data": data,
        });
        self.api("cmd:run", reqwest::Method::POST, "/interactions", Some(body));
        self.track_command(cmd, &[], channel);
    }
}

/// Commands whose name or app name has `query` in it (Discord's
/// COMMAND_OR_APPLICATION match), as (app, command) places, at most 10.
fn search(commands: &AppCommands, query: &str) -> Vec<(usize, usize)> {
    let q = query.trim().to_lowercase();
    let mut hits = Vec::new();
    for (a, (app, _, cmds)) in commands.apps.iter().enumerate() {
        let app_hit = app.to_lowercase().contains(&q);
        for (c, cmd) in cmds.iter().enumerate() {
            if app_hit || label(cmd).to_lowercase().contains(&q) || cmd["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&q)) {
                hits.push((a, c));
            }
        }
    }
    hits.truncate(10);
    hits
}

/// The "Apps" submenu at `at`, as Discord web's (module 579245): a search
/// box, your Frequently Used Commands (up to 5, with their apps' icons),
/// then "Apps" with each app's commands in a submenu of its own; while
/// searching, the matching commands alone. A spinner row while the lists
/// load; "No Commands Available" without any. Its areas go into `rects`;
/// the clicked command comes back.
pub(crate) fn apps_menu(ctx: &egui::Context, t: &Theme, id: egui::Id, at: Pos2, commands: &AppCommands, rects: &mut Vec<Rect>) -> Option<Value> {
    let flat: Vec<&Value> = commands.apps.iter().flat_map(|(.., cmds)| cmds.iter()).collect();
    // Command `c` of app `a` as its place in `flat`.
    let place = |a: usize, c: usize| commands.apps[..a].iter().map(|(.., cmds)| cmds.len()).sum::<usize>() + c;
    let search_id = id.with("search");
    let query = super::guild_menu::menu_query(ctx, search_id);
    let search_row = || Row::Search { id: search_id, hint: "Search commands".into() };
    let command = |a: usize, c: usize, icon: bool| Row::Command { image: if icon { commands.apps[a].1.clone() } else { None }, label: label(&commands.apps[a].2[c]).to_string(), act: place(a, c) };
    let none = || Row::Item { glyph: None, label: "No Commands Available".into(), sub: None, act: usize::MAX, danger: false, enabled: false };
    let hits = if query.trim().is_empty() { Vec::new() } else { search(commands, &query) };
    let rows: Vec<Row<usize>> = if flat.is_empty() && commands.loading {
        vec![Row::Item { glyph: None, label: "Loading…".into(), sub: None, act: usize::MAX, danger: false, enabled: false }]
    } else if !query.trim().is_empty() {
        let mut rows = vec![search_row(), Row::Sep];
        if hits.is_empty() {
            rows.push(none());
        }
        rows.extend(hits.iter().map(|&(a, c)| command(a, c, true)));
        rows
    } else if flat.is_empty() {
        vec![none()]
    } else {
        let mut rows = vec![search_row()];
        let frequent: Vec<(usize, usize)> = commands
            .frequent
            .iter()
            .filter_map(|key| commands.apps.iter().enumerate().find_map(|(a, (.., cmds))| cmds.iter().position(|c| c["id"].as_str() == Some(key.as_str())).map(|c| (a, c))))
            .take(5)
            .collect();
        if !frequent.is_empty() {
            rows.push(Row::Label(crate::i18n::tr("Frequently Used Commands").into()));
            rows.extend(frequent.iter().map(|&(a, c)| command(a, c, true)));
        }
        rows.push(Row::Label(crate::i18n::tr("Apps").into()));
        for (a, (app, _, cmds)) in commands.apps.iter().enumerate() {
            let items = (0..cmds.len()).map(|c| command(a, c, false)).collect();
            rows.push(Row::Sub { glyph: None, label: app.clone(), sub: None, rows: items });
        }
        rows
    };
    let mut picked = None;
    draw_menu(ctx, t, id, at, &rows, 0, &mut picked, rects);
    picked.filter(|_| !flat.is_empty()).and_then(|i| flat.get(i).map(|c| (*c).clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_grouped_by_app_and_kind() {
        let index = json!({
            "applications": [{ "id": "1", "name": "Alpha" }, { "id": "2", "name": "Beta" }],
            "application_commands": [
                { "id": "10", "application_id": "1", "type": 3, "name": "Quote" },
                { "id": "11", "application_id": "1", "type": 1, "name": "ping" },
                { "id": "12", "application_id": "2", "type": 3, "name": "Translate", "name_localized": "Traduire" },
                { "id": "13", "application_id": "2", "type": 2, "name": "Profile" },
            ],
        });
        let mut apps = Vec::new();
        collect(&index, MESSAGE_COMMAND, &mut apps);
        // The same index again (the server's and your own lists can overlap).
        collect(&index, MESSAGE_COMMAND, &mut apps);
        assert_eq!(apps.iter().map(|(a, _, c)| (a.as_str(), c.len())).collect::<Vec<_>>(), [("Alpha", 1), ("Beta", 1)]);
        assert_eq!(label(&apps[1].2[0]), "Traduire");
        let mut users = Vec::new();
        collect(&index, USER_COMMAND, &mut users);
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].2[0]["name"], "Profile");
        // Search: a command's name, or its app's.
        let commands = AppCommands { loading: false, apps, frequent: Vec::new() };
        assert_eq!(search(&commands, "trad"), [(1, 0)]);
        assert_eq!(search(&commands, "ALPHA"), [(0, 0)]);
        assert!(search(&commands, "nothing").is_empty());
    }
}
