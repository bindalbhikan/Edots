import { readFileSync, readdirSync } from 'node:fs';
import { describe, expect, test } from 'vitest';
import actions from '../../worker/actions.json' with { type: 'json' };
import { loginId, wayOf } from '../../worker/logins.js';
import { numbers, workspace } from '../web/dev/mock.ts';
import { insights } from '../web/lib/insights.ts';
import { allAccounts, daySentence, greeting, growth, headlines, needs, worth } from '../web/lib/brief.ts';
import { commandsFor, score } from '../web/lib/commands.ts';
import { NEEDS, before, stoppedBy } from '../web/lib/connect.ts';
import addon from '../web/public/connect/manifest.json' with { type: 'json' };
import { clock, dayStart, grouped, monthBefore, monthTitle, num, percent, rate, rupees, short, tied, toTime, until, when } from '../web/lib/format.ts';
import { aboutOf, askFor, calm, inputsOf, noteText, plainName } from '../web/lib/names.ts';
import { AREAS, MOVED, PORTALS, pathOf } from '../web/lib/pages.ts';
import { onePerPhone } from '../web/lib/phones.ts';
import { PORTAL_NAMES, UNDER, notesOf, numbersOf, portalOf, toClaim } from '../web/lib/portals.ts';
import type { PortalId } from '../web/lib/portals.ts';
import { daysOf, marksOfDay, nextStart } from '../web/lib/schedule.ts';
import type { Action, LoginState, Phone, PhoneAgent, Slot, Workspace } from '../web/lib/types.ts';

const PORTAL_IDS = Object.keys(PORTAL_NAMES) as PortalId[], OWN = PORTAL_IDS.filter((id) => !UNDER[id]);

// 23 Dec 2026, a Wednesday; ist('15:40') = that time in India
const ist = (time: string, date = '2026-12-23') => Date.parse(`${date}T${time}:00+05:30`);

describe('numbers and times', () => {
  test('what is not known is a dash, never 0', () => {
    for (const show of [num, rupees, percent]) { expect(show(null)).toBe('—'); expect(show(undefined)).toBe('—'); expect(show(0)).toMatch(/0/); }
    expect([num(1234567), rupees(99.6), percent(12.345), short(123456), short(9400), short(25_000), short(31_200_000)]).toEqual(['12,34,567', '₹100', '12.3%', '1.2 L', '9,400', '25K', '3.1 Cr']);
  });
  test('every time is India time, also one the workings wrote without a zone', () => {
    expect(toTime('2026-12-23T10:05:00')).toBe(ist('10:05'));
    expect(toTime('2026-12-23')).toBe(ist('00:00'));
    expect(toTime('2026-12-23T04:35:00Z')).toBe(ist('10:05'));
    expect(toTime('not a time')).toBeNull();
    expect(clock(ist('15:34'))).toBe('3:34 PM');
    expect(dayStart(ist('00:10'))).toBe(ist('00:00'));
    expect([when(ist('09:00'), ist('15:00')), when(ist('23:50', '2026-12-22'), ist('00:10')), when(ist('09:00', '2026-12-20'), ist('15:00'))]).toEqual(['9:00 AM', 'Yesterday, 11:50 PM', '20 Dec, 9:00 AM']);
    expect([until(ist('15:25'), ist('15:00')), until(ist('20:00'), ist('15:00'))]).toEqual(['in 25 min', 'in 5 h']);
  });
  test('a share of nothing is not known, and a month is written out however the working names it', () => {
    expect([rate(1, 4), rate(0, 4), rate(0, 0)]).toEqual([25, 0, null]);
    expect([monthTitle('NOV-26'), monthTitle('2026-11'), monthTitle('SEP-26'), monthTitle('a season'), monthTitle(undefined)]).toEqual(['November 2026', 'November 2026', 'September 2026', 'a season', '—']);
    expect([monthBefore('2026-12-05'), monthBefore('2026-01-31')]).toEqual(['2026-11', '2025-12']);
  });
  test('a date or time never breaks at the end of a line; other words may', () => {
    expect(tied('Of 1,034, 22 Dec and 23 Dec, 5:40 PM, in 3 h')).toBe('Of 1,034, 22\u00a0Dec and 23\u00a0Dec, 5:40\u00a0PM, in 3\u00a0h');
    expect([tied('145 of 159 orders'), tied(7), tied(null)]).toEqual(['145 of 159 orders', 7, null]);
  });
  test('a name in capitals is written calmly, a code stays a code', () => {
    expect(['MYNTRA COMBINED', 'ALL PORTAL', 'FLIPKART', 'MYNTRA EXIM', 'AJIO', 'FBF'].map(calm)).toEqual(['Myntra, all accounts', 'All portals', 'Flipkart', 'Myntra EXIM', 'AJIO', 'FBF']);
  });
});

const slot = (more: Partial<Slot>): Slot => ({ id: 's', ist: '', clock: '10:00', cron: '30 4 * * *', enabled: true, revision: 0, cmd: 'sale', name: 'Sale', workflow: 'sale.yml', portal: 'all', ...more });
test('what is still to come is said in minutes only below an hour', () => {
  expect([0, 25, 59, 63, 47 * 60, 72 * 60].map((m) => until(m * 60_000, 0))).toEqual(['now', 'in 25 min', 'in 59 min', 'in 1 h', 'in 47 h', 'in 3 days']);
  expect([...grouped([3, 4, 5], (n) => n % 2)]).toEqual([[1, [3, 5]], [0, [4]]]);
});

describe('the schedule', () => {
  test('the next start follows the day rules of the scheduler', () => {
    expect(nextStart(slot({}), ist('09:00'))).toBe(ist('10:00'));
    expect(nextStart(slot({}), ist('10:00'))).toBe(ist('10:00', '2026-12-24'));
    expect(nextStart(slot({ weekdays: [1] }), ist('09:00'))).toBe(ist('10:00', '2026-12-28'));
    expect(nextStart(slot({ day: 3 }), ist('09:00'))).toBe(ist('10:00', '2027-01-03'));
    expect(nextStart(slot({ enabled: false }), ist('09:00'))).toBeNull();
    // 1:00 AM India time belongs to that India day, though it is still the day before in UTC
    expect(nextStart(slot({ clock: '01:00', weekdays: [3] }), ist('00:30'))).toBe(ist('01:00'));
  });
  test('the days are said in words', () => {
    expect([daysOf(slot({})), daysOf(slot({ day: 3 })), daysOf(slot({ day: 11 })), daysOf(slot({ day: 22 })), daysOf(slot({ weekdays: [3, 6] })), daysOf(slot({ weekdays: [1, 2, 3, 4, 5, 6] }))])
      .toEqual(['Every day', 'On the 3rd', 'On the 11th', 'On the 22nd', 'Wednesday and Saturday', 'Every day except Sunday']);
  });
});

const now = ist('15:40');
const base = (more: Partial<Workspace> = {}): Workspace => ({ at: now, today: ist('00:00'), since: 0, github: 'ok', approvals: [], reports: [], connections: [], schedule: [], runs: [],
  workflows: [{ id: 'sale', name: 'Reports - Daily sale', file: 'sale.yml', marketplace: 'All', status: 'completed', updated: null, action: 'sale', auto: true, fields: {} }], ...more });
const run = (time: string, status: 'completed' | 'failed' | 'running' = 'completed') => ({ id: time, controllable: true, action: 'sale', workflow: 'Reports - Daily sale', marketplace: 'All', status, started: new Date(ist(time)).toISOString(), ended: null, minutes: 3, note: '', url: '' });
const login = (name: string, state: LoginState, more: { checked?: number; connected?: number } = {}) => ({ id: loginId(name), name, state, available: state !== 'ended', detail: '', checked: ist('08:02'), connected: 0, ...more });
describe('the day', () => {
  test('a scheduled working that did not start is named; one that did, runs later or may stay out is not', () => {
    const states = (ws: Workspace) => marksOfDay(ws, now).map((m) => m.state);
    expect(states(base({ schedule: [slot({})] }))).toEqual(['missed']);
    expect(states(base({ schedule: [slot({})], runs: [run('10:01')] }))).toEqual(['done']);
    expect(states(base({ schedule: [slot({ clock: '15:30' })] }))).toEqual([]);                        // 10 minutes late: too early to say
    expect(states(base({ schedule: [slot({ clock: '17:30' })] }))).toEqual(['next']);
    expect(states(base({ schedule: [slot({ ifFailedToday: true }), slot({ enabled: false }), slot({ day: 24 })] }))).toEqual([]);
    expect(states(base({ schedule: [slot({})], since: ist('11:00') }))).toEqual([]);                   // not in the list any more
    expect(states(base({ schedule: [slot({})], github: 'GitHub said 502/502' }))).toEqual([]);         // GitHub did not answer
  });
  test('a run that was run again still belongs to its planned time', () => {
    const again = { ...run('11:00'), asked: new Date(ist('10:00')).toISOString() };
    expect(marksOfDay(base({ schedule: [slot({})], runs: [again] }), now).map((m) => m.state)).toEqual(['done']);
  });
  test('a start that did not come asks for nothing once the working ran later', () => {
    const asks = (ws: Workspace) => needs(ws, undefined, marksOfDay(ws, now), now).map((n) => n.kind);
    expect(asks(base({ schedule: [slot({})] }))).toEqual(['missed']);
    expect(asks(base({ schedule: [slot({})], runs: [run('09:00')] }))).toEqual(['missed']);
    expect(asks(base({ schedule: [slot({})], runs: [run('11:00')] }))).toEqual([]);
    expect(asks(base({ schedule: [slot({})], runs: [run('15:38', 'running')] }))).toEqual([]);
  });
  test('the sentence counts what is on the panel', () => {
    const ws = base({ schedule: [slot({ clock: '17:30' })], runs: [run('09:00'), run('10:00', 'failed'), run('15:38', 'running')] });
    expect(daySentence(marksOfDay(ws, now))).toBe('1 done and 1 failed so far, 1 running now and 1 still to come.');
    expect(daySentence([])).toBe('Nothing has run yet today and nothing more is planned today.');
    expect([5, 13, 18, 2].map(greeting)).toEqual(['Good morning', 'Good afternoon', 'Good evening', 'Good night']);
  });
  test('what needs the owner: approvals first, then ready changes, failures not made good since, and lost logins', () => {
    const failing = base({ runs: [run('14:00', 'failed'), run('09:00')], approvals: [{ id: 'a', action: 'sale', inputs: {}, summary: '', workflow: 'sale.yml', at: 1, expires: now + 1 }, { id: 'old', action: 'sale', inputs: {}, summary: '', workflow: 'sale.yml', at: 1, expires: now - 1 }],
      connections: [login('Myntra FMCC', 'ended'), login('Slikk', 'info'), login('AJIO SRM', 'unsure'), login('AJIO', 'ok'), { name: 'Agent mode phone', available: false, detail: '' }] });
    failing.workflows[0].status = 'failed';
    const ready = { at: now, lively: false, deploys: [], tests: null, items: [{ key: 'pr-1', state: 'ready', title: 'x', kind: 'asked', updated: 1 }, { key: 'pr-2', state: 'live', title: 'y', kind: 'asked', updated: 1 }] } as any;
    expect(needs(failing, ready, [], now).map((n) => n.key)).toEqual(['approval-a', 'pr-1', 'login-myntra_fmcc', 'run-14:00']);
    const fixed = base({ runs: [run('15:00'), run('14:00', 'failed')] });
    expect(needs(fixed, undefined, [], now)).toEqual([]);
    // a phone waits until someone lets it in; one that is in, or blocked, needs nothing
    const phone = { id: 'p1', name: 'Desk', firstSeen: now, lastSeen: now, sent: 0, blocked: false, approved: false, appVersion: null, revision: 1 };
    expect(needs(fixed, undefined, [], now, [phone, { ...phone, id: 'p2', approved: true }, { ...phone, id: 'p3', blocked: true }]).map((n) => n.key)).toEqual(['phone-p1']);
  });
});

describe('a login that ended', () => {
  const stop = (cause: string, time = '14:00') => ({ ...run(time, 'failed'), why: { what: '', cause, affected: '' } });
  const day = (one: ReturnType<typeof stop>, ...logins: ReturnType<typeof login>[]) => { const ws = base({ runs: [one], connections: logins }); ws.workflows[0].status = 'failed'; return needs(ws, undefined, [], now); };
  test('which login a failed run stopped at, by the reason written down for it', () => {
    const by = (name: string, cause: string, state = 'ok') => stoppedBy({ name, state }, stop(cause));
    expect(by('Myntra Ads', 'The Myntra Ads login has ended')).toBe('surely');
    expect(by('Myntra MAIN', 'The Myntra Ads login has ended')).toBe(false);
    expect(by('Myntra DBCC', 'No Myntra login is saved for DBCC')).toBe('surely');
    expect(by('Myntra API EXIM', "OMSGuru's Myntra API token for EXIM has run out")).toBe('surely');
    expect([by('Myntra EXIM', "OMSGuru's Myntra API token for EXIM has run out"), by('OMSGuru', "OMSGuru's Myntra API token for EXIM has run out")]).toEqual([false, false]);
    expect([by('AJIO', "SRM refused the bot's login"), by('AJIO', "AJIO refused the bot's login"), by('AJIO SRM', "AJIO refused the bot's login")]).toEqual([false, 'surely', false]);
    // no account is named: only the accounts known to be signed out
    expect([by('Myntra MAIN', 'A Myntra partner portal login has ended'), by('Myntra FMCC', 'A Myntra partner portal login has ended', 'ended'), by('Myntra Ads', 'A Myntra partner portal login has ended', 'ended')]).toEqual([false, 'maybe', false]);
    // a portal that stumbled for a moment, or something else that went wrong
    expect([by('OMSGuru', 'OMSGuru logged the bot out during the run'), by('Flipkart', "Flipkart's sign-in page failed for a moment"), by('ERP', 'The ERP answered HTTP 500')]).toEqual([false, false, false]);
  });
  test('the workings it stopped stand in its line; once someone has signed in they can run again', () => {
    expect(day(stop('The Myntra Ads login has ended'), login('Myntra Ads', 'ended'))).toMatchObject([{ kind: 'login', id: 'myntra_ads', title: 'Myntra Ads is signed out', detail: 'Daily sale stopped because of it.' }]);
    // it ended after the last look at the logins: the failed run knows better
    expect(day(stop('The Myntra Ads login has ended'), login('Myntra Ads', 'ok'))).toMatchObject([{ kind: 'login', ended: true }]);
    expect(day(stop('The Myntra Ads login has ended'), login('Myntra Ads', 'ended', { connected: now - 60_000 }))).toMatchObject([{ kind: 'failed', login: { name: 'Myntra Ads', is: 'tried' } }]);
    expect(day(stop('The Myntra Ads login has ended'), login('Myntra Ads', 'ok', { connected: now - 60_000, checked: now - 1000 }))).toMatchObject([{ kind: 'failed', login: { name: 'Myntra Ads', is: 'works' } }]);
    // the check that should try the new login never answered: the last thing known counts again
    expect(day(stop('The Myntra Ads login has ended', '09:00'), login('Myntra Ads', 'ended', { connected: now - 20 * 60_000 })).map((n) => n.kind)).toEqual(['login']);
  });
  test('one that runs out soon is said before it does; what signs in by itself or could not be looked at needs nobody', () => {
    expect(day(run('15:00') as any, login('Myntra DBCC', 'soon'), login('Slikk', 'info'), login('ERP', 'unsure')).filter((n) => n.kind === 'login')).toMatchObject([{ id: 'myntra_dbcc', ended: false, title: 'The login of Myntra DBCC runs out soon' }]);
  });
});

describe('the headline figures', () => {
  test('a day with a channel not known is marked and not compared', () => {
    const n = numbers(now), days = [{ date: '2026-12-21', gross: { A: 100 } }, { date: '2026-12-22', gross: { A: 80, B: null } }];
    const sale = (d: typeof days) => headlines({ ...n, sale: { day: '2026-12-22', channels: ['A'], days: d } } as any)[0];
    expect(sale(days)).toMatchObject({ value: '80*', trend: undefined, note: '180 this month' });
    expect(sale([days[0], { date: '2026-12-22', gross: { A: 80 } as any }])).toMatchObject({ value: '80', trend: 'down', note: '20.0% less than the day before. 180 this month' });
  });
  test('nothing pushed yet gives no figure, not a zero', () => {
    const none = Object.fromEntries(Object.keys(numbers(now)).map((k) => [k, null])) as any;
    expect(headlines(none)).toEqual([]);
  });
  test('two months are compared only over what is known in both', () => {
    const month = (m: string, of: (number | null)[]) => of.map((a, i) => ({ date: `2026-${m}-0${i + 1}`, gross: { A: a, B: 10 } }));
    expect(growth(month('12', [30, 30]), month('11', [20, 20]), ['A'])).toBe(50);
    expect(growth(month('12', [30, 30]), month('11', [null, 20]), ['A'])).toBe(50);              // not 200: the first day is not known
    expect(growth(month('12', [30, 30, 30]), month('11', [null, null, 20]), ['A'])).toBeNull();     // too little to compare
    expect(growth(month('12', [30]), [], ['A', 'B'])).toBeNull();
  });
  test('the units named beside a growth are the ones it compares', () => {
    const of = (m: string, xs: (number | null)[]) => xs.map((a, i) => ({ date: `2026-${m}-0${i + 1}`, gross: { FBF: a } }));
    const say = (dec: (number | null)[], nov: (number | null)[]) => insights({ ...numbers(now), sale: { day: `2026-12-0${dec.length}`, channels: ['FBF'], days: [...of('11', nov), ...of('12', dec)] } } as any).find((x) => x.key === 'sale-up');
    expect(say([200, 200, null], [100, 100, 14])!.detail).toBe('400 units from 1 to 2 December, 200 in the same days of November.');   // not 214: 3 Dec is not known yet
    expect(say([200, null, 200], [100, 50, 100])!.detail).toBe('400 units on the 2 known days up to 3 December, 200 in the same days of November.');
  });
  test('all accounts together are the sum of each', () => {
    const { accounts } = numbers(now).myntra_spf!, all = allAccounts(Object.values(accounts)), sum = (f: (a: (typeof accounts)[string]) => number) => Object.values(accounts).reduce((t, a) => t + f(a), 0);
    expect(all.rows).toBe(sum((a) => a.rows));
    expect(all.claims.ELIGIBLE).toEqual({ count: sum((a) => a.claims.ELIGIBLE.count), value: sum((a) => a.claims.ELIGIBLE.value), valued: sum((a) => a.claims.ELIGIBLE.valued!) });
    expect(all.months.map((m) => m.returns)).toEqual(Object.values(accounts)[0].months.map((_, i) => sum((a) => a.months[i]?.returns ?? 0)));
  });
});

describe('one portal out of all numbers', () => {
  const n = numbers(now), of = Object.fromEntries(PORTAL_IDS.map((id) => [id, numbersOf(n, id)])), sum = (all: (number | null | undefined)[]) => all.reduce<number>((a, b) => a + (b ?? 0), 0);
  test('a channel belongs to one portal; one nobody knows is among the others', () => {
    expect(['MYNTRA', 'Myntra DBCC', 'SJIT', 'Flipkart', 'FBF', 'AJIO API', 'Meesho', 'Nykaa Fashion', 'SNAPDEAL', 'SLIKK', 'Something new'].map(portalOf)).toEqual(['myntra', 'myntra', 'myntra', 'flipkart', 'flipkart', 'ajio', 'meesho', 'nykaa', 'snapdeal', 'other', 'other']);
    // the sale sheet counts Amazon, Flex and FBA in one block; the orders know Flex by itself
    expect(['Amazon', 'AZ/FX/FBA', 'AMAZON/FLEX/FBA', 'FBA', 'Amazon SC', 'Amazon SmartConnect WI', 'AMAZON FLEX', 'COCOBLU'].map(portalOf)).toEqual(['amazon', 'amazon', 'amazon', 'amazon', 'flex', 'flex', 'flex', 'cocoblu']);
    expect([calm('Amazon SC'), calm('COCOBLU')]).toEqual(['Amazon Flex', 'Cocoblu']);
  });
  test('every portal has its place and its logo, and Flex and Cocoblu stand under Amazon', () => {
    expect(PORTALS.map((a) => a.portal)).toEqual(PORTAL_IDS);
    expect(readdirSync('web/portals').sort()).toEqual(PORTAL_IDS.map((id) => `${id}.png`).sort());
    // width and height out of each PNG's own header: one size for all
    expect(new Set(PORTAL_IDS.map((id) => { const b = readFileSync(`web/portals/${id}.png`); return `${b.readUInt32BE(16)}x${b.readUInt32BE(20)}`; }))).toEqual(new Set(['512x512']));
    const rows = (id: PortalId) => of[id].day!.sale.rows.map((r) => r.channel);
    expect([rows('amazon'), rows('flex'), rows('cocoblu')]).toEqual([['Amazon', 'Amazon SC', 'COCOBLU'], ['Amazon SC'], ['COCOBLU']]);
    expect(of.flex.sale).toBeNull();                 // counted together with Amazon: not known, not 0
    expect(of.snapdeal.sale).toBeNull();
  });
  test('what failed for all portals without a report of their own is said on each of them', () => {
    const failed = { ...n, return_recon: { ...n.return_recon!, portals: [], missing: [], failed: ['Other channels'] } };
    for (const id of PORTAL_IDS) expect(numbersOf(failed, id).return_recon?.failed, id).toEqual(['myntra', 'flipkart', 'ajio'].includes(id) ? undefined : ['Other channels']);
    expect(PORTAL_IDS.filter((id) => notesOf(['Other channels: 14 have no return AWB'], id).length)).toEqual(PORTAL_IDS.slice(3));
    expect(PORTAL_IDS.filter((id) => notesOf(['Amazon SC: not read'], id).length)).toEqual(['amazon', 'flex']);
  });
  test('money in the bank from someone who is no portal is on no portal\'s page', () => {
    expect(PORTAL_IDS.flatMap((id) => of[id].bank_match?.months.map((m) => m.portal) || [])).not.toContain('OTHERS');
    expect(headlines(of.meesho, 'meesho').find((h) => h.part === 'payments')).toMatchObject({ value: '₹52,000', label: expect.stringMatching(/^Received in the bank/) });
    expect(headlines(of.myntra, 'myntra').find((h) => h.key === 'banked')).toBeUndefined();
  });
  test('nothing in it names another portal', () => {
    const said: Record<PortalId, string> = { myntra: 'myntra|\\bsjit\\b', flipkart: 'flipkart|\\bfbf\\b', ajio: 'ajio', meesho: 'meesho', amazon: 'amazon(?! sc)', flex: 'amazon sc', cocoblu: 'cocoblu', nykaa: 'nykaa', snapdeal: 'snapdeal', other: 'slikk' };
    const names = (id: PortalId) => new RegExp(PORTAL_IDS.filter((x) => x !== id && UNDER[x] !== id).map((x) => said[x]).join('|'), 'i');
    // a note may name two portals at once, and how a run went is said on the tab it belongs to
    const words = (v: unknown, at = ''): string[] => (typeof v === 'string' ? [`${at}: ${v}`] : v && typeof v === 'object' ? Object.entries(v).flatMap(([k, x]) => (k === 'notes' || k.startsWith('run_') ? [] : [`${at}.${k}`, ...words(x, `${at}.${k}`)])) : []);
    for (const id of PORTAL_IDS) {
      const own = Object.fromEntries(Object.entries(of[id]).filter(([, v]) => v !== null));
      expect(words(own).filter((w) => names(id).test(w)), id).toEqual([]);
    }
  });
  test('the portals add up to the whole', () => {
    const each = (f: (x: typeof n) => number | null | undefined) => sum(OWN.map((id) => f(of[id])));
    for (const d of n.sale!.days.slice(-5)) expect(each((x) => sum(Object.values(x.sale?.days.find((y) => y.date === d.date)?.gross || {})))).toBe(sum(Object.values(d.gross)));
    expect(each((x) => x.order_recon?.stuck)).toBe(n.order_recon!.stuck);
    expect(each((x) => sum((x.return_recon?.portals || []).map((p) => p.missing)))).toBe(sum(n.return_recon!.portals.map((p) => p.missing)));
    expect(each((x) => sum((x.day?.sale.rows || []).map((r) => r.now)))).toBe(sum(n.day!.sale.rows.map((r) => r.now)));
    expect(each((x) => toClaim(x)?.count)).toBe(toClaim(n)!.count);
  });
  test('what is known only for all portals together is not known for one, never 0', () => {
    expect(of.myntra.day!.sale.cancelled).toBeNull();
    expect(of.meesho.listings).toMatchObject({ failed: null, unmanaged: null });
    expect(of.myntra.stock).toBeNull();
    // a day a channel was not read stays unknown
    const day = { ...n, sale: { ...n.sale!, channels: ['MYNTRA', 'MEESHO'], days: [{ date: '2026-12-22', gross: { MYNTRA: 5, MEESHO: null } }] } };
    expect(numbersOf(day, 'meesho').sale!.days).toEqual([{ date: '2026-12-22', gross: { MEESHO: null } }]);
    // the list of stuck orders is cut: how many are new in one portal is not known then
    expect(numbersOf({ ...n, order_recon: { ...n.order_recon!, orders: n.order_recon!.orders.slice(0, 5) } }, 'myntra').order_recon!.new).toBeNull();
  });
});

test('every figure, hint and old address leads to a page that is there', () => {
  const n = numbers(now), there = new Set(AREAS.flatMap((a) => a.parts.map((p) => pathOf(a, p))));
  const to = [...headlines(n), ...PORTAL_IDS.flatMap((id) => headlines(numbersOf(n, id), id))].map((h) => h.to).concat(Object.values(MOVED), [n, ...PORTAL_IDS.map((id) => numbersOf(n, id))].flatMap((x, i) => insights(x, i ? PORTAL_IDS[i - 1] : undefined).flatMap((w) => w.to || [])));
  expect(to.length).toBeGreaterThan(40);
  expect(to.filter((t) => !there.has(t) && !/^\/(workings|settings|changes)/.test(t))).toEqual([]);
});

test('a claim without a known order amount has no value, not ₹0', () => {
  expect(worth({ count: 4, value: 0, valued: 0 })).toBe('—');
  expect(worth({ count: 4, value: 0 })).toBe('—');
  expect(worth({ count: 4, value: 1200, valued: 1 })).toBe('₹1,200');
  expect([worth({ count: 0, value: 0, valued: 0 }), worth(undefined)]).toEqual(['₹0', '₹0']);
});

describe('the box', () => {
  const pages = [{ to: '/returns', label: 'Returns', words: 'return rate' }];
  const ask = (text: string, more = {}) => commandsFor(text, { workings: workspace(now).workflows, pages, mayRun: true, mayChange: true, mayAsk: true, ...more }).map((c) => `${c.kind}: ${c.label}`);
  test('a question always comes first; a working or page is offered when its name is typed', () => {
    expect(ask('run vms')).toEqual(['ask: run vms', 'run: Run Myntra VMS report']);
    expect(ask('vms')).toEqual(['ask: vms', 'run: Run Myntra VMS report']);
    expect(ask('returns')[0]).toBe('ask: returns');
    expect(ask('returns')).toContain('page: Open Returns');
    expect(ask('why did the sale fall yesterday')).toEqual(['ask: why did the sale fall yesterday', 'change: why did the sale fall yesterday']);
    expect(ask('stock update chalao')).toContain('run: Run Stock update');
    expect(ask('')).toEqual([]);
  });
  test('nothing is offered that the role may not do', () => {
    expect(ask('run vms', { mayRun: false, mayChange: false, mayAsk: false })).toEqual([]);
    expect(score('zzz', 'Myntra VMS')).toBe(0);
  });
});

describe('one line per phone', () => {
  const now = ist('12:00'), DAY = 86_400_000;
  const sms = (id: string, name: string, days: number, more: Partial<Phone> = {}): Phone => ({ id, name, firstSeen: now - 90 * DAY, lastSeen: now - days * DAY, sent: 5, blocked: false, approved: true, appVersion: null, revision: 1, code: '', model: '', ...more });
  const agent = (id: string, device: string, days: number, more: Partial<PhoneAgent> = {}): PhoneAgent => ({ id, device, createdAt: now - days * DAY, lastSeen: now - days * DAY, revoked: false, code: '', ...more });
  const keys = (r: ReturnType<typeof onePerPhone>) => ({ phones: r.phones.map((p) => p.key), before: r.before.map((p) => p.key) });

  test('the two entries of a phone become one line, by its code and not by its name', () => {
    const { phones, before } = onePerPhone([sms('a', 'Desk', 1, { code: 'K7QM-2XRD', model: 'One 12' }), sms('b', 'Desk', 2, { code: 'H4TN-9WCB' })], [agent('c', 'One 12', 0, { code: 'K7QM-2XRD' })]);
    expect(phones.map((p) => [p.key, p.sms?.id, p.agent?.id, p.model])).toEqual([['a', 'a', 'c', 'One 12'], ['b', 'b', undefined, '']]);
    expect(phones[0].seen).toBe(now);
    expect(before).toEqual([]);
  });
  test('what the same phone left behind stands apart; a second phone in use does not', () => {
    // the real case: the same phone added seven times, five of them switched off
    expect(keys(onePerPhone([sms('new', 'Asha', 0), sms('old', 'asha ', 40), sms('older', 'Asha', 60), sms('other', 'Ravi', 50)], [agent('g1', 'One 12', 1), ...[5, 6, 7, 8, 9].map((d) => agent(`off${d}`, 'One 12', d, { revoked: true })), agent('g2', 'One 12', 12), agent('x', 'Two', 30)])))
      .toEqual({ phones: ['new', 'g1', 'x', 'other'], before: ['off5', 'off6', 'off7', 'off8', 'off9', 'g2', 'old', 'older'] });
    // two seen on the same day may be two phones; one with a code is never taken for a leftover
    expect(keys(onePerPhone([sms('a', 'Asha', 0), sms('b', 'Asha', .5), sms('c', 'Asha', 40, { code: 'H4TN-9WCB' })])).before).toEqual([]);
  });
  test('one that waits comes first, and is never put away', () => {
    expect(keys(onePerPhone([sms('in', 'Asha', 0), sms('wait', 'Asha', 3, { approved: false }), sms('no', 'Asha', 9, { blocked: true })]))).toEqual({ phones: ['wait', 'in', 'no'], before: [] });
    expect(onePerPhone([sms('no', 'Asha', 9, { blocked: true, approved: false })]).phones[0].waiting).toBe(false);
  });
});

describe('the forms', () => {
  const all = actions as unknown as Record<string, Action>;
  test('every input of every working gets a control and words of its own', () => {
    for (const [name, action] of Object.entries(all)) {
      for (const [input, field] of Object.entries(action.fields)) {
        const ask = askFor(input, field);
        expect(ask.label.length, `${name}.${input}`).toBeGreaterThan(1);
        expect(ask.label, `${name}.${input}`).not.toMatch(/^1 =|YYYY/);
        if (ask.kind === 'choice') expect(ask.options.some((o) => o.value === field.default), `${name}.${input}`).toBe(true);
      }
      expect(aboutOf(action), name).not.toMatch(/inputs?:/i);
    }
  });
  test('dates, months, switches and choices are told apart', () => {
    const kind = (action: string, input: string) => askFor(input, all[action].fields[input]).kind;
    expect([kind('sale', 'from'), kind('returns', 'month'), kind('invpush', 'dry_run'), kind('myntrazerotd', 'runner'), kind('codechange', 'request'), kind('myntraexp', 'months'), kind('grouping', 'submit'), kind('mycalc', 'accounts')])
      .toEqual(['date', 'month', 'switch', 'choice', 'long', 'text', 'choice', 'text']);
    expect([plainName('Myntra - Courier OTP'), plainName('Myntra - VMS report'), plainName('Reports - Daily sale'), plainName('OMSGuru - Inventory push', true)]).toEqual(['Myntra courier OTP', 'Myntra VMS report', 'Daily sale', 'Inventory push']);
    expect(inputsOf({ dry_run: '1', accounts: 'MAIN', chat_id: 'secret', from: '' })).toBe('Dry run, Accounts: MAIN');
  });
});

describe('the add-on', () => {
  test('the one to download is new enough for the page', () => {
    expect([before('1.0', '1.1'), before('1.9', '1.10'), before('1.1', '1.1'), before('2.0', '1.9')]).toEqual([true, true, false, false]);
    expect(before(addon.version, NEEDS)).toBe(false);
  });
  test('it may read every portal a person signs in to, a cookie without the "Secure" mark too', () => {
    const may = (address: string) => addon.host_permissions.some((p) => { const [, scheme, host] = /^(.+):\/\/\*\.(.+)\/\*$/.exec(p)!; return scheme === '*' && new URL(address).hostname.endsWith(`.${host}`); });
    for (const id of ['myntra', 'myntra_dbcc', 'myntra_ads']) {
      const { open, cookies, who } = wayOf(id).window!;
      for (const address of [open, cookies, who.from, who.url]) expect([address, may(address)]).toEqual([address, true]);
    }
  });
});

test('a note about a run reads without its number, file ending and pictures', () => {
  expect(noteText('ajio-spf.yml: 22 Dec run 50972650520: ❌ The run failed 🔍 Cause: no report')).toBe('ajio-spf, 22 Dec: The run failed Cause: no report');
  expect(noteText('Reply in English, 24 Dec run 5 is fine.')).toBe('Reply in English, 24 Dec run 5 is fine.');
});

describe('what is worth a look', () => {
  const say = (over: object) => insights({ ...numbers(), ...over } as any);
  test('the most pressing first, and nothing without its figures', () => {
    const all = say({});
    expect(all.map((i) => i.tone)).toEqual([...all].map((i) => i.tone).sort((a, b) => 'bad look good'.indexOf(a) - 'bad look good'.indexOf(b)));
    expect(all.find((i) => i.key === 'stock')!.title).toBe('23 selling sizes out of stock');
    expect(insights(Object.fromEntries(Object.keys(numbers()).map((k) => [k, null])) as any)).toEqual([]);
  });
  test('a day without one packing video says so; a day with few orders does not', () => {
    const vms = (orders: number, seen: number) => say({ vms: { day: '2026-12-23', codes: ['A'], days: [{ date: '2026-12-23', codes: { A: [orders, seen] } }] } }).find((i) => i.key === 'vms');
    expect(vms(205, 0)!.title).toBe('No packing video on 23 Dec');
    expect(vms(100, 50)!.title).toBe('50 orders without a packing video');
    expect(vms(5, 0)).toBeUndefined();
    expect(vms(100, 95)).toBeUndefined();
  });
  test('a wallet that lasts three days or more is no news', () => {
    const ads = (wallet: number) => say({ myntra_ads: { date: '2026-12-23', accounts: [{ name: 'A', wallet, pla_credit: 0, yesterday: { SPEND: 1 }, week: { SPEND: 27_880 }, month: { SPEND: 1 } }] } }).some((i) => i.key === 'wallet');
    expect(ads(413)).toBe(true);
    expect(ads(20_000)).toBe(false);
  });
});
