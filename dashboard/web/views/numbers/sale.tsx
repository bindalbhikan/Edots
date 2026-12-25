import { BarCell, BarChart, Figure } from '../../charts/charts.tsx';
import { growth, partly, saleTotal, sameMonth } from '../../lib/brief.ts';
import { day, dayStart, monthBefore, monthName, num, percent, plural, rate, short, toTime, when } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { Sale, SaleToday } from '../../lib/types.ts';
import { Block, Facts, Row, Stack, Table } from '../../ui/blocks.tsx';
import type { Fact, Head } from '../../ui/blocks.tsx';
import { Change, Notes } from './parts.tsx';

/** `name`: the portal whose channels these are; without it, every channel. */
export function SalePage({ sale, today, name: portal }: { sale: Sale; today: SaleToday | null; name?: string }) {
  const month = sale.days.filter((d) => sameMonth(d.date, sale.day)), upto = Number(month.at(-1)?.date.slice(8) || 0), past = monthBefore(sale.day);
  const before = sale.days.filter((d) => d.date.startsWith(past) && Number(d.date.slice(8)) <= upto), name = monthName(sale.day), pastName = monthName(`${past}-01`);
  const sold = month.filter((d) => saleTotal(d) > 0), last = sold.at(-1), prior = sale.days.filter((d) => saleTotal(d) > 0 && last && d.date < last.date).at(-1);
  const total = month.reduce((a, d) => a + saleTotal(d), 0), star = (yes: unknown) => (yes ? '*' : '');
  const rows = sale.channels.map((c) => ({ c, last: last?.gross[c], now: month.reduce((a, d) => a + (d.gross[c] ?? 0), 0), change: growth(month, before, [c]), part: month.some((d) => d.gross[c] === null) })).sort((a, b) => b.now - a.now);
  const part = rows.some((r) => r.part);
  // it is counted only when someone asks for it: the count of an earlier day is not today's
  const live = today && dayStart(toTime(today.at) ?? 0) === dayStart(Date.now()) ? Object.entries(today.gross) : [];
  const best = sold.reduce((a, d) => (!a || saleTotal(d) > saleTotal(a) ? d : a), undefined as Sale['days'][number] | undefined);
  const day1 = last && prior && !partly(last) && !partly(prior) ? rate(saleTotal(last) - saleTotal(prior), saleTotal(prior)) : null, grown = growth(month, before, sale.channels);
  const facts: Fact[] = [
    ...(last ? [{ label: `Units sold on ${day(last.date)}`, value: num(saleTotal(last)) + star(partly(last)), trend: day1 === null ? undefined : day1 < 0 ? 'down' as const : 'up' as const,
      note: day1 === null ? undefined : `${percent(Math.abs(day1))} ${day1 < 0 ? 'less' : 'more'} than on ${day(prior!.date)}` }] : []),
    { label: `Units sold in ${name}`, value: num(total) + star(part), note: grown === null ? `1 to ${upto} ${name}` : `${percent(Math.abs(grown))} ${grown < 0 ? 'less' : 'more'} than 1 to ${upto} ${pastName}` },
    ...(sold.length ? [{ label: 'A day, on average', value: num(total / sold.length) + star(part), note: `Over ${plural(sold.length, 'day')} of ${name}` }] : []),
    live.length ? { label: 'Today so far', value: num(live.reduce((a, [, v]) => a + (v ?? 0), 0)) + star(live.some(([, v]) => v == null)), note: `Up to ${when(today!.at)}` }
      : { label: `Best day in ${name}`, value: best ? num(saleTotal(best)) : '—', note: best ? day(best.date) : undefined },
  ];
  return (
    <>
      <Facts of={facts} label="Sale in short" />
      <Row>
        <Stack w={7}>
        <Figure title={`Units a day in ${name}`} sub={`By order date${sale.channels.length > 1 ? `, ${portal ? 'its' : 'all'} channels together` : ''}`} chart={BarChart} first="Day" label={`Units a day in ${name}`} tick={(v) => short(v ?? 0)} height={300} series={[{ key: 'units', name: 'Units', color: 'var(--s1)' }]}
          rows={month.map((d) => ({ key: d.date, label: String(Number(d.date.slice(8))), title: day(d.date), values: { units: Object.values(d.gross).some((v) => v != null) ? saleTotal(d) : null }, note: partly(d) ? (sale.channels.length > 1 ? 'A channel is not known for this day and is left out.' : 'The sale of this day is not known.') : undefined }))} />
        {live.length ? <Block title="Today so far" sub={`Up to ${when(today!.at)}`}><dl className="cells">{live.map(([c, v]) => <div key={c}><dt>{calm(c)}</dt><dd>{num(v)}</dd></div>)}</dl></Block> : null}
        </Stack>
        <Channels w={5} sale={sale} />
      </Row>
      {sale.notes?.length ? <Notes of={sale.notes} /> : null}
    </>
  );
}

/** Each channel's month against the same days of the month before. On the Sale page and on Today. */
export function Channels({ sale, end, title = 'Channels' }: { sale: Sale } & Partial<Head>) {
  const month = sale.days.filter((d) => sameMonth(d.date, sale.day)), upto = Number(month.at(-1)?.date.slice(8) || 0), past = monthBefore(sale.day);
  const before = sale.days.filter((d) => d.date.startsWith(past) && Number(d.date.slice(8)) <= upto), name = monthName(sale.day), pastName = monthName(`${past}-01`);
  const sold = month.filter((d) => saleTotal(d) > 0), last = sold.at(-1);
  const total = month.reduce((a, d) => a + saleTotal(d), 0), star = (yes: unknown) => (yes ? '*' : '');
  const rows = sale.channels.map((c) => ({ c, last: last?.gross[c], now: month.reduce((a, d) => a + (d.gross[c] ?? 0), 0), change: growth(month, before, [c]), part: month.some((d) => d.gross[c] === null) })).sort((a, b) => b.now - a.now);
  const max = Math.max(1, ...rows.map((r) => r.now)), part = rows.some((r) => r.part);
  const grown = growth(month, before, sale.channels);
  return (
    <Block title={title} end={end} sub={`1 to ${upto} ${name}, against the same days of ${pastName}`}>
      <Table bars><thead><tr><th>Channel</th><th className="barcell"><span className="sr">Compared</span></th><th className="n">{last ? day(last.date) : 'Last day'}</th><th className="n">{name}</th><th className="n">Change</th></tr></thead>
        <tbody>{rows.map((r) => <tr key={r.c}><td>{calm(r.c)}</td><BarCell value={r.now} max={max} /><td className="n">{num(r.last)}</td><td className="n">{num(r.now)}{star(r.part)}</td><td className="n"><Change of={r.change} /></td></tr>)}
          <tr className="sum"><td>Total</td><td /><td className="n">{last ? num(saleTotal(last)) + star(partly(last)) : '—'}</td><td className="n">{num(total)}{star(part)}</td><td className="n"><Change of={grown} /></td></tr></tbody></Table>
      {part || rows.some((r) => r.change === null) ? <p className="under">{part ? `* ${plural(month.filter(partly).length, 'day')} with a channel that is not known: left out, not counted as zero. ` : ''}The change counts only days known in both months.</p> : null}
    </Block>
  );
}
