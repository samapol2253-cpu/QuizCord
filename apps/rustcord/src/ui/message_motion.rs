//! Chat rows moving the way they do in Phoenix, Discord's native client: a
//! new message first makes room, the chat sliding up, then fades in; a
//! deleted one fades out, then its room closes; a new reaction's pill shows,
//! then its emoji, then its count. Phoenix skips them while its window isn't
//! focused, and so does RustCord. Reduced Motion turns them off (they're chat
//! motion, not the popouts, menus and dialogs of "Open and close
//! animations").
//!
//! Phoenix's own numbers for these aren't known: the timings are measured
//! from a 60 fps recording of it (2026-12-08), run on [`Spring::SLIDE`] and
//! [`Spring::FADE`].

use super::motion::Spring;
use discord::model::{Id, Message, ReactionEmoji};
use eframe::egui;
use std::collections::HashMap;

/// A new message fades in once its room is made (measured: 0.1 s).
const ROOM_FIRST: f32 = 0.1;
/// A deleted message's room closes once it has faded (as long as it takes to
/// fade in: 0.2 s).
const FADE_FIRST: f32 = 0.2;
/// More new messages than this at once is a reload (after reconnecting), not
/// messages arriving one by one: those just show.
const MOST_AT_ONCE: usize = 3;
/// Deleted messages kept fading at once; past it the rest just go.
const MOST_GONE: usize = 10;
/// Every row and pill motion is over by then.
const LONGEST: f64 = 0.6;
/// A reaction's emoji follows its pill, and its count the emoji (measured).
const EMOJI_AFTER: f32 = 0.10;
const COUNT_AFTER: f32 = 0.16;

/// How much of a moving row shows: the share of its height it takes, and its
/// opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub room: f32,
    pub alpha: f32,
}

/// A reaction pill on its way in: how far it, its emoji and its count are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pop {
    pub pill: f32,
    pub emoji: f32,
    pub count: f32,
}

impl Pop {
    pub const SHOWN: Self = Self { pill: 1.0, emoji: 1.0, count: 1.0 };
}

#[derive(Default)]
pub struct MessageMotion {
    /// The open chat's newest message when its list was last laid out:
    /// (channel, message, pass).
    seen: Option<(Id, Id, u64)>,
    /// Messages that turned up while their chat was on screen, by row key:
    /// when, and their full height once laid out.
    born: HashMap<u64, (f64, f32)>,
    /// Deleted messages on their way out: (message, when).
    gone: Vec<(Message, f64)>,
    /// Each laid-out message's reactions as last laid out: (pass, emoji keys).
    reactions: HashMap<Id, (u64, Vec<u64>)>,
    /// Reactions that turned up while their message was on screen.
    reaction_born: HashMap<(Id, u64), f64>,
}

/// Whether chat rows move now: RustCord is the focused window (or
/// RUSTCORD_DEV_ANIMATE is set), and Reduced Motion is off.
pub fn live() -> bool {
    super::animating()
}

/// A row's key: its nonce when it has one (so your own message keeps moving
/// when the gateway's copy replaces RustCord's), else its id.
fn row_key(m: &Message) -> u64 {
    m.nonce_string().map_or(m.id.0, |n| egui::Id::new(n).value())
}

pub fn emoji_key(e: &ReactionEmoji) -> u64 {
    e.id.map_or_else(|| egui::Id::new(e.name.as_deref().unwrap_or_default()).value(), |id| id.0)
}

/// A message arriving `t` seconds ago: room first, then the fade.
fn arriving(t: f32) -> Option<Look> {
    let (room, made) = Spring::SLIDE.progress(t);
    let (alpha, shown) = Spring::FADE.progress(t - ROOM_FIRST);
    (!(made && shown)).then_some(Look { room, alpha })
}

/// A message deleted `t` seconds ago: the fade first, then its room closes.
fn leaving(t: f32) -> Option<Look> {
    let (out, faded) = Spring::FADE.progress(t);
    let (closed, shut) = Spring::SLIDE.progress(t - FADE_FIRST);
    (!(faded && shut)).then_some(Look { room: 1.0 - closed, alpha: 1.0 - out })
}

impl MessageMotion {
    /// Called as `ch`'s list is laid out (`pass`: egui's pass number):
    /// notes the messages new since the pass before. A chat just opened,
    /// shown again or reloaded (not `ready`: still the saved copy) shows as
    /// it is.
    pub fn note_list(&mut self, ch: Id, list: &[Message], ready: bool, pass: u64, now: f64) {
        let newest = list.last().map(|m| m.id);
        if let Some((was_ch, was_newest, was_pass)) = self.seen {
            if was_ch == ch && pass <= was_pass + 1 && ready && live() {
                let new = list.iter().rev().take_while(|m| m.id > was_newest).count();
                if new <= MOST_AT_ONCE {
                    for m in &list[list.len() - new..] {
                        self.born.entry(row_key(m)).or_insert((now, 0.0));
                    }
                }
            }
        }
        self.seen = newest.map(|n| (ch, n, pass));
        self.born.retain(|_, (at, _)| now - *at < LONGEST);
        self.gone.retain(|(_, at)| now - *at < LONGEST);
        self.reaction_born.retain(|_, at| now - *at < LONGEST);
        self.reactions.retain(|_, (p, _)| *p + 2 >= pass);
    }

    /// `m`'s row while it's arriving, with its full height as last laid out
    /// (0 before its first layout).
    pub fn arrival(&self, m: &Message, now: f64) -> Option<(Look, f32)> {
        if self.born.is_empty() {
            return None;
        }
        let (at, full) = *self.born.get(&row_key(m))?;
        Some((arriving((now - at) as f32)?, full))
    }

    /// An arriving row's full height, measured as it was laid out.
    pub fn measured(&mut self, m: &Message, full: f32) {
        if let Some(b) = self.born.get_mut(&row_key(m)) {
            b.1 = full;
        }
    }

    /// `m` was deleted from the open chat: it fades out where it was.
    pub fn deleted(&mut self, m: Message, now: f64) {
        if live() && self.gone.len() < MOST_GONE {
            self.gone.push((m, now));
        }
    }

    /// A deleted message is back (Discord refused the delete): it stops
    /// fading out.
    pub fn restored(&mut self, id: Id) {
        self.gone.retain(|(m, _)| m.id != id);
    }

    /// `ch`'s deleted messages still fading, oldest message first, each with
    /// how it looks now.
    pub fn gone_rows(&self, ch: Id, now: f64) -> Vec<(Message, Look)> {
        let mut rows: Vec<(Message, Look)> = self
            .gone
            .iter()
            .filter(|(m, _)| m.channel_id == ch)
            .filter_map(|(m, at)| Some((m.clone(), leaving((now - at) as f32)?)))
            .collect();
        rows.sort_by_key(|(m, _)| m.id);
        rows
    }

    /// `msg`'s reactions (their [`emoji_key`]s) as its row is laid out: the
    /// ones it didn't have the pass before are new.
    /// (Allocates only when they changed: it runs for every row on screen,
    /// every frame.)
    pub fn note_reactions(&mut self, msg: Id, keys: impl ExactSizeIterator<Item = u64> + Clone, pass: u64, now: f64) {
        let (was_pass, was) = self.reactions.entry(msg).or_insert_with(|| (pass, keys.clone().collect()));
        if *was_pass + 1 >= pass {
            for k in keys.clone().filter(|k| !was.contains(k)) {
                self.reaction_born.entry((msg, k)).or_insert(now);
            }
        }
        *was_pass = pass;
        if was.len() != keys.len() || !keys.clone().zip(was.iter()).all(|(k, w)| k == *w) {
            *was = keys.collect();
        }
    }

    /// How far a new reaction on `msg` has come in (`None` once it's in).
    pub fn pop(&self, msg: Id, key: u64, now: f64) -> Option<Pop> {
        let t = (now - *self.reaction_born.get(&(msg, key))?) as f32;
        let (pill, a) = Spring::SLIDE.progress(t);
        let (emoji, b) = Spring::SLIDE.progress(t - EMOJI_AFTER);
        let (count, c) = Spring::SLIDE.progress(t - COUNT_AFTER);
        (!(a && b && c)).then_some(Pop { pill, emoji, count })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: u64) -> Message {
        Message { id: Id(id), channel_id: Id(1), ..Default::default() }
    }

    #[test]
    fn a_message_makes_room_then_fades_in() {
        let early = arriving(0.05).unwrap();
        assert!(early.room > 0.5 && early.alpha == 0.0, "{early:?}");
        let later = arriving(0.2).unwrap();
        assert!(later.room > 0.99 && later.alpha > 0.5 && later.alpha < 1.0, "{later:?}");
        assert!(arriving(0.55).is_none());
    }

    #[test]
    fn a_deleted_message_fades_then_closes() {
        let early = leaving(0.1).unwrap();
        assert!(early.room == 1.0 && early.alpha < 0.5, "{early:?}");
        let later = leaving(0.28).unwrap();
        assert!(later.room < 0.5 && later.alpha < 0.05, "{later:?}");
        assert!(leaving(0.55).is_none());
    }

    #[test]
    fn only_messages_that_arrive_while_the_chat_is_shown_move() {
        let mut mm = MessageMotion::default();
        let mut list = vec![msg(10), msg(11)];
        mm.note_list(Id(1), &list, true, 1, 0.0);
        // Nothing moves on the first layout, nor on one after a gap.
        assert!(mm.arrival(&list[1], 0.0).is_none());
        list.push(msg(12));
        mm.note_list(Id(1), &list, true, 5, 1.0);
        assert!(mm.arrival(&list[2], 1.0).is_none());
        // The very next pass: it arrives.
        list.push(msg(13));
        mm.note_list(Id(1), &list, true, 6, 2.0);
        assert!(mm.arrival(&list[3], 2.05).is_some());
        assert!(mm.arrival(&list[2], 2.05).is_none());
        // A page of them at once (a reload) just shows.
        list.extend([msg(14), msg(15), msg(16), msg(17)]);
        mm.note_list(Id(1), &list, true, 7, 3.0);
        assert!(list[4..].iter().all(|m| mm.arrival(m, 3.0).is_none()));
        // Another channel's list isn't a continuation of this one.
        mm.note_list(Id(2), &[msg(20)], true, 8, 4.0);
        mm.note_list(Id(2), &[msg(20), msg(21)], true, 9, 4.0);
        assert!(mm.arrival(&msg(21), 4.0).is_some());
    }

    #[test]
    fn your_message_keeps_moving_when_the_gateway_replaces_it() {
        let mut mm = MessageMotion::default();
        let mut pending = msg(100);
        pending.nonce = Some(serde_json::json!("12345"));
        mm.note_list(Id(1), &[msg(10)], true, 1, 0.0);
        mm.note_list(Id(1), &[msg(10), pending.clone()], true, 2, 0.0);
        let mut real = msg(99);
        real.nonce = pending.nonce.clone();
        mm.note_list(Id(1), &[msg(10), real.clone()], true, 3, 0.1);
        let (look, _) = mm.arrival(&real, 0.1).unwrap();
        assert!(look.room > 0.9, "{look:?}");
    }

    #[test]
    fn a_new_reaction_pops_in_but_ones_already_there_dont() {
        let mut mm = MessageMotion::default();
        mm.note_reactions(Id(5), [1].into_iter(), 1, 0.0);
        assert!(mm.pop(Id(5), 1, 0.0).is_none());
        mm.note_reactions(Id(5), [1, 2].into_iter(), 2, 1.0);
        assert!(mm.pop(Id(5), 1, 1.0).is_none());
        let p = mm.pop(Id(5), 2, 1.05).unwrap();
        assert!(p.pill > 0.5 && p.emoji == 0.0 && p.count == 0.0, "{p:?}");
        let p = mm.pop(Id(5), 2, 1.2).unwrap();
        assert!(p.emoji > 0.5 && p.count < p.emoji, "{p:?}");
        // A message that was off screen (not laid out for a while): as it is.
        mm.note_reactions(Id(5), [1, 2, 3].into_iter(), 9, 2.0);
        assert!(mm.pop(Id(5), 3, 2.0).is_none());
    }
}
