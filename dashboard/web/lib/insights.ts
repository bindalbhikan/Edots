// "Worth a look": what stands out in the numbers the workings brought, in plain words, the most pressing first. Each rule
// needs its own figures; without them it says nothing.
import { allAccounts, growth, sameDays, sameMonth, vmsTotals, worth } from './brief.ts';
import { day, list, monthBefore, monthName, monthTitle, num, percent, plural, rupees, share } from './format.ts';
import { calm } from './names.ts';
import { portalOf, wholeOf } from './portals.ts';
import type { PortalId } from './portals.ts';
import type { Numbers } from './types.ts';

export interface Insight { key: string; tone: 'bad' | 'look' | 'good'; title: string; detail: string; to?: string }

/** Of all portals or, with `id`, of one (then `n` is that portal's share, `numbersOf`). Each leads to the page that shows more. */
export function insights(n: Numbers, id?: PortalId): Insight[] {
  const out: Insight[] = [], add = (tone: Insight['tone'], key: string, title: string, detail: string, to?: string) => out.push({ key, tone, title, detail, to });
  if (n.ajio_spf?.errors?.length) add('bad', 'ajio-paused', 'AJIO claims are paused', `The last run raised no ticket, because ${n.ajio_spf.errors.length === 1 ? 'one of its sources' : `${num(n.ajio_spf.errors.length)} of its sources`} could not be read.`, '/ajio/claims');

  const scan = n.vms?.days?.at(-1), [orders, seen] = scan ? vmsTotals(scan.codes) : [0, 0];
  const none = (n.vms?.days || []).slice(-8, -1).filter((d) => { const [o, v] = vmsTotals(d.codes); return o >= 20 && v / o < 0.05; });
  if (none.length) add('bad', 'vms-days', `No packing videos on ${list(none.map((d) => day(d.date)))}`, `VMS has none, or nearly none, of the ${num(none.reduce((a, d) => a + vmsTotals(d.codes)[0], 0))} Myntra orders packed for ${none.length === 1 ? 'that day' : 'those days'}. Ask the warehouse if they were recorded.`, '/myntra/videos');
  if (scan && orders >= 20 && !seen) add('bad', 'vms', `No packing video on ${day(scan.date)}`, `Not one of ${num(orders)} Myntra orders was scanned. Without a video a wrong return is hard to dispute.`, '/myntra/videos');
  else if (scan && orders >= 20 && share(seen, orders) < 80) add('look', 'vms', `${num(orders - seen)} orders without a packing video`, `Only ${percent(share(seen, orders))} of the Myntra orders of ${day(scan.date)} have one.`, '/myntra/videos');

  if (n.stock?.out) {
    const top = n.stock.styles.filter((s) => s.sizes.some((z) => !z.stock)).slice(0, 3).map((s) => s.style);
    add('bad', 'stock', `${plural(n.stock.out, 'selling size')} out of stock`, `About ${num(n.stock.lost)} units a day are not sold.${top.length ? ` The most: ${list(top)}.` : ''}`, '/stock');
  }
  if (n.ajio_tat) {
    const late = n.ajio_tat.pickup_pending.filter((p) => p.over), by = new Map<string, number>();
    for (const p of late) by.set(p.courier, (by.get(p.courier) || 0) + 1);
    const most = [...by].sort((a, b) => b[1] - a[1])[0];
    if (most) add('look', 'ajio-late', `${plural(late.length, 'AJIO parcel')} not picked up in time`, `${num(most[1])} of them wait for ${most[0]}.`, '/ajio/pickups');
  }
  if (n.myntra_tat?.orders) {
    const { late, ours, orders: all } = n.myntra_tat;
    if (share(late, all) >= 5) add('look', 'myntra-late', `${percent(share(late, all))} of the Myntra orders left late`, `${num(late)} of ${num(all)}, ${day(n.myntra_tat.from)} to ${day(n.myntra_tat.to)}: ${num(ours)} packed late by us, ${num(late - ours)} picked up late by the courier.`, '/myntra/orders');
  }
  if (n.listings?.not_listed) add('look', 'listings', `${plural(n.listings.not_listed, 'listing')} in stock but shown as empty`, `${n.listings.channels[0] ? `The most on ${calm(n.listings.channels[0].channel)}: ${num(n.listings.channels[0].not_listed)}. ` : ''}An inventory push usually puts them right.`, '/stock');

  const claims = Object.values(n.myntra_spf?.accounts || {}), now = claims.length ? allAccounts(claims).claims.ELIGIBLE : undefined;
  if (now?.count) add('look', 'myntra-claim', `${plural(now.count, 'Myntra return')} can be claimed now`, worth(now) === '—' ? 'Their order value is not known yet.' : `${worth(now)} order value.`, '/myntra/claims');
  const lost = n.ajio_spf?.stand?.not_here;
  if (lost?.count) add('look', 'ajio-lost', `${plural(lost.count, 'AJIO return')} delivered per AJIO, not received by the warehouse`, `${rupees(lost.value)} invoice value. ${num(lost.count - lost.with_ticket)} without a ticket.`, '/ajio/claims');

  if (n.sale?.days?.length) {
    const month = n.sale.days.filter((d) => sameMonth(d.date, n.sale!.day)), upto = Number(month.at(-1)?.date.slice(8) || 0), past = monthBefore(n.sale.day);
    const before = n.sale.days.filter((d) => d.date.startsWith(past) && Number(d.date.slice(8)) <= upto);
    // the units named are the ones compared: a day not known in one of the two months counts in neither
    const moved = n.sale.channels.map((c) => { const s = sameDays(month, before, [c]); return { c, by: growth(month, before, [c]), now: s.a, then: s.b, days: s.days, upto: s.upto }; }).filter((x) => x.by !== null && x.then >= 100 && Math.abs(x.by) >= 15)
      .sort((a, b) => Math.abs(b.now - b.then) - Math.abs(a.now - a.then));
    const say = (x: (typeof moved)[number]) => `${num(x.now)} units ${x.days === x.upto ? `from 1 to ${x.upto}` : `on the ${x.days} known days up to ${x.upto}`} ${monthName(n.sale!.day)}, ${num(x.then)} in the same days of ${monthName(`${past}-01`)}.`;
    const down = moved.find((x) => x.by! < 0), up = moved.find((x) => x.by! > 0);
    if (down) add('bad', 'sale-down', `${calm(down.c)} sells ${percent(-down.by!)} less than last month`, say(down), `/${portalOf(down.c)}/sale`);
    if (up) add('good', 'sale-up', `${calm(up.c)} sells ${percent(up.by!)} more than last month`, say(up), `/${portalOf(up.c)}/sale`);
  }
  if (n.myntra_ads) {
    const wallets = n.myntra_ads.accounts.filter((a) => a.wallet != null && a.week.SPEND > 0), low = wallets.map((a) => ({ a, days: (a.wallet! + (a.pla_credit || 0)) / (a.week.SPEND / 7) })).sort((x, y) => x.days - y.days)[0];
    if (low && low.days < 3) add('bad', 'wallet', `The Myntra ads wallet is nearly empty`, `${rupees(low.a.wallet)} is left, and ${rupees(low.a.week.SPEND / 7)} is spent on a day. The ads stop when it is used up.`, '/myntra/ads');
    if (n.myntra_ads.styles?.pause) add('look', 'ads-pause', `${plural(n.myntra_ads.styles.pause, 'style')} in ads sold nothing`, `${rupees(n.myntra_ads.styles.pause_spend)} spent on them in 30 days. Pause them.`, '/myntra/ads');
  }
  const all = wholeOf(n.returns, id)?.detail, worst = all?.categories?.filter((c) => c.sold >= 100 && c.rate >= all.rate * 1.15).sort((a, b) => b.rate - a.rate)[0];
  if (all && worst) add('look', 'returns', `${calm(worst.name)} comes back the most`, `${percent(worst.rate)} returned in ${monthTitle(n.returns!.month)}, against ${percent(all.rate)} over all.`, id ? `/${id}/returns` : '/returns');
  // one portal's own page, or the one with all portals side by side
  const finesOf = (of: { portal: string }[]) => { const portals = [...new Set(of.map((x) => portalOf(x.portal)))]; return portals.length === 1 ? `/${portals[0]}/penalties` : '/money/penalties'; };
  const fell = n.notices?.standing.filter((s) => s.worse && s.tier) || [], news = n.notices?.notices.filter((x) => x.new) || [];
  if (fell.length) add('bad', 'tier', `${plural(fell.length, 'portal tier')} went down`, `${list(fell.slice(0, 3).map((s) => `${calm(s.portal)}${s.account ? ` ${s.account}` : ''}, ${s.measure.replace(/: tier$/, '').toLowerCase()}: ${s.before} to ${s.value}`))}.`, finesOf(fell));
  if (n.notices?.drops.length) add('look', 'rating', `${plural(n.notices.drops.length, 'Myntra style')} lost stars`, 'Their rating fell by 0.2 or more in about a month.', '/myntra/penalties');
  if (news.length) add('look', 'notices', `${plural(news.length, 'new portal announcement')}`, `The newest: ${news[0].title}`, finesOf(news));
  const gone = n.return_recon?.portals.filter((p) => p.missing > p.claimed) || [], loose = gone.reduce((a, p) => a + p.missing - p.claimed, 0);
  if (loose) add('look', 'not-received', `${plural(loose, 'returned piece')} never reached the warehouse`, `Delivered back per ${list(gone.map((p) => calm(p.portal)))}, with no claim yet. Search the warehouse first.`, id ? `/${id}/not-received` : '/returns/not-received');
  if (n.labels?.cancelled) add('look', 'labels', `${plural(n.labels.cancelled, 'label')} printed for a cancelled order`, 'Keep these parcels back.');
  if (n.gst?.missing.length) add('look', 'gst', `${plural(n.gst.missing.length, 'file')} missing for the GST of ${monthTitle(n.gst.month)}`, `${list(n.gst.missing.slice(0, 3))}${n.gst.missing.length > 3 ? ' and more' : ''}. Put them in the GST input folder, then make the report again.`, '/money/gst');
  if (n.reorder?.pieces) add('look', 'reorder', `${plural(n.reorder.styles_count, 'style')} to make again`, `${num(n.reorder.pieces)} pieces in ${plural(n.reorder.skus, 'size')}, ${num(n.reorder.out)} of them out of stock now.`, '/stock/reorder');
  if (n.deadstock?.dead) add('look', 'dead', `${plural(n.deadstock.dead, 'SKU')} sold nothing in ${num(n.deadstock.days)} days`, `${num(n.deadstock.dead_units)} pieces lie in stock.`, '/stock');
  const rank = { bad: 0, look: 1, good: 2 };
  return out.sort((a, b) => rank[a.tone] - rank[b.tone]);
}
