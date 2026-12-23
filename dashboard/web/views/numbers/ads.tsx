import { BarChart, Figure, LineChart } from '../../charts/charts.tsx';
import { day, monthOf, num, percent, rupees, share, short } from '../../lib/format.ts';
import type { AdsRow, AjioAds, MyntraAds } from '../../lib/types.ts';
import { Paper, Part } from './parts.tsx';

const roi = (v: number | null | undefined) => (v == null ? '—' : v.toFixed(2));
export function Ads({ myntra, ajio }: { myntra: MyntraAds | null; ajio: AjioAds | null }) {
  return <Paper>{myntra?.accounts?.length ? <Myntra m={myntra} /> : null}{ajio?.months?.length ? <Ajio a={ajio} /> : null}</Paper>;
}
function Myntra({ m }: { m: MyntraAds }) {
  const s = m.styles || {}, row = (label: string, r: AdsRow, fresh = true) => <tr><td>{label}</td><td className="n">{rupees(r.SPEND)}</td><td className="n">{fresh ? rupees(r.REVENUE) : '—'}</td><td className="n">{fresh ? roi(r.ROI) : '—'}</td><td className="n">{num(r.UNITS)}</td></tr>;
  return (
    <>
      {m.accounts.map((a) => (
        <Part key={a.name} w={6} title={`Myntra ads, ${a.name}`} sub={a.wallet != null ? `Wallet ${rupees(a.wallet)}, PLA credit ${rupees(a.pla_credit)}` : 'The wallet is not known'}>
          <table><thead><tr><th /><th className="n">Spent</th><th className="n">Ad sale</th><th className="n">ROI</th><th className="n">Units</th></tr></thead><tbody>{row(day(m.date), a.yesterday, a.fresh)}{row('Last 7 days', a.week)}{row('This month', a.month)}</tbody></table>
          {a.fresh === false ? <p className="faint"><small>Myntra has not published the sale of {day(m.date)} yet.</small></p> : null}
        </Part>
      ))}
      <Part title="Myntra styles in ads, last 30 days" sub="The sale is what Myntra counts for the ads">
        <dl className="triple"><div><dt>Spent without a sale, pause them</dt><dd>{num(s.pause)}</dd><dd className="quiet">{rupees(s.pause_spend)} spent</dd></div><div><dt>Low ROI, look at them</dt><dd>{num(s.low_roi)}</dd></div><div><dt>High ROI, give them more</dt><dd>{num(s.boost)}</dd></div><div><dt>Styles in ads</dt><dd>{num(s.total)}</dd></div></dl>
        {m.checks?.length ? <p className="faint"><small>Left out: {m.checks.join('; ')}.</small></p> : null}
      </Part>
    </>
  );
}
function Ajio({ a }: { a: AjioAds }) {
  const posted = a.months.filter((m) => m.total != null), sale = posted.reduce((t, m) => t + m.g4, 0), charge = posted.reduce((t, m) => t + (m.total ?? 0), 0);
  return (
    <>
      <section data-w={7}><Figure title="AJIO: G4 amount a month" sub={`SRM statement, ${day(a.from)} to ${day(a.to)}, by document month`} chart={BarChart} first="Month" label="AJIO G4 amount a month" format={rupees} tick={(v) => short(v ?? 0)} series={[{ key: 'g4', name: 'G4', color: 'var(--s1)' }]} rows={a.months.map((m) => ({ key: m.month, label: monthOf(m.month), title: monthOf(m.month), values: { g4: m.g4 } }))} /></section>
      <Part w={5} title="AJIO: the ads charge against G4" sub={`${percent(share(charge, sale))} over the months charged so far. 3% is agreed.`}>
        <table><thead><tr><th>Month</th><th className="n">G4</th><th className="n">Charge</th><th className="n">Share</th></tr></thead>
          <tbody>{[...a.months].reverse().map((m) => <tr key={m.month}><td>{monthOf(m.month)}</td><td className="n">{rupees(m.g4)}</td><td className="n">{rupees(m.total)}</td><td className="n">{m.pct == null ? <span className="faint">Not charged yet</span> : <strong className={m.pct > 3.05 ? 'bad' : ''}>{percent(m.pct)}</strong>}</td></tr>)}
            <tr className="sum"><td>Charged months</td><td className="n">{rupees(sale)}</td><td className="n">{rupees(charge)}</td><td className="n">{percent(share(charge, sale))}</td></tr></tbody></table>
        <p className="faint"><small>The charge includes 18% GST, which is assumed. A month without a charge is charged the month after; it is not zero.</small></p>
      </Part>
      {posted.length > 1 ? <section><Figure title="AJIO: the charge as a share of G4" sub="From the amounts in the statement" chart={LineChart} first="Month" label="AJIO ads charge as a share of G4, a month" min={0} format={percent} tick={(v) => `${v}%`} series={[{ key: 'pct', name: 'Share', color: 'var(--s2)' }]} rows={posted.map((m) => ({ key: m.month, label: monthOf(m.month), title: monthOf(m.month), values: { pct: m.pct } }))} height={180} /></section> : null}
    </>
  );
}
