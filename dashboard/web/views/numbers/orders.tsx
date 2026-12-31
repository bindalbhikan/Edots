// The orders stuck between two steps on their way from the portal to the customer (the working order-recon): the courier's scans decide.
import { useState } from 'react';
import { day, num, percent, plural, rate, when } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { FlipkartTat, MyntraTat, OrderRecon } from '../../lib/types.ts';
import { Block, Clip, Facts, Group, None, Row, Table, Two, Under, useMore } from '../../ui/blocks.tsx';
import { SearchBox } from '../../ui/kit.tsx';
import { BarTable, CopyList, Fresh, Notes } from './parts.tsx';

const ALL = 'All';

export function OrdersPage({ recon }: { recon: OrderRecon }) {
  const [step, setStep] = useState(ALL), [channel, setChannel] = useState(ALL), [search, setSearch] = useState('');
  const { steps, orders } = recon, words = search.trim().toLowerCase(), used = steps.map((_, i) => i).filter((i) => steps[i].n);
  const channels = [...recon.channels].map((c) => ({ ...c, all: c.n.reduce((a, b) => a + b, 0) })).filter((c) => c.all).sort((a, b) => b.all - a.all);
  const list = orders.filter((o) => (step === ALL || o.step === Number(step)) && (channel === ALL || o.channel === channel) && `${o.order} ${o.awb || ''} ${o.sku}`.toLowerCase().includes(words)), [shown, more] = useMore(list, 10);
  const worst = [...steps].sort((a, b) => b.n - a.n)[0];
  return (
    <>
      <Facts label="Stuck orders in short" of={[
        { label: 'Stuck orders', value: num(recon.stuck), note: `Of ${plural(recon.parcels, 'parcel')} since ${day(recon.from)}` },
        { label: 'Late, but still moving', value: num(recon.late), note: 'Not counted as stuck' },
        { label: 'New today', value: num(recon.new), note: recon.new === null ? 'Not known' : 'Not on the list before' },
        { label: 'Most at', value: worst?.n ? worst.step : '—', note: worst?.n ? plural(worst.n, 'order') : 'Nothing is stuck' },
      ]} />
      <Row>
        <Block w={5} title="Step by step" sub="From one step to the next">
          <BarTable words first="Stuck at" count="Orders" rows={steps.map((s) => ({ name: s.step, n: s.n }))} />
        </Block>
        <Block w={7} title="What to do">
          <Table folds label="What to do at each step"><thead><tr><th>Stuck at</th><th>What to do</th></tr></thead>
            <tbody>{used.length ? used.map((i) => <tr key={i}><td>{steps[i].step}</td><td>{steps[i].todo}</td></tr>) : <None of={2}>Nothing is stuck.</None>}</tbody></Table>
        </Block>
      </Row>
      {recon.channels.length > 1 ? <Block title="Where they are stuck" sub="By channel; a step with no stuck order is left out">
        <Table cards label="Stuck orders by channel and step"><thead><tr><th>Channel</th>{used.map((i) => <th key={i} className="n">{steps[i].step}</th>)}<th className="n">All</th></tr></thead>
          <tbody>{channels.length ? channels.map((c) => <tr key={c.channel}><td>{calm(c.channel)}</td>{used.map((i) => <td key={i} className={c.n[i] ? 'n' : 'n wide'}>{num(c.n[i])}</td>)}<td className="n"><strong>{num(c.all)}</strong></td></tr>) : <None of={used.length + 2}>Nothing is stuck.</None>}
            {channels.length ? <tr className="sum"><td>Total</td>{used.map((i) => <td key={i} className="n">{num(steps[i].n)}</td>)}<td className="n">{num(recon.stuck)}</td></tr> : null}</tbody></Table>
      </Block> : null}
      <Block title={plural(recon.stuck, 'stuck order')} sub={orders.length < recon.stuck ? 'The oldest of each step. All of them are in ORDER RECON.xlsx on Drive.' : 'The longest stuck first, step by step'} end={<CopyList of={list.map((o) => o.awb || o.order)} what={list.every((o) => o.awb) ? 'AWBs' : 'AWBs or order ids'} />}>
        <div className="filters">
          <select className="input input-small" aria-label="Stuck at" value={step} onChange={(e) => setStep(e.target.value)}><option value={ALL}>Every step</option>{used.map((i) => <option key={i} value={i}>{steps[i].step}</option>)}</select>
          {channels.length > 1 ? <select className="input input-small" aria-label="Channel" value={channel} onChange={(e) => setChannel(e.target.value)}><option value={ALL}>Every channel</option>{channels.map((c) => <option key={c.channel} value={c.channel}>{calm(c.channel)}</option>)}</select> : null}
          <SearchBox label="Find an order, AWB or SKU" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <Table cards className="rows stuck" label="Stuck orders"><thead><tr><th>Order, SKU</th><th>AWB, courier</th><th>Channel</th><th>Stuck at</th><th>Last word on it</th><th className="n">Days</th></tr></thead>
          <tbody>{list.length ? shown.map((o, i) => <tr key={`${o.step}${o.order}${o.awb}${i}`}><td><Two a={o.order} b={o.sku} mark={o.new ? <strong>· new</strong> : null} /></td><td data-label="AWB"><Two a={o.awb} b={o.courier ? `${o.courier}${o.scan ? `, last scan ${day(o.scan)}` : ', no scan yet'}` : null} /></td><td>{calm(o.channel)}</td>
            <td><Two a={steps[o.step].step} b={o.todo} /></td><td><Clip>{o.status || '—'}</Clip></td><td className="n"><span className="two"><span>{num(o.days)}</span>{o.since ? <small className="quiet wide">{day(o.since)}</small> : null}</span></td></tr>) : <None of={6}>{orders.length ? 'None of them matches.' : 'Nothing is stuck.'}</None>}</tbody></Table>{more}
        {recon.not_judged ? <Under>{num(recon.not_judged)} more could not be checked: see the Excel on Drive.</Under> : null}
      </Block>
      {recon.notes.length ? <Notes of={recon.notes} /> : null}
    </>
  );
}

/** How the orders of Myntra left: in time, packed late by us, or picked up on a later day (the working myntra-tat). */
export const MyntraCouriers = ({ t }: { t: MyntraTat }) => (
  <Group title="Did they leave in time?" sub={`Orders of ${day(t.from)} to ${day(t.to)}. In time: packed by Myntra's cut-off and picked up on that day`} end={<Fresh at={t.published_at} />}>
    <Facts label="Myntra orders that left in time, in short" across={3} of={[
      { label: 'Left late', value: percent(rate(t.late, t.orders)), note: `${num(t.late)} of ${plural(t.orders, 'order')}` },
      { label: 'Packed late by us', value: num(t.ours) },
      { label: 'Picked up late by the courier', value: num(t.late - t.ours) },
    ]} />
    {t.couriers.length ? <Block title="Courier by courier" sub="The most orders first">
      <Table label="Myntra couriers"><thead><tr><th>Courier</th><th className="n">Orders</th><th className="n">Late</th><th className="n">Share</th><th className="n">By us</th><th className="n">By the courier</th></tr></thead>
        <tbody>{[...t.couriers].sort((a, b) => b.orders - a.orders).map((c) => <tr key={c.courier}><td>{c.courier}</td><td className="n">{num(c.orders)}</td><td className="n">{num(c.late)}</td><td className="n"><strong>{percent(rate(c.late, c.orders))}</strong></td><td className="n">{num(c.ours)}</td><td className="n">{num(c.late - c.ours)}</td></tr>)}</tbody></Table>
      {t.notes?.length ? <Under>{t.notes.join('. ')}.</Under> : null}
    </Block> : null}
  </Group>
);
/** The same for Flipkart (the working flipkart-tat), with the parcels that still wait. */
export const FlipkartPickups = ({ t }: { t: FlipkartTat }) => (
  <Group title="Did they leave in time?" sub={t.from && t.to ? `Orders due from ${day(t.from)} to ${day(t.to)}` : `As of ${when(t.at)}`} end={<Fresh at={t.published_at || t.at} />}>
    <Facts label="Flipkart orders that left in time, in short" of={[
      // an older count held Ekart's first scan to 4 PM sharp, over every order since October: not shown as if it said this
      t.from ? { label: 'Left on their due day', value: percent(t.tat_pct), note: `${num(t.left)} of ${plural(t.orders - (t.no_time ?? 0), 'order')}${t.no_time ? `. For ${num(t.no_time)} more the courier gave no time` : ''}` }
        : { label: 'Left on their due day', value: '—', note: 'Known from the next run' },
      ...(t.from ? [{ label: 'Left on a later day', value: num((t.ours ?? 0) + (t.courier ?? 0)), note: `${num(t.ours)} packed late by us, ${num(t.courier)} picked up late` }] : []),
      { label: 'Past their pickup time', value: num(t.waiting), note: 'Ask the courier for the pickup' },
      { label: 'Not processed', value: num(t.not_processed), note: t.failed ? `Pack them first. ${num(t.failed)} could not be looked up` : 'Pack them first', must: Boolean(t.failed) },
    ]} />
  </Group>
);
