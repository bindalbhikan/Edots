import { ExternalLink } from 'lucide-react';
import { Link } from 'wouter';
import { day, dayStart, list, monthOf, monthTitle, num, plural, rupees } from '../../lib/format.ts';
import type { BankMatch, ClaimsDue, Fees, MyntraPayment, Owed, Recon } from '../../lib/types.ts';
import { Block, Facts, Group, None, Row, Table, useMore } from '../../ui/blocks.tsx';
import type { Head } from '../../ui/blocks.tsx';
import { Note } from '../../ui/kit.tsx';
import { BankOfPortal } from './bank.tsx';
import { FeeCheck } from './fees.tsx';
import { Fresh } from './parts.tsx';

const NAMES: Record<string, string> = { MYNTRA: 'Myntra', FLIPKART: 'Flipkart', AJIO: 'AJIO' };
const name = (r: Recon) => NAMES[r.portal] || r.portal;
// the amount of some of them is not known: what is shown is the sum of the others
const money = (o: Owed) => `${rupees(o.amount)}${o.amount !== null && o.valued < o.count ? '*' : ''}`;
const known = (o: Owed) => (o.valued < o.count ? `, the amount of ${num(o.count - o.valued)} is not known` : '');

/** The amount and the count the daily list gives, else the monthly reconciliation. */
const dailyOf = (due: ClaimsDue | null, portal: string) => due?.portals.find((p) => p.portal === portal);

/** What every portal still owes, side by side; each line leads to its own page. Nothing here is sent to a portal. */
export function MoneyPage({ of, fees, due }: { of: Recon[]; fees: Fees[]; due: ClaimsDue | null }) {
  const days = of.find((x) => x.window)?.window, at = (portal: string) => `/${portal.toLowerCase()}/payments`;
  return (
    <>
      <Block title="Money to claim, by portal" sub={days ? `Orders not paid, short paid or charged too much. Myntra and Flipkart take a claim within ${days} days of the settlement` : 'Orders not paid, short paid or charged too much, once their payment is due'}>
        <Table label="Money to claim, by portal"><thead><tr><th>Portal</th><th className="n">Orders</th><th className="n">To claim now</th><th>Nearest last date</th><th className="n">Too late</th><th className="n">Payout to check</th><th>Payments read up to</th></tr></thead>
          <tbody>{of.map((x) => { const d = dailyOf(due, x.portal), to = d ? d.paid_to : x.paid_to; return (
            <tr key={x.portal}><td><Link href={at(x.portal)}><strong>{name(x)}</strong></Link></td><td className="n">{num(d ? d.count : x.claim.count)}</td><td className="n"><strong>{d ? rupees(d.amount) : money(x.claim)}</strong></td><td>{d?.first ? day(d.first) : '—'}</td>
              <td className="n">{x.window && x.late ? money(x.late) : '—'}</td><td className="n">{money(x.missing)}</td><td className="quiet">{to ? day(to) : '—'}</td></tr>); })}</tbody></Table>
        {of.some((x) => [dailyOf(due, x.portal) ? undefined : x.claim, x.window ? x.late : undefined, x.missing].some((o) => o && money(o).endsWith('*'))) ? <p className="under">* The amount of some orders is not known. It is missing here.</p> : null}
        <p className="under">Press a portal to see its orders, the claim file and its fees.</p>
      </Block>
      {fees.length ? <Block title="Fees they charged" sub="On paid orders, against the rate your calculator had on the order's day">
        <Table label="Fees by portal"><thead><tr><th>Portal</th><th className="n">Orders checked</th><th className="n">Charged more</th><th className="n">Amount</th></tr></thead>
          <tbody>{fees.map((f) => <tr key={f.portal}><td><Link href={at(f.portal)}><strong>{NAMES[f.portal] || f.portal}</strong></Link>{f.judged ? null : <span className="quiet">, no rate in any calculator</span>}</td><td className="n">{f.judged && f.checked ? num(f.checked) : '—'}</td><td className="n">{f.judged ? num(f.over.count) : '—'}</td><td className="n">{f.judged ? rupees(f.over.amount) : '—'}</td></tr>)}</tbody></Table>
      </Block> : null}
    </>
  );
}

/** One portal: what it owes and until when, the monthly reconciliation, its fees, and its payouts against the bank. */
export function PaymentsPage({ r, fees, due, bank, paid, title }: { r?: Recon; fees?: Fees; due: ClaimsDue | null; bank: BankMatch | null; paid: MyntraPayment | null; title: string }) {
  const KEY = title.toUpperCase(), d = dailyOf(due, KEY);
  return (
    <>
      {r || d ? <Facts label={`${title} payments in short`} of={[
        { label: 'To claim now', value: d ? rupees(d.amount) : money(r!.claim), note: plural(d ? d.count : r!.claim.count, 'order') },
        { label: 'Nearest last date', value: d?.first ? day(d.first) : '—', note: r && !r.window ? `${title} gives no last date` : 'After it, the portal takes no claim' },
        { label: 'Too late to claim', value: r?.window && r.late ? money(r.late) : '—', note: r?.window && r.late ? `${plural(r.late.count, 'order')}, over ${r.window} days since the settlement` : undefined },
        { label: 'Payout to check', value: r ? money(r.missing) : '—', note: r?.missing.count ? 'Not in the payment reports' : undefined },
      ]} /> : null}
      {due && (r?.window || d || Object.keys(due.failed).length) ? <ClaimNow due={due} portal={KEY} name={title} /> : null}
      {r ? <Group fold={d ? true : 'open'} title="The monthly reconciliation" sub="Every order against what was paid for it" end={<Fresh at={r.published_at} monthly />}><OnePortal r={r} daily={Boolean(d)} /></Group> : null}
      {fees ? <FeeCheck f={fees} name={title} /> : null}
      {bank || paid ? <Row>
        {bank ? <BankOfPortal key="bank" w={paid ? 7 : 12} b={bank} /> : null}
        {paid ? <Paid key="paid" w={bank ? 5 : 12} p={paid} name={title} /> : null}
      </Row> : null}
    </>
  );
}
function Paid({ p, name }: { p: MyntraPayment; name: string } & Partial<Head>) {
  const all = Object.entries(p.accounts), failed = Object.keys(p.failed);
  return (
    <Block title={`Paid by ${name} in ${monthTitle(p.month)}`} sub="As each account's payment report says">
      <Table label={`Paid by ${name}, by account`}><thead><tr><th>Account</th><th className="n">Paid</th></tr></thead>
        <tbody>{all.map(([k, x]) => <tr key={k}><td>{k}</td><td className="n">{rupees(x.total)}</td></tr>)}{failed.map((k) => <tr key={k}><td>{k}, not read</td><td className="n">—</td></tr>)}
          <tr className="sum"><td>Total</td><td className="n">{rupees(all.reduce((a, [, x]) => a + x.total, 0))}{failed.length ? '*' : ''}</td></tr></tbody></Table>
    </Block>
  );
}

const left = (last: string) => { const n = Math.round((dayStart(Date.parse(`${last}T00:00:00+05:30`)) - dayStart(Date.now())) / 86_400_000); return n < 0 ? 'over' : n === 0 ? 'today' : n === 1 ? 'tomorrow' : `${n} days left`; };

/** The claims still inside their days, read every day; the nearest last date first. */
function ClaimNow({ due, portal, name }: { due: ClaimsDue; portal: string; name: string }) {
  const all = due.orders.filter((o) => o.portal === portal && left(o.last) !== 'over'), [orders, more] = useMore(all, 8), p = due.portals.find((x) => x.portal === portal);
  const accounts = all.some((o) => o.account), silent = Object.keys(due.failed).filter((k) => k.split(' ')[0] === portal);
  return (
    <Block title={`Claim from ${name} in time`} sub={p && p.count > all.length ? `The ${num(all.length)} with the nearest last dates; the Excel has every one` : 'The nearest last date first. Nothing is sent to the portal'}
      end={due.file ? <a className="line" href={due.file} target="_blank" rel="noreferrer">Open the list<ExternalLink size={13} aria-hidden /></a> : null}>
      <Fresh at={due.published_at} />
      {silent.length ? <Note tone="warn"><p><strong>Not read in the last run: {list(silent.map((k) => k.replace(portal, name)))}.</strong> What is shown of it is from the run before.</p></Note> : null}
      <Table folds label={`${name} claims in time`}><thead><tr><th>Last date</th>{accounts ? <th>Account</th> : null}<th>Order</th><th>SKU</th><th>Problem</th><th className="n">Amount</th></tr></thead>
        <tbody>{orders.length ? orders.map((o, i) => <tr key={`${o.order} ${o.sku} ${i}`}><td data-label="Last date" className="line"><strong>{day(o.last)}</strong>{o.guess ? '*' : ''} <span className={/today|tomorrow/.test(left(o.last)) ? 'bad' : 'quiet'}>{left(o.last)}</span></td>{accounts ? <td data-label="Account">{o.account}</td> : null}<td data-label="Order" className="line">{o.order}</td><td data-label="SKU">{o.sku || '—'}</td><td data-label="Problem">{o.problem}</td><td data-label="Amount" className="n">{o.estimated ? 'about ' : ''}{rupees(o.amount)}</td></tr>) : <None of={accounts ? 6 : 5}>{p ? 'Nothing to claim now.' : 'Not known: it could not be read.'}</None>}</tbody></Table>{more}
      {all.some((o) => o.guess) ? <p className="under">* Never paid, so it has no settlement. The date counts from the payout that paid the other orders delivered that day.</p> : null}
    </Block>
  );
}

/** The delivery days of a payout that is in no payment report, and the day the portal paid the other orders of that day. */
const Gone = ({ of }: { of: Recon['missing']['days'] }) => (<>{of.map((d) => (
  <p key={`${d.account} ${d.day}`}>{d.account ? `${d.account}, ` : ''}delivered on {day(d.day)} {d.day.slice(0, 4)}: {plural(d.count, 'order')}, {rupees(d.amount)}.{d.paid ? ` The other orders of that day were paid on ${day(d.paid)} ${d.paid.slice(0, 4)}.` : ''}</p>))}</>);

/** The monthly reconciliation. `daily`: the claims with a last date are in the daily list above, so here only those without one. */
function OnePortal({ r, daily }: { r: Recon; daily: boolean }) {
  const mine = daily ? r.orders.filter((o) => !o.last) : r.orders, [orders, more] = useMore(mine, 8), accounts = mine.some((o) => o.account), dated = mine.some((o) => o.last);
  const claim = daily && r.undated ? r.undated : r.claim;
  return (
    <>
      {r.missing.count ? <Note tone="warn"><p><strong>{plural(r.missing.count, 'order')} ({money(r.missing)}) seem to belong to a payout that is not in the payment reports.</strong> Look for it in the portal and in the bank before asking for these.</p>
        {r.missing.days.length < 4 ? <Gone of={r.missing.days} /> : <details><summary>Delivered on these days</summary><Gone of={r.missing.days} /></details>}</Note> : null}
      <Facts across={3} label={`${name(r)} reconciliation in short`} of={[
        { label: daily ? 'To claim, last date not known' : 'To claim', value: money(claim), note: `${plural(claim.count, 'order')}${known(claim)}` },
        r.window && r.late ? { label: 'Too late to claim', value: money(r.late), note: `${plural(r.late.count, 'order')}, over ${r.window} days since the settlement` }
          : { label: 'Of these, the amount is an estimate', value: num(r.claim.estimated), note: 'Not paid, so worked out from what similar orders got' },
        { label: 'Left out, payment not known', value: num(r.left_out), note: r.left_out_months || 'Every order was checked' },
      ]} />
      <Row>
        <Block w={6} title="What was found" sub="Each order is counted once">
          <Table className="wraps" label="What was found"><thead><tr><th>Finding</th><th className="n">Orders</th><th className="n">Amount</th><th>What to do</th></tr></thead>
            <tbody>{r.problems.length ? r.problems.map((p) => <tr key={`${p.name} ${p.todo}`}><td>{p.name}</td><td className="n">{num(p.count)}</td><td className="n">{money(p)}</td><td className="quiet">{p.todo}</td></tr>) : <None of={4}>Nothing was found.</None>}</tbody></Table>
        </Block>
        <Block w={6} title="By order month" sub="Only orders whose payment is due. A dash: none of the month is due or known yet">
          <Table label="By order month"><thead><tr><th>Month</th><th className="n">Should get</th><th className="n">Received</th><th className="n">To claim</th>{r.window ? <th className="n">Too late</th> : null}<th className="n">Orders not due</th></tr></thead>
            <tbody>{r.months.length ? r.months.map((m) => <tr key={m.month}><td>{monthOf(m.month)}</td><td className="n">{rupees(m.should)}</td><td className="n">{rupees(m.received)}</td><td className="n">{rupees(m.claim)}</td>{r.window ? <td className="n">{rupees(m.late)}</td> : null}<td className="n">{num(m.not_due)}</td></tr>) : <None of={r.window ? 6 : 5}>No month yet.</None>}</tbody></Table>
        </Block>
      </Row>
      <Block title={daily ? 'Orders to claim, last date not known' : 'Orders to claim'} sub={daily ? 'From the monthly reconciliation' : r.claim.count > r.orders.length ? `The ${num(r.orders.length)} with the largest known amounts. The claim file has every order with a known amount.` : r.window ? 'The nearest last date first' : 'The largest amount first'}
        end={r.file ? <a className="line" href={r.file} target="_blank" rel="noreferrer">Open the claim file<ExternalLink size={13} aria-hidden /></a> : null}>
        <Table folds label="Orders to claim"><thead><tr>{dated ? <th>Last date</th> : null}{accounts ? <th>Account</th> : null}<th>Order</th><th>SKU</th><th>Ordered</th><th>Problem</th><th className="n">Amount</th></tr></thead>
          <tbody>{orders.length ? orders.map((o, i) => <tr key={`${o.order} ${o.sku} ${i}`}>{dated ? <td data-label="Last date" className="line">{o.last ? day(o.last) : '—'}</td> : null}{accounts ? <td data-label="Account">{o.account}</td> : null}<td data-label="Order" className="line">{o.order}</td><td data-label="SKU">{o.sku || '—'}</td><td data-label="Ordered" className="line">{day(o.date)} {o.date.slice(0, 4)}</td><td data-label="Problem">{o.problem}</td><td data-label="Amount" className="n">{o.estimated ? 'about ' : ''}{rupees(o.amount)}</td></tr>) : <None of={5 + Number(accounts) + Number(dated)}>No order to claim.</None>}</tbody></Table>{more}
      </Block>
    </>
  );
}
