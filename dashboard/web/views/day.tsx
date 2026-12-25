// The parts of Today that read the numbers: the morning brief, the day so far, what is worth a look and, below the portals,
// the channels and the stock that runs out. A part whose working has brought nothing yet is not there; only The day so far
// always is, with its Refresh: from midnight to the first run of the morning it says that today's orders are not read yet.
import { ArrowDownRight, ArrowUpRight, Eye, RefreshCw } from 'lucide-react';
import { useCallback } from 'react';
import { Link } from 'wouter';
import { BarCell } from '../charts/charts.tsx';
import { can, useDayRefresh, useMe, useNumbers } from '../lib/data.ts';
import { clock, day, dayStart, list, num, percent, plural, rate, share, tied, toTime, when } from '../lib/format.ts';
import { insights } from '../lib/insights.ts';
import { calm } from '../lib/names.ts';
import { inWords } from '../lib/portals.ts';
import type { PortalId } from '../lib/portals.ts';
import type { Mark } from '../lib/schedule.ts';
import type { Brief, Day, Numbers, Stock } from '../lib/types.ts';
import { Block, Facts, Row, Table, useMore } from '../ui/blocks.tsx';
import type { Head } from '../ui/blocks.tsx';
import { Button, useDo, useOver } from '../ui/kit.tsx';
import { Rich } from '../ui/rich.tsx';
import { Change } from './numbers/parts.tsx';
import { Channels } from './numbers/sale.tsx';

const isToday = (at: string | undefined, now: number) => { const t = toTime(at); return t !== null && dayStart(t) === dayStart(now); };

/** The workings that read the day so far on their planned runs. */
const READERS = ['morning', 'sla', 'evening'];
const nextRead = (marks: Mark[]) => marks.find((m) => m.state === 'next' && READERS.includes(m.slot!.cmd))?.at;

export function DayInNumbers({ now, marks }: { now: number; marks: Mark[] }) {
  const n = useNumbers().data;
  if (!n) return null;
  const today = n.day && isToday(n.day.at, now) ? n.day : null;
  return (
    <>
      {n.brief && isToday(n.brief.published_at, now) ? <Morning b={n.brief} /> : null}
      <Row><SoFar key="day" w={6} d={today} at={n.day?.at || ''} next={nextRead(marks)} /><Worth key="worth" w={6} n={n} /></Row>
    </>
  );
}

/** Every channel of the month beside the stock that runs out: both are about all portals. */
export function SaleAndStock({ now }: { now: number }) {
  const n = useNumbers().data, stock = n?.stock?.styles.length ? n.stock : null, sale = n?.sale?.days?.length ? n.sale : null;
  return sale || stock ? <Row>{sale ? <Channels key="sale" w={stock ? 7 : 12} sale={sale} end={<Link href="/sale">Sale</Link>} /> : null}{stock ? <RunsOut key="stock" w={sale ? 5 : 12} s={stock} now={now} /> : null}</Row> : null;
}

/** The same two blocks for one portal: its day so far and what stands out on it. `n` is that portal's share (`numbersOf`). */
export const PortalDay = ({ n, id, now, marks }: { n: Numbers; id: PortalId; now: number; marks: Mark[] }) => (
  <Row><SoFar key="day" w={6} d={n.day && isToday(n.day.at, now) ? n.day : null} at={n.day?.at || ''} next={nextRead(marks)} id={id} /><Worth key="worth" w={6} n={n} id={id} /></Row>
);

/** What the 10 AM brief said, the whole day: the same words and figures as its Telegram message. */
function Morning({ b }: { b: Brief }) {
  const add = (of: 'sold' | 'before' | 'cancelled') => b.rows.reduce((a, r) => a + r[of], 0), sold = add('sold'), before = add('before'), change = share(sold - before, before);
  const facts = [
    { label: `Sold on ${day(b.date)}`, value: num(sold), trend: before && sold !== before ? (sold < before ? 'down' as const : 'up' as const) : undefined, note: before ? `${percent(Math.abs(change))} ${sold < before ? 'less' : 'more'} than on ${day(b.against)} (${num(before)})` : undefined },
    { label: 'Cancelled', value: num(add('cancelled')), note: sold ? `${percent(share(add('cancelled'), sold))} of what was sold` : undefined },
    { label: 'Due today, not ready to ship', value: b.due ? num(b.due.orders) : '—', note: b.due ? `${num(b.due.over)} already past their time` : 'Could not be read' },
    { label: 'Failed since last evening', value: b.failed ? num(b.failed.length) : '—', note: b.failed ? b.failed.join(', ') || 'Everything worked' : 'Could not be read' },
  ];
  return (
    <Block title="Morning brief" end={<p className="fresh">As it was at {clock(b.published_at)}</p>}>
      <Facts label="The morning brief in short" of={facts} />
      {b.drops.length ? <ul className="brief-drops">{b.drops.map((d) => <li key={d}>{d}</li>)}</ul> : null}
      {b.take ? <Rich text={b.take} /> : null}
      {b.notes.length ? <p className="under">{b.notes.join('. ')}.</p> : null}
    </Block>
  );
}

/** Reads the figures anew: whoever may start a working can press it. `at`: when the last ones were read, today or before. */
function Refresh({ at, shown }: { at: string; shown: boolean }) {
  const { say } = useOver(), run = useDo(), failed = useCallback(() => say({ text: shown ? 'The figures could not be refreshed. The ones shown are still the last good ones.' : 'Today\'s orders could not be read. Try again in a few minutes.', tone: 'bad' }), [say, shown]);
  const { start, busy } = useDayRefresh(at, failed);
  return <Button look="text" small busy={busy} icon={<RefreshCw size={16} aria-hidden />}
    onClick={() => run(start, (r) => (r.started ? 'The new figures come in about 3 minutes.' : 'It waits for a yes first, under Needs you.'))}>{busy ? 'Refreshing' : 'Refresh'}</Button>;
}

/** Sale up to now against the same weekday last week up to the same time, and what has to leave today. */
function SoFar({ d, at, next, id }: { d: Day | null; at: string; next?: number; id?: PortalId } & Partial<Head>) {
  const mayRun = can(useMe(), 'workflows.run'), refresh = mayRun ? <Refresh at={at} shown={Boolean(d)} /> : undefined;
  return d ? (
    <Block title="The day so far" sub={`Units sold up to ${clock(d.at)}, against ${day(d.sale.against)} at the same time`} end={refresh}><Sold d={d} id={id} /></Block>
  ) : (
    <Block title="The day so far" sub={id ? "Today's orders" : "Today's orders by channel"} end={refresh}>
      <p className="quiet">{tied(`Today's orders have not been read yet.${next ? ` They come by themselves with the run at ${clock(next)}.` : ''}${mayRun ? ' Refresh reads them now, in about 3 minutes.' : ''}`)}</p>
    </Block>
  );
}
// known only the next day, so not in the figures of today
const LATER: Partial<Record<PortalId, string>> = { myntra: 'Myntra SJIT is not in it, its sale is known the next day.', flipkart: 'Flipkart FBF is not in it, its sale is known the next day.' };
function Sold({ d, id }: { d: Day; id?: PortalId }) {
  const due = new Map(d.due.map((r) => [r.channel, r])), sold = new Map(d.sale.rows.map((r) => [r.channel, r])), names = [...new Set([...sold.keys(), ...due.keys()])];
  const sum = (of: 'now' | 'before') => d.sale.rows.reduce((a, r) => a + r[of], 0), over = d.due.reduce((a, r) => a + r.over, 0), today = d.due.reduce((a, r) => a + r.today, 0), of = (now: number, before: number) => (before ? rate(now - before, before) : null);
  if (id && !names.length) return <p className="quiet">There is no order of {inWords(id)} among those read so far today.</p>;
  return (
    <>
      <Table label="The day so far"><thead><tr><th>Channel</th><th className="n">Sold</th><th className="n">Last week</th><th className="n">Change</th><th className="n">To ship today</th><th className="n">Late</th></tr></thead>
        <tbody>{names.map((c) => { const s = sold.get(c), r = due.get(c); return <tr key={c}><td>{calm(c)}</td><td className="n">{num(s?.now ?? 0)}</td><td className="n">{num(s?.before ?? 0)}</td><td className="n"><Change of={of(s?.now ?? 0, s?.before ?? 0)} /></td><td className="n">{num(r?.today ?? 0)}</td><td className={r?.over ? 'n bad' : 'n'}>{num(r?.over ?? 0)}</td></tr>; })}
          <tr className="sum"><td>Total</td><td className="n">{num(sum('now'))}</td><td className="n">{num(sum('before'))}</td><td className="n"><Change of={of(sum('now'), sum('before'))} /></td><td className="n">{num(today)}</td><td className={over ? 'n bad' : 'n'}>{num(over)}</td></tr></tbody></Table>
      <p className="under">{[d.sale.cancelled === null ? '' : `${plural(d.sale.cancelled, 'unit')} cancelled today.`, id ? LATER[id] : 'Flipkart FBF and Myntra SJIT are not in it, their sale is known the next day.', d.notes.length ? `${d.notes.join('. ')}.` : ''].filter(Boolean).join(' ')}</p>
    </>
  );
}

const MARK = { bad: <ArrowDownRight size={20} aria-label="Needs work" className="bad" />, look: <Eye size={20} aria-label="Worth a look" />, good: <ArrowUpRight size={20} aria-label="Good" className="good" /> };
function Worth({ n, id }: { n: Numbers; id?: PortalId } & Partial<Head>) {
  const all = insights(n, id), [shown, more] = useMore(all, 8);
  return (
    <Block title="Worth a look" sub={id ? `What stands out in the numbers of ${inWords(id)}` : 'What stands out in your numbers'}>
      {all.length ? <ul className="lines">{shown.map((i) => {
        const inside = <>{MARK[i.tone]}<span className="stack"><strong>{i.title}</strong><small className="quiet">{i.detail}</small></span></>;
        return <li key={i.key}>{i.to ? <Link href={i.to} className="row-link">{inside}</Link> : <div className="row-link">{inside}</div>}</li>;
      })}</ul> : <p className="quiet">Nothing stands out right now.</p>}{more}
    </Block>
  );
}

export function RunsOut({ s, now }: { s: Stock; now: number } & Partial<Head>) {
  const [shown, more] = useMore(s.styles, 7), max = Math.max(1, ...s.styles.map((x) => x.per_day));
  return (
    <Block title="Running out of stock" sub={`${plural(s.out, 'size')} gone, ${num(s.low)} with ${plural(s.cover, 'day')} or less. ${when(s.published_at || s.date, now)}`}>
      <Table bars label="Running out of stock"><thead><tr><th>Style</th><th className="barcell"><span className="sr">Compared</span></th><th className="n">Sells a day</th></tr></thead>
        <tbody>{shown.map((x) => { const gone = x.sizes.filter((z) => !z.stock).map((z) => z.size), low = x.sizes.filter((z) => z.stock).map((z) => `${z.size} (${num(z.stock)})`);
          return <tr key={x.style}><td><span className="stack">{x.style}<small className="faint">{[gone.length ? `${list(gone)} gone` : '', low.length ? `${list(low)} left` : ''].filter(Boolean).join(', ')}</small></span></td><BarCell value={x.per_day} max={max} /><td className="n">{x.per_day.toFixed(1)}</td></tr>; })}</tbody></Table>{more}
      {s.styles_count > s.styles.length ? <p className="under">The first {num(s.styles.length)} of {num(s.styles_count)} styles. All of them are in the Telegram message.</p> : null}
    </Block>
  );
}
