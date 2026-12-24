//! Dates and times written the way Discord web writes them in each of its 32
//! languages: "December 5, 2026", "5 décembre 2026", "2026年12月5日",
//! "Yesterday at 5:51 PM", "gestern um 17:51 Uhr"…
//!
//! Discord web formats dates with the browser's Intl, so with CLDR's
//! patterns and names; those are generated once into `cldr.rs`. Its words
//! for the days around today ("Today at", "Hier à") come from the moment.js
//! locales it loads, copied into [`CALENDAR`]. Times follow Settings →
//! Language & Time → Time format: the language's own clock (Auto, as
//! Discord's default), 12-hour or 24-hour.
//!
//! Formatting walks a short pattern into one String. What is drawn every
//! frame (message times, day dividers, timestamps in messages) comes from
//! [`cached`] instead: made once, then shared until the language, the clock
//! or the day changes.

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Timelike};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};

mod cldr;

/// The formats RustCord shows (the examples are US English). The first
/// eight are Discord's moment-style tokens, which Discord web hands to Intl.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Format {
    /// "5:51 PM" (LT).
    Time,
    /// "5:51:23 PM" (LTS).
    TimeSeconds,
    /// "12/5/26" (L).
    Date,
    /// "December 5, 2026" (LL).
    LongDate,
    /// "12/5/26, 5:51 PM" (L LT).
    DateTime,
    /// "12/5/26, 5:51:23 PM" (L LTS).
    DateTimeSeconds,
    /// "December 5, 2026 at 5:51 PM" (LLL).
    LongDateTime,
    /// "Saturday, December 5, 2026 at 5:51 PM" (LLLL).
    FullDateTime,
    /// "5:51 PM": the time inside Discord's translated sentences ("since
    /// {time}"), which differs from [`Format::Time`] in a few languages.
    ClockTime,
    /// "Dec 5, 2026" (Member Since).
    ShortMonthDate,
    /// "Dec 5, 2026, 5:51 PM" (server Members table).
    ShortMonthDateTime,
    /// "12/5".
    DayMonth,
    /// "December 5".
    LongDayMonth,
    /// "Dec 2026".
    ShortMonthYear,
    /// "Sat, Dec 5".
    ShortWeekdayDate,
    /// "Dec 5".
    ShortMonthDay,
}

impl Format {
    /// How many there are: each language has a pattern for each, in this order.
    const COUNT: usize = Format::ShortMonthDay as usize + 1;
}

/// One language's dates (`cldr.rs`). Name lists are `|`-separated, January
/// and Sunday first; a list no pattern of the language uses is left empty.
struct Locale {
    tag: &'static str,
    /// The language's own clock: 12-hour (US English) or 24-hour (French).
    hour12: bool,
    /// Added to the year: Thai counts years in the Buddhist era (2026 is 2569).
    year_offset: i32,
    /// Month names as in a date ("MMMM": "5 декабря") and on their own ("LLLL").
    months: &'static str,
    months_alone: &'static str,
    months_short: &'static str,
    months_short_alone: &'static str,
    weekdays: &'static str,
    weekdays_alone: &'static str,
    weekdays_short: &'static str,
    weekdays_short_alone: &'static str,
    /// "AM|PM".
    am_pm: &'static str,
    /// The part of the day by hour, 0 to 23 (CLDR's flexible day periods,
    /// "B"): Taiwanese Mandarin's 12-hour clock says "evening", not "PM".
    periods: &'static str,
    /// ICU patterns per [`Format`]: [12-hour clock, 24-hour clock].
    patterns: [[&'static str; 2]; Format::COUNT],
}

/// Settings → Language & Time → Time format, as Discord's
/// `timestamp_hour_cycle`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Clock {
    /// The language's own clock.
    Auto,
    H12,
    H23,
}

impl Clock {
    /// From the saved setting: 1 12-hour, 2 24-hour, anything else Auto.
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Clock::H12,
            2 => Clock::H23,
            _ => Clock::Auto,
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Clock::Auto => 0,
            Clock::H12 => 1,
            Clock::H23 => 2,
        }
    }
}

/// The Time format setting (set by `features::apply_prefs`).
static CLOCK: AtomicU8 = AtomicU8::new(0);

pub fn set_clock(clock: Clock) {
    CLOCK.store(clock.as_u8(), Ordering::Relaxed);
}

fn clock() -> Clock {
    Clock::from_u8(CLOCK.load(Ordering::Relaxed))
}

/// Whether `clock` shows 12-hour times in `loc`'s language.
fn uses_12h(loc: &Locale, clock: Clock) -> bool {
    match clock {
        Clock::Auto => loc.hour12,
        Clock::H12 => true,
        Clock::H23 => false,
    }
}

/// The table entry for a Discord locale; US English for one it lacks.
fn locale_of(tag: &str) -> &'static Locale {
    let i = cldr::LOCALES.binary_search_by(|l| l.tag.cmp(tag)).or_else(|_| cldr::LOCALES.binary_search_by(|l| l.tag.cmp("en-US")));
    &cldr::LOCALES[i.unwrap_or(0)]
}

/// RustCord's language's entry.
fn locale() -> &'static Locale {
    locale_of(crate::i18n::locale())
}

/// What a pattern can show of a moment, in local time.
#[derive(Clone, Copy)]
struct Moment {
    year: i32,
    /// 0 for January.
    month: usize,
    day: u32,
    /// 0 for Sunday.
    weekday: usize,
    hour: u32,
    minute: u32,
    second: u32,
}

impl Moment {
    fn of(t: &(impl Datelike + Timelike)) -> Self {
        Moment {
            year: t.year(),
            month: t.month0() as usize,
            day: t.day(),
            weekday: t.weekday().num_days_from_sunday() as usize,
            hour: t.hour(),
            minute: t.minute(),
            second: t.second(),
        }
    }
}

/// Item `i` of a `|`-separated list (`fallback`'s when the list is empty).
fn nth(list: &'static str, fallback: &'static str, i: usize) -> &'static str {
    let list = if list.is_empty() { fallback } else { list };
    list.split('|').nth(i).unwrap_or("")
}

/// `pattern` (ICU letters: "MMMM d, y 'at' h:mm a") filled in for `m`.
fn render(out: &mut String, pattern: &str, m: &Moment, loc: &Locale) {
    let mut chars = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            // '' is a quote mark; a single one starts or ends literal text.
            if chars.peek() == Some(&'\'') {
                chars.next();
                out.push('\'');
            } else {
                quoted = !quoted;
            }
        } else if quoted || !c.is_ascii_alphabetic() {
            out.push(c);
        } else {
            let mut n = 1;
            while chars.peek() == Some(&c) {
                chars.next();
                n += 1;
            }
            field(out, c, n, m, loc);
        }
    }
}

/// One pattern field: `letter` repeated `n` times.
fn field(out: &mut String, letter: char, n: usize, m: &Moment, loc: &Locale) {
    let number = |out: &mut String, v: u32| {
        let _ = if n >= 2 { write!(out, "{v:02}") } else { write!(out, "{v}") };
    };
    match letter {
        'y' => {
            let year = m.year + loc.year_offset;
            let _ = if n == 2 { write!(out, "{:02}", year.rem_euclid(100)) } else { write!(out, "{year}") };
        }
        'M' | 'L' if n <= 2 => number(out, m.month as u32 + 1),
        'M' if n == 3 => out.push_str(nth(loc.months_short, loc.months_short_alone, m.month)),
        'M' => out.push_str(nth(loc.months, loc.months_alone, m.month)),
        'L' if n == 3 => out.push_str(nth(loc.months_short_alone, loc.months_short, m.month)),
        'L' => out.push_str(nth(loc.months_alone, loc.months, m.month)),
        'd' => number(out, m.day),
        'E' if n >= 4 => out.push_str(nth(loc.weekdays, loc.weekdays_alone, m.weekday)),
        'E' => out.push_str(nth(loc.weekdays_short, loc.weekdays_short_alone, m.weekday)),
        'c' if n >= 4 => out.push_str(nth(loc.weekdays_alone, loc.weekdays, m.weekday)),
        'c' => out.push_str(nth(loc.weekdays_short_alone, loc.weekdays_short, m.weekday)),
        'h' => number(out, (m.hour + 11) % 12 + 1),
        'K' => number(out, m.hour % 12),
        'H' => number(out, m.hour),
        'k' => number(out, if m.hour == 0 { 24 } else { m.hour }),
        'm' => number(out, m.minute),
        's' => number(out, m.second),
        'a' => out.push_str(nth(loc.am_pm, "AM|PM", usize::from(m.hour >= 12))),
        'B' if !loc.periods.is_empty() => out.push_str(nth(loc.periods, "", m.hour as usize)),
        'B' => out.push_str(nth(loc.am_pm, "AM|PM", usize::from(m.hour >= 12))),
        // (cldr.rs uses no other letters.)
        _ => {}
    }
}

fn write_format(out: &mut String, loc: &Locale, clock: Clock, m: &Moment, f: Format) {
    let [h12, h23] = loc.patterns[f as usize];
    render(out, if uses_12h(loc, clock) { h12 } else { h23 }, m, loc);
}

fn format_in(loc: &Locale, clock: Clock, m: &Moment, f: Format) -> String {
    let mut out = String::with_capacity(32);
    write_format(&mut out, loc, clock, m, f);
    out
}

/// `t` in RustCord's language and clock.
pub fn format(t: &(impl Datelike + Timelike), f: Format) -> String {
    format_in(locale(), clock(), &Moment::of(t), f)
}

/// A moment shown as local time, from Unix seconds.
pub fn local(unix: i64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(unix, 0).map(|d| d.with_timezone(&Local))
}

// ---- Discord's words for the days around today --------------------------------

/// A word of the calendar lines that changes with the hour.
#[derive(Clone, Copy)]
enum At {
    None,
    /// Spanish: "a la" 1 o'clock, else "a las".
    Spanish,
    /// Italian: "alle " (the space is part of it), "all'" at 1, "a " at 0.
    Italian,
    /// Greek: "στη" at 1 o'clock (13 too), else "στις".
    Greek,
    /// Ukrainian: "об" at 11, else "о".
    Ukrainian,
}

impl At {
    fn word(self, hour: u32) -> &'static str {
        match self {
            At::None => "",
            At::Spanish if hour == 1 => "a la",
            At::Spanish => "a las",
            At::Italian if hour > 1 => "alle ",
            At::Italian if hour == 0 => "a ",
            At::Italian => "all'",
            At::Greek if hour % 12 == 1 => "στη",
            At::Greek => "στις",
            At::Ukrainian if hour == 11 => "об",
            At::Ukrainian => "о",
        }
    }
}

/// One language's moment.js calendar: "today", "yesterday" and "tomorrow"
/// lines, `{t}` the time and `{at}` [`At`]'s word; and moment's weekday
/// names (Discord's "dddd"), Sunday first.
struct Calendar {
    tag: &'static str,
    today: &'static str,
    yesterday: &'static str,
    tomorrow: &'static str,
    at: At,
    weekdays: &'static str,
}

const fn cal(tag: &'static str, today: &'static str, yesterday: &'static str, tomorrow: &'static str, at: At, weekdays: &'static str) -> Calendar {
    Calendar { tag, today, yesterday, tomorrow, at, weekdays }
}

const ENGLISH_WEEKDAYS: &str = "Sunday|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday";

/// From the moment.js locales Discord web loads (Indonesian, which Discord
/// doesn't have, from moment's "id"), in `cldr::LOCALES`'s order. Russian
/// and Lithuanian weekdays are moment's "format" forms: Discord web shows
/// those ("субботу") where a weekday stands alone.
const CALENDAR: [Calendar; 32] = [
    cal("bg", "Днес в {t}", "Вчера в {t}", "Утре в {t}", At::None, "неделя|понеделник|вторник|сряда|четвъртък|петък|събота"),
    cal("cs", "dnes v {t}", "včera v {t}", "zítra v {t}", At::None, "neděle|pondělí|úterý|středa|čtvrtek|pátek|sobota"),
    cal("da", "i dag kl. {t}", "i går kl. {t}", "i morgen kl. {t}", At::None, "søndag|mandag|tirsdag|onsdag|torsdag|fredag|lørdag"),
    cal("de", "heute um {t} Uhr", "gestern um {t} Uhr", "morgen um {t} Uhr", At::None, "Sonntag|Montag|Dienstag|Mittwoch|Donnerstag|Freitag|Samstag"),
    cal("el", "Σήμερα {at} {t}", "Χθες {at} {t}", "Αύριο {at} {t}", At::Greek, "Κυριακή|Δευτέρα|Τρίτη|Τετάρτη|Πέμπτη|Παρασκευή|Σάββατο"),
    cal("en-GB", "Today at {t}", "Yesterday at {t}", "Tomorrow at {t}", At::None, ENGLISH_WEEKDAYS),
    cal("en-US", "Today at {t}", "Yesterday at {t}", "Tomorrow at {t}", At::None, ENGLISH_WEEKDAYS),
    cal("es-419", "hoy {at} {t}", "ayer {at} {t}", "mañana {at} {t}", At::Spanish, "domingo|lunes|martes|miércoles|jueves|viernes|sábado"),
    cal("es-ES", "hoy {at} {t}", "ayer {at} {t}", "mañana {at} {t}", At::Spanish, "domingo|lunes|martes|miércoles|jueves|viernes|sábado"),
    cal("fi", "tänään klo {t}", "eilen klo {t}", "huomenna klo {t}", At::None, "sunnuntai|maanantai|tiistai|keskiviikko|torstai|perjantai|lauantai"),
    cal("fr", "Aujourd’hui à {t}", "Hier à {t}", "Demain à {t}", At::None, "dimanche|lundi|mardi|mercredi|jeudi|vendredi|samedi"),
    cal("hi", "आज {t}", "कल {t}", "कल {t}", At::None, "रविवार|सोमवार|मंगलवार|बुधवार|गुरूवार|शुक्रवार|शनिवार"),
    cal("hr", "danas u {t}", "jučer u {t}", "sutra u {t}", At::None, "nedjelja|ponedjeljak|utorak|srijeda|četvrtak|petak|subota"),
    cal("hu", "ma {t}-kor", "tegnap {t}-kor", "holnap {t}-kor", At::None, "vasárnap|hétfő|kedd|szerda|csütörtök|péntek|szombat"),
    cal("id", "Hari ini pukul {t}", "Kemarin pukul {t}", "Besok pukul {t}", At::None, "Minggu|Senin|Selasa|Rabu|Kamis|Jumat|Sabtu"),
    cal("it", "Oggi {at}{t}", "Ieri {at}{t}", "Domani {at}{t}", At::Italian, "domenica|lunedì|martedì|mercoledì|giovedì|venerdì|sabato"),
    cal("ja", "今日 {t}", "昨日 {t}", "明日 {t}", At::None, "日曜日|月曜日|火曜日|水曜日|木曜日|金曜日|土曜日"),
    cal("ko", "오늘 {t}", "어제 {t}", "내일 {t}", At::None, "일요일|월요일|화요일|수요일|목요일|금요일|토요일"),
    cal("lt", "Šiandien {t}", "Vakar {t}", "Rytoj {t}", At::None, "sekmadienį|pirmadienį|antradienį|trečiadienį|ketvirtadienį|penktadienį|šeštadienį"),
    cal("nl", "vandaag om {t}", "gisteren om {t}", "morgen om {t}", At::None, "zondag|maandag|dinsdag|woensdag|donderdag|vrijdag|zaterdag"),
    cal("no", "i dag kl. {t}", "i går kl. {t}", "i morgen kl. {t}", At::None, "søndag|mandag|tirsdag|onsdag|torsdag|fredag|lørdag"),
    cal("pl", "Dziś o {t}", "Wczoraj o {t}", "Jutro o {t}", At::None, "niedziela|poniedziałek|wtorek|środa|czwartek|piątek|sobota"),
    cal("pt-BR", "Hoje às {t}", "Ontem às {t}", "Amanhã às {t}", At::None, "domingo|segunda-feira|terça-feira|quarta-feira|quinta-feira|sexta-feira|sábado"),
    cal("ro", "azi la {t}", "ieri la {t}", "mâine la {t}", At::None, "duminică|luni|marți|miercuri|joi|vineri|sâmbătă"),
    cal("ru", "Сегодня, в {t}", "Вчера, в {t}", "Завтра, в {t}", At::None, "воскресенье|понедельник|вторник|среду|четверг|пятницу|субботу"),
    cal("sv-SE", "Idag {t}", "Igår {t}", "Imorgon {t}", At::None, "söndag|måndag|tisdag|onsdag|torsdag|fredag|lördag"),
    cal("th", "วันนี้ เวลา {t}", "เมื่อวานนี้ เวลา {t}", "พรุ่งนี้ เวลา {t}", At::None, "อาทิตย์|จันทร์|อังคาร|พุธ|พฤหัสบดี|ศุกร์|เสาร์"),
    cal("tr", "bugün saat {t}", "dün {t}", "yarın saat {t}", At::None, "Pazar|Pazartesi|Salı|Çarşamba|Perşembe|Cuma|Cumartesi"),
    cal("uk", "Сьогодні {at} {t}", "Вчора {at} {t}", "Завтра {at} {t}", At::Ukrainian, "неділя|понеділок|вівторок|середа|четвер|п’ятниця|субота"),
    cal("vi", "Hôm nay lúc {t}", "Hôm qua lúc {t}", "Ngày mai lúc {t}", At::None, "chủ nhật|thứ hai|thứ ba|thứ tư|thứ năm|thứ sáu|thứ bảy"),
    cal("zh-CN", "今天{t}", "昨天{t}", "明天{t}", At::None, "星期日|星期一|星期二|星期三|星期四|星期五|星期六"),
    cal("zh-TW", "今天 {t}", "昨天 {t}", "明天 {t}", At::None, "星期日|星期一|星期二|星期三|星期四|星期五|星期六"),
];

fn calendar_of(loc: &Locale) -> &'static Calendar {
    CALENDAR.iter().find(|c| c.tag == loc.tag).unwrap_or(&CALENDAR[6])
}

/// "Today at 5:51 PM" for a moment `days` from today (-1, 0 or 1).
fn day_line(out: &mut String, loc: &Locale, clock: Clock, m: &Moment, days: i64) {
    let cal = calendar_of(loc);
    let line = match days {
        -1 => cal.yesterday,
        0 => cal.today,
        _ => cal.tomorrow,
    };
    let mut rest = line;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        if let Some(tail) = after.strip_prefix("{t}") {
            write_format(out, loc, clock, m, Format::Time);
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("{at}") {
            out.push_str(cal.at.word(m.hour));
            rest = tail;
        } else {
            out.push('{');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
}

/// How Discord web words a moment by its day, `days` from today.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Relative {
    /// A message's header: the time today, "Yesterday at 5:51 PM",
    /// "Tomorrow at …", else "12/5/26, 5:51 PM" (later than tomorrow: the date).
    Message,
    /// Embed footers and the like: "Today at 5:51 PM" too.
    Calendar,
    /// Forwarded messages: the time today, "Yesterday at …", the weekday
    /// within a week, else the date.
    Recent,
}

fn relative_in(loc: &Locale, clock: Clock, m: &Moment, days: i64, how: Relative) -> String {
    let mut out = String::with_capacity(32);
    match (how, days) {
        (Relative::Recent, 0) => write_format(&mut out, loc, clock, m, Format::Time),
        (Relative::Recent, -1) => day_line(&mut out, loc, clock, m, -1),
        (Relative::Recent, d) if d > -7 => out.push_str(nth(calendar_of(loc).weekdays, ENGLISH_WEEKDAYS, m.weekday)),
        (Relative::Recent, _) => write_format(&mut out, loc, clock, m, Format::Date),
        (_, d) if d < -1 => write_format(&mut out, loc, clock, m, Format::DateTime),
        (Relative::Message, 0) => write_format(&mut out, loc, clock, m, Format::Time),
        (_, -1..=1) => day_line(&mut out, loc, clock, m, days),
        _ => write_format(&mut out, loc, clock, m, Format::Date),
    }
    out
}

/// "Today at 5:51 PM", "Yesterday at …" or "Tomorrow at …" when `t` is on
/// one of those days, else None.
pub fn day_words(t: &DateTime<Local>) -> Option<String> {
    let days = (t.date_naive() - Local::now().date_naive()).num_days();
    (-1..=1).contains(&days).then(|| {
        let mut out = String::with_capacity(32);
        day_line(&mut out, locale(), clock(), &Moment::of(t), days);
        out
    })
}

/// Discord's weekday name ("Saturday", "samedi"), as moment.js has it.
pub fn weekday(t: &impl Datelike) -> &'static str {
    nth(calendar_of(locale()).weekdays, ENGLISH_WEEKDAYS, t.weekday().num_days_from_sunday() as usize)
}

// ---- Shared strings for what is drawn every frame ------------------------------

/// What [`cached`] makes of a moment.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Shown {
    Format(Format),
    Relative(Relative),
}

/// Strings made for one language, clock and day.
struct Cache {
    lang: &'static str,
    clock: Clock,
    today: NaiveDate,
    /// Unix seconds of the next local midnight, when "today" moves on.
    until: i64,
    strings: HashMap<(i64, Shown), Rc<str>>,
}

/// More than a screenful many times over; past it the cache starts afresh.
const CACHE_MAX: usize = 1024;

thread_local! {
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// Unix seconds of the local midnight after `day`.
fn midnight_after(day: NaiveDate) -> i64 {
    day.succ_opt()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .and_then(|n| Local.from_local_datetime(&n).earliest())
        .map_or(i64::MAX, |d| d.timestamp())
}

/// `unix` (seconds) shown as `how`, made the first time and shared after:
/// for anything drawn every frame.
pub fn cached(unix: i64, how: Shown) -> Rc<str> {
    let lang = crate::i18n::locale();
    let clock = clock();
    let now = chrono::Utc::now().timestamp();
    CACHE.with(|cell| {
        let mut cell = cell.borrow_mut();
        let stale = cell.as_ref().is_none_or(|c| c.lang != lang || c.clock != clock || now >= c.until || c.strings.len() >= CACHE_MAX);
        if stale {
            // (The map keeps its room.)
            let mut strings = cell.take().map(|c| c.strings).unwrap_or_default();
            strings.clear();
            let today = Local::now().date_naive();
            *cell = Some(Cache { lang, clock, today, until: midnight_after(today), strings });
        }
        let c = cell.as_mut().expect("filled above");
        if let Some(s) = c.strings.get(&(unix, how)) {
            return s.clone();
        }
        let s: Rc<str> = match local(unix) {
            Some(t) => {
                let (loc, m) = (locale_of(lang), Moment::of(&t));
                match how {
                    Shown::Format(f) => format_in(loc, clock, &m, f),
                    Shown::Relative(r) => relative_in(loc, clock, &m, (t.date_naive() - c.today).num_days(), r),
                }
                .into()
            }
            None => "".into(),
        };
        c.strings.insert((unix, how), s.clone());
        s
    })
}

/// [`cached`] for an ISO 8601 time (a message's timestamp); empty if it isn't one.
pub fn cached_iso(iso: &str, how: Shown) -> Rc<str> {
    match DateTime::parse_from_rfc3339(iso) {
        Ok(t) => cached(t.timestamp(), how),
        Err(_) => "".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Saturday 5 December 2026, 17:51:23; Wednesday 7 January 2026, 01:07:09.
    fn evening() -> Moment {
        Moment::of(&NaiveDate::from_ymd_opt(2026, 12, 5).unwrap().and_hms_opt(17, 51, 23).unwrap())
    }
    fn night() -> Moment {
        Moment::of(&NaiveDate::from_ymd_opt(2026, 1, 7).unwrap().and_hms_opt(1, 7, 9).unwrap())
    }
    fn fmt(tag: &str, clock: Clock, m: Moment, f: Format) -> String {
        format_in(locale_of(tag), clock, &m, f)
    }
    fn rel(tag: &str, clock: Clock, m: Moment, days: i64, how: Relative) -> String {
        relative_in(locale_of(tag), clock, &m, days, how)
    }

    #[test]
    fn the_tables_line_up() {
        let tags: Vec<&str> = cldr::LOCALES.iter().map(|l| l.tag).collect();
        assert!(tags.windows(2).all(|w| w[0] < w[1]), "cldr::LOCALES must stay sorted");
        assert_eq!(tags, CALENDAR.iter().map(|c| c.tag).collect::<Vec<_>>());
        // Every Discord locale RustCord translates into has dates.
        for l in ["bg", "cs", "da", "de", "el", "en-GB", "en-US", "es-419", "es-ES", "fi", "fr", "hi", "hr", "hu", "id", "it", "ja", "ko", "lt", "nl", "no", "pl", "pt-BR", "ro", "ru", "sv-SE", "th", "tr", "uk", "vi", "zh-CN", "zh-TW"] {
            assert_eq!(locale_of(l).tag, l);
        }
        assert_eq!(locale_of("xx").tag, "en-US");
        for l in &cldr::LOCALES {
            for list in [l.months, l.months_alone, l.months_short, l.months_short_alone] {
                assert!(list.is_empty() || list.split('|').count() == 12, "{}", l.tag);
            }
            for list in [l.weekdays, l.weekdays_alone, l.weekdays_short, l.weekdays_short_alone] {
                assert!(list.is_empty() || list.split('|').count() == 7, "{}", l.tag);
            }
            assert!(l.periods.is_empty() || l.periods.split('|').count() == 24, "{}", l.tag);
        }
        for c in &CALENDAR {
            assert_eq!(c.weekdays.split('|').count(), 7, "{}", c.tag);
        }
    }

    // Expected strings: what Chrome's Intl (V8 over ICU's CLDR data) prints
    // for the options Discord web passes for `L`, `LL`, `LLLL`… and for its
    // toLocaleDateString calls.
    #[test]
    fn dates_follow_the_language() {
        let e = evening();
        let auto = Clock::Auto;
        assert_eq!(fmt("en-US", auto, e, Format::LongDate), "December 5, 2026");
        assert_eq!(fmt("en-GB", auto, e, Format::LongDate), "5 December 2026");
        assert_eq!(fmt("fr", auto, e, Format::LongDate), "5 décembre 2026");
        assert_eq!(fmt("de", auto, e, Format::LongDate), "5. Dezember 2026");
        assert_eq!(fmt("ja", auto, e, Format::LongDate), "2026年12月5日");
        assert_eq!(fmt("zh-CN", auto, e, Format::LongDate), "2026年12月5日");
        assert_eq!(fmt("ru", auto, e, Format::LongDate), "5 декабря 2026 г.");
        assert_eq!(fmt("pl", auto, e, Format::LongDate), "5 grudnia 2026");
        assert_eq!(fmt("es-ES", auto, e, Format::LongDate), "5 de diciembre de 2026");
        assert_eq!(fmt("ko", auto, e, Format::LongDate), "2026년 12월 5일");
        assert_eq!(fmt("lt", auto, e, Format::LongDate), "2026 m. gruodžio 5 d.");
        // Thai counts in the Buddhist era.
        assert_eq!(fmt("th", auto, e, Format::LongDate), "5 ธันวาคม 2569");

        assert_eq!(fmt("en-US", auto, e, Format::Date), "12/5/26");
        assert_eq!(fmt("en-GB", auto, e, Format::Date), "05/12/2026");
        assert_eq!(fmt("de", auto, e, Format::Date), "05.12.26");
        assert_eq!(fmt("ja", auto, e, Format::Date), "2026/12/05");
        assert_eq!(fmt("zh-CN", auto, e, Format::Date), "2026/12/5");
        assert_eq!(fmt("ru", auto, e, Format::Date), "05.12.2026");

        assert_eq!(fmt("en-US", auto, e, Format::ShortMonthDate), "Dec 5, 2026");
        assert_eq!(fmt("en-GB", auto, e, Format::ShortMonthDate), "5 Dec 2026");
        assert_eq!(fmt("en-GB", auto, Moment { month: 8, ..e }, Format::ShortMonthDate), "5 Sept 2026");
        assert_eq!(fmt("fr", auto, e, Format::ShortMonthDate), "5 déc. 2026");
        assert_eq!(fmt("en-US", auto, e, Format::ShortMonthDay), "Dec 5");
        assert_eq!(fmt("en-GB", auto, e, Format::ShortMonthDay), "5 Dec");
        assert_eq!(fmt("en-US", auto, e, Format::ShortMonthYear), "Dec 2026");
        // A month on its own takes its own form in Czech; in a date, the genitive.
        assert_eq!(fmt("cs", auto, e, Format::ShortMonthYear), "prosinec 2026");
        assert_eq!(fmt("cs", auto, e, Format::LongDate), "5. prosince 2026");
    }

    #[test]
    fn times_follow_the_language_and_the_setting() {
        let (e, n) = (evening(), night());
        assert_eq!(fmt("en-US", Clock::Auto, e, Format::Time), "5:51 PM");
        assert_eq!(fmt("en-US", Clock::H23, e, Format::Time), "17:51");
        assert_eq!(fmt("en-GB", Clock::Auto, e, Format::Time), "17:51");
        assert_eq!(fmt("fr", Clock::Auto, e, Format::Time), "17:51");
        assert_eq!(fmt("fr", Clock::H12, e, Format::Time), "05:51 PM");
        assert_eq!(fmt("fi", Clock::Auto, e, Format::Time), "17.51");
        assert_eq!(fmt("ja", Clock::Auto, n, Format::Time), "1:07");
        assert_eq!(fmt("ja", Clock::H12, e, Format::Time), "午後5:51");
        assert_eq!(fmt("ko", Clock::Auto, e, Format::Time), "오후 5:51");
        // Taiwanese Mandarin's 12-hour clock names the part of the day.
        assert_eq!(fmt("zh-TW", Clock::Auto, e, Format::Time), "下午5:51");
        assert_eq!(fmt("zh-TW", Clock::Auto, n, Format::Time), "凌晨1:07");
        assert_eq!(fmt("en-US", Clock::Auto, e, Format::TimeSeconds), "5:51:23 PM");
    }

    #[test]
    fn dates_with_times_read_like_chrome() {
        let e = evening();
        let auto = Clock::Auto;
        assert_eq!(fmt("en-US", auto, e, Format::DateTime), "12/5/26, 5:51 PM");
        assert_eq!(fmt("en-GB", auto, e, Format::DateTime), "05/12/2026, 17:51");
        assert_eq!(fmt("fr", auto, e, Format::DateTime), "05/12/2026 17:51");
        assert_eq!(fmt("de", auto, e, Format::DateTime), "05.12.26, 17:51");
        assert_eq!(fmt("ja", auto, e, Format::DateTime), "2026/12/05 17:51");
        assert_eq!(fmt("vi", auto, e, Format::DateTime), "17:51 5/12/26");
        assert_eq!(fmt("en-US", auto, e, Format::FullDateTime), "Saturday, December 5, 2026 at 5:51 PM");
        assert_eq!(fmt("fr", auto, e, Format::FullDateTime), "samedi 5 décembre 2026 à 17:51");
        assert_eq!(fmt("de", auto, e, Format::FullDateTime), "Samstag, 5. Dezember 2026 um 17:51");
        assert_eq!(fmt("ru", auto, e, Format::FullDateTime), "суббота, 5 декабря 2026 г. в 17:51");
        assert_eq!(fmt("zh-CN", auto, e, Format::FullDateTime), "2026年12月5日星期六 17:51");
        assert_eq!(fmt("en-US", auto, e, Format::LongDateTime), "December 5, 2026 at 5:51 PM");
        assert_eq!(fmt("es-419", auto, e, Format::LongDateTime), "5 de diciembre de 2026 a las 5:51 p.m.");
    }

    // Discord web's message times (its calendar function over moment's
    // locales): the time today, "Yesterday at …", then the date and time.
    #[test]
    fn message_times_read_like_discord() {
        let e = evening();
        let auto = Clock::Auto;
        assert_eq!(rel("en-US", auto, e, 0, Relative::Message), "5:51 PM");
        assert_eq!(rel("en-US", auto, e, -1, Relative::Message), "Yesterday at 5:51 PM");
        assert_eq!(rel("en-US", auto, e, -2, Relative::Message), "12/5/26, 5:51 PM");
        assert_eq!(rel("en-US", auto, e, 0, Relative::Calendar), "Today at 5:51 PM");
        assert_eq!(rel("de", auto, e, -1, Relative::Message), "gestern um 17:51 Uhr");
        assert_eq!(rel("fr", auto, e, -1, Relative::Message), "Hier à 17:51");
        assert_eq!(rel("fr", auto, e, 1, Relative::Calendar), "Demain à 17:51");
        assert_eq!(rel("hu", auto, e, 0, Relative::Calendar), "ma 17:51-kor");
        assert_eq!(rel("zh-CN", auto, e, -1, Relative::Message), "昨天17:51");
        assert_eq!(rel("ja", auto, e, -1, Relative::Message), "昨日 17:51");
        assert_eq!(rel("ru", auto, e, -1, Relative::Message), "Вчера, в 17:51");
        // Words that change with the hour.
        assert_eq!(rel("es-ES", auto, e, -1, Relative::Message), "ayer a las 17:51");
        assert_eq!(rel("es-ES", auto, night(), -1, Relative::Message), "ayer a la 1:07");
        assert_eq!(rel("it", auto, e, 0, Relative::Calendar), "Oggi alle 17:51");
        assert_eq!(rel("it", auto, night(), 0, Relative::Calendar), "Oggi all'01:07");
        assert_eq!(rel("el", auto, e, -1, Relative::Message), "Χθες στις 5:51 μ.μ.");
        assert_eq!(rel("el", auto, night(), -1, Relative::Message), "Χθες στη 1:07 π.μ.");
        assert_eq!(rel("uk", auto, Moment { hour: 11, ..e }, -1, Relative::Message), "Вчора об 11:51");
        assert_eq!(rel("uk", auto, e, -1, Relative::Message), "Вчора о 17:51");
        // Forwarded messages: a weekday within the week.
        assert_eq!(rel("en-US", auto, e, -3, Relative::Recent), "Saturday");
        assert_eq!(rel("en-US", auto, e, -9, Relative::Recent), "12/5/26");
    }

    #[test]
    fn the_cache_hands_out_one_string_per_moment() {
        let a = cached(1_765_000_000, Shown::Format(Format::LongDate));
        let b = cached(1_765_000_000, Shown::Format(Format::LongDate));
        assert!(Rc::ptr_eq(&a, &b));
        assert!(!a.is_empty());
        assert!(cached_iso("not a time", Shown::Format(Format::Time)).is_empty());
        let iso = cached_iso("2025-12-06T05:46:40+00:00", Shown::Format(Format::LongDate));
        assert!(Rc::ptr_eq(&iso, &a));
    }
}
