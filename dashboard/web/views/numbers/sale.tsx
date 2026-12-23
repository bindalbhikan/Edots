import { BarCell, BarChart, Figure } from '../../charts/charts.tsx';
import { partly, saleTotal, sameMonth } from '../../lib/brief.ts';
import { day, dayStart, monthName, num, share, short, toTime, when } from '../../lib/format.ts';
import type { Sale, SaleToday } from '../../lib/types.ts';
import { Change, Notes, Paper, Part } from './parts.tsx';

export function SalePage({ sale, today }: { sale: Sale; today: SaleToday | null }) {
  const month = sale.days.filter((d) => sameMonth(d.date, sale.day)), upto = Number(month.at(-1)?.date.slice(8) || 0);
  const before = sale.days.filter((d) => !sameMonth(d.date, sale.day) && Number(d.date.slice(8)) <= upto), name = monthName(sale.day);
  const sum = (days: Sale['days'], c: string) => days.reduce((a, d) => a + (d.gross[c] ?? 0), 0);
  const rows = sale.channels.map((c) => { const now = sum(month, c), then = sum(before, c); return { c, now, change: then ? share(now - then, then) : null, part: month.some((d) => d.gross[c] === null) }; });
  const total = rows.reduce((a, r) => a + r.now, 0), then = sale.channels.reduce((a, c) => a + sum(before, c), 0), max = Math.max(1, ...rows.map((r) => r.now)), part = rows.some((r) => r.part);
  // it is counted only when someone asks for it: the count of an earlier day is not today's
  const live = today && dayStart(toTime(today.at) ?? 0) === dayStart(Date.now()) ? Object.entries(today.gross) : [];
  return (
    <Paper>
      <section data-w={7}><Figure title={`Units a day in ${name}`} sub="By order date, all channels" chart={BarChart} first="Day" label={`Units a day in ${name}`} tick={(v) => short(v ?? 0)} series={[{ key: 'units', name: 'Units', color: 'var(--s1)' }]} height={280}
        rows={month.map((d) => ({ key: d.date, label: String(Number(d.date.slice(8))), title: day(d.date), values: { units: saleTotal(d) }, note: partly(d) ? 'A channel is not known for this day and is left out.' : undefined }))} /></section>
      <Part w={5} title={`Channels, 1 to ${upto} ${name}`} sub="Compared with the same days last month">
        <table><thead><tr><th>Channel</th><th aria-hidden className="barcell" /><th className="n">Units</th><th className="n">Change</th></tr></thead>
          <tbody>{rows.map((r) => <tr key={r.c}><td>{r.c}</td><BarCell value={r.now} max={max} /><td className="n">{num(r.now)}{r.part ? '*' : ''}</td><td className="n"><Change of={r.change} /></td></tr>)}
            <tr className="sum"><td>Total</td><td /><td className="n">{num(total)}{part ? '*' : ''}</td><td className="n"><Change of={then ? share(total - then, then) : null} /></td></tr></tbody></table>
        {part ? <p className="faint"><small>* A day of this channel is not known. It is left out, not counted as zero.</small></p> : null}
      </Part>
      {live.length ? (
        <Part w={5} title="Today so far" sub={`Up to ${when(today!.at)}`}>
          <table><tbody>{live.map(([c, v]) => <tr key={c}><td>{c}</td><td className="n">{num(v)}</td></tr>)}
            <tr className="sum"><td>Total{live.some(([, v]) => v == null) ? ' of the channels known' : ''}</td><td className="n">{num(live.reduce((a, [, v]) => a + (v ?? 0), 0))}</td></tr></tbody></table>
        </Part>
      ) : null}
      <Notes of={sale.notes} />
    </Paper>
  );
}
