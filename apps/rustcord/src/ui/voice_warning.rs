//! Discord's warnings about people you blocked or ignored in voice: "Join
//! voice?" before you join a channel one of them is in, and "Leave voice?"
//! when one of them joins yours (or you block or ignore someone who is
//! there). Read from Discord web (its voice-connect step, its store of
//! blocked and ignored people per voice channel, the two modals and their
//! shared-spaces-warning-storage) and drawn as it draws them.
//!
//! Answering a warning keeps them all quiet for an hour, and quiet about the
//! people it named for two days. Those times stay on this computer (in the
//! local prefs, as Discord keeps them in its local storage); Discord's
//! tracking events for the warnings are left out.

use super::guild_pages::modal_frame_on;
use crate::app::RustCord;
use crate::style::{bold_font, icon, icon_font, medium, Theme};
use discord::model::Id;
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align, Align2, Color32, CursorIcon, FontId, Galley, Order, Rect, Sense, TextFormat, Ui};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// Discord's picture at the top of both warnings.
const GRAPHIC: &str = "https://cdn.discordapp.com/assets/content/971d3a140aa11a3830346a83266ea28b2f4e586e9b4f02eed4315538f6a9ebbe.svg";
const WARNING_ICON: &[u8] = include_bytes!("../../assets/call/warning.svg");

const HOUR: i64 = 3_600_000;
const TWO_DAYS: i64 = 48 * HOUR;

/// When warnings were last answered (Unix ms), kept with the local prefs.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Dismissed {
    /// The last answer about each person, by user id.
    pub users: HashMap<String, i64>,
    /// The last answer of all.
    pub global: i64,
}

impl Dismissed {
    fn user_quiet(&self, user: Id, now: i64) -> bool {
        self.users.get(&user.0.to_string()).is_some_and(|&at| at > now - TWO_DAYS)
    }

    /// No "Leave voice?" about `user`: any warning answered in the last
    /// hour, or one about them in the last two days.
    fn quiet_about(&self, user: Id, now: i64) -> bool {
        self.global > now - HOUR || self.user_quiet(user, now)
    }

    /// No "Join voice?" for these people: any warning answered in the last
    /// hour, or every one of them answered for in the last two days.
    fn quiet_for(&self, users: &[Id], now: i64) -> bool {
        self.global > now - HOUR || users.iter().all(|u| self.user_quiet(*u, now))
    }

    /// The warning about `users` was answered `now` (answers older than two
    /// days are dropped, as they no longer count).
    fn answered(&mut self, users: impl IntoIterator<Item = Id>, now: i64) {
        self.users.retain(|_, at| *at > now - TWO_DAYS);
        for u in users {
            self.users.insert(u.0.to_string(), now);
        }
        self.global = now;
    }
}

/// The warnings' state.
#[derive(Default)]
pub struct VoiceWarning {
    open: Option<Warning>,
    /// "Leave voice?" warnings waiting behind the one showing: (channel, user).
    queue: VecDeque<(Id, Id)>,
    /// The channel the next join goes ahead in without asking ("Join" was
    /// pressed on its warning).
    bypass: Option<Id>,
    /// The blocked and ignored people in your voice channel when it was last
    /// looked at, to see who arrives.
    seen: Option<(Id, HashSet<Id>)>,
}

struct Warning {
    channel: Id,
    kind: Kind,
}

enum Kind {
    Join { blocked: Vec<Id>, ignored: Vec<Id> },
    Leave { user: Id, blocked: bool },
}

/// What was pressed.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    /// The left button: "Join" / "Stay here".
    Stay,
    /// The right one: "Don't join" / "Leave".
    Go,
    /// ✕, Esc or a click beside it.
    Close,
}

impl RustCord {
    /// The people in `channel` you blocked, and those you ignored (one can
    /// be both, as on Discord), leaving out you.
    fn blocked_and_ignored_in(&self, channel: Id) -> (Vec<Id>, Vec<Id>) {
        let me = self.store.me_id();
        let (mut blocked, mut ignored) = (Vec::new(), Vec::new());
        for &u in self.store.voice.get(&channel).into_iter().flatten() {
            if Some(u) == me {
                continue;
            }
            let Some(r) = self.store.relationships.get(&u) else { continue };
            if r.kind == 2 {
                blocked.push(u);
            }
            if r.user_ignored {
                ignored.push(u);
            }
        }
        (blocked, ignored)
    }

    /// Before joining `channel`: true when "Join voice?" opened instead.
    pub(crate) fn voice_warning_stops(&mut self, channel: Id) -> bool {
        if self.voice_warning.bypass.take() == Some(channel) || self.voice.as_ref().is_some_and(|v| v.channel == channel) {
            return false;
        }
        let (blocked, ignored) = self.blocked_and_ignored_in(channel);
        let everyone: Vec<Id> = blocked.iter().chain(&ignored).copied().collect();
        if everyone.is_empty() || self.prefs.voice_warnings.quiet_for(&everyone, crate::ui::invite_card::wall_ms()) {
            return false;
        }
        self.voice_warning.open = Some(Warning { channel, kind: Kind::Join { blocked, ignored } });
        true
    }

    /// After a voice or relationship change: someone blocked or ignored who
    /// wasn't in your voice channel a moment ago is now ("Leave voice?").
    /// Switching channels only takes note of who's there.
    pub(crate) fn voice_warning_watch(&mut self) {
        let Some(channel) = self.voice.as_ref().map(|v| v.channel) else {
            self.voice_warning.seen = None;
            self.voice_warning.queue.clear();
            return;
        };
        let (blocked, ignored) = self.blocked_and_ignored_in(channel);
        let now_here: HashSet<Id> = blocked.into_iter().chain(ignored).collect();
        if let Some((seen_in, before)) = &self.voice_warning.seen {
            if *seen_in == channel {
                let now = crate::ui::invite_card::wall_ms();
                for &u in now_here.difference(before) {
                    if !self.prefs.voice_warnings.quiet_about(u, now) && !self.voice_warning.queue.contains(&(channel, u)) {
                        self.voice_warning.queue.push_back((channel, u));
                    }
                }
            }
        }
        self.voice_warning.seen = Some((channel, now_here));
        self.voice_warning_next();
    }

    /// The next waiting "Leave voice?", while nothing is showing (one about
    /// someone who has since left, or a channel you left, is dropped).
    fn voice_warning_next(&mut self) {
        while self.voice_warning.open.is_none() {
            let Some((channel, user)) = self.voice_warning.queue.pop_front() else { return };
            let here = self.voice.as_ref().is_some_and(|v| v.channel == channel) && self.store.voice.get(&channel).is_some_and(|l| l.contains(&user));
            let Some(r) = self.store.relationships.get(&user).filter(|r| here && (r.kind == 2 || r.user_ignored)) else { continue };
            if self.store.users.contains_key(&user) {
                self.voice_warning.open = Some(Warning { channel, kind: Kind::Leave { user, blocked: r.kind == 2 } });
            }
        }
    }

    /// The warning, while one is open.
    pub fn voice_warning_ui(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.voice_warning.open else { return };
        let t = self.theme.clone();
        let channel = w.channel;
        let guild = self.store.channels.get(&channel).and_then(|c| c.guild_id);
        // (Discord leaves out anyone it doesn't know.)
        let known = |ids: &[Id]| -> Vec<Id> { ids.iter().copied().filter(|u| self.store.users.contains_key(u)).collect() };
        let (title, subtitle, people, total, heard, stay, go) = match &w.kind {
            Kind::Join { blocked, ignored } => {
                let (b, i) = (known(blocked), known(ignored));
                let subtitle = match (b.len(), i.len()) {
                    (0, 0) => None,
                    (_, 0) if blocked.len() == 1 => Some("Someone you blocked is here. If you join, they will still be blocked."),
                    (_, 0) => Some("People you blocked are here. If you join, they will still be blocked."),
                    (0, _) if ignored.len() == 1 => Some("Someone you ignored is here. If you join, they will still be ignored."),
                    (0, _) => Some("People you ignored are here. If you join, they will still be ignored."),
                    _ => Some("People you blocked or ignored are here. If you join, they will still be blocked or ignored."),
                };
                let everyone: Vec<Id> = b.iter().chain(&i).copied().collect();
                ("Join voice?", subtitle, everyone, b.len() + i.len(), "You will be able to hear each other", "Join", "Don't join")
            }
            Kind::Leave { user, blocked } => {
                let subtitle = if *blocked {
                    "Someone you blocked has joined. If you leave, they will still be blocked."
                } else {
                    "Someone you ignored has joined. If you leave, they will still be ignored."
                };
                ("Leave voice?", Some(subtitle), vec![*user], 1, "You can both hear each other", "Stay here", "Leave")
            }
        };
        if people.is_empty() {
            // Nobody left to warn about.
            self.voice_warning.open = None;
            self.voice_warning_next();
            return;
        }
        let names: Vec<String> = people.iter().take(2).filter_map(|u| self.store.users.get(u)).map(|u| self.store.name_in(guild, Some(channel), u)).collect();
        let avatars: Vec<(Option<String>, String)> = people.iter().take(2).filter_map(|u| self.store.users.get(u)).map(|u| (Some(u.avatar_or_default(64)), u.display_name().to_string())).collect();
        let who = match total {
            1 => crate::i18n::tr("{name} is here").to_string(),
            2 => crate::i18n::tr("{name1} and {name2} are here").to_string(),
            3 => crate::i18n::tr("{name1} and {name2} and 1 other person is here").to_string(),
            n => crate::i18n::trf("{name1} and {name2} and {others} other people are here", &[("others", &(n - 2))]),
        };
        let mut answer = None;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            answer = Some(Answer::Close);
        }
        let dim = modal_frame_on(ctx, &t, "voice_warning", Order::Foreground, CARD_W, |ui| {
            if let Some(a) = draw(ui, &t, crate::i18n::tr(title), subtitle.map(crate::i18n::tr), &who, &names, &avatars, crate::i18n::tr(heard), stay, go) {
                answer = Some(a);
            }
        });
        if dim {
            answer = answer.or(Some(Answer::Close));
        }
        if let Some(a) = answer {
            self.voice_warning_answered(a, &people);
        }
    }

    fn voice_warning_answered(&mut self, answer: Answer, people: &[Id]) {
        let Some(w) = self.voice_warning.open.take() else { return };
        let now = crate::ui::invite_card::wall_ms();
        match w.kind {
            // Discord's ✕ here does what "Join" does; RustCord's only closes,
            // like Esc, so closing never puts you in a call with them.
            Kind::Join { .. } => {
                if answer == Answer::Stay {
                    self.prefs.voice_warnings.answered(people.iter().copied(), now);
                    self.save_prefs();
                    self.voice_warning.bypass = Some(w.channel);
                    self.join_voice(w.channel);
                }
            }
            // Leaving counts as no answer (Discord asks again next time);
            // staying or closing it does.
            Kind::Leave { user, .. } => {
                if answer == Answer::Go {
                    self.leave_voice();
                } else {
                    self.prefs.voice_warnings.answered([user], now);
                    self.save_prefs();
                }
            }
        }
        self.voice_warning_next();
        // The picture is handed back once no warning is left to show.
        if self.voice_warning.open.is_none() {
            self.ctx.forget_image(GRAPHIC);
        }
    }
}

const GLOW: (Color32, Color32) = (Color32::from_rgba_premultiplied(48, 26, 73, 77), Color32::from_rgba_premultiplied(19, 7, 41, 77));

/// The card's width inside its 1 px edge (Discord's 480 px modal).
const CARD_W: f32 = 478.0;
/// The text's width (the card's, less 32 px each side).
const TEXT_W: f32 = 414.0;

/// Discord's modal with a picture (its warning layout), measured on Discord
/// web: a purple glow behind the header, the 288×162 picture, a 24/32
/// semibold title and a 16/20 subtitle, centred; rows of who's there and
/// what it means; then the two buttons side by side.
#[allow(clippy::too_many_arguments)]
fn draw(ui: &mut Ui, t: &Theme, title: &str, subtitle: Option<&str>, who: &str, names: &[String], avatars: &[(Option<String>, String)], heard: &str, stay: &str, go: &str) -> Option<Answer> {
    let mut answer = None;
    let title = centred(ui, title, bold_font(24.0), 32.0, t.header_primary);
    let sub = subtitle.map(|s| centred(ui, s, FontId::proportional(16.0), 20.0, t.header_secondary));
    let title_h = title.size().y;
    let head_h = 230.0 + title_h + sub.as_ref().map_or(0.0, |g| 8.0 + g.size().y) + 16.0;
    let (head, _) = ui.allocate_exact_size(vec2(CARD_W, head_h), Sense::hover());
    let p = ui.painter();
    // The glow, over the card's top edge as Discord's is: (160, 86, 242) on
    // the left to (62, 22, 137) on the right, at 30 %.
    let glow = Rect::from_min_max(head.min - vec2(1.0, 1.0), pos2(head.right() + 1.0, head.bottom()));
    super::nitro_home::glow(ui, glow, 12.0, GLOW.0, GLOW.1);
    let picture = Rect::from_min_size(pos2(head.center().x - 144.0, head.top() + 44.0), vec2(288.0, 162.0));
    if ui.is_rect_visible(picture) {
        egui::Image::new(GRAPHIC).show_loading_spinner(false).paint_at(ui, picture);
    }
    p.galley(pos2(head.center().x, head.top() + 230.0), title, t.header_primary);
    if let Some(g) = sub {
        p.galley(pos2(head.center().x, head.top() + 230.0 + title_h + 8.0), g, t.header_secondary);
    }
    let close = Rect::from_min_size(pos2(head.right() - 46.0, head.top() + 8.0), vec2(38.0, 38.0));
    let xr = ui.interact(close, egui::Id::new("voice_warning_close"), Sense::click());
    super::a11y(&xr, egui::WidgetType::Button, crate::i18n::tr("Close"));
    if xr.hovered() {
        ui.painter().rect_filled(close, 8.0, t.bg_hover);
    }
    ui.painter().text(close.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(20.0), t.header_primary);
    if xr.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        answer = Some(Answer::Close);
    }

    // Who's there, then what it means.
    ui.add_space(16.0);
    let rows: [(Row, Arc<Galley>); 2] = [(Row::People(avatars), names_job(ui, t, who, names)), (Row::Warning, wrapped(ui, heard, medium(16.0), t.text_normal))];
    for (i, (row, text)) in rows.into_iter().enumerate() {
        if i > 0 {
            let (line, _) = ui.allocate_exact_size(vec2(CARD_W, 1.0), Sense::hover());
            ui.painter().hline(line.left() + 48.0..=line.left() + 432.0, line.center().y, egui::Stroke::new(1.0_f32, t.border_subtle));
        }
        let icon_h = if matches!(row, Row::Warning) { 24.0 } else { 32.0 };
        let h = 24.0 + text.size().y.max(icon_h);
        let (r, _) = ui.allocate_exact_size(vec2(CARD_W, h), Sense::hover());
        let mid = r.center().y;
        let icon_box = Rect::from_center_size(pos2(r.left() + 44.0 + 16.0, mid), vec2(32.0, icon_h));
        match row {
            Row::People(people) => facepile(ui, t, icon_box, people),
            Row::Warning => {
                let source = super::add_server::tinted_svg("voice-warning", WARNING_ICON, t.interactive_normal);
                egui::Image::new(source).paint_at(ui, Rect::from_center_size(icon_box.center(), vec2(24.0, 24.0)));
            }
        }
        ui.painter().galley(pos2(r.left() + 88.0, mid - text.size().y / 2.0), text, t.text_normal);
    }

    // The buttons: the one that keeps things as they are on the left.
    ui.add_space(32.0);
    let (foot, _) = ui.allocate_exact_size(vec2(CARD_W, 40.0 + 32.0), Sense::hover());
    let left = Rect::from_min_size(pos2(foot.left() + 32.0, foot.top()), vec2(203.0, 40.0));
    if super::button::Button::secondary(stay).show_at(ui, t, left, egui::Id::new("voice_warning_stay")).clicked() {
        answer = Some(Answer::Stay);
    }
    if super::button::Button::primary(go).show_at(ui, t, left.translate(vec2(211.0, 0.0)), egui::Id::new("voice_warning_go")).clicked() {
        answer = Some(Answer::Go);
    }
    answer
}

enum Row<'a> {
    People(&'a [(Option<String>, String)]),
    Warning,
}

/// One avatar, or Discord's diagonal pair: the first at the top left, the
/// second at the bottom right with a 3 px gap cut round it.
fn facepile(ui: &Ui, t: &Theme, rect: Rect, people: &[(Option<String>, String)]) {
    match people {
        [] => {}
        [(url, name)] => super::paint_avatar(ui, rect, url.clone(), name),
        [(u1, n1), (u2, n2), ..] => {
            let s = rect.width() / 3.0;
            let back = Rect::from_min_size(rect.min, vec2(2.0 * s, 2.0 * s));
            let front = Rect::from_min_size(rect.min + vec2(s, s), vec2(2.0 * s, 2.0 * s));
            super::paint_avatar(ui, back, u1.clone(), n1);
            ui.painter().circle_filled(front.center(), rect.width() * 0.427, t.surface_high);
            super::paint_avatar(ui, front, u2.clone(), n2);
        }
    }
}

/// `text` centred on lines `TEXT_W` wide.
fn centred(ui: &Ui, text: &str, font: FontId, line: f32, color: Color32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color, line_height: Some(line), ..Default::default() });
    job.wrap.max_width = TEXT_W;
    job.halign = Align::Center;
    ui.fonts(|f| f.layout_job(job))
}

/// A row's text width: the text's, less the icon and the row's padding.
const ROW_TEXT_W: f32 = TEXT_W - 12.0 - 32.0 - 12.0 - 12.0;

fn wrapped(ui: &Ui, text: &str, font: FontId, color: Color32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color, line_height: Some(20.0), ..Default::default() });
    job.wrap.max_width = ROW_TEXT_W;
    ui.fonts(|f| f.layout_job(job))
}

/// "{name1} and {name2} are here", the names in semibold.
fn names_job(ui: &Ui, t: &Theme, template: &str, names: &[String]) -> Arc<Galley> {
    let plain = TextFormat { font_id: medium(16.0), color: t.text_normal, line_height: Some(20.0), ..Default::default() };
    let strong = TextFormat { font_id: bold_font(16.0), ..plain.clone() };
    let mut job = LayoutJob::default();
    for (text, slot) in split_names(template) {
        match slot {
            Some(n) => job.append(names.get(n).map_or("", String::as_str), 0.0, strong.clone()),
            None => job.append(text, 0.0, plain.clone()),
        }
    }
    job.wrap.max_width = ROW_TEXT_W;
    ui.fonts(|f| f.layout_job(job))
}

/// A template's pieces: plain text, or which name goes there (`{name}` and
/// `{name1}` are the first, `{name2}` the second).
fn split_names(template: &str) -> Vec<(&str, Option<usize>)> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else { break };
        let slot = match &rest[start + 1..start + len] {
            "name" | "name1" => Some(0),
            "name2" => Some(1),
            _ => None,
        };
        if slot.is_none() {
            // Not a name: keep it as text.
            out.push((&rest[..start + len + 1], None));
        } else {
            if start > 0 {
                out.push((&rest[..start], None));
            }
            out.push(("", slot));
        }
        rest = &rest[start + len + 1..];
    }
    if !rest.is_empty() {
        out.push((rest, None));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_as_discord_keeps_it() {
        let (a, b) = (Id(1), Id(2));
        let mut d = Dismissed::default();
        let now = 10 * TWO_DAYS;
        assert!(!d.quiet_about(a, now) && !d.quiet_for(&[a, b], now));
        d.answered([a], now);
        // Any answer quiets everything for an hour…
        assert!(d.quiet_about(b, now + HOUR - 1) && d.quiet_for(&[a, b], now + HOUR - 1));
        // …then only the people it named, for two days.
        assert!(!d.quiet_about(b, now + HOUR + 1) && d.quiet_about(a, now + HOUR + 1));
        assert!(!d.quiet_for(&[a, b], now + HOUR + 1) && d.quiet_for(&[a], now + HOUR + 1));
        assert!(!d.quiet_about(a, now + TWO_DAYS + 1));
        // Old answers are dropped as new ones come.
        d.answered([b], now + TWO_DAYS + 1);
        assert_eq!(d.users.len(), 1);
    }

    #[test]
    fn names_go_where_the_template_puts_them() {
        assert_eq!(split_names("{name} is here"), vec![("", Some(0)), (" is here", None)]);
        assert_eq!(split_names("Здесь находятся {name1} и {name2}"), vec![("Здесь находятся ", None), ("", Some(0)), (" и ", None), ("", Some(1))]);
        assert_eq!(split_names("{name1}, {name2} et 3 autres"), vec![("", Some(0)), (", ", None), ("", Some(1)), (" et 3 autres", None)]);
    }
}
