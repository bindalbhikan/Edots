import { useState } from 'react';
import { BarCell, BarChart, Figure } from '../../charts/charts.tsx';
import { day, num, plural, rupees } from '../../lib/format.ts';
import type { AjioSpf, AjioTat } from '../../lib/types.ts';
import { Note, Picks } from '../../ui/kit.tsx';
import { CopyList, None, Paper, Part, Scroll } from './parts.tsx';

export const AGES = ['var(--a1)', 'var(--a2)', 'var(--a3)', 'var(--a4)'];
const ALL = 'All';
export function AjioTatPage({ tat }: { tat: AjioTat }) {
  const [late, setLate] = useState<'late' | 'due' | 'all'>('late'), [courier, setCourier] = useState(ALL);
  const couriers = [...new Set(tat.pickup_pending.map((p) => p.courier))].sort();
  const list = tat.pickup_pending.filter((p) => (late === 'all' || (late === 'late') === p.over) && (courier === ALL || p.courier === courier));
  const sum = (k: 'orders' | 'done' | 'pend' | 'due' | 'proc') => tat.couriers.reduce((a, c) => a + c[k], 0), cols = ['orders', 'done', 'pend', 'due', 'proc'] as const;
  return (
    <Paper>
      <section data-w={7}><Figure title="Handed over in time?" sub="By order date, the last 31 days. Cancelled orders are left out." chart={BarChart} first="Order date" total="Orders" label="Orders handed over in time, by order date" height={280}
        series={[{ key: 'correct', name: 'In time', color: 'var(--good)' }, { key: 'not_correct', name: 'Too late', color: 'var(--crit)' }, { key: 'pending', name: 'Pending', color: 'var(--warn)' }]}
        rows={tat.days.slice(-31).map((d) => ({ key: d.date, label: String(Number(d.date.slice(8))), title: day(d.date), values: { correct: d.correct, not_correct: d.not_correct, pending: d.pending } }))} /></section>
      <Part w={5} title="Couriers this month">
        <table><thead><tr><th>Courier</th><th className="n">Orders</th><th className="n">Picked</th><th className="n">Late</th><th className="n">Due</th><th className="n">To pack</th></tr></thead>
          <tbody>{tat.couriers.map((c) => <tr key={c.courier}><td>{c.courier}</td><td className="n">{num(c.orders)}</td><td className="n">{num(c.done)}</td><td className={`n ${c.pend ? 'bad' : ''}`}>{num(c.pend)}</td><td className="n">{num(c.due)}</td><td className="n">{num(c.proc)}</td></tr>)}
            <tr className="sum"><td>Total</td>{cols.map((k) => <td key={k} className="n">{num(sum(k))}</td>)}</tr></tbody></table>
        <p className="faint"><small>Late: packed, its time is over, not picked up. Due: packed, still in time.</small></p>
      </Part>
      <Part title={`${plural(tat.pickup_pending.length, 'parcel')} waiting for the courier`} sub={Number(tat.lookup_errors) ? `${num(Number(tat.lookup_errors))} could not be looked up in the last run` : 'Packed, not picked up'} end={<CopyList of={list.map((p) => p.awb)} />}>
        <div className="filters"><Picks label="Which" of={[{ value: 'late', label: 'Late' }, { value: 'due', label: 'Still in time' }, { value: 'all', label: 'All' }]} picked={late} pick={setLate} />
          <select className="input input-small" aria-label="Courier" value={courier} onChange={(e) => setCourier(e.target.value)}><option value={ALL}>Every courier</option>{couriers.map((c) => <option key={c}>{c}</option>)}</select></div>
        <Scroll label="Parcels waiting for the courier"><table><thead><tr><th>AWB</th><th>Courier</th><th className="n">Ready since</th><th className="n">Time</th></tr></thead>
          <tbody>{list.length ? list.map((p) => <tr key={p.awb}><td>{p.awb}</td><td>{p.courier}</td><td className="n">{day(p.ready)}</td><td className={`n ${p.over ? 'bad' : ''}`}>{p.over ? 'Late' : 'Due'}</td></tr>) : <None of={4}>No parcel is waiting.</None>}</tbody></table></Scroll>
      </Part>
    </Paper>
  );
}

const PICKUP: [string, string][] = [['PICKED UP', 'Picked up'], ['NOT PICKED UP', 'Not picked up'], ['PICKUP CANCELLED', 'Pickup cancelled'], ['PICKUP FAILED', 'Pickup failed'], ['NO TRACKING', 'No tracking']];
const RESULT: Record<string, string> = { created: 'Raised', 'dry-run': 'Trial only', skipped: 'Skipped' };
export function AjioSpfPage({ spf }: { spf: AjioSpf }) {
  const max = Math.max(1, ...spf.open_by_age.map((a) => a.count)), raised = spf.raised.filter((r) => ['created', 'dry-run'].includes(r.result)).length, pickup = PICKUP.map(([k, label]) => ({ label, n: spf.pickup?.[k] })), most = Math.max(1, ...pickup.map((p) => p.n || 0));
  const kind = (t: string) => (/DISPUTE/.test(t) ? 'Delivery dispute' : /NOT DELIVERED/.test(t) ? 'Not delivered' : t);
  return (
    <>
      {spf.errors?.length ? <Note tone="bad"><p><strong>Raising tickets and replies was paused in the last run.</strong></p>{spf.errors.map((e) => <p key={e}>{e}</p>)}</Note> : null}
      <Paper>
        <Part w={7} title={`${num(spf.open)} open returns, by age`} sub="Days since the return was made, with its invoice value">
          <table><tbody>{spf.open_by_age.map((a, i) => <tr key={a.age}><td>{a.age} days</td><BarCell value={a.count} max={max} color={AGES[i % 4]} /><td className="n">{num(a.count)}</td><td className="n">{rupees(a.value)}</td></tr>)}</tbody></table>
        </Part>
        <Part w={5} title={`The run of ${day(spf.date)}`} sub={spf.dry ? 'A trial: nothing was posted on AJIO' : 'Live: posted on AJIO'}>
          <table><tbody>
            <tr><td>Returns</td><td className="n">{num(spf.returns)}</td></tr><tr><td>Received</td><td className="n">{num(spf.received)}</td></tr>
            <tr><td>Open</td><td className="n">{num(spf.open)}</td></tr><tr><td>Open, with a ticket</td><td className="n">{num(spf.open_with_ticket)}</td></tr>
            <tr><td>Tickets {spf.dry ? 'it would raise' : 'raised'}</td><td className="n">{num(raised)}</td></tr><tr><td>Replies {spf.dry ? 'drafted' : 'sent'}</td><td className="n">{num(spf.replies.length)}</td></tr>
            <tr><td>Disputes that fall due soon</td><td className="n">{num(spf.soon?.dispute)}</td></tr><tr><td>Long-transit claims that fall due soon</td><td className="n">{num(spf.soon?.transit)}</td></tr></tbody></table>
        </Part>
        <Part w={7} title="Tickets of this run">
          {spf.raised.length ? <Scroll label="Tickets of this run"><table><thead><tr><th>Return</th><th>Kind</th><th className="n">Amount</th><th>Result</th><th>Why</th></tr></thead>
            <tbody>{spf.raised.map((r) => <tr key={r.return_order}><td>{r.return_order}</td><td>{kind(r.type)}</td><td className="n">{rupees(r.amount)}</td><td>{RESULT[r.result] || r.result}</td><td className="wrap quiet">{r.reason}</td></tr>)}</tbody></table></Scroll> : <p className="quiet">No ticket was needed.</p>}
        </Part>
        <Part w={5} title="Pickup of the open returns" sub="From the courier's own tracking">
          <table><tbody>{pickup.map((p) => <tr key={p.label}><td>{p.label}</td><BarCell value={p.n || 0} max={most} color="var(--s2)" /><td className="n">{num(p.n)}</td></tr>)}</tbody></table>
        </Part>
      </Paper>
    </>
  );
}
