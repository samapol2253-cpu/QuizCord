//! "Decompression": what a menu, popout, video, stream or call took is handed
//! back shortly after it closes, not when the caches' own clocks run out.
//!
//! The UI thread reports every frame which heavy things are open (a set of
//! [`Surface`] bits). When one closes, RustCord knows the stretch it was open
//! for. A moment later (once the view behind it has been drawn again), the
//! textures, decoded pictures, clips and downloaded files that were used only
//! in that stretch are dropped. What is still on screen was drawn after the
//! close, so it stays. What was there before it opened and wasn't drawn while
//! it was open (a channel visited earlier) keeps its usual time-out.
//!
//! Then the allocator's free memory goes back to the system. If the thing
//! brought a lot into RAM (see [`TRIM_MB`]), or it played something, the
//! idle-memory thread also trims the working set, so Task Manager shows the
//! drop within a couple of seconds (see `diagnostics::idle::stopped`).

use std::time::{Duration, Instant};

/// Heavy things that can be open, one bit each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Surface {
    Settings,
    ServerSettings,
    EmojiPicker,
    GifPicker,
    Profile,
    FullProfile,
    MediaViewer,
    Video,
    EmbedPlayer,
    QuestVideo,
    Discover,
    StorePage,
    Search,
    PinsOrInbox,
    GuildPage,
    StickerPopout,
    SharePicker,
    Reactions,
    Watching,
    GoLive,
    Call,
}

impl Surface {
    const ALL: [Surface; 21] = [
        Surface::Settings,
        Surface::ServerSettings,
        Surface::EmojiPicker,
        Surface::GifPicker,
        Surface::Profile,
        Surface::FullProfile,
        Surface::MediaViewer,
        Surface::Video,
        Surface::EmbedPlayer,
        Surface::QuestVideo,
        Surface::Discover,
        Surface::StorePage,
        Surface::Search,
        Surface::PinsOrInbox,
        Surface::GuildPage,
        Surface::StickerPopout,
        Surface::SharePicker,
        Surface::Reactions,
        Surface::Watching,
        Surface::GoLive,
        Surface::Call,
    ];

    pub const fn bit(self) -> u32 {
        1 << self as u8
    }

    /// Things that play or capture: their threads and buffers are always
    /// worth a trim once they stop, however little the working set moved.
    const PLAYING: u32 = Surface::Video.bit()
        | Surface::EmbedPlayer.bit()
        | Surface::QuestVideo.bit()
        | Surface::SharePicker.bit()
        | Surface::MediaViewer.bit()
        | Surface::GifPicker.bit();

    /// Calls and streams already get a release of their own 3 s after they
    /// end (`diagnostics::idle`, `CallEnd`), once their threads are gone:
    /// for these alone only the pictures are dropped here.
    const CALLS: u32 = Surface::Watching.bit() | Surface::GoLive.bit() | Surface::Call.bit();

    fn name(self) -> &'static str {
        match self {
            Surface::Settings => "settings",
            Surface::ServerSettings => "server settings",
            Surface::EmojiPicker => "emoji picker",
            Surface::GifPicker => "GIF picker",
            Surface::Profile => "profile popout",
            Surface::FullProfile => "profile",
            Surface::MediaViewer => "media viewer",
            Surface::Video => "video",
            Surface::EmbedPlayer => "embed player",
            Surface::QuestVideo => "quest video",
            Surface::Discover => "Discover",
            Surface::StorePage => "store page",
            Surface::Search => "search",
            Surface::PinsOrInbox => "pins / inbox",
            Surface::GuildPage => "server page",
            Surface::StickerPopout => "sticker popout",
            Surface::SharePicker => "screen-share picker",
            Surface::Reactions => "reactions",
            Surface::Watching => "stream view",
            Surface::GoLive => "Go Live",
            Surface::Call => "call",
        }
    }
}

/// How long after a close the drop waits: the view behind it is drawn
/// again by then, so whatever it shows counts as in use.
const DELAY: Duration = Duration::from_millis(1500);
/// Closes in quick succession wait for the last one, but no longer than
/// this after the first.
const MAX_WAIT: Duration = Duration::from_secs(4);
/// A trim follows when the working set grew at least this much (MB) while
/// the thing was open. Less isn't worth the page faults of bringing what is
/// still in use back in.
pub const TRIM_MB: u64 = 8;

/// A drop waiting for [`DELAY`] to pass.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    due: Instant,
    /// When the first of these closed (for [`MAX_WAIT`]).
    first: Instant,
    /// What to drop: each closed thing's stretch, from when it opened until
    /// it closed. (Not one stretch from the first to the last: what was on
    /// screen between them stays.)
    stretches: Vec<(Instant, Instant)>,
    /// The bits that closed.
    closed: u32,
    /// The most the working set grew (MB) while one of them was open.
    grew_mb: u64,
}

/// What to do now (see [`Tracker::frame`]).
#[derive(Debug, PartialEq)]
pub struct Due {
    pub stretches: Vec<(Instant, Instant)>,
    pub closed: u32,
    /// Hand the working set back too (see `diagnostics::idle::stopped`).
    pub trim: bool,
    pub grew_mb: u64,
}

impl Due {
    /// "settings, GIF picker" (for the log).
    pub fn names(&self) -> String {
        Surface::ALL.iter().filter(|s| self.closed & s.bit() != 0).map(|s| s.name()).collect::<Vec<_>>().join(", ")
    }
}

#[derive(Default)]
pub struct Tracker {
    open: u32,
    /// Per bit: when it opened and the working set (MB) then.
    opened: [Option<(Instant, u64)>; 32],
    pending: Option<Pending>,
}

impl Tracker {
    /// Every frame, with what is open now and the working set (MB; only
    /// read when something opened or closed). Returns a drop that is due,
    /// and when the next one will be (for a repaint then).
    pub fn frame(&mut self, now: Instant, open: u32, working_set_mb: impl Fn() -> u64) -> (Option<Due>, Option<Instant>) {
        let (opened, closed) = (open & !self.open, self.open & !open);
        self.open = open;
        if opened | closed != 0 {
            let ws = working_set_mb();
            for bit in 0..32 {
                let b = 1u32 << bit;
                if opened & b != 0 {
                    self.opened[bit] = Some((now, ws));
                }
            }
            let mut stretches = Vec::new();
            let mut grew_mb = 0;
            for bit in 0..32 {
                if closed & (1 << bit) == 0 {
                    continue;
                }
                if let Some((at, then)) = self.opened[bit].take() {
                    stretches.push((at, now));
                    grew_mb = grew_mb.max(ws.saturating_sub(then));
                }
            }
            if !stretches.is_empty() {
                let p = self.pending.get_or_insert_with(|| Pending { due: now, first: now, stretches: Vec::new(), closed: 0, grew_mb: 0 });
                p.due = (now + DELAY).min(p.first + MAX_WAIT);
                p.stretches.extend(stretches);
                p.closed |= closed;
                p.grew_mb = p.grew_mb.max(grew_mb);
            }
        }
        let Some(due) = self.pending.as_ref().map(|p| p.due) else { return (None, None) };
        if now < due {
            return (None, Some(due));
        }
        let p = self.pending.take().expect("pending");
        let others = p.closed & !Surface::CALLS;
        let trim = others != 0 && (others & Surface::PLAYING != 0 || p.grew_mb >= TRIM_MB);
        (Some(Due { stretches: p.stretches, closed: p.closed, trim, grew_mb: p.grew_mb }), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn a_closed_menu_is_dropped_after_the_delay() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let s = Surface::Settings.bit();
        assert_eq!(t.frame(t0, 0, || 100), (None, None));
        assert_eq!(t.frame(at(t0, 10), s, || 100), (None, None), "opening alone drops nothing");
        assert_eq!(t.frame(at(t0, 5000), s, || 130), (None, None));
        let (due, next) = t.frame(at(t0, 6000), 0, || 130);
        assert_eq!((due, next), (None, Some(at(t0, 7500))), "not until the view behind is back");
        assert_eq!(t.frame(at(t0, 7000), 0, || 130).0, None);
        let due = t.frame(at(t0, 7500), 0, || 130).0.expect("due");
        assert_eq!((due.stretches, due.closed), (vec![(at(t0, 10), at(t0, 6000))], s));
        assert!(due.trim, "30 MB grew while it was open");
        assert_eq!(t.frame(at(t0, 9000), 0, || 130), (None, None), "once");
    }

    #[test]
    fn small_menus_only_release_the_heap() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let p = Surface::Profile.bit();
        t.frame(t0, p, || 100);
        t.frame(at(t0, 1000), 0, || 103);
        let due = t.frame(at(t0, 2500), 0, || 103).0.expect("due");
        assert!(!due.trim, "3 MB isn't worth a trim");
        assert_eq!(due.grew_mb, 3);
    }

    #[test]
    fn players_are_always_trimmed_calls_are_left_to_their_own_release() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let (v, c) = (Surface::Video.bit(), Surface::Call.bit());
        t.frame(t0, v | c, || 100);
        t.frame(at(t0, 1000), c, || 100);
        assert!(t.frame(at(t0, 2500), c, || 100).0.expect("due").trim, "a stopped video");
        t.frame(at(t0, 3000), 0, || 300);
        let due = t.frame(at(t0, 4500), 0, || 300).0.expect("due");
        assert!(!due.trim, "the call's own release comes 3 s after it ends");
        assert_eq!(due.stretches, vec![(t0, at(t0, 3000))], "but its pictures go");
    }

    #[test]
    fn closes_in_quick_succession_are_one_drop() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let (g, e) = (Surface::GifPicker.bit(), Surface::EmojiPicker.bit());
        t.frame(t0, g, || 100);
        t.frame(at(t0, 500), 0, || 110);
        t.frame(at(t0, 600), e, || 110);
        t.frame(at(t0, 1200), 0, || 112);
        assert_eq!(t.frame(at(t0, 2000), 0, || 112).0, None, "the second close restarts the wait");
        let due = t.frame(at(t0, 2700), 0, || 112).0.expect("due");
        // (What the chat drew between 500 and 600 ms is not dropped.)
        assert_eq!((due.stretches, due.closed), (vec![(t0, at(t0, 500)), (at(t0, 600), at(t0, 1200))], g | e));
    }

    #[test]
    fn a_run_of_closes_waits_four_seconds_at_most() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let p = Surface::Profile.bit();
        let mut dropped = None;
        for i in 0..6 {
            t.frame(at(t0, i * 1000), p, || 100);
            if let (Some(due), _) = t.frame(at(t0, i * 1000 + 500), 0, || 100) {
                dropped = dropped.or(Some((i, due.stretches.len())));
            }
        }
        // Closed at 0.5, 1.5 ... s, each a second after the last: dropped at
        // 4.5 s (the first close + 4 s), with the five stretches so far.
        assert_eq!(dropped, Some((4, 5)));
    }

    #[test]
    fn reopened_before_the_drop_still_drops_only_the_old_stretch() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let s = Surface::Search.bit();
        t.frame(t0, s, || 100);
        t.frame(at(t0, 1000), 0, || 100);
        t.frame(at(t0, 1200), s, || 100);
        let due = t.frame(at(t0, 2500), s, || 100).0.expect("due");
        // What the reopened search draws now is newer than the stretch: kept.
        assert_eq!(due.stretches, vec![(t0, at(t0, 1000))]);
    }
}
