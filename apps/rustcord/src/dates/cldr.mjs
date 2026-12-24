// Writes cldr.rs: how each of Discord's 32 languages writes dates and times,
// read from Intl.DateTimeFormat (ICU and its CLDR data, the same as Chrome's,
// so the same as Discord web's own output).
//
//     node apps/rustcord/src/dates/cldr.mjs > apps/rustcord/src/dates/cldr.rs
//
// For every format RustCord shows, each language's pattern is worked out
// from what Intl prints for a few chosen moments (formatToParts), in ICU
// pattern letters ("MMMM d, y 'at' h:mm a"); dates.rs fills them in. Month
// and weekday names, the AM/PM words and the Buddhist calendar's year (Thai)
// come along. Nothing here runs at RustCord's run time.

const LOCALES = [
  'bg', 'cs', 'da', 'de', 'el', 'en-GB', 'en-US', 'es-419', 'es-ES', 'fi', 'fr', 'hi', 'hr', 'hu', 'id', 'it',
  'ja', 'ko', 'lt', 'nl', 'no', 'pl', 'pt-BR', 'ro', 'ru', 'sv-SE', 'th', 'tr', 'uk', 'vi', 'zh-CN', 'zh-TW',
];

// In the order of dates.rs's `Format`.
const FORMATS = [
  // Discord's moment-style tokens, which Discord web formats with Intl.
  ['Time', { timeStyle: 'short' }], // LT
  ['TimeSeconds', { timeStyle: 'medium' }], // LTS
  ['Date', { dateStyle: 'short' }], // L
  ['LongDate', { dateStyle: 'long' }], // LL
  ['DateTime', { dateStyle: 'short', timeStyle: 'short' }], // L LT
  ['DateTimeSeconds', { dateStyle: 'short', timeStyle: 'medium' }], // L LTS
  ['LongDateTime', { dateStyle: 'long', timeStyle: 'short' }], // LLL
  ['FullDateTime', { dateStyle: 'full', timeStyle: 'short' }], // LLLL
  // The time inside Discord's translated sentences ({time, time, short}).
  ['ClockTime', { hour: 'numeric', minute: 'numeric' }],
  // toLocaleDateString options Discord web uses.
  ['ShortMonthDate', { month: 'short', day: 'numeric', year: 'numeric' }], // Member Since
  ['ShortMonthDateTime', { month: 'short', day: 'numeric', year: 'numeric', hour: 'numeric', minute: '2-digit' }], // Members table
  ['DayMonth', { month: 'numeric', day: 'numeric' }],
  ['LongDayMonth', { month: 'long', day: 'numeric' }],
  ['ShortMonthYear', { month: 'short', year: 'numeric' }],
  ['ShortWeekdayDate', { weekday: 'short', month: 'short', day: 'numeric' }],
  ['ShortMonthDay', { month: 'short', day: 'numeric' }], // Nitro Home's "Ends Dec 21"
];

// Probes: a Saturday afternoon, an early Wednesday morning in January (to
// tell "5" from "05"), and just after midnight (to tell 12 from 0 and 24).
const MAIN = new Date(2026, 11, 5, 17, 51, 23);
const EARLY = new Date(2026, 0, 7, 5, 7, 9);
const MIDNIGHT = new Date(2026, 0, 7, 0, 7, 9);

// Chrome's format() prints a plain space where CLDR has a narrow no-break
// space (U+202F); formatToParts keeps it. The thin space Taiwanese Mandarin
// puts between a date and a time (U+2009) isn't in RustCord's font, so it
// becomes a plain space too.
const tidy = (s) => s.replace(/[\u202f\u2009\u2007]/g, ' ');
const parts = (loc, opts, d) => {
  const format = new Intl.DateTimeFormat(loc, opts);
  const list = format.formatToParts(d).map((p) => ({ type: p.type, value: tidy(p.value) }));
  if (list.map((p) => p.value).join('') !== tidy(format.format(d))) fail(`${loc} ${JSON.stringify(opts)}: the parts differ from what Chrome prints`);
  return list;
};
const part = (loc, opts, d, type) => parts(loc, opts, d).find((p) => p.type === type)?.value;
const fail = (msg) => {
  throw new Error(msg);
};

function names(loc) {
  const months = (opts, type = 'month') => Array.from({ length: 12 }, (_, m) => part(loc, opts, new Date(2026, m, 7, 12), type));
  // 2026-12-06 is a Sunday.
  const days = (opts) => Array.from({ length: 7 }, (_, i) => part(loc, opts, new Date(2026, 11, 6 + i, 12), 'weekday'));
  return {
    MMMM: months({ year: 'numeric', month: 'long', day: 'numeric' }),
    LLLL: months({ year: 'numeric', month: 'long' }),
    MMM: months({ year: 'numeric', month: 'short', day: 'numeric' }),
    LLL: months({ year: 'numeric', month: 'short' }),
    EEEE: days({ weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' }),
    cccc: days({ weekday: 'long' }),
    EEE: days({ weekday: 'short', year: 'numeric', month: 'short', day: 'numeric' }),
    ccc: days({ weekday: 'short' }),
  };
}

const quote = (text) => (/[A-Za-z']/.test(text) ? `'${text.replace(/'/g, "''")}'` : text);

// The ICU pattern behind what Intl prints for `opts`.
function pattern(loc, opts, lists, found) {
  const [main, early, mid] = [MAIN, EARLY, MIDNIGHT].map((d) => parts(loc, opts, d));
  if (main.length !== early.length || main.length !== mid.length || main.some((p, i) => p.type !== early[i].type || p.type !== mid[i].type)) {
    fail(`${loc} ${JSON.stringify(opts)}: the parts differ between probes`);
  }
  const yearNow = Number(part(loc, { year: 'numeric' }, MAIN, 'year'));
  found.yearOffset = yearNow - 2026;
  let out = '';
  main.forEach((p, i) => {
    const [e, m] = [early[i].value, mid[i].value];
    switch (p.type) {
      case 'literal':
      case 'era':
        if (p.value !== e || p.value !== m) fail(`${loc}: ${p.type} ${p.value} changes`);
        out += quote(p.value);
        break;
      case 'year':
        out += p.value.length === 2 ? 'yy' : 'y';
        break;
      case 'month':
        if (/^\d+$/.test(p.value)) {
          out += e.length === 2 ? 'MM' : 'M';
        } else {
          const seen = Array.from({ length: 12 }, (_, mo) => parts(loc, opts, new Date(2026, mo, 7, 12))[i].value);
          const sym = ['MMMM', 'LLLL', 'MMM', 'LLL'].find((k) => lists[k].every((v, mo) => v === seen[mo]));
          if (!sym) fail(`${loc}: month name ${p.value} not found`);
          found.names.add(sym);
          out += sym;
        }
        break;
      case 'day':
        out += e.length === 2 ? 'dd' : 'd';
        break;
      case 'weekday': {
        const seen = Array.from({ length: 7 }, (_, d) => parts(loc, opts, new Date(2026, 11, 6 + d, 12))[i].value);
        const sym = ['EEEE', 'cccc', 'EEE', 'ccc'].find((k) => lists[k].every((v, d) => v === seen[d]));
        if (!sym) fail(`${loc}: weekday name ${p.value} not found`);
        found.names.add(sym);
        out += sym;
        break;
      }
      case 'hour': {
        const twelve = p.value === '5' || p.value === '05';
        const pad = e.length === 2;
        let sym;
        if (twelve) sym = m === '12' ? 'h' : m === '0' || m === '00' ? 'K' : fail(`${loc}: hour ${m} at midnight`);
        else sym = m === '24' ? 'k' : m === '0' || m === '00' ? 'H' : fail(`${loc}: hour ${m} at midnight`);
        out += pad ? sym + sym : sym;
        break;
      }
      case 'minute':
        out += e.length === 2 ? 'mm' : 'm';
        break;
      case 'second':
        out += e.length === 2 ? 'ss' : 's';
        break;
      case 'dayPeriod': {
        const hours = Array.from({ length: 24 }, (_, h) => part(loc, opts, new Date(2026, 0, 7, h, 7), 'dayPeriod'));
        const plain = hours.every((v, h) => v === hours[h < 12 ? 0 : 12]) && hours[0] !== hours[12];
        if (plain) {
          const ampm = `${hours[0]}|${hours[12]}`;
          if (found.amPm && found.amPm !== ampm) fail(`${loc}: two different AM/PM words`);
          found.amPm = ampm;
          out += 'a';
        } else {
          const all = hours.join('|');
          if (found.periods && found.periods !== all) fail(`${loc}: two different day period sets`);
          found.periods = all;
          out += 'B';
        }
        break;
      }
      default:
        fail(`${loc}: unexpected part ${p.type}`);
    }
  });
  return out;
}

const rs = (s) => JSON.stringify(s);
const lines = [];
const out = (s = '') => lines.push(s);

out('//! How each of Discord\'s 32 languages writes dates and times, from CLDR (through');
out('//! Intl, as Chrome and so Discord web print them). Generated by `cldr.mjs`');
out(`//! with Node ${process.versions.node} (ICU ${process.versions.icu}, CLDR ${process.versions.cldr}): not edited by hand.`);
out();
out('use super::Locale;');
out();
out(`pub(super) const LOCALES: [Locale; ${LOCALES.length}] = [`);
for (const loc of LOCALES) {
  const lists = names(loc);
  const found = { names: new Set(), amPm: null, periods: null, yearOffset: 0 };
  const pats = FORMATS.map(([, opts]) => {
    const auto = pattern(loc, opts, lists, found);
    const has = 'timeStyle' in opts || 'hour' in opts;
    if (!has) return [auto, auto, auto];
    return [auto, pattern(loc, { ...opts, hourCycle: 'h12' }, lists, found), pattern(loc, { ...opts, hourCycle: 'h23' }, lists, found)];
  });
  const hour12 = new Intl.DateTimeFormat(loc, { hour: 'numeric' }).resolvedOptions().hour12 ?? false;
  // Auto is always the language's own clock: either the 12- or 24-hour patterns.
  pats.forEach(([auto, h12, h23], i) => {
    if (auto !== (hour12 ? h12 : h23)) process.stderr.write(`note: ${loc} ${FORMATS[i][0]} auto ${auto} vs ${hour12 ? h12 : h23}\n`);
  });
  if (!found.amPm) {
    const hours = [0, 12].map((h) => part(loc, { hour: 'numeric', hourCycle: 'h12' }, new Date(2026, 0, 7, h, 7), 'dayPeriod'));
    found.amPm = hours.join('|');
  }
  const list = (k) => (found.names.has(k) ? rs(lists[k].join('|')) : '""');
  out('    Locale {');
  out(`        tag: ${rs(loc)},`);
  out(`        hour12: ${hour12},`);
  out(`        year_offset: ${found.yearOffset},`);
  out(`        months: ${list('MMMM')},`);
  out(`        months_alone: ${list('LLLL')},`);
  out(`        months_short: ${list('MMM')},`);
  out(`        months_short_alone: ${list('LLL')},`);
  out(`        weekdays: ${list('EEEE')},`);
  out(`        weekdays_alone: ${list('cccc')},`);
  out(`        weekdays_short: ${list('EEE')},`);
  out(`        weekdays_short_alone: ${list('ccc')},`);
  out(`        am_pm: ${rs(found.amPm)},`);
  out(`        periods: ${rs(found.periods ?? '')},`);
  out('        patterns: [');
  pats.forEach(([auto, h12, h23], i) => {
    const comment = ` // ${FORMATS[i][0]}`;
    if (auto === h12 && auto === h23) out(`            [${rs(auto)}; 2],${comment}`);
    else out(`            [${rs(h12)}, ${rs(h23)}],${comment}`);
  });
  out('        ],');
  out('    },');
}
out('];');
process.stdout.write(lines.join('\n') + '\n');
