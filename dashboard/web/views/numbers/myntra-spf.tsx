import { useState } from 'react';
import { BarCell, BarChart, Figure } from '../../charts/charts.tsx';
import { allAccounts, worth } from '../../lib/brief.ts';
import { day, monthOf, num, percent, share, when } from '../../lib/format.ts';
import type { Claim, MyntraSpf } from '../../lib/types.ts';
import { Note, Picks } from '../../ui/kit.tsx';
import { AGES } from './ajio.tsx';
import { Notes, Paper, Part } from './parts.tsx';

const ALL = 'All';
const FINAL: [string, string, string][] = [['Return Received', 'Return received', 'var(--s1)'], ['Open', 'Open, no final status', 'var(--warn)'], ['Payment Received', 'Payment received', 'var(--s1)'], ['SPF Accepted', 'SPF accepted', 'var(--s1)'], ['SPF Paid', 'SPF paid', 'var(--s1)']];
const CLAIMS: [string, string][] = [['ELIGIBLE', 'Can be claimed now'], ['UPCOMING CLAIM', 'Can be claimed soon'], ['CLAIM DONE', 'Claimed'], ['EXPIRED', 'Too late to claim'], ['NON ELIGIBLE', 'Not for a claim']];
const FOUND: [string, string][] = [['ERP', 'ERP goods receipt'], ['OMSGuru', 'OMSGuru and earlier sheets'], ['Manual', 'Manual sheet']];
const some = (c?: Claim) => Boolean(c?.valued && c.valued < c.count);
export function MyntraSpfPage({ spf }: { spf: MyntraSpf }) {
  const names = Object.keys(spf.accounts), [picked, setPicked] = useState(ALL), one = names.includes(picked) ? picked : ALL, a = one === ALL ? allAccounts(Object.values(spf.accounts)) : spf.accounts[one];
  const most = Math.max(1, ...FINAL.map(([k]) => a.final[k] || 0)), now = a.claims.ELIGIBLE, ages = Object.entries(a.open_age), oldest = Math.max(1, ...ages.map(([, v]) => v.count));
  const unvalued = now?.valued != null ? now.count - now.valued : 0;
  return (
    <>
      <Picks label="Account" of={[ALL, ...names].map((n) => ({ value: n, label: n === ALL ? 'All accounts' : n }))} picked={one} pick={setPicked} />
      <Paper>
        <Part w={7} title={`${num(a.rows)} returns, by final status`} sub={`As of ${spf.day ? day(spf.day) : when(spf.published_at)}${a.not_worked ? `. ${num(a.not_worked)} SJIT and FBM rows are not worked and left out` : ''}`}>
          <table><tbody>{FINAL.map(([k, label, color]) => <tr key={k}><td>{label}</td><BarCell value={a.final[k] || 0} max={most} color={color} /><td className="n">{num(a.final[k] || 0)}</td><td className="n">{percent(share(a.final[k] || 0, a.rows))}</td></tr>)}</tbody></table>
          <h4>Where the received ones were found</h4>
          <table><tbody>{FOUND.map(([k, label]) => <tr key={k}><td>{label}</td><td className="n">{num(a.received_by[k] || 0)}</td></tr>)}</tbody></table>
        </Part>
        <Part w={5} title="Claims" sub="Order value where the order amount is known">
          <table><thead><tr><th>Status</th><th className="n">Returns</th><th className="n">Value</th><th className="n">Valued</th></tr></thead>
            <tbody>{CLAIMS.map(([k, label]) => { const c = a.claims[k] || { count: 0, value: 0, valued: 0 }; return <tr key={k}><td>{k === 'ELIGIBLE' ? <strong>{label}</strong> : label}</td><td className="n">{num(c.count)}</td><td className="n">{worth(c)}</td><td className="n">{num(c.valued)}</td></tr>; })}</tbody></table>
          {unvalued > 0 ? <Note tone="warn"><p>{num(unvalued)} returns that can be claimed have no order amount yet, because their order report was not read. Their value is missing above.</p></Note> : null}
        </Part>
        <section data-w={7}><Figure title="Returns a month" sub="By the month the return was made" chart={BarChart} first="Month" total="Returns" label="Myntra returns a month, received and open"
          series={[{ key: 'received', name: 'Received', color: 'var(--good)' }, { key: 'open', name: 'Open', color: 'var(--warn)' }, { key: 'other', name: 'Other', color: 'var(--rest)' }]}
          rows={a.months.map((m) => ({ key: m.month, label: monthOf(m.month), title: monthOf(m.month), values: { received: m.received, open: m.open, other: Math.max(0, m.returns - m.received - m.open) } }))} /></section>
        <Part w={5} title={`${num(a.final.Open || 0)} open returns, by age`} sub="Days since it was delivered to us, or made. Order value.">
          <table><tbody>{ages.map(([k, v], i) => <tr key={k}><td>{k} days</td><BarCell value={v.count} max={oldest} color={AGES[i % 4]} /><td className="n">{num(v.count)}</td><td className="n">{worth(v)}</td></tr>)}</tbody></table>
        </Part>
        <Part title="Accounts">
          <table><thead><tr><th>Account</th><th className="n">Returns</th><th className="n">Open</th><th className="n">To claim now</th><th className="n">Value</th></tr></thead>
            <tbody>{names.map((k) => { const x = spf.accounts[k]; return <tr key={k}><td>{k}</td><td className="n">{num(x.rows)}</td><td className="n">{num(x.final.Open || 0)}</td><td className="n">{num(x.claims.ELIGIBLE?.count || 0)}</td><td className="n">{worth(x.claims.ELIGIBLE)}{some(x.claims.ELIGIBLE) ? '*' : ''}</td></tr>; })}</tbody></table>
          {names.some((k) => some(spf.accounts[k].claims.ELIGIBLE)) ? <p className="faint">* Only of the returns whose order amount is known.</p> : null}
        </Part>
        <Notes of={spf.notes} />
      </Paper>
    </>
  );
}
