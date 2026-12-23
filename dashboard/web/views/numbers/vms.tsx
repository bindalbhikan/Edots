import { useState } from 'react';
import { BarCell, Figure, LineChart } from '../../charts/charts.tsx';
import { sameMonth, vmsTotals } from '../../lib/brief.ts';
import { day, grouped, num, percent, plural, share } from '../../lib/format.ts';
import type { Pair, Vms, VmsErp } from '../../lib/types.ts';
import { Picks, SearchBox } from '../../ui/kit.tsx';
import { CopyList, None, Paper, Part, Scroll } from './parts.tsx';

const COLORS = ['var(--s1)', 'var(--s2)', 'var(--s3)'];
const ALL = 'All';
export function VmsPage({ vms, erp }: { vms: Vms | null; erp: VmsErp | null }) {
  return <Paper>{vms ? <Portal vms={vms} /> : null}{erp ? <Erp erp={erp} /> : null}</Paper>;
}

function Portal({ vms }: { vms: Vms }) {
  const [code, setCode] = useState(ALL), [search, setSearch] = useState('');
  const month = vms.days.filter((d) => sameMonth(d.date, vms.day)), rate = (p?: Pair) => (p?.[0] ? share(p[1], p[0]) : null);
  // an account whose lines would need a fourth colour joins the table only; its numbers are all there
  const drawn = vms.codes.slice(0, COLORS.length), series = drawn.map((c, i) => ({ key: c, name: c, color: COLORS[i] }));
  const missing = vms.no_vms || [], list = missing.filter((r) => (code === ALL || r.code === code) && r.awb.toLowerCase().includes(search.trim().toLowerCase()));
  return (
    <>
      <section data-w={7}><Figure title="Orders with a packing video" sub="Share of each day's orders, by SLA date" chart={LineChart} first="SLA date" label="Share of orders with a packing video, by SLA date" max={100} height={260} format={percent} tick={(v) => `${Math.round(v ?? 0)}%`} series={series}
        rows={month.map((d) => { const [o, v] = vmsTotals(d.codes); return { key: d.date, label: String(Number(d.date.slice(8))), title: day(d.date), values: Object.fromEntries(drawn.map((c) => [c, rate(d.codes[c])])), note: `${num(v)} of ${num(o)} in all` }; })} />
        {vms.codes.length > drawn.length ? <p className="faint"><small>{vms.codes.slice(drawn.length).join(', ')}: in the table beside.</small></p> : null}</section>
      <Part w={5} title="Day by day">
        <Scroll label="VMS day by day"><table><thead><tr><th>SLA date</th>{vms.codes.map((c) => <th key={c} className="n">{c}</th>)}<th className="n">Orders</th><th className="n">All</th></tr></thead>
          <tbody>{[...month].reverse().map((d) => { const [o, v] = vmsTotals(d.codes); return <tr key={d.date}><td>{day(d.date)}</td>{vms.codes.map((c) => <td key={c} className="n">{percent(rate(d.codes[c]))}</td>)}<td className="n">{num(v)} of {num(o)}</td><td className="n"><strong>{percent(rate([o, v]))}</strong></td></tr>; })}</tbody></table></Scroll>
      </Part>
      <Part title={`${plural(missing.length, 'order')} without a video`} sub={vms.label_errors ? `${num(Number(vms.label_errors))} labels could not be read` : 'The SLA dates of the last run'} end={<CopyList of={list.map((r) => r.awb)} />}>
        <div className="filters"><Picks label="Account" of={[ALL, ...vms.codes].map((c) => ({ value: c, label: c }))} picked={code} pick={setCode} /><SearchBox label="Find an AWB" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <Scroll label="Orders without a video"><table><thead><tr><th>AWB</th><th>Account</th><th className="n">SLA date</th></tr></thead><tbody>{list.length ? list.map((r) => <tr key={`${r.awb}${r.date}`}><td>{r.awb}</td><td>{r.code}</td><td className="n">{day(r.date)}</td></tr>) : <None of={3} />}</tbody></table></Scroll>
      </Part>
    </>
  );
}

function Erp({ erp }: { erp: VmsErp }) {
  const [code, setCode] = useState(ALL), [packer, setPacker] = useState(ALL), [search, setSearch] = useState(''), who = (m: VmsErp['missing'][number]) => m.packed_by || 'Not written down';
  const codes = erp.codes.filter((c) => c !== 'OTHER' || erp.total[c]?.[0]), days = (erp.days || []).slice(-2), last = days.at(-1);
  const packers = [...grouped(erp.missing, who)].map(([name, m]) => ({ name, n: m.length })).sort((a, b) => b.n - a.n), words = search.trim().toLowerCase();
  const list = erp.missing.filter((m) => (code === ALL || m.code === code) && (packer === ALL || who(m) === packer) && `${m.awb} ${m.skus}`.toLowerCase().includes(words));
  const table = (counts: Record<string, Pair>) => {
    const [o, v] = vmsTotals(Object.fromEntries(codes.map((c) => [c, counts[c] || [0, 0]])));
    return (
      <table><thead><tr><th>Account</th><th className="n">Packed</th><th className="n">Video</th><th className="n">None</th><th className="n">Share</th></tr></thead>
        <tbody>{codes.map((c) => { const [a, b] = counts[c] || [0, 0]; return <tr key={c}><td>{c}</td><td className="n">{num(a)}</td><td className="n">{num(b)}</td><td className="n">{num(a - b)}</td><td className="n">{percent(share(b, a))}</td></tr>; })}
          <tr className="sum"><td>Total</td><td className="n">{num(o)}</td><td className="n">{num(v)}</td><td className="n">{num(o - v)}</td><td className="n">{percent(share(v, o))}</td></tr></tbody></table>
    );
  };
  const count = erp.missing_count ?? erp.missing.length;
  return (
    <>
      <Part title="Packed in the ERP, and is there a video?" sub={`${day(erp.from)} to ${day(erp.to)}`}>
        <div className="thirds"><div><h4>Both days</h4>{table(erp.total)}</div>{[...days].reverse().map((d) => <div key={d.date}><h4>{d === last ? 'The last day' : 'The day before'}, {day(d.date)}</h4>{table(d.codes)}</div>)}</div>
      </Part>
      <Part w={5} title="Who packed them without a video">
        {packers.length ? <table><tbody>{packers.map((p) => <tr key={p.name}><td>{p.name}</td><BarCell value={p.n} max={packers[0].n} color="var(--s2)" /><td className="n">{num(p.n)}</td></tr>)}</tbody></table> : <p className="quiet">Every parcel has its video.</p>}
      </Part>
      <Part w={7} title={`${plural(count, 'parcel')} without a video`} sub={count > erp.missing.length ? `The latest ${num(erp.missing.length)}. All of them are in the ERP NO VMS sheet.` : undefined} end={<CopyList of={list.map((m) => m.awb)} />}>
        <div className="filters"><Picks label="Account" of={[ALL, ...codes].map((c) => ({ value: c, label: c }))} picked={code} pick={setCode} />
          <select className="input input-small" aria-label="Packed by" value={packer} onChange={(e) => setPacker(e.target.value)}><option value={ALL}>Every packer</option>{packers.map((p) => <option key={p.name}>{p.name}</option>)}</select>
          <SearchBox label="Find an AWB or SKU" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <Scroll label="Parcels without a video"><table><thead><tr><th>AWB</th><th>Account</th><th>Packed by</th><th>SKU</th><th className="n">Day</th></tr></thead>
          <tbody>{list.length ? list.map((m) => <tr key={m.awb}><td>{m.awb}</td><td>{m.code}</td><td>{who(m)}</td><td className="wrap">{m.skus}</td><td className="n">{day(m.date)}</td></tr>) : <None of={5} />}</tbody></table></Scroll>
      </Part>
    </>
  );
}
