import { useState } from 'react';
import { BarChart, Figure } from '../../charts/charts.tsx';
import { allAccounts, worth } from '../../lib/brief.ts';
import { day, monthOf, num, percent, rate, when } from '../../lib/format.ts';
import type { Claim, MyntraSpf } from '../../lib/types.ts';
import { Block, Facts, Row, Stack, Table } from '../../ui/blocks.tsx';
import { Picks } from '../../ui/kit.tsx';
import { AGES } from './ajio.tsx';
import { BarTable, Notes } from './parts.tsx';

const ALL = 'All';
const FINAL: [string, string][] = [['Return Received', 'Return received'], ['Open', 'Open, no final status'], ['Payment Received', 'Payment received'], ['SPF Accepted', 'SPF accepted'], ['SPF Paid', 'SPF paid']];
const CLAIMS: [string, string][] = [['ELIGIBLE', 'To claim now'], ['WAITING', 'Just back or nearly due'], ['UPCOMING CLAIM', 'Can be claimed soon'], ['CLAIM DONE', 'Claimed'], ['EXPIRED', 'Too late to claim'], ['NON ELIGIBLE', 'Not for a claim']];
const FOUND: [string, string][] = [['ERP', 'ERP goods receipt'], ['OMSGuru', 'OMSGuru and earlier sheets'], ['Manual', 'Manual sheet']];
// the order amount of some of them is not known: what is shown is the value of the others
const some = (c?: Claim) => Boolean(c?.count && c.valued && c.valued < c.count);
const value = (c?: Claim) => `${worth(c)}${some(c) ? '*' : ''}`;

export function MyntraSpfPage({ spf }: { spf: MyntraSpf }) {
  const names = Object.keys(spf.accounts).filter((k) => spf.accounts[k].rows || spf.accounts[k].not_worked), absent = [...new Set([...(spf.left_out || []), ...Object.keys(spf.accounts).filter((k) => !names.includes(k))])], [picked, setPicked] = useState(ALL), one = names.includes(picked) ? picked : ALL, a = one === ALL ? allAccounts(Object.values(spf.accounts)) : spf.accounts[one];
  const now = a.claims.ELIGIBLE, wait = a.claims.WAITING, soon = a.claims['UPCOMING CLAIM'], open = a.final.Open || 0, back = a.final['Return Received'] || 0, part = (n: number) => `${percent(rate(n, a.rows))} of ${num(a.rows)} returns`;
  const known = (c?: Claim) => (!c?.count ? 'No order amount to add up' : worth(c) === '—' ? 'Their order value is not known yet' : `${worth(c)} order value${some(c) ? `, of ${num(c.valued)} of them` : ''}`);
  return (
    <>
      <div className="filters"><Picks label="Account" of={[ALL, ...names].map((n) => ({ value: n, label: n === ALL ? 'All accounts' : n }))} picked={one} pick={setPicked} />
        <p className="quiet">As of {spf.day ? day(spf.day) : when(spf.published_at)}{a.not_worked ? `. ${num(a.not_worked)} SJIT and FBM rows are not worked and left out.` : ''}{absent.length ? ` Without ${absent.join(', ')}: not in the SPF master, so its returns are not known here.` : ''}</p></div>
      <Facts label="Myntra returns in short" of={[
        { label: 'To claim now', value: num(now?.count || 0), note: known(now) },
        { label: 'Can be claimed soon', value: num(soon?.count || 0), note: known(soon) },
        { label: 'Open, no final status', value: num(open), note: part(open) },
        { label: 'Received back', value: num(back), note: part(back) },
      ]} />
      <Row>
        <Block w={7} title="Returns, by final status" sub="Every return ends in one of these">
          <BarTable first="Status" count="Returns" more="Share" rows={FINAL.map(([k, name]) => ({ name, n: a.final[k] || 0, color: k === 'Open' ? 'var(--warn)' : undefined, also: percent(rate(a.final[k] || 0, a.rows)) }))} />
        </Block>
        <Block w={5} title="Claims" sub="Order value, where the order amount is known">
          <Table><thead><tr><th>Status</th><th className="n">Returns</th><th className="n">Value</th></tr></thead>
            <tbody>{CLAIMS.map(([k, label]) => <tr key={k}><td>{k === 'ELIGIBLE' ? <strong>{label}</strong> : label}</td><td className="n">{num(a.claims[k]?.count || 0)}</td><td className="n">{value(a.claims[k])}</td></tr>)}</tbody></Table>
          {CLAIMS.some(([k]) => some(a.claims[k])) ? <p className="under">* Some order amounts are not known yet. Their value is missing here.</p> : null}
          {wait?.count ? <p className="under">Just back or nearly due: Myntra delivered it in the last days and the warehouse may still book it in, or it is almost long enough on its way. The bot raises the claim by itself on the day it is due.</p> : null}
        </Block>
      </Row>
      <Row>
        <Figure w={7} title="Returns a month" sub="By the month the return was made" chart={BarChart} first="Month" total="Returns" label="Myntra returns a month, received and open" height={260}
          series={[{ key: 'received', name: 'Received', color: 'var(--good)' }, { key: 'open', name: 'Open', color: 'var(--warn)' }, { key: 'other', name: 'Other', color: 'var(--rest)' }]}
          rows={a.months.map((m) => ({ key: m.month, label: monthOf(m.month), title: monthOf(m.month), values: { received: m.received, open: m.open, other: Math.max(0, m.returns - m.received - m.open) } }))} />
        <Stack w={5}>
          <Block title="Open returns, by age" sub="Days since it was delivered to us, or made">
            <BarTable first="Age" count="Returns" more="Value" empty="No return is open." rows={Object.entries(a.open_age).map(([k, v], i) => ({ name: `${k} days`, n: v.count, color: AGES[i % 4], also: worth(v) }))} />
          </Block>
          <Block title="Where the received ones were found"><BarTable first="Source" count="Returns" rows={FOUND.map(([k, name]) => ({ name, n: a.received_by[k] || 0 }))} /></Block>
        </Stack>
      </Row>
      <Row>
        <Block w={7} title="Accounts" sub="Side by side, whichever is picked above">
          <Table className="wraps" label="Accounts side by side"><thead><tr><th>Account</th><th className="n">Returns</th><th className="n">Open</th><th className="n">Open share</th><th className="n">To claim now</th><th className="n">Value</th></tr></thead>
            <tbody>{names.map((k) => { const x = spf.accounts[k], left = x.final.Open || 0; return <tr key={k}><td>{k}</td><td className="n">{num(x.rows)}</td><td className="n">{num(left)}</td><td className="n">{percent(rate(left, x.rows))}</td><td className="n">{num(x.claims.ELIGIBLE?.count || 0)}</td><td className="n">{value(x.claims.ELIGIBLE)}</td></tr>; })}</tbody></Table>
        </Block>
        {spf.notes?.length ? <Notes w={5} of={spf.notes} /> : null}
      </Row>
    </>
  );
}
