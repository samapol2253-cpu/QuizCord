// RustCord's own (MIT OR Apache-2.0). See crates/voice/NOTICE.md.
//! What went wrong with a call's audio, counted lock-free on the media and device threads
//! and written to the log twice a minute while anything is non-zero. A call that "paused
//! and came back" leaves a line saying whether the network lost packets, the media thread
//! woke late (a game using every core) or a device queue overflowed.
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

macro_rules! counters {
    ($($name:ident: $label:literal),* $(,)?) => {
        $(pub(crate) static $name: AtomicU32 = AtomicU32::new(0);)*
        /// Everything counted since the last report, as "label N" pairs; `None` when quiet.
        fn drain() -> Option<String> {
            let mut out = String::new();
            $(
                let value = $name.swap(0, Ordering::Relaxed);
                if value != 0 && $label != "" {
                    if !out.is_empty() { out.push_str(", "); }
                    out.push_str(&format!("{} {}", $label, value));
                }
            )*
            (!out.is_empty()).then_some(out)
        }
    };
}

counters! {
    PACKETS: "",
    // Network: packets that never arrived (concealed by Opus) and reorder-window resets.
    CONCEALED: "packets concealed",
    JITTER_RESETS: "jitter resets",
    JITTER_TRIMMED: "late packets trimmed",
    // Scheduling: the 20 ms media tick woke late and caught up, or stalled outright.
    LATE_TICKS: "late ticks",
    CATCH_UP_TICKS: "catch-up ticks",
    STALLS: "stalls (audio flushed)",
    // Speakers: speech interrupted at the device, latency shed, queue overflow.
    PLAYBACK_GAPS: "playback gaps",
    PLAYBACK_TRIMMED: "playback frames trimmed",
    PLAYBACK_DROPPED: "playback frames dropped",
    // Microphone: frames lost before they could be sent.
    CAPTURE_OVERRUNS: "microphone overruns",
    CAPTURE_DROPPED: "microphone frames dropped",
}
/// The worst lateness of a media tick since the last report, in milliseconds.
pub(crate) static WORST_LATE_MS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn count(counter: &AtomicU32) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Logs the counters every 30 s from the media loop.
pub(crate) struct Reporter {
    next: Instant,
}
impl Default for Reporter {
    fn default() -> Self {
        // A previous call's leftovers are not this call's.
        let _ = drain();
        WORST_LATE_MS.store(0, Ordering::Relaxed);
        Self { next: Instant::now() + Duration::from_secs(30) }
    }
}
impl Reporter {
    pub(crate) fn tick(&mut self, now: Instant) {
        if now < self.next {
            return;
        }
        self.next = now + Duration::from_secs(30);
        let packets = PACKETS.load(Ordering::Relaxed);
        let worst = WORST_LATE_MS.swap(0, Ordering::Relaxed);
        if let Some(summary) = drain() {
            log::warn!("voice health (30 s, {packets} packets received): {summary}; worst tick delay {worst} ms");
        } else {
            PACKETS.store(0, Ordering::Relaxed);
        }
    }
}
impl Drop for Reporter {
    fn drop(&mut self) {
        let packets = PACKETS.load(Ordering::Relaxed);
        let worst = WORST_LATE_MS.swap(0, Ordering::Relaxed);
        if let Some(summary) = drain() {
            log::warn!("voice health (end of call, {packets} packets received): {summary}; worst tick delay {worst} ms");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counters_drain_to_a_summary_once() {
        // Other tests count too (the counters are process-wide): only presence is checked.
        count(&CONCEALED);
        count(&STALLS);
        count(&PACKETS);
        let summary = drain().unwrap();
        assert!(summary.contains("packets concealed ") && summary.contains("stalls (audio flushed) "), "{summary}");
        assert!(!summary.contains("  "));
    }
}
