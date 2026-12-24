//! "@time" in the message box: the times Discord web suggests for the words
//! typed after it, each as a `<t:…>` timestamp. Discord reads them with
//! chrono-node (and moment for a few fixed formats); this reads the same
//! English: "5pm", "tomorrow at 9", "friday", "next friday 3pm", "dec 25",
//! "12/25/2026", "2026-12-25T15:00", "in 2 hours", "3 days ago", "noon"…
//!
//! As on Discord, a time that leaves something open gets the likelier one
//! first: "9am" after nine is also offered for tomorrow, "friday" for this
//! week as well as last, "jan 5" for next year. A time without an hour is
//! put on the nearest quarter hour.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike, Weekday};

/// One line of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// `<t:unix:style>`, with Discord's word for it ("Time only", "Tomorrow"…).
    Stamp { unix: i64, style: char, note: Option<&'static str> },
    Divider,
}

/// What the words said outright (chrono-node's "certain" parts); the rest
/// was filled in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Known {
    weekday: bool,
    day: bool,
    month: bool,
    year: bool,
    hour: bool,
    second: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Parsed {
    /// On the local clock; or UTC, if `utc` (a time given with its zone).
    at: NaiveDateTime,
    known: Known,
    utc: bool,
}

/// A time of day: said outright, or a word like "noon" (an hour implied).
#[derive(Clone, Copy, Debug)]
struct Clock {
    time: NaiveTime,
    hour: bool,
    second: bool,
    /// "midnight" on its own is the coming one.
    midnight: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Period {
    Day,
    Week,
    Year,
}

/// The list for `query` (what follows "@time "), at `now`. Discord's weeks
/// start on Sunday in some languages (`sunday_first`) and Monday in others.
/// Nothing understood: no rows.
pub fn suggestions<Tz: TimeZone>(query: &str, now: DateTime<Tz>, sunday_first: bool) -> Vec<Row> {
    let words = query.to_lowercase().replace(',', " , ");
    let tokens: Vec<&str> = words.split_whitespace().collect();
    let zone = now.timezone();
    let to_zone = |at: NaiveDateTime| zone.from_local_datetime(&at).earliest();
    let (at, known) = if tokens.is_empty() {
        // Nothing typed yet: this very second.
        (now.clone(), Known { weekday: false, day: true, month: true, year: true, hour: true, second: true })
    } else {
        let Some(p) = parse(&tokens, now.naive_local()) else { return Vec::new() };
        let at = if p.utc { Some(zone.from_utc_datetime(&p.at)) } else { to_zone(p.at) };
        let Some(mut at) = at else { return Vec::new() };
        if !p.known.hour {
            let quarter = 900_000.0;
            let ms = ((at.timestamp_millis() as f64 / quarter).round() * quarter) as i64;
            match zone.timestamp_millis_opt(ms).single() {
                Some(t) => at = t,
                None => return Vec::new(),
            }
        }
        (at, p.known)
    };
    let unix = at.timestamp();
    let style = if known.second { 'S' } else { 's' };
    let mut rows = Vec::new();
    let date_said = known.day || known.month || known.year;
    // What's left open says which neighbour is offered too.
    let period = if date_said || known.weekday {
        if known.weekday && !date_said {
            Some((Period::Week, ["Last week", "This week", "Next week"]))
        } else if !known.year {
            Some((Period::Year, ["Last year", "This year", "Next year"]))
        } else {
            None
        }
    } else {
        rows.push(Row::Stamp { unix, style: if known.second { 'T' } else { 't' }, note: Some("Time only") });
        rows.push(Row::Divider);
        Some((Period::Day, ["Yesterday", "Today", "Tomorrow"]))
    };
    let mut note = None;
    let mut adjusted = None;
    if let Some((period, [previous, current, next])) = period {
        let (here, now_here) = (at.naive_local(), now.naive_local());
        let before = step(now_here, period, -1);
        if same(here, now_here, period, sunday_first) {
            note = Some(current);
            if at <= now {
                adjusted = Some(next);
            }
        } else if before.is_some_and(|b| same(here, b, period, sunday_first)) {
            note = Some(previous);
            adjusted = Some(current);
        }
        if let Some(word) = adjusted {
            if let Some(later) = step(here, period, 1).and_then(to_zone) {
                let unix = later.timestamp();
                rows.push(Row::Stamp { unix, style, note: Some(word) });
                rows.extend(['f', 'F', 'R'].map(|style| Row::Stamp { unix, style, note: None }));
                rows.push(Row::Divider);
            }
        }
    }
    rows.push(Row::Stamp { unix, style, note });
    rows.extend(['f', 'F', 'R'].map(|style| Row::Stamp { unix, style, note: None }));
    rows
}

/// Are `a` and `b` in the same day, week or year?
fn same(a: NaiveDateTime, b: NaiveDateTime, period: Period, sunday_first: bool) -> bool {
    let week_start = |d: NaiveDate| {
        let back = if sunday_first { d.weekday().num_days_from_sunday() } else { d.weekday().num_days_from_monday() };
        d - Duration::days(back as i64)
    };
    match period {
        Period::Day => a.date() == b.date(),
        Period::Week => week_start(a.date()) == week_start(b.date()),
        Period::Year => a.year() == b.year(),
    }
}

/// `at` a day, week or year on (`by` = 1) or back (−1), at the same clock time.
fn step(at: NaiveDateTime, period: Period, by: i32) -> Option<NaiveDateTime> {
    match period {
        Period::Day => at.checked_add_signed(Duration::days(by as i64)),
        Period::Week => at.checked_add_signed(Duration::weeks(by as i64)),
        // (29 February a year on is the 28th.)
        Period::Year => {
            let date = at.date();
            let year = date.year() + by;
            let day = NaiveDate::from_ymd_opt(year, date.month(), date.day()).or_else(|| NaiveDate::from_ymd_opt(year, date.month(), date.day() - 1))?;
            Some(day.and_time(at.time()))
        }
    }
}

/// The whole of `t` as one time, or nothing.
fn parse(t: &[&str], now: NaiveDateTime) -> Option<Parsed> {
    if t == ["now"] {
        return Some(Parsed { at: now, known: Known { weekday: false, day: true, month: true, year: true, hour: true, second: true }, utc: false });
    }
    if let Some(p) = relative(t, now).or_else(|| date(t, now)) {
        return Some(p);
    }
    if let Some(c) = clock(t) {
        // A time alone is today's (and "midnight" the coming one).
        let day = if c.midnight && now.hour() > 2 { now.date().succ_opt()? } else { now.date() };
        return Some(Parsed { at: day.and_time(c.time), known: Known { hour: c.hour, second: c.second, ..Known::default() }, utc: false });
    }
    // A date and a time, either way round ("tomorrow at 5pm", "5pm friday").
    for split in 1..t.len() {
        let (a, b) = t.split_at(split);
        let a = a.strip_suffix(&[","]).unwrap_or(a);
        let b = b.strip_prefix(&[","]).unwrap_or(b);
        if a.is_empty() || b.is_empty() {
            continue;
        }
        let pair = relative(a, now).or_else(|| date(a, now)).zip(clock(b)).or_else(|| relative(b, now).or_else(|| date(b, now)).zip(clock(a)));
        if let Some((day, c)) = pair.filter(|(day, _)| !day.known.hour) {
            return Some(Parsed { at: day.at.date().and_time(c.time), known: Known { hour: c.hour, second: c.second, ..day.known }, utc: false });
        }
    }
    None
}

fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "sunday" | "sun" => Weekday::Sun,
        "monday" | "mon" => Weekday::Mon,
        "tuesday" | "tue" | "tues" => Weekday::Tue,
        "wednesday" | "wed" => Weekday::Wed,
        "thursday" | "thu" | "thur" | "thurs" => Weekday::Thu,
        "friday" | "fri" => Weekday::Fri,
        "saturday" | "sat" => Weekday::Sat,
        _ => return None,
    })
}

fn month(word: &str) -> Option<u32> {
    let word = word.strip_suffix('.').unwrap_or(word);
    Some(match word {
        "january" | "jan" => 1,
        "february" | "feb" => 2,
        "march" | "mar" => 3,
        "april" | "apr" => 4,
        "may" => 5,
        "june" | "jun" => 6,
        "july" | "jul" => 7,
        "august" | "aug" => 8,
        "september" | "sep" | "sept" => 9,
        "october" | "oct" => 10,
        "november" | "nov" => 11,
        "december" | "dec" => 12,
        _ => return None,
    })
}

/// "25", "25th", "1st"…
fn day_of_month(word: &str) -> Option<u32> {
    let digits = ["st", "nd", "rd", "th"].iter().find_map(|s| word.strip_suffix(s)).unwrap_or(word);
    let day: u32 = digits.parse().ok().filter(|_| digits.len() <= 2)?;
    (1..=31).contains(&day).then_some(day)
}

fn year(word: &str) -> Option<i32> {
    (word.len() == 4).then(|| word.parse().ok()).flatten()
}

/// "26" → 2026, "97" → 1997 (chrono-node's reading of a two-digit year).
fn short_year(y: i32) -> i32 {
    match y {
        0..=50 => 2000 + y,
        51..=99 => 1900 + y,
        _ => y,
    }
}

/// A date without a year: the year that puts it nearest `now`.
fn nearest_year(now: NaiveDateTime, month: u32, day: u32, time: NaiveTime) -> Option<NaiveDate> {
    [now.year(), now.year() - 1, now.year() + 1]
        .into_iter()
        .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
        .min_by_key(|d| (d.and_time(time) - now).num_seconds().abs())
}

/// A day: "today", "tonight", "friday", "next friday", "dec 25", "25 dec
/// 2027", "12/25", "2026-12-25"… (its clock time filled in as Discord does).
fn date(t: &[&str], now: NaiveDateTime) -> Option<Parsed> {
    let t = t.strip_prefix(&["on"]).unwrap_or(t);
    let noon = NaiveTime::from_hms_opt(12, 0, 0)?;
    let said = Known { day: true, month: true, year: true, ..Known::default() };
    let casual = |days: i64| Some(Parsed { at: now.checked_add_signed(Duration::days(days))?, known: said, utc: false });
    match t {
        ["today"] => return casual(0),
        ["tomorrow" | "tmr" | "tmrw"] => return casual(1),
        ["yesterday"] => return casual(-1),
        ["tonight"] => return Some(Parsed { at: now.date().and_hms_opt(22, 0, 0)?, known: said, utc: false }),
        _ => {}
    }
    // A weekday, maybe "this" / "next" / "last" one ("friday next week" too).
    let (modifier, rest) = match t {
        [m @ ("this" | "next" | "last" | "past" | "previous"), rest @ ..] => (Some(*m), rest),
        _ => (None, t),
    };
    let (rest, modifier) = match rest {
        [wd, ",", m @ ("this" | "next" | "last" | "past"), "week"] | [wd, m @ ("this" | "next" | "last" | "past"), "week"] if modifier.is_none() => (std::slice::from_ref(wd), Some(*m)),
        _ => (rest.strip_suffix(&[","]).unwrap_or(rest), modifier),
    };
    if let [word] = rest {
        if let Some(wd) = weekday(word) {
            let today = now.weekday().num_days_from_sunday() as i64;
            let target = wd.num_days_from_sunday() as i64;
            let forward = (target - today).rem_euclid(7);
            let backward = forward - 7;
            let days = match modifier {
                Some("this") => forward,
                Some("last" | "past" | "previous") => backward,
                // chrono-node: next week's one, unless that day already
                // went by this week (from Sunday or Saturday, counted on).
                Some(_) => match today {
                    0 => if target == 0 { 7 } else { target },
                    6 => match target { 6 => 7, 0 => 8, _ => 1 + target },
                    _ if target < today && target != 0 => forward,
                    _ => forward + 7,
                },
                None => if forward < -backward { forward } else { backward },
            };
            let at = (now.date() + Duration::days(days)).and_time(noon);
            let known = if modifier.is_some() { Known { weekday: true, ..said } } else { Known { weekday: true, ..Known::default() } };
            return Some(Parsed { at, known, utc: false });
        }
    }
    if modifier.is_some() {
        return None;
    }
    // A leading weekday is allowed before a written date ("friday, dec 25").
    let (weekday_said, t) = match t {
        [w, ",", rest @ ..] | [w, rest @ ..] if weekday(w).is_some() && !rest.is_empty() => (true, rest),
        _ => (false, t),
    };
    let named = |m: u32, d: Option<u32>, y: Option<i32>| -> Option<Parsed> {
        let date = match (d, y) {
            (Some(d), Some(y)) => NaiveDate::from_ymd_opt(y, m, d)?,
            (Some(d), None) => nearest_year(now, m, d, noon)?,
            (None, Some(y)) => NaiveDate::from_ymd_opt(y, m, 1)?,
            (None, None) => nearest_year(now, m, 1, noon)?,
        };
        Some(Parsed { at: date.and_time(noon), known: Known { weekday: weekday_said, day: d.is_some(), month: true, year: y.is_some(), ..Known::default() }, utc: false })
    };
    let words: Vec<&str> = t.iter().copied().filter(|w| *w != ",").collect();
    match words.as_slice() {
        [m, d] if month(m).is_some() && day_of_month(d).is_some() => return named(month(m)?, day_of_month(d), None),
        [m, d, y] if month(m).is_some() && day_of_month(d).is_some() && year(y).is_some() => return named(month(m)?, day_of_month(d), year(y)),
        [d, m] if day_of_month(d).is_some() && month(m).is_some() => return named(month(m)?, day_of_month(d), None),
        [d, m, y] if day_of_month(d).is_some() && month(m).is_some() && year(y).is_some() => return named(month(m)?, day_of_month(d), year(y)),
        [d, "of", m] if day_of_month(d).is_some() && month(m).is_some() => return named(month(m)?, day_of_month(d), None),
        [d, "of", m, y] if day_of_month(d).is_some() && month(m).is_some() && year(y).is_some() => return named(month(m)?, day_of_month(d), year(y)),
        [m, y] if month(m).is_some() && year(y).is_some() => return named(month(m)?, None, year(y)),
        // A month on its own, spelt out ("may" alone is too often a word).
        [m] if m.len() > 3 && month(m).is_some() && !weekday_said => return named(month(m)?, None, None),
        _ => {}
    }
    if weekday_said {
        return None;
    }
    let [word] = t else { return None };
    numeric(word, now, noon)
}

/// "12/25", "12/25/26", "12-25-2026", "2026/12/25", "2026-12-25",
/// "2026-12-25t15:00:30z", "20261225".
fn numeric(word: &str, now: NaiveDateTime, noon: NaiveTime) -> Option<Parsed> {
    let said = Known { day: true, month: true, year: true, ..Known::default() };
    // moment's "YYYYMMDD": midnight, as is.
    if word.len() == 8 && word.bytes().all(|b| b.is_ascii_digit()) {
        let date = NaiveDate::parse_from_str(word, "%Y%m%d").ok()?;
        return Some(Parsed { at: date.and_hms_opt(0, 0, 0)?, known: Known { hour: true, ..said }, utc: false });
    }
    // ISO 8601, a clock time after a "T" (and a zone) if there is one.
    if let Some((day, rest)) = word.split_once('t').filter(|(d, _)| d.len() == 10 && d.as_bytes()[4] == b'-') {
        let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
        let (clock, zone) = match rest.find(['z', '+', '-']) {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        let parts: Vec<&str> = clock.split(':').collect();
        let num = |s: &str| -> Option<u32> { (s.len() <= 2 && !s.is_empty()).then(|| s.parse().ok()).flatten() };
        let (h, m, s) = match parts.as_slice() {
            [h, m] => (num(h)?, num(m)?, None),
            [h, m, s] => (num(h)?, num(m)?, Some(num(s.split('.').next()?)?)),
            _ => return None,
        };
        let mut at = date.and_hms_opt(h, m, s.unwrap_or(0))?;
        if !zone.is_empty() {
            // From that zone into the local one.
            let offset_minutes = match zone {
                "z" => 0,
                z => {
                    let sign = if z.starts_with('-') { -1 } else { 1 };
                    let digits: String = z[1..].chars().filter(char::is_ascii_digit).collect();
                    let (hh, mm) = match digits.len() {
                        2 => (digits.parse::<i64>().ok()?, 0),
                        4 => (digits[..2].parse::<i64>().ok()?, digits[2..].parse::<i64>().ok()?),
                        _ => return None,
                    };
                    sign * (hh * 60 + mm)
                }
            };
            at = at.checked_sub_signed(Duration::minutes(offset_minutes))?;
        }
        return Some(Parsed { at, known: Known { hour: true, second: s.is_some(), ..said }, utc: !zone.is_empty() });
    }
    let parts: Vec<&str> = word.split(['/', '-', '.']).collect();
    let num = |s: &str| -> Option<i32> { (!s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten() };
    let (y, m, d) = match parts.as_slice() {
        // Year first.
        [y, m, d] if y.len() == 4 => (Some(num(y)?), num(m)?, num(d)?),
        // Month first, as Americans write it (a "month" over 12 is the day).
        [m, d] if m.len() <= 2 && d.len() <= 2 => (None, num(m)?, num(d)?),
        [m, d, y] if m.len() <= 2 && d.len() <= 2 && (y.len() == 2 || y.len() == 4) => (Some(short_year(num(y)?)), num(m)?, num(d)?),
        _ => return None,
    };
    let (m, d) = if m > 12 && (1..=12).contains(&d) && m <= 31 { (d, m) } else { (m, d) };
    let (m, d) = (u32::try_from(m).ok()?, u32::try_from(d).ok()?);
    let date = match y {
        Some(y) => NaiveDate::from_ymd_opt(y, m, d)?,
        None => nearest_year(now, m, d, noon)?,
    };
    Some(Parsed { at: date.and_time(noon), known: Known { year: y.is_some(), ..said }, utc: false })
}

/// "2", "a", "an", "one"…"twelve", "a few", "half an"… and the words used.
fn amount(t: &[&str]) -> Option<(f64, usize)> {
    let word = |w: &str| -> Option<f64> {
        Some(match w {
            "a" | "an" | "one" => 1.0,
            "two" => 2.0,
            "three" | "few" => 3.0,
            "four" => 4.0,
            "five" => 5.0,
            "six" => 6.0,
            "seven" | "several" => 7.0,
            "eight" => 8.0,
            "nine" => 9.0,
            "ten" => 10.0,
            "eleven" => 11.0,
            "twelve" => 12.0,
            "half" => 0.5,
            w => w.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0 && !w.starts_with('+'))?,
        })
    };
    match t {
        ["a", "few", ..] => Some((3.0, 2)),
        ["a", "couple", "of", ..] => Some((2.0, 3)),
        ["couple", "of", ..] => Some((2.0, 2)),
        ["half", "an" | "a", ..] => Some((0.5, 2)),
        [w, ..] => word(w).map(|n| (n, 1)),
        [] => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

fn unit(word: &str) -> Option<Unit> {
    Some(match word {
        "s" | "sec" | "secs" | "second" | "seconds" => Unit::Second,
        "m" | "min" | "mins" | "minute" | "minutes" => Unit::Minute,
        "h" | "hr" | "hrs" | "hour" | "hours" => Unit::Hour,
        "d" | "day" | "days" => Unit::Day,
        "w" | "wk" | "wks" | "week" | "weeks" => Unit::Week,
        "mo" | "mos" | "month" | "months" => Unit::Month,
        "y" | "yr" | "yrs" | "year" | "years" => Unit::Year,
        _ => return None,
    })
}

/// "2 hours 30 minutes", "a day and 3 hours", "5min": the amounts by unit.
fn amounts(t: &[&str]) -> Option<Vec<(f64, Unit)>> {
    let mut out = Vec::new();
    let mut rest = t;
    while !rest.is_empty() {
        if !out.is_empty() {
            rest = rest.strip_prefix(&["and"]).or_else(|| rest.strip_prefix(&[","])).unwrap_or(rest);
        }
        // "5min": the number and the unit in one word.
        let split = rest.first().and_then(|w| {
            let i = w.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
            (i > 0).then(|| (w[..i].parse::<f64>().ok(), unit(&w[i..])))
        });
        if let Some((Some(n), Some(u))) = split {
            out.push((n, u));
            rest = &rest[1..];
            continue;
        }
        let (n, used) = amount(rest)?;
        let u = unit(rest.get(used)?)?;
        out.push((n, u));
        rest = &rest[used + 1..];
    }
    (!out.is_empty()).then_some(out)
}

/// "in 3 days", "2 hours ago", "a week from now", "next month"…
fn relative(t: &[&str], now: NaiveDateTime) -> Option<Parsed> {
    let (amounts, sign) = match t {
        ["in", rest @ ..] | ["within", rest @ ..] => (amounts(rest)?, 1.0),
        [rest @ .., "ago" | "before" | "earlier"] => (amounts(rest)?, -1.0),
        [rest @ .., "from", "now"] | [rest @ .., "later"] | [rest @ .., "after"] => (amounts(rest)?, 1.0),
        [m @ ("this" | "next" | "last" | "past"), u @ ("week" | "month" | "year")] => {
            let by = match *m {
                "this" => 0.0,
                "next" => 1.0,
                _ => -1.0,
            };
            (vec![(by, unit(u)?)], 1.0)
        }
        _ => return None,
    };
    let mut at = now;
    for (n, u) in &amounts {
        let n = n * sign;
        let seconds = |per: f64| at.checked_add_signed(Duration::milliseconds((n * per * 1000.0).round() as i64));
        at = match u {
            Unit::Second => seconds(1.0)?,
            Unit::Minute => seconds(60.0)?,
            Unit::Hour => seconds(3600.0)?,
            Unit::Day => seconds(86_400.0)?,
            Unit::Week => seconds(604_800.0)?,
            Unit::Month | Unit::Year => {
                let months = n * if *u == Unit::Year { 12.0 } else { 1.0 };
                if months.fract() != 0.0 {
                    return None;
                }
                let months = months as i32;
                let shifted = if months >= 0 { at.checked_add_months(chrono::Months::new(months as u32)) } else { at.checked_sub_months(chrono::Months::new(months.unsigned_abs())) };
                shifted?
            }
        };
    }
    let has = |w: &[Unit]| amounts.iter().any(|(_, u)| w.contains(u));
    let known = if has(&[Unit::Second, Unit::Minute, Unit::Hour]) {
        Known { weekday: false, day: true, month: true, year: true, hour: true, second: true }
    } else if has(&[Unit::Day, Unit::Week]) {
        Known { day: true, month: true, year: true, ..Known::default() }
    } else if has(&[Unit::Month]) {
        Known { month: true, year: true, ..Known::default() }
    } else {
        Known { year: true, ..Known::default() }
    };
    Some(Parsed { at, known, utc: false })
}

/// A time of day: "5pm", "5 pm", "5:30", "17:00:15", "at 9", "9 o'clock",
/// "noon", "midnight", "this evening"…
fn clock(t: &[&str]) -> Option<Clock> {
    let (at_word, t) = match t {
        ["at" | "@", rest @ ..] => (true, rest),
        _ => (false, t),
    };
    let casual = |h: u32, midnight: bool| Some(Clock { time: NaiveTime::from_hms_opt(h, 0, 0)?, hour: false, second: false, midnight });
    let words = t.strip_prefix(&["this"]).unwrap_or(t);
    match words {
        ["noon" | "midday"] => return casual(12, false),
        ["midnight"] => return casual(0, true),
        ["morning"] => return casual(6, false),
        ["afternoon"] => return casual(15, false),
        ["evening"] => return casual(20, false),
        ["night"] => return casual(22, false),
        _ => {}
    }
    let (word, meridiem) = match t {
        [w] => split_meridiem(w)?,
        [w, "o'clock"] => (*w, None),
        // (The number mustn't carry one too: "5pm pm".)
        [w, m] if !w.contains(|c: char| c.is_ascii_alphabetic()) => (*w, Some(meridiem_word(m)?)),
        _ => return None,
    };
    let parts: Vec<&str> = word.split([':', '.']).collect();
    let num = |s: &str| -> Option<u32> { (!s.is_empty() && s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten() };
    let (h, m, s) = match parts.as_slice() {
        [h] => (num(h)?, 0, None),
        [h, m] if m.len() == 2 => (num(h)?, num(m)?, None),
        [h, m, s] if m.len() == 2 && s.len() == 2 => (num(h)?, num(m)?, Some(num(s)?)),
        _ => return None,
    };
    // A bare number is a time only after "at" ("at 5") or with "o'clock".
    if parts.len() == 1 && meridiem.is_none() && !at_word && t.len() == 1 {
        return None;
    }
    let h = match meridiem {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            match (pm, h) {
                (false, 12) => 0,
                (true, 12) => 12,
                (true, h) => h + 12,
                (false, h) => h,
            }
        }
        None => h,
    };
    Some(Clock { time: NaiveTime::from_hms_opt(h, m, s.unwrap_or(0))?, hour: true, second: s.is_some(), midnight: false })
}

/// "am", "a.m.", "a" → false; "pm", "p.m.", "p" → true.
fn meridiem_word(w: &str) -> Option<bool> {
    match w {
        "am" | "a.m." | "a.m" | "a" => Some(false),
        "pm" | "p.m." | "p.m" | "p" => Some(true),
        _ => None,
    }
}

/// "5pm" → ("5", Some(true)); "17:00" → ("17:00", None).
fn split_meridiem(w: &str) -> Option<(&str, Option<bool>)> {
    let i = w.find(|c: char| c.is_ascii_alphabetic());
    match i {
        None => Some((w, None)),
        Some(0) => None,
        Some(i) => Some((&w[..i], Some(meridiem_word(&w[i..])?))),
    }
}

#[cfg(test)]
mod tests {
    use super::{suggestions, Row};
    use chrono::{TimeZone, Utc};

    /// Monday 14 December 2026, 11:41:48 (UTC here, as on the reference run).
    fn now() -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 14, 11, 41, 48).unwrap()
    }

    fn unix(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap().timestamp()
    }

    /// The first stamp of each group with its note, as Discord lists them.
    fn heads(query: &str) -> Vec<(i64, char, Option<&'static str>)> {
        suggestions(query, now(), true)
            .into_iter()
            .filter_map(|r| match r {
                Row::Stamp { unix, style, note } if !matches!(style, 'f' | 'F' | 'R') => Some((unix, style, note)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn nothing_typed_is_this_second() {
        assert_eq!(heads(""), vec![(now().timestamp(), 'S', None)]);
        assert_eq!(suggestions("", now(), true).len(), 4);
    }

    #[test]
    fn a_time_alone_is_today_and_tomorrow_once_it_went_by() {
        // Checked against Discord web on the same Monday morning.
        assert_eq!(heads("5pm"), vec![(unix(2026, 12, 14, 17, 0, 0), 't', Some("Time only")), (unix(2026, 12, 14, 17, 0, 0), 's', Some("Today"))]);
        assert_eq!(
            heads("9am"),
            vec![(unix(2026, 12, 14, 9, 0, 0), 't', Some("Time only")), (unix(2026, 12, 15, 9, 0, 0), 's', Some("Tomorrow")), (unix(2026, 12, 14, 9, 0, 0), 's', Some("Today"))]
        );
        assert_eq!(heads("noon")[1], (unix(2026, 12, 14, 12, 0, 0), 's', Some("Today")));
        // The coming midnight, neither today nor yesterday.
        assert_eq!(heads("midnight"), vec![(unix(2026, 12, 15, 0, 0, 0), 't', Some("Time only")), (unix(2026, 12, 15, 0, 0, 0), 's', None)]);
        assert_eq!(heads("17:30:15")[0], (unix(2026, 12, 14, 17, 30, 15), 'T', Some("Time only")));
    }

    #[test]
    fn days_without_an_hour_keep_the_time_on_a_quarter_hour() {
        assert_eq!(heads("tomorrow"), vec![(unix(2026, 12, 15, 11, 45, 0), 's', None)]);
        assert_eq!(heads("in 3 days"), vec![(unix(2026, 12, 17, 11, 45, 0), 's', None)]);
        assert_eq!(heads("tonight"), vec![(unix(2026, 12, 14, 22, 0, 0), 's', None)]);
        // Hours keep the seconds.
        assert_eq!(heads("in 2 hours"), vec![(unix(2026, 12, 14, 13, 41, 48), 'S', None)]);
        assert_eq!(heads("2 hours 30 min ago"), vec![(unix(2026, 12, 14, 9, 11, 48), 'S', None)]);
    }

    #[test]
    fn weekdays_are_the_nearest_one_or_the_one_named() {
        // Sunday-first weeks, as Discord's English: last Friday, and this one.
        assert_eq!(heads("friday"), vec![(unix(2026, 12, 18, 12, 0, 0), 's', Some("This week")), (unix(2026, 12, 11, 12, 0, 0), 's', Some("Last week"))]);
        assert_eq!(heads("next friday 3pm"), vec![(unix(2026, 12, 25, 15, 0, 0), 's', None)]);
        assert_eq!(heads("this friday at 3:30 pm"), vec![(unix(2026, 12, 18, 15, 30, 0), 's', None)]);
    }

    #[test]
    fn dates_are_read_as_discord_reads_them() {
        assert_eq!(heads("dec 25"), vec![(unix(2026, 12, 25, 12, 0, 0), 's', Some("This year"))]);
        assert_eq!(heads("tomorrow 5pm"), vec![(unix(2026, 12, 15, 17, 0, 0), 's', None)]);
        assert_eq!(heads("25th of december 2027"), vec![(unix(2027, 12, 25, 12, 0, 0), 's', None)]);
        // The nearer January is next year's: not this year nor last.
        assert_eq!(heads("jan 5"), vec![(unix(2027, 1, 5, 12, 0, 0), 's', None)]);
        assert_eq!(heads("12/25/2026 9am"), vec![(unix(2026, 12, 25, 9, 0, 0), 's', None)]);
        assert_eq!(heads("2026-12-25t15:00:30z"), vec![(unix(2026, 12, 25, 15, 0, 30), 'S', None)]);
    }

    #[test]
    fn words_it_doesnt_know_give_nothing() {
        assert!(suggestions("blah", now(), true).is_empty());
        assert!(suggestions("5", now(), true).is_empty());
        assert!(suggestions("13pm", now(), true).is_empty());
        assert!(suggestions("feb 30", now(), true).is_empty());
    }
}
