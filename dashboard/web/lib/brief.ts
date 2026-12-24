// What Today says: the few things that need the owner, and the numbers worth a look. Every line comes from live data; what is
// not known is left out, never guessed.
import { heldBy, isTried, loginsOf } from './connect.ts';
import { clock, day, dayStart, monthName, monthTitle, num, percent, rupees, share, toTime, when } from './format.ts';
import { behindTheScenes, plainName } from './names.ts';
import { runsOf } from './schedule.ts';
import type { Mark } from './schedule.ts';
import type { Approval, Change, Changes, Claim, MyntraAccount, Numbers, Phone, Run, Sale, Vms, Workspace } from './types.ts';

export type Need =
  | { kind: 'approval'; key: string; approval: Approval }
  | { kind: 'change'; key: string; change: Change }
  | { kind: 'phone'; key: string; phone: Phone }
  | { kind: 'failed'; key: string; title: string; run: Run; login?: { name: string; is: 'tried' | 'works' } }
  | { kind: 'missed'; key: string; title: string; mark: Mark }
  | { kind: 'login'; key: string; id: string; title: string; detail: string; ended: boolean };

export function needs(ws: Workspace, changes: Changes | undefined, marks: Mark[], now: number, phones: Phone[] = []): Need[] {
  const out: Need[] = [...ws.approvals].filter((a) => a.expires > now).sort((a, b) => a.expires - b.expires)
    .map((approval) => ({ kind: 'approval', key: `approval-${approval.id}`, approval }));
  for (const change of changes?.items || []) if (change.state === 'ready') out.push({ kind: 'change', key: change.key, change });
  for (const phone of phones) if (!phone.approved && !phone.blocked) out.push({ kind: 'phone', key: `phone-${phone.id}`, phone });
  // a working that failed and has not worked since, for two days; the ones that stopped at an ended login belong to that login
  const logins = loginsOf(ws.connections), stopped = new Map<string, string[]>(), failed: Need[] = [];
  for (const w of ws.workflows) {
    if (w.status !== 'failed' || behindTheScenes(w.name)) continue;
    const run = ws.runs.find((r) => r.workflow === w.name), held = run && heldBy(run, logins, now);
    if (run?.status !== 'failed') continue;
    if (held?.is === 'ended') stopped.set(held.login.id, [...(stopped.get(held.login.id) || []), plainName(w.name)]);
    else if (now - Date.parse(run.started) < 2 * 86_400_000) failed.push({ kind: 'failed', key: `run-${run.id}`, title: `${plainName(w.name)} failed`, run, ...(held ? { login: { name: held.login.name, is: held.is } } : {}) });
  }
  for (const l of logins) {
    const names = stopped.get(l.id), ended = Boolean(names) || (l.state === 'ended' && !isTried(l, now));
    if (ended) out.push({ kind: 'login', key: `login-${l.id}`, id: l.id, ended, title: `${l.name} is signed out`, detail: names ? `${list(names)} stopped because of it.` : 'What needs this login stops until someone signs in again.' });
    else if (l.state === 'soon' && !isTried(l, now)) out.push({ kind: 'login', key: `login-${l.id}`, id: l.id, ended, title: `The login of ${l.name} runs out soon`, detail: 'Sign in again before it does, and nothing stops.' });
  }
  out.push(...failed);
  // a start that did not come needs nobody any more once the working ran later (a run that failed is said above)
  for (const mark of marks) if (mark.state === 'missed' && !runsOf(ws, mark.slot!).some((r) => Date.parse(r.run.started) > mark.at)) out.push({ kind: 'missed', key: `missed-${mark.key}`, title: `${plainName(mark.name)} did not start at ${clock(mark.at)}`, mark });
  return out;
}
const list = (names: string[]) => (names.length < 2 ? names.join() : names.length > 3 ? `${names.slice(0, 2).join(', ')} and ${num(names.length - 2)} more` : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`);

/** The sentence under the greeting, in parts: each count carries the mark it counts, so it also explains the panel. */
export function dayParts(marks: Mark[]): { state?: Mark['state']; text: string }[] {
  const said = (states: [Mark['state'], (n: number) => string][]) => states.map(([state, text]) => ({ state, n: marks.filter((m) => m.state === state).length, text })).filter((p) => p.n).map((p) => ({ state: p.state, text: p.text(p.n) }));
  const joined = (parts: { state?: Mark['state']; text: string }[]) => parts.flatMap((p, i) => (i ? [{ text: i === parts.length - 1 ? ' and ' : ', ' }, p] : [p]));
  const past = said([['done', (n) => `${num(n)} done`], ['failed', (n) => `${num(n)} failed`], ['missed', (n) => `${num(n)} did not start`], ['stopped', (n) => `${num(n)} stopped`]]);
  const rest = said([['running', (n) => `${num(n)} running now`], ['next', (n) => `${num(n)} still to come`]]);
  if (!marks.some((m) => m.state === 'next')) rest.push({ text: 'nothing more is planned today' } as (typeof rest)[number]);
  return [...(past.length ? [...joined(past), { text: ' so far' }] : [{ text: 'Nothing has run yet today' }]), { text: rest.length > 1 ? ', ' : ' and ' }, ...joined(rest), { text: '.' }];
}
export const daySentence = (marks: Mark[]) => dayParts(marks).map((p) => p.text).join('');
export const greeting = (hour: number) => (hour < 4 ? 'Good night' : hour < 12 ? 'Good morning' : hour < 17 ? 'Good afternoon' : 'Good evening');

// ------------------------------------------------------------------ headline figures (Today and the top of Numbers)

export interface Headline { key: string; topic: string; label: string; value: string; note: string; trend?: 'up' | 'down' }
export const saleTotal = (d: Sale['days'][number]) => Object.values(d.gross || {}).reduce<number>((a, v) => a + (v ?? 0), 0);
export const partly = (d: Sale['days'][number]) => Object.values(d.gross || {}).some((v) => v == null);
/** Two months side by side, only over the days and channels known in both: what is not known on one side would look like
    growth or a fall. null: less than half of the days can be compared. */
export function growth(now: Sale['days'], before: Sale['days'], channels: string[]): number | null {
  const then = new Map(before.map((d) => [d.date.slice(8), d]));
  let a = 0, b = 0, both = 0;
  for (const d of now) for (const c of channels) {
    const x = d.gross[c], y = then.get(d.date.slice(8))?.gross[c];
    if (x != null && y != null) { a += x; b += y; both++; }
  }
  return b && both * 2 >= now.length * channels.length ? ((a - b) / b) * 100 : null;
}
export const vmsTotals = (codes: Vms['days'][number]['codes']) => Object.values(codes).reduce<[number, number]>((a, [o, v]) => [a[0] + o, a[1] + v], [0, 0]);
export const sameMonth = (a: string, b: string) => a.slice(0, 7) === b.slice(0, 7);

export function headlines(n: Numbers): Headline[] {
  const out: Headline[] = [];
  const sold = n.sale?.days?.filter((d) => saleTotal(d) > 0);
  if (n.sale && sold?.length) {
    const last = sold.at(-1)!, before = sold.at(-2), change = before && !partly(last) && !partly(before) ? share(saleTotal(last) - saleTotal(before), saleTotal(before)) : null;
    const month = n.sale.days.filter((d) => sameMonth(d.date, n.sale!.day)).reduce((a, d) => a + saleTotal(d), 0);
    out.push({ key: 'sale', topic: 'sale', label: `Units sold on ${day(last.date)}`, value: num(saleTotal(last)) + (partly(last) ? '*' : ''), trend: change === null ? undefined : change < 0 ? 'down' : 'up',
      note: `${change === null ? '' : `${percent(Math.abs(change))} ${change < 0 ? 'less' : 'more'} than the day before. `}${num(month)} this month` });
  }
  const scan = n.vms?.days?.at(-1);
  if (n.vms && scan) {
    const [orders, seen] = vmsTotals(scan.codes), month = n.vms.days.filter((d) => sameMonth(d.date, n.vms!.day)).map((d) => vmsTotals(d.codes));
    out.push({ key: 'vms', topic: 'vms', label: `VMS on ${day(scan.date)}`, value: percent(share(seen, orders)),
      note: `${num(seen)} of ${num(orders)} orders have a packing video. ${percent(share(month.reduce((a, m) => a + m[1], 0), month.reduce((a, m) => a + m[0], 0)))} this month` });
  }
  if (n.ajio_tat) {
    const late = n.ajio_tat.pickup_pending.filter((p) => p.over).length, due = n.ajio_tat.pickup_pending.length - late;
    out.push({ key: 'pickup', topic: 'ajio-tat', label: 'AJIO pickups past their time', value: num(late), note: `${num(due)} more are due` });
  }
  if (n.ajio_spf) {
    out.push({ key: 'ajio-spf', topic: 'ajio-spf', label: 'AJIO returns still open', value: num(n.ajio_spf.open),
      note: `${rupees(n.ajio_spf.open_by_age.reduce((a, b) => a + b.value, 0))} invoice value, ${num(n.ajio_spf.open_with_ticket)} with a ticket` });
  }
  const accounts = Object.values(n.myntra_spf?.accounts || {});
  if (accounts.length) {
    const all = allAccounts(accounts), claim = all.claims.ELIGIBLE || { count: 0, value: 0 };
    const part = claim.valued != null && claim.valued < claim.count ? ` for ${num(claim.valued)} of them` : '', value = worth(claim);
    out.push({ key: 'myntra-spf', topic: 'myntra-spf', label: 'Myntra returns to claim now', value: num(claim.count), note: `${value === '—' ? 'Their order value is not known yet' : `${value} order value${part}`}. ${num(all.final.Open || 0)} returns open` });
  }
  if (n.myntra_ads?.accounts.length) {
    const spent = n.myntra_ads.accounts.reduce((a, x) => a + x.month.SPEND, 0), sold = n.myntra_ads.accounts.reduce((a, x) => a + (x.month.REVENUE || 0), 0);
    out.push({ key: 'ads', topic: 'ads', label: 'Myntra ads this month', value: rupees(spent), note: spent && sold ? `${rupees(sold)} sold by them, ${(sold / spent).toFixed(2)} for each rupee` : 'No sale by ads yet' });
  }
  if (n.flipkart_tat) out.push({ key: 'flipkart', topic: '', label: 'Flipkart parcels past their pickup time', value: num(n.flipkart_tat.waiting), note: `${percent(n.flipkart_tat.tat_pct)} of the orders left in time. ${num(n.flipkart_tat.not_processed)} not processed` });
  if (n.myntra_payment) {
    const paid = Object.values(n.myntra_payment.accounts), failed = Object.keys(n.myntra_payment.failed);
    if (paid.length) out.push({ key: 'paid', topic: '', label: `Paid by Myntra in ${monthName(`${n.myntra_payment.month}-01`)}`, value: rupees(paid.reduce((a, x) => a + x.total, 0)) + (failed.length ? '*' : ''), note: failed.length ? `Without ${failed.join(', ')}, not read` : `${num(paid.length)} accounts` });
  }
  const all = n.returns?.portals?.find((p) => p.portal === 'ALL PORTAL');
  if (n.returns && all) {
    out.push({ key: 'returns', topic: 'returns', label: `Return rate, ${monthTitle(n.returns.month)}`, value: percent(all.rate), note: `${num(all.returned)} of ${num(all.sold)} units, all portals` });
  }
  return out;
}

/** What a group of claims is worth: a dash when not one of its order amounts is known, never ₹0. */
export const worth = (c?: Claim) => (c?.count && (c.valued === 0 || !c.value) ? '—' : rupees(c?.value || 0));

/** Every Myntra account added up. */
export function allAccounts(accounts: MyntraAccount[]): MyntraAccount {
  const t: MyntraAccount = { rows: 0, not_worked: 0, final: {}, received_by: {}, claims: {}, open_age: {}, months: [] };
  const months = new Map<string, MyntraAccount['months'][number]>();
  for (const a of accounts) {
    t.rows += a.rows; t.not_worked! += a.not_worked || 0;
    for (const [k, v] of Object.entries(a.final)) t.final[k] = (t.final[k] || 0) + v;
    for (const [k, v] of Object.entries(a.received_by)) t.received_by[k] = (t.received_by[k] || 0) + v;
    for (const [k, v] of Object.entries(a.claims)) { const c = (t.claims[k] ||= { count: 0, value: 0, valued: 0 }); c.count += v.count; c.value += v.value; c.valued = (c.valued || 0) + (v.valued ?? 0); }
    for (const [k, v] of Object.entries(a.open_age)) { const c = (t.open_age[k] ||= { count: 0, value: 0 }); c.count += v.count; c.value += v.value; }
    for (const m of a.months) { const c = months.get(m.month) || { month: m.month, returns: 0, open: 0, received: 0 }; months.set(m.month, { month: m.month, returns: c.returns + m.returns, open: c.open + m.open, received: c.received + m.received }); }
  }
  t.months = [...months.values()].sort((a, b) => a.month.localeCompare(b.month));
  return t;
}

/** "Updated yesterday, 3:34 PM"; a day report more than a day and a half old is marked. */
export function freshness(published: string | undefined, now: number) {
  const at = toTime(published);
  return at === null ? null : { text: `Updated ${when(at, now).replace(/^(Yesterday)/, (m) => m.toLowerCase())}`, old: now - at > 36 * 3_600_000 && dayStart(at) < dayStart(now) };
}
