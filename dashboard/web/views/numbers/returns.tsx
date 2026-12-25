import { useState } from 'react';
import { BarCell, Figure, LineChart } from '../../charts/charts.tsx';
import { day, monthOf, monthTitle, num, percent } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { Returns, Split } from '../../lib/types.ts';
import { Block, Facts, Row, Table } from '../../ui/blocks.tsx';
import { Note, Picks } from '../../ui/kit.tsx';
import { BarTable, Notes, SplitTable } from './parts.tsx';

const EVERY = 'ALL PORTAL';
const total = (p: string) => p === EVERY || p.endsWith(' COMBINED');
/** Each account, then its portal added up; everything together comes last. */
const inOrder = <T extends { portal: string }>(all: T[]) => {
  const first = [...new Set(all.map((p) => p.portal.split(' ')[0]))], at = (p: T) => (p.portal === EVERY ? 1e6 : first.indexOf(p.portal.split(' ')[0]) * 10 + (total(p.portal) ? 1 : 0));
  return [...all].sort((a, b) => at(a) - at(b));
};
/** What the portal left empty has a name, and the last place. */
const named = (all: Split[] = []) => [...all.filter((r) => r.name !== '-'), ...all.filter((r) => r.name === '-').map((r) => ({ ...r, name: 'Not given' }))];
const any = (all?: Split[]) => all?.some((r) => r.name !== '-');

/** Every portal or, where the numbers are one portal's share, its accounts. */
export function ReturnsPage({ month, year }: { month: Returns | null; year: Returns | null }) {
  const [span, setSpan] = useState<'month' | 'year'>('month'), [portal, setPortal] = useState(EVERY);
  const mode = span === 'year' && year ? 'year' : month ? 'month' : 'year', data = (mode === 'year' ? year : month)!, portals = inOrder(data.portals || []), names = portals.map((p) => p.portal);
  const one = names.includes(portal) ? portal : names.includes(EVERY) ? EVERY : names.find(total) || names[0], by = names.includes(EVERY) ? 'Portal' : 'Account', own = portals.find((p) => p.portal === one), d = data.details?.[one], max = Math.max(1, ...portals.map((p) => p.rate));
  const title = mode === 'year' ? String(year!.year) : monthTitle(month!.month), here = one ? calm(one) : '', inside = one === EVERY ? here.replace(/^A/, 'a') : here, top = d?.reasons?.[0];
  const splits = d ? ([['Brands', 'Brand', 'The biggest sellers', d.brands], ['Categories', 'Category', 'The biggest sellers', d.categories], ['States', 'State', 'The biggest buyers', d.states]] as const).filter(([, , , of]) => any(of)) : [];
  return (
    <>
      <div className="filters"><Picks label="Period" of={[...(month ? [{ value: 'month' as const, label: monthTitle(month.month) }] : []), ...(year ? [{ value: 'year' as const, label: `All of ${year.year}` }] : [])]} picked={mode} pick={setSpan} />
        {names.length > 1 ? <label className="pick-one"><span>{by}</span><select className="input input-small" value={one} onChange={(e) => setPortal(e.target.value)}>{names.map((n) => <option key={n} value={n}>{calm(n)}</option>)}</select></label> : null}</div>
      {own ? <Facts label={`Returns in short, ${inside}`} of={[
        { label: `Return rate, ${inside}`, value: percent(own.rate), note: title },
        { label: 'Units sold', value: num(own.sold), note: mode === 'month' && month!.sale ? `${day(month!.sale[0])} to ${day(month!.sale[1])}` : title },
        { label: 'Units returned', value: num(own.returned), note: mode === 'month' && month!.returns ? `Up to ${day(month!.returns[1])}` : title },
        ...(top ? [{ label: 'Most common reason', value: percent(top.share), note: top.name }] : []),
      ]} /> : null}
      <Row>
        <Block w={6} title={`Return rate${names.length > 1 ? ` by ${by.toLowerCase()}` : ''}, ${title}`} sub="Of the units sold, those that came back">
          <Table bars label={`Return rate by ${by.toLowerCase()}, ${title}`}><thead><tr><th>{by}</th><th className="n">Sold</th><th className="n">Returned</th><th className="barcell"><span className="sr">Compared</span></th><th className="n">Rate</th></tr></thead>
            <tbody>{portals.map((p) => <tr key={p.portal} className={total(p.portal) ? 'sum' : undefined}><td>{calm(p.portal)}</td><td className="n">{num(p.sold)}</td><td className="n">{num(p.returned)}</td><BarCell value={p.rate} max={max} color="var(--s2)" /><td className="n"><strong>{percent(p.rate)}</strong></td></tr>)}</tbody></Table>
        </Block>
        <Block w={6} title="Why they come back" sub={`${here}, share of the returned units`}>
          {d?.reasons?.length ? <BarTable first="Reason" count="Units" more="Share" rows={d.reasons.map((r) => ({ name: r.name, n: r.qty, also: percent(r.share) }))} words /> : <p className="quiet">{d ? 'The portal gives no reasons.' : 'The details appear after the next run.'}</p>}
        </Block>
      </Row>
      {d?.months && d.months.length > 1 ? (
        <Figure title={`Return rate a month, ${inside}`} sub="By the month of the sale, with the returns of that sale" chart={LineChart} first="Month" label={`Return rate a month, ${inside}`} height={240} format={percent} tick={(v) => `${Math.round(v ?? 0)}%`} series={[{ key: 'rate', name: 'Return rate', color: 'var(--s2)' }]}
          rows={d.months.map((m) => ({ key: m.month, label: monthOf(m.month), title: monthOf(m.month), values: { rate: m.rate }, note: `${num(m.returned)} of ${num(m.sold)} units` }))} />
      ) : null}
      {splits.length ? <Row>{splits.map(([name, first, sub, of]) => <Block key={name} w={splits.length === 3 ? 4 : 6} title={name} sub={`${here}. ${sub}`}><SplitTable of={named(of)} first={first} /></Block>)}</Row> : null}
      {d && !any(d.states) ? <Note><p>{one === EVERY ? 'No portal says' : `${here} does not say`} which state its orders went to.</p></Note> : null}
      {data.notes?.length ? <Notes of={data.notes} /> : null}
    </>
  );
}
