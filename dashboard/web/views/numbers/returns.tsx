import { useState } from 'react';
import { BarCell, Figure, LineChart } from '../../charts/charts.tsx';
import { day, monthOf, num, percent } from '../../lib/format.ts';
import type { Returns } from '../../lib/types.ts';
import { Picks } from '../../ui/kit.tsx';
import { Notes, Paper, Part, SplitTable } from './parts.tsx';

const EVERY = 'ALL PORTAL';
const nameOf = (p: string) => (p === EVERY ? 'All portals' : p), inText = (p: string) => (p === EVERY ? 'all portals' : p);
export function ReturnsPage({ month, year }: { month: Returns | null; year: Returns | null }) {
  const [span, setSpan] = useState<'month' | 'year'>('month'), [portal, setPortal] = useState(EVERY);
  const mode = span === 'year' && year ? 'year' : month ? 'month' : 'year', data = (mode === 'year' ? year : month)!, portals = data.portals || [], names = portals.map((p) => p.portal);
  const one = names.includes(portal) ? portal : names.includes(EVERY) ? EVERY : names[0], d = data.details?.[one], max = Math.max(1, ...portals.map((p) => p.rate)), top = Math.max(1, ...(d?.reasons || []).map((r) => r.qty));
  const title = mode === 'year' ? String(year!.year) : /^\d{4}-\d\d$/.test(month!.month || '') ? monthOf(month!.month!) : month!.month;
  return (
    <>
      <div className="filters"><Picks label="Period" of={[...(month ? [{ value: 'month' as const, label: 'Latest month' }] : []), ...(year ? [{ value: 'year' as const, label: 'Whole year' }] : [])]} picked={mode} pick={setSpan} />
        <Picks label="Portal" of={names.map((n) => ({ value: n, label: nameOf(n) }))} picked={one} pick={setPortal} /></div>
      <Paper>
        <Part w={7} title={`Return rate by portal, ${title}`} sub={mode === 'month' && month!.sale && month!.returns ? `Sold ${day(month!.sale[0])} to ${day(month!.sale[1])}, returns up to ${day(month!.returns[1])}` : 'January to the latest complete month'}>
          <table><thead><tr><th>Portal</th><th className="n">Sold</th><th className="n">Returned</th><th aria-hidden className="barcell" /><th className="n">Rate</th></tr></thead>
            <tbody>{portals.map((p) => <tr key={p.portal} className={p.portal === EVERY || p.portal.includes('COMBINED') ? 'sum' : ''}><td>{nameOf(p.portal)}</td><td className="n">{num(p.sold)}</td><td className="n">{num(p.returned)}</td><BarCell value={p.rate} max={max} color="var(--s2)" /><td className="n"><strong>{percent(p.rate)}</strong></td></tr>)}</tbody></table>
        </Part>
        {!d ? <Part w={5} title={nameOf(one)}><p className="quiet">The details appear after the next run.</p></Part> : (
          <>
            <Part w={5} title={`Why they come back, ${inText(one)}`} sub="Share of the returned units">
              {d.reasons?.length ? <table><tbody>{d.reasons.map((r) => <tr key={r.name}><td className="wrap">{r.name}</td><BarCell value={r.qty} max={top} color="var(--s2)" /><td className="n">{num(r.qty)}</td><td className="n">{percent(r.share)}</td></tr>)}</tbody></table> : <p className="quiet">The portal gives no reasons.</p>}
            </Part>
            {d.months && d.months.length > 1 ? <section><Figure title={`Return rate a month, ${inText(one)}`} sub="By the month of the sale, with the returns of that sale" chart={LineChart} first="Month" label={`Return rate a month, ${inText(one)}`} format={percent} tick={(v) => `${Math.round(v ?? 0)}%`} series={[{ key: 'rate', name: 'Return rate', color: 'var(--s2)' }]}
              rows={d.months.map((m) => ({ key: m.month, label: monthOf(m.month), title: monthOf(m.month), values: { rate: m.rate }, note: `${num(m.returned)} of ${num(m.sold)} units` }))} /></section> : null}
            <Part w={6} title="Brands" sub="The biggest sellers"><SplitTable of={d.brands} first="Brand" /></Part>
            <Part w={6} title="Categories" sub="The biggest sellers"><SplitTable of={d.categories} first="Category" /></Part>
            {d.states?.length ? <Part w={6} title="States" sub="The biggest buyers"><SplitTable of={d.states} first="State" /></Part> : null}
          </>
        )}
        <Notes of={data.notes} />
      </Paper>
    </>
  );
}
