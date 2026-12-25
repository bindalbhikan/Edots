// Which portal a channel, account or note belongs to, and one portal's share of the numbers. Every page of a portal reads
// only this share, so nothing of another portal is ever on it.
import type { Numbers, ReturnDetail, Returns } from './types.ts';

export type PortalId = 'myntra' | 'flipkart' | 'ajio' | 'meesho' | 'amazon' | 'flex' | 'cocoblu' | 'nykaa' | 'snapdeal' | 'other';
export const PORTAL_NAMES: Record<PortalId, string> = { myntra: 'Myntra', flipkart: 'Flipkart', ajio: 'AJIO', meesho: 'Meesho', amazon: 'Amazon', flex: 'Amazon Flex', cocoblu: 'Cocoblu', nykaa: 'Nykaa', snapdeal: 'Snapdeal', other: 'Other portals' };
/** Its name inside a sentence. */
export const inWords = (id: PortalId) => (id === 'other' ? 'the other portals' : PORTAL_NAMES[id]);
/** Sold through another portal: the numbers are also in that portal's own. */
export const UNDER: Partial<Record<PortalId, PortalId>> = { flex: 'amazon', cocoblu: 'amazon' };
/** The portals whose own reports the workings read. The others are known from OMSGuru, the couriers and the bank only. */
const REPORTS: PortalId[] = ['myntra', 'flipkart', 'ajio'];
export const hasReports = (id: PortalId) => REPORTS.includes(id);

// SJIT is stock sold from Myntra's own warehouse, FBF the same at Flipkart; OMSGuru calls Amazon Flex "Amazon SmartConnect" (SC)
const SAYS: [PortalId, RegExp][] = [['myntra', /myntra|\bsjit\b/i], ['flipkart', /flipkart|\bfbf\b/i], ['ajio', /ajio/i], ['meesho', /meesho/i], ['flex', /amazon[ -]flex\b|^flex$|amazon sc\b|smart ?connect/i], ['cocoblu', /cocoblu/i],
  ['amazon', /amazon|\baz\/fx\b|\bfba\b/i], ['nykaa', /nykaa/i], ['snapdeal', /snapdeal/i], ['other', /slikk|limeroad/i]];
/** What the workings call all portals without a report of their own, where they are read in one go. */
const REST = /^other channels\b/i;
/** The portal a channel or account name belongs to: "SJIT" is Myntra's, "FBF" Flipkart's, "Amazon SC" Amazon Flex's. */
export const portalOf = (name: string): PortalId => SAYS.find(([, says]) => says.test(name))?.[0] ?? 'other';
/** Whether a channel or account is this portal's, or of one that sells through it. */
const isOf = (name: string, id: PortalId) => { const p = portalOf(name); return REST.test(name) ? !hasReports(id) : p === id || UNDER[p] === id; };
/** The notes that say something about this portal, and those that name none. */
export const notesOf = (notes: string[] | undefined, id: PortalId) => (notes || []).filter((t) => { const named = SAYS.filter(([, says]) => says.test(t)).map(([p]) => p); return REST.test(t) ? !hasReports(id) : !named.length || named.some((p) => p === id || UNDER[p] === id); });

const sum = (of: number[]) => of.reduce((a, b) => a + b, 0);
const everything = (name: string) => /^ALL\b/.test(name);

/** The returns of the whole portal (its accounts added up) or, without one, of all portals. */
export const wholeOf = (r: Returns | null | undefined, id?: PortalId): { name: string; detail: ReturnDetail } | undefined => {
  const names = Object.keys(r?.details || {}), name = id ? names.find((k) => k.endsWith(' COMBINED')) || names[0] : names.find(everything);
  return name ? { name, detail: r!.details![name] } : undefined;
};

export function numbersOf(n: Numbers, id: PortalId): Numbers {
  const mine = (name: string) => isOf(name, id), KEY = id.toUpperCase();
  const only = <T>(of: PortalId, value: T | null): T | null => (of === id ? value ?? null : null);
  const keep = <T>(of: Record<string, T> | undefined) => Object.fromEntries(Object.entries(of || {}).filter(([k]) => mine(k) && !everything(k)));

  const channels = n.sale?.channels.filter(mine) || [], today = keep(n.sale_today?.gross);
  const returns = (r: Returns | null) => { const portals = r?.portals?.filter((p) => mine(p.portal) && !everything(p.portal)); return r && portals?.length ? { ...r, portals, details: keep(r.details), notes: notesOf(r.notes, id) } : null; };

  const recon = n.order_recon, stuckAt = recon?.channels.filter((c) => mine(c.channel)) || [];
  const orders = recon?.orders.filter((o) => mine(o.channel)) || [], steps = recon?.steps.map((s, i) => ({ ...s, n: sum(stuckAt.map((c) => c.n[i])) })) || [], stuck = sum(steps.map((s) => s.n));

  const back = n.return_recon, gone = back?.missing.filter((m) => mine(m.portal)) || [], from = back?.portals.filter((p) => mine(p.portal)) || [], silent = back?.failed.filter(mine) || [];
  const due = n.claims_due, owed = due?.portals.filter((p) => p.portal === KEY) || [], unread = Object.fromEntries(Object.entries(due?.failed || {}).filter(([k]) => mine(k)));
  const told = n.notices, fines = told?.penalties.filter((p) => mine(p.portal)) || [];
  // OTHERS is what came into the bank from someone who is no portal
  const banked = (portal: string) => portal !== 'OTHERS' && mine(portal), bank = n.bank_match, months = bank?.months.filter((m) => banked(m.portal)) || [];
  const empty = n.listings?.channels.filter((c) => mine(c.channel)) || [];

  return {
    ...n,
    // of all portals together: they have their own pages
    brief: null, stock: null, deadstock: null, reorder: null, gst: null, labels: null,
    sale: n.sale && channels.length ? { ...n.sale, channels, days: n.sale.days.map((d) => ({ date: d.date, gross: Object.fromEntries(channels.map((c) => [c, d.gross[c] ?? null])) })), notes: notesOf(n.sale.notes, id) } : null,
    sale_today: n.sale_today && Object.keys(today).length ? { ...n.sale_today, gross: today } : null,
    // how many were cancelled is known only for all channels together
    day: n.day ? { ...n.day, sale: { ...n.day.sale, cancelled: null, rows: n.day.sale.rows.filter((r) => mine(r.channel)) }, due: n.day.due.filter((r) => mine(r.channel)), notes: notesOf(n.day.notes, id) } : null,
    listings: n.listings && empty.length ? { ...n.listings, not_listed: sum(empty.map((c) => c.not_listed)), channels: empty, over: null, capped: null, failed: null, failed_tab: null, unmanaged: null } : null,
    // the list holds only the oldest of each step; how many are new is known only when it is whole
    order_recon: recon && stuckAt.length ? { ...recon, late: null, not_judged: null, steps, stuck, orders, channels: stuckAt, parcels: sum(stuckAt.map((c) => c.parcels)), new: recon.new !== null && orders.length === stuck ? orders.filter((o) => o.new).length : null, notes: notesOf(recon.notes, id) } : null,
    returns: returns(n.returns), returns_year: returns(n.returns_year),
    return_recon: back && (from.length || silent.length) ? { ...back, portals: from, failed: silent, missing: gone, listed: back.listed === back.missing.length ? gone.length : null, notes: notesOf(back.notes, id) } : null,
    claims_due: due && (owed.length || Object.keys(unread).length) ? { ...due, portals: owed, orders: due.orders.filter((o) => o.portal === KEY), failed: unread, notes: notesOf(due.notes, id) } : null,
    notices: told ? { ...told, months: told.months.map((m) => ({ month: m.month, portals: m.portals[KEY] ? { [KEY]: m.portals[KEY] } : {} })), penalties: fines, penalties_count: told.penalties_count === told.penalties.length ? fines.length : null,
      notices: told.notices.filter((x) => mine(x.portal)), standing: told.standing.filter((s) => mine(s.portal)), drops: id === 'myntra' ? told.drops : [], failed: Object.fromEntries(Object.entries(told.failed).filter(([k]) => notesOf([k], id).length)), notes: notesOf(told.notes, id) } : null,
    bank_match: bank && months.length ? { ...bank, months, check: bank.check.filter((c) => banked(c.portal)), notes: notesOf(bank.notes, id) } : null,
    vms: only('myntra', n.vms), vms_erp: only('myntra', n.vms_erp), myntra_spf: only('myntra', n.myntra_spf), myntra_ads: only('myntra', n.myntra_ads), myntra_tat: only('myntra', n.myntra_tat), myntra_payment: only('myntra', n.myntra_payment),
    flipkart_tat: only('flipkart', n.flipkart_tat), ajio_tat: only('ajio', n.ajio_tat), ajio_spf: only('ajio', n.ajio_spf), ajio_ads: only('ajio', n.ajio_ads),
    recon_myntra: only('myntra', n.recon_myntra), recon_flipkart: only('flipkart', n.recon_flipkart), recon_ajio: only('ajio', n.recon_ajio),
    fee_myntra: only('myntra', n.fee_myntra), fee_flipkart: only('flipkart', n.fee_flipkart), fee_ajio: only('ajio', n.fee_ajio),
    orders_master_myntra: only('myntra', n.orders_master_myntra), orders_master_flipkart: only('flipkart', n.orders_master_flipkart), orders_master_ajio: only('ajio', n.orders_master_ajio),
  };
}

export const reconsOf = (n: Numbers) => [n.recon_myntra, n.recon_flipkart, n.recon_ajio].filter((r) => r != null);
export const feesOf = (n: Numbers) => [n.fee_myntra, n.fee_flipkart, n.fee_ajio].filter((f) => f != null);
export const mastersOf = (n: Numbers) => [n.orders_master_myntra, n.orders_master_flipkart, n.orders_master_ajio].filter((o) => o != null);

/** What can be claimed from the portals in `n` now: the daily list where there is one, else the monthly reconciliation. `whole`: every amount is in the sum. */
export function toClaim(n: Numbers): { count: number; amount: number | null; first: string | null; whole: boolean } | null {
  const monthly = reconsOf(n), daily = n.claims_due?.portals || [], names = new Set([...monthly, ...daily].map((x) => x.portal));
  if (!names.size) return null;
  const each = [...names].map((p) => { const d = daily.find((x) => x.portal === p), m = monthly.find((x) => x.portal === p); return d ? { count: d.count, amount: d.amount as number | null, first: d.first, whole: true } : { count: m!.claim.count, amount: m!.claim.amount, first: null, whole: m!.claim.valued === m!.claim.count }; });
  const known = each.filter((e) => e.amount !== null), firsts = each.map((e) => e.first).filter((f) => f !== null).sort();
  return { count: sum(each.map((e) => e.count)), amount: known.length ? sum(known.map((e) => e.amount!)) : null, first: firsts[0] ?? null, whole: known.length === each.length && each.every((e) => e.whole) };
}
