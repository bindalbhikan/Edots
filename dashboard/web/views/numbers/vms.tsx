import { useState } from 'react';
import { Figure, LineChart } from '../../charts/charts.tsx';
import { sameMonth, vmsTotals } from '../../lib/brief.ts';
import { day, grouped, monthName, num, percent, plural, rate } from '../../lib/format.ts';
import type { Pair, Vms, VmsErp } from '../../lib/types.ts';
import { Block, Facts, Group, None, Row, Table, Two, useMore } from '../../ui/blocks.tsx';
import type { Fact } from '../../ui/blocks.tsx';
import { Picks, SearchBox } from '../../ui/kit.tsx';
import { BarTable, CopyList, Fresh } from './parts.tsx';

const COLORS = ['var(--s1)', 'var(--s2)', 'var(--s3)', 'var(--s4)'];
const ALL = 'All';
const part = ([orders, seen]: Pair) => rate(seen, orders);
const added = (pairs: Pair[]) => pairs.reduce<Pair>((a, [o, v]) => [a[0] + o, a[1] + v], [0, 0]);

export function VmsPage({ vms, erp }: { vms: Vms | null; erp: VmsErp | null }) {
  const last = vms?.days.at(-1), one = last ? vmsTotals(last.codes) : null, month = vms ? added(vms.days.filter((d) => sameMonth(d.date, vms.day)).map((d) => vmsTotals(d.codes))) : null;
  const gone = erp ? erp.missing_count ?? erp.missing.length : 0, packed = erp ? added(Object.values(erp.total)) : null;
  const facts: Fact[] = [
    ...(vms && one && month ? [{ label: `Orders of ${day(last!.date)} with a video`, value: percent(part(one)), note: `${num(one[1])} of ${num(one[0])} orders` },
      { label: `Orders of ${monthName(vms.day)} with a video`, value: percent(part(month)), note: `${num(month[1])} of ${num(month[0])} orders` },
      { label: 'Orders without a video', value: num(vms.no_vms_count ?? vms.no_vms?.length), note: vms.from ? `SLA dates ${day(vms.from)} to ${day(vms.day)}` : 'On the SLA dates of the last run' }] : []),
    ...(erp && packed ? [{ label: 'Parcels packed without a video', value: num(gone), note: `Of ${num(packed[0])}, ${day(erp.from)} and ${day(erp.to)}` }] : []),
  ];
  return (
    <>
      <Facts of={facts} label="Packing videos in short" />
      {vms ? <Group title="Orders, by SLA date" end={<Fresh at={vms.published_at} />}><Portal vms={vms} /></Group> : null}
      {erp ? <Group title="Parcels packed in the ERP" end={<Fresh at={erp.published_at} />}><Erp erp={erp} /></Group> : null}
    </>
  );
}

function Portal({ vms }: { vms: Vms }) {
  const [code, setCode] = useState(ALL), [search, setSearch] = useState('');
  const month = vms.days.filter((d) => sameMonth(d.date, vms.day)), [days, moreDays] = useMore([...month].reverse(), 9), of = (p?: Pair) => (p ? part(p) : null);
  // an account whose line would need a fifth colour joins the table only; its numbers are all there
  const drawn = vms.codes.slice(0, COLORS.length), series = drawn.map((c, i) => ({ key: c, name: c, color: COLORS[i] })), rest = vms.codes.slice(drawn.length);
  const missing = vms.no_vms || [], total = vms.no_vms_count ?? missing.length, list = missing.filter((r) => (code === ALL || r.code === code) && r.awb.toLowerCase().includes(search.trim().toLowerCase())), [shown, more] = useMore(list, 24);
  return (
    <>
      <Row>
        <Figure w={7} title="Orders with a packing video" sub={`Share of each day's orders${rest.length ? `. ${rest.join(', ')}: in the table beside` : ''}`} chart={LineChart} first="SLA date" label="Share of orders with a packing video, by SLA date" max={100} height={280} format={percent} tick={(v) => `${Math.round(v ?? 0)}%`} series={series}
          rows={month.map((d) => { const [o, v] = vmsTotals(d.codes); return { key: d.date, label: String(Number(d.date.slice(8))), title: day(d.date), values: Object.fromEntries(drawn.map((c) => [c, of(d.codes[c])])), note: `${num(v)} of ${num(o)} in all` }; })} />
        <Block w={5} title="Day by day" sub="Share with a video, and how many have none">
          <Table label="Packing videos day by day"><thead><tr><th className="line">SLA date</th>{vms.codes.map((c) => <th key={c} className="n">{c}</th>)}<th className="n">All</th><th className="n">None</th></tr></thead>
            <tbody>{days.map((d) => { const all = vmsTotals(d.codes); return <tr key={d.date}><td className="line">{day(d.date)}</td>{vms.codes.map((c) => <td key={c} className="n">{percent(of(d.codes[c]))}</td>)}<td className="n"><strong>{percent(part(all))}</strong></td><td className="n">{num(all[0] - all[1])}</td></tr>; })}</tbody></Table>{moreDays}
        </Block>
      </Row>
      <Block title={`${plural(total, 'order')} without a video`} sub={[vms.from ? `SLA dates ${day(vms.from)} to ${day(vms.day)}` : 'On the SLA dates of the last run', total > missing.length ? `the newest ${num(missing.length)} are here` : '', vms.label_errors ? `${plural(Number(vms.label_errors), 'label')} could not be read` : ''].filter(Boolean).join(', ')} end={<CopyList of={list.map((r) => r.awb)} />}>
        <div className="filters"><Picks label="Account" of={[ALL, ...vms.codes].map((c) => ({ value: c, label: c }))} picked={code} pick={setCode} /><SearchBox label="Find an AWB" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        {list.length ? <ul className="awbs" aria-label="Orders without a video">{shown.map((r) => <li key={`${r.awb}${r.date}`}><span>{r.awb}</span><span className="quiet">{r.code}</span><time className="quiet">{day(r.date)}</time></li>)}</ul> : <p className="quiet">{missing.length ? 'None of them matches.' : 'Every order has its video.'}</p>}{more}
      </Block>
    </>
  );
}

function Erp({ erp }: { erp: VmsErp }) {
  const [code, setCode] = useState(ALL), [packer, setPacker] = useState(ALL), [search, setSearch] = useState(''), who = (m: VmsErp['missing'][number]) => m.packed_by || 'Not written down';
  const codes = erp.codes.filter((c) => c !== 'OTHER' || erp.total[c]?.[0]), days = (erp.days || []).slice(-2), sum = (counts: Record<string, Pair>) => added(codes.map((c) => counts[c] || [0, 0]));
  const packers = [...grouped(erp.missing, who)].map(([name, m]) => ({ name, n: m.length })).sort((a, b) => b.n - a.n), words = search.trim().toLowerCase();
  const list = erp.missing.filter((m) => (code === ALL || m.code === code) && (packer === ALL || who(m) === packer) && `${m.awb} ${m.skus}`.toLowerCase().includes(words)), [shown, more] = useMore(list, 10);
  const cells = ([packed, seen]: Pair) => <><td className="n first">{num(packed)}</td><td className={`n ${packed > seen ? 'bad' : ''}`}>{num(packed - seen)}</td></>, count = erp.missing_count ?? erp.missing.length;
  const line = (name: string, of: (counts: Record<string, Pair>) => Pair) => <>{<td>{name}</td>}{days.map((d) => <Cells key={d.date}>{cells(of(d.codes))}</Cells>)}{cells(of(erp.total))}<td className="n"><strong>{percent(part(of(erp.total)))}</strong></td></>;
  return (
    <>
      <Row>
        <Block w={7} title="Packed, and is there a video?" sub="By the account the parcel belongs to">
          <Table cards label="Parcels packed and without a video"><thead>
            <tr><th rowSpan={2} scope="col">Account</th>{days.map((d) => <th key={d.date} colSpan={2} scope="colgroup" className="n first">{day(d.date)}</th>)}<th colSpan={3} scope="colgroup" className="n first">{days.length > 1 ? 'Both days' : `${day(erp.from)} to ${day(erp.to)}`}</th></tr>
            <tr>{[...days.map((d) => d.date), 'all'].map((k) => <Cells key={k}><th className="n first">Packed</th><th className="n">No video</th></Cells>)}<th className="n">With video</th></tr></thead>
            <tbody>{codes.map((c) => <tr key={c}>{line(c, (counts) => counts[c] || [0, 0])}</tr>)}<tr className="sum">{line('Total', sum)}</tr></tbody></Table>
        </Block>
        <Block w={5} title="Who packed them without a video" sub={count > erp.missing.length ? `In the latest ${num(erp.missing.length)}` : `${day(erp.from)} and ${day(erp.to)}`}>
          <BarTable first="Packed by" count="No video" rows={packers} empty="Every parcel has its video." />
        </Block>
      </Row>
      <Block title={`${plural(count, 'parcel')} without a video`} sub={count > erp.missing.length ? `The latest ${num(erp.missing.length)}. All of them are in the ERP NO VMS sheet.` : 'Packed in the ERP, not scanned in VMS'} end={<CopyList of={list.map((m) => m.awb)} />}>
        <div className="filters"><Picks label="Account of the parcel" of={[ALL, ...codes].map((c) => ({ value: c, label: c }))} picked={code} pick={setCode} />
          <select className="input input-small" aria-label="Packed by" value={packer} onChange={(e) => setPacker(e.target.value)}><option value={ALL}>Every packer</option>{packers.map((p) => <option key={p.name}>{p.name}</option>)}</select>
          <SearchBox label="Find an AWB or SKU" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <Table folds className="rows amount" label="Parcels without a video"><thead><tr><th>AWB, SKU</th><th>Packed by</th><th>Account</th><th className="n">Day</th></tr></thead>
          <tbody>{list.length ? shown.map((m) => <tr key={m.awb}><td><Two a={m.awb} b={m.skus} /></td><td data-label="Packed by">{who(m)}</td><td data-label="Account">{m.code}</td><td className="n">{day(m.date)}</td></tr>) : <None of={4} />}</tbody></Table>{more}
      </Block>
    </>
  );
}
const Cells = ({ children }: { children: React.ReactNode }) => <>{children}</>;
