// Made-up data for `npm run dev` and the tests: no real order, amount, name or account. Runs in Node, never in the page.
import actions from '../../../worker/actions.json' with { type: 'json' };
import { dayStart } from '../lib/format.ts';
import type { Action, Changes, Message, Numbers, Run, Slot, Working, Workspace } from '../lib/types.ts';

const MINUTE = 60_000, HOUR = 60 * MINUTE, DAY = 24 * HOUR;
const iso = (at: number) => new Date(at).toISOString();
const date = (at: number) => iso(at + 5.5 * HOUR).slice(0, 10);
// a fixed "random", so two looks at the page agree
const pick = (seed: number, from: number, to: number) => from + (Math.abs(Math.sin(seed * 12.9898) * 43758.5453) % 1) * (to - from);
const whole = (seed: number, from: number, to: number) => Math.round(pick(seed, from, to));

const NAMES: Record<string, string> = {
  sale: 'Reports - Daily sale', vms: 'Myntra - VMS report', ajiotat: 'AJIO - TAT daily update', ajiospf: 'AJIO - SPF run', myntraspf: 'Myntra - SPF master',
  invpush: 'OMSGuru - Inventory push', invretry: 'OMSGuru - Failed listing retry', morning: 'Reports - Morning', sla: 'Ops - SLA warning', logins: 'Ops - Login check',
  labels: 'Ops - Label check', stock: 'Ops - Stock-out alert', evening: 'Reports - Evening summary', weekly: 'Reports - Weekly review', deadstock: 'Reports - Dead stock',
  listings: 'Ops - Listing health', mis: 'Reports - Monthly MIS', myntratat: 'Myntra - Courier scorecard', fktat: 'Flipkart - TAT daily update', returns: 'Reports - Return analysis',
  ajioads: 'AJIO - Ads TOT gap', myntraotp: 'Myntra - Courier OTP', reports: 'Reports - Morning reports batch', myntrazerotd: 'Myntra - Zero TD', myntraads: 'Myntra - Ads report',
  fkprice: 'Flipkart - Final TP update', fkcalc: 'Flipkart - Calculator', mycalc: 'Myntra - Calculator', stockupdate: 'Ops - Stock update', mastersheet: 'OMSGuru - MasterSheet rebuild',
  portalsale: 'Reports - Portal sale', grouping: 'Myntra - Colour grouping', codechange: 'Agent - Code change (opens a PR)', deploy: 'Dev - Cloudflare deploy',
};
const PLAN: [string, string, Partial<Slot>?][] = [
  ['mastersheet', '01:00'], ['mycalc', '02:00'], ['invpush', '03:00'], ['invpush', '06:00'], ['fkcalc', '07:00', { weekdays: [1] }], ['logins', '08:00'], ['reports', '09:00'], ['invpush', '09:00'],
  ['ajioads', '09:00', { day: 3 }], ['morning', '10:00'], ['stockupdate', '10:00'], ['myntraspf', '10:00'], ['ajiospf', '10:00'], ['myntrazerotd', '10:00'], ['invretry', '10:15'], ['weekly', '10:15', { weekdays: [1] }],
  ['stock', '10:30'], ['myntraotp', '11:00'], ['myntraads', '11:00'], ['myntrazerotd', '11:00', { weekdays: [1, 2, 3, 4, 5, 6] }], ['listings', '11:30'], ['sla', '12:00'], ['invpush', '12:00'],
  ['reports', '12:30', { ifFailedToday: true }], ['invretry', '15:00'], ['sla', '15:00'], ['invpush', '15:00'], ['sale', '15:30'], ['portalsale', '17:30'], ['vms', '17:30'], ['ajiotat', '18:00'],
  ['labels', '18:00'], ['fktat', '18:00'], ['invpush', '18:00'], ['myntratat', '18:30'], ['evening', '20:00'], ['grouping', '20:00'], ['invpush', '21:00'], ['returns', '09:50', { day: 10 }], ['deadstock', '11:00', { day: 1 }],
];
const catalog = actions as unknown as Record<string, Action>;
const file = (a: string) => catalog[a].workflow;
const portal = (name: string) => (/myntra/i.test(name) ? 'Myntra' : /ajio/i.test(name) ? 'AJIO' : /flipkart/i.test(name) ? 'Flipkart' : 'All');
const changed = new Map<string, { enabled: boolean; cron: string; revision: number }>();
const cronOf = (clock: string) => { const [h, m] = clock.split(':').map(Number), t = (h * 60 + m - 330 + 1440) % 1440; return `${t % 60} ${Math.floor(t / 60)} * * *`; };
const clockOf = (cron: string) => { const [m, h] = cron.split(' ').map(Number), t = (h * 60 + m + 330) % 1440; return `${String(Math.floor(t / 60)).padStart(2, '0')}:${String(t % 60).padStart(2, '0')}`; };
const slots = (): Slot[] => PLAN.map(([cmd, clock, more], i) => {
  const id = `${cmd}-${i}`, saved = changed.get(id), cron = saved?.cron || cronOf(clock);
  return { id, cmd, cron, clock: clockOf(cron), ist: '', enabled: saved?.enabled ?? cmd !== 'grouping', revision: saved?.revision || 0, name: NAMES[cmd], workflow: file(cmd), portal: 'all', ...more };
});

const started: Run[] = [];                       // what was started on this page
const rules = new Map<string, boolean>();
let approvals = [
  { id: 'aa11bb22cc33', action: 'invpush', inputs: {}, summary: 'Push the stock you filled in for 8 SKUs to every channel.', workflow: 'inv-push.yml', at: Date.now() - 9 * MINUTE, expires: Date.now() + 5 * HOUR },
];
export function workspace(now = Date.now()): Workspace {
  const today = dayStart(now), runs: Run[] = [];
  slots().forEach((s, i) => {
    const [h, m] = s.clock.split(':').map(Number), at = today + (h * 60 + m) * MINUTE + 20_000, weekday = new Date(today + 5.5 * HOUR).getUTCDay();
    if (at > now || !s.enabled || s.ifFailedToday || s.day || (s.weekdays && !s.weekdays.includes(weekday)) || s.cmd === 'labels') return;
    const minutes = whole(i, 1, 14), over = at + minutes * MINUTE < now, failed = s.cmd === 'myntraads' || (s.cmd === 'invretry' && s.clock === '10:15');
    runs.push({ id: String(5000 + i), controllable: true, action: s.cmd, workflow: NAMES[s.cmd], marketplace: portal(NAMES[s.cmd]), status: !over ? 'running' : failed ? 'failed' : 'completed',
      started: iso(at), ended: over ? iso(at + minutes * MINUTE) : null, minutes: over ? minutes : null, note: over ? (failed ? 'failure' : 'success') : 'in_progress', url: 'https://github.com/',
      ...(failed && over ? { why: { what: 'The run stopped after 2 min', cause: 'The portal asked for a new sign-in, so no report was read', affected: 'Two accounts have no figures for today' } } : {}) });
  });
  runs.unshift(...started.map((r) => (now - Date.parse(r.started) > 40_000 && r.status === 'running' ? { ...r, status: 'completed' as const, ended: iso(Date.parse(r.started) + 40_000), minutes: 1 } : r)));
  runs.sort((a, b) => Date.parse(b.started) - Date.parse(a.started));
  const workflows: Working[] = Object.entries(NAMES).map(([action, name], i) => {
    const last = runs.find((r) => r.action === action);
    return { id: file(action).replace('.yml', ''), name, file: file(action), marketplace: portal(name), status: last?.status || (i % 9 === 8 ? 'none' : 'completed'), updated: last ? last.ended || last.started : i % 9 === 8 ? null : iso(now - (i + 2) * DAY),
      action, auto: !(rules.get(action) ?? !catalog[action].auto), fields: catalog[action].fields };
  });
  return { at: now, today, since: 0, workflows, runs, approvals, schedule: slots(), github: 'ok', reports: [],
    connections: [{ name: 'Myntra MAIN', available: true, detail: 'session saved 21 Dec' }, { name: 'Myntra DBCC', available: true, detail: 'session saved 21 Dec' }, { name: 'Myntra FMCC', available: false, detail: 'no session' }, { name: 'Agent mode phone', available: false, detail: 'last seen yesterday' }] };
}

let messages: Message[] = [
  { id: 'm1', question: 'Which channel fell the most this week?', answer: 'Flipkart fell the most: 412 units this week against 566 last week (down 27%).\n\n• Tuesday was the weakest day, 38 units.\n• Myntra and AJIO both rose.\n\nThree Flipkart styles went out of stock on Monday, which explains most of it.', status: 'completed', created_at: Date.now() - 3 * HOUR, updated_at: Date.now() - 3 * HOUR + 110_000, files: [{ id: 'f1', name: 'channel-week.xlsx', mime: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet', size: 18_400, caption: 'Units per channel and day' }] },
  { id: 'm2', question: 'Are the AJIO pickups late again?', answer: 'Yes, 23 pickups are past their time, 14 of them with one courier.', status: 'completed', created_at: Date.now() - 50 * MINUTE, updated_at: Date.now() - 48 * MINUTE },
];
const sha = 'c0ffee'.padEnd(40, '0');
const changes = (): Changes => ({ at: Date.now(), lively: true, tests: null, deploys: [{ id: '90', title: 'Deploy', state: 'done', started: iso(Date.now() - DAY), ended: iso(Date.now() - DAY + 90_000), url: 'https://github.com/' }], items: [
  { key: 'ask-1', state: 'building', kind: 'asked', title: 'Add the packer name to the video report', request: 'Add the packer name to the video report, next to the AWB.', by: 'Asha', at: Date.now() - 6 * MINUTE, updated: Date.now() - 6 * MINUTE, run: { id: '91', title: '', state: 'running', started: iso(Date.now() - 6 * MINUTE), ended: null, url: 'https://github.com/' } },
  { key: 'pr-12', state: 'ready', kind: 'asked', title: 'Weekly return report by brand', request: 'Every Monday send me the return rate of each brand for last week.', by: 'Asha', at: Date.now() - 5 * HOUR, updated: Date.now() - 4 * HOUR,
    pull: { number: 12, url: 'https://github.com/', sha, summary: 'A new weekly working reads the saved return reports and sends one table: brand, sold, returned, return rate.\n\nIt starts every Monday at 10:15 AM. Nothing is posted on any portal.', files: 6, added: 214, removed: 3, clash: false, checks: { state: 'passed', list: [{ name: 'pytest', url: '', state: 'passed' }, { name: 'app-api', url: '', state: 'passed' }, { name: 'ruff', url: '', state: 'passed' }] } } },
  { key: 'pr-11', state: 'failed', kind: 'fix', title: 'Read the new column of the courier file', at: Date.now() - DAY, updated: Date.now() - DAY, pull: { number: 11, url: 'https://github.com/', sha, summary: 'The courier file has one more column since yesterday.', files: 2, added: 9, removed: 4, clash: false, checks: { state: 'failed', list: [{ name: 'pytest', url: 'https://github.com/', state: 'failed' }, { name: 'ruff', url: '', state: 'passed' }] } } },
  { key: 'pr-9', state: 'live', kind: 'asked', title: 'Stock-out alert also names the warehouse', request: 'Say which warehouse is empty in the stock-out alert.', by: 'Asha', at: Date.now() - 4 * DAY, updated: Date.now() - 3 * DAY, pull: { number: 9, url: 'https://github.com/', sha, summary: 'The alert names the warehouse of each SKU.' } },
  { key: 'ask-2', state: 'not_done', kind: 'asked', title: 'Read competitor prices every hour', request: 'Read competitor prices every hour.', by: 'Asha', at: Date.now() - 6 * DAY, updated: Date.now() - 6 * DAY, note: 'NOT DONE: that site refuses automatic reading', run: null },
] });

export function numbers(now = Date.now()): Numbers {
  const today = dayStart(now), day = (back: number) => date(today - back * DAY), channels = ['MYNTRA', 'AJIO', 'FLIPKART', 'AMAZON', 'MEESHO'];
  const days = Array.from({ length: 48 }, (_, i) => day(48 - i));
  const published = iso(now - 26 * MINUTE);
  const last = days.at(-1)!, codes = ['MAIN', 'DBCC', 'EXIM'];
  const months = ['2026-06', '2026-07', '2026-08', '2026-09', '2026-10', '2026-11'];
  const split = (names: string[], s: number) => names.map((name, i) => { const sold = whole(s + i, 200, 2400), rate = pick(s + i * 3, 12, 38); return { name, sold, returned: Math.round((sold * rate) / 100), rate }; });
  const detail = (s: number) => { const sold = whole(s, 4000, 9000), rate = pick(s + 1, 18, 30); return { sold, returned: Math.round((sold * rate) / 100), rate,
    reasons: ['Size too small', 'Did not like the fabric', 'Size too large', 'Not as pictured', 'Ordered twice'].map((name, i) => ({ name, qty: 420 - i * 71, share: 34 - i * 6 })), brands: split(['Aarohi', 'Nilay', 'Suvarna', 'Tarang'], s + 5),
    categories: split(['Kurta sets', 'Kurtas', 'Dresses'], s + 15), states: split(['Maharashtra', 'Karnataka', 'Delhi', 'Telangana'], s + 25), months: months.map((month, i) => ({ month, sold: 5000 + i * 220, returned: 1200 + i * 30, rate: pick(s + i, 21, 28) })) }; };
  const portals = ['MYNTRA', 'AJIO', 'FLIPKART'].map((p, i) => { const d = detail(40 + i * 9); return { portal: p, sold: d.sold, returned: d.returned, rate: d.rate }; });
  const all = { portal: 'ALL PORTAL', sold: portals.reduce((a, p) => a + p.sold, 0), returned: portals.reduce((a, p) => a + p.returned, 0), rate: 0 };
  all.rate = (all.returned / all.sold) * 100;
  const details = Object.fromEntries([...portals.map((p, i) => [p.portal, detail(40 + i * 9)]), ['ALL PORTAL', { ...detail(80), ...all }]]);
  const account = (s: number) => ({ rows: whole(s, 3000, 9000), not_worked: whole(s, 0, 400), final: { 'Return Received': whole(s + 1, 2000, 6000), Open: whole(s + 2, 90, 420), 'Payment Received': whole(s + 3, 100, 500), 'SPF Accepted': whole(s + 4, 40, 200), 'SPF Paid': whole(s + 5, 20, 160) },
    received_by: { ERP: whole(s, 1000, 4000), OMSGuru: whole(s + 7, 500, 1800), Manual: whole(s + 8, 5, 60) }, claims: { ELIGIBLE: { count: whole(s, 20, 90), value: whole(s, 20_000, 98_000), valued: whole(s, 15, 20) }, 'UPCOMING CLAIM': { count: 31, value: 32_100, valued: 31 }, 'CLAIM DONE': { count: 210, value: 211_400, valued: 210 }, EXPIRED: { count: 12, value: 9_800, valued: 12 }, 'NON ELIGIBLE': { count: 4100, value: 0, valued: 0 } },
    open_age: { '0-15': { count: 120, value: 110_000 }, '16-30': { count: 64, value: 61_000 }, '31-45': { count: 22, value: 20_500 }, '45+': { count: 9, value: 8_100 } }, months: months.map((month, i) => ({ month, returns: 900 + i * 40, received: 780 + i * 20, open: 20 + i * 14 })) });
  const run = (hour: number, minutes: number, ok = true) => ({ ok, started_at: iso(today + hour * HOUR - (today + hour * HOUR > now ? DAY : 0)), minutes, ...(ok ? {} : { error: 'the portal asked for a new sign-in' }) });
  return {
    sale: { day: last, channels, notes: ['MEESHO: 2 orders came after the day closed'], published_at: published, days: days.map((d, i) => ({ date: d, gross: Object.fromEntries(channels.map((c, k) => [c, c === 'MEESHO' && i === 44 ? null : whole(i * 7 + k, 20, 260 - k * 38)])) })) },
    sale_today: { at: iso(Math.max(today, now - 40 * MINUTE)), gross: { MYNTRA: 131, AJIO: 48, FLIPKART: 77, AMAZON: 12, MEESHO: null }, published_at: published },
    vms: { day: last, codes, label_errors: 2, published_at: published, days: days.slice(-24).map((d, i) => ({ date: d, codes: Object.fromEntries(codes.map((c, k) => { const o = whole(i * 3 + k, 40, 190); return [c, [o, Math.round(o * pick(i + k * 11, 0.86, 1))]]; })) })), no_vms: Array.from({ length: 34 }, (_, i) => ({ awb: `TEST${100200 + i * 37}`, code: codes[i % 3], date: day(1 + (i % 3)) })) },
    vms_erp: { codes: [...codes, 'OTHER'], from: day(1), to: day(0), published_at: published, total: { MAIN: [212, 201], DBCC: [96, 92], EXIM: [44, 44], OTHER: [0, 0] }, days: [{ date: day(1), codes: { MAIN: [140, 136], DBCC: [60, 58], EXIM: [30, 30] } }, { date: day(0), codes: { MAIN: [72, 65], DBCC: [36, 34], EXIM: [14, 14] } }], missing_count: 15,
      missing: Array.from({ length: 15 }, (_, i) => ({ awb: `TEST${700100 + i * 53}`, code: codes[i % 2], date: day(i % 2), packed_by: ['Packer one', 'Packer two', 'Packer three'][i % 3], skus: `SKU-${i + 10}-M` })) },
    ajio_tat: { published_at: published, lookup_errors: 0, days: days.slice(-31).map((d, i) => { const orders = whole(i, 60, 160), not = whole(i + 50, 0, 9), pending = i > 27 ? whole(i, 8, 30) : 0; return { date: d, orders, correct: orders - not - pending, not_correct: not, pending }; }),
      couriers: ['Courier A', 'Courier B', 'Courier C'].map((courier, i) => ({ courier, orders: 900 - i * 240, done: 861 - i * 250, pend: 14 - i * 4, due: 18 - i * 3, proc: 7 - i })), pickup_pending: Array.from({ length: 41 }, (_, i) => ({ awb: `TEST${300400 + i * 11}`, courier: `Courier ${'ABC'[i % 3]}`, ready: i % 7 ? day(1 + (i % 4)) : null, over: i < 23 })) },
    ajio_spf: { date: day(0), dry: false, open: 186, open_with_ticket: 61, returns: 5210, received: 4803, open_by_age: [{ age: '0-15', count: 96, value: 92_400 }, { age: '16-30', count: 51, value: 48_800 }, { age: '31-45', count: 27, value: 26_100 }, { age: '45+', count: 12, value: 10_900 }], pickup: { 'PICKED UP': 88, 'NOT PICKED UP': 41, 'PICKUP CANCELLED': 30, 'PICKUP FAILED': 9, 'NO TRACKING': 18 },
      raised: [{ return_order: 'TEST-R-1001', type: 'DELIVERY DISPUTE', amount: 1299, result: 'created', reason: 'Shown as delivered, not received' }, { return_order: 'TEST-R-1002', type: 'NOT DELIVERED', amount: 899, result: 'skipped', reason: 'A ticket is open already' }], replies: [1, 2], soon: { dispute: 4, transit: 11 }, errors: [], published_at: published },
    myntra_spf: { day: day(0), accounts: { MAIN: account(3), DBCC: account(13), EXIM: account(23) }, notes: ['EXIM: one delivery report came late, read again at 12:30 PM'], published_at: published },
    returns: { month: '2026-11', portals: [...portals, all], details, sale: ['2026-11-01', '2026-11-30'], returns: ['2026-11-01', '2026-12-10'], notes: ['AJIO: the reason is not in its file'], published_at: iso(now - 9 * DAY) },
    returns_year: { year: 2026, portals: [...portals.map((p) => ({ ...p, sold: p.sold * 10, returned: p.returned * 10 })), { ...all, sold: all.sold * 10, returned: all.returned * 10 }], details, published_at: iso(now - 9 * DAY) },
    ajio_ads: { from: '2026-04-01', to: day(1), published_at: iso(now - 20 * DAY), months: ['2026-07', '2026-08', '2026-09', '2026-10', '2026-11'].map((month, i) => ({ month, g4: 910_000 + i * 72_000, total: i < 4 ? 27_800 + i * 1900 : null, pct: i < 4 ? 2.9 + i * 0.09 : null, status: i < 4 ? '' : 'charged next month' })) },
    myntra_ads: { date: day(1), published_at: published, checks: ['EXIM: wallet not read'], accounts: ['MAIN', 'DBCC'].map((name, i) => ({ name, fresh: i === 0, wallet: 18_400 - i * 9000, pla_credit: 2_000, yesterday: { SPEND: 3_120 - i * 900, REVENUE: 16_900, ROI: 5.42, UNITS: 19 }, week: { SPEND: 21_400 - i * 5000, REVENUE: 112_800, ROI: 5.27, UNITS: 131 }, month: { SPEND: 66_100 - i * 9000, REVENUE: 341_000, ROI: 5.16, UNITS: 402 } })), styles: { total: 184, pause: 21, pause_spend: 8_240, low_roi: 33, boost: 17 } },
    run_sale: run(15.5, 4), run_vms: run(17.5, 6), run_ajio_tat: run(18, 5), run_ajio_spf: run(10, 11), run_returns: { ...run(9.8, 38), started_at: iso(now - 13 * DAY) }, run_myntra_spf: run(10, 14), run_ajio_ads: null, run_myntra_ads: run(11, 2, false),
  };
}

const PERMISSIONS = ['app.access', 'reports.read', 'workflows.read', 'workflows.run', 'approvals.read', 'approvals.decide', 'analytics.read', 'connections.read', 'phone.manage', 'schedule.read', 'agent.chat', 'agent.tools.read', 'agent.tools.execute', 'users.manage', 'roles.manage', 'agent.manage', 'memory.manage', 'edots.read', 'edots.manage'];
export const owner = { id: 'u1', name: 'Asha Rao', username: 'asha', email: 'asha@example.test', status: 'active' as const, roleId: 'admin', roleName: 'Administrator', revision: 3, permissions: PERMISSIONS };
let session: unknown = process.env.MOCK_SESSION === 'link' ? { link: true } : process.env.MOCK_SESSION === 'out' ? null : { user: owner };
let settings = { model: 'auto', tier: 'smart', order: ['cloudflare', 'openrouter', 'google'], revision: 8, providers: ['anthropic', 'openai', 'google', 'nvidia', 'groq', 'openrouter', 'cloudflare'], tiers: ['smart', 'fast'] };
const roles = [{ id: 'admin', name: 'Administrator', permissions: PERMISSIONS, revision: 1 }, { id: 'operator', name: 'Operator', permissions: PERMISSIONS.slice(0, 6), revision: 2 }, { id: 'viewer', name: 'Viewer', permissions: ['app.access', 'reports.read'], revision: 1 }, { id: 'pending', name: 'Waiting', permissions: [], revision: 1 }];
const people = [{ ...owner }, { ...owner, id: 'u2', name: 'Ravi Shah', username: 'ravi', email: 'ravi@users.edots.invalid', roleId: 'operator', roleName: 'Operator' }, { ...owner, id: 'u3', name: 'New person', username: 'new.person', email: 'new@example.test', roleId: 'pending', roleName: 'Waiting', status: 'pending' }];
const steps = (runId: string) => { const run = workspace().runs.find((r) => r.id === runId), over = run && run.status !== 'running'; const at = (i: number) => iso(Date.now() - (6 - i) * MINUTE);
  return { runId, jobs: [{ name: 'run', state: over ? (run.status === 'failed' ? 'failed' : 'done') : 'running', started: at(0), ended: over ? at(5) : null, steps: ['Set up job', 'Checkout', 'Set up Python', 'Run the working', 'Send the report', 'Post Checkout'].map((name, i) => ({ name, state: over ? (run.status === 'failed' && i === 3 ? 'failed' : run.status === 'failed' && i > 3 ? 'skipped' : 'done') : i < 3 ? 'done' : i === 3 ? 'running' : 'waiting', started: i <= 3 || over ? at(i) : null, ended: i < 3 || over ? at(i + 1) : null })) }] }; };

type Body = Record<string, any> | undefined;
function controls(operation: string, args: Record<string, any>) {
  if (operation === 'workflow.steps') return steps(String(args.runId));
  if (operation === 'rules.list') return { rules: Object.entries(catalog).filter(([a]) => NAMES[a]).map(([action, a]) => ({ action, about: a.about, workflow: a.workflow, usual: Boolean(a.always_ask) || !a.auto, ask: Boolean(a.always_ask) || (rules.get(action) ?? !a.auto), fixed: Boolean(a.always_ask) })) };
  if (operation === 'rules.set') { rules.set(args.action, args.ask); return { saved: true }; }
  if (operation === 'schedule.set') { const s = slots().find((x) => x.id === args.id)!; changed.set(args.id, { enabled: args.enabled, cron: args.cron || s.cron, revision: s.revision + 1 }); return { saved: true, revision: s.revision + 1 }; }
  if (operation === 'change.list') return changes();
  return { done: operation };
}
/** The made-up answer to one request. */
export function answer(method: string, url: string, body: Body): { status: number; value: unknown } {
  const path = url.split('?')[0], ok = (value: unknown) => ({ status: 200, value });
  if (path === '/api/session') {
    if (method === 'POST') { if (body?.password === 'wrong') return { status: 401, value: { error: 'The username or password is not right.' } }; session = { user: owner }; }
    if (method === 'DELETE') session = null;
    return session ? ok(session) : { status: method === 'DELETE' ? 200 : 401, value: { error: 'Sign in to continue.' } };
  }
  if (path === '/api/data') return ok(numbers());
  if (path === '/api/workspace') return ok(workspace());
  if (path === '/api/workflows/run') {
    if (body?.preview) return ok({ preview: true, message: 'Preview only. Nothing was started or changed.' });
    const run: Run = { id: String(8000 + started.length), controllable: true, action: body!.action, workflow: NAMES[body!.action] || body!.action, marketplace: 'All', status: 'running', started: iso(Date.now()), ended: null, minutes: null, note: 'queued', url: 'https://github.com/' };
    started.push(run);
    return ok({ started: file(body!.action), run: run.id });
  }
  if (path === '/api/approvals/decide') { approvals = approvals.filter((a) => a.id !== body!.id); return ok({ started: 'inv-push.yml' }); }
  if (path === '/api/agent/control') return ok(method === 'GET' ? { operations: {}, actions: Object.fromEntries(Object.entries(catalog).filter(([a]) => NAMES[a])), schedule: slots(), times: [...new Set(slots().map((s) => s.cron))].sort() } : controls(body!.operation, body!.args || {}));
  if (path === '/api/agent/chat') {
    if (method === 'POST') messages.push({ id: `m${messages.length + 1}`, question: body!.text, answer: null, status: 'running', created_at: Date.now(), updated_at: Date.now(), run: '5001' });
    if (method === 'DELETE') messages = messages.map((m) => (m.status === 'running' ? { ...m, status: 'failed', answer: 'Stopped.' } : m));
    messages = messages.map((m) => (m.status === 'running' && Date.now() - m.created_at > 20_000 ? { ...m, status: 'completed', answer: 'Here is a made-up answer.', updated_at: Date.now() } : m));
    return ok(method === 'POST' ? { id: 'm', run: '5001' } : { messages });
  }
  if (path === '/api/agent/settings') { if (method === 'PUT') settings = { ...settings, ...body, revision: settings.revision + 1 } as typeof settings; return ok({ settings }); }
  if (path === '/api/agent/keys') return ok({ providers: settings.providers.filter((p) => p !== 'cloudflare'), keys: [{ id: 'k1', provider: 'google', label: 'Main', last4: 'a1b2', position: 0, status: 'limit', restingUntil: Date.now() + HOUR, lastError: 'daily limit reached', lastUsed: Date.now() - HOUR, createdAt: 0 }, { id: 'k2', provider: 'openrouter', label: '', last4: '9f3c', position: 0, status: 'ok', restingUntil: 0, lastError: '', lastUsed: Date.now() - 5 * MINUTE, createdAt: 0 }] });
  if (path.startsWith('/api/agent/models')) return ok({ models: { google: { ids: ['gemini-pro-latest', 'gemini-2.5-flash'], updatedAt: Date.now() }, openrouter: { ids: ['example/free-model'], updatedAt: Date.now() } } });
  if (path === '/api/agent/memory') return ok({ notes: [{ id: 'abc123', kind: 'preference', text: 'Send the sale summary in English, shortest first.', tags: ['sale'], source: 'chat', uses: 12, created: 1766000000, updated: 1766400000 }, { id: 'abc124', kind: 'known_issue', text: 'The courier file sometimes arrives after 11 AM.', tags: [], source: 'watch', uses: 3, created: 1766000000, updated: 1766300000 }], counts: {}, kinds: [] });
  if (path === '/api/admin/users') return ok({ users: people, hasMore: false, page: 0 });
  if (path === '/api/admin/roles') return ok({ roles, permissions: PERMISSIONS });
  if (path === '/api/admin/audit') return ok({ events: [{ id: 'e1', actorId: 'u1', action: 'workflow.run', targetId: 'sale', detail: {}, createdAt: Date.now() - HOUR }, { id: 'e2', actorId: 'u1', action: 'agent.settings', targetId: 'agent', detail: { model: 'auto' }, createdAt: Date.now() - DAY }] });
  if (path === '/api/admin/phones') return ok({ phones: [{ id: 'p1', name: 'Packing desk', firstSeen: 1766000000000, lastSeen: Date.now() - 20 * MINUTE, sent: 412, blocked: false, approved: true, appVersion: '1.0.32', revision: 2 }, { id: 'p2', name: 'New phone', firstSeen: Date.now(), lastSeen: Date.now(), sent: 0, blocked: false, approved: false, appVersion: '1.0.32', revision: 1 }] });
  if (path === '/api/admin/phone-agents') return ok({ agents: [{ id: 'g1', device: 'Office phone', createdAt: 1766000000000, lastSeen: Date.now() - DAY, revoked: false }] });
  return { status: method === 'GET' ? 404 : 200, value: method === 'GET' ? { error: 'Not found.' } : { saved: true } };
}
