//! Discord's formatting bar: Bold, Italic, Underline, Strikethrough, Quote,
//! Code and Spoiler for a text box's selection, written as Markdown.
//!
//! The toggling follows Discord's own (a button whose Markdown already wraps
//! the selection takes it off again, and shows as pressed), and the floating
//! bar over a composer selection shows and hides as Discord's does.

use eframe::egui;
use egui::text::{CCursor, CCursorRange};
use egui::{pos2, vec2, Color32, CursorIcon, Id, Order, Rect, Sense, Shape, Stroke, Ui};

use crate::style::{icon, rgb, rgba};

/// One button of the formatting bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fmt {
    Bold,
    Italic,
    Underline,
    Strike,
    Quote,
    Code,
    Spoiler,
}

/// The buttons in Discord's order (the divider goes before Quote).
pub const ALL: [Fmt; 7] = [Fmt::Bold, Fmt::Italic, Fmt::Underline, Fmt::Strike, Fmt::Quote, Fmt::Code, Fmt::Spoiler];

impl Fmt {
    /// The Markdown that wraps a selection ("> " starts each quoted line).
    pub fn marker(self) -> &'static str {
        match self {
            Fmt::Bold => "**",
            Fmt::Italic => "*",
            Fmt::Underline => "__",
            Fmt::Strike => "~~",
            Fmt::Quote => "> ",
            Fmt::Code => "`",
            Fmt::Spoiler => "||",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Fmt::Bold => "Bold",
            Fmt::Italic => "Italic",
            Fmt::Underline => "Underline",
            Fmt::Strike => "Strikethrough",
            Fmt::Quote => "Quote",
            Fmt::Code => "Code",
            Fmt::Spoiler => "Spoiler",
        }
    }

    /// Discord's icon for the button.
    pub fn glyph(self) -> &'static str {
        match self {
            Fmt::Bold => icon::BOLD,
            Fmt::Italic => icon::ITALIC,
            Fmt::Underline => icon::UNDERLINE,
            Fmt::Strike => icon::STRIKETHROUGH,
            Fmt::Quote => icon::QUOTE,
            Fmt::Code => icon::CODE,
            Fmt::Spoiler => icon::EYE,
        }
    }

    /// Where it sits in the inline lists below (Quote is per line instead).
    fn inline(self) -> Option<usize> {
        match self {
            Fmt::Bold => Some(0),
            Fmt::Italic => Some(1),
            Fmt::Underline => Some(2),
            Fmt::Strike => Some(3),
            Fmt::Code => Some(4),
            Fmt::Spoiler => Some(5),
            Fmt::Quote => None,
        }
    }
}

/// A Markdown marker found next to a selection edge: where it starts (in
/// chars) and how many chars it has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Mark {
    at: usize,
    len: usize,
}

fn is_md(c: char) -> bool {
    matches!(c, '*' | '_' | '~' | '`' | '|')
}

/// Discord's lookup: the first `syntax` in `run`, unless the char just
/// before or after it repeats the syntax's first char (so "**" isn't found
/// inside "***").
fn find(run: &[char], syntax: &str) -> Option<usize> {
    let s: Vec<char> = syntax.chars().collect();
    let n = (0..=run.len().checked_sub(s.len())?).find(|&i| run[i..i + s.len()] == s[..])?;
    let first = s[0];
    let clash = (n > 0 && run[n - 1] == first) || run.get(n + s.len()) == Some(&first);
    (!clash).then_some(n)
}

/// The markers around the edge at `pos`, per inline style: Discord reads the
/// run of Markdown chars on both sides of the edge, within its line.
fn marks_at(chars: &[char], pos: usize) -> [Option<Mark>; 6] {
    let line_start = chars[..pos].iter().rposition(|&c| c == '\n').map_or(0, |i| i + 1);
    let line_end = chars[pos..].iter().position(|&c| c == '\n').map_or(chars.len(), |i| pos + i);
    let mut a = pos;
    while a > line_start && is_md(chars[a - 1]) {
        a -= 1;
    }
    let mut b = pos;
    while b < line_end && is_md(chars[b]) {
        b += 1;
    }
    let run = &chars[a..b];
    let mut out = [None; 6];
    // "***" is italics around bold, "___" italics around underline.
    for (syntax, second) in [("***", 0), ("___", 2)] {
        if let Some(i) = find(run, syntax) {
            out[1] = Some(Mark { at: a + i, len: 1 });
            out[second] = Some(Mark { at: a + i + 1, len: 2 });
        }
    }
    for (syntax, slot) in [("**", 0), ("*", 1), ("_", 1), ("__", 2), ("`", 4), ("~~", 3), ("||", 5)] {
        if let Some(i) = find(run, syntax) {
            out[slot] = Some(Mark { at: a + i, len: syntax.chars().count() });
        }
    }
    out
}

/// The selection as sorted char indices.
fn sorted(chars: usize, range: Option<CCursorRange>) -> (usize, usize) {
    range.map_or((chars, chars), |r| {
        let (x, y) = (r.primary.index.min(chars), r.secondary.index.min(chars));
        (x.min(y), x.max(y))
    })
}

/// The start of every line from the one holding `a` to the one holding `b`.
fn line_starts(chars: &[char], a: usize, b: usize) -> Vec<usize> {
    let first = chars[..a].iter().rposition(|&c| c == '\n').map_or(0, |i| i + 1);
    let mut starts = vec![first];
    starts.extend((first..b).filter(|&i| chars[i] == '\n').map(|i| i + 1));
    starts
}

fn quoted(chars: &[char], at: usize) -> bool {
    chars[at..].starts_with(&['>', ' '])
}

/// Which buttons show as pressed for the selection `a..b` (char indices):
/// the inline styles found at both edges, and Quote when the selection's
/// first line is quoted.
pub fn pressed(text: &str, a: usize, b: usize) -> [bool; 7] {
    let chars: Vec<char> = text.chars().collect();
    let (a, b) = (a.min(chars.len()), b.min(chars.len()));
    let (before, after) = (marks_at(&chars, a), marks_at(&chars, b));
    let mut out = [false; 7];
    for (i, f) in ALL.iter().enumerate() {
        out[i] = match f.inline() {
            Some(s) => before[s].is_some() && after[s].is_some(),
            None => quoted(&chars, line_starts(&chars, a, a)[0]),
        };
    }
    out
}

/// Toggles `fmt` on the selection `a..b` of `text` and gives the new
/// selection, or `None` when adding it would pass `limit` chars.
pub fn toggle(text: &mut String, a: usize, b: usize, fmt: Fmt, limit: usize) -> Option<(usize, usize)> {
    let mut chars: Vec<char> = text.chars().collect();
    let (a, b) = (a.min(chars.len()), b.min(chars.len()));
    let picked = match fmt.inline() {
        Some(slot) => {
            let (start, end) = (marks_at(&chars, a)[slot], marks_at(&chars, b)[slot]);
            match (start, end) {
                // Already wrapped: take both markers off.
                (Some(s), Some(e)) if s.at + s.len <= e.at => {
                    chars.drain(e.at..e.at + e.len);
                    chars.drain(s.at..s.at + s.len);
                    let mut na = a;
                    if a >= s.at {
                        na = na.saturating_sub(s.len);
                    }
                    let mut nb = b;
                    if b >= s.at {
                        nb = nb.saturating_sub(s.len);
                    }
                    if b > e.at {
                        nb = nb.saturating_sub(e.len);
                    }
                    (na, nb)
                }
                _ => {
                    let m: Vec<char> = fmt.marker().chars().collect();
                    if chars.len() + 2 * m.len() > limit {
                        return None;
                    }
                    chars.splice(b..b, m.iter().copied());
                    chars.splice(a..a, m.iter().copied());
                    (a + m.len(), b + m.len())
                }
            }
        }
        None => {
            // Every line the selection touches: all quoted → unquoted, else
            // the unquoted ones get quoted.
            let starts = line_starts(&chars, a, b);
            let all = starts.iter().all(|&s| quoted(&chars, s));
            let edits: Vec<usize> = starts.into_iter().filter(|&s| all || !quoted(&chars, s)).collect();
            if !all && chars.len() + 2 * edits.len() > limit {
                return None;
            }
            // Where a position lands once the prefixes go in or out.
            let moved = |p: usize| -> usize {
                edits.iter().fold(p, |q, &s| match (all, p >= s) {
                    (false, true) => q + 2,
                    (true, true) => q - (p - s).min(2),
                    _ => q,
                })
            };
            let (na, nb) = (moved(a), moved(b));
            for &s in edits.iter().rev() {
                if all {
                    chars.drain(s..s + 2);
                } else {
                    chars.splice(s..s, ['>', ' ']);
                }
            }
            (na, nb)
        }
    };
    *text = chars.into_iter().collect();
    Some(picked)
}

/// Toggles `fmt` on the selection of the text box `id` and keeps it
/// focused, with the formatted text selected.
pub fn apply(ctx: &egui::Context, id: Id, text: &mut String, fmt: Fmt, limit: usize) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let (a, b) = sorted(text.chars().count(), state.cursor.char_range());
    let Some((na, nb)) = toggle(text, a, b, fmt, limit) else { return };
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(na), CCursor::new(nb))));
    state.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

/// The floating bar's colours: Discord draws it in fixed shades in every
/// theme (--primary-800 behind, --primary-300 icons).
const BAR_FILL: Color32 = rgb(0x121214);
const ICON: Color32 = rgb(0xc9cace);
const ICON_HOT: Color32 = rgb(0xfbfbfb);
/// Each button is 32 px square; the divider is 1 px with 6 px either side.
const BUTTON: f32 = 32.0;
const BAR_W: f32 = 7.0 * BUTTON + 13.0;

/// Whether the floating bar is up, and when it is due to show.
#[derive(Clone, Copy, Default)]
struct BarState {
    shown: bool,
    due: Option<f64>,
    rect: Option<Rect>,
    focused: bool,
}

/// Discord's floating formatting bar over a composer's selection: it shows
/// 100 ms after a left-button release while the box has a selection, and
/// goes away on any key, a press outside it, another button, or the window
/// losing or gaining focus. Returns true when it changed `text`.
pub fn floating(ui: &Ui, out: &egui::text_edit::TextEditOutput, id: Id, text: &mut String, limit: usize) -> bool {
    let ctx = ui.ctx();
    let key = id.with("format_bar");
    let mut st: BarState = ctx.data(|d| d.get_temp(key)).unwrap_or_default();
    let (now, focused, any_key, pressed_at, released, other_button, pointer, held) = ctx.input(|i| {
        let pressed_at = i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten();
        let other = i.pointer.button_pressed(egui::PointerButton::Secondary) || i.pointer.button_pressed(egui::PointerButton::Middle);
        let key = i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::Text(_)));
        let held = i.pointer.any_down() || i.pointer.any_released();
        (i.time, i.focused, key, pressed_at, i.pointer.primary_released(), other, i.pointer.interact_pos(), held)
    });
    let range = out.state.cursor.char_range().filter(|r| r.primary.index != r.secondary.index);
    let on_bar = |p: Option<egui::Pos2>| p.is_some_and(|p| st.rect.is_some_and(|r| r.contains(p)));
    let hide = any_key || other_button || focused != st.focused || (pressed_at.is_some() && !on_bar(pressed_at));
    st.focused = focused;
    if hide {
        st.shown = false;
        st.due = None;
    }
    // A press on the bar leaves the box focused (egui would hand focus
    // away; Discord's bar stops the press from reaching the page).
    let pressing_bar = st.shown && held && on_bar(pointer);
    if pressing_bar {
        ctx.memory_mut(|m| m.request_focus(id));
    }
    let has_focus = out.response.has_focus() || pressing_bar;
    let ours = has_focus || out.response.hovered();
    if released && ours && !on_bar(pointer) {
        st.due = Some(now + 0.1);
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if let Some(due) = st.due {
        if now >= due {
            st.due = None;
            st.shown = has_focus && range.is_some();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(due - now));
        }
    }
    let Some(range) = range.filter(|_| st.shown && has_focus) else {
        st.shown &= range.is_some();
        st.rect = None;
        ctx.data_mut(|d| d.insert_temp(key, st));
        return false;
    };

    // Centred over the selection, its foot 12 px above the selection's top
    // (never above the box's own top).
    let at = |c: CCursor| out.galley.pos_from_ccursor(c).translate(out.galley_pos.to_vec2());
    let (focus, anchor) = (at(range.primary), at(range.secondary));
    let (first, last) = (range.primary.index.min(range.secondary.index), range.primary.index.max(range.secondary.index));
    let x = if focus.left() == anchor.left() {
        // Same x on two rows: the middle of everything selected.
        let (mut x0, mut x1) = (f32::INFINITY, f32::NEG_INFINITY);
        let mut row_start = 0;
        for row in &out.galley.rows {
            let row_end = row_start + row.glyphs.len();
            if first <= row_end && last >= row_start {
                x0 = x0.min(out.galley_pos.x + row.x_offset(first.saturating_sub(row_start)));
                x1 = x1.max(out.galley_pos.x + row.x_offset((last - row_start.min(last)).min(row.glyphs.len())));
            }
            row_start = row_end + usize::from(row.ends_with_newline);
        }
        if x0.is_finite() { (x0 + x1) / 2.0 } else { focus.left() }
    } else {
        (focus.left() + anchor.left()) / 2.0
    };
    let top = out.response.rect.intersect(ui.clip_rect()).top();
    let y = focus.top().min(anchor.top()).max(top);
    let rect = Rect::from_min_size(pos2(x - BAR_W / 2.0, y - 12.0 - BUTTON), vec2(BAR_W, BUTTON));
    st.rect = Some(rect);

    let pressed = pressed(text, first, last);
    let mut changed = false;
    egui::Area::new(key)
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            let p = ui.painter();
            let shadow = egui::epaint::Shadow { offset: vec2(0.0, 12.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(61) };
            p.add(shadow.as_shape(rect, 4.0));
            // (Discord's ring sits just outside the bar.)
            p.rect_stroke(rect.expand(0.5), 4.5, Stroke::new(1.0_f32, rgba(255, 255, 255, 20)));
            p.rect_filled(rect, 4.0, BAR_FILL);
            // The arrow under the middle, over the ring.
            let c = rect.center_bottom();
            p.add(Shape::convex_polygon(vec![c + vec2(-8.0, -1.0), c + vec2(8.0, -1.0), c + vec2(0.0, 8.0)], BAR_FILL, Stroke::NONE));
            let mut left = rect.left();
            for (i, f) in ALL.into_iter().enumerate() {
                if f == Fmt::Quote {
                    p.vline(left + 6.5, rect.center().y - 10.0..=rect.center().y + 10.0, Stroke::new(1.0_f32, rgba(255, 255, 255, 10)));
                    left += 13.0;
                }
                let r = Rect::from_min_size(pos2(left, rect.top()), vec2(BUTTON, BUTTON));
                left += BUTTON;
                let resp = ui.interact(r, key.with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let (on, hot) = (pressed[i], resp.hovered());
                if on || hot {
                    let fill = if on { rgba(151, 151, 159, 51) } else { rgba(151, 151, 159, 31) };
                    // (Rounded only where the bar's own corners are.)
                    let round = egui::Rounding { nw: if i == 0 { 4.0 } else { 0.0 }, sw: if i == 0 { 4.0 } else { 0.0 }, ne: if i == 6 { 4.0 } else { 0.0 }, se: if i == 6 { 4.0 } else { 0.0 } };
                    p.rect_filled(r, round, fill);
                }
                let color = if on { Color32::WHITE } else if hot { ICON_HOT } else { ICON };
                super::paint_icon(p, Rect::from_center_size(r.center(), vec2(20.0, 20.0)), f.glyph(), color);
                if resp.clicked() {
                    apply(ctx, id, text, f, limit);
                    changed = true;
                }
            }
        });
    ctx.data_mut(|d| d.insert_temp(key, st));
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, a: usize, b: usize, f: Fmt) -> (String, usize, usize) {
        let mut s = text.to_string();
        let (x, y) = toggle(&mut s, a, b, f, usize::MAX).unwrap();
        (s, x, y)
    }

    #[test]
    fn wraps_and_unwraps_like_discord() {
        assert_eq!(run("say hi now", 4, 6, Fmt::Bold), ("say **hi** now".into(), 6, 8));
        assert_eq!(run("say **hi** now", 6, 8, Fmt::Bold), ("say hi now".into(), 4, 6));
        // Bold inside italics: "***hi***" takes either off on its own.
        assert_eq!(run("***hi***", 3, 5, Fmt::Italic), ("**hi**".into(), 2, 4));
        assert_eq!(run("***hi***", 3, 5, Fmt::Bold), ("*hi*".into(), 1, 3));
        assert_eq!(run("__a__", 2, 3, Fmt::Underline), ("a".into(), 0, 1));
        assert_eq!(run("||x||", 2, 3, Fmt::Spoiler), ("x".into(), 0, 1));
        // Italics isn't mistaken for the bold around it.
        assert_eq!(run("**hi**", 2, 4, Fmt::Italic), ("***hi***".into(), 3, 5));
    }

    #[test]
    fn pressed_states() {
        let p = pressed("a **b** c", 4, 5);
        assert!(p[0] && !p[1] && !p[4]);
        let p = pressed("***b***", 3, 4);
        assert!(p[0] && p[1]);
        assert!(pressed("> quoted", 3, 5)[4]);
        assert!(!pressed("plain", 1, 3)[4]);
    }

    #[test]
    fn quotes_per_line() {
        assert_eq!(run("one\ntwo", 1, 5, Fmt::Quote), ("> one\n> two".into(), 3, 9));
        assert_eq!(run("> one\n> two", 3, 9, Fmt::Quote), ("one\ntwo".into(), 1, 5));
        // A mix: only the unquoted line gets one.
        assert_eq!(run("> one\ntwo", 3, 7, Fmt::Quote), ("> one\n> two".into(), 3, 9));
    }

    #[test]
    fn keeps_to_the_limit() {
        let mut s = "abc".to_string();
        assert_eq!(toggle(&mut s, 0, 3, Fmt::Bold, 6), None);
        assert_eq!(s, "abc");
    }
}
