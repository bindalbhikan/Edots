// Made-up data for `npm run dev` and the tests: no real order, amount, name or account. Runs in Node, never in the page.
import actions from '../../../worker/actions.json' with { type: 'json' };
import names from '../../../worker/settings.json' with { type: 'json' };
import { loginId, wayOf } from '../../../worker/logins.js';
import { dayStart } from '../lib/format.ts';
import type { Action, Changes, ClaimsDue, Fees, Github, GithubName, Login, LoginState, Message, Numbers, OrdersMaster, Phone, PhoneAgent, BankMatch, Recon, Run, Slot, Working, Workspace } from '../lib/types.ts';

const MINUTE = 60_000, HOUR = 60 * MINUTE, DAY = 24 * HOUR;
const iso = (at: number) => new Date(at).toISOString();
const date = (at: number) => iso(at + 5.5 * HOUR).slice(0, 10);
// a fixed "random", so two looks at the page agree
const pick = (seed: number, from: number, to: number) => from + (Math.abs(Math.sin(seed * 12.9898) * 43758.5453) % 1) * (to - from);
const whole = (seed: number, from: number, to: number) => Math.round(pick(seed, from, to));

const NAMES: Record<string, string> = {
  sale: 'Reports - Daily sale', vms: 'Myntra - VMS report', ajiotat: 'AJIO - TAT daily update', ajiospf: 'AJIO - SPF run', myntraspf: 'Myntra - SPF master',
  invpush: 'OMSGuru - Inventory push', invretry: 'OMSGuru - Failed listing retry', morning: 'Reports - Morning brief', sla: 'Ops - SLA warning', logins: 'Ops - Login check',
  labels: 'Ops - Label check', stock: 'Ops - Stock-out alert', evening: 'Reports - Evening summary', weekly: 'Reports - Weekly review', deadstock: 'Reports - Dead stock', reorder: 'Reports - Reorder list', gst: 'Reports - GST, TCS and TDS',
  orderrecon: 'Ops - Order reconciliation', claimsdue: 'Reports - Claims to raise in time', ordersmaster: 'Reports - Orders master', listings: 'Ops - Listing health', mis: 'Reports - Monthly MIS', myntratat: 'Myntra - Courier scorecard', fktat: 'Flipkart - TAT daily update', returns: 'Reports - Return analysis',
  ajioads: 'AJIO - Ads TOT gap', myntraotp: 'Myntra - Courier OTP', reports: 'Reports - Morning reports batch', myntrazerotd: 'Myntra - Zero TD', myntraads: 'Myntra - Ads report',
  fkprice: 'Flipkart - Final TP update', fkcalc: 'Flipkart - Calculator', mycalc: 'Myntra - Calculator', stockupdate: 'Ops - Stock update', mastersheet: 'OMSGuru - MasterSheet rebuild',
  notices: 'Reports - Penalties and notices',
  returnrecon: 'Reports - Return reconciliation', portalsale: 'Reports - Portal sale', bankmatch: 'Reports - Bank match', grouping: 'Myntra - Colour grouping', codechange: 'Agent - Code change (opens a PR)', deploy: 'Dev - Cloudflare deploy',
};
// made-up orders: the steps, the channels and the list add up, as the working's own do
const STUCK: [string, string, number][] = [
  ['Portal to OMSGuru', 'Bring the order into OMSGuru, then pack it', 2], ['OMSGuru to ERP packing', 'Pack it today, or cancel it', 7],
  ['ERP packing to video', 'Find the parcel and scan it in VMS before it leaves', 5], ['Packing to pickup', 'Ask the courier for the pickup', 9],
  ['Pickup to delivery', 'Ask the courier where it is; raise a lost claim', 14], ['Return to warehouse', 'Look for it in the warehouse; raise a claim if it never came', 31],
];
const orderRecon = () => {
  const channels = ['Myntra MAIN', 'Flipkart', 'Ajio', 'Meesho', 'Amazon', 'Amazon SC', 'COCOBLU', 'Nykaa'], date = (back: number) => new Date(Date.now() + 5.5 * 3_600_000 - back * 86_400_000).toISOString().slice(0, 10);
  const orders = STUCK.flatMap(([, , n], step) => Array.from({ length: n }, (_, i) => ({ step, channel: step === 2 ? channels[0] : channels[i % 5 ? (i + step) % 4 : 4 + ((i / 5 + step) % 4)], order: i % 3 ? `DEMO-${step + 1}${String(i + 1).padStart(4, '0')}-1234567-1234` : `DEMO${step + 1}${String(i + 1).padStart(3, '0')}-1a2b-3c4d-5e6f-7a8b9c0d1e2f`,
    awb: `DEMOAWB${step + 1}${String(i + 1).padStart(4, '0')}`, sku: i % 7 ? `KURTA-ST-AE-${i + 1}-NAVY-M` : `COMBO-KURTA-PALAZZO-DUPATTA-${i + 1}-MUSTARD-XXL`, since: date(70 - step * 6 - i), days: 70 - step * 6 - i, status: step === 5 ? (i % 2 ? 'RETURNED' : 'Shipment delivered back to the shipper, proof of delivery is available') : step === 3 ? 'Shipment Created' : step > 2 ? 'In transit' : 'Ready to ship', courier: step > 2 ? ['Ekart', 'Delhivery', 'BlueDart'][i % 3] : null, scan: step > 2 ? date(6 + i) : null,
    todo: step === 5 && i === 1 ? 'Claim raised, ticket 100234: follow it up' : null, new: i > n - 3 })));
  return { at: new Date().toISOString(), from: date(60), parcels: 8120, stuck: orders.length, late: 34, not_judged: 118, new: orders.filter((o) => o.new).length, steps: STUCK.map(([step, todo, n]) => ({ step, todo, n })),
    channels: channels.map((channel, k) => ({ channel, parcels: [3700, 2400, 1100, 420, 260, 90, 110, 40][k], n: STUCK.map((_, s) => orders.filter((o) => o.step === s && o.channel === channel).length) })), orders,
    notes: ['Meesho: no portal report and OMSGuru does not follow the delivery, so checked only up to packing', 'COCOBLU: its courier has no tracking we can read, so its parcels are not judged'], published_at: new Date().toISOString() };
};
// made-up payouts: one of Myntra never came, one entry of the bank is in no report, and Meesho has no payment report
const bankMatch = (): BankMatch => {
  const months = [0, 1].map((i) => new Date(Date.UTC(new Date().getUTCFullYear(), new Date().getUTCMonth() - 1 - i, 1)).toISOString().slice(0, 7)), none = { payouts: null, paid: null, found: null, missing_count: null, missing: null, soon: null, unknown: null };
  const of = (month: string, lost: number, extra: number) => [
    { month, portal: 'MYNTRA', payouts: 40, paid: 820_000, found: 820_000 - lost, missing_count: lost ? 1 : 0, missing: lost, soon: 0, received: 820_000 - lost + extra, unknown: extra, state: lost && extra ? 'Payout not in the bank, and bank money with no payout' : lost ? 'Payout not in the bank' : extra ? 'Bank has money with no payout' : 'All found' },
    { month, portal: 'FLIPKART', payouts: 21, paid: 410_000, found: 410_000, missing_count: 0, missing: 0, soon: 0, received: 410_000, unknown: 0, state: 'All found' },
    { ...none, month, portal: 'AJIO', received: 96_000, state: 'Payment report missing or not whole' }, ...Object.entries({ MEESHO: 52_000, AMAZON: 18_400, NYKAA: 7_250, SNAPDEAL: 1_120, SLIKK: 960, OTHERS: 30_000 }).map(([portal, received]) => ({ ...none, month, portal, received, state: portal === 'OTHERS' ? 'Not a portal' : 'No payout report, received only' }))];
  return { from: `${months[1]}-01`, to: `${months[0]}-28`, months: [...of(months[1], 0, 0), ...of(months[0], 18_250.4, 912.5)], check_count: 2,
    check: [{ date: `${months[0]}-14`, portal: 'MYNTRA', account: 'MAIN', kind: 'Prepaid', ref: 'DEMOUTR0014', amount: 18_250.4, in_bank: false, todo: 'Look for it in the bank statement by its UTR; if it never came, ask the portal' },
      { date: `${months[0]}-20`, portal: 'MYNTRA', account: '', kind: '', ref: '118', amount: 912.5, in_bank: true, todo: "Find what it is for: the portal's payment report does not have it" }],
    notes: [`Ajio: no payment report of ${months[0]}, its bank entries are not checked`], file: 'https://drive.google.com/file/d/demo/view', published_at: new Date().toISOString() };
};
// made-up orders: the months add up to the total, and one of the portals has not been made yet
const ordersMaster = (portal: string, size: number): OrdersMaster => {
  const months = ['APR-26', 'MAY-26', 'JUN-26', 'JUL-26', 'AUG-26', 'SEP-26', 'OCT-26', 'NOV-26', 'DEC-26'];
  const line = (section: string, name: string, of: number, money = false) => { const values = months.map((_, i) => Math.round(size * of * (1 + (i % 4) / 10))); return { section, name, money, values, total: values.reduce((a, b) => a + b, 0) }; };
  const parts = [line('ORDERS', 'CANCELLED BEFORE DISPATCH', 60), line('ORDERS', 'RTO', 110), line('ORDERS', 'DELIVERED', 640), line('ORDERS', 'CUSTOMER RETURN', 230), line('ORDERS', 'IN TRANSIT', 20)];
  const sum = (of: number[][]) => months.map((_, i) => of.reduce((a, v) => a + v[i], 0)), all = sum(parts.map((p) => p.values));
  return { portal, date: new Date().toISOString().slice(0, 10), year: '2026-27', months, notes: portal === 'MYNTRA' ? ['Myntra DBCC: only the saved months, orders to Nov 2026'] : [], published_at: new Date().toISOString(),
    files: [{ year: '2026-27', file: 'https://drive.google.com/file/d/demo1/view' }, { year: '2025-26', file: 'https://drive.google.com/file/d/demo2/view' }],
    rows: [{ section: 'ORDERS', name: 'TOTAL ORDERS', money: false, values: all, total: all.reduce((a, b) => a + b, 0) }, ...parts,
      line('OUR STATUS', 'CANCEL RECEIVED', 0), line('OUR STATUS', 'RTO RECEIVED', 104), line('OUR STATUS', 'RTO NOT RECEIVED', 4), line('OUR STATUS', 'RETURN RECEIVED', 214), line('OUR STATUS', 'RETURN NOT RECEIVED', 9),
      line('OUR STATUS', 'NOT RECEIVED: DELIVERED BACK, NOT IN THE ERP', 5), line('OUR STATUS', 'NOT RECEIVED: LOST ON THE WAY BACK', 8),
      line('PAYMENT', 'DELIVERED: PAID', 610), line('PAYMENT', 'DELIVERED: UNPAID', 3), line('AMOUNT', 'NET RECEIVED FROM PORTAL', 236_000, true), line('AMOUNT', 'UNPAID, SHOULD GET', 1_400, true),
      line('CLAIMS', 'TO CLAIM NOW: PAYMENT (PIECES)', 1), line('CLAIMS', 'TO CLAIM NOW: PAYMENT (KNOWN AMOUNT)', 200, true), line('CLAIMS', 'TO CLAIM NOW: NOT RECEIVED (PIECES)', 2), line('CLAIMS', 'TO CLAIM NOW: NOT RECEIVED (KNOWN AMOUNT)', 900, true),
      line('PROFIT / LOSS', 'TOTAL PROFIT', 48_000, true), line('PROFIT / LOSS', 'TOTAL LOSS', -21_000, true), line('PROFIT / LOSS', 'NET PROFIT / LOSS', 27_000, true)] };
};
const PLAN: [string, string, Partial<Slot>?][] = [
  ['mastersheet', '01:00'], ['mycalc', '02:00'], ['invpush', '03:00'], ['invpush', '06:00'], ['fkcalc', '07:00', { weekdays: [1] }], ['logins', '08:00'], ['reports', '09:00'], ['invpush', '09:00'],
  ['ajioads', '09:00', { day: 3 }], ['morning', '10:00'], ['stockupdate', '10:00'], ['myntraspf', '10:00'], ['ajiospf', '10:00'], ['myntrazerotd', '10:00'], ['invretry', '10:15'], ['weekly', '10:15', { weekdays: [1] }],
  ['stock', '10:30'], ['myntraotp', '11:00'], ['myntraads', '11:00'], ['notices', '11:00'], ['myntrazerotd', '11:00', { weekdays: [1, 2, 3, 4, 5, 6] }], ['listings', '11:30'], ['orderrecon', '11:30'], ['sla', '12:00'], ['claimsdue', '12:00'], ['ordersmaster', '13:00'], ['invpush', '12:00'],
  ['reports', '12:30', { ifFailedToday: true }], ['invretry', '15:00'], ['sla', '15:00'], ['invpush', '15:00'], ['sale', '15:30'], ['portalsale', '17:30'], ['vms', '17:30'], ['ajiotat', '18:00'],
  ['labels', '18:00'], ['fktat', '18:00'], ['invpush', '18:00'], ['myntratat', '18:30'], ['bankmatch', '19:00'], ['evening', '20:00'], ['grouping', '20:00'], ['invpush', '21:00'], ['returnrecon', '21:00'], ['returns', '09:50', { day: 10 }], ['deadstock', '11:00', { day: 1 }], ['reorder', '11:00', { weekdays: [1] }], ['gst', '11:00', { day: 7 }], ['gst', '15:30', { day: 8 }],
  // the rest of the day: what runs every hour or two
  ...['invpush', 'myntraotp', 'sla', 'invretry'].flatMap((cmd) => ['04:30', '07:30', '08:30', '10:30', '12:30', '13:30', '14:30', '16:30', '18:30'].map((clock): [string, string] => [cmd, clock])),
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

const woke = Date.now();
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
      ...(failed && over ? { why: { what: 'The run stopped after 2 min', cause: s.cmd === 'myntraads' ? 'The Myntra Ads login has ended' : 'The portal answered with an error page three times', affected: 'Two accounts have no figures for today' } } : {}) });
  });
  runs.unshift(...started.map((r) => (now - Date.parse(r.started) > 40_000 && r.status === 'running' ? { ...r, status: 'completed' as const, ended: iso(Date.parse(r.started) + 40_000), minutes: 1 } : r)));
  runs.sort((a, b) => Date.parse(b.started) - Date.parse(a.started));
  const workflows: Working[] = Object.entries(NAMES).map(([action, name], i) => {
    const last = runs.find((r) => r.action === action);
    return { id: file(action).replace('.yml', ''), name, file: file(action), marketplace: portal(name), status: last?.status || (i % 9 === 8 ? 'none' : 'completed'), updated: last ? last.ended || last.started : i % 9 === 8 ? null : iso(now - (i + 2) * DAY),
      action, auto: !(rules.get(action) ?? !catalog[action].auto), fields: catalog[action].fields };
  });
  return { at: now, today, since: 0, workflows, runs, approvals, schedule: slots(), github: 'ok', reports: [{ id: 'sale', name: 'Sale report', updated: iso(now - 9 * HOUR), notes: [] }, { id: 'vms', name: 'Myntra VMS', updated: iso(now - 6 * HOUR), notes: ['FMCC: the courier file was not there.'] }],
    connections: [...looked().map(({ id, name, state, detail, checked, connected }) => ({ id, name, state, available: state !== 'ended', detail, checked, connected })), { name: 'Agent mode phone', available: false, detail: `last seen ${iso(now - 20 * HOUR)} · for Myntra buyer pages` }] };
}

// Portal logins in every state a person can meet. A look at one takes a few seconds here, and then it works.
const SECONDS = process.env.VITEST ? 0 : 6;
const login = (name: string, state: LoginState, detail = '', todo = '', more: Partial<Login> = {}): Login => { const id = loginId(name), { window, secrets } = wayOf(id); return { id, name, state, detail, todo, checked: Date.now() - 5 * HOUR, connected: 0, by: '', ...(window ? { window } : {}), ...(secrets ? { secrets } : {}), ...more }; };
const sampleLogins = () => [
  login('Myntra MAIN', 'ok'), login('Myntra DBCC', 'soon', 'runs out on 25 Dec, 9:10 AM', 'Press Connect beside Myntra DBCC on the dashboard (Settings > Connections)'), login('Myntra FMCC', 'ok', '', '', { connected: Date.now() - 3 * DAY, by: 'Asha' }), login('Myntra EXIM', 'ok'),
  login('Myntra API MAIN', 'ok'), login('Myntra API EXIM', 'ended', "OMSGuru's Myntra API token for EXIM has run out", 'Reconnect the EXIM Myntra channel in OMSGuru (its channel settings), so OMSGuru gets a new token'), login('Myntra Ads', 'ended', 'The Myntra Ads login has ended', 'Press Connect beside Myntra Ads on the dashboard (Settings > Connections)'),
  login('OMSGuru', 'ok'), login('AJIO', 'ok'), login('AJIO SRM', 'unsure', 'ReadTimeout after 60 s'), login('Flipkart', 'ok'), login('ERP', 'ended', "The ERP refused the bot's login", 'Check that ERP_USERNAME / ERP_PASSWORD / ERP_USER_TOKEN (GitHub secrets and .env) still work'), login('Slikk', 'info', 'signs in by SMS code with its next run'),
];
let logins = sampleLogins();
const looks = new Map<string, number>();
/** As they were at the start, for the next test. */
export const freshLogins = () => { logins = sampleLogins(); looks.clear(); };
function looked() {
  for (const [id, at] of looks) if (Date.now() - at >= SECONDS * 1000) { looks.delete(id); logins = logins.map((l) => (l.id === id ? { ...l, checked: Math.max(Date.now(), l.connected + 1), ...(l.state === 'info' || (l.state === 'ended' && !l.window) ? {} : { state: 'ok', detail: '', todo: '' }) } : l)); }
  return logins;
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

// The figures below have the shape of real ones (how many channels, gaps, long names, lists of hundreds): a page that only
// ever saw five neat rows hides its faults. Every value and name is made up.
export function numbers(now = Date.now()): Numbers {
  const today = dayStart(now), day = (back: number) => date(today - back * DAY), published = iso(now - 26 * MINUTE), daysBack = (n: number) => Array.from({ length: n }, (_, i) => day(n - i));
  const row = <T>(n: number, one: (i: number) => T) => Array.from({ length: n }, (_, i) => one(i));
  const sizes: Record<string, number> = { AMAZON: 18, COCOBLU: 11, MEESHO: 46, AJIO: 64, FLIPKART: 118, FBF: 52, MYNTRA: 372, 'MYNTRA EXIM': 7, SJIT: 151, NYKAA: 3, SLIKK: 2 }, channels = Object.keys(sizes);
  const sold = daysBack(52), last = sold.at(-1)!;
  // a channel nobody read yet, and one day a source did not answer: not known, never 0
  const unknown = (c: string, i: number) => (c === 'SLIKK' && i < 20) || (c === 'MEESHO' && i === 44) || (c === 'NYKAA' && i === 12);
  const codes = ['MAIN', 'DBCC', 'FMCC', 'EXIM'], packed = [118, 74, 21, 6], packers = ['Packer one', 'Packer two', 'Packer three'];
  const months = ['2026-06', '2026-07', '2026-08', '2026-09', '2026-10', '2026-11', '2026-12'], awb = (n: number) => `TEST${String(2_000_000_000 + n * 7919).slice(0, 10)}`;
  const split = (names: string[], seed: number) => names.map((name, i) => { const units = whole(seed + i, 90, 3400), rate = pick(seed + i * 3, 9, 41); return { name, sold: units, returned: Math.round((units * rate) / 100), rate }; }).sort((a, b) => b.sold - a.sold);
  const why = ['Size or fit issue, too small', 'Did not like the fabric or the colour', 'Size or fit issue, too large', 'Quality is not as expected for the price', 'Product looks different from the picture shown', 'Ordered more than one to choose from', 'Received damaged', 'Arrived late'];
  const states = ['-', 'Maharashtra', 'Karnataka', 'Uttar Pradesh', 'Telangana', 'Delhi', 'Tamil Nadu', 'West Bengal'];
  const PORTALS: [string, number, number, number, number][] = [['MYNTRA MAIN', 7, 6, 8, 11], ['MYNTRA DBCC', 5, 4, 8, 11], ['MYNTRA FMCC', 2, 3, 8, 11], ['MYNTRA EXIM', 1, 1, 0, 1], ['FLIPKART', 4, 5, 1, 10], ['AJIO', 3, 4, 1, 11], ['MYNTRA COMBINED', 7, 7, 8, 11], ['ALL PORTAL', 7, 7, 8, 11]];
  const portals = (times: number) => {
    const own = PORTALS.slice(0, 6).map(([portal], i) => { const units = [11_840, 6_210, 940, 36, 4_020, 2_180][i] * times, rate = [27.4, 25.1, 31.8, 22.2, 19.6, 33.7][i]; return { portal, sold: units, returned: Math.round((units * rate) / 100), rate }; });
    const all = (portal: string, of: typeof own) => { const units = of.reduce((a, p) => a + p.sold, 0), back = of.reduce((a, p) => a + p.returned, 0); return { portal, sold: units, returned: back, rate: (back / units) * 100 }; };
    return [...own, all('MYNTRA COMBINED', own.slice(0, 4)), all('ALL PORTAL', own)];
  };
  const details = (times: number, year: boolean) => Object.fromEntries(portals(times).map((p, k) => { const [, brands, categories, places, long] = PORTALS[k], back = p.returned; return [p.portal, { sold: p.sold, returned: back, rate: p.rate,
    reasons: p.portal === 'MYNTRA EXIM' ? [] : why.map((name, i) => { const part = [27, 21, 16, 12, 9, 7, 5, 3][i]; return { name, qty: Math.round((back * part) / 100), share: part }; }),
    brands: split(['Aarohi', 'Nilay', 'Suvarna', 'Tarang', 'Meghna', 'Kavya', 'Ira'].slice(0, brands), k * 9 + 5), categories: split(['Kurta sets', 'Kurtas', 'Dresses', 'Tops', 'Co-ords', 'Sarees', 'Dress material'].slice(0, categories), k * 9 + 15),
    states: split(states.slice(0, places), k * 9 + 25), months: year ? row(long, (i) => ({ month: `2026-${String(i + 1 + 11 - long).padStart(2, '0')}`, sold: 9000 + i * 220, returned: 2100 + i * 60, rate: pick(k * 5 + i, 21, 31) })) : [{ month: '2026-11', sold: p.sold, returned: back, rate: p.rate }] }]; }));
  const account = (rows: number, expired: boolean) => { const part = (p: number) => Math.round(rows * p), claim = (count: number, known: number) => ({ count, value: known * 1043, valued: known }), open = part(0.041); return { rows, not_worked: part(0.052),
    final: { 'Return Received': part(0.861), Open: open, 'Payment Received': part(0.052), 'SPF Accepted': part(0.013), 'SPF Paid': part(0.021) }, received_by: { ERP: part(0.52), OMSGuru: part(0.33), Manual: part(0.011) },
    claims: { ELIGIBLE: claim(part(0.0031), part(0.0024)), WAITING: claim(part(0.0012), part(0.0012)), 'UPCOMING CLAIM': claim(part(0.0088), part(0.0088)), 'CLAIM DONE': claim(part(0.035), part(0.035)), ...(expired ? { EXPIRED: claim(part(0.002), 0) } : {}), 'NON ELIGIBLE': claim(part(0.9498), 0) },
    open_age: rows ? Object.fromEntries([['0-30', 0.62], ['31-60', 0.21], ['61-120', 0.12], ['120+', 0.05]].map(([k, p]) => [k, { count: Math.round(open * Number(p)), value: Math.round(open * Number(p)) * 1010 }])) : {},
    months: rows ? months.map((month, i) => ({ month, returns: part(0.1) + i * 40, received: Math.max(0, part(0.1) + i * 40 - i * i * 9 - 4), open: i * i * 8 })) : [] }; };
  const tat = daysBack(45).map((d, i) => {
    const orders = whole(i, 54, 168), ours = i < 24 ? Math.round(orders * pick(i + 3, 0.2, 0.7)) : 0, open = i === 44 ? Math.round(orders * 0.6) : i === 43 ? 9 : 0, rest = orders - ours - open, correct = Math.min(rest, whole(i + 7, 0, 5)), noTime = Math.min(rest - correct, whole(i + 9, 0, 6));
    return { date: d, orders, on_time: orders - ours - (i === 44 ? open : 0), late: ours, not_processed: i === 44 ? open : 0, picked: orders - open, pickup_overdue: i > 41 ? 4 : 0, correct, not_correct: rest - correct - noTime + ours, pending: open, ours, same_day: correct + Math.round((rest - correct - noTime) * 0.94), no_time: noTime };
  });
  const recon = (portal: string, seed: number): Recon => {
    const orders = row(seed === 3 ? 7 : 180, (i) => ({ account: seed === 1 ? codes[i % 3] : '', order: `TEST-ORDER-${seed}${10_000 + i}-123456`, sku: `KS-ST-AE-${1200 + i}-RED-M`, date: day(60 + i * 2), problem: i % 5 ? 'Not paid' : i % 2 ? 'Short paid' : 'Charged more than return fee', amount: Math.round(90_000 / (i + 90)), estimated: Boolean(i % 5), last: seed === 3 || i % 4 === 0 ? null : day(4 - (i % 7)) })), amount = orders.reduce((a, o) => a + o.amount, 0);
    const lost = seed === 1 ? [{ account: 'MAIN', day: day(200), count: 132, amount: 45_394 }, { account: 'MAIN', day: day(199), count: 80, amount: 27_446 }] : [], sum = lost.reduce((a, d) => a + d.amount, 0);
    return { portal, date: day(3), paid_to: day(24), published_at: iso(now - 3 * DAY), left_out: seed === 3 ? 214 : 0, left_out_months: seed === 3 ? 'Apr-26, May-26' : '', file: 'https://drive.google.com/', orders,
      claim: { count: orders.length + (seed === 2 ? 4 : 0), valued: orders.length, amount, estimated: orders.filter((o) => o.estimated).length },
      ...(seed === 3 ? { window: null } : { window: 7, late: { count: 96, valued: 96, amount: 61_200 }, undated: { count: 45 + (seed === 2 ? 4 : 0), valued: 45, amount: orders.filter((o) => !o.last).reduce((a, o) => a + o.amount, 0) } }), missing: { count: lost.reduce((a, d) => a + d.count, 0), valued: lost.reduce((a, d) => a + d.count, 0), amount: sum, days: lost },
      problems: [{ name: 'Not paid', todo: 'Ask portal for payment', count: 144, valued: 140, amount: 71_204 }, ...(seed === 1 ? [{ name: 'Not paid, payout missing', todo: 'Check the payout in the portal first', count: 212, valued: 212, amount: sum }] : []), { name: 'Charged more than return fee', todo: 'Raise payment ticket', count: 18, valued: 18, amount: 9_120 }, { name: 'Not dispatched in 7 days', todo: 'Dispatch or cancel', count: 3, valued: 0, amount: null }],
      months: months.map((month, i) => ({ month, should: 2_400_000 - i * 9000, received: 2_391_000 - i * 9500, claim: Math.round(amount / 7), late: seed === 3 ? 0 : 8740, missing: i ? 0 : sum, not_due: i > 5 ? 900 : 0, orders: 13_000 + i * 90 })) };
  };
  const claimsDue = (): ClaimsDue => {
    const orders = ['MYNTRA', 'FLIPKART'].flatMap((portal, k) => row(k ? 4 : 23, (i) => ({ portal, account: k ? '' : codes[i % 3], order: `TEST-ORDER-C${k}${1000 + i}`, sku: `KS-${1300 + i}-BLU-L`, date: day(30 + i), problem: i % 3 ? 'Not paid' : 'Charged more than return fee', amount: 640 - i * 11, estimated: Boolean(i % 3), last: day(-Math.floor(i / 4)), guess: Boolean(i % 3), new: i > 18 })));
    return { date: day(0), days: 7, orders, failed: { 'MYNTRA DBCC': 'the portal asked for a new sign-in' }, notes: [], file: 'https://drive.google.com/', published_at: iso(now - 2 * HOUR),
      portals: ['MYNTRA', 'FLIPKART'].map((portal) => { const mine = orders.filter((o) => o.portal === portal); return { portal, count: mine.length, amount: mine.reduce((a, o) => a + o.amount, 0), estimated: mine.filter((o) => o.estimated).length, first: mine[0].last, new: mine.filter((o) => o.new).length, paid_to: day(0) }; }) };
  };
  const fee = (portal: string, seed: number): Fees => {
    const judged = seed < 3, list = row(seed === 2 ? 19 : 0, (i) => ({ account: '', order: `TEST-ORDER-F${20_000 + i}`, sku: `KS-${1200 + i}-RED-M`, date: day(50 + i), why: i % 4 ? 'Commission' : 'Commission + Fixed fee', amount: Math.round(900 / (i + 2)) / 10 }));
    return { portal, date: day(3), published_at: iso(now - 3 * DAY), judged, from: day(110), to: day(24), orders: 6200, checked: judged ? 3100 : 0, no_rate: judged ? 3100 : 0, file: 'https://drive.google.com/', list, over: { count: list.length, amount: list.reduce((a, o) => a + o.amount, 0) },
      months: months.slice(-3).map((month, i) => ({ month, orders: 2000 + i * 90, checked: judged && i ? 1500 : 0, over: i ? list.length : 0, commission_pct: 11.4 + seed, fees_order: judged ? 31.5 : 0 })),
      extras: seed === 1 ? [{ name: 'Extra amount per order (commission_discount)', orders: 940, amount: 4700, from: day(70), to: day(40) }, { name: 'Royalty / other forward charges', orders: 610, amount: 3900, from: day(110), to: day(24) }] : seed === 2 ? [{ name: 'Franchise fee', orders: 810, amount: 16_400, from: day(110), to: day(24) }] : [] };
  };
  const ago = (back: number) => { const [y, m] = day(0).split('-').map(Number), k = y * 12 + m - 1 - back; return `${Math.floor(k / 12)}-${String((k % 12) + 1).padStart(2, '0')}`; };
  const run = (hour: number, minutes: number, ok = true) => ({ ok, started_at: iso(today + hour * HOUR - (today + hour * HOUR > now ? DAY : 0)), minutes, ...(ok ? {} : { error: 'the portal asked for a new sign-in' }) });
  return {
    day: { at: iso(Math.max(today, woke - 40 * MINUTE, ...started.filter((r) => r.action === 'sla' && now - Date.parse(r.started) > 40_000).map((r) => Date.parse(r.started)))), sale: { against: day(7), cancelled: 14, rows: ([['FLIPKART', 88, 71], ['Myntra MAIN', 41, 52], ['MYNTRA DRESSBERRY CC', 26, 24], ['AJIO API', 31, 44], ['MEESHO', 19, 12], ['Amazon', 9, 7], ['Amazon SC', 5, 6], ['COCOBLU', 4, 2], ['Nykaa', 6, 0]] as [string, number, number][]).map(([channel, now, before]) => ({ channel, now, before })) },
      due: [{ channel: 'FLIPKART', over: 4, today: 21 }, { channel: 'Myntra MAIN', over: 0, today: 12 }, { channel: 'Amazon SC', over: 2, today: 1 }], notes: [] },
    stock: { date: day(0), days: 14, cover: 3, out: 23, low: 17, lost: 31.4, styles_count: 44, published_at: iso(today + 10.6 * HOUR), styles: row(12, (i) => ({ style: `COORD-AE-${i + 1}-N${10 + i}`, per_day: Math.round(90 / (i + 2)) / 10, sizes: [{ size: 'M', stock: 0 }, { size: 'L', stock: i % 3 }, ...(i % 2 ? [{ size: 'XL', stock: 4 }] : [])] })) },
    myntra_tat: { from: day(8), to: day(2), orders: 1312, late: 118, ours: 37, couriers: [{ courier: 'ML', orders: 902, late: 61, ours: 20 }] },
    flipkart_tat: { at: iso(now - 20 * HOUR), from: day(7), to: day(1), orders: 1420, left: 1391, no_time: 9, ours: 4, courier: 16, tat_pct: 98.6, waiting: 27, not_processed: 6, failed: 0 },
    listings: { at: iso(now - 26 * HOUR), listings: 41230, not_listed: 312, over: 4, capped: 11, failed: 90, failed_tab: 12, unmanaged: 5021, days: 7, channels: [{ channel: 'MEESHO', not_listed: 201 }] },
    labels: { at: iso(now - 20 * HOUR), since: day(2), printed: 610, cancelled: 3, not_rts: 8, no_label: 1 },
    deadstock: { date: day(20), days: 90, dead: 184, dead_units: 2210, slow: 96, slow_units: 5120 },
    gst: { month: day(30).slice(0, 7), published_at: iso(now - 3 * DAY), missing: ['Snapdeal GSTR file', 'Myntra EXIM GSTR RT'], notes: ['AJIO check: 1,204 of 1,206 invoices agree with the portal\u2019s GST report'],
      portals: ([['FLIPKART', 910_400, 402_300, 2540, 508], ['MYNTRA', 1_640_250, 731_900, 4980, 902], ['AJIO', 420_800, 131_200, null, 421], ['MEESHO', 233_100, 80_600, null, null], ['NYKAA', 104_500, 6_900, 488, null], ['AMAZON', 8_100, 2_600, 28, null]] as [string, number, number, number | null, number | null][])
        .map(([portal, sale, returns, tcs, tds]) => ({ portal, sale, returns, net: sale - returns, tax: Math.round((sale - returns) * 0.05), tcs, tds, complete: true, file: true } as import('../lib/types.ts').Gst['portals'][number])).concat({ portal: 'SNAPDEAL', sale: null, returns: null, net: null, tax: null, tcs: null, tds: null, complete: false, file: false }),
      states: [{ state: 'Gujarat', net: 1_702_300, igst: 68_900, cgst: 8_107, sgst: 8_107 }, { state: 'Karnataka', net: 159_350, igst: 5_120, cgst: 1_424, sgst: 1_424 }],
      others: [{ name: 'EXAMPLE TRADING', net: 21_300, tax: 1_065 }], transfers: { invoices: 14, value: 96_400 } },
    reorder: { date: day(1), days: 30, lead: 15, cover: 30, pieces: row(48, (i) => 3 * (240 - i * 4)).reduce((a, b) => a + b, 0), skus: 144, out: 48, styles_count: 48, published_at: iso(now - 22 * HOUR), notes: ['Enough for 15 days of making and 30 days of sale after it, at the pace of the last 30 days'],
      styles: row(48, (i) => ({ style: `COORD-AE-${i + 1}-N${10 + i}`, pieces: 3 * (240 - i * 4), per_day: Math.round(240 - i * 4) / 10, sizes: ['M', 'L', 'XL'].map((size, k) => ({ size, make: 240 - i * 4, stock: k * 6 })) })) },
    myntra_payment: { month: day(30).slice(0, 7), accounts: { MAIN: { total: 1_835_291 }, DBCC: { total: 611_020 } }, failed: {} },
    brief: { date: day(1), against: day(8), published_at: iso(Math.max(today, Math.min(now, today + 10 * HOUR + 2 * MINUTE))), rows: ([['FLIPKART', 195, 183, 21], ['Myntra MAIN', 96, 97, 9], ['AJIO', 34, 84, 5], ['MEESHO', 43, 30, 2]] as [string, number, number, number][]).map(([channel, sold, before, cancelled]) => ({ channel, sold, before, cancelled })),
      due: { orders: 41, over: 6 }, failed: ['Myntra - Ads'], drops: ['AJIO: down 60% (84 → 34)'], take: 'AJIO fell by more than half against last week. **Check its listings first.**', notes: ['FBF not published by Flipkart yet for 22 Dec'] },
    sale: { day: last, channels, published_at: published, days: sold.map((d, i) => ({ date: d, gross: Object.fromEntries(channels.map((c, k) => [c, unknown(c, i) ? null : Math.round(sizes[c] * pick(i * 7 + k, 0.55, 1.5))])) })),
      notes: ['MEESHO: 2 orders came after the day closed, they are counted on the day they were placed', 'SLIKK: the sign-in code did not arrive in time, so the days before 21 Nov are not known; the working asks again with its next run and fills them in', 'RETURN: 3 cells differ from the team sheet and were left as they are'] },
    sale_today: { at: iso(Math.max(today, now - 40 * MINUTE)), gross: { MYNTRA: 131, SJIT: 48, FLIPKART: 77, FBF: 21, AJIO: 34, AMAZON: 12, MEESHO: null }, published_at: published },
    vms: { day: last, codes, label_errors: 0, published_at: published, days: daysBack(50).map((d, i) => ({ date: d, codes: Object.fromEntries(codes.map((c, k) => { const o = Math.round(packed[k] * pick(i * 3 + k, 0.5, 1.4)); return [c, [o, Math.round(o * pick(i + k * 11, 0.88, 1))]]; })) })), no_vms: row(234, (i) => ({ awb: awb(i), code: codes[i % 7 > 3 ? 0 : i % 4], date: day(1 + (i % 3)) })) },
    order_recon: orderRecon(),
    vms_erp: { codes: [...codes, 'OTHER'], from: day(1), to: day(0), published_at: iso(now - 51 * MINUTE), total: { MAIN: [612, 498], DBCC: [341, 262], FMCC: [58, 49], EXIM: [9, 9], OTHER: [14, 7] }, days: [{ date: day(1), codes: { MAIN: [388, 301], DBCC: [201, 158], FMCC: [36, 30], EXIM: [6, 6], OTHER: [14, 7] } }, { date: day(0), codes: { MAIN: [224, 197], DBCC: [140, 104], FMCC: [22, 19], EXIM: [3, 3], OTHER: [0, 0] } }], missing_count: 209,
      missing: row(209, (i) => ({ awb: awb(900 + i), code: codes[i % 5 > 2 ? 0 : i % 3], date: day(i % 2), packed_by: i === 40 ? '' : packers[i % 7 > 4 ? 0 : i % 3], skus: i % 11 ? `KS-${1200 + i}-RED-M` : `KS-${1200 + i}-RED-M, KT-${800 + i}-BLU-XL` })) },
    ajio_tat: { published_at: published, lookup_errors: 0, days: tat, couriers: [['Courier A', 1430, 1407, 2, 0, 21], ['Courier B', 388, 371, 4, 1, 12], ['Courier C', 96, 92, 1, 0, 3], ['Courier D', 8, 8, 0, 0, 0]].map(([courier, orders, done, pend, due, proc]) => ({ courier: String(courier), orders: Number(orders), done: Number(done), pend: Number(pend), due: Number(due), proc: Number(proc) })),
      pickup_pending: row(7, (i) => ({ awb: awb(4000 + i), courier: `Courier ${'ABC'[i % 3]}`, ready: i % 6 ? day(1 + (i % 4)) : null, over: i < 6 })) },
    ajio_spf: { date: day(0), dry: true, open: 512, open_with_ticket: 151, returns: 7303, received: 6524,
      stand: { not_here: { count: 161, value: 72_410, with_ticket: 151 }, on_way: { count: 351, value: 129_800, with_ticket: 0 }, settled: { count: 201, value: 77_120, with_ticket: 98 }, called_off: { count: 66, value: 20_340, with_ticket: 0 } },
      open_by_age: [{ age: '0-30', count: 340, value: 126_834, not_here: 2 }, { age: '31-60', count: 14, value: 5_020, not_here: 6 }, { age: '61-90', count: 39, value: 16_440, not_here: 34 }, { age: '90+', count: 119, value: 53_916, not_here: 119 }], pickup: { 'PICKED UP': 443, 'NOT PICKED UP': 34, 'PICKUP CANCELLED': 5, 'PICKUP FAILED': 9, 'NO TRACKING': 21 },
      raised: row(7, (i) => ({ return_order: `TESTR${1001 + i}`, type: i % 3 ? 'NOT DELIVERED RETURNS' : 'DELIVERY DISPUTE RETURNS', amount: 899 + i * 120, result: i === 6 ? 'skipped' : 'dry-run', reason: i % 3 ? 'In transit for 41 days, the courier shows no movement' : 'Shown as delivered, not received at the warehouse' })), replies: [], soon: { dispute: 0, transit: 5 },
      errors: ['Drive master: <HttpError 500 when requesting https://example.test/upload returned "Internal Error">', 'SRM statement: ReadTimeout after 60 s, the last saved one is 3 days old and was not used for this run', 'Courier pickup check: 21 numbers without an answer'], published_at: published },
    myntra_spf: { day: day(0), accounts: { MAIN: account(31_856, true), DBCC: account(18_787, false), FMCC: account(3_752, false), EXIM: account(0, false) }, published_at: published,
      notes: ['EXIM: no return report yet', 'MAIN: one delivery report came late, read again at 12:30 PM', 'DBCC: 214 order amounts are not known, their order report is from another month', 'FMCC: the SPF report has no row for this month'] },
    returns: { month: 'NOV-26', portals: portals(1), details: details(1, false), sale: ['2026-11-01', '2026-11-30'], returns: ['2026-11-01', '2026-12-14'], notes: ['AJIO: the state is not in its file'], published_at: iso(now - 9 * DAY) },
    returns_year: { year: 2026, portals: portals(10), details: details(10, true), notes: ['FLIPKART: January is not in the saved reports'], published_at: iso(now - 9 * DAY) },
    bank_match: bankMatch(),
    return_recon: { day: day(0), published_at: published, failed: ['Myntra EXIM'], notes: ['Myntra EXIM left out today: no Returns report on the portal', 'Other channels: 14 of 61 open returns have no return AWB, so whether they came back is not known'], listed: 324,
      portals: ([['Flipkart', 2100, 91, 0, 34, 41_200, 31, 6, 22], ['Myntra MAIN', 3050, 140, 122, 140, 118_000, 0, 0, 40], ['AJIO', 1240, 88, 80, 88, 61_500, 0, 3, 9], ['Meesho', 45, 5, 0, 0, null, 0, 0, 0], ['Amazon', 31, 3, 0, 0, null, 0, 0, 0], ['Amazon SC', 12, 2, 0, 0, null, 0, 0, 0], ['COCOBLU', 9, 1, 0, 0, null, 0, 0, 0]] as [string, number, number, number, number, number | null, number, number, number][])
        .map(([portal, delivered, missing, claimed, valued, value, oms_only, check, waiting]) => ({ portal, delivered, missing, claimed, valued, value, oms_only, check, waiting, received: delivered - missing - oms_only - check - waiting, ages: { '0-7': Math.round(missing * 0.2), '8-30': missing - Math.round(missing * 0.2) - Math.round(missing * 0.3), '31-60': Math.round(missing * 0.3), 'over 60': 0 } })),
      missing: row(300, (i) => ({ portal: ['Flipkart', 'Myntra MAIN', 'AJIO', 'Meesho', 'Amazon', 'Amazon SC', 'COCOBLU'][i % 13 === 0 ? 3 + ((i / 13) % 4) : i % 3], order: `TESTO${7000 + i}-1234567-123456`, awb: i % 29 ? awb(7000 + i) : '', sku: `KS-${1200 + i}-RED-M`, qty: i % 17 ? 1 : 2, delivered: i % 41 ? day(4 + (i % 50)) : null, value: i % 4 ? 640 + i : null, ticket: i % 3 && i % 13 ? String(880_000 + i) : '', why: i % 19 ? 'NOT RECEIVED' : i % 2 ? 'LOST PER PORTAL' : 'FEWER PIECES BOOKED' })) },
    ajio_ads: { from: '2026-02-01', to: day(1), published_at: iso(now - 20 * DAY), months: row(11, (i) => ({ month: `2026-${String(i + 2).padStart(2, '0')}`, g4: 610_000 + (i % 5) * 172_000, total: i < 9 ? 18_600 + (i % 5) * 5300 : null, pct: i < 9 ? [2.9, 3, 3, 3, 2.9, 3, 3, 3, 3.3][i] : null, status: i < 9 ? '' : 'charged next month' })) },
    myntra_ads: { date: day(7), published_at: iso(now - 7 * DAY), checks: ['EXIM: the ads page has no account of this name'], accounts: [{ name: 'Example Trading Company Private Limited, Seller 100200', fresh: false, wallet: 18_400, pla_credit: 2_000, yesterday: { SPEND: 3_120, REVENUE: null, ROI: null, UNITS: null }, week: { SPEND: 21_400, REVENUE: 112_800, ROI: 5.27, UNITS: 131 }, month: { SPEND: 46_100, REVENUE: 241_000, ROI: 5.23, UNITS: 302 } }], styles: { total: 321, pause: 17, pause_spend: 8_752, low_roi: 25, boost: 25 } },
    recon_myntra: recon('MYNTRA', 1), recon_flipkart: recon('FLIPKART', 2), recon_ajio: recon('AJIO', 3), claims_due: claimsDue(), run_claims_due: run(12, 14), orders_master_myntra: ordersMaster('MYNTRA', 9), orders_master_flipkart: null, orders_master_ajio: ordersMaster('AJIO', 1), run_orders_master: run(13, 21), fee_myntra: fee('MYNTRA', 1), fee_flipkart: fee('FLIPKART', 2), fee_ajio: fee('AJIO', 3),
    run_gst: { ...run(11, 2), started_at: iso(now - 3 * DAY) }, run_reorder: { ...run(11, 9), started_at: iso(now - 22 * HOUR) }, run_sale: run(15.5, 4), run_vms: run(17.5, 6), run_order_recon: run(11.5, 9), run_bank_match: run(19, 2), run_ajio_tat: run(18, 5), run_ajio_spf: run(10, 11), run_returns: { ...run(9.8, 38), started_at: iso(now - 13 * DAY) }, run_myntra_spf: run(10, 14), run_return_recon: run(21, 9), run_ajio_ads: null, run_myntra_ads: run(11, 2, false), run_notices: run(11, 9),
    notices: {
      day: day(0), published_at: published, penalties_count: 5,
      months: [
        { month: ago(2), portals: { AJIO: { taken: 640, back: 0, unexplained: 0, through: `${ago(2)}-28`, note: '' }, FLIPKART: { taken: 980, back: 120, unexplained: 0, through: `${ago(2)}-28`, note: '' }, MYNTRA: { taken: 0, back: 0, unexplained: 0, through: `${ago(2)}-28`, note: '' } } },
        { month: ago(1), portals: { AJIO: { taken: 410, back: 0, unexplained: 0, through: `${ago(1)}-28`, note: '' }, FLIPKART: { taken: 150, back: 300, unexplained: 0, through: `${ago(1)}-28`, note: '' }, MYNTRA: { taken: 720, back: 0, unexplained: 2_400, through: `${ago(1)}-28`, note: 'without EXIM' } } },
        { month: ago(0), portals: { AJIO: { taken: 230, back: 0, unexplained: 0, through: day(0), note: '' }, MYNTRA: { taken: 0, back: 0, unexplained: 0, through: day(0), note: 'EXIM: no payout yet' } } },
      ],
      penalties: [
        { date: day(0), portal: 'AJIO', account: '', kind: 'Order cancellation charge', amount: 230, reference: 'EX-501', text: 'OrderCancel Chg example' },
        { date: `${ago(1)}-20`, portal: 'MYNTRA', account: 'DBCC', kind: 'Unexplained deduction', amount: 2_400, reference: 'EX-404', text: 'Example without a reason' },
        { date: `${ago(1)}-18`, portal: 'MYNTRA', account: 'MAIN', kind: 'Other charge', amount: 720, reference: 'EX-403', text: 'Example invoice' },
        { date: `${ago(1)}-12`, portal: 'FLIPKART', account: '', kind: 'Fine', amount: -300, reference: 'EX-402', text: 'Example fine given back' },
        { date: `${ago(1)}-05`, portal: 'FLIPKART', account: '', kind: 'Fine', amount: 150, reference: 'EX-401', text: 'Example fine' },
      ],
      notices: [
        { portal: 'MYNTRA', accounts: ['MAIN', 'DBCC'], date: day(1), title: 'Example: packing rules change next month', text: 'A made-up announcement for the page.', priority: 'HIGH', expires: null, seen: day(1), new: true },
        { portal: 'FLIPKART', accounts: [''], date: day(2), title: 'Example: pickup slots change', text: 'A made-up notification for the page.', priority: 'HIGH', expires: null, seen: day(2), new: true },
        { portal: 'AJIO', accounts: [''], date: day(6), title: 'Example: new label size', text: 'A made-up announcement for the page.', priority: '', expires: null, seen: day(6), new: false },
        { portal: 'MYNTRA', accounts: ['MAIN'], date: day(20), title: 'Example: holiday pickups', text: '', priority: '', expires: null, seen: day(20), new: false },
      ],
      standing: [
        { portal: 'FLIPKART', account: '', measure: 'Seller tier', value: 'silver', day: day(0), before: 'gold', before_day: day(7), worse: true, tier: true },
        { portal: 'MYNTRA', account: 'MAIN', measure: 'Returns %', value: '21.4', day: day(0), before: '22.1', before_day: day(7), worse: false, tier: false },
        { portal: 'MYNTRA', account: 'DBCC', measure: 'Orders fulfilled %', value: '97.0', day: day(0), before: null, before_day: null, worse: false, tier: false },
      ],
      drops: [{ account: 'MAIN', style: '10000001', rating: 3.6, before: 4.1, since: day(30), ratings: 48 }],
      failed: { 'Myntra EXIM penalties of this month': 'the login has ended' }, notes: ['FLIPKART: this month comes with its monthly payment report'],
    },
  };
}

const PERMISSIONS = ['app.access', 'reports.read', 'workflows.read', 'workflows.run', 'approvals.read', 'approvals.decide', 'analytics.read', 'connections.read', 'phone.manage', 'schedule.read', 'agent.chat', 'agent.tools.read', 'agent.tools.execute', 'users.manage', 'roles.manage', 'agent.manage', 'memory.manage', 'edots.read', 'edots.manage'];
export const owner = { id: 'u1', name: 'Asha Rao', username: 'asha', email: 'asha@example.test', status: 'active' as const, roleId: 'admin', roleName: 'Administrator', revision: 3, permissions: PERMISSIONS };
let session: unknown = process.env.MOCK_SESSION === 'link' ? { link: true } : process.env.MOCK_SESSION === 'out' ? null : { user: owner };
// one phone in both lists (the same code), one that waits, and what was left over from before phones had a code
const smsPhone = (id: string, name: string, hours: number, more: Partial<Phone> = {}): Phone => ({ id, name, firstSeen: Date.now() - (hours + 700) * HOUR, lastSeen: Date.now() - hours * HOUR, sent: 412, blocked: false, approved: true, appVersion: '0.2.4', revision: 2, code: '', model: '', ...more });
const agent = (id: string, device: string, days: number, more: Partial<PhoneAgent> = {}): PhoneAgent => ({ id, device, createdAt: Date.now() - (days + 3) * DAY, lastSeen: Date.now() - days * DAY, revoked: false, code: '', ...more });
let phones: Phone[] = [
  smsPhone('p1', 'Packing desk', .3, { code: 'K7QM-2XRD', model: 'Example One 12' }), smsPhone('p2', 'Warehouse', 0, { code: 'H4TN-9WCB', model: 'Example Two', sent: 0, approved: false, firstSeen: Date.now() - 4 * MINUTE }),
  smsPhone('p3', 'Office', 5), smsPhone('p4', 'Packing desk', 600, { sent: 96 }), smsPhone('p5', 'Packing desk', 1100, { sent: 14 }),
];
let phoneAgents: PhoneAgent[] = [agent('g1', 'Example One 12', .01, { code: 'K7QM-2XRD' }), ...[9, 12, 15, 21].map((d, i) => agent(`g${i + 2}`, 'Example One 12', d, { revoked: i < 3 }))];
let settings = { model: 'auto', tier: 'smart', order: ['cloudflare', 'openrouter', 'google'], revision: 8, providers: ['anthropic', 'openai', 'google', 'nvidia', 'groq', 'openrouter', 'cloudflare'], tiers: ['smart', 'fast'] };
const roles = [{ id: 'admin', name: 'Administrator', permissions: PERMISSIONS, revision: 1 }, { id: 'operator', name: 'Operator', permissions: PERMISSIONS.slice(0, 6), revision: 2 }, { id: 'viewer', name: 'Viewer', permissions: ['app.access', 'reports.read'], revision: 1 }, { id: 'pending', name: 'Waiting', permissions: [], revision: 1 }];
const people = [{ ...owner }, { ...owner, id: 'u2', name: 'Ravi Shah', username: 'ravi', email: 'ravi@users.edots.invalid', roleId: 'operator', roleName: 'Operator' }, { ...owner, id: 'u3', name: 'New person', username: 'new.person', email: 'new@example.test', roleId: 'pending', roleName: 'Waiting', status: 'pending' }];
const steps = (runId: string) => { const run = workspace().runs.find((r) => r.id === runId), over = run && run.status !== 'running'; const at = (i: number) => iso(Date.now() - (6 - i) * MINUTE);
  return { runId, jobs: [{ name: 'run', state: over ? (run.status === 'failed' ? 'failed' : 'done') : 'running', started: at(0), ended: over ? at(5) : null, steps: ['Set up job', 'Checkout', 'Set up Python', 'Run the working', 'Send the report', 'Post Checkout'].map((name, i) => ({ name, state: over ? (run.status === 'failed' && i === 3 ? 'failed' : run.status === 'failed' && i > 3 ? 'skipped' : 'done') : i < 3 ? 'done' : i === 3 ? 'running' : 'waiting', started: i <= 3 || over ? at(i) : null, ended: i < 3 || over ? at(i + 1) : null })) }] }; };

// GitHub's secrets and variables: the real names and words, made-up states. The key is a public one no one has the other half of.
const given = new Map<string, { at: number; value: string }>([['SPF_DRY_RUN', { at: Date.now() - 40 * DAY, value: '0' }], ['MYNTRA_SPF_TICKETS', { at: Date.now() - 50 * DAY, value: '1' }], ['AJIO_CHANNEL_IDS', { at: Date.now() - 50 * DAY, value: '11111,22222' }],
  ...['OMSGURU_EMAIL', 'OMSGURU_PASSWORD', 'AJIO_USERNAME', 'AJIO_PASSWORD', 'VMS_USERNAME', 'VMS_PASSWORD', 'ERP_USERNAME', 'ERP_PASSWORD', 'TELEGRAM_BOT_TOKEN', 'DASHBOARD_TOKEN'].map((n, i) => [n, { at: Date.now() - (i * 9 + 1) * DAY, value: '' }] as [string, { at: number; value: string }])]);
export const github = (): Github => ({
  groups: names.groups.map((g) => ({ title: g.title, names: (g.names as (Omit<GithubName, 'used' | 'set'> & { used: number[] })[]).map((n) => { const has = given.get(n.name);
    return { ...n, used: n.used.map((i) => names.workings[i]), set: Boolean(has), ...(has ? { changed: has.at } : {}), ...(has && !n.secret ? { value: has.value } : {}) }; }) })),
  unused: ['OLD_RELAY_URL'], key: { id: '1234567890', key: 'hSDwCYkwp1R0i33ctD73Wg2/Og0mOBr066SpjqqbTmo=' }, refused: [], token: null,
});

type Body = Record<string, any> | undefined;
function controls(operation: string, args: Record<string, any>) {
  if (operation === 'workflow.steps') return steps(String(args.runId));
  if (operation === 'rules.list') return { rules: Object.entries(catalog).filter(([a]) => NAMES[a]).map(([action, a]) => ({ action, about: a.about, workflow: a.workflow, usual: Boolean(a.always_ask) || !a.auto, ask: Boolean(a.always_ask) || (rules.get(action) ?? !a.auto), fixed: Boolean(a.always_ask) })) };
  if (operation === 'rules.set') { rules.set(args.action, args.ask); return { saved: true }; }
  if (operation === 'schedule.set') { const s = slots().find((x) => x.id === args.id)!; changed.set(args.id, { enabled: args.enabled, cron: args.cron || s.cron, revision: s.revision + 1 }); return { saved: true, revision: s.revision + 1 }; }
  if (operation === 'change.list') return changes();
  if (operation === 'github.list') return github();
  if (operation === 'github.secret' || operation === 'github.variable') { (args.value === '' ? given.delete(args.name) : given.set(args.name, { at: Date.now(), value: args.value || '' })); return { saved: true, name: args.name }; }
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
  if (path === '/api/account') return ok(method === 'GET' ? { needed: false } : { made: true });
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
  if (path === '/api/edots/connectors') return ok({ connectors: [], logins: looked() });
  const portalLogin = /^\/api\/edots\/connectors\/(\w+)\/(check|session)$/.exec(path);
  if (portalLogin && method === 'POST') {
    const [, id, what] = portalLogin, of = logins.find((l) => l.id === id);
    if (!of && id !== 'all') return { status: 404, value: { error: 'Unknown connector.' } };
    for (const l of id === 'all' ? logins : [of!]) looks.set(l.id, Date.now());
    if (what === 'session') logins = logins.map((l) => (l.id === id ? { ...l, connected: Date.now(), by: 'Asha' } : l));
    return ok(what === 'session' ? { id, name: of!.name, seller: String(body!.seller), checking: true } : { started: true });
  }
  if (path === '/api/admin/users') return ok({ users: people, hasMore: false, page: 0 });
  if (path === '/api/admin/roles') return ok({ roles, permissions: PERMISSIONS });
  if (path === '/api/admin/audit') return ok({ events: [{ id: 'e1', actorId: 'u1', action: 'workflow.run', targetId: 'sale', detail: {}, createdAt: Date.now() - HOUR }, { id: 'e2', actorId: 'u1', action: 'agent.settings', targetId: 'agent', detail: { model: 'auto' }, createdAt: Date.now() - DAY }] });
  const one = /^\/api\/admin\/(phones|phone-agents)\/(.+)$/.exec(path);
  if (one && method === 'DELETE') { phones = phones.filter((p) => p.id !== one[2]); phoneAgents = phoneAgents.filter((a) => a.id !== one[2]); return ok(one[1] === 'phones' ? { phones } : { agents: phoneAgents }); }
  if (one && method === 'PATCH') { phones = phones.map((p) => (p.id === one[2] ? { ...p, blocked: body!.blocked, approved: p.approved || !body!.blocked, revision: p.revision + 1 } : p)); return ok({ phones }); }
  if (path === '/api/admin/phone-agents' && method === 'POST') return ok({ id: 'made-up', token: 'made-up-token-'.repeat(4), device: body!.device });
  if (path === '/api/admin/phones') return ok({ phones });
  if (path === '/api/admin/phone-agents') return ok({ agents: phoneAgents });
  return { status: method === 'GET' ? 404 : 200, value: method === 'GET' ? { error: 'Not found.' } : { saved: true } };
}
