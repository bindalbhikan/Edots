// What each portal says it paid against the owner's Tally bank file (the working bank-match).
import { ExternalLink } from 'lucide-react';
import { useState } from 'react';
import { Link } from 'wouter';
import { day, list, monthOf, num, paise, plural, rupees } from '../../lib/format.ts';
import type { BankMatch, BankMonth } from '../../lib/types.ts';
import { Block, Facts, None, Table, useMore } from '../../ui/blocks.tsx';
import type { Head } from '../../ui/blocks.tsx';
import { Picks } from '../../ui/kit.tsx';
import { Notes } from './parts.tsx';

const NAMES: Record<string, string> = { AJIO: 'AJIO', OTHERS: 'Not a portal' };
const name = (portal: string) => NAMES[portal] || portal.charAt(0) + portal.slice(1).toLowerCase();
/** Added over the portals where it is known; not known for any of them = not known. */
const total = (of: BankMonth[], f: (m: BankMonth) => number | null) => { const known = of.map(f).filter((v) => v !== null); return known.length ? known.reduce((a, b) => a + b, 0) : null; };

export function BankPage({ b }: { b: BankMatch }) {
  const months = [...new Set(b.months.map((m) => m.month))].sort().reverse();
  const [picked, setPicked] = useState(''), month = months.includes(picked) ? picked : months[0];
  const of = b.months.filter((m) => m.month === month), checked = of.filter((m) => m.paid !== null), missing = total(checked, (m) => m.missing_count), soon = total(checked, (m) => m.soon);
  const [rows, more] = useMore(b.check, 15), count = total(checked, (m) => m.payouts);
  return (
    <>
      <div className="filters"><Picks label="Month" of={months.map((m) => ({ value: m, label: monthOf(m) }))} picked={month} pick={setPicked} /></div>
      <Facts label="Bank match in short" of={[
        { label: 'Portals say they paid', value: rupees(total(checked, (m) => m.paid)), note: count === null ? 'No whole payment report' : `${plural(count, 'payout')} of ${list(checked.map((m) => name(m.portal)))}` },
        { label: 'Found in the bank', value: rupees(total(checked, (m) => m.found)), note: soon ? `${rupees(soon)} may still come` : 'The same amount, at most 7 days later' },
        { label: 'Not in the bank', value: rupees(total(checked, (m) => m.missing)), note: missing === null ? 'Not checked' : missing ? plural(missing, 'payout') : 'No payout is missing' },
        { label: 'In the bank, in no report', value: rupees(total(checked, (m) => m.unknown)), note: 'Received, but the portal reports no payout' },
      ]} />
      <Block title="Portal by portal" sub={`${monthOf(month)}. A payout of the month's last days may reach the bank in the next month`} end={b.file ? <a className="line" href={b.file} target="_blank" rel="noreferrer">Open the file<ExternalLink size={13} aria-hidden /></a> : null}>
        <Table className="wraps" label="Bank match by portal"><thead><tr><th>Portal</th><th className="n">Payouts</th><th className="n">Portal says paid</th><th className="n">Found in bank</th><th className="n">Not in bank</th><th className="n">Received in bank</th><th>Result</th></tr></thead>
          <tbody>{of.map((m) => <tr key={m.portal}><td>{name(m.portal)}</td><td className="n">{num(m.payouts)}</td><td className="n">{rupees(m.paid)}</td><td className="n">{rupees(m.found)}</td><td className="n">{m.missing ? <strong>{rupees(m.missing)}</strong> : rupees(m.missing)}</td><td className="n">{rupees(m.received)}</td><td className="quiet line">{m.state}</td></tr>)}
            <tr className="sum"><td>Total</td><td /><td /><td /><td /><td className="n">{rupees(total(of, (m) => m.received))}</td><td>As in Tally</td></tr></tbody></Table>
      </Block>
      <Block title="To check" sub={b.check_count > b.check.length ? `The ${num(b.check.length)} largest of ${num(b.check_count)}, every month. The file has all of them.` : 'Every month, the largest first. Nothing is sent to a portal from here.'}>
        <Table folds label="Bank entries and payouts to check"><thead><tr><th>Date</th><th>Portal</th><th>What</th><th>UTR or voucher</th><th className="n">Amount</th><th>What to do</th></tr></thead>
          <tbody>{rows.length ? rows.map((c) => <tr key={`${c.portal} ${c.ref} ${c.date} ${c.amount}`}><td className="line">{day(c.date)} {c.date.slice(0, 4)}</td><td data-label="Portal">{name(c.portal)}{c.account ? ` ${c.account}` : ''}</td><td data-label="What">{c.in_bank ? 'In the bank, in no report' : 'Not in the bank'}</td><td data-label="UTR or voucher">{c.in_bank ? `Voucher ${c.ref || '—'}` : c.ref}</td><td data-label="Amount" className="n">{paise(c.amount)}</td><td data-label="What to do" className="quiet">{c.todo}</td></tr>) : <None of={6}>Nothing to check.</None>}</tbody></Table>{more}
      </Block>
      {b.notes.length ? <Notes of={b.notes} /> : null}
    </>
  );
}

/** One portal's months against the bank, on its Payments page. `b` holds only that portal (`numbersOf`). */
export const BankOfPortal = ({ b }: { b: BankMatch } & Partial<Head>) => (b.months.every((m) => m.paid === null) ? (
  <Block title="What came into the bank" sub="As in your Tally bank file. There is no payout report to check it against" end={<Link href="/money/bank">Bank match</Link>}>
    <Table className="wraps" label="What came into the bank"><thead><tr><th>Month</th><th className="n">Received in bank</th><th>Result</th></tr></thead>
      <tbody>{[...b.months].sort((x, y) => y.month.localeCompare(x.month)).map((m) => <tr key={`${m.month} ${m.portal}`}><td className="line">{monthOf(m.month)}</td><td className="n">{rupees(m.received)}</td><td className="quiet">{m.state}</td></tr>)}</tbody></Table>
  </Block>
) : (
  <Block title="Did its payouts reach the bank?" sub="Each payout against your Tally bank file" end={<Link href="/money/bank">Bank match</Link>}>
    <Table className="wraps" label="Its payouts against the bank"><thead><tr><th>Month</th><th className="n">Portal says paid</th><th className="n">Found in bank</th><th className="n">Not in bank</th><th>Result</th></tr></thead>
      <tbody>{[...b.months].sort((x, y) => y.month.localeCompare(x.month)).map((m) => <tr key={m.month}><td className="line">{monthOf(m.month)}</td><td className="n">{rupees(m.paid)}</td><td className="n">{rupees(m.found)}</td><td className="n">{m.missing ? <strong className="bad">{rupees(m.missing)}</strong> : rupees(m.missing)}</td><td className="quiet">{m.state}</td></tr>)}</tbody></Table>
  </Block>
));
