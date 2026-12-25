import { useState } from 'react';
import { day, num, plural, rupees } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { ReconPortal, ReturnRecon } from '../../lib/types.ts';
import { Block, Facts, None, Row, Table, useMore } from '../../ui/blocks.tsx';
import { Picks, SearchBox } from '../../ui/kit.tsx';
import { AGES } from './ajio.tsx';
import { BarTable, CopyList, Notes } from './parts.tsx';

const ALL = 'All';
const WHY: Record<string, string> = { 'NOT RECEIVED': 'Never booked in', 'FEWER PIECES BOOKED': 'Fewer pieces booked in', 'LOST PER PORTAL': 'Lost, says the portal' };
const sum = (of: ReconPortal[], f: (p: ReconPortal) => number | null) => of.reduce((a, p) => a + (f(p) || 0), 0);
// the sale value of some pieces is not known: what is shown is the value of the others
const some = (p: ReconPortal) => p.valued > 0 && p.valued < p.missing;

/** Returns a portal or its courier calls delivered to us that the warehouse never booked in. */
export function ReturnReconPage({ recon }: { recon: ReturnRecon }) {
  const { portals } = recon, [portal, setPortal] = useState(ALL), [search, setSearch] = useState('');
  // a portal not read has no figures: nothing read at all is not known, never 0
  const read = portals.length > 0, known = (n: number) => (read ? num(n) : '—'), without = recon.failed.length ? `Without ${recon.failed.map(calm).join(', ')}, not read` : '';
  const missing = sum(portals, (p) => p.missing), claimed = sum(portals, (p) => p.claimed), valued = sum(portals, (p) => p.valued);
  const ages = Object.keys(portals[0]?.ages || {}).map((k, i) => ({ name: `${k} days`, n: sum(portals, (p) => p.ages[k]), color: AGES[i % 4] }));
  const names = [...new Set(recon.missing.map((m) => m.portal))], picked = names.includes(portal) ? portal : ALL, words = search.trim().toLowerCase();
  const list = recon.missing.filter((m) => (picked === ALL || m.portal === picked) && `${m.awb} ${m.order} ${m.sku} ${m.ticket}`.toLowerCase().includes(words)), [shown, more] = useMore(list, 15);
  return (
    <>
      <Facts label="Returns not received in short" of={[
        { label: 'Pieces not received', value: known(missing), note: read ? [`Of ${num(sum(portals, (p) => p.delivered))} delivered back`, without].filter(Boolean).join('. ') : 'Not read in the last run' },
        { label: 'Their sale value', value: valued ? rupees(sum(portals, (p) => p.value)) : '—', note: !read ? undefined : valued < missing ? `Known for ${num(valued)} of ${num(missing)}` : 'Known for all of them' },
        { label: 'With no claim yet', value: known(missing - claimed), note: read ? `${num(claimed)} have a ticket` : undefined },
        { label: 'To book in the ERP', value: known(sum(portals, (p) => p.oms_only)), note: 'Received here, but not booked in the ERP' },
      ]} />
      <Block title={portals.length + recon.failed.length > 1 ? 'Side by side' : 'Delivered back, and received'} sub={`Pieces, as of ${day(recon.day)}`}>
        <Table className="wraps" label="Returns by portal"><thead><tr><th>Portal</th><th className="n">Delivered back</th><th className="n">Received</th><th className="n">Not received</th><th className="n">Value</th><th className="n">No claim yet</th><th className="n">Book in ERP</th><th className="n">To check</th><th className="n">Just arrived</th></tr></thead>
          <tbody>{portals.map((p) => <tr key={p.portal}><td>{calm(p.portal)}</td><td className="n">{num(p.delivered)}</td><td className="n">{num(p.received)}</td><td className="n"><strong>{num(p.missing)}</strong></td><td className="n">{rupees(p.value)}{some(p) ? '*' : ''}</td><td className="n">{num(p.missing - p.claimed)}</td><td className="n">{num(p.oms_only)}</td><td className="n">{num(p.check)}</td><td className="n">{num(p.waiting)}</td></tr>)}
            {recon.failed.map((name) => <tr key={name}><td>{calm(name)}, not read today</td>{Array.from({ length: 8 }, (_, i) => <td key={i} className="n">—</td>)}</tr>)}</tbody></Table>
        {portals.some((p) => p.check) ? <p className="under">To check: not proven missing. The warehouse booked pieces without an order number that could be these, or a source is missing. Look in the warehouse before a claim.</p> : null}
        {portals.some(some) ? <p className="under">* The sale value of some pieces is not known. It is missing here.</p> : null}
      </Block>
      <Row>
        <Block w={recon.notes.length ? 6 : 12} title="Not received, by age" sub="Days since it was delivered back"><BarTable first="Age" count="Pieces" rows={ages} empty={read ? 'Nothing is missing.' : 'Not read in the last run, so not known.'} /></Block>
        {recon.notes.length ? <Notes w={6} of={recon.notes} /> : null}
      </Row>
      <Block title={recon.listed === null ? 'Returns to look for' : `${plural(recon.listed, 'return')} to look for`} sub={recon.listed === null || recon.listed > recon.missing.length ? `The latest ${num(recon.missing.length)} are here, all of them are in the workbook on Drive` : 'Search the warehouse first. Nothing is claimed from this list by itself.'} end={<CopyList of={[...new Set(list.map((m) => m.awb).filter(Boolean))]} />}>
        <div className="filters">{names.length > 1 ? <Picks label="Portal" of={[ALL, ...names].map((n) => ({ value: n, label: calm(n) }))} picked={picked} pick={setPortal} /> : null}<SearchBox label="Find an AWB, order or SKU" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <Table folds label="Returns not received"><thead><tr><th>AWB</th><th>Portal</th><th>Order</th><th>SKU</th><th className="n">Pieces</th><th>Delivered back</th><th>What is wrong</th><th>Ticket</th></tr></thead>
          <tbody>{shown.length ? shown.map((m, i) => <tr key={`${m.awb}${m.order}${m.sku}${i}`}><td>{m.awb || '—'}</td><td data-label="Portal">{calm(m.portal)}</td><td data-label="Order">{m.order || '—'}</td><td data-label="SKU">{m.sku || '—'}</td><td className="n" data-label="Pieces">{num(m.qty)}</td><td data-label="Delivered back">{day(m.delivered)}</td><td data-label="What is wrong">{WHY[m.why] || m.why}</td><td data-label="Ticket">{m.ticket || 'None'}</td></tr>) : <None of={8}>{recon.missing.length ? 'None of them matches.' : read ? 'Every return was booked in.' : 'Not read in the last run, so not known.'}</None>}</tbody></Table>{more}
      </Block>
    </>
  );
}
