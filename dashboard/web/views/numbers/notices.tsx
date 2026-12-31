// What the portals took as penalties, what they announced, and which ratings fell.
import { day, list, monthOf, num, plural, rupees } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { PortalId } from '../../lib/portals.ts';
import type { Notices, Penalty } from '../../lib/types.ts';
import { Block, Facts, None, Row, Table, useMore, Under } from '../../ui/blocks.tsx';
import { Note } from '../../ui/kit.tsx';
import { Notes } from './parts.tsx';

const PORTALS = ['MYNTRA', 'FLIPKART', 'AJIO'], UNEXPLAINED = 'Unexplained deduction';
const who = (r: { portal: string; account: string }) => `${calm(r.portal)}${r.account ? ` ${r.account}` : ''}`;

/** Every portal side by side or, with `id`, one portal (`n` is then its share, `numbersOf`): its last three months. */
export function NoticesPage({ n, id }: { n: Notices; id?: PortalId }) {
  const failed = Object.entries(n.failed), of = id ? [id.toUpperCase()] : PORTALS;
  const fact = (p: string, at: Notices['months'][number] | undefined, label: string) => { const m = at?.portals[p]; return { label, value: rupees(m?.taken), note: m ? `Up to ${day(m.through)}${m.back ? `, and ${rupees(m.back)} given back` : ''}${m.note ? '. Not complete' : ''}` : 'Not read yet', must: Boolean(m?.note) }; };
  return (
    <>
      {failed.length ? <Note tone="bad"><p><strong>Not read in the last run: {list(failed.map(([what]) => what))}.</strong> What was known before is shown.</p></Note> : null}
      <Facts across={3} label="Penalties in short" of={id ? n.months.slice(-3).reverse().map((at) => fact(of[0], at, `Penalties in ${monthOf(at.month)}`))
        : of.map((p) => { const at = n.months.findLast((m) => m.portals[p]); return fact(p, at, `${calm(p)}${at ? `, ${monthOf(at.month)}` : ''}`); })} />
      <Row><Months n={n} of={of} /><Standing n={n} /></Row>
      <Lines n={n} />
      {id && id !== 'myntra' ? <Announced n={n} /> : <Row><Announced n={n} w={7} all={!id} /><Drops n={n} /></Row>}
      {n.notes.length ? <Notes of={n.notes} /> : null}
    </>
  );
}

function Months({ n, of }: { n: Notices; of: string[] }) {
  const open = n.months.flatMap((m) => of.flatMap((p) => (m.portals[p]?.note ? [`${calm(p)}, ${monthOf(m.month)}: ${m.portals[p].note}`] : [])));
  return (
    <Block title="Penalties, month by month" sub="Fines and charges the portals took. A dash is not known, not zero">
      <Table label="Penalties, month by month"><thead><tr><th>Month</th>{of.map((p) => <th key={p} className="n">{calm(p)}</th>)}</tr></thead>
        <tbody>{[...n.months].reverse().map((m) => <tr key={m.month}><td>{monthOf(m.month)}</td>{of.map((p) => { const x = m.portals[p]; return <td key={p} className="n">{rupees(x?.taken)}{x?.note ? '*' : ''}{x?.back ? <small className="quiet"> ({rupees(x.back)} back)</small> : null}</td>; })}</tr>)}</tbody></Table>
      {open.length ? <Under>* Not complete. {open.join('; ')}.</Under> : null}
    </Block>
  );
}

function Standing({ n }: { n: Notices }) {
  const [rows, more] = useMore([...n.standing].sort((a, b) => Number(b.worse) - Number(a.worse)), 8);
  return (
    <Block title="How we are rated" sub="Now, and about a week before. What got worse is first">
      <Table cards label="How we are rated"><thead><tr><th>Portal</th><th>Measure</th><th className="n">Before</th><th className="n">Now</th></tr></thead>
        <tbody>{rows.length ? rows.map((s) => <tr key={`${who(s)} ${s.measure}`}><td>{who(s)}</td><td>{s.measure}</td><td className="n">{s.before ?? '—'}</td><td className="n">{s.worse ? <strong className="bad">{s.value}, worse</strong> : s.value}</td></tr>) : <None of={4}>Not read yet.</None>}</tbody></Table>
      {more}
    </Block>
  );
}

function Lines({ n }: { n: Notices }) {
  const sure = n.penalties.filter((r) => r.kind !== UNEXPLAINED), odd = n.penalties.filter((r) => r.kind === UNEXPLAINED);
  return (
    <>
      <Deductions title="Every penalty" sub={n.penalties_count === null || n.penalties_count > n.penalties.length ? `The newest ones; all ${n.penalties_count === null ? '' : `${num(n.penalties_count)} `}lines are in the workbook on Drive` : `The last ${plural(n.months.length, 'month')}, newest first`} of={sure} none="No penalty in the months that were read." />
      {odd.length ? <Deductions title="Deductions without a reason" sub="Myntra took or gave these without saying why. They are not in the penalties above; ask Myntra" of={odd} none="" /> : null}
    </>
  );
}
function Deductions({ title, sub, of, none }: { title: string; sub: string; of: Penalty[]; none: string }) {
  const [rows, more] = useMore(of);
  return (
    <Block title={title} sub={sub}>
      <Table label={title} folds><thead><tr><th>Date</th><th>Portal</th><th>What</th><th>Reference</th><th className="n">Amount</th></tr></thead>
        <tbody>{rows.length ? rows.map((r, i) => <tr key={i}><td>{day(r.date)}</td><td>{who(r)}</td><td>{r.kind}{r.text ? <small className="quiet"> {r.text}</small> : null}</td><td>{r.reference || '—'}</td><td className="n">{r.amount < 0 ? <span className="good">{rupees(-r.amount)} given back</span> : rupees(r.amount)}</td></tr>) : <None of={5}>{none}</None>}</tbody></Table>
      {more}
    </Block>
  );
}

function Announced({ n, w, all }: { n: Notices; w?: 7; all?: boolean }) {
  const [rows, more] = useMore(n.notices, 8);
  return (
    <Block w={w} title="Announcements" sub="What the portals told their sellers in the last 60 days, newest first">
      <Table folds label="Announcements"><thead><tr><th>Date</th><th>What it says</th><th>{all ? 'Portal' : 'Accounts'}</th></tr></thead>
        <tbody>{rows.length ? rows.map((x) => <tr key={`${x.portal} ${x.date} ${x.title}`}><td>{day(x.date)}</td><td><strong>{x.title}</strong>{x.new ? <span className="bad"> New</span> : null}{x.text ? <><br /><span className="quiet">{x.text.length > 300 ? `${x.text.slice(0, 300)}…` : x.text}</span></> : null}</td><td>{[all ? calm(x.portal) : '', x.accounts.filter(Boolean).join(', ')].filter(Boolean).join(' ') || '—'}</td></tr>) : <None of={3}>No announcement was read.</None>}</tbody></Table>
      {more}
    </Block>
  );
}

function Drops({ n }: { n: Notices }) {
  const [rows, more] = useMore(n.drops, 8);
  return (
    <Block w={5} title="Styles whose rating fell" sub="Myntra, down 0.2 stars or more in about a month">
      <Table label="Styles whose rating fell"><thead><tr><th>Style</th><th className="n">Before</th><th className="n">Now</th><th className="n">Ratings</th></tr></thead>
        <tbody>{rows.length ? rows.map((d) => <tr key={`${d.account} ${d.style}`}><td>{d.style} <small className="quiet">{d.account}</small></td><td className="n">{d.before.toFixed(1)}</td><td className="n"><strong className="bad">{d.rating.toFixed(1)}</strong></td><td className="n">{num(d.ratings)}</td></tr>) : <None of={4}>None so far. The first comparison needs two readings.</None>}</tbody></Table>
      {more}
    </Block>
  );
}
