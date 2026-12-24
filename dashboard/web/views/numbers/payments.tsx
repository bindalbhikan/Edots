import { ExternalLink } from 'lucide-react';
import { useState } from 'react';
import { day, monthOf, num, plural, rupees } from '../../lib/format.ts';
import type { Fees, Owed, Recon } from '../../lib/types.ts';
import { Block, Facts, None, Row, Table, useMore } from '../../ui/blocks.tsx';
import { Note, Picks } from '../../ui/kit.tsx';
import { FeeCheck } from './fees.tsx';
import { Fresh } from './parts.tsx';

const NAMES: Record<string, string> = { MYNTRA: 'Myntra', FLIPKART: 'Flipkart', AJIO: 'AJIO' };
const name = (r: Recon) => NAMES[r.portal] || r.portal;
// the amount of some of them is not known: what is shown is the sum of the others
const money = (o: Owed) => `${rupees(o.amount)}${o.amount !== null && o.valued < o.count ? '*' : ''}`;
const known = (o: Owed) => (o.valued < o.count ? `, the amount of ${num(o.count - o.valued)} is not known` : '');

/** What each portal still owes, from the monthly payment reconciliation. Nothing here is sent to a portal. */
export function PaymentsPage({ of, fees }: { of: Recon[]; fees: Fees[] }) {
  const [picked, setPicked] = useState(''), r = of.find((x) => x.portal === picked) || of[0], f = fees.find((x) => x.portal === r.portal);
  return (
    <>
      <Block title="Money to claim, by portal" sub="Orders not paid, short paid or charged too much, once their payment is due">
        <Table label="Money to claim, by portal"><thead><tr><th>Portal</th><th className="n">Orders</th><th className="n">To claim</th><th className="n">Payout to check</th><th>Payments read up to</th></tr></thead>
          <tbody>{of.map((x) => <tr key={x.portal}><td><strong>{name(x)}</strong></td><td className="n">{num(x.claim.count)}</td><td className="n"><strong>{money(x.claim)}</strong></td><td className="n">{money(x.missing)}</td><td className="quiet">{x.paid_to ? day(x.paid_to) : '—'}</td></tr>)}</tbody></Table>
        {of.some((x) => x.claim.valued < x.claim.count || x.missing.valued < x.missing.count) ? <p className="under">* The amount of some orders is not known. It is missing here.</p> : null}
      </Block>
      <div className="filters"><Picks label="Portal" of={of.map((x) => ({ value: x.portal, label: name(x) }))} picked={r.portal} pick={setPicked} /><Fresh at={r.published_at} monthly /></div>
      <OnePortal key={r.portal} r={r} />
      {f ? <FeeCheck key={`fees ${f.portal}`} f={f} name={name(r)} /> : null}
    </>
  );
}

function OnePortal({ r }: { r: Recon }) {
  const [orders, more] = useMore(r.orders, 15), accounts = r.orders.some((o) => o.account);
  return (
    <>
      {r.missing.count ? <Note tone="warn"><p><strong>{plural(r.missing.count, 'order')} ({money(r.missing)}) seem to belong to a payout that is not in the payment reports.</strong> Look for it in the portal and in the bank before asking for these.</p>
        <details><summary>Delivered on these days</summary>{r.missing.days.map((d) => <p key={`${d.account} ${d.day}`}>{d.account ? `${d.account}, ` : ''}{day(d.day)} {d.day.slice(0, 4)}: {plural(d.count, 'order')}, {rupees(d.amount)}</p>)}</details></Note> : null}
      <Facts across={3} label={`${name(r)} payments in short`} of={[
        { label: 'To claim', value: money(r.claim), note: `${plural(r.claim.count, 'order')}${known(r.claim)}` },
        { label: 'Of these, the amount is an estimate', value: num(r.claim.estimated), note: 'Not paid, so worked out from what similar orders got' },
        { label: 'Left out, payment not known', value: num(r.left_out), note: r.left_out_months || 'Every order was checked' },
      ]} />
      <Row>
        <Block w={6} title="What was found" sub="Each order is counted once">
          <Table className="wraps" label="What was found"><thead><tr><th>Finding</th><th className="n">Orders</th><th className="n">Amount</th><th>What to do</th></tr></thead>
            <tbody>{r.problems.length ? r.problems.map((p) => <tr key={p.name}><td>{p.name}</td><td className="n">{num(p.count)}</td><td className="n">{money(p)}</td><td className="quiet">{p.todo}</td></tr>) : <None of={4}>Nothing was found.</None>}</tbody></Table>
        </Block>
        <Block w={6} title="By order month" sub="Only orders whose payment is due">
          <Table label="By order month"><thead><tr><th>Month</th><th className="n">Should get</th><th className="n">Received</th><th className="n">To claim</th></tr></thead>
            <tbody>{r.months.length ? r.months.map((m) => <tr key={m.month}><td>{monthOf(m.month)}</td><td className="n">{rupees(m.should)}</td><td className="n">{rupees(m.received)}</td><td className="n">{rupees(m.claim)}</td></tr>) : <None of={4}>No month yet.</None>}</tbody></Table>
        </Block>
      </Row>
      <Block title="Orders to claim" sub={r.claim.count > r.orders.length ? `The ${num(r.orders.length)} with the largest known amounts. The claim file has every order with a known amount.` : 'The largest amount first'}
        end={r.file ? <a className="line" href={r.file} target="_blank" rel="noreferrer">Open the claim file<ExternalLink size={13} aria-hidden /></a> : null}>
        <Table folds label="Orders to claim"><thead><tr>{accounts ? <th>Account</th> : null}<th>Order</th><th>SKU</th><th>Ordered</th><th>Problem</th><th className="n">Amount</th></tr></thead>
          <tbody>{orders.length ? orders.map((o, i) => <tr key={`${o.order} ${o.sku} ${i}`}>{accounts ? <td data-label="Account">{o.account}</td> : null}<td data-label="Order" className="line">{o.order}</td><td data-label="SKU">{o.sku || '—'}</td><td data-label="Ordered" className="line">{day(o.date)} {o.date.slice(0, 4)}</td><td data-label="Problem">{o.problem}</td><td data-label="Amount" className="n">{o.estimated ? 'about ' : ''}{rupees(o.amount)}</td></tr>) : <None of={accounts ? 6 : 5}>No order to claim.</None>}</tbody></Table>{more}
      </Block>
    </>
  );
}
