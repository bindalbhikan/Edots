// The page of a portal, or of what is about all portals together: its name, its tabs, and in one line what the open tab is
// for. A portal's tabs read only that portal's share of the numbers (`numbersOf`).
import { CircleAlert } from 'lucide-react';
import { useMemo } from 'react';
import type { ReactNode } from 'react';
import { Link, Redirect } from 'wouter';
import { useNumbers, useSession } from '../../lib/data.ts';
import { when } from '../../lib/format.ts';
import { sentenceCase } from '../../lib/names.ts';
import { PORTALS, partsOf, pathOf, tabsOf } from '../../lib/pages.ts';
import type { Area, Part } from '../../lib/pages.ts';
import { PORTAL_NAMES, UNDER, feesOf, hasReports, inWords, mastersOf, numbersOf, reconsOf } from '../../lib/portals.ts';
import type { PortalId } from '../../lib/portals.ts';
import type { Numbers } from '../../lib/types.ts';
import { Tile } from '../../ui/blocks.tsx';
import { Note, Pending, Strip, useNow } from '../../ui/kit.tsx';
import { WorkingsOf } from '../workings.tsx';
import { Ads } from './ads.tsx';
import { AjioSpfPage, AjioTatPage } from './ajio.tsx';
import { BankPage } from './bank.tsx';
import { GstPage } from './gst.tsx';
import { MyntraSpfPage } from './myntra-spf.tsx';
import { NoticesPage } from './notices.tsx';
import { OrdersMasterPage } from './orders-master.tsx';
import { FlipkartPickups, MyntraCouriers, OrdersPage } from './orders.tsx';
import { Overview } from './overview.tsx';
import { Fresh } from './parts.tsx';
import { MoneyPage, PaymentsPage } from './payments.tsx';
import { ReorderPage } from './reorder.tsx';
import { ReturnReconPage } from './return-recon.tsx';
import { ReturnsPage } from './returns.tsx';
import { SalePage } from './sale.tsx';
import { StockPage } from './stock.tsx';
import { VmsPage } from './vms.tsx';

// `at`: when it was read. A page with several sources says it beside each of them instead.
// `ran`: one run reads every portal, so when it has nothing of this one, that is known and not still to come.
interface View { has: (n: Numbers) => unknown; view: (n: Numbers) => ReactNode; at?: (n: Numbers) => string | undefined; monthly?: boolean; ran?: (n: Numbers) => unknown }
const sale = (name?: string): View => ({ has: (n) => n.sale, view: (n) => <SalePage sale={n.sale!} today={n.sale_today} name={name} />, at: (n) => n.sale?.published_at, ran: (n) => n.sale });
const returns: View = { has: (n) => n.returns || n.returns_year, view: (n) => <ReturnsPage month={n.returns} year={n.returns_year} />, at: (n) => n.returns?.published_at || n.returns_year?.published_at, monthly: true };
const notReceived: View = { has: (n) => n.return_recon, view: (n) => <ReturnReconPage recon={n.return_recon!} />, at: (n) => n.return_recon?.published_at, ran: (n) => n.return_recon };
const penalties = (id?: PortalId): View => ({ has: (n) => n.notices, view: (n) => <NoticesPage n={n.notices!} id={id} />, at: (n) => n.notices?.published_at });

const OF_PORTAL: Record<string, (id: PortalId) => View> = {
  sale: (id) => sale(PORTAL_NAMES[id]),
  orders: () => ({ has: (n) => n.order_recon || n.myntra_tat || n.flipkart_tat, at: (n) => n.order_recon?.published_at, ran: (n) => n.order_recon,
    view: (n) => <>{n.order_recon ? <OrdersPage recon={n.order_recon} /> : null}{n.myntra_tat ? <MyntraCouriers t={n.myntra_tat} /> : null}{n.flipkart_tat ? <FlipkartPickups t={n.flipkart_tat} /> : null}</> }),
  videos: () => ({ has: (n) => n.vms || n.vms_erp, view: (n) => <VmsPage vms={n.vms} erp={n.vms_erp} /> }),
  pickups: () => ({ has: (n) => n.ajio_tat, view: (n) => <AjioTatPage tat={n.ajio_tat!} />, at: (n) => n.ajio_tat?.published_at }),
  returns: () => returns,
  'not-received': () => notReceived,
  claims: (id) => (id === 'ajio' ? { has: (n) => n.ajio_spf, view: (n) => <AjioSpfPage spf={n.ajio_spf!} />, at: (n) => n.ajio_spf?.published_at }
    : { has: (n) => Object.keys(n.myntra_spf?.accounts || {}).length, view: (n) => <MyntraSpfPage spf={n.myntra_spf!} />, at: (n) => n.myntra_spf?.published_at }),
  payments: (id) => ({ has: (n) => reconsOf(n).length || feesOf(n).length || n.claims_due || n.bank_match || n.myntra_payment,
    view: (n) => <PaymentsPage r={reconsOf(n)[0]} fees={feesOf(n)[0]} due={n.claims_due} bank={n.bank_match} paid={n.myntra_payment} title={PORTAL_NAMES[id]} />, ran: (n) => !hasReports(id) && n.bank_match }),
  ads: () => ({ has: (n) => n.myntra_ads?.accounts?.length || n.ajio_ads?.months?.length, view: (n) => <Ads myntra={n.myntra_ads} ajio={n.ajio_ads} /> }),
  penalties: (id) => penalties(id),
  year: () => ({ has: (n) => mastersOf(n).length, view: (n) => <OrdersMasterPage o={mastersOf(n)[0]} />, at: (n) => mastersOf(n)[0]?.published_at }),
};
const TOGETHER: Record<string, View> = {
  'sale/sale': sale(),
  'orders/orders': { has: (n) => n.order_recon, view: (n) => <OrdersPage recon={n.order_recon!} />, at: (n) => n.order_recon?.published_at },
  'returns/rate': returns,
  'returns/not-received': notReceived,
  'money/claim': { has: (n) => reconsOf(n).length, view: (n) => <MoneyPage of={reconsOf(n)} fees={feesOf(n)} due={n.claims_due} />, at: (n) => n.claims_due?.published_at || reconsOf(n)[0]?.published_at, monthly: true },
  'money/bank': { has: (n) => n.bank_match?.months.length, view: (n) => <BankPage b={n.bank_match!} />, at: (n) => n.bank_match?.published_at, monthly: true },
  'money/gst': { has: (n) => n.gst, view: (n) => <GstPage g={n.gst!} />, at: (n) => n.gst?.published_at, monthly: true },
  'money/penalties': penalties(),
  'stock/now': { has: (n) => n.stock || n.listings || n.deadstock, view: (n) => <StockPage s={n.stock} listings={n.listings} dead={n.deadstock} />, at: (n) => n.stock?.published_at },
  'stock/reorder': { has: (n) => n.reorder, view: (n) => <ReorderPage r={n.reorder!} />, at: (n) => n.reorder?.published_at, monthly: true },
};

const stopped = (n: Numbers | undefined, part: Part) => (n ? part.bots.filter((b) => n[`run_${b}`]?.ok === false) : []);

/** Said in place of numbers that are not there: a run that has nothing of this portal is not the same as no run yet. */
const missing = (all: Numbers, v: View, id?: PortalId) => (id && v.ran?.(all) ? `The last run has nothing of ${inWords(id)}.` : "No numbers yet. They appear after the working's next run.");

export function AreaPage({ area, part }: { area: Area; part?: string }) {
  const numbers = useNumbers(), all = numbers.data, session = useSession().data, id = area.portal;
  const n = useMemo(() => (all && id ? numbersOf(all, id) : all), [all, id]);
  const parts = partsOf(area, session), here = part ? parts.find((p) => p.id === part) : parts[0];
  if (!here || (part && here === parts[0])) return <Redirect to={`/${area.id}`} replace />;
  const v = here.id === 'overview' || here.id === 'workings' ? undefined : id ? OF_PORTAL[here.id](id) : TOGETHER[`${area.id}/${here.id}`];
  const tabs = tabsOf(area, parts), tab = tabs.find((t) => t.parts.includes(here))!, failed = (of: Part[]) => (of.some((p) => stopped(n, p).length) ? <CircleAlert aria-label="Its last run failed" /> : null);
  return (
    <div className="page">
      <header className="page-head area-head">
        <div className="area-name">{id ? <Tile of={id} big /> : null}<div><h1>{area.label}</h1><p className="quiet">{here.about}</p></div></div>
        {n && v?.at ? <Fresh at={v.at(n)} monthly={v.monthly} /> : null}
      </header>
      {tabs.length > 1 ? <Strip className="tabs" label={`Parts of ${area.label}`} at={`${area.id}/${tab.label}`}>{tabs.map((t) => <Link key={t.label} href={pathOf(area, t.parts[0])} aria-current={t === tab ? 'page' : undefined}>{t.label}{failed(t.parts)}</Link>)}</Strip> : null}
      {tab.parts.length > 1 ? <Strip className="subtabs" label={`${tab.label} of ${area.label}`} at={here.id}>{tab.parts.map((p) => <Link key={p.id} href={pathOf(area, p)} aria-current={p === here ? 'page' : undefined}>{p.label}{failed([p])}</Link>)}</Strip> : null}
      {here.id === 'workings' ? <WorkingsOf portal={area.label} /> : !n ? <Pending query={numbers} what="the numbers" /> : !v ? <Overview area={area} parts={parts} n={n} under={PORTALS.filter((a) => UNDER[a.portal!] === id).map((a) => ({ area: a, n: numbersOf(all!, a.portal!) }))} missing={(p) => missing(all!, OF_PORTAL[p.id](id!), id)} />
        : <Shown key={`${area.id}/${here.id}`} n={n} part={here} v={v} none={missing(all!, v, id)} />}
    </div>
  );
}
function Shown({ n, part, v, none }: { n: Numbers; part: Part; v: View; none: string }) {
  const now = useNow();
  return (
    <>
      {stopped(n, part).map((b) => { const r = n[`run_${b}`]!; return <Note key={b} tone="bad"><p><strong>The last run failed ({when(r.started_at, now).replace(/^Yesterday/, 'yesterday')}).</strong> What is shown is from the run before.</p>{r.error ? <p className="quiet">{sentenceCase(r.error)}</p> : null}</Note>; })}
      {v.has(n) ? v.view(n) : <Note><p>{none}</p></Note>}
    </>
  );
}
