// The pages, who may see them, and the words that find them in the box. The menu has one place for each portal, one for what
// is about all portals together, and one for eDots itself. Every page says in one line what it is for (`about`).
import { Boxes, CalendarClock, ChartColumn, House, IndianRupee, ListChecks, Package, Settings as Cog, Undo2, WandSparkles } from 'lucide-react';
import type { Page } from './commands.ts';
import { can } from './data.ts';
import { inApp } from './phone.ts';
import { PORTAL_NAMES, UNDER, hasReports, inWords } from './portals.ts';
import type { PortalId } from './portals.ts';
import type { Bot, Session, User } from './types.ts';

/** One tab of a portal or an area. `bots`: whose numbers it shows. `may`: only for some. */
export interface Part { id: string; label: string; about: string; bots: Bot[]; words: string; may?: (s: Session) => boolean }
/** A place in the menu with its tabs; the first tab is the place's own address. `portal`: all of it is one portal's. */
export interface Area { id: string; label: string; about: string; portal?: PortalId; icon?: typeof House; parts: Part[] }

const seesNumbers = (s: Session) => Boolean(s.link) || can(s.user, 'reports.read') || can(s.user, 'analytics.read');
const seesWorkings = (s: Session) => can(s.user, 'workflows.read') || can(s.user, 'workflows.run');

/** The tabs a portal can have, in the same order and with the same names on each of them. */
const TABS: Record<string, (name: string, id: PortalId) => Omit<Part, 'id'>> = {
  overview: (p) => ({ label: 'Overview', about: `How ${p} stands now, part by part.`, bots: [], words: 'overview start' }),
  sale: (p, id) => ({ label: 'Sale', about: `How many units ${p} sold, day by day, against the month before.${id === 'amazon' ? ' Flex and FBA are counted in it.' : ''}`, bots: ['sale'], words: 'daily sale units sold gross channels today month' }),
  orders: (p) => ({ label: 'Orders', about: `Orders of ${p} that are stuck on their way, and what to do about each.`, bots: ['order_recon'], words: 'orders order reconciliation stuck pickup delivery courier late' }),
  videos: () => ({ label: 'Packing videos', about: 'Parcels that left without a packing video (VMS). Without one, a wrong return is hard to dispute.', bots: ['vms'], words: 'vms packing videos erp packers awb' }),
  pickups: () => ({ label: 'Pickups', about: 'Whether orders are packed and picked up in time (TAT), and the parcels the courier has not taken yet.', bots: ['ajio_tat'], words: 'tat pickup pending couriers late' }),
  returns: (p) => ({ label: 'Returns', about: `How much of what ${p} sold comes back, and why.`, bots: ['returns'], words: 'returns return rate analysis reasons brands states' }),
  'not-received': (p, id) => ({ label: 'Not received', about: hasReports(id) ? `Returns delivered back per ${p}, but never booked in by the warehouse.` : `Returns of ${p} that are back per the courier, but never booked in by the warehouse.`, bots: ['return_recon'], words: 'returns not received missing warehouse reconciliation grn lost' }),
  claims: (p) => ({ label: 'SPF claims', about: p === 'AJIO' ? 'Returns that are still open on AJIO, and the SPF tickets raised for them.' : 'Returns you can claim from the Myntra SPF: now, soon, or no longer.', bots: [p === 'AJIO' ? 'ajio_spf' : 'myntra_spf'], words: 'spf claims tickets eligible open returns' }),
  payments: (p, id) => (!hasReports(id) ? { label: 'Payments', about: `What came from ${p} into your bank, month by month, as in your Tally bank file.`, bots: ['bank_match'], words: 'payment bank received money payout settlement tally' } : { label: 'Payments', about: `What ${p} still owes you, until when you can claim it, the fees it took, and whether its payouts reached the bank.`, bots: ['claims_due', 'bank_match'], words: 'payment reconciliation recon unpaid short paid money stuck claim settlement payout fees commission' }),
  ads: (p) => (p === 'AJIO' ? { label: 'Ads charge', about: 'What AJIO charges for ads each month, against the 3% that is agreed.', bots: ['ajio_ads'], words: 'ads tot gap g4 charge' }
    : { label: 'Ads', about: 'What the ads cost, what they sold, and the money left in the wallet.', bots: ['myntra_ads'], words: 'ads spend roi wallet' }),
  penalties: (p) => ({ label: 'Penalties', about: `The fines ${p} took, how it rates you, and what it announced.`, bots: ['notices'], words: 'penalties fines notices warnings rating tier announcements' }),
  year: (p) => ({ label: 'Whole year', about: `Every ${p} order of the financial year, month by month: delivered, returned, paid, claimed, and the profit.`, bots: ['orders_master'], words: 'orders master yearly year summary cancelled rto delivered customer return received paid unpaid ticket profit loss cost' }),
  workings: (p) => ({ label: 'Workings', about: `What eDots does for ${p} by itself: when it ran last, and a button to start it.`, bots: [], words: 'workings bots runs start', may: seesWorkings }),
};
const portal = (id: PortalId, about: string, tabs: string[]): Area => ({ id, label: PORTAL_NAMES[id], about, portal: id, parts: tabs.map((t) => ({ id: t, ...TABS[t](inWords(id), id) })) });
export const PORTALS: Area[] = [
  portal('myntra', 'All Myntra accounts: sale, orders, packing videos, returns, SPF claims, payments, ads and penalties.', ['overview', 'sale', 'orders', 'videos', 'returns', 'not-received', 'claims', 'payments', 'ads', 'penalties', 'year', 'workings']),
  portal('flipkart', 'Flipkart and FBF: sale, orders, returns, payments and penalties.', ['overview', 'sale', 'orders', 'returns', 'not-received', 'payments', 'penalties', 'year', 'workings']),
  portal('ajio', 'AJIO: sale, orders, pickups, returns, SPF claims, payments, ads charge and penalties.', ['overview', 'sale', 'orders', 'pickups', 'returns', 'not-received', 'claims', 'payments', 'ads', 'penalties', 'year', 'workings']),
  portal('meesho', 'Meesho: sale, orders, returns not received, and what came into the bank.', ['overview', 'sale', 'orders', 'not-received', 'payments']),
  portal('amazon', 'All of Amazon, with Flex and Cocoblu: sale, orders, returns not received, and what came into the bank.', ['overview', 'sale', 'orders', 'not-received', 'payments']),
  portal('flex', 'Amazon Flex: its orders and returns not received. Its daily sale is counted together with Amazon.', ['overview', 'orders', 'not-received']),
  portal('cocoblu', 'Cocoblu, a seller on Amazon: sale, orders and returns not received.', ['overview', 'sale', 'orders', 'not-received']),
  portal('nykaa', 'Nykaa: sale, orders, returns not received, and what came into the bank.', ['overview', 'sale', 'orders', 'not-received', 'payments']),
  portal('snapdeal', 'Snapdeal: orders, returns not received, and what came into the bank. The daily sale leaves it out.', ['overview', 'orders', 'not-received', 'payments']),
  portal('other', 'Slikk, and any channel that has no place of its own yet.', ['overview', 'sale', 'orders', 'not-received', 'payments']),
];
/** What is about all portals together: to compare them, or because it belongs to none. */
export const TOGETHER: Area[] = [
  { id: 'sale', label: 'Sale', about: 'How many units every channel sold, side by side.', icon: ChartColumn, parts: [
    { id: 'sale', label: 'Sale', about: 'How many units every channel sold, side by side, day by day.', bots: ['sale'], words: 'daily sale all portals channels units sold gross today month' }] },
  { id: 'orders', label: 'Stuck orders', about: 'Orders of every portal that are stuck between two steps, and what to do.', icon: Package, parts: [
    { id: 'orders', label: 'Stuck orders', about: 'Orders of every portal that are stuck on their way, by the scans of the courier itself, and what to do about each.', bots: ['order_recon'], words: 'all orders order reconciliation stuck pickup delivery return courier' }] },
  { id: 'returns', label: 'Returns', about: 'The return rate of every portal, and returns that never reached the warehouse.', icon: Undo2, parts: [
    { id: 'rate', label: 'Return rate', about: 'How much comes back on every portal, and why.', bots: ['returns'], words: 'all returns return rate analysis reasons brands states' },
    { id: 'not-received', label: 'Not received', about: 'Returns the portals call delivered back, but the warehouse never booked in.', bots: ['return_recon'], words: 'all returns not received missing warehouse reconciliation grn lost claim' }] },
  { id: 'money', label: 'Money', about: 'What each portal owes, payouts against the bank, GST, and penalties.', icon: IndianRupee, parts: [
    { id: 'claim', label: 'To claim', about: 'What each portal still owes you, and until when you can claim it.', bots: ['claims_due'], words: 'money to claim payments all payment reconciliation unpaid short paid stuck settlement fees' },
    { id: 'bank', label: 'Bank match', about: 'Whether every payout the portals say they made is in your Tally bank file.', bots: ['bank_match'], words: 'bank match tally remittance payout utr received settlement' },
    { id: 'gst', label: 'GST', about: 'Taxable sale, GST, TCS and TDS of a month, portal by portal, for the accountant.', bots: ['gst'], words: 'gst tax tcs tds accountant gstr filing igst cgst sgst taxable month' },
    { id: 'penalties', label: 'Penalties', about: 'The fines, ratings and announcements of the portals, side by side.', bots: ['notices'], words: 'all penalties fines notices warnings rating tier announcements' }] },
  { id: 'stock', label: 'Stock', about: 'What is running out, and what to make again.', icon: Boxes, parts: [
    { id: 'now', label: 'Running out', about: 'Styles that sell but have run out or soon will, listings shown as empty, and stock that does not sell.', bots: [], words: 'stock out running low sizes dead stock listings empty' },
    { id: 'reorder', label: 'What to make', about: 'Which styles to make again, how many pieces, in which size.', bots: ['reorder'], words: 'reorder make production pieces sizes stock' }] },
];
export const AREAS = [...PORTALS, ...TOGETHER];
/** The bar of a portal has few tabs: parts about the same thing stand under one of them, in a second line. */
const TAB_OF: Record<string, string> = { orders: 'Orders', videos: 'Orders', pickups: 'Orders', returns: 'Returns', 'not-received': 'Returns', claims: 'Returns', payments: 'Money', ads: 'Money', penalties: 'Money', year: 'Money' };
export function tabsOf(area: Area, parts: Part[]): { label: string; parts: Part[] }[] {
  const tabs: { label: string; parts: Part[] }[] = [];
  for (const p of parts) {
    const label = (area.portal && TAB_OF[p.id]) || p.label, last = tabs.at(-1);
    if (last?.label === label) last.parts.push(p); else tabs.push({ label, parts: [p] });
  }
  return tabs.map((t) => (t.parts.length > 1 ? t : { ...t, label: t.parts[0].label }));      // alone, a part goes by its own name
}
export const pathOf = (area: Area, part: Part) => (part === area.parts[0] ? `/${area.id}` : `/${area.id}/${part.id}`);
export const partsOf = (area: Area, session: Session | null | undefined) => area.parts.filter((p) => !p.may || Boolean(session && p.may(session)));

/** A place in the menu. `under`: the address of the place it belongs to, which shows it once it is open. `tabs`: the pages that
    share this place. `quick`: in the bar at the bottom of a phone. */
export interface Place { to: string; label: string; under?: string; tabs?: Place[]; about: string; words: string; icon?: typeof House; portal?: PortalId; quick?: boolean; may: (s: Session) => boolean }
const placeOf = (a: Area): Place => ({ to: `/${a.id}`, label: a.id === 'flex' ? 'Flex' : a.label, under: a.portal && UNDER[a.portal] ? `/${UNDER[a.portal]}` : undefined, about: a.about, words: a.parts[0].words, icon: a.icon, portal: a.portal, quick: Boolean(a.portal && hasReports(a.portal)), may: seesNumbers });
/** What eDots does by itself: three pages, one place in the menu. */
const WORK: Place[] = [
  { to: '/workings', label: 'Workings', about: 'Everything eDots does by itself: when it ran last, and a button to start it.', icon: ListChecks, words: 'workings bots runs', may: seesWorkings },
  { to: '/schedule', label: 'Schedule', about: 'When each working starts by itself. Pause one, or move it to another time.', icon: CalendarClock, words: 'schedule times timing pause', may: (s) => can(s.user, 'schedule.read') },
  { to: '/changes', label: 'Changes', about: 'Say what should be different in eDots, and make it live when it is built.', icon: WandSparkles, words: 'changes code fixes', may: (s) => can(s.user, 'agent.tools.read') },
];
export const workFor = (session: Session) => WORK.filter((p) => p.may(session));
export const MENU: { title: string; places: Place[] }[] = [
  { title: '', places: [{ to: '/', label: 'Today', about: 'The day so far, what needs you, and what stands out.', icon: House, words: 'today home brief', quick: true, may: (s) => can(s.user, 'app.access') }, ...WORK] },
  { title: 'Portals', places: PORTALS.map(placeOf) },
  { title: 'All portals together', places: TOGETHER.map(placeOf) },
  { title: 'eDots', places: [
    { to: '/settings', label: 'Settings', about: 'Your look and password, portal logins, keys, phones and people.', icon: Cog, words: 'settings password dark light sign out', may: (s) => can(s.user, 'app.access') },
  ] },
];
export function menuFor(session: Session) {
  const [first, ...more] = workFor(session);
  return MENU.map((g) => ({ ...g, places: g.places.filter((p) => p.may(session) && !more.includes(p)).map((p) => (p === first ? { ...p, tabs: [first, ...more] } : p)) })).filter((g) => g.places.length);
}
/** The first page of someone who may not see Today: a Telegram link opens the numbers of all portals. */
export const homeOf = (session: Session) => (session.link ? '/sale' : '/');

/** Where the pages of before 25 Dec 2026 are now, for saved links. */
export const MOVED: Record<string, string> = {
  sale: '/sale', orders: '/orders', 'orders-master': '/myntra/year', vms: '/myntra/videos', 'ajio-tat': '/ajio/pickups', 'ajio-spf': '/ajio/claims', 'myntra-spf': '/myntra/claims', returns: '/returns',
  payments: '/money', bank: '/money/bank', gst: '/money/gst', reorder: '/stock/reorder', 'return-recon': '/returns/not-received', ads: '/myntra/ads', notices: '/money/penalties',
};
export const SETTINGS: { group: string; id: string; label: string; about: string; permission: string; words: string }[] = [
  { group: 'Yours', id: 'you', label: 'You', about: 'Your look, your password, and signing out.', permission: '', words: 'my account password dark light theme sign out' },
  { group: 'Yours', id: 'this-phone', label: 'This phone', about: 'What the eDots app on this phone does: its SMS, Agent mode, and the app itself.', permission: '', words: 'sms otp agent mode sim battery update app version' },
  { group: 'Connected to', id: 'connections', label: 'Connections', about: 'The portals eDots signs in to. When a login has ended, sign in again here.', permission: 'connections.read', words: 'logins sessions portals connect reconnect sign in myntra ajio flipkart omsguru' },
  { group: 'Connected to', id: 'github', label: 'GitHub keys', about: 'The logins and settings the workings read from GitHub. A secret is never shown again after you save it.', permission: 'agent.manage', words: 'secrets variables password login live dry run practice switch env token' },
  { group: 'Connected to', id: 'phones', label: 'Phones', about: 'Phones with the eDots app. They can pass their SMS on to the SMS sheet, portal codes too, and read a portal that refuses eDots its own connection.', permission: 'phone.manage', words: 'sms otp agent mode' },
  { group: 'How eDots works', id: 'alone', label: 'Without asking', about: 'Say once which workings eDots may start by itself in a conversation, and which it has to ask you for.', permission: 'agent.tools.read', words: 'rules auto approval permission' },
  { group: 'How eDots works', id: 'model', label: 'Model', about: 'Which model answers you, and which ones step in when it does not.', permission: 'agent.tools.read', words: 'ai cloudflare openrouter gemini claude openai order' },
  { group: 'How eDots works', id: 'keys', label: 'Keys', about: 'Keys of the companies that run the models. A key is never shown again after you save it.', permission: 'agent.tools.read', words: 'api key openrouter gemini' },
  { group: 'How eDots works', id: 'memory', label: 'Memory', about: 'What eDots remembers about you and the business. Remove what is no longer true.', permission: 'agent.tools.read', words: 'notes remember forget' },
  { group: 'Team', id: 'people', label: 'People', about: 'Who may sign in here and in the app.', permission: 'users.manage', words: 'users accounts add' },
  { group: 'Team', id: 'roles', label: 'Roles', about: 'What each role may see and do.', permission: 'roles.manage', words: 'permissions rights' },
  { group: 'Team', id: 'activity', label: 'Activity', about: 'Who did what, newest first.', permission: 'users.manage', words: 'audit history log' },
];
export const settingsFor = (me?: User) => SETTINGS.filter((p) => (!p.permission || can(me, p.permission)) && (p.id !== 'this-phone' || inApp()));
/** "Myntra payments", "Bank match": a tab's name where it stands alone. */
export const nameOf = (area: Area, part: Part) => (!area.portal ? (part.label === 'Sale' ? 'Sale of all portals' : part.label === 'Penalties' ? 'Penalties of all portals' : part.id === 'claim' ? 'Money to claim' : part.label)
  : part === area.parts[0] ? area.label : `${area.label} ${/^[A-Z][a-z]/.test(part.label) ? part.label[0].toLowerCase() + part.label.slice(1) : part.label}`);
export const pagesFor = (session: Session): Page[] => menuFor(session).flatMap((g) => g.places).flatMap((p) => p.tabs || [p]).flatMap((p) => {
  const area = AREAS.find((a) => `/${a.id}` === p.to);
  if (area) return partsOf(area, session).map((t) => ({ to: pathOf(area, t), label: nameOf(area, t), words: `${area.portal || ''} ${t.words}` }));
  return p.to === '/settings' ? [{ to: p.to, label: p.label, words: p.words }, ...settingsFor(session.user).slice(1).map((s) => ({ to: `/settings/${s.id}`, label: s.label, words: `settings ${s.words}` }))]
    : [{ to: p.to, label: p.label, words: p.words }];
});
