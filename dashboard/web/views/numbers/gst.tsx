import { monthTitle, plural, rupees } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { Gst } from '../../lib/types.ts';
import { Block, Facts, None, Row, Table } from '../../ui/blocks.tsx';
import { Note } from '../../ui/kit.tsx';
import { Notes } from './parts.tsx';

// what is known of a column; not known at all is a dash, not 0
function sum(of: (number | null)[]) {
  const known = of.filter((v) => v !== null);
  return known.length ? rupees(known.reduce((a, b) => a + b, 0)) : '—';
}

/** Last month's GST, TCS and TDS by portal. The accountant's workbook with every sheet is on Drive. */
export function GstPage({ g }: { g: Gst }) {
  const all = g.portals, short = all.some((p) => !p.complete), star = short ? '*' : '';
  return (
    <>
      {g.missing.length ? <Note tone="warn"><p><strong>{plural(g.missing.length, 'file')} still missing for {monthTitle(g.month)}.</strong> Put them in the GST input folder on Drive, then make the report again.</p><ul className="notes">{g.missing.map((m) => <li key={m}>{m}</li>)}</ul></Note> : null}
      <Facts label={`GST of ${monthTitle(g.month)} in short`} of={[
        { label: 'Net taxable sale', value: sum(all.map((p) => p.net)) + star, note: 'Sale less returns' },
        { label: 'GST on it', value: sum(all.map((p) => p.tax)) + star, note: 'IGST, CGST and SGST together' },
        { label: 'TCS the portals show', value: sum(all.map((p) => p.tcs)) + star, note: 'To match with the credit on the GST portal' },
        { label: 'TDS the portals show', value: sum(all.map((p) => p.tds)) + star, note: 'To match with Form 26AS' },
      ]} />
      <Block title="By portal" sub={`${monthTitle(g.month)}, value without GST`}>
        <Table label="GST by portal"><thead><tr><th>Portal</th><th className="n">Sale</th><th className="n">Returns</th><th className="n">Net</th><th className="n">GST</th><th className="n">TCS</th><th className="n">TDS</th></tr></thead>
          <tbody>{all.map((p) => <tr key={p.portal}><td><strong>{calm(p.portal)}</strong>{p.complete ? null : <span className="quiet">{p.file ? ', not complete' : ', no file'}</span>}</td><td className="n">{rupees(p.sale)}</td><td className="n">{rupees(p.returns)}</td><td className="n"><strong>{rupees(p.net)}</strong></td><td className="n">{rupees(p.tax)}</td><td className="n">{rupees(p.tcs)}</td><td className="n">{rupees(p.tds)}</td></tr>)}</tbody></Table>
        {short ? <p className="under">* Without what is missing.</p> : null}
        <p className="under">A dash under TCS or TDS: the portal's file does not say it. AJIO buys the goods from us, so it has no TCS.</p>
      </Block>
      <Row>
        <Block w={7} title="By our GSTIN" sub="A return is filed for each state">
          <Table label="GST by our GSTIN"><thead><tr><th>State</th><th className="n">Net</th><th className="n">IGST</th><th className="n">CGST</th><th className="n">SGST</th></tr></thead>
            <tbody>{g.states.length ? g.states.map((s) => <tr key={s.state}><td>{s.state === '-' ? 'Not known' : s.state}</td><td className="n"><strong>{rupees(s.net)}</strong></td><td className="n">{rupees(s.igst)}</td><td className="n">{rupees(s.cgst)}</td><td className="n">{rupees(s.sgst)}</td></tr>) : <None of={5} />}</tbody></Table>
        </Block>
        <Block w={5} title="Not in these figures">
          <Table label="Not in these figures"><thead><tr><th>What</th><th className="n">Value</th></tr></thead>
            <tbody>{g.others.map((o) => <tr key={o.name}><td>{calm(o.name)}, its own GSTIN and workbook</td><td className="n">{rupees(o.net)}</td></tr>)}
              <tr><td>Stock sent between our own GSTINs{g.transfers ? `, ${plural(g.transfers.invoices, 'invoice')}` : ''}</td><td className="n">{rupees(g.transfers?.value)}</td></tr></tbody></Table>
        </Block>
      </Row>
      {g.notes.length ? <Notes title="Checks of the last run" of={g.notes} /> : null}
    </>
  );
}
