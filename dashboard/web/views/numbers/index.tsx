// The numbers each working brings after its run, one topic at a time.
import { CircleAlert } from 'lucide-react';
import { useEffect } from 'react';
import type { ReactNode } from 'react';
import { Link, Redirect } from 'wouter';
import { useNumbers } from '../../lib/data.ts';
import { when } from '../../lib/format.ts';
import { sentenceCase } from '../../lib/names.ts';
import { TOPICS } from '../../lib/pages.ts';
import type { Numbers as All } from '../../lib/types.ts';
import { Note, Pending, Strip, useNow } from '../../ui/kit.tsx';
import { Ads } from './ads.tsx';
import { AjioSpfPage, AjioTatPage } from './ajio.tsx';
import { BankPage } from './bank.tsx';
import { GstPage } from './gst.tsx';
import { MyntraSpfPage } from './myntra-spf.tsx';
import { NoticesPage } from './notices.tsx';
import { OrdersMasterPage } from './orders-master.tsx';
import { OrdersPage } from './orders.tsx';
import { Fresh } from './parts.tsx';
import { PaymentsPage } from './payments.tsx';
import { ReorderPage } from './reorder.tsx';
import { ReturnReconPage } from './return-recon.tsx';
import { ReturnsPage } from './returns.tsx';
import { SalePage } from './sale.tsx';
import { VmsPage } from './vms.tsx';

const LAST = 'edots-topic';
const remembered = () => { try { return localStorage.getItem(LAST); } catch { return null; } };
// `at`: when it was read. A page with two sources says it beside each of them instead.
const VIEWS: Record<string, { has: (n: All) => unknown; view: (n: All) => ReactNode; at?: (n: All) => string | undefined; monthly?: boolean }> = {
  sale: { has: (n) => n.sale, view: (n) => <SalePage sale={n.sale!} today={n.sale_today} />, at: (n) => n.sale?.published_at },
  orders: { has: (n) => n.order_recon, view: (n) => <OrdersPage recon={n.order_recon!} />, at: (n) => n.order_recon?.published_at },
  'orders-master': { has: (n) => n.orders_master_myntra || n.orders_master_flipkart || n.orders_master_ajio, view: (n) => <OrdersMasterPage of={[n.orders_master_myntra, n.orders_master_flipkart, n.orders_master_ajio].filter((o) => o != null)} /> },
  vms: { has: (n) => n.vms || n.vms_erp, view: (n) => <VmsPage vms={n.vms} erp={n.vms_erp} /> },
  'ajio-tat': { has: (n) => n.ajio_tat, view: (n) => <AjioTatPage tat={n.ajio_tat!} />, at: (n) => n.ajio_tat?.published_at },
  'ajio-spf': { has: (n) => n.ajio_spf, view: (n) => <AjioSpfPage spf={n.ajio_spf!} />, at: (n) => n.ajio_spf?.published_at },
  'myntra-spf': { has: (n) => Object.keys(n.myntra_spf?.accounts || {}).length, view: (n) => <MyntraSpfPage spf={n.myntra_spf!} />, at: (n) => n.myntra_spf?.published_at },
  returns: { has: (n) => n.returns || n.returns_year, view: (n) => <ReturnsPage month={n.returns} year={n.returns_year} />, at: (n) => n.returns?.published_at || n.returns_year?.published_at, monthly: true },
  payments: { has: (n) => n.recon_myntra || n.recon_flipkart || n.recon_ajio, view: (n) => <PaymentsPage of={[n.recon_myntra, n.recon_flipkart, n.recon_ajio].filter((r) => r != null)} fees={[n.fee_myntra, n.fee_flipkart, n.fee_ajio].filter((f) => f != null)} due={n.claims_due} /> },
  bank: { has: (n) => n.bank_match?.months.length, view: (n) => <BankPage b={n.bank_match!} />, at: (n) => n.bank_match?.published_at, monthly: true },
  gst: { has: (n) => n.gst, view: (n) => <GstPage g={n.gst!} />, at: (n) => n.gst?.published_at, monthly: true },
  reorder: { has: (n) => n.reorder, view: (n) => <ReorderPage r={n.reorder!} />, at: (n) => n.reorder?.published_at, monthly: true },
  'return-recon': { has: (n) => n.return_recon, view: (n) => <ReturnReconPage recon={n.return_recon!} />, at: (n) => n.return_recon?.published_at },
  ads: { has: (n) => n.myntra_ads?.accounts?.length || n.ajio_ads?.months?.length, view: (n) => <Ads myntra={n.myntra_ads} ajio={n.ajio_ads} /> },
  notices: { has: (n) => n.notices, view: (n) => <NoticesPage n={n.notices!} />, at: (n) => n.notices?.published_at },
};
const SOURCE: Record<string, string> = { myntra_ads: 'Myntra ads: the', ajio_ads: 'AJIO ads: the' };

export function Numbers({ topic }: { topic?: string }) {
  const numbers = useNumbers(), now = useNow(), here = TOPICS.find((t) => t.id === topic), n = numbers.data;
  useEffect(() => { if (here) try { localStorage.setItem(LAST, here.id); } catch { /* the first topic opens next time */ } }, [here]);
  if (!here) return <Redirect to={`/numbers/${TOPICS.find((t) => t.id === remembered())?.id || 'sale'}`} replace />;
  const v = VIEWS[here.id], failed = n ? here.bots.map((b) => ({ b, r: n[`run_${b}`] })).filter((x) => x.r && !x.r.ok) : [];
  return (
    <div className="page">
      <header className="page-head numbers-head"><h1>Numbers</h1>
        <Strip className="tabs" label="Topics" at={here.id}>{TOPICS.map((t) => <Link key={t.id} href={`/numbers/${t.id}`} aria-current={t === here ? 'page' : undefined}>{t.label}{n && t.bots.some((b) => n[`run_${b}`]?.ok === false) ? <CircleAlert aria-label="Its last run failed" /> : null}</Link>)}</Strip>
        {n && v.at ? <Fresh at={v.at(n)} monthly={v.monthly} /> : null}</header>
      {!n ? <Pending query={numbers} what="the numbers" /> : (
        <>
          {failed.map(({ b, r }) => <Note key={b} tone="bad"><p><strong>{SOURCE[b] || 'The'} last run failed ({when(r!.started_at, now).replace(/^Yesterday/, 'yesterday')}).</strong> What is shown is from the run before.</p>{r!.error ? <p className="quiet">{sentenceCase(r!.error)}</p> : null}</Note>)}
          {v.has(n) ? v.view(n) : <Note><p>No numbers yet. They appear after the working's next run.</p></Note>}
        </>
      )}
    </div>
  );
}
