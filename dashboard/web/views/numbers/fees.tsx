import { ExternalLink } from 'lucide-react';
import { day, monthOf, num, percent, plural, rupees } from '../../lib/format.ts';
import type { Fees } from '../../lib/types.ts';
import { Block, Facts, Group, None, Row, Table, useMore } from '../../ui/blocks.tsx';
import { Fresh } from './parts.tsx';

/** What one portal charged on its paid orders against the rate its calculator had on the order's day. Nothing here is sent to a portal. */
export function FeeCheck({ f, name }: { f: Fees; name: string }) {
  const [orders, more] = useMore(f.list, 8), accounts = f.list.some((o) => o.account);
  const file = f.file ? <a className="line" href={f.file} target="_blank" rel="noreferrer">Open the file<ExternalLink size={13} aria-hidden /></a> : null;
  const which = f.judged ? 'Paid orders' : 'Invoiced orders, paid or not';     // AJIO's invoice tells what it keeps, weeks before it pays
  const span = f.from && f.to ? `${which}, ${day(f.from)} to ${day(f.to)} ${f.to.slice(0, 4)}` : which;
  return (
    <Group fold title={`Fees ${name} charged`} sub={f.judged ? "Against the calculator's rate on the order's day" : null} end={<Fresh at={f.published_at} monthly />}>
      {f.judged ? <Facts across={3} label={`${name} fees in short`} of={[
        { label: 'Charged more than the rate', value: rupees(f.over.amount), note: !f.over.count ? (f.checked ? 'No order was charged more' : 'No order could be checked') : `${plural(f.over.count, 'order')}${f.checked ? '' : ', above the rate the bill itself states'}` },
        { label: 'Orders checked', value: f.checked ? num(f.checked) : '—', note: f.checked ? 'A rate was saved for their day' : 'No paid order is from a day with a saved rate yet' },
        { label: 'Not checked', value: num(f.no_rate), note: f.no_rate ? 'No rate was saved for their day' : 'Every order was checked' },
      ]} /> : null}
      <Row>
        <Block w={f.judged ? 6 : 12} title="By order month" sub={f.judged ? span : `${span}. No calculator has ${name}'s rate, so this is only what it kept of the selling price`} end={f.judged ? null : file}>
          <Table label={`${name} fees by order month`}><thead><tr><th>Month</th><th className="n">Orders</th><th className="n">{f.judged ? 'Commission' : 'Kept'}</th>{f.judged ? <><th className="n">Other fees, per order</th><th className="n">Charged more</th></> : null}</tr></thead>
            <tbody>{f.months.length ? f.months.map((m) => <tr key={m.month}><td>{monthOf(m.month)}</td><td className="n">{num(m.orders)}</td><td className="n">{percent(m.commission_pct)}</td>{f.judged ? <><td className="n">{rupees(m.fees_order)}</td><td className="n">{m.checked || m.over ? num(m.over) : '—'}</td></> : null}</tr>) : <None of={f.judged ? 5 : 3}>No month yet.</None>}</tbody></Table>
        </Block>
        {f.judged ? <Block w={6} title="Not on the rate card" sub="Taken by the portal, but in no calculator. Returned orders are left out">
          <Table className="wraps" label="Fees not on the rate card"><thead><tr><th>Fee</th><th className="n">Orders</th><th className="n">Amount</th><th>Order days</th></tr></thead>
            <tbody>{f.extras.length ? f.extras.map((x) => <tr key={x.name}><td>{x.name}</td><td className="n">{num(x.orders)}</td><td className="n">{rupees(x.amount)}</td><td className="quiet">{day(x.from)} to {day(x.to)}</td></tr>) : <None of={4}>Nothing was found.</None>}</tbody></Table>
        </Block> : null}
      </Row>
      {f.judged ? <Block title="Orders charged more" sub={f.over.count > f.list.length ? `The ${num(f.list.length)} with the largest amounts. The file has every order.` : 'The largest amount first'} end={file}>
        <Table folds label="Orders charged more"><thead><tr>{accounts ? <th>Account</th> : null}<th>Order</th><th>SKU</th><th>Ordered</th><th>What</th><th className="n">Charged more</th></tr></thead>
          <tbody>{orders.length ? orders.map((o, i) => <tr key={`${o.order} ${o.sku} ${i}`}>{accounts ? <td data-label="Account">{o.account}</td> : null}<td data-label="Order" className="line">{o.order}</td><td data-label="SKU">{o.sku || '—'}</td><td data-label="Ordered" className="line">{day(o.date)} {o.date.slice(0, 4)}</td><td data-label="What">{o.why}</td><td data-label="Charged more" className="n">{rupees(o.amount)}</td></tr>) : <None of={accounts ? 6 : 5}>No order was charged more.</None>}</tbody></Table>{more}
      </Block> : null}
    </Group>
  );
}
