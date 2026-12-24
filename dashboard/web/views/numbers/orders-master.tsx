// The SUMMARY of each portal's yearly orders master (the working orders-master): the workbook on Drive has every order.
import { useState } from 'react';
import { num, rupees } from '../../lib/format.ts';
import { sentenceCase } from '../../lib/names.ts';
import type { OrdersMaster } from '../../lib/types.ts';
import { Block, Facts, Table } from '../../ui/blocks.tsx';
import { Picks } from '../../ui/kit.tsx';
import { Fresh, Notes } from './parts.tsx';

const name = (portal: string) => (portal === 'AJIO' ? portal : sentenceCase(portal.toLowerCase()));
const words = (s: string) => sentenceCase(s.toLowerCase().replace(/\brto\b/g, 'RTO'));
const ABOUT: Record<string, string> = {
  ORDERS: 'Pieces, by the month they were ordered in', 'OUR STATUS': 'Whether the piece is back with us', PAYMENT: 'What the portal did about the money', AMOUNT: 'As the portal settles it',
  CLAIMS: 'Tickets are counted by order line', 'PROFIT / LOSS': 'Net received less the product cost, only for orders whose money is final',
};

export function OrdersMasterPage({ of }: { of: OrdersMaster[] }) {
  const [picked, setPicked] = useState(''), o = of.find((x) => x.portal === picked) || of[0];
  const total = (row: string) => o.rows.find((r) => r.name === row)?.total ?? null, sum = (...of: string[]) => of.map(total).reduce((a, b) => (a === null || b === null ? null : a + b));
  const net = total('NET PROFIT / LOSS');
  return (
    <>
      <div className="filters"><Picks label="Portal" of={of.map((x) => ({ value: x.portal, label: name(x.portal) }))} picked={o.portal} pick={setPicked} /><Fresh at={o.published_at} /></div>
      <Facts label={`${name(o.portal)} ${o.year} in short`} of={[
        { label: 'Orders', value: num(total('TOTAL ORDERS')), note: `${num(total('DELIVERED'))} delivered, ${num(total('CUSTOMER RETURN'))} returned, ${num(total('RTO'))} RTO` },
        { label: 'Not received back', value: num(sum('RTO NOT RECEIVED', 'RETURN NOT RECEIVED')), note: 'RTO and returned pieces' },
        { label: 'Delivered, not paid', value: num(total('DELIVERED: UNPAID')), note: `${rupees(total('UNPAID, SHOULD GET'))} should come` },
        { label: net !== null && net < 0 ? 'Net loss' : 'Net profit', value: rupees(net === null ? null : Math.abs(net)), note: 'Finished orders, against the cost' },
      ]} />
      <Block title={`Every order of ${name(o.portal)}`} sub="An Excel for each year, April to March: one line per order, with its status, ticket, amounts and profit">
        <ul className="notes">{o.files.map((f) => <li key={f.year}><a href={f.file} target="_blank" rel="noreferrer">Orders master {f.year}</a></li>)}</ul>
      </Block>
      {[...new Set(o.rows.map((r) => r.section))].map((section) => (
        <Block key={section} title={words(section)} sub={ABOUT[section]}>
          <Table label={`${words(section)} by month`}><thead><tr><th>{o.year}</th><th className="n">Total</th>{o.months.map((m) => <th key={m} className="n line">{sentenceCase(m.toLowerCase()).replace('-', ' ')}</th>)}</tr></thead>
            <tbody>{o.rows.filter((r) => r.section === section).map((r) => { const show = r.money ? rupees : num; return <tr key={r.name}><td>{words(r.name)}</td><td className="n"><strong>{show(r.total)}</strong></td>{r.values.map((v, i) => <td key={o.months[i]} className="n">{show(v)}</td>)}</tr>; })}</tbody></Table>
        </Block>
      ))}
      {o.notes.length ? <Notes of={o.notes} /> : null}
    </>
  );
}
