import { useState } from 'react';
import { BarChart, Figure } from '../../charts/charts.tsx';
import type { Series } from '../../charts/charts.tsx';
import { sameMonth } from '../../lib/brief.ts';
import { day, monthName, num, percent, plural, rate, rupees } from '../../lib/format.ts';
import type { AjioSpf, AjioTat } from '../../lib/types.ts';
import { Block, Facts, None, Row, Table, useMore } from '../../ui/blocks.tsx';
import { Note, Picks } from '../../ui/kit.tsx';
import { BarTable, CopyList } from './parts.tsx';

export const AGES = ['var(--a1)', 'var(--a2)', 'var(--a3)', 'var(--a4)'];
const ALL = 'All';
export function AjioTatPage({ tat }: { tat: AjioTat }) {
  const [late, setLate] = useState<'late' | 'due' | 'all'>('all'), [courier, setCourier] = useState(ALL);
  const waiting = tat.pickup_pending, over = waiting.filter((p) => p.over).length, couriers = [...new Set(waiting.map((p) => p.courier))].sort();
  const list = waiting.filter((p) => (late === 'all' || (late === 'late') === p.over) && (courier === ALL || p.courier === courier)), [shown, more] = useMore(list, 24);
  const sum = (k: 'orders' | 'done' | 'pend' | 'due' | 'proc') => tat.couriers.reduce((a, c) => a + c[k], 0), cols = ['orders', 'done', 'pend', 'due', 'proc'] as const;
  const days = tat.days.slice(-31), split = days.length > 0 && days.every((d) => d.ours != null), last = days.at(-1), month = last ? tat.days.filter((d) => sameMonth(d.date, last.date)) : [], name = last ? monthName(last.date) : 'This month';
  const add = (k: 'on_time' | 'late' | 'correct' | 'not_correct' | 'same_day') => month.reduce((a, d) => a + (d[k] ?? 0), 0), packed = add('on_time') + add('late');
  // who made it late is known only since the working counts it; until then it is one colour, without a guess
  // AJIO's time is 3 PM (12:00 or 12:30 before 27 Nov 2026) and the couriers come after it: a pickup later that day is told apart from one on a later day
  const sameDay = days.length > 0 && days.every((d) => d.same_day != null), after = (d: AjioTat['days'][number]) => Math.max(0, Math.min(d.not_correct, (d.same_day ?? 0) - d.correct));
  const lateBy: Series[] = sameDay ? [{ key: 'after', name: 'Later that day', color: 'var(--warn)' }, { key: 'next', name: 'Not on that day', color: 'var(--crit)' }] : split ? [{ key: 'courier', name: 'Courier picked up late', color: 'var(--warn)' }, { key: 'ours', name: 'Packed late by us', color: 'var(--crit)' }] : [{ key: 'not_correct', name: 'Too late, by us or the courier', color: 'var(--crit)' }];
  const series: Series[] = [{ key: 'correct', name: sameDay ? "By AJIO's SLA time" : 'In time', color: 'var(--good)' }, ...lateBy, { key: 'open', name: 'Not known yet', color: 'var(--rest)' }];
  // picked up, but the courier gave no time: such a parcel is neither in time nor late, and the columns still add up to the orders
  const noTime = (d: AjioTat['days'][number]) => Math.max(0, d.orders - d.correct - d.not_correct - d.pending);
  return (
    <>
      <Facts label="AJIO pickups in short" of={[
        { label: 'Pickups past their time', value: num(over), note: `${num(waiting.length - over)} more are waiting, still in time` },
        { label: `Packed in time in ${name}`, value: percent(rate(add('on_time'), packed)), note: `${num(add('on_time'))} of ${num(packed)} packed orders` },
        sameDay ? { label: 'Picked up on the due day', value: percent(rate(add('same_day'), add('correct') + add('not_correct'))), note: `${num(add('same_day'))} of ${num(add('correct') + add('not_correct'))}. By AJIO's SLA time: ${num(add('correct'))}` }
          : { label: `Packed and picked up in time`, value: percent(rate(add('correct'), add('correct') + add('not_correct'))), note: `${num(add('correct'))} of ${num(add('correct') + add('not_correct'))} orders of ${name}` },
        { label: `Picked up in ${name}`, value: num(sum('done')), note: `Of ${num(sum('orders'))} orders` },
      ]} />
      <Row>
        <Figure w={7} title={sameDay ? 'Picked up on the due day?' : 'Handed over in time?'} sub="By order date, the last 31 days, without cancelled orders" chart={BarChart} first="Order date" total="Orders" label="Orders handed over in time, by order date" height={280} series={series}
          rows={days.map((d) => ({ key: d.date, label: String(Number(d.date.slice(8))), title: day(d.date), values: { correct: d.correct, not_correct: d.not_correct, ours: d.ours, courier: d.not_correct - (d.ours ?? 0), after: after(d), next: d.not_correct - after(d), open: d.pending + noTime(d) },
            note: d.pending || noTime(d) ? `Not known yet: ${[d.pending ? `${num(d.pending)} still open` : '', noTime(d) ? `${num(noTime(d))} picked up, the courier gave no time` : ''].filter(Boolean).join(', ')}` : undefined }))} />
        <Block w={5} title={`Couriers in ${name}`} sub="Late: packed, its time is over, not picked up">
          <Table><thead><tr><th>Courier</th><th className="n">Orders</th><th className="n">Picked</th><th className="n">Late</th><th className="n">In time</th><th className="n">To pack</th></tr></thead>
            <tbody>{tat.couriers.map((c) => <tr key={c.courier}><td>{c.courier}</td><td className="n">{num(c.orders)}</td><td className="n">{num(c.done)}</td><td className={`n ${c.pend ? 'bad' : ''}`}>{num(c.pend)}</td><td className="n">{num(c.due)}</td><td className="n">{num(c.proc)}</td></tr>)}
              <tr className="sum"><td>Total</td>{cols.map((k) => <td key={k} className="n">{num(sum(k))}</td>)}</tr></tbody></Table>
        </Block>
      </Row>
      <Block title={`${plural(waiting.length, 'parcel')} waiting for the courier`} sub={Number(tat.lookup_errors) ? `${num(Number(tat.lookup_errors))} could not be looked up in the last run` : 'Packed, not picked up'} end={<CopyList of={list.map((p) => p.awb)} />}>
        {waiting.length ? <div className="filters"><Picks label="Which" of={[{ value: 'all', label: 'All' }, { value: 'late', label: 'Late' }, { value: 'due', label: 'Still in time' }]} picked={late} pick={setLate} />
          <select className="input input-small" aria-label="Courier" value={courier} onChange={(e) => setCourier(e.target.value)}><option value={ALL}>Every courier</option>{couriers.map((c) => <option key={c}>{c}</option>)}</select></div> : null}
        {list.length ? <ul className="awbs awbs-4" aria-label="Parcels waiting for the courier">{shown.map((p) => <li key={p.awb}><span>{p.awb}</span><span className="quiet">{p.courier}</span><time className="quiet">{p.ready ? day(p.ready) : '—'}</time><span className={p.over ? 'bad' : 'quiet'}>{p.over ? 'Late' : 'In time'}</span></li>)}</ul>
          : <p className="quiet">{waiting.length ? 'None of them matches.' : 'No parcel is waiting.'}</p>}{more}
      </Block>
    </>
  );
}

const PICKUP: [string, string][] = [['PICKED UP', 'Picked up'], ['NOT PICKED UP', 'Not picked up'], ['PICKUP CANCELLED', 'Pickup cancelled'], ['PICKUP FAILED', 'Pickup failed'], ['NO TRACKING', 'No tracking']];
const RESULT: Record<string, string> = { created: 'Raised', 'dry-run': 'Trial only', skipped: 'Skipped' };
const kind = (t: string) => (/DISPUTE/.test(t) ? 'Delivery dispute' : /NOT DELIVERED/.test(t) ? 'Not delivered' : t);
export function AjioSpfPage({ spf }: { spf: AjioSpf }) {
  const raised = spf.raised.filter((r) => ['created', 'dry-run'].includes(r.result)).length, s = spf.stand, none = s ? s.settled.count + s.called_off.count : null;
  const untold = spf.pickup ? spf.open - PICKUP.reduce((a, [k]) => a + (spf.pickup![k] || 0), 0) : 0;
  const [tickets, more] = useMore(spf.raised, 8);
  const facts: [string, string][] = [[spf.dry ? 'Tickets it would raise' : 'Tickets raised', num(raised)], [spf.dry ? 'Replies drafted' : 'Replies sent', num(spf.replies.length)], ['Disputes that fall due soon', num(spf.soon?.dispute)], ['Long-transit claims that fall due soon', num(spf.soon?.transit)]];
  return (
    <>
      {spf.errors?.length ? <Note tone="bad"><p><strong>Raising tickets and replies was paused in the last run</strong>, because {spf.errors.length === 1 ? 'one of its sources' : `${num(spf.errors.length)} of its steps`} did not work.</p><details><summary>What the working said</summary>{spf.errors.map((e) => <p key={e}>{e}</p>)}</details></Note> : null}
      <Facts label="AJIO returns in short" of={[
        { label: 'Delivered per AJIO, not with us', value: num(s?.not_here.count), note: s ? `${rupees(s.not_here.value)} invoice value, ${num(s.not_here.with_ticket)} with a ticket` : 'Not known until the next run' },
        { label: 'On their way to us', value: num(s?.on_way.count), note: s ? `${rupees(s.on_way.value)} invoice value` : 'Not known until the next run' },
        { label: 'No parcel to come', value: num(none), note: s ? `${num(s.settled.count)} paid by AJIO and never taken back, ${num(s.called_off.count)} cancelled` : 'Not known until the next run' },
        { label: 'Received back', value: num(spf.received), note: `${percent(rate(spf.received, spf.returns))} of all returns` },
      ]} />
      <Row>
        <Block w={6} title="Open returns, by age" sub="Days since the return was made. On their way, or delivered per AJIO and not with us">
          <BarTable first="Age" count="Returns" more="Delivered, not with us" rows={spf.open_by_age.map((a, i) => ({ name: /\d/.test(a.age) ? `${a.age} days` : a.age, n: a.count, color: AGES[i % 4], also: num(a.not_here) }))} />
        </Block>
        <Block w={6} title="Pickup of the open returns" sub="From the courier's own tracking"><BarTable first="Status" count="Returns" rows={[...PICKUP.map(([k, name]) => ({ name, n: spf.pickup?.[k] })), ...(untold > 0 ? [{ name: 'No status yet', n: untold, color: 'var(--rest)' }] : [])]} /></Block>
      </Row>
      <Row>
        <Block w={5} title={`The run of ${day(spf.date)}`} sub={spf.dry ? 'A trial: nothing was posted on AJIO' : 'Live: posted on AJIO'}>
          <Table><thead><tr><th>What it did</th><th className="n">Count</th></tr></thead><tbody>{facts.map(([name, n]) => <tr key={name}><td>{name}</td><td className="n">{n}</td></tr>)}</tbody></Table>
        </Block>
        <Block w={7} title="Tickets of this run" sub="One line for each return">
          <Table cards label="Tickets of this run"><thead><tr><th>Return</th><th>Kind</th><th className="n">Amount</th><th>Result</th><th>Why</th></tr></thead>
            <tbody>{tickets.length ? tickets.map((r) => <tr key={r.return_order}><td className="line">{r.return_order}</td><td>{kind(r.type)}</td><td className="n">{rupees(r.amount)}</td><td className="line">{RESULT[r.result] || r.result}</td><td className="quiet">{r.reason}</td></tr>) : <None of={5}>No ticket was needed.</None>}</tbody></Table>{more}
        </Block>
      </Row>
    </>
  );
}
