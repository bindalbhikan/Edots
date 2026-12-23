import { BarChart, Figure, LineChart } from '../../charts/charts.tsx';
import { day, monthOf, num, percent, plural, rate, rupees, short } from '../../lib/format.ts';
import type { AdsRow, AjioAds, MyntraAds } from '../../lib/types.ts';
import { Block, Facts, Group, Row, Stack, Table } from '../../ui/blocks.tsx';
import { Fresh } from './parts.tsx';

const roi = (v: number | null | undefined) => (v == null ? '—' : v.toFixed(2));
/** The accounts added up; one that is not known makes the sum unknown, not smaller. */
const add = (of: (number | null | undefined)[]) => (of.some((v) => v == null) ? null : of.reduce<number>((a, v) => a + v!, 0));

export function Ads({ myntra, ajio }: { myntra: MyntraAds | null; ajio: AjioAds | null }) {
  return (
    <>
      {myntra?.accounts?.length ? <Group title="Myntra ads" end={<Fresh at={myntra.published_at} />}><Myntra m={myntra} /></Group> : null}
      {ajio?.months?.length ? <Group title="AJIO ads charge" end={<Fresh at={ajio.published_at} monthly />}><Ajio a={ajio} /></Group> : null}
    </>
  );
}

function Myntra({ m }: { m: MyntraAds }) {
  const s = m.styles || {}, alone = m.accounts.length === 1, spent = add(m.accounts.map((a) => a.month.SPEND)), sale = add(m.accounts.map((a) => a.month.REVENUE)), wallet = add(m.accounts.map((a) => a.wallet));
  const row = (label: string, r: AdsRow, fresh = true) => <tr><td>{label}</td><td className="n">{rupees(r.SPEND)}</td><td className="n">{fresh ? rupees(r.REVENUE) : '—'}</td><td className="n">{fresh ? roi(r.ROI) : '—'}</td><td className="n">{num(r.UNITS)}</td></tr>;
  const accounts = m.accounts.map((a) => (
    <Block key={a.name} w={m.accounts.length === 3 ? 4 : 6} title={alone ? 'Spent and sold' : a.name} sub={`${alone ? `${a.name}. ` : ''}${a.wallet != null ? `Wallet ${rupees(a.wallet)}, PLA credit ${rupees(a.pla_credit)}` : 'The wallet is not known'}`}>
      <Table label={`Myntra ads, ${a.name}`}><thead><tr><th>Period</th><th className="n">Spent</th><th className="n">Ad sale</th><th className="n">ROI</th><th className="n">Units</th></tr></thead><tbody>{row(day(m.date), a.yesterday, a.fresh)}{row('Last 7 days', a.week)}{row('This month', a.month)}</tbody></Table>
      {a.fresh === false ? <p className="under">Myntra has not published the sale of {day(m.date)} yet.</p> : null}
    </Block>
  ));
  const styles = (
    <Block w={6} title="Styles in ads, last 30 days" sub="The sale is what Myntra counts for the ads">
      <Table label="Styles in ads"><thead><tr><th>What they do</th><th>What to do</th><th className="n">Styles</th></tr></thead><tbody>
        <tr><td>Spent, but sold nothing</td><td className="quiet">Pause them: {rupees(s.pause_spend)} spent</td><td className="n">{num(s.pause)}</td></tr>
        <tr><td>Low ROI</td><td className="quiet">Look at them</td><td className="n">{num(s.low_roi)}</td></tr>
        <tr><td>High ROI</td><td className="quiet">Give them more</td><td className="n">{num(s.boost)}</td></tr>
        <tr className="sum"><td>All styles in ads</td><td /><td className="n">{num(s.total)}</td></tr></tbody></Table>
      {m.checks?.length ? <p className="under">Left out: {m.checks.join('; ')}.</p> : null}
    </Block>
  );
  return (
    <>
      <Facts label="Myntra ads in short" of={[
        { label: `Spent on ${day(m.date)}`, value: rupees(add(m.accounts.map((a) => a.yesterday.SPEND))), note: alone ? undefined : plural(m.accounts.length, 'account') },
        { label: 'Spent this month', value: rupees(spent), note: `Up to ${day(m.date)}` },
        { label: 'Sold by ads this month', value: rupees(sale), note: spent && sale != null ? `ROI ${roi(sale / spent)}` : 'ROI not known' },
        { label: 'In the wallet', value: rupees(wallet), note: wallet == null ? 'Not read in the last run' : undefined },
      ]} />
      {alone ? <Row>{accounts}{styles}</Row> : <><Row>{accounts}</Row>{styles}</>}
    </>
  );
}

function Ajio({ a }: { a: AjioAds }) {
  const posted = a.months.filter((m) => m.total != null), sale = posted.reduce((t, m) => t + m.g4, 0), charge = posted.reduce((t, m) => t + (m.total ?? 0), 0), open = a.months.length - posted.length, share = rate(charge, sale);
  const rows = <K extends string>(of: AjioAds['months'], key: K, v: (m: AjioAds['months'][number]) => number | null) => of.map((m) => ({ key: m.month, label: monthOf(m.month), title: monthOf(m.month), values: { [key]: v(m) } }));
  return (
    <>
      <Facts label="AJIO ads charge in short" of={[
        { label: 'Charged, as a share of G4', value: percent(share), note: '3% is agreed' },
        { label: 'Charged so far', value: rupees(charge), note: `For ${plural(posted.length, 'month')}, with 18% GST` },
        { label: 'G4 of those months', value: rupees(sale), note: `Statement of ${day(a.from)} to ${day(a.to)}` },
        { label: 'Not charged yet', value: plural(open, 'month'), note: open ? 'The charge comes a month later' : 'Every month is charged' },
      ]} />
      <Row>
        <Stack w={7}>
          <Figure title="G4 amount a month" sub="SRM statement, by document month" chart={BarChart} first="Month" label="AJIO G4 amount a month" height={190} format={rupees} tick={(v) => short(v ?? 0)} series={[{ key: 'g4', name: 'G4', color: 'var(--s1)' }]} rows={rows(a.months, 'g4', (m) => m.g4)} />
          {posted.length > 1 ? <Figure title="The charge as a share of G4" sub="Charged months only" chart={LineChart} first="Month" label="AJIO ads charge as a share of G4, a month" min={0} height={170} format={percent} tick={(v) => `${v}%`} series={[{ key: 'pct', name: 'Share', color: 'var(--s2)' }]} rows={rows(posted, 'pct', (m) => m.pct)} /> : null}
        </Stack>
        <Block w={5} title="Month by month" sub="A month without a charge is charged later; it is not zero">
          <Table label="AJIO ads charge, month by month"><thead><tr><th>Month</th><th className="n">G4</th><th className="n">Charge</th><th className="n">Share</th></tr></thead>
            <tbody>{[...a.months].reverse().map((m) => <tr key={m.month}><td>{monthOf(m.month)}</td><td className="n">{rupees(m.g4)}</td><td className="n">{rupees(m.total)}</td><td className="n">{m.pct == null ? <span className="faint">Not yet</span> : <strong className={m.pct > 3.05 ? 'bad' : undefined}>{percent(m.pct)}</strong>}</td></tr>)}
              <tr className="sum"><td>Charged</td><td className="n">{rupees(sale)}</td><td className="n">{rupees(charge)}</td><td className="n">{percent(share)}</td></tr></tbody></Table>
          <p className="under">The 18% GST in the charge is assumed.</p>
        </Block>
      </Row>
    </>
  );
}
