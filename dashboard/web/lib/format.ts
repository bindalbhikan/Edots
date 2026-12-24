// Every number, date and time on the page. Times are India time wherever the browser is.
const ZONE = 'Asia/Kolkata', DAY = 86_400_000, OFFSET = 19_800_000;
const whole = new Intl.NumberFormat('en-IN');

export type When = string | number | null | undefined;
/** A date without a time is that India day; a time without a zone is India time (the workings run on it). */
export function toTime(at: When): number | null {
  if (at == null || at === '') return null;
  if (typeof at === 'number') return at;
  const text = at.length === 10 ? `${at}T00:00:00` : at.replace(' ', 'T');
  const time = Date.parse(/(Z|[+-]\d\d:?\d\d)$/.test(text) ? text : `${text}+05:30`);
  return Number.isNaN(time) ? null : time;
}
const show = (at: When, options: Intl.DateTimeFormatOptions) => {
  const time = toTime(at);
  return time === null ? '—' : new Intl.DateTimeFormat('en-IN', { timeZone: ZONE, ...options }).format(time).replace(/ (am|pm)$/i, (m) => m.toUpperCase());
};

/** 12:00 AM India time of the day `at` falls in. */
export const dayStart = (at: number) => Math.floor((at + OFFSET) / DAY) * DAY - OFFSET;
/** The India calendar day: its date and weekday (0 = Sunday). */
export function calendar(at: number) {
  const d = new Date(at + OFFSET);
  return { year: d.getUTCFullYear(), month: d.getUTCMonth(), date: d.getUTCDate(), weekday: d.getUTCDay(), hour: d.getUTCHours() + d.getUTCMinutes() / 60 };
}

/** null and undefined mean "not known" and never show as 0. */
export const num = (v: number | null | undefined) => (v == null ? '—' : whole.format(Math.round(v)));
export const rupees = (v: number | null | undefined) => (v == null ? '—' : `₹${whole.format(Math.round(v))}`);
/** With the paise, where an amount is looked for in a bank statement. */
export const paise = (v: number | null | undefined) => (v == null ? '—' : `₹${new Intl.NumberFormat('en-IN', { minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(v)}`);
export const percent = (v: number | null | undefined) => (v == null ? '—' : `${(Math.round(v * 10) / 10).toFixed(1)}%`);
export const share = (part: number, of: number) => (of ? (part / of) * 100 : 0);
/** The same where nothing to divide by means "not known", not 0%. */
export const rate = (part: number, of: number) => (of ? (part / of) * 100 : null);
export function short(v: number) {
  const n = Math.abs(v);
  const cut = (x: number, unit: string) => `${x >= 100 || Number.isInteger(x) ? Math.round(x) : x.toFixed(1)}${unit}`;
  return n >= 1e7 ? cut(v / 1e7, ' Cr') : n >= 1e5 ? cut(v / 1e5, ' L') : n >= 1e4 ? cut(v / 1e3, 'K') : whole.format(Math.round(v));
}

export const clock = (at: When) => show(at, { hour: 'numeric', minute: '2-digit' });
export const day = (at: When) => show(at, { day: 'numeric', month: 'short' });
export const longDay = (at: When) => show(at, { weekday: 'long', day: 'numeric', month: 'long' });
export const monthName = (at: When) => show(at, { month: 'long' });
/** The month before the one of this day: "2026-12-05" gives "2026-11". */
export const monthBefore = (date: string) => { const [y, m] = date.split('-').map(Number); return m === 1 ? `${y - 1}-12` : `${y}-${String(m - 1).padStart(2, '0')}`; };
/** "2026-11", or "NOV-26" as the return analysis writes it, as "November 2026". */
export function monthTitle(raw: string | undefined) {
  const word = /^([A-Z]{3})-(\d\d)$/i.exec(raw || ''), at = word ? 'JANFEBMARAPRMAYJUNJULAUGSEPOCTNOVDEC'.indexOf(word[1].toUpperCase()) / 3 : -1;
  const ym = Number.isInteger(at) && at >= 0 ? `20${word![2]}-${String(at + 1).padStart(2, '0')}` : raw || '';
  return /^\d{4}-\d\d$/.test(ym) ? show(`${ym}-01`, { month: 'long', year: 'numeric' }) : raw || '—';
}
/** "2026-11" as "Nov 26". */
export const monthOf = (ym: string) => show(`${ym}-01`, { month: 'short', year: '2-digit' });

export function when(at: When, now = Date.now()) {
  const time = toTime(at);
  if (time === null) return '—';
  const days = Math.round((dayStart(now) - dayStart(time)) / DAY);
  return days === 0 ? clock(time) : days === 1 ? `Yesterday, ${clock(time)}` : days === -1 ? `Tomorrow, ${clock(time)}` : `${day(time)}, ${clock(time)}`;
}
export function took(ms: number) {
  const s = Math.max(0, Math.round(ms / 1000)), m = Math.floor(s / 60);
  return s < 60 ? `${s} s` : m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`;
}
/** "in 25 min", "in 3 h": only for something still to come. */
export function until(at: number, now = Date.now()) {
  const m = Math.max(0, Math.round((at - now) / 60_000));
  return m < 1 ? 'now' : m < 60 ? `in ${m} min` : m < 48 * 60 ? `in ${Math.round(m / 60)} h` : `in ${Math.round(m / 1440)} days`;
}
/** The same words with every date, time and span kept in one piece at the end of a line: "21 Dec", "5:40 PM", "in 3 h". */
export const tied = <T>(text: T) => (typeof text === 'string' ? text.replace(/(\d) (?=(AM|PM|Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sept?|Oct|Nov|Dec|min|h|s|days?)\b)/g, '$1\u00a0') as T : text);
export const plural = (n: number, one: string, many = `${one}s`) => `${num(n)} ${n === 1 ? one : many}`;
/** "a, b and c" */
export const list = (words: string[]) => (words.length < 2 ? words.join('') : `${words.slice(0, -1).join(', ')} and ${words.at(-1)}`);
/** The same as Map.groupBy, which phones of before 2024 do not have. */
export function grouped<T, K>(all: T[], by: (one: T) => K) {
  const groups = new Map<K, T[]>();
  for (const one of all) { const k = by(one), g = groups.get(k); if (g) g.push(one); else groups.set(k, [one]); }
  return groups;
}
export const size = (bytes: number) => (bytes < 1_000_000 ? `${Math.max(1, Math.round(bytes / 1000))} KB` : `${(bytes / 1_000_000).toFixed(1)} MB`);
