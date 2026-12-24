//! Port of Vencord's SendTimestamps: turns a `` `HH:MM` `` in an outgoing
//! message into a Discord timestamp for today, or tomorrow if that time has
//! already passed.
//!
//! Vencord also adds a chat-bar button with a date picker; RustCord has no
//! chat-bar button API yet, so only the text shortcut is ported.

use crate::{Cx, Plugin, PluginMeta, SettingDef};
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeZone};
use discord::model::OutgoingMessage;
use regex::Regex;
use std::sync::OnceLock;

pub struct SendTimestamps;

/// `` `HH:MM` `` with an optional AM/PM, like Vencord's matcher.
fn matcher() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)`[0-9]{1,2}:[0-9]{2} ?(?:AM|PM)?`").unwrap())
}

/// The local instant for `date` at `time`, if the timezone has one.
fn local_at(date: NaiveDate, time: NaiveTime) -> Option<DateTime<Local>> {
    Local.from_local_datetime(&date.and_time(time)).earliest()
}

/// Parse one match (including its backticks). `None` leaves the text alone.
fn parse_time_at(text: &str, now: DateTime<Local>) -> Option<String> {
    let inner = text.strip_prefix('`')?.strip_suffix('`')?.trim();
    let (clock, meridiem) = match inner.len().checked_sub(2) {
        Some(cut) => match inner.get(cut..).unwrap_or("").to_ascii_uppercase().as_str() {
            "AM" => (inner[..cut].trim_end(), Some(false)),
            "PM" => (inner[..cut].trim_end(), Some(true)),
            _ => (inner, None),
        },
        None => (inner, None),
    };

    let (hours, minutes) = clock.split_once(':')?;
    let hour: u32 = hours.parse().ok()?;
    let minute: u32 = minutes.parse().ok()?;
    if minute > 59 {
        return None;
    }
    let (hour, tomorrow) = match meridiem {
        Some(pm) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            let hour = match (pm, hour) {
                (true, 12) => 12,
                (true, h) => h + 12,
                (false, 12) => 0,
                (false, h) => h,
            };
            (hour, false)
        }
        // `24:00` is tomorrow's midnight, like Vencord's examples.
        None => match (hour, minute) {
            (24, 0) => (0, true),
            (0..=23, _) => (hour, false),
            _ => return None,
        },
    };

    let time = NaiveTime::from_hms_opt(hour, minute, 0)?;
    let mut date = if tomorrow { now.date_naive().succ_opt()? } else { now.date_naive() };
    let mut stamp = local_at(date, time)?;
    // Vencord rolls over to tomorrow once today's time has passed.
    if stamp < now {
        date = date.succ_opt()?;
        stamp = local_at(date, time)?;
    }
    Some(format!("<t:{}:t>", stamp.timestamp()))
}

fn replace_timestamps(content: &str, now: DateTime<Local>) -> String {
    matcher()
        .replace_all(content, |caps: &regex::Captures| {
            parse_time_at(&caps[0], now).unwrap_or_else(|| caps[0].to_string())
        })
        .into_owned()
}

impl Plugin for SendTimestamps {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "SendTimestamps",
            name: "SendTimestamps",
            description: "Turns a time like 18:30 in your message into a live Discord timestamp.",
            authors: &["RustCord", "krppd"],
            vencord_equivalent: Some("SendTimestamps"),
            default_enabled: false,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::bool(
            "replaceMessageContents",
            "Replace timestamps in message contents",
            "Write a time between backticks, like `18:30` or `6:30 PM`, and it becomes a timestamp for today (or tomorrow if the time has passed).",
            true,
        )]
    }

    fn before_send(&mut self, cx: &Cx, msg: &mut OutgoingMessage) -> bool {
        if cx.settings.bool("replaceMessageContents") {
            msg.content = replace_timestamps(&msg.content, Local::now());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, Rencord, SettingValue};

    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    fn stamp(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> String {
        format!("<t:{}:t>", at(y, mo, d, h, mi).timestamp())
    }

    fn settings(replace: bool) -> PluginSettings {
        let mut s = PluginSettings::new(SendTimestamps.settings(), Default::default());
        s.set("replaceMessageContents", SettingValue::Bool(replace));
        s
    }

    fn out(content: &str) -> OutgoingMessage {
        OutgoingMessage { channel_id: discord::model::Id(1), content: content.into(), ..Default::default() }
    }

    #[test]
    fn metadata_matches_spec() {
        let meta = SendTimestamps.meta();
        assert_eq!(meta.id, "SendTimestamps");
        assert_eq!(meta.name, "SendTimestamps");
        assert_eq!(meta.vencord_equivalent, Some("SendTimestamps"));
        assert!(!meta.default_enabled);
    }

    #[test]
    fn converts_a_time_later_today() {
        let now = at(2026, 7, 15, 10, 0);
        assert_eq!(parse_time_at("`12:00`", now), Some(stamp(2026, 7, 15, 12, 0)));
        assert_eq!(parse_time_at("`3:51 PM`", now), Some(stamp(2026, 7, 15, 15, 51)));
    }

    #[test]
    fn rolls_over_to_tomorrow_once_the_time_has_passed() {
        let now = at(2026, 7, 15, 20, 0);
        assert_eq!(parse_time_at("`3:51`", now), Some(stamp(2026, 7, 16, 3, 51)));
        assert_eq!(parse_time_at("`12:00 AM`", now), Some(stamp(2026, 7, 16, 0, 0)));
    }

    #[test]
    fn handles_noon_and_midnight() {
        let now = at(2026, 7, 15, 0, 1);
        assert_eq!(parse_time_at("`12:00 PM`", now), Some(stamp(2026, 7, 15, 12, 0)));
        assert_eq!(parse_time_at("`12:00 AM`", now), Some(stamp(2026, 7, 16, 0, 0)));

        let day = at(2026, 7, 15, 10, 0);
        assert_eq!(parse_time_at("`24:00`", day), Some(stamp(2026, 7, 16, 0, 0)));
    }

    #[test]
    fn leaves_invalid_times_and_plain_text_alone() {
        let now = at(2026, 7, 15, 10, 0);
        for text in ["`0:13PM`", "`24:01`", "`25:00`", "`99:99`", "`12:60`", "12:00", "`nope`"] {
            assert_eq!(parse_time_at(text, now), None, "{text}");
        }
    }

    #[test]
    fn replaces_several_timestamps_in_one_message() {
        let now = at(2026, 7, 15, 10, 0);
        let content = "meet at `12:00` or `9:30 PM`, not at `25:00`";
        assert_eq!(
            replace_timestamps(content, now),
            format!(
                "meet at {} or {}, not at `25:00`",
                stamp(2026, 7, 15, 12, 0),
                stamp(2026, 7, 15, 21, 30)
            )
        );
    }

    #[test]
    fn before_send_respects_the_setting() {
        let on = settings(true);
        let cx_on = Cx { me: None, settings: &on };
        let mut m = out("`12:00`");
        assert!(SendTimestamps.before_send(&cx_on, &mut m));
        assert!(m.content.starts_with("<t:"));

        let off = settings(false);
        let cx_off = Cx { me: None, settings: &off };
        let mut m2 = out("`12:00`");
        assert!(SendTimestamps.before_send(&cx_off, &mut m2));
        assert_eq!(m2.content, "`12:00`");
    }

    #[test]
    fn works_through_rencord_manager() {
        let mut r = Rencord::load(None);
        let idx = r
            .entries()
            .iter()
            .position(|e| e.meta.id == "SendTimestamps")
            .expect("SendTimestamps registered");
        assert!(!r.entries()[idx].enabled);

        let mut m = out("`12:00`");
        assert!(r.before_send(&mut m));
        assert_eq!(m.content, "`12:00`");

        r.set_enabled(idx, true);
        assert!(r.before_send(&mut m));
        assert!(m.content.starts_with("<t:"));
    }
}
