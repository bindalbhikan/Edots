// What Today says: the few things that need the owner, and the numbers worth a look. Every line comes from live data; what is
// not known is left out, never guessed.
import { heldBy, isTried, loginsOf } from './connect.ts';
import { clock, day, dayStart, monthName, monthTitle, num, percent, plural, rate, rupees, share, toTime, when } from './format.ts';
import { behindTheScenes, plainName } from './names.ts';
import { mastersOf, toClaim, wholeOf } from './portals.ts';
import type { PortalId } from './portals.ts';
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

// ------------------------------------------------------------------ headline figures (Today and each portal's Overview)

/** One figure of one tab. `part`: the tab it belongs to, `to`: its address. `top`: also on Today. */
export interface Headline { key: string; part: string; to: string; label: string; value: string; note: string; trend?: 'up' | 'down'; top?: boolean }
export const saleTotal = (d: Sale['days'][number]) => Object.values(d.gross || {}).reduce<number>((a, v) => a + (v ?? 0), 0);
export const partly = (d: Sale['days'][number]) => Object.values(d.gross || {}).some((v) => v == null);
/** Two months side by side, only over the days and channels known in both: what is not known on one side would look like
    growth or a fall. null: less than half of the days can be compared. */
export function growth(now: Sale['days'], before: Sale['days'], channels: string[]): number | null {
  const { a, b, both } = sameDays(now, before, channels);
  return b && both * 2 >= now.length * channels.length ? ((a - b) / b) * 100 : null;
}
/** The units growth() compares: `a` now and `b` before, of the days known in both (`days`, the last of them `upto`). */
export function sameDays(now: Sale['days'], before: Sale['days'], channels: string[]) {
  const then = new Map(before.map((d) => [d.date.slice(8), d])), days = new Set<string>();
  let a = 0, b = 0, both = 0;
  for (const d of now) for (const c of channels) {
    const x = d.gross[c], y = then.get(d.date.slice(8))?.gross[c];
    if (x != null && y != null) { a += x; b += y; both++; days.add(d.date.slice(8)); }
  }
  return { a, b, both, days: days.size, upto: Number([...days].sort().at(-1) || 0) };
}
export const vmsTotals = (codes: Vms['days'][number]['codes']) => Object.values(codes).reduce<[number, number]>((a, [o, v]) => [a[0] + o, a[1] + v], [0, 0]);
export const sameMonth = (a: string, b: string) => a.slice(0, 7) === b.slice(0, 7);

/** The figures of all portals together or, with `id`, of one portal (then `n` is that portal's share, `numbersOf`). What is
    not known is left out or a dash, never 0. */
export function headlines(n: Numbers, id?: PortalId): Headline[] {
  const out: Headline[] = [], add = (key: string, part: string, label: string, value: string, note: string, more: Partial<Headline> = {}) => out.push({ key, part, to: id ? `/${id}/${part}` : `/${part}`, label, value, note, ...more });
  const sold = n.sale?.days?.filter((d) => saleTotal(d) > 0);
  if (n.sale && sold?.length) {
    const last = sold.at(-1)!, before = sold.at(-2), change = before && !partly(last) && !partly(before) ? share(saleTotal(last) - saleTotal(before), saleTotal(before)) : null;
    const month = n.sale.days.filter((d) => sameMonth(d.date, n.sale!.day)).reduce((a, d) => a + saleTotal(d), 0);
    add('sale', 'sale', `Units sold on ${day(last.date)}${partly(last) ? ', not all channels' : ''}`, num(saleTotal(last)) + (partly(last) ? '*' : ''),
      `${change === null ? '' : `${percent(Math.abs(change))} ${change < 0 ? 'less' : 'more'} than the day before. `}${num(month)} this month`, { trend: change === null ? undefined : change < 0 ? 'down' : 'up', top: true });
  }
  if (n.order_recon) {
    const worst = [...n.order_recon.steps].sort((a, b) => b.n - a.n)[0];
    add('stuck', 'orders', 'Stuck orders', num(n.order_recon.stuck), worst?.n ? `Most at: ${worst.step}, ${num(worst.n)}` : `Of ${num(n.order_recon.parcels)} parcels`, { top: true });
  }
  if (n.flipkart_tat && id) add('flipkart', 'orders', 'Parcels past their pickup time', num(n.flipkart_tat.waiting), `${n.flipkart_tat.from && n.flipkart_tat.tat_pct !== null ? `${percent(n.flipkart_tat.tat_pct)} left on their due day in the last 7 days. ` : ''}${num(n.flipkart_tat.not_processed)} not processed`, { top: true });
  const scan = n.vms?.days?.at(-1);
  if (n.vms && scan && id) {
    const [orders, seen] = vmsTotals(scan.codes), month = n.vms.days.filter((d) => sameMonth(d.date, n.vms!.day)).map((d) => vmsTotals(d.codes));
    add('vms', 'videos', `With a packing video, ${day(scan.date)}`, percent(rate(seen, orders)), `${num(seen)} of ${num(orders)} orders. ${percent(share(month.reduce((a, m) => a + m[1], 0), month.reduce((a, m) => a + m[0], 0)))} this month`, { top: true });
  }
  if (n.ajio_tat && id) {
    const late = n.ajio_tat.pickup_pending.filter((p) => p.over).length, due = n.ajio_tat.pickup_pending.length - late;
    add('pickup', 'pickups', 'Pickups past their time', num(late), `${num(due)} more are due`, { top: true });
  }
  const all = wholeOf(n.returns, id), rated = n.returns?.portals?.find((p) => p.portal === all?.name) || (id && n.returns?.portals?.length === 1 ? n.returns.portals[0] : undefined);
  if (n.returns && rated) add('returns', 'returns', `Return rate, ${monthTitle(n.returns.month)}`, percent(rated.rate), `${num(rated.returned)} of ${num(rated.sold)} units`, { top: !id });
  if (n.return_recon?.portals.length) {
    const missing = n.return_recon.portals.reduce((a, p) => a + p.missing, 0), claimed = n.return_recon.portals.reduce((a, p) => a + p.claimed, 0);
    add('gone', id ? 'not-received' : 'returns/not-received', `Returned pieces not received${n.return_recon.failed.length ? ', not complete' : ''}`, num(missing) + (n.return_recon.failed.length ? '*' : ''), `${num(missing - claimed)} with no claim yet`);
  }
  if (n.ajio_spf && id) {
    const lost = n.ajio_spf.stand?.not_here, way = n.ajio_spf.stand?.on_way;
    add('ajio-spf', 'claims', 'Returns delivered, not with us', num(lost?.count), lost ? `${rupees(lost.value)} invoice value, ${num(lost.with_ticket)} with a ticket. ${num(way?.count)} more are on their way` : 'Not known until the next run', { top: true });
  }
  const accounts = Object.values(n.myntra_spf?.accounts || {});
  if (accounts.length && id) {
    const every = allAccounts(accounts), claim = every.claims.ELIGIBLE || { count: 0, value: 0 };
    const part = claim.valued != null && claim.valued < claim.count ? ` for ${num(claim.valued)} of them` : '', value = worth(claim);
    add('myntra-spf', 'claims', 'Returns to claim now', num(claim.count), `${value === '—' ? 'Their order value is not known yet' : `${value} order value${part}`}. ${num(every.final.Open || 0)} returns open`, { top: true });
  }
  const owed = toClaim(n);
  if (owed) add('owed', id ? 'payments' : 'money', `Money to claim${owed.whole || owed.amount === null ? '' : ', not all amounts known'}`, `${rupees(owed.amount)}${owed.whole || owed.amount === null ? '' : '*'}`, `${plural(owed.count, 'order')}${owed.first ? `, the nearest last date is ${day(owed.first)}` : ''}`, { top: true });
  // a portal without a payment report: only what the bank says is known
  const banked = id && !owed ? [...(n.bank_match?.months || [])].sort((a, b) => b.month.localeCompare(a.month)) : [];
  if (banked.length && banked.every((m) => m.paid === null)) add('banked', 'payments', `Received in the bank in ${monthName(`${banked[0].month}-01`)}`, rupees(banked.filter((m) => m.month === banked[0].month).reduce((a, m) => a + m.received, 0)), 'As in your Tally bank file');
  if (n.myntra_payment && id) {
    const paid = Object.values(n.myntra_payment.accounts), failed = Object.keys(n.myntra_payment.failed);
    if (paid.length) add('paid', 'payments', `Paid in ${monthName(`${n.myntra_payment.month}-01`)}${failed.length ? ', not all accounts' : ''}`, rupees(paid.reduce((a, x) => a + x.total, 0)) + (failed.length ? '*' : ''), failed.length ? `Without ${failed.join(', ')}, not read` : plural(paid.length, 'account'), { top: true });
  }
  if (n.myntra_ads?.accounts.length && id) {
    const spent = n.myntra_ads.accounts.reduce((a, x) => a + x.month.SPEND, 0), earned = n.myntra_ads.accounts.reduce((a, x) => a + (x.month.REVENUE || 0), 0);
    add('ads', 'ads', 'Spent on ads this month', rupees(spent), spent && earned ? `${rupees(earned)} sold, ${(earned / spent).toFixed(2)} per rupee` : 'No sale by ads yet', { top: true });
  }
  const charged = n.ajio_ads?.months.filter((m) => m.total != null) || [];
  if (charged.length && id) add('ads', 'ads', 'Charged, as a share of the sale (G4)', percent(rate(charged.reduce((a, m) => a + m.total!, 0), charged.reduce((a, m) => a + m.g4, 0))), '3% is agreed');
  const KEY = id?.toUpperCase() || '', fined = n.notices?.months.findLast((m) => m.portals[KEY]), fine = fined?.portals[KEY];
  if (fine) add('fines', 'penalties', `Penalties in ${monthName(`${fined!.month}-01`)}${fine.note ? ', not complete' : ''}`, `${rupees(fine.taken)}${fine.note ? '*' : ''}`, `Up to ${day(fine.through)}${fine.back ? `, and ${rupees(fine.back)} given back` : ''}`);
  const master = id ? mastersOf(n)[0] : undefined, line = (name: string) => master?.rows.find((r) => r.name === name)?.total;
  if (master) add('year', 'year', `Orders in ${master.year}`, num(line('TOTAL ORDERS')), `${num(line('DELIVERED'))} delivered, ${num(line('CUSTOMER RETURN'))} returned`);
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
