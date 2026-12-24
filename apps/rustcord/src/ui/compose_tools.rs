//! The composer's extras, like Discord's: the "+" menu (Upload a File,
//! Create Thread, Create Poll, Use Apps, Schedule Message), polls in
//! messages, the New Thread panel, scheduled messages and the app launcher
//! for slash commands. (The sticker picker is a tab of the expression
//! picker: expression.rs.)

use super::button::{Alert, Button, Size};
use super::chat::UiAction;
use super::SizedOffScreen;
use crate::app::RustCord;
use crate::features::{CommandDraft, PickedEmoji, PickerTarget, PollDraft, ScheduleDraft, ThreadDraft};
use crate::style::{bold_font, icon, icon_font, overlay, POPOUT_SHADOW, Theme};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Timelike};
use discord::model::{channel_kind, Id, Message, Poll};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Frame, Key, Margin, Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui,
};
use reqwest::Method;
use serde_json::{json, Value};

const USE_APPLICATION_COMMANDS: u64 = 1 << 31;
const CREATE_PUBLIC_THREADS: u64 = 1 << 35;
const CREATE_PRIVATE_THREADS: u64 = 1 << 36;
const SEND_POLLS: u64 = 1 << 49;

/// Segoe Fluent glyphs for the "+" menu.
const GLYPH_UPLOAD: &str = "\u{E898}";
const GLYPH_THREAD: &str = crate::style::icon::THREAD;
const GLYPH_POLL: &str = "\u{E8FD}";
const GLYPH_APPS: &str = "\u{E71D}";
const GLYPH_CALENDAR: &str = "\u{E787}";

/// Poll lengths Discord offers, in hours.
const POLL_HOURS: &[(u32, &str)] = &[(1, "1 hour"), (4, "4 hours"), (8, "8 hours"), (24, "24 hours"), (72, "3 days"), (168, "1 week"), (336, "2 weeks")];

/// "9:00 AM", or as the language and Settings → Time format write it.
fn clock_upper(t: &DateTime<Local>) -> String {
    crate::dates::format(t, crate::dates::Format::Time)
}

/// "November 6 at 1:00 PM", for the bar above the composer.
pub(super) fn schedule_label(t: &DateTime<Local>) -> String {
    let date = crate::dates::format(t, crate::dates::Format::LongDayMonth);
    crate::i18n::trf("{date} at {time}", &[("date", &date), ("time", &clock_upper(t))])
}

/// Discord's quick picks: the next 9 AM and 1 PM (today's while it's at
/// least the scheduler's 10 minutes away), and Monday 9 AM.
fn schedule_presets(now: DateTime<Local>) -> Vec<(String, DateTime<Local>)> {
    let at = |d: NaiveDate, h: u32| d.and_hms_opt(h, 0, 0).and_then(|n| Local.from_local_datetime(&n).earliest());
    let today = now.date_naive();
    let mut out: Vec<(String, DateTime<Local>)> = Vec::new();
    for h in [9, 13] {
        let (day, label) = if at(today, h).is_some_and(|t| t > now + Duration::seconds(600)) { (today, "Today") } else { (today + Duration::days(1), "Tomorrow") };
        if let Some(t) = at(day, h) {
            out.push((crate::i18n::trf("{day} at {time}", &[("day", &crate::i18n::tr(label)), ("time", &clock_upper(&t))]), t));
        }
    }
    let ahead = match 7 - today.weekday().num_days_from_monday() {
        7 => 7,
        n => n,
    };
    if let Some(t) = at(today + Duration::days(ahead as i64), 9) {
        if !out.iter().any(|(_, o)| *o == t) {
            out.push((crate::i18n::trf("Monday at {time}", &[("time", &clock_upper(&t))]), t));
        }
    }
    out
}

/// Discord's gift icon (20px), centred on `c`.
pub(super) fn paint_gift(p: &egui::Painter, c: Pos2, color: Color32) {
    super::paint_icon(p, Rect::from_center_size(c, vec2(20.0, 20.0)), crate::style::icon::GIFT, color);
}

/// Discord's sticker icon (20px), centred on `c`.
pub(super) fn paint_sticker(p: &egui::Painter, c: Pos2, color: Color32) {
    super::paint_icon(p, Rect::from_center_size(c, vec2(20.0, 20.0)), crate::style::icon::STICKER, color);
}

/// Discord's Apps icon (20px) centred on `c`: a rounded square, a triangle,
/// a dot and a four-point sparkle in a 2 × 2 grid.
pub(super) fn paint_apps(p: &egui::Painter, c: Pos2, color: Color32) {
    let (tl, tr, bl, br) = (c + vec2(-4.8, -4.6), c + vec2(4.8, -4.6), c + vec2(-4.8, 4.8), c + vec2(4.8, 4.8));
    p.rect_filled(Rect::from_center_size(tl, vec2(8.0, 8.0)), 2.6, color);
    p.add(egui::Shape::convex_polygon(vec![tr + vec2(0.0, -4.4), tr + vec2(4.4, 3.4), tr + vec2(-4.4, 3.4)], color, Stroke::new(1.2_f32, color)));
    p.circle_filled(bl, 4.0, color);
    let mut star = Vec::new();
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4 - std::f32::consts::FRAC_PI_2;
        let r = if i % 2 == 0 { 4.6 } else { 1.7 };
        star.push(br + vec2(a.cos() * r, a.sin() * r));
    }
    // (Not convex: drawn as a fan from the centre.)
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(br, color);
    for q in &star {
        mesh.colored_vertex(*q, color);
    }
    for i in 0..8u32 {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 8);
    }
    p.add(egui::Shape::mesh(mesh));
}

/// A Discord menu row: glyph, label, optional chevron. Returns the response.
/// Can the "+" menu invite people to this activity of yours? (Discord's
/// rule: not one played inside a call; a game that takes joins, or Spotify
/// or something watched that others can follow along.)
fn invitable(a: &discord::model::Activity) -> bool {
    const JOIN: u32 = 2;
    const SYNC: u32 = 16;
    const EMBEDDED: u32 = 256;
    a.flags & EMBEDDED == 0
        && match a.kind {
            0 => a.flags & JOIN != 0,
            2 | 3 => a.flags & SYNC != 0,
            _ => false,
        }
}

fn menu_row(ui: &mut Ui, t: &Theme, glyph: Option<&str>, label: &str, chevron: bool, width: f32) -> egui::Response {
    let label = crate::i18n::tr(label);
    let (r, resp) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    let hot = resp.hovered();
    if hot {
        ui.painter().rect_filled(r, 4.0, t.bg_hover);
    }
    let fg = if hot { t.header_primary } else { t.text_normal };
    let mut x = r.left() + 8.0;
    if let Some(g) = glyph {
        ui.painter().text(pos2(x + 10.0, r.center().y), Align2::CENTER_CENTER, g, icon_font(18.0), fg);
        x += 30.0;
    }
    ui.painter().text(pos2(x, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), fg);
    if chevron {
        ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::CENTER_CENTER, icon::CHEVRON, icon_font(10.0), fg);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A dark, rounded single-line input like Discord's forms.
fn form_input(ui: &mut Ui, t: &Theme, text: &mut String, hint: &str, max: usize, id: egui::Id) -> egui::Response {
    let out = Frame::none()
        .fill(t.input_bg)
        .rounding(8.0)
        .stroke(Stroke::new(1.0_f32, t.border_subtle))
        .inner_margin(Margin::symmetric(10.0, 9.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                TextEdit::singleline(text)
                    .id(id)
                    .frame(false)
                    .desired_width(ui.available_width())
                    .hint_text(RichText::new(hint).color(t.text_muted))
                    .font(FontId::proportional(15.0))
                    .text_color(t.text_normal)
                    .char_limit(max),
            )
        });
    if out.inner.has_focus() {
        ui.painter().rect_stroke(out.response.rect, 8.0, Stroke::new(1.0_f32, t.accent));
    }
    out.inner
}

/// Buttons and combo boxes styled as Discord's form inputs.
fn input_look(ui: &mut Ui, t: &Theme) {
    ui.style_mut().spacing.button_padding = vec2(12.0, 11.0);
    let w = &mut ui.visuals_mut().widgets;
    for s in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.weak_bg_fill = t.input_bg;
        s.bg_fill = t.input_bg;
        s.rounding = egui::Rounding::same(8.0);
        s.expansion = 0.0;
    }
    w.inactive.bg_stroke = Stroke::new(1.0_f32, t.border_subtle);
    w.hovered.bg_stroke = Stroke::new(1.0_f32, t.interactive_muted);
    w.open.bg_stroke = Stroke::new(1.0_f32, t.accent);
}

pub(super) fn checkbox(ui: &mut Ui, t: &Theme, on: &mut bool, label: &str) -> egui::Response {
    let g = ui.painter().layout_no_wrap(crate::i18n::tr(label).to_string(), FontId::proportional(14.0), t.text_normal);
    let (r, resp) = ui.allocate_exact_size(vec2(26.0 + g.size().x, 24.0), Sense::click());
    let b = Rect::from_center_size(pos2(r.left() + 10.0, r.center().y), vec2(20.0, 20.0));
    if *on {
        ui.painter().rect_filled(b, 5.0, t.accent);
        ui.painter().text(b.center(), Align2::CENTER_CENTER, icon::CHECK, icon_font(11.0), Color32::WHITE);
    } else {
        ui.painter().rect_stroke(b, 5.0, Stroke::new(1.5_f32, if resp.hovered() { t.interactive_hover } else { t.interactive_normal }));
    }
    ui.painter().galley(pos2(r.left() + 28.0, r.center().y - g.size().y / 2.0), g, t.text_normal);
    if resp.clicked() {
        *on = !*on;
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Modal chrome: dimmed app, centred card, title, close. Returns false on close
/// (`click_off`: a click on the dimmed app closes it too).
fn modal(ctx: &egui::Context, t: &Theme, id: &str, title: &str, width: f32, click_off: bool, body: impl FnOnce(&mut Ui)) -> bool {
    let mut open = !ctx.input(|i| i.key_pressed(Key::Escape));
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new((id, "dim"))).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (_, r) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(170));
        // (The dim itself: a click in a drop-down or date picker isn't one.)
        open &= !(click_off && r.clicked() && !ctx.memory(|m| m.any_popup_open()));
    });
    egui::Area::new(egui::Id::new(id)).order(Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
        ui.ctx().move_to_top(ui.layer_id());
        // Discord's modal card (2026-11-22): surface-high, 1 px border-normal
        // (rgba(143,143,152,.2)), 12 px corners.
        Frame::none()
            .fill(t.surface_high)
            .rounding(12.0)
            .stroke(Stroke::new(1.0_f32, super::modal_border(t)))
            .shadow(POPOUT_SHADOW)
            .inner_margin(Margin::same(16.0))
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                let top = ui.cursor().min;
                ui.label(RichText::new(crate::i18n::tr(title)).font(bold_font(20.0)).color(t.header_primary));
                let x = Rect::from_center_size(pos2(top.x + width - 10.0, top.y + 12.0), vec2(26.0, 26.0));
                let xr = ui.interact(x, egui::Id::new((id, "close")), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(15.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
                open &= !xr.clicked();
                ui.add_space(20.0);
                body(ui);
            });
    });
    open
}

fn section_label(ui: &mut Ui, t: &Theme, text: &str) {
    let text = crate::i18n::tr(text);
    ui.label(RichText::new(text).font(bold_font(14.0)).color(t.header_primary));
    ui.add_space(8.0);
}

/// `name` cut to `max` characters with "..." after, as Discord web cuts a
/// default thread name.
fn cut_thread_name(name: &str, max: usize) -> String {
    match name.char_indices().nth(max) {
        Some((end, _)) => format!("{}...", &name[..end]),
        None => name.to_string(),
    }
}

/// Discord web's default thread name from a message's text: the first
/// line, trimmed, without leading spaces, "#" or "-", then as many whole
/// words (with the spaces and punctuation after them) as fit in 40
/// characters. A first word longer than that is cut with "...".
fn thread_name_from_text(text: &str) -> String {
    // Discord's word separators: white space and these.
    const PUNCTUATION: &str = "!@#$%^&*()_-+={}[]:\";'<>?,./";
    let is_separator = |c: char| c.is_whitespace() || PUNCTUATION.contains(c);
    let line = text.split('\n').next().unwrap_or("").trim().trim_start_matches([' ', '#', '-']);
    // Runs of word and separator characters, a word first (maybe empty).
    let (mut end, mut len, mut in_word, mut run_len) = (0, 0, true, 0);
    let mut first_run = true;
    for (i, c) in line.char_indices() {
        if is_separator(c) == in_word {
            // A run ends at `i`: keep it if it fits (the first always).
            if !first_run && len + run_len > 40 {
                return cut_thread_name(&line[..end], 40);
            }
            (end, len, first_run, in_word, run_len) = (i, len + run_len, false, !in_word, 0);
        }
        run_len += 1;
    }
    if first_run || len + run_len <= 40 {
        end = line.len();
    }
    cut_thread_name(&line[..end], 40)
}

pub(super) fn poll_closed(poll: &Poll) -> bool {
    poll.finalized() || poll.expiry.as_deref().and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok())
        .is_some_and(|end| end <= Local::now())
}

/// "23h left" / "3d left" / "Poll closed".
fn time_left(poll: &Poll) -> String {
    if poll.finalized() {
        return crate::i18n::tr("Poll closed").into();
    }
    let Some(end) = poll.expiry.as_deref().and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok()) else { return String::new() };
    let left = end.with_timezone(&Local) - Local::now();
    if left <= chrono::Duration::zero() {
        crate::i18n::tr("Poll closed").into()
    } else if left.num_days() >= 1 {
        crate::i18n::trf("{n}d left", &[("n", &left.num_days())])
    } else if left.num_hours() >= 1 {
        crate::i18n::trf("{n}h left", &[("n", &left.num_hours())])
    } else {
        crate::i18n::trf("{n}m left", &[("n", &left.num_minutes().max(1))])
    }
}

fn emoji_json(e: &PickedEmoji) -> Value {
    match e {
        PickedEmoji::Unicode(s) => json!({ "name": crate::emoji::qualified(s) }),
        PickedEmoji::Custom { id, name, animated } => json!({ "id": id.to_string(), "name": name, "animated": animated }),
    }
}

fn emoji_image(e: &PickedEmoji) -> String {
    match e {
        PickedEmoji::Unicode(s) => crate::emoji::twemoji_url(s),
        PickedEmoji::Custom { id, animated, .. } => format!("https://cdn.discordapp.com/emojis/{id}.{}?size=48", if *animated { "gif" } else { "png" }),
    }
}

fn reaction_image(e: &discord::model::ReactionEmoji) -> Option<String> {
    match (e.id, e.name.as_deref()) {
        (Some(id), _) => Some(format!("https://cdn.discordapp.com/emojis/{id}.{}?size=48", if e.animated { "gif" } else { "png" })),
        (None, Some(n)) if !n.is_empty() => Some(crate::emoji::twemoji_url(n)),
        _ => None,
    }
}

/// A slash command (or one of its subcommands) as the launcher lists it.
struct CommandEntry {
    app: String,
    app_icon: Option<String>,
    cmd: Value,
    path: Vec<String>,
    description: String,
}

impl CommandEntry {
    fn label(&self) -> String {
        let mut s = format!("/{}", self.cmd["name"].as_str().unwrap_or(""));
        for p in &self.path {
            s.push(' ');
            s.push_str(p);
        }
        s
    }
}

/// Chat-input commands from an application-command-index reply, with
/// subcommands spread out like Discord's list.
fn command_entries(index: &Value) -> Vec<CommandEntry> {
    let apps: Vec<&Value> = index["applications"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let app_of = |id: &str| apps.iter().find(|a| a["id"].as_str() == Some(id));
    let mut out = Vec::new();
    for cmd in index["application_commands"].as_array().into_iter().flatten() {
        if cmd["type"].as_u64().unwrap_or(1) != 1 {
            continue;
        }
        let app_id = cmd["application_id"].as_str().unwrap_or("");
        let app = app_of(app_id);
        let app_name = app.and_then(|a| a["name"].as_str()).unwrap_or("App").to_string();
        let app_icon = app.and_then(|a| a["icon"].as_str()).map(|h| format!("https://cdn.discordapp.com/app-icons/{app_id}/{h}.png?size=64"));
        let entry = |path: Vec<String>, desc: &Value| CommandEntry {
            app: app_name.clone(),
            app_icon: app_icon.clone(),
            cmd: cmd.clone(),
            path,
            description: desc.as_str().unwrap_or("").to_string(),
        };
        let opts = cmd["options"].as_array().cloned().unwrap_or_default();
        let subs: Vec<&Value> = opts.iter().filter(|o| matches!(o["type"].as_u64(), Some(1 | 2))).collect();
        if subs.is_empty() {
            out.push(entry(Vec::new(), &cmd["description"]));
            continue;
        }
        for s in subs {
            let name = s["name"].as_str().unwrap_or("").to_string();
            if s["type"].as_u64() == Some(2) {
                for leaf in s["options"].as_array().into_iter().flatten().filter(|o| o["type"].as_u64() == Some(1)) {
                    out.push(entry(vec![name.clone(), leaf["name"].as_str().unwrap_or("").to_string()], &leaf["description"]));
                }
            } else {
                out.push(entry(vec![name], &s["description"]));
            }
        }
    }
    out
}

/// Discord's ID for a built-in command (negative, as its client numbers
/// them), the key its use is counted under.
fn builtin_id(name: &str) -> Option<&'static str> {
    Some(match name {
        "shrug" => "-1",
        "tableflip" => "-2",
        "unflip" => "-3",
        "tts" => "-4",
        "me" => "-5",
        "spoiler" => "-6",
        "nick" => "-7",
        "thread" => "-10",
        "kick" => "-11",
        "ban" => "-12",
        "timeout" => "-13",
        "msg" => "-14",
        "leave" => "-15",
        "sticker" => "-17",
        "schedule" => "-19",
        _ => return None,
    })
}

/// An option of a built-in command: (type, name, description, required).
fn builtin_option(kind: u8, name: &str, desc: &str, required: bool) -> Value {
    json!({ "type": kind, "name": name, "description": crate::i18n::tr(desc), "required": required })
}

/// A choice list for a built-in option: (value, label).
fn builtin_choices(list: &[(i64, &str)]) -> Value {
    Value::Array(list.iter().map(|(v, n)| json!({ "name": crate::i18n::tr(n), "value": v })).collect())
}

/// Discord's built-in commands (web module 12115 and its integrations
/// list), each only where Discord offers it: /tts with the setting on and
/// Send Text-to-Speech, /nick with a nickname permission, /thread where you
/// can start one, /kick /ban /timeout with their permissions, /leave in a
/// group DM.
fn builtin_commands(app: &RustCord, channel: Id) -> Vec<CommandEntry> {
    const SEND_TTS_MESSAGES: u64 = 1 << 12;
    const KICK_MEMBERS: u64 = 1 << 1;
    const BAN_MEMBERS: u64 = 1 << 2;
    const MANAGE_NICKNAMES: u64 = 1 << 27;
    const CREATE_PUBLIC_THREADS: u64 = 1 << 35;
    const MODERATE_MEMBERS: u64 = 1 << 40;
    let ch = app.store.channels.get(&channel);
    let guild = ch.and_then(|c| c.guild_id);
    let perms = ch.and_then(|c| app.store.channel_perms(c)).unwrap_or(0);
    let server = guild.map_or(0, |g| app.store.guild_perms(g));
    let message = |required: bool| builtin_option(3, "message", "Your message", required);
    let mut list: Vec<(&str, &str, Vec<Value>)> = vec![
        ("shrug", "Appends ¯\\_(ツ)_/¯ to your message.", vec![message(false)]),
        ("tableflip", "Appends (╯°□°)╯︵ ┻━┻ to your message.", vec![message(false)]),
        ("unflip", "Appends ┬─┬ノ( º _ ºノ) to your message.", vec![message(false)]),
    ];
    if guild.is_some() && perms & SEND_TTS_MESSAGES != 0 && app.tts_enabled() {
        list.push(("tts", "Use text-to-speech to read the message to all members currently viewing the channel.", vec![message(true)]));
    }
    list.push(("me", "Displays text with emphasis.", vec![message(true)]));
    list.push(("spoiler", "Marks your message as a spoiler.", vec![message(true)]));
    if guild.is_some() && perms & (discord::model::permissions::CHANGE_NICKNAME | MANAGE_NICKNAMES) != 0 {
        let mut nick = builtin_option(3, "new_nick", "New nickname", false);
        nick["max_length"] = json!(32);
        list.push(("nick", "Change nickname on this server.", vec![nick]));
    }
    let threadable = ch.is_some_and(|c| matches!(c.kind, channel_kind::GUILD_TEXT | channel_kind::GUILD_ANNOUNCEMENT));
    if threadable && perms & CREATE_PUBLIC_THREADS != 0 {
        let mut name = builtin_option(3, "name", "Type a name for your thread", true);
        name["max_length"] = json!(100);
        list.push(("thread", "Start new thread", vec![name, builtin_option(3, "message", "Type the first message in your thread", true)]));
    }
    if guild.is_some() {
        let user = |desc: &str| builtin_option(6, "user", desc, true);
        if server & KICK_MEMBERS != 0 {
            list.push(("kick", "Kick user", vec![user("The user to kick"), builtin_option(3, "reason", "The reason for kicking, if any", false)]));
        }
        if server & BAN_MEMBERS != 0 {
            let mut history = builtin_option(4, "delete_messages", "How much of their recent message history to delete", true);
            history["choices"] = builtin_choices(&[
                (0, "Don't Delete Any"),
                (3600, "Previous Hour"),
                (6 * 3600, "Previous 6 Hours"),
                (12 * 3600, "Previous 12 Hours"),
                (86_400, "Previous 24 Hours"),
                (3 * 86_400, "Previous 3 Days"),
                (7 * 86_400, "Previous 7 Days"),
            ]);
            list.push(("ban", "Ban user", vec![user("The user to ban"), history, builtin_option(3, "reason", "The reason for banning, if any", false)]));
        }
        if server & MODERATE_MEMBERS != 0 {
            let mut duration = builtin_option(4, "duration", "How long they should be timed out for", true);
            duration["choices"] = builtin_choices(&[(60, "60 secs"), (300, "5 mins"), (600, "10 mins"), (3600, "1 hour"), (86_400, "1 day"), (604_800, "1 week")]);
            list.push(("timeout", "Timeout user", vec![user("The user to timeout"), duration, builtin_option(3, "reason", "The reason for timing them out, if any", false)]));
        }
    }
    list.push(("msg", "Message user", vec![builtin_option(6, "user", "The user to message", true), builtin_option(3, "message", "Message to send", true)]));
    if ch.is_some_and(|c| c.kind == channel_kind::GROUP_DM) {
        let mut silent = builtin_option(5, "silent", "Leave without notifying other members", false);
        silent["description"] = json!(crate::i18n::tr("Leave without notifying other members"));
        list.push(("leave", "Leave Group", vec![silent]));
    }
    list.push(("schedule", "Schedule a message to send later", vec![builtin_option(3, "message", "The message to send", true)]));
    list.into_iter()
        .map(|(name, desc, options)| {
            let desc = crate::i18n::tr(desc);
            CommandEntry {
                app: "Built-in".into(),
                app_icon: None,
                cmd: json!({ "id": builtin_id(name), "name": name, "builtin": true, "description": desc, "options": options }),
                path: Vec::new(),
                description: desc.to_string(),
            }
        })
        .collect()
}

/// The words that start a linked account's commands: the platform's own name
/// first (the one listed), then what people call it ("/fortnite" for Epic
/// Games), which show up once you start typing them.
fn connection_words(kind: &str) -> Vec<&str> {
    match kind {
        "epicgames" => vec!["epicgames", "fortnite"],
        "twitter" => vec!["twitter", "x"],
        "riotgames" => vec!["riotgames", "riot", "valorant"],
        "leagueoflegends" => vec!["leagueoflegends", "league", "lol"],
        "playstation" => vec!["playstation", "psn"],
        "battlenet" => vec!["battlenet", "bnet"],
        "youtube" => vec!["youtube", "yt"],
        other => vec![other],
    }
}

/// The commands for your linked accounts (`/users/@me/connections`): for each
/// one "/platform username" and, where the platform has profile pages,
/// "/platform profile"; Spotify also gets "/spotify playlist <name>" per
/// playlist (`playlists`: None while they load). Picking one puts its text in
/// the message box instead of sending anything.
fn connection_commands(connections: &Value, playlists: Option<&Result<Value, String>>) -> Vec<CommandEntry> {
    let mut out = Vec::new();
    for c in connections.as_array().into_iter().flatten() {
        let Ok(a) = serde_json::from_value::<discord::model::ConnectedAccount>(c.clone()) else { continue };
        if a.kind.is_empty() || a.name.trim().is_empty() || a.kind.contains(char::is_whitespace) {
            continue;
        }
        let platform = super::brand_icons::platform_name(&a.kind);
        for (i, word) in connection_words(&a.kind).into_iter().enumerate() {
            // Each linked account is its own section with its own icon on the rail,
            // like an app's commands.
            let entry = |path: &[&str], insert: Option<&str>, description: String| CommandEntry {
                app: platform.clone(),
                app_icon: None,
                cmd: json!({ "name": word, "connection": a.kind, "insert": insert, "alias": i > 0 }),
                path: path.iter().map(|s| s.to_string()).collect(),
                description,
            };
            out.push(entry(&["username"], Some(&a.name), crate::i18n::trf("Your {platform} username: {name}", &[("platform", &platform), ("name", &a.name)])));
            if let Some(link) = a.link() {
                out.push(entry(&["profile"], Some(&link), crate::i18n::trf("A link to your {platform} profile", &[("platform", &platform)])));
            }
            if a.kind == "spotify" {
                match playlists {
                    Some(Ok(list)) => {
                        let list: Vec<(&str, &str)> = list.as_array().into_iter().flatten().filter_map(|p| Some((p.get(0)?.as_str()?, p.get(1)?.as_str()?))).collect();
                        if list.is_empty() {
                            out.push(entry(&["playlist"], None, crate::i18n::tr("No public playlists on your Spotify profile").into()));
                        }
                        for (name, url) in list {
                            out.push(entry(&["playlist", name], Some(url), crate::i18n::tr("A link to this playlist").into()));
                        }
                    }
                    Some(Err(e)) => out.push(entry(&["playlist"], None, crate::i18n::trf("Couldn't load your playlists: {error}", &[("error", &e)]))),
                    None => out.push(entry(&["playlist"], None, crate::i18n::tr("Loading your playlists…").into())),
                }
            }
        }
    }
    out
}

/// Whether the launcher lists this entry for what's typed after "/" (`q`,
/// lowercase): names that start with it first, then anything containing it.
/// Nicknames ("/fortnite") only once they're being typed.
fn entry_matches(e: &CommandEntry, q: &str) -> bool {
    let label = e.label().trim_start_matches('/').to_lowercase();
    if e.cmd["alias"].as_bool() == Some(true) {
        return !q.is_empty() && label.starts_with(q);
    }
    q.is_empty() || label.contains(q)
}

/// The value options of a command at `path` (below its subcommands).
fn option_defs(cmd: &Value, path: &[String]) -> Vec<Value> {
    let mut opts = cmd["options"].as_array().cloned().unwrap_or_default();
    for seg in path {
        opts = opts
            .iter()
            .find(|o| o["name"].as_str() == Some(seg.as_str()))
            .and_then(|o| o["options"].as_array().cloned())
            .unwrap_or_default();
    }
    opts.into_iter().filter(|o| !matches!(o["type"].as_u64(), Some(1 | 2))).collect()
}

/// Only saved content counts. Removing a file never submits the text draft.
fn removal_empties_message(m: &Message) -> bool {
    m.attachments.len() == 1 && m.content.trim().is_empty() && m.sticker_items.is_empty()
        && m.embeds.is_empty() && m.components.is_empty() && m.poll.is_none() && !m.is_forward()
}

fn remaining_attachments(m: &Message, removed: Id) -> Value {
    let keep: Vec<_> = m.attachments.iter().filter(|a| a.id != removed).map(|a| json!({ "id": a.id })).collect();
    json!({ "attachments": keep })
}

impl RustCord {
    // ---- "+" menu -----------------------------------------------------------

    /// The "+" button was clicked: toggle the menu above it.
    pub(super) fn toggle_plus_menu(&mut self, ch: Id, button: Rect) {
        if self.compose.plus_menu.is_some_and(|(c, _, _)| c == ch) {
            self.compose.plus_menu = None;
        } else {
            self.compose.plus_menu = Some((ch, button, self.ctx.cumulative_pass_nr()));
        }
    }

    pub(super) fn plus_menu_ui(&mut self, ctx: &egui::Context) {
        let Some((ch, button, opened)) = self.compose.plus_menu else { return };
        let Some(channel) = self.store.channels.get(&ch).cloned() else {
            self.compose.plus_menu = None;
            return;
        };
        let t = self.theme.clone();
        let perms = self.store.channel_perms(&channel);
        let has = |bit: u64| perms.map_or(true, |p| p & bit != 0);
        let guild_text = channel.guild_id.is_some() && matches!(channel.kind, 0 | 5);
        let invitable: Vec<discord::model::Activity> = self.store.my_activities.iter().filter(|a| invitable(a)).cloned().collect();
        let where_to = match channel.kind {
            discord::model::channel_kind::DM => format!("@{}", self.store.label(&channel)),
            discord::model::channel_kind::GROUP_DM => self.store.label(&channel),
            _ => format!("#{}", self.store.label(&channel)),
        };
        enum Pick {
            Upload,
            TextFile,
            Thread,
            Poll,
            Apps,
            Invite(u8, discord::model::Activity),
            Schedule(DateTime<Local>),
            Custom,
        }
        let mut pick = None;
        let sub_id = egui::Id::new("plus_schedule_sub");
        let mut sub_open = ctx.data(|d| d.get_temp::<bool>(sub_id).unwrap_or(false));
        let mut sched_row = Rect::NOTHING;
        const W: f32 = 185.0;
        let menu = egui::Area::new(egui::Id::new("plus_menu"))
            .order(Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(button.left_top() + vec2(0.0, -8.0))
            .sized_off_screen(ctx)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(t.bg_floating)
                    .rounding(8.0)
                    .stroke(Stroke::new(1.0_f32, t.border_subtle))
                    .shadow(POPOUT_SHADOW)
                    .inner_margin(Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.set_width(W);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let mut other = false;
                        if has(discord::model::permissions::ATTACH_FILES) {
                            let r = menu_row(ui, &t, Some(GLYPH_UPLOAD), "Upload a File", false, W);
                            other |= r.hovered();
                            if r.clicked() {
                                pick = Some(Pick::Upload);
                            }
                            // (Discord: only with something typed.)
                            if self.drafts.get(&ch).is_some_and(|d| !d.is_empty()) {
                                let r = menu_row(ui, &t, Some(GLYPH_UPLOAD), "Upload your message as a file", false, W);
                                other |= r.hovered();
                                if r.clicked() {
                                    pick = Some(Pick::TextFile);
                                }
                            }
                        }
                        if guild_text && has(CREATE_PUBLIC_THREADS) {
                            let r = menu_row(ui, &t, Some(GLYPH_THREAD), "Create Thread", false, W);
                            other |= r.hovered();
                            if r.clicked() {
                                pick = Some(Pick::Thread);
                            }
                        }
                        if has(SEND_POLLS) {
                            let r = menu_row(ui, &t, Some(GLYPH_POLL), "Create Poll", false, W);
                            other |= r.hovered();
                            if r.clicked() {
                                pick = Some(Pick::Poll);
                            }
                        }
                        if has(USE_APPLICATION_COMMANDS) {
                            let r = menu_row(ui, &t, Some(GLYPH_APPS), "Use Apps", false, W);
                            other |= r.hovered();
                            if r.clicked() {
                                pick = Some(Pick::Apps);
                            }
                        }
                        // Invites to what you're doing: a game that takes
                        // joins, Spotify or something to watch along with.
                        for a in &invitable {
                            let (glyph, label, kind) = match a.kind {
                                0 => (crate::style::icon::DPAD, crate::i18n::trf("Invite {channel} to Play {game}", &[("channel", &where_to), ("game", &a.name)]), 1),
                                2 => (crate::style::icon::USER_PLAY, crate::i18n::trf("Invite {channel} to Listen to {name}", &[("channel", &where_to), ("name", &a.name)]), 3),
                                _ => (crate::style::icon::EYE, crate::i18n::trf("Invite {channel} to Watch {name}", &[("channel", &where_to), ("name", &a.name)]), 4),
                            };
                            let r = menu_row(ui, &t, Some(glyph), &label, false, W);
                            other |= r.hovered();
                            if r.clicked() {
                                pick = Some(Pick::Invite(kind, a.clone()));
                            }
                        }
                        let r = menu_row(ui, &t, Some(GLYPH_CALENDAR), "Schedule Message", true, W);
                        if r.hovered() || r.clicked() {
                            sub_open = true;
                        }
                        if other {
                            sub_open = false;
                        }
                        sched_row = r.rect;
                    });
            });
        let mut sub_rect = Rect::NOTHING;
        if sub_open {
            let presets = schedule_presets(Local::now());
            let area = egui::Area::new(egui::Id::new("plus_schedule_menu"))
                .order(Order::Foreground)
                .pivot(Align2::LEFT_CENTER)
                .fixed_pos(pos2(sched_row.right() + 12.0, sched_row.center().y))
                .constrain(true)
                .show(ctx, |ui| {
                    ui.ctx().move_to_top(ui.layer_id());
                    Frame::none()
                        .fill(t.bg_floating)
                        .rounding(8.0)
                        .stroke(Stroke::new(1.0_f32, t.border_subtle))
                        .shadow(POPOUT_SHADOW)
                        .inner_margin(Margin::same(8.0))
                        .show(ui, |ui| {
                            ui.set_width(172.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for (label, at) in &presets {
                                if menu_row(ui, &t, None, label, false, 172.0).clicked() {
                                    pick = Some(Pick::Schedule(*at));
                                }
                            }
                            ui.add_space(4.0);
                            let y = ui.cursor().top();
                            ui.painter().hline((ui.max_rect().left() + 4.0)..=(ui.max_rect().right() - 4.0), y, Stroke::new(1.0_f32, t.border_subtle));
                            ui.add_space(6.0);
                            if menu_row(ui, &t, None, "Custom...", false, 172.0).clicked() {
                                pick = Some(Pick::Custom);
                            }
                        });
                });
            sub_rect = area.response.rect;
        }
        let pressed_outside = ctx.cumulative_pass_nr() > opened + 1
            && ctx.input(|i| i.pointer.any_pressed())
            && ctx
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|p| !menu.response.rect.contains(p) && !sub_rect.contains(p) && !button.contains(p));
        if pick.is_some() || pressed_outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.compose.plus_menu = None;
            sub_open = false;
        }
        ctx.data_mut(|d| d.insert_temp(sub_id, sub_open));
        match pick {
            Some(Pick::Upload) => self.pick_files(ch),
            Some(Pick::TextFile) => {
                let text = self.drafts.get(&ch).cloned().unwrap_or_default();
                let (name, content, rest) = text_as_file(&text);
                self.add_upload_bytes(ch, name, content.into_bytes());
                self.drafts.insert(ch, rest);
                self.compose.focus_composer = true;
            }
            Some(Pick::Thread) => {
                self.compose.new_thread = Some(ThreadDraft { channel: ch, name: String::new(), message: String::new(), private: false, from: None, location: "Plus Button" });
            }
            Some(Pick::Poll) => {
                self.compose.poll = Some(PollDraft { channel: ch, question: String::new(), answers: vec![(String::new(), None), (String::new(), None)], hours: 24, multi: false });
            }
            Some(Pick::Apps) => {
                self.drafts.insert(ch, "/".into());
                self.compose.apps_dismissed = None;
                self.compose.focus_composer = true;
            }
            Some(Pick::Invite(kind, a)) => self.send_activity_invite(ch, kind, &a),
            Some(Pick::Schedule(at)) => self.compose.schedule = Some((ch, at)),
            Some(Pick::Custom) => self.open_schedule_dialog(ch, Local::now() + Duration::minutes(15), crate::features::SchedulePurpose::Compose),
            None => {}
        }
    }

    // ---- scheduled messages -------------------------------------------------

    /// "Scheduling message for 6 November at 1:00 pm ✕" above the composer.
    pub(super) fn schedule_bar(&mut self, ui: &mut Ui, ch: Id) {
        let Some((_, at)) = self.compose.schedule.filter(|(c, _)| *c == ch) else { return };
        let t = self.theme.clone();
        let mut clear = false;
        Frame::none()
            .fill(t.bg_secondary)
            .rounding(egui::Rounding { nw: 8.0, ne: 8.0, sw: 0.0, se: 0.0 })
            .inner_margin(Margin::symmetric(14.0, 7.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::i18n::trf("Scheduling message for {when}", &[("when", &schedule_label(&at))])).size(14.0).color(t.text_normal));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        ui.painter().circle_filled(r.center(), 8.0, if resp.hovered() { t.interactive_hover } else { t.interactive_normal });
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(8.0), t.bg_secondary);
                        clear = resp.on_hover_text(crate::i18n::tr("Cancel scheduling")).clicked();
                    });
                });
            });
        if clear {
            self.compose.schedule = None;
        }
    }

    /// Enter in a composer with a time set: hand the text to Discord's scheduler.
    pub(super) fn send_scheduled(&mut self, ch: Id, text: String) {
        let Some((_, at)) = self.compose.schedule.take() else { return };
        if at <= Local::now() {
            self.toast(crate::i18n::tr("That time has already passed."), true);
            return;
        }
        let content = self.expand_shortcodes(&text, ch);
        let content = self.resolve_mentions(&content, ch);
        let ts =at.with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
        self.ctx.data_mut(|d| d.insert_temp(egui::Id::new("sched_label"), schedule_label(&at)));
        let body = json!({ "channel_id": ch.to_string(), "content": content, "scheduled_timestamp": ts, "flags": 0, "attachments": [] });
        self.api("sched:create", Method::POST, "/users/@me/scheduled-messages", Some(body));
    }

    /// The date-and-time dialog, from `at` (rounded up to the next quarter
    /// hour): the composer's Custom…, a reminder's Custom… or a scheduled
    /// message's new time.
    pub fn open_schedule_dialog(&mut self, channel: Id, at: DateTime<Local>, purpose: crate::features::SchedulePurpose) {
        let minutes = (at.hour() * 60 + at.minute()).div_ceil(15) * 15;
        let (date, minutes) = if minutes >= 1440 { (at.date_naive() + Duration::days(1), 0) } else { (at.date_naive(), minutes) };
        self.compose.schedule_dialog = Some(ScheduleDraft { channel, date, minutes, purpose });
    }

    /// "Schedule Message" (Custom…): date and time, then Set Schedule. Also
    /// Discord's "Set Custom Reminder" (Save) and "Update Scheduled Message" (Update).
    pub(super) fn schedule_dialog_ui(&mut self, ctx: &egui::Context) {
        use crate::features::SchedulePurpose;
        let Some(mut d) = self.compose.schedule_dialog.take() else { return };
        let t = self.theme.clone();
        let mut set = false;
        let mut cancel = false;
        let (title, action) = match d.purpose {
            SchedulePurpose::Compose => ("Schedule Message", "Set Schedule"),
            SchedulePurpose::Reminder(_) => ("Set Custom Reminder", "Save"),
            SchedulePurpose::Reschedule(_) => ("Update Scheduled Message", "Update"),
        };
        let open = modal(ctx, &t, "schedule_dialog", title, 420.0, true, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let half = (ui.available_width() - 12.0) / 2.0;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.label(RichText::new(crate::i18n::tr("Date")).font(bold_font(14.0)).color(t.header_primary));
                        ui.label(RichText::new("*").font(bold_font(14.0)).color(t.danger));
                    });
                    ui.add_space(8.0);
                    ui.scope(|ui| {
                        input_look(ui, &t);
                        let r = ui.add_sized(
                            vec2(half, 40.0),
                            egui_extras::DatePickerButton::new(&mut d.date).id_salt("schedule_date").calendar_week(false).show_icon(false).format("%-d %b %Y"),
                        );
                        ui.painter().text(pos2(r.rect.right() - 16.0, r.rect.center().y), Align2::CENTER_CENTER, GLYPH_CALENDAR, icon_font(15.0), t.interactive_normal);
                    });
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.label(RichText::new(crate::i18n::tr("Time")).font(bold_font(14.0)).color(t.header_primary));
                        ui.label(RichText::new("*").font(bold_font(14.0)).color(t.danger));
                    });
                    ui.add_space(8.0);
                    let fmt = |m: u32| {
                        let tt = chrono::NaiveTime::from_hms_opt(m / 60, m % 60, 0).unwrap_or_default();
                        crate::dates::format(&NaiveDate::default().and_time(tt), crate::dates::Format::Time)
                    };
                    ui.scope(|ui| {
                        input_look(ui, &t);
                        crate::ui::select::Select::from_id_salt("schedule_time").width(half - 24.0).selected_text(RichText::new(fmt(d.minutes)).size(15.0)).height(260.0).show_ui(ui, |ui| {
                            for m in (0..1440).step_by(15) {
                                crate::ui::select::option_value(ui, &mut d.minutes, m, fmt(m));
                            }
                        });
                    });
                });
            });
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let w = (ui.available_width() - 12.0) / 2.0;
                cancel = Button::secondary("Cancel").width(w).show(ui, &t).clicked();
                set = Button::primary(action).width(w).show(ui, &t).clicked();
            });
        });
        if set {
            let at = d.date.and_hms_opt(d.minutes / 60, d.minutes % 60, 0).and_then(|n| Local.from_local_datetime(&n).earliest());
            // Discord's scheduler takes 10 minutes to 8 days from now.
            let soon = Local::now() + Duration::seconds(600);
            let far = Local::now() + Duration::seconds(691_200);
            match (at, d.purpose) {
                (Some(at), SchedulePurpose::Reminder(message)) if at > Local::now() => {
                    self.save_message(d.channel, message, Some(at.with_timezone(&chrono::Utc)), crate::saved::Source::ContextMenu);
                    return;
                }
                (Some(at), SchedulePurpose::Compose | SchedulePurpose::Reschedule(_)) if at < soon => self.toast(crate::i18n::tr("Scheduled time is too soon"), true),
                (Some(at), SchedulePurpose::Compose | SchedulePurpose::Reschedule(_)) if at > far => self.toast(crate::i18n::tr("Scheduled time is too far away"), true),
                (Some(at), SchedulePurpose::Compose) => {
                    self.compose.schedule = Some((d.channel, at));
                    return;
                }
                (Some(at), SchedulePurpose::Reschedule(id)) => {
                    let ts = at.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    self.api(&format!("inbox:sched:edit:{id}"), Method::PATCH, format!("/users/@me/scheduled-messages/{id}"), Some(json!({ "scheduled_timestamp": ts })));
                    return;
                }
                _ => self.toast(crate::i18n::tr("Pick a time in the future."), true),
            }
        }
        if open && !cancel {
            self.compose.schedule_dialog = Some(d);
        }
    }

    pub(super) fn attachment_dialogs_ui(&mut self, ctx: &egui::Context) {
        if let Some(mut d) = self.compose.upload_edit.take() {
            let Some(upload) = self.uploads.get_mut(&d.channel).and_then(|list| list.iter_mut().find(|u| u.uri == d.uri)) else { return };
            let t = &self.theme;
            let mut save = false;
            let mut cancel = false;
            let open = modal(ctx, t, "modify_attachment", "Modify Attachment", 408.0, true, |ui| {
                section_label(ui, t, "Filename");
                let name = form_input(ui, t, &mut d.name, "", 256, egui::Id::new(("upload_name", &d.uri)));
                ui.add_space(16.0);
                section_label(ui, t, "Description");
                Frame::none().fill(t.input_bg).rounding(8.0).inner_margin(10.0).show(ui, |ui| {
                    ScrollArea::vertical().max_height(112.0).show(ui, |ui| {
                        ui.add(TextEdit::multiline(&mut d.description)
                            .id(egui::Id::new(("upload_alt", &d.uri)))
                            .hint_text(crate::i18n::tr("Enter a description... (optional)"))
                            .desired_rows(3).desired_width(f32::INFINITY).char_limit(1024)
                            .frame(false).text_color(t.text_normal));
                    });
                });
                ui.add_space(16.0);
                checkbox(ui, t, &mut d.spoiler, "Mark as spoiler");
                ui.add_space(20.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let base = d.name.trim().trim_start_matches("SPOILER_");
                    let valid = !base.trim().is_empty() && !base.contains(['/', '\\', '\0']);
                    save = Button::primary("Save").enabled(valid).show(ui, t).clicked()
                        || (valid && name.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                    cancel = Button::secondary("Cancel").show(ui, t).clicked();
                });
            });
            if open && !cancel && !save {
                self.compose.upload_edit = Some(d);
            } else {
                if save {
                    let name = d.name.trim();
                    upload.name = name.trim_start_matches("SPOILER_").to_owned();
                    upload.spoiler = d.spoiler || name.starts_with("SPOILER_");
                    upload.description = d.description;
                }
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(("composer", d.channel.0))));
            }
        }
        let Some((ch, msg, id)) = self.compose.remove_attachment.take() else { return };
        let Some(m) = self.store.message(ch, msg) else { return };
        if Some(m.author.id) != self.store.me_id() || m.meta.deleted || m.meta.failed || m.meta.pending
            || !self.editing.as_ref().is_some_and(|e| e.channel == ch && e.msg == msg)
            || self.compose.removing.iter().any(|(_, _, pending, _)| *pending == msg) {
            return;
        }
        let Some(file) = m.attachments.iter().find(|a| a.id == id) else { return };
        let delete = removal_empties_message(m);
        let (title, subtitle, action) = if delete {
            ("Delete Message", "Are you sure you want to delete this message?", "Delete")
        } else {
            ("Are you sure?", "This will remove this attachment from this message permanently.", "Remove Attachment")
        };
        let answer = Alert::new("remove_attachment", crate::i18n::tr(title), Button::critical(action))
            .subtitle(crate::i18n::tr(subtitle))
            .enter_confirms()
            .show(ctx, &self.theme, |ui| {
                ui.label(RichText::new(&file.filename).color(self.theme.text_normal));
            });
        if answer.confirm {
            if delete {
                self.delete_message(ch, msg);
            } else {
                let body = remaining_attachments(m, id);
                let tag = format!("remove-attachment:{msg}");
                self.api(&tag, Method::PATCH, format!("/channels/{ch}/messages/{msg}"), Some(body));
                self.compose.removing.push((tag, ch, msg, id));
            }
        } else if !answer.cancel {
            self.compose.remove_attachment = Some((ch, msg, id));
        }
    }

    // ---- polls --------------------------------------------------------------

    /// Discord's "Create a Poll" dialog.
    pub(super) fn poll_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.compose.poll.take() else { return };
        let t = self.theme.clone();
        let mut post = false;
        let mut pick_emoji: Option<(usize, Pos2)> = None;
        let busy = self.api_busy("poll:create");
        // Clicking off closes it only while nothing is written (and not while
        // its emoji picker, which sits outside the card, is open).
        let empty = d.question.is_empty() && d.answers.iter().all(|(a, e)| a.is_empty() && e.is_none());
        let click_off = empty && !busy && self.emoji_picker.is_none();
        let open = modal(ctx, &t, "poll_dialog", "Create a Poll", 448.0, click_off, |ui| {
            section_label(ui, &t, "Question");
            form_input(ui, &t, &mut d.question, "What question do you want to ask?", 300, egui::Id::new("poll_question"));
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.label(RichText::new(format!("{} / 300", d.question.chars().count())).size(12.0).color(t.text_muted));
            });
            ui.add_space(14.0);
            section_label(ui, &t, "Answers");
            let mut remove = None;
            let n = d.answers.len();
            let full = ui.available_width() - 16.0;
            for (i, (text, emoji)) in d.answers.iter_mut().enumerate() {
                let row = Frame::none()
                    .fill(t.input_bg)
                    .rounding(8.0)
                    .stroke(Stroke::new(1.0_f32, t.border_subtle))
                    .inner_margin(Margin::symmetric(8.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_width(full);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (er, eresp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                            let eresp = eresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            match emoji.as_ref() {
                                Some(e) => egui::Image::new(emoji_image(e)).paint_at(ui, er.shrink(2.0)),
                                None => {
                                    let c = if eresp.hovered() { t.interactive_hover } else { t.interactive_normal };
                                    ui.painter().text(er.center(), Align2::CENTER_CENTER, icon::EMOJI, icon_font(17.0), c);
                                }
                            }
                            if eresp.on_hover_text(crate::i18n::tr("Add an emoji")).clicked() {
                                pick_emoji = Some((i, er.right_bottom()));
                            }
                            ui.add(
                                TextEdit::singleline(text)
                                    .id(egui::Id::new(("poll_answer", i)))
                                    .frame(false)
                                    .desired_width(full - 24.0 - 24.0 - 16.0)
                                    .hint_text(RichText::new(crate::i18n::tr("Type your answer")).color(t.text_muted))
                                    .font(FontId::proportional(15.0))
                                    .text_color(t.text_normal)
                                    .char_limit(55),
                            );
                            let (tr, tresp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                            let tresp = tresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            let c = if tresp.hovered() { t.danger } else { t.interactive_normal };
                            ui.painter().text(tr.center(), Align2::CENTER_CENTER, icon::DELETE, icon_font(15.0), c);
                            if tresp.on_hover_text(crate::i18n::tr("Remove answer")).clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                let _ = row;
                if i + 1 < n {
                    ui.add_space(8.0);
                }
            }
            if let Some(i) = remove {
                if d.answers.len() > 2 {
                    d.answers.remove(i);
                } else {
                    d.answers[i] = (String::new(), None);
                }
            }
            if d.answers.len() < 10 {
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let g = ui.painter().layout_no_wrap(crate::i18n::tr("Add another answer").into(), bold_font(14.0), t.header_primary);
                    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 44.0, 36.0), Sense::click());
                    ui.painter().rect_filled(r, 8.0, if resp.hovered() { overlay(0.2) } else { overlay(0.12) });
                    ui.painter().text(pos2(r.left() + 18.0, r.center().y), Align2::CENTER_CENTER, icon::ADD, icon_font(12.0), t.header_primary);
                    ui.painter().galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, t.header_primary);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        d.answers.push((String::new(), None));
                    }
                });
            }
            ui.add_space(16.0);
            section_label(ui, &t, "Duration");
            let label = POLL_HOURS.iter().find(|(h, _)| *h == d.hours).map(|(_, l)| crate::i18n::tr(l)).unwrap_or(crate::i18n::tr("24 hours"));
            ui.scope(|ui| {
                input_look(ui, &t);
                crate::ui::select::Select::from_id_salt("poll_duration").width(ui.available_width() - 8.0).selected_text(RichText::new(label).size(15.0)).show_ui(ui, |ui| {
                    for (h, l) in POLL_HOURS {
                        crate::ui::select::option_value(ui, &mut d.hours, *h, crate::i18n::tr(l));
                    }
                });
            });
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                checkbox(ui, &t, &mut d.multi, "Allow Multiple Answers");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ready = !d.question.trim().is_empty() && d.answers.iter().filter(|(a, _)| !a.trim().is_empty()).count() >= 1 && !busy;
                    post = Button::primary(if busy { "Posting…" } else { "Post" }).enabled(ready).show(ui, &t).clicked();
                });
            });
        });
        if let Some((i, at)) = pick_emoji {
            self.open_emoji_picker(PickerTarget::PollAnswer(i), at + vec2(8.0, -200.0));
        }
        if post {
            let answers: Vec<Value> = d
                .answers
                .iter()
                .filter(|(a, _)| !a.trim().is_empty())
                .map(|(a, e)| {
                    let mut media = json!({ "text": a.trim() });
                    if let Some(e) = e {
                        media["emoji"] = emoji_json(e);
                    }
                    json!({ "poll_media": media })
                })
                .collect();
            let body = json!({
                "content": "",
                "nonce": Id::from_timestamp_ms(crate::app::now_ms()).0.to_string(),
                "poll": {
                    "question": { "text": d.question.trim() },
                    "answers": answers,
                    "duration": d.hours,
                    "allow_multiselect": d.multi,
                    "layout_type": 1,
                },
            });
            self.api("poll:create", Method::POST, format!("/channels/{}/messages", d.channel), Some(body));
        }
        if open {
            self.compose.poll = Some(d);
        }
    }

    /// Vote (or take your votes back with an empty list): shown at once,
    /// put back if Discord refuses. In a server you only preview, Discord's
    /// alert asks you to join first instead.
    pub(super) fn vote_poll(&mut self, ch: Id, msg: Id, answers: Vec<u32>) {
        let ask = if answers.is_empty() { super::discover::JoinAsk::RemoveVote } else { super::discover::JoinAsk::Vote };
        if self.join_first(ch, ask) {
            return;
        }
        let before = self.set_poll_answers(ch, msg, &answers);
        self.poll_undo.push((ch, msg, before));
        let ids: Vec<String> = answers.iter().map(|a| a.to_string()).collect();
        self.api(&format!("poll:vote:{msg}"), Method::PUT, format!("/channels/{ch}/polls/{msg}/answers/@me"), Some(json!({ "answer_ids": ids })));
    }

    /// Make `answers` your votes in a poll here; gives back the ones before.
    fn set_poll_answers(&mut self, ch: Id, msg: Id, answers: &[u32]) -> Vec<u32> {
        let Some(poll) = self.store.message_mut(ch, msg).and_then(|m| m.poll.as_mut()) else { return Vec::new() };
        let mine: Vec<u32> = poll.results.as_ref().map(|r| r.answer_counts.iter().filter(|c| c.me_voted).map(|c| c.id).collect()).unwrap_or_default();
        for a in mine.iter().filter(|a| !answers.contains(a)) {
            poll.apply_vote(*a, false, true);
        }
        for a in answers.iter().filter(|a| !mine.contains(a)) {
            poll.apply_vote(*a, true, true);
        }
        mine
    }

    /// Discord's answers to poll votes: a refused vote goes back to the
    /// answers before it (and any later vote on that poll is left to the
    /// gateway's own vote events).
    fn poll_votes_answered(&mut self) {
        let mut i = 0;
        while i < self.poll_undo.len() {
            let (ch, msg, _) = self.poll_undo[i];
            // The oldest vote on a poll is the one answered first.
            let first = self.poll_undo.iter().position(|(_, m, _)| *m == msg) == Some(i);
            match first.then(|| self.api_take(&format!("poll:vote:{msg}"))).flatten() {
                None => i += 1,
                Some(Ok(_)) => {
                    self.poll_undo.remove(i);
                }
                Some(Err(e)) => {
                    let (_, _, before) = self.poll_undo.remove(i);
                    self.poll_undo.retain(|(_, m, _)| *m != msg);
                    self.set_poll_answers(ch, msg, &before);
                    self.toast(crate::i18n::trf("Couldn't vote: {error}", &[("error", &e)]), true);
                }
            }
        }
    }

    /// A poll in a message, Discord's card: question, answers to pick (then
    /// Vote), or the results with bars once you've voted or it's closed.
    pub(super) fn poll_ui(&self, ui: &mut Ui, m: &Message, poll: &Poll, actions: &mut Vec<UiAction>) {
        let t = &self.theme;
        let sel_id = egui::Id::new(("poll_sel", m.id.0));
        let res_id = egui::Id::new(("poll_res", m.id.0));
        let mut sel: Vec<u32> = ui.data(|d| d.get_temp(sel_id).unwrap_or_default());
        let mut peek = ui.data(|d| d.get_temp::<bool>(res_id).unwrap_or(false));
        let closed = poll_closed(poll);
        let voted = poll.voted();
        let results = voted || closed || peek;
        let total = poll.total_votes();
        let top = poll.answers.iter().map(|a| poll.votes(a.answer_id).0).max().unwrap_or(0);
        let w = ui.available_width().min(460.0);
        Frame::none()
            .fill(t.bg_secondary)
            .rounding(8.0)
            .stroke(Stroke::new(1.0_f32, t.border_subtle))
            .inner_margin(Margin::same(16.0))
            .show(ui, |ui| {
                ui.set_width(w - 32.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(RichText::new(poll.question.text.as_deref().unwrap_or("")).font(bold_font(17.0)).color(t.header_primary)).wrap());
                ui.add_space(4.0);
                let sub = if poll.allow_multiselect { crate::i18n::tr("Select one or more answers") } else { crate::i18n::tr("Select one answer") };
                ui.label(RichText::new(sub).size(13.0).color(t.text_muted));
                ui.add_space(12.0);
                for (i, a) in poll.answers.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(8.0);
                    }
                    let (votes, mine) = poll.votes(a.answer_id);
                    let picked = sel.contains(&a.answer_id);
                    let (row, resp) = ui.allocate_exact_size(vec2(w - 32.0, 46.0), Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let p = ui.painter();
                    if results {
                        if resp.clicked() {
                            actions.push(UiAction::OpenVotes { channel: m.channel_id, msg: m.id, answer: Some(a.answer_id) });
                        }
                        p.rect_filled(row, 8.0, overlay(0.05));
                        let pct = if total == 0 { 0.0 } else { votes as f32 / total as f32 };
                        if pct > 0.0 {
                            let fill = Rect::from_min_size(row.min, vec2(row.width() * pct, row.height()));
                            let c = if mine { t.accent.gamma_multiply(0.45) } else if closed && votes == top { overlay(0.18) } else { overlay(0.1) };
                            p.rect_filled(fill, 8.0, c);
                        }
                        if mine {
                            p.rect_stroke(row, 8.0, Stroke::new(1.5_f32, t.accent));
                        }
                    } else {
                        p.rect_filled(row, 8.0, if resp.hovered() { overlay(0.1) } else { overlay(0.05) });
                        if picked {
                            p.rect_stroke(row, 8.0, Stroke::new(1.5_f32, t.accent));
                        }
                    }
                    let mut x = row.left() + 14.0;
                    if let Some(url) = a.poll_media.emoji.as_ref().and_then(reaction_image) {
                        egui::Image::new(url).paint_at(ui, Rect::from_center_size(pos2(x + 11.0, row.center().y), vec2(22.0, 22.0)));
                        x += 32.0;
                    }
                    let right_w = if results { 120.0 } else { 36.0 };
                    let g = ui.painter().layout(a.poll_media.text.clone().unwrap_or_default(), bold_font(15.0), t.header_primary, row.right() - right_w - x);
                    ui.painter().galley(pos2(x, row.center().y - g.size().y / 2.0), g, t.header_primary);
                    if results {
                        let pct = if total == 0 { 0 } else { (votes as f32 * 100.0 / total as f32).round() as u32 };
                        let r = ui.painter().text(pos2(row.right() - 14.0, row.center().y), Align2::RIGHT_CENTER, format!("{pct}%"), bold_font(14.0), t.header_primary);
                        let label = if votes == 1 { crate::i18n::tr("1 vote").to_string() } else { crate::i18n::trf("{total} votes", &[("total", &votes)]) };
                        let r2 = ui.painter().text(pos2(r.left() - 8.0, row.center().y), Align2::RIGHT_CENTER, label, FontId::proportional(13.0), t.text_muted);
                        if mine {
                            let c = pos2(r2.left() - 14.0, row.center().y);
                            ui.painter().circle_filled(c, 8.0, t.accent);
                            ui.painter().text(c, Align2::CENTER_CENTER, icon::CHECK, icon_font(8.0), Color32::WHITE);
                        }
                    } else {
                        let c = pos2(row.right() - 22.0, row.center().y);
                        if poll.allow_multiselect {
                            let b = Rect::from_center_size(c, vec2(18.0, 18.0));
                            if picked {
                                ui.painter().rect_filled(b, 4.0, t.accent);
                                ui.painter().text(c, Align2::CENTER_CENTER, icon::CHECK, icon_font(10.0), Color32::WHITE);
                            } else {
                                ui.painter().rect_stroke(b, 4.0, Stroke::new(1.5_f32, t.interactive_normal));
                            }
                        } else if picked {
                            ui.painter().circle_filled(c, 9.0, t.accent);
                            ui.painter().circle_filled(c, 3.5, Color32::WHITE);
                        } else {
                            ui.painter().circle_stroke(c, 8.5, Stroke::new(1.5_f32, t.interactive_normal));
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            if picked {
                                sel.retain(|s| *s != a.answer_id);
                            } else if poll.allow_multiselect {
                                sel.push(a.answer_id);
                            } else {
                                sel = vec![a.answer_id];
                            }
                        }
                    }
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let votes = if total == 1 { crate::i18n::tr("1 vote").to_string() } else { crate::i18n::trf("{total} votes", &[("total", &total)]) };
                    let left = time_left(poll);
                    let count = ui.add(egui::Label::new(RichText::new(votes).size(13.0).color(t.text_muted)).selectable(false).sense(Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if count.hovered() {
                        ui.painter().hline(count.rect.x_range(), count.rect.bottom(), Stroke::new(1.0_f32, t.text_muted));
                    }
                    if count.clicked() {
                        actions.push(UiAction::OpenVotes { channel: m.channel_id, msg: m.id, answer: None });
                    }
                    if !left.is_empty() {
                        ui.label(RichText::new(format!("•  {left}")).size(13.0).color(t.text_muted));
                    }
                    let link = if voted && !closed {
                        Some("Remove Vote")
                    } else if !closed && peek {
                        Some("Go back to vote")
                    } else if !closed && !voted {
                        Some("Show results")
                    } else {
                        None
                    };
                    if let Some(l) = link {
                        ui.label(RichText::new("•").size(13.0).color(t.text_muted));
                        let r = ui.add(egui::Label::new(RichText::new(crate::i18n::tr(l)).size(13.0).color(t.text_normal)).selectable(false).sense(Sense::click()));
                        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if r.hovered() {
                            ui.painter().hline(r.rect.x_range(), r.rect.bottom(), Stroke::new(1.0_f32, t.text_normal));
                        }
                        if r.clicked() {
                            if l == "Remove Vote" {
                                actions.push(UiAction::PollVote { channel: m.channel_id, msg: m.id, answers: Vec::new() });
                                sel.clear();
                            } else {
                                peek = !peek;
                            }
                        }
                    }
                    if !results {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if Button::primary("Vote").size(Size::Sm).enabled(!sel.is_empty()).show(ui, t).clicked() {
                                actions.push(UiAction::PollVote { channel: m.channel_id, msg: m.id, answers: sel.clone() });
                                sel.clear();
                                peek = false;
                            }
                        });
                    }
                });
            });
        ui.data_mut(|d| {
            d.insert_temp(sel_id, sel);
            d.insert_temp(res_id, peek);
        });
    }

    // ---- threads ------------------------------------------------------------

    /// Discord's "New Thread" side panel: name, private toggle, first message.
    pub(super) fn new_thread_panel(&mut self, ui: &mut Ui) {
        let Some(mut d) = self.compose.new_thread.take() else { return };
        let t = self.theme.clone();
        let busy = self.api_busy("thread:create");
        let channel = self.store.channels.get(&d.channel);
        // (A thread started from a message is always public, as in Discord.)
        let can_private = d.from.is_none() && channel.is_some_and(|c| c.kind == channel_kind::GUILD_TEXT && self.store.channel_perms(c).map_or(true, |p| p & CREATE_PRIVATE_THREADS != 0));
        let announcement = channel.is_some_and(|c| c.kind == channel_kind::GUILD_ANNOUNCEMENT);
        let archive_after = channel.and_then(|c| c.default_auto_archive_duration).unwrap_or(4320);
        let mut close = false;
        let mut submit = false;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0_f32, t.border_subtle));
        ui.painter().text(pos2(head.left() + 22.0, head.center().y), Align2::CENTER_CENTER, GLYPH_THREAD, icon_font(18.0), t.interactive_normal);
        ui.painter().text(pos2(head.left() + 42.0, head.center().y), Align2::LEFT_CENTER, crate::i18n::tr("New Thread"), bold_font(16.0), t.header_primary);
        let x = Rect::from_center_size(pos2(head.right() - 24.0, head.center().y), vec2(28.0, 28.0));
        let xr = ui.interact(x, egui::Id::new("new_thread_close"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(14.0), if xr.hovered() { t.header_primary } else { t.interactive_normal });
        close |= xr.clicked();

        let body_h = if can_private { 330.0 } else { 262.0 };
        ui.add_space((ui.available_height() - body_h).max(12.0));
        Frame::none().inner_margin(Margin { left: 16.0, right: 16.0, top: 0.0, bottom: 16.0 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let (c, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
            ui.painter().circle_filled(c.center(), 32.0, overlay(0.12));
            ui.painter().text(c.center(), Align2::CENTER_CENTER, GLYPH_THREAD, icon_font(28.0), t.header_primary);
            ui.add_space(16.0);
            // From a message the name is optional: the empty box shows the
            // name it will get.
            section_label(ui, &t, if d.from.is_some() { "Thread Name (Optional)" } else { "Thread Name" });
            let hint = match &d.from {
                Some((_, default)) if !default.is_empty() => default.as_str(),
                _ => crate::i18n::tr("New Thread"),
            };
            form_input(ui, &t, &mut d.name, hint, 100, egui::Id::new("new_thread_name"));
            if can_private {
                ui.add_space(20.0);
                section_label(ui, &t, "Private Thread");
                checkbox(ui, &t, &mut d.private, "Only people you invite and moderators can see");
            }
            ui.add_space(20.0);
            let id = egui::Id::new("new_thread_message");
            let enter = ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(egui::Modifiers::NONE, Key::Enter));
            Frame::none().fill(t.input_bg).rounding(8.0).stroke(Stroke::new(1.0_f32, t.border_subtle)).inner_margin(Margin::symmetric(12.0, 11.0)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(
                        TextEdit::multiline(&mut d.message)
                            .id(id)
                            .interactive(!busy)
                            .frame(false)
                            .desired_rows(1)
                            .desired_width(ui.available_width() - 30.0)
                            .hint_text(RichText::new(if busy { crate::i18n::tr("Creating thread…") } else { crate::i18n::tr("Enter a message to start the conversation!") }).color(t.text_muted))
                            .font(FontId::proportional(15.0))
                            .text_color(t.text_normal),
                    );
                    if !busy && ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    ui.label(RichText::new(icon::EMOJI).font(icon_font(20.0)).color(t.interactive_normal));
                });
            });
            submit = enter && !busy && !d.message.trim().is_empty();
        });
        if submit {
            let name = match (d.name.trim(), &d.from) {
                // Started from a message: Discord's name for it.
                ("", Some((_, default))) if !default.is_empty() => default.clone(),
                ("", Some(_)) => crate::i18n::tr("Thread").to_string(),
                ("", None) => d.message.trim().chars().take(40).collect::<String>(),
                (n, _) => n.to_string(),
            };
            // Discord web's body, from a message or not: private, an
            // announcement thread under an announcement channel, else
            // public; archived after the channel's default.
            let body = json!({
                "name": name,
                "type": if d.private { channel_kind::PRIVATE_THREAD } else if announcement { channel_kind::ANNOUNCEMENT_THREAD } else { channel_kind::PUBLIC_THREAD },
                "auto_archive_duration": archive_after,
                "location": d.location,
            });
            let path = match &d.from {
                Some((msg, _)) => format!("/channels/{}/messages/{msg}/threads", d.channel),
                None => format!("/channels/{}/threads", d.channel),
            };
            self.compose.thread_sent = Some((d.channel, d.message.trim().to_string()));
            self.api("thread:create", Method::POST, path, Some(body));
        }
        if !close && !ui.input(|i| i.key_pressed(Key::Escape)) {
            self.compose.new_thread = Some(d);
        }
    }

    /// The name Discord web gives a thread started from `m` when none is
    /// typed: the first embed's title, else the poll's question, else the
    /// start of the message's first line (see [`thread_name_from_text`]).
    pub(super) fn default_thread_name(&self, m: &Message) -> String {
        // A forward's words are in its snapshot.
        let content = if m.is_forward() { &m.message_snapshots[0].message } else { m };
        if let Some(title) = content.embeds.first().and_then(|e| e.title.as_deref()).filter(|t| !t.is_empty()) {
            return cut_thread_name(title, 40);
        }
        if let Some(question) = m.poll.as_ref().and_then(|p| p.question.text.as_deref()).filter(|q| !q.is_empty()) {
            return cut_thread_name(question, 80);
        }
        thread_name_from_text(&self.plain_mentions(content, &content.content))
    }

    // ---- apps / slash commands ----------------------------------------------

    /// The command list Discord shows while the message starts with "/":
    /// as wide as the composer, an app rail on the left, arrow keys and
    /// Enter/Tab to pick. Built-in commands (/shrug, /me…) come last.
    /// Your linked accounts' commands (empty until the list has loaded).
    fn connection_entries(&self) -> Vec<CommandEntry> {
        match self.api_results.get("us:connections") {
            Some(Ok(list)) => connection_commands(list, self.api_results.get("spotify:playlists")),
            _ => Vec::new(),
        }
    }

    /// Whether the command list is up for this draft: "/word" as on Discord,
    /// and also "/word more words" while that's still on its way to one of
    /// your account commands ("/fortnite username", "/spotify playlist …").
    pub(super) fn slash_listing(&self, draft: &str) -> bool {
        if !draft.starts_with('/') || draft.contains('\n') {
            return false;
        }
        if !draft.contains(char::is_whitespace) {
            return true;
        }
        let d = draft.to_lowercase();
        self.connection_entries().iter().any(|e| e.label().to_lowercase().starts_with(&d))
    }

    pub(super) fn app_launcher_ui(&mut self, ctx: &egui::Context) {
        let Some((ch, composer)) = self.compose.composer_rect else { return };
        if Some(ch) != self.current_channel || self.compose.command.is_some() {
            return;
        }
        let draft = self.drafts.get(&ch).cloned().unwrap_or_default();
        if draft.starts_with('/') {
            // Your linked accounts, and (once "/spotify" is being typed) the
            // playlists on your Spotify profile.
            self.api_get_once("us:connections", "/users/@me/connections");
            let d = draft.to_lowercase();
            let spotify = d.starts_with("/spotify") || (d.len() >= 3 && "/spotify".starts_with(&d));
            let linked = matches!(self.api_results.get("us:connections"), Some(Ok(Value::Array(a))) if a.iter().any(|c| c["type"] == "spotify"));
            if spotify && linked && !self.api_results.contains_key("spotify:playlists") && self.api_pending.insert("spotify:playlists".into()) {
                self.backend.send(crate::backend::Command::SpotifyPlaylists);
            }
        }
        let open = self.slash_listing(&draft);
        if !open || self.compose.apps_dismissed.as_ref().is_some_and(|(c, d)| *c == ch && *d == draft) {
            self.compose.apps_nav = 0;
            self.compose.apps_pick = false;
            return;
        }
        let t = self.theme.clone();
        let guild = self.store.channels.get(&ch).and_then(|c| c.guild_id);
        let tags: Vec<(String, String)> = match guild {
            Some(g) => vec![(format!("apps:g:{g}"), format!("/guilds/{g}/application-command-index"))],
            None => vec![(format!("apps:c:{ch}"), format!("/channels/{ch}/application-command-index"))],
        }
        .into_iter()
        .chain(std::iter::once(("apps:me".to_string(), "/users/@me/application-command-index".to_string())))
        .collect();
        for (tag, path) in &tags {
            self.api_get_once(tag, path.clone());
        }
        let mut entries: Vec<CommandEntry> = self.connection_entries();
        let mut loading = false;
        let mut error = None;
        for (tag, _) in &tags {
            match self.api_result(tag) {
                Some(Ok(v)) => {
                    for e in command_entries(v) {
                        if !entries.iter().any(|o| o.cmd["id"] == e.cmd["id"] && o.path == e.path) {
                            entries.push(e);
                        }
                    }
                }
                Some(Err(e)) => error = Some(e.clone()),
                None => loading = true,
            }
        }
        entries.extend(builtin_commands(self, ch));
        let q = draft.trim_start_matches('/').to_lowercase();
        let filter_id = egui::Id::new("apps_filter");
        let mut app_filter: Option<String> = ctx.data(|d| d.get_temp(filter_id)).flatten();
        // Your Frequently Used commands (up to 5, Discord's), on top while
        // nothing is typed and no app is picked.
        if self.compose.frecency.is_none() {
            self.want_frecency();
        }
        let frequent: Vec<&CommandEntry> = match q.is_empty() {
            true => self
                .frequent_commands(guild)
                .iter()
                .filter_map(|key| entries.iter().find(|e| super::emoji_frecency::command_key(&e.cmd, &e.path, None).as_deref() == Some(key.as_str())))
                .take(5)
                .collect(),
            false => Vec::new(),
        };
        // (entry, shown in Frequently Used)
        let shown: Vec<(&CommandEntry, bool)> = frequent
            .iter()
            .filter(|_| app_filter.is_none())
            .map(|e| (*e, true))
            .chain(entries.iter().filter(|e| entry_matches(e, &q)).filter(|e| app_filter.as_ref().is_none_or(|a| *a == e.app)).map(|e| (e, false)))
            .collect();
        // Keyboard: arrows move the highlight, Enter/Tab picks it.
        let n = shown.len().max(1);
        let sel = (self.compose.apps_sel as i64 + self.compose.apps_nav as i64).rem_euclid(n as i64) as usize;
        self.compose.apps_sel = sel;
        self.compose.apps_nav = 0;
        let mut chosen = if std::mem::take(&mut self.compose.apps_pick) { shown.get(sel).map(|(e, _)| (e.cmd.clone(), e.app.clone(), e.path.clone())) } else { None };
        let mut rail: Vec<(String, Option<String>)> = Vec::new();
        for e in &entries {
            if !rail.iter().any(|(a, _)| *a == e.app) {
                rail.push((e.app.clone(), e.app_icon.clone()));
            }
        }
        let height = (shown.len() as f32 * 56.0 + 40.0 * 3.0).clamp(140.0, 420.0);
        let rect = Rect::from_min_max(pos2(composer.left(), composer.top() - 8.0 - height), pos2(composer.right(), composer.top() - 8.0));
        let area = egui::Area::new(egui::Id::new("app_launcher")).order(Order::Foreground).fixed_pos(rect.min).show(ctx, |ui| {
            ui.expand_to_include_rect(rect);
            // Discord web: a raised surface with 5 px corners, a faint outline and a soft drop shadow.
            ui.painter().add(super::popups::popup_shadow().as_shape(rect, 5.0));
            ui.painter().add(egui::Shape::rect_filled(rect, 5.0, t.surface_high));
            ui.painter().rect_stroke(rect, 5.0, Stroke::new(1.0_f32, t.border_subtle));
            // App rail.
            let rail_rect = Rect::from_min_size(rect.min, vec2(48.0, rect.height()));
            ui.painter().rect_filled(rail_rect, egui::Rounding { nw: 5.0, sw: 5.0, ne: 0.0, se: 0.0 }, t.bg_tertiary);
            let mut y = rail_rect.top() + 12.0;
            // Frequently Used: a clock, back to the top of the whole list.
            if !frequent.is_empty() {
                let r = Rect::from_center_size(pos2(rail_rect.center().x, y + 16.0), vec2(32.0, 32.0));
                let resp = ui.interact(r, egui::Id::new("apps_rail_frequent"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().rect_filled(r.expand(3.0), 8.0, overlay(0.08));
                }
                egui::Image::from_bytes("bytes://rail-clock.svg", super::guild_menu::CLOCK_SVG).tint(t.interactive_normal).paint_at(ui, r.shrink(6.0));
                if resp.on_hover_text(crate::i18n::tr("Frequently Used")).clicked() {
                    app_filter = None;
                    self.compose.apps_sel = 0;
                    self.compose.apps_scroll = true;
                }
                y += 40.0;
            }
            for (app, icon_url) in &rail {
                let r = Rect::from_center_size(pos2(rail_rect.center().x, y + 16.0), vec2(32.0, 32.0));
                if r.bottom() > rail_rect.bottom() - 4.0 {
                    break;
                }
                let resp = ui.interact(r, egui::Id::new(("apps_rail", app.as_str())), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let active = app_filter.as_deref() == Some(app.as_str());
                if active || resp.hovered() {
                    ui.painter().rect_filled(r.expand(3.0), 8.0, overlay(if active { 0.16 } else { 0.08 }));
                }
                // A linked account's section: the platform's own logo.
                let brand = entries.iter().find(|e| e.app == *app).and_then(|e| e.cmd["connection"].as_str()).and_then(super::brand_icons::connection);
                match icon_url {
                    _ if brand.is_some() => {
                        if let Some(src) = brand {
                            egui::Image::new(src).paint_at(ui, r.shrink(6.0));
                        }
                    }
                    Some(u) => egui::Image::new(u.as_str()).rounding(16.0).paint_at(ui, r.shrink(4.0)),
                    None if app == "Built-in" => {
                        ui.painter().rect_filled(r.shrink(5.0), 5.0, t.interactive_normal);
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, "/", bold_font(14.0), t.bg_tertiary);
                    }
                    None => {
                        ui.painter().circle_filled(r.center(), 12.0, t.accent);
                    }
                }
                if resp.on_hover_text(crate::i18n::tr(app)).clicked() {
                    app_filter = if active { None } else { Some(app.clone()) };
                }
                y += 40.0;
            }
            // Commands.
            let list = Rect::from_min_max(pos2(rail_rect.right() + 12.0, rect.top() + 8.0), pos2(rect.right() - 12.0, rect.bottom() - 8.0));
            let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(list).layout(egui::Layout::top_down(egui::Align::Min)));
            ScrollArea::vertical().auto_shrink([false, false]).show(&mut lui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if shown.is_empty() {
                    ui.add_space(20.0);
                    let msg = if loading {
                        crate::i18n::tr("Loading commands…").to_string()
                    } else if let Some(e) = &error {
                        crate::i18n::trf("Couldn't load commands: {error}", &[("error", &e)])
                    } else {
                        crate::i18n::tr("No commands match that").to_string()
                    };
                    ui.label(RichText::new(msg).size(14.0).color(t.text_muted));
                }
                let mut last_section: Option<&str> = None;
                for (i, &(e, frecent)) in shown.iter().enumerate() {
                    let section = if frecent { "Frequently Used" } else { e.app.as_str() };
                    if last_section != Some(section) {
                        last_section = Some(section);
                        ui.add_space(6.0);
                        ui.label(RichText::new(crate::i18n::tr(section)).font(bold_font(12.0)).color(t.header_secondary));
                        ui.add_space(4.0);
                    }
                    let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
                        self.compose.apps_sel = i;
                    }
                    if i == self.compose.apps_sel {
                        ui.painter().rect_filled(row, 6.0, t.bg_hover);
                        if self.compose.apps_scroll {
                            ui.scroll_to_rect(row, None);
                        }
                    }
                    let ic = Rect::from_center_size(pos2(row.left() + 20.0, row.center().y), vec2(24.0, 24.0));
                    let brand = e.cmd["connection"].as_str().and_then(super::brand_icons::connection);
                    match &e.app_icon {
                        _ if brand.is_some() => {
                            if let Some(src) = brand {
                                egui::Image::new(src).paint_at(ui, ic.shrink(2.0));
                            }
                        }
                        Some(u) => egui::Image::new(u.as_str()).rounding(12.0).paint_at(ui, ic),
                        None if e.app == "Built-in" => {
                            ui.painter().rect_filled(ic.shrink(1.0), 5.0, t.interactive_normal);
                            ui.painter().text(ic.center(), Align2::CENTER_CENTER, "/", bold_font(13.0), t.bg_secondary);
                        }
                        None => {
                            ui.painter().circle_filled(ic.center(), 12.0, t.accent);
                        }
                    }
                    let p = ui.painter_at(row);
                    let name_r = p.text(pos2(ic.right() + 12.0, row.top() + 16.0), Align2::LEFT_CENTER, e.label(), bold_font(14.0), t.header_primary);
                    let mut x = name_r.right() + 8.0;
                    for opt in option_defs(&e.cmd, &e.path).iter().filter(|o| o["required"].as_bool().unwrap_or(false)) {
                        let g = p.layout_no_wrap(opt["name"].as_str().unwrap_or("").to_string(), FontId::proportional(12.0), t.text_normal);
                        let chip = Rect::from_min_size(pos2(x, row.top() + 7.0), vec2(g.size().x + 10.0, 18.0));
                        p.rect_filled(chip, 4.0, overlay(0.12));
                        p.galley(pos2(chip.left() + 5.0, chip.center().y - g.size().y / 2.0), g, t.text_normal);
                        x = chip.right() + 4.0;
                    }
                    p.text(pos2(ic.right() + 12.0, row.top() + 35.0), Align2::LEFT_CENTER, &e.description, FontId::proportional(12.5), t.text_muted);
                    p.text(pos2(row.right() - 10.0, row.center().y), Align2::RIGHT_CENTER, crate::i18n::tr(&e.app), FontId::proportional(12.0), t.text_muted);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        chosen = Some((e.cmd.clone(), e.app.clone(), e.path.clone()));
                    }
                }
            });
        });
        self.compose.apps_scroll = false;
        let _ = area;
        ctx.data_mut(|d| d.insert_temp(filter_id, app_filter));
        if let Some((cmd, _, _)) = chosen.as_ref().filter(|(cmd, _, _)| cmd["connection"].is_string()) {
            // An account command: its text goes into the message box, caret
            // after it, for you to send or keep writing. (A row with nothing
            // to insert, such as "Loading your playlists…", does nothing.)
            if let Some(text) = cmd["insert"].as_str() {
                let id = egui::Id::new(("composer", ch.0));
                let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))));
                st.store(ctx, id);
                self.drafts.insert(ch, text.to_string());
                self.compose.apps_sel = 0;
                self.compose.focus_composer = true;
            }
        } else if let Some((cmd, app_name, path)) = chosen {
            self.drafts.insert(ch, String::new());
            self.compose.apps_sel = 0;
            self.compose.command = Some(CommandDraft { channel: ch, cmd, app_name, path, values: Vec::new() });
        } else if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.compose.apps_dismissed = Some((ch, draft));
        }
    }

    /// Enter in the composer while a command is filled in.
    pub(super) fn submit_command(&mut self, ch: Id) {
        let Some(d) = self.compose.command.take().filter(|d| d.channel == ch) else { return };
        match self.run_command(&d) {
            Ok(()) => self.track_command(&d.cmd, &d.path, d.channel),
            Err(e) => {
                self.toast(e, true);
                self.compose.command = Some(d);
            }
        }
    }

    /// The chosen command, filled in above the composer: one field per
    /// option, then Send (or Enter).
    pub(super) fn command_bar(&mut self, ui: &mut Ui, ch: Id) {
        let Some(mut d) = self.compose.command.take().filter(|d| d.channel == ch) else { return };
        let t = self.theme.clone();
        let guild = self.store.channels.get(&ch).and_then(|c| c.guild_id);
        let defs = option_defs(&d.cmd, &d.path);
        let mut run = false;
        let mut cancel = false;
        let channels: Vec<(String, String)> = guild
            .map(|g| {
                let mut v: Vec<(String, String)> = self
                    .store
                    .channels
                    .values()
                    .filter(|c| c.guild_id == Some(g) && !discord::model::channel_kind::is_thread(c.kind) && c.kind != 4)
                    .map(|c| (c.id.to_string(), c.name.clone().unwrap_or_default()))
                    .collect();
                v.sort_by(|a, b| a.1.cmp(&b.1));
                v
            })
            .unwrap_or_default();
        let roles: Vec<(String, String)> = guild
            .and_then(|g| self.store.guilds.get(&g))
            .map(|g| g.guild.roles.iter().map(|r| (r.id.to_string(), r.name.clone())).collect())
            .unwrap_or_default();
        let label = {
            let mut s = format!("/{}", d.cmd["name"].as_str().unwrap_or(""));
            for p in &d.path {
                s.push(' ');
                s.push_str(p);
            }
            s
        };
        Frame::none()
            .fill(t.bg_secondary)
            .rounding(egui::Rounding { nw: 8.0, ne: 8.0, sw: 0.0, se: 0.0 })
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&label).font(bold_font(15.0)).color(t.header_primary));
                    ui.label(RichText::new(format!("— {}", d.app_name)).size(13.0).color(t.text_muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        run = Button::primary("Send").size(Size::Sm).show(ui, &t).clicked();
                        let x = ui.add(egui::Label::new(RichText::new(icon::CLOSE).font(icon_font(12.0)).color(t.interactive_normal)).selectable(false).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                        cancel = x.on_hover_text(crate::i18n::tr("Cancel")).clicked();
                    });
                });
                for def in &defs {
                    let name = def["name"].as_str().unwrap_or("").to_string();
                    let kind = def["type"].as_u64().unwrap_or(3);
                    let required = def["required"].as_bool().unwrap_or(false);
                    let idx = match d.values.iter().position(|(n, _)| *n == name) {
                        Some(i) => i,
                        None => {
                            d.values.push((name.clone(), String::new()));
                            d.values.len() - 1
                        }
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (lr, _) = ui.allocate_exact_size(vec2(130.0, 26.0), Sense::hover());
                        let text = if required { format!("{name}*") } else { name.clone() };
                        ui.painter().text(lr.left_center(), Align2::LEFT_CENTER, text, bold_font(13.0), t.header_primary);
                        let value = &mut d.values[idx].1;
                        let hint = def["description"].as_str().unwrap_or("").to_string();
                        let choices: Vec<(String, String)> = def["choices"]
                            .as_array()
                            .map(|a| a.iter().map(|c| (c["value"].to_string().trim_matches('"').to_string(), c["name"].as_str().unwrap_or("").to_string())).collect())
                            .unwrap_or_default();
                        let combo = |ui: &mut Ui, list: &[(String, String)], value: &mut String, salt: &str| {
                            let shown = list.iter().find(|(v, _)| v == value).map(|(_, n)| n.clone()).unwrap_or_else(|| hint.clone());
                            crate::ui::select::Select::from_id_salt((salt, name.as_str())).width(ui.available_width() - 8.0).selected_text(shown).height(240.0).show_ui(ui, |ui| {
                                for (v, n) in list {
                                    crate::ui::select::option_value(ui, value, v.clone(), n.as_str());
                                }
                            });
                        };
                        if !choices.is_empty() {
                            combo(ui, &choices, value, "cmd_choice");
                        } else if kind == 5 {
                            let mut on = value == "true";
                            checkbox(ui, &t, &mut on, "");
                            *value = if on { "true".into() } else if value.is_empty() { String::new() } else { "false".into() };
                        } else if kind == 7 {
                            let list: Vec<(String, String)> = channels.iter().map(|(i, n)| (i.clone(), format!("#{n}"))).collect();
                            combo(ui, &list, value, "cmd_channel");
                        } else if kind == 8 {
                            combo(ui, &roles, value, "cmd_role");
                        } else if kind == 11 {
                            // A file, sent with the command: its name in brand
                            // colour once picked (as Discord shows it), × to drop it.
                            let picked = (!value.is_empty()).then(|| std::path::Path::new(value.as_str()).file_name().map(|n| n.to_string_lossy().into_owned())).flatten();
                            if let Some(file) = picked {
                                let room = (ui.available_width() - 28.0).max(0.0);
                                ui.allocate_ui(vec2(room, 26.0), |ui| ui.add(egui::Label::new(RichText::new(file).size(14.0).color(t.accent_text())).truncate()));
                                let x = ui.add(egui::Label::new(RichText::new(icon::CLOSE).font(icon_font(12.0)).color(t.interactive_normal)).selectable(false).sense(Sense::click()));
                                if x.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(crate::i18n::tr("Remove")).clicked() {
                                    value.clear();
                                }
                            } else {
                                if Button::secondary("Choose a file").size(Size::Sm).show(ui, &t).clicked() {
                                    if let Some(path) = rfd::FileDialog::new().set_title(crate::i18n::tr("Upload a file")).pick_file() {
                                        *value = path.to_string_lossy().into_owned();
                                    }
                                }
                            }
                        } else {
                            let hint = if matches!(kind, 6 | 9) { crate::i18n::trf("{hint} (user ID or username)", &[("hint", &hint)]) } else { hint.clone() };
                            let r = ui.add(
                                TextEdit::singleline(value)
                                    .desired_width(ui.available_width())
                                    .hint_text(RichText::new(hint).color(t.text_muted))
                                    .font(FontId::proportional(14.0)),
                            );
                            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                run = true;
                            }
                        }
                    });
                }
            });
        if run {
            match self.run_command(&d) {
                Ok(()) => return,
                Err(e) => self.toast(e, true),
            }
        }
        if !cancel {
            self.compose.command = Some(d);
        }
    }

    /// A built-in command that does more than change your message's text.
    /// Some(result) when `name` is one of them.
    fn run_builtin_action(&mut self, d: &CommandDraft, name: &str) -> Option<Result<(), String>> {
        let value = |k: &str| d.values.iter().find(|(n, _)| n == k).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
        let guild = self.store.channels.get(&d.channel).and_then(|c| c.guild_id);
        let need = |v: String, what: &str| if v.is_empty() { Err(crate::i18n::trf("Fill in {name} first.", &[("name", &what)])) } else { Ok(v) };
        let user = |app: &RustCord| -> Result<Id, String> {
            let v = value("user");
            let id = v.trim_start_matches("<@").trim_start_matches('!').trim_end_matches('>').trim_start_matches('@');
            if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
                return id.parse().map(Id).map_err(|_| crate::i18n::trf("Couldn't find a user called {id}.", &[("id", &id)]));
            }
            let lower = id.to_lowercase();
            app.store.users.values().find(|u| !lower.is_empty() && (u.username.to_lowercase() == lower || u.display_name().to_lowercase() == lower)).map(|u| u.id).ok_or(crate::i18n::trf("Couldn't find a user called {id}.", &[("id", &id)]))
        };
        let result = match name {
            "tts" => need(value("message"), "message").map(|m| {
                self.tts_next = Some(d.channel);
                self.send_message(d.channel, m);
            }),
            "nick" => {
                let g = guild?;
                let nick = value("new_nick");
                self.api("cmd:nick", Method::PATCH, format!("/guilds/{g}/members/@me"), Some(json!({ "nick": if nick.is_empty() { Value::Null } else { json!(nick) } })));
                Ok(())
            }
            "thread" => need(value("name"), "name").and_then(|n| need(value("message"), "message").map(|m| (n, m))).map(|(name, message)| {
                let archive = self.store.channels.get(&d.channel).and_then(|c| c.default_auto_archive_duration).unwrap_or(4320);
                let body = json!({ "name": name, "type": channel_kind::PUBLIC_THREAD, "auto_archive_duration": archive, "location": "Slash Command" });
                self.compose.thread_sent = Some((d.channel, message));
                self.api("thread:create", Method::POST, format!("/channels/{}/threads", d.channel), Some(body));
            }),
            "kick" | "ban" | "timeout" => {
                let g = guild?;
                user(self).map(|u| {
                    let secs = value(if name == "ban" { "delete_messages" } else { "duration" }).parse().unwrap_or(0);
                    self.mod_command(g, u, name, secs, &value("reason"));
                })
            }
            "msg" => user(self).and_then(|u| need(value("message"), "message").map(|m| self.open_dm_with(u, m))),
            "leave" => {
                self.open_leave_group(d.channel);
                if let Some(l) = self.group_leave.as_mut() {
                    l.silent = value("silent") == "true";
                }
                Ok(())
            }
            "schedule" => need(value("message"), "message").map(|m| {
                // The text waits in the box while the time is picked; Enter
                // then schedules it.
                self.drafts.insert(d.channel, m);
                self.open_schedule_dialog(d.channel, Local::now() + Duration::minutes(15), crate::features::SchedulePurpose::Compose);
            }),
            _ => return None,
        };
        Some(result)
    }

    fn run_command(&mut self, d: &CommandDraft) -> Result<(), String> {
        if d.cmd["builtin"].as_bool() == Some(true) {
            if let Some(result) = self.run_builtin_action(d, d.cmd["name"].as_str().unwrap_or("")) {
                return result;
            }
            let msg = d.values.iter().find(|(n, _)| n == "message").map(|(_, v)| v.trim().to_string()).unwrap_or_default();
            let join = |tail: &str| if msg.is_empty() { tail.to_string() } else { format!("{msg} {tail}") };
            let text = match d.cmd["name"].as_str().unwrap_or("") {
                "shrug" => join("¯\\_(ツ)_/¯"),
                "tableflip" => join("(╯°□°)╯︵ ┻━┻"),
                "unflip" => join("┬─┬ノ( º _ ºノ)"),
                "me" if !msg.is_empty() => format!("_{msg}_"),
                "spoiler" if !msg.is_empty() => format!("||{msg}||"),
                _ => return Err(crate::i18n::tr("Fill in message first.").into()),
            };
            self.send_message(d.channel, text);
            return Ok(());
        }
        let guild = self.store.channels.get(&d.channel).and_then(|c| c.guild_id);
        let session_id = self.store.session_id.clone().ok_or(crate::i18n::tr("Not connected yet, try again in a moment."))?;
        let mut opts = Vec::new();
        // Files go into Discord's storage first, like a message's; a file
        // option's value is then its place in `data.attachments` (as Discord
        // web sends it).
        let mut uploads = Vec::new();
        for def in option_defs(&d.cmd, &d.path) {
            let name = def["name"].as_str().unwrap_or("");
            let kind = def["type"].as_u64().unwrap_or(3);
            let raw = d.values.iter().find(|(n, _)| n == name).map(|(_, v)| v.trim()).filter(|v| !v.is_empty());
            let Some(v) = raw else {
                if def["required"].as_bool().unwrap_or(false) {
                    return Err(crate::i18n::trf("Fill in {name} first.", &[("name", &name)]));
                }
                continue;
            };
            let value = match kind {
                4 => json!(v.parse::<i64>().map_err(|_| crate::i18n::trf("{name} needs a whole number.", &[("name", &name)]))?),
                10 => json!(v.parse::<f64>().map_err(|_| crate::i18n::trf("{name} needs a number.", &[("name", &name)]))?),
                5 => json!(v == "true"),
                11 => {
                    let path = std::path::PathBuf::from(d.values.iter().find(|(n, _)| n == name).map_or(v, |(_, v)| v.as_str()));
                    let filename = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
                    uploads.push(discord::model::Upload { filename, description: None, data: discord::model::UploadData::Disk(path) });
                    json!(uploads.len() - 1)
                }
                6 | 9 => {
                    let id = v.trim_start_matches("<@").trim_start_matches('!').trim_end_matches('>').trim_start_matches('@');
                    if id.chars().all(|c| c.is_ascii_digit()) {
                        json!(id)
                    } else {
                        let lower = id.to_lowercase();
                        let found = self.store.users.values().find(|u| u.username.to_lowercase() == lower || u.display_name().to_lowercase() == lower);
                        json!(found.map(|u| u.id.to_string()).ok_or(crate::i18n::trf("Couldn't find a user called {id}.", &[("id", &id)]))?)
                    }
                }
                _ if !def["choices"].is_null() => def["choices"]
                    .as_array()
                    .and_then(|a| a.iter().find(|c| c["value"].to_string().trim_matches('"') == v))
                    .map(|c| c["value"].clone())
                    .unwrap_or(json!(v)),
                _ => json!(v),
            };
            opts.push(json!({ "type": kind, "name": name, "value": value }));
        }
        let mut options = Value::Array(opts);
        for (i, seg) in d.path.iter().enumerate().rev() {
            let kind = if i + 1 == d.path.len() { 1 } else { 2 };
            options = json!([{ "type": kind, "name": seg, "options": options }]);
        }
        let body = json!({
            "type": 2,
            "application_id": d.cmd["application_id"],
            "guild_id": guild.map(|g| g.to_string()),
            "channel_id": d.channel.to_string(),
            "session_id": session_id,
            "nonce": Id::from_timestamp_ms(crate::app::now_ms()).0.to_string(),
            "analytics_location": "slash_ui",
            "data": {
                "version": d.cmd["version"],
                "id": d.cmd["id"],
                "name": d.cmd["name"],
                "type": d.cmd["type"].as_u64().unwrap_or(1),
                "options": options,
                "application_command": d.cmd,
                "attachments": [],
            },
        });
        let mut body = body;
        // Server commands name their server, as Discord's client sends them.
        if let Some(g) = d.cmd["guild_id"].as_str() {
            body["data"]["guild_id"] = json!(g);
        }
        if uploads.is_empty() {
            self.api("cmd:run", Method::POST, "/interactions", Some(body));
        } else {
            let tag = format!("cmd:files:{}", body["nonce"].as_str().unwrap_or_default());
            self.api_results.remove(&tag);
            self.api_pending.insert(tag.clone());
            self.backend.send(crate::backend::Command::StoreFiles { tag: tag.clone(), channel: d.channel, uploads });
            self.compose.command_files.push((tag, body));
        }
        Ok(())
    }

    // ---- results ------------------------------------------------------------

    /// Finish what the tools started once Discord answers.
    pub(super) fn compose_tick(&mut self) {
        for i in (0..self.compose.removing.len()).rev() {
            let Some(result) = self.api_results.remove(&self.compose.removing[i].0) else { continue };
            let (_, ch, msg, id) = self.compose.removing.swap_remove(i);
            match result {
                Ok(_) => {
                    // A text edit or a newer gateway update may already be visible.
                    if let Some(m) = self.store.message_mut(ch, msg) {
                        m.attachments.retain(|a| a.id != id);
                    }
                }
                Err(e) => self.toast(crate::i18n::trf("Couldn't edit message: {e}", &[("e", &e)]), true),
            }
        }
        if let Some(r) = self.api_take("poll:create") {
            match r {
                Ok(_) => self.compose.poll = None,
                Err(e) => self.toast(crate::i18n::trf("Couldn't post the poll: {error}", &[("error", &e)]), true),
            }
        }
        if !self.poll_undo.is_empty() {
            self.poll_votes_answered();
        }
        if let Some(Err(e)) = self.api_take("sticker:send") {
            self.toast(crate::i18n::trf("Couldn't send the sticker: {error}", &[("error", &e)]), true);
        }
        if let Some(Err(e)) = self.api_take("cmd:run") {
            self.toast(crate::i18n::trf("Couldn't run the command: {error}", &[("error", &e)]), true);
        }
        // A command's files are stored: send it, naming them.
        let mut i = 0;
        while i < self.compose.command_files.len() {
            let Some(stored) = self.api_results.remove(&self.compose.command_files[i].0) else {
                i += 1;
                continue;
            };
            let (_, mut body) = self.compose.command_files.remove(i);
            match stored {
                Ok(attachments) => {
                    body["data"]["attachments"] = attachments;
                    self.api("cmd:run", Method::POST, "/interactions", Some(body));
                }
                Err(e) => self.toast(crate::i18n::trf("Couldn't run the command: {error}", &[("error", &e)]), true),
            }
        }
        if let Some(r) = self.api_take("sched:create") {
            match r {
                Ok(_) => {
                    let when: String = self.ctx.data(|d| d.get_temp(egui::Id::new("sched_label")).unwrap_or_default());
                    self.toast(crate::i18n::trf("Message scheduled for {when}.", &[("when", &when)]), false);
                }
                Err(e) => self.toast(crate::i18n::trf("Couldn't schedule the message: {error}", &[("error", &e)]), true),
            }
        }
        // /nick: Discord's answer, in its words.
        if let Some(r) = self.api_take("cmd:nick") {
            match r {
                Ok(v) => {
                    if let Some(g) = Id::from_value(&v["guild_id"]) {
                        self.store.remember_member(g, &v);
                    }
                    let text = match v["nick"].as_str() {
                        Some(n) => crate::i18n::trf("Your nickname on this server has been changed to {nickname}.", &[("nickname", &n)]),
                        None => crate::i18n::tr("Your nickname on this server has been reset.").to_string(),
                    };
                    self.toast(text, false);
                }
                Err(_) => self.toast(crate::i18n::tr("Your nickname could not be changed on this server."), true),
            }
        }
        if let Some(r) = self.api_take("thread:create") {
            match r {
                Ok(v) => {
                    self.store.upsert_channel(&v);
                    if let (Some(id), Some((channel, text))) = (Id::from_value(&v["id"]), self.compose.thread_sent.take()) {
                        // (A draft opened meanwhile for another channel stays.)
                        if self.compose.new_thread.as_ref().is_some_and(|d| d.channel == channel) {
                            self.compose.new_thread = None;
                        }
                        self.select_channel(Some(id));
                        self.send_message(id, text);
                    }
                }
                Err(e) => {
                    self.compose.thread_sent = None;
                    self.toast(crate::i18n::trf("Couldn't create the thread: {error}", &[("error", &e)]), true);
                }
            }
        }
    }
}

/// Discord's "Upload your message as a file": the draft as message.txt, or,
/// when it holds a fenced code block with a language, that block as
/// message.<language> with the text around it left in the box.
fn text_as_file(text: &str) -> (String, String, String) {
    // As Discord's /(.*)```(\w+)\n(.*)```(.*)/s: the last opening fence
    // that a later fence closes, to the last fence.
    let opens: Vec<usize> = text.match_indices("```").map(|(i, _)| i).collect();
    for &open in opens.iter().rev() {
        let after = &text[open + 3..];
        let lang_len = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
        if lang_len == 0 || after.as_bytes().get(lang_len) != Some(&b'\n') {
            continue;
        }
        let body_start = open + 3 + lang_len + 1;
        let Some(close) = text.rfind("```").filter(|c| *c >= body_start) else { continue };
        let rest = format!("{}{}", &text[..open], &text[close + 3..]);
        return (format!("message.{}", &after[..lang_len]), text[body_start..close].to_string(), rest);
    }
    ("message.txt".into(), text.to_string(), String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_an_attachment_keeps_ids_in_order_or_deletes_an_empty_message() {
        let mut m: Message = serde_json::from_value(json!({
            "attachments": [{"id":"12"}, {"id":"20","filename":"cat.png"}, {"id":"18"}]
        })).unwrap();
        assert!(!removal_empties_message(&m));
        assert_eq!(remaining_attachments(&m, Id(20)), json!({"attachments":[{"id":"12"},{"id":"18"}]}));
        m.attachments.truncate(1);
        assert!(removal_empties_message(&m));
        m.content = "caption".into();
        assert!(!removal_empties_message(&m));
        assert_eq!(remaining_attachments(&m, Id(12)), json!({"attachments":[]}));
    }

    fn labels(list: &[CommandEntry], q: &str) -> Vec<String> {
        list.iter().filter(|e| entry_matches(e, q)).map(|e| e.label()).collect()
    }

    #[test]
    fn default_thread_names_match_discord_web() {
        // (Expected values from Discord web's own function, run on the same text.)
        assert_eq!(thread_name_from_text("Hello world, this is a fairly long message that goes on"), "Hello world, this is a fairly long ");
        assert_eq!(thread_name_from_text("## Release notes: version 2.0 is out today!\nmore"), "Release notes: version 2.0 is out today!");
        assert_eq!(thread_name_from_text("Supercalifragilisticexpialidocious-and-even-longer-words"), "Supercalifragilisticexpialidocious-and-");
        assert_eq!(thread_name_from_text("short one"), "short one");
        assert_eq!(thread_name_from_text("!wow"), "!wow");
        assert_eq!(thread_name_from_text(&"a".repeat(45)), format!("{}...", "a".repeat(40)));
        assert_eq!(cut_thread_name("Poll?", 80), "Poll?");
    }

    #[test]
    fn linked_accounts_become_commands() {
        let conns = json!([
            { "type": "epicgames", "id": "e1", "name": "CrabbyBuilder" },
            { "type": "roblox", "id": "156", "name": "builderman" },
            { "type": "spotify", "id": "abc", "name": "You" },
            { "type": "steam", "id": "1", "name": "" },
        ]);
        let playlists = Ok(json!([["Crab Rave", "https://open.spotify.com/playlist/p1"]]));
        let list = connection_commands(&conns, Some(&playlists));
        // Everything, by the platforms' own names (no nicknames, no nameless account).
        assert_eq!(
            labels(&list, ""),
            ["/epicgames username", "/roblox username", "/roblox profile", "/spotify username", "/spotify profile", "/spotify playlist Crab Rave"]
        );
        // "/fortnite" is Epic Games; Epic has no profile pages to link.
        assert_eq!(labels(&list, "fort"), ["/fortnite username"]);
        assert_eq!(labels(&list, "fortnite user"), ["/fortnite username"]);
        let insert = |label: &str| list.iter().find(|e| e.label() == label).and_then(|e| e.cmd["insert"].as_str().map(String::from));
        assert_eq!(insert("/fortnite username").as_deref(), Some("CrabbyBuilder"));
        // (Discord's own link for Roblox has no "www.".)
        assert_eq!(insert("/roblox profile").as_deref(), Some("https://roblox.com/users/156/profile"));
        assert_eq!(insert("/spotify profile").as_deref(), Some("https://open.spotify.com/user/abc"));
        assert_eq!(insert("/spotify playlist Crab Rave").as_deref(), Some("https://open.spotify.com/playlist/p1"));
    }

    #[test]
    fn playlists_say_when_they_are_not_there_yet() {
        let conns = json!([{ "type": "spotify", "id": "abc", "name": "You" }]);
        let row = |p: Option<&Result<Value, String>>| {
            let list = connection_commands(&conns, p);
            let e = list.iter().find(|e| e.path.first().map(String::as_str) == Some("playlist")).unwrap();
            (e.description.clone(), e.cmd["insert"].is_null())
        };
        assert_eq!(row(None), ("Loading your playlists…".to_string(), true));
        assert_eq!(row(Some(&Ok(json!([])))), ("No public playlists on your Spotify profile".to_string(), true));
        assert_eq!(row(Some(&Err("Spotify returned 500".into()))), ("Couldn't load your playlists: Spotify returned 500".to_string(), true));
    }

    #[test]
    fn only_joinable_and_followable_activities_are_offered() {
        let a = |kind: u8, flags: u32| discord::model::Activity { kind, flags, ..Default::default() };
        assert!(invitable(&a(2, 48)));
        assert!(invitable(&a(0, 2)));
        assert!(invitable(&a(3, 16)));
        assert!(!invitable(&a(2, 0)));
        assert!(!invitable(&a(0, 16)));
        assert!(!invitable(&a(0, 2 | 256)));
        assert!(!invitable(&a(4, 16)));
    }

    #[test]
    fn a_message_becomes_a_file_as_discord_splits_it() {
        assert_eq!(super::text_as_file("hello"), ("message.txt".into(), "hello".into(), String::new()));
        let (name, body, rest) = super::text_as_file("look:\n```rs\nfn main() {}\n``` neat");
        assert_eq!((name.as_str(), body.as_str(), rest.as_str()), ("message.rs", "fn main() {}\n", "look:\n neat"));
        assert_eq!(super::text_as_file("```\nno language\n```").0, "message.txt");
    }
}
