// The orders stuck between two steps on their way from the portal to the money (the working order-recon).
import { useState } from 'react';
import { day, num, plural } from '../../lib/format.ts';
import type { OrderRecon } from '../../lib/types.ts';
import { Block, Facts, None, Row, Table, useMore } from '../../ui/blocks.tsx';
import { SearchBox } from '../../ui/kit.tsx';
import { BarTable, CopyList, Notes } from './parts.tsx';

const ALL = 'All';

export function OrdersPage({ recon }: { recon: OrderRecon }) {
  const [step, setStep] = useState(ALL), [channel, setChannel] = useState(ALL), [search, setSearch] = useState('');
  const { steps, orders } = recon, words = search.trim().toLowerCase(), used = steps.map((_, i) => i).filter((i) => steps[i].n);
  const channels = [...recon.channels].map((c) => ({ ...c, all: c.n.reduce((a, b) => a + b, 0) })).filter((c) => c.all).sort((a, b) => b.all - a.all);
  const list = orders.filter((o) => (step === ALL || o.step === Number(step)) && (channel === ALL || o.channel === channel) && `${o.order} ${o.awb || ''} ${o.sku}`.toLowerCase().includes(words)), [shown, more] = useMore(list, 20);
  const worst = [...steps].sort((a, b) => b.n - a.n)[0];
  return (
    <>
      <Facts label="Stuck orders in short" across={3} of={[
        { label: 'Stuck orders', value: num(recon.stuck), note: `Orders since ${day(recon.from)}: ${plural(recon.parcels, 'parcel')} followed` },
        { label: 'New today', value: num(recon.new), note: 'Not on the list before' },
        { label: 'Most are stuck at', value: worst?.n ? worst.step : '—', note: worst?.n ? plural(worst.n, 'order') : 'Nothing is stuck' },
      ]} />
      <Row>
        <Block w={5} title="Step by step" sub="From one step to the next">
          <BarTable words first="Stuck at" count="Orders" rows={steps.map((s) => ({ name: s.step, n: s.n }))} />
        </Block>
        <Block w={7} title="What to do">
          <Table label="What to do at each step"><thead><tr><th>Stuck at</th><th>What to do</th></tr></thead>
            <tbody>{used.length ? used.map((i) => <tr key={i}><td>{steps[i].step}</td><td>{steps[i].todo}</td></tr>) : <None of={2}>Nothing is stuck.</None>}</tbody></Table>
        </Block>
      </Row>
      <Block title="Where they are stuck" sub="By channel; a step with no stuck order is left out">
        <Table label="Stuck orders by channel and step"><thead><tr><th>Channel</th>{used.map((i) => <th key={i} className="n">{steps[i].step}</th>)}<th className="n">All</th></tr></thead>
          <tbody>{channels.length ? channels.map((c) => <tr key={c.channel}><td>{c.channel}</td>{used.map((i) => <td key={i} className="n">{num(c.n[i])}</td>)}<td className="n"><strong>{num(c.all)}</strong></td></tr>) : <None of={used.length + 2}>Nothing is stuck.</None>}
            {channels.length ? <tr className="sum"><td>Total</td>{used.map((i) => <td key={i} className="n">{num(steps[i].n)}</td>)}<td className="n">{num(recon.stuck)}</td></tr> : null}</tbody></Table>
      </Block>
      <Block title={plural(recon.stuck, 'stuck order')} sub={orders.length < recon.stuck ? 'The oldest of each step. All of them are in ORDER RECON.xlsx on Drive.' : 'The longest stuck first, step by step'} end={<CopyList of={list.map((o) => o.awb || o.order)} what={list.every((o) => o.awb) ? 'AWBs' : 'AWBs or order ids'} />}>
        <div className="filters">
          <select className="input input-small" aria-label="Stuck at" value={step} onChange={(e) => setStep(e.target.value)}><option value={ALL}>Every step</option>{used.map((i) => <option key={i} value={i}>{steps[i].step}</option>)}</select>
          <select className="input input-small" aria-label="Channel" value={channel} onChange={(e) => setChannel(e.target.value)}><option value={ALL}>Every channel</option>{channels.map((c) => <option key={c.channel}>{c.channel}</option>)}</select>
          <SearchBox label="Find an order, AWB or SKU" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <Table label="Stuck orders"><thead><tr><th>Order</th><th>AWB</th><th>SKU</th><th>Channel</th><th>Stuck at</th><th>Status</th><th className="n">Since</th><th className="n">Days</th></tr></thead>
          <tbody>{list.length ? shown.map((o, i) => <tr key={`${o.step}${o.order}${o.awb}${i}`}><td>{o.order}{o.new ? <strong> · new</strong> : null}</td><td>{o.awb || '—'}</td><td>{o.sku}</td><td>{o.channel}</td><td>{steps[o.step].step}</td><td>{o.status || '—'}</td><td className="n">{o.since ? day(o.since) : '—'}</td><td className="n">{num(o.days)}</td></tr>) : <None of={8}>{orders.length ? 'None of them matches.' : 'Nothing is stuck.'}</None>}</tbody></Table>{more}
      </Block>
      {recon.notes.length ? <Notes of={recon.notes} /> : null}
    </>
  );
}
