// What is running out, what is in stock but not for sale, and what does not sell.
import { BarCell } from '../../charts/charts.tsx';
import { list, num, plural, when } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { DeadStock, Listings, Stock } from '../../lib/types.ts';
import { Block, Facts, Row, Table, useMore } from '../../ui/blocks.tsx';
import type { Fact, Head } from '../../ui/blocks.tsx';
import { useNow } from '../../ui/kit.tsx';

export function StockPage({ s, listings, dead }: { s: Stock | null; listings: Listings | null; dead: DeadStock | null }) {
  const now = useNow();
  const facts: Fact[] = [
    ...(s ? [{ label: 'Selling sizes that are gone', value: num(s.out), note: `About ${num(s.lost)} units a day are not sold` }, { label: 'Sizes that soon will be', value: num(s.low), note: `Stock for ${plural(s.cover, 'day')} or less` }] : []),
    ...(listings ? [{ label: 'In stock, shown as empty', value: num(listings.not_listed), note: `Of ${plural(listings.listings, 'listing')}` }] : []),
    ...(dead ? [{ label: `Sold nothing in ${plural(dead.days, 'day')}`, value: num(dead.dead), note: `SKUs, with ${plural(dead.dead_units, 'piece')} in stock` }] : []),
  ];
  return (
    <>
      <Facts label="Stock in short" of={facts} />
      <Row>
        {s?.styles.length ? <RunsOut key="out" w={listings?.channels.length ? 7 : 12} s={s} now={now} /> : null}
        {listings?.channels.length ? <Hidden key="hidden" w={s?.styles.length ? 5 : 12} l={listings} now={now} /> : null}
      </Row>
    </>
  );
}
const Hidden = ({ l, now }: { l: Listings; now: number } & Partial<Head>) => (
  <Block title="In stock, but shown as empty" sub={`Listings by channel. ${when(l.at, now)}`}>
    <Table label="In stock, but shown as empty"><thead><tr><th>Channel</th><th className="n">Listings</th></tr></thead>
      <tbody>{l.channels.map((c) => <tr key={c.channel}><td>{calm(c.channel)}</td><td className="n">{num(c.not_listed)}</td></tr>)}</tbody></Table>
    <p className="under">An inventory push (Workings, OMSGuru) usually puts them right.</p>
  </Block>
);

function RunsOut({ s, now }: { s: Stock; now: number } & Partial<Head>) {
  const [shown, more] = useMore(s.styles, 7), max = Math.max(1, ...s.styles.map((x) => x.per_day));
  return (
    <Block title="Running out of stock" sub={`${plural(s.out, 'size')} gone, ${num(s.low)} with ${plural(s.cover, 'day')} or less. ${when(s.published_at || s.date, now)}`}>
      <Table bars label="Running out of stock"><thead><tr><th>Style</th><th className="barcell"><span className="sr">Compared</span></th><th className="n">Sells a day</th></tr></thead>
        <tbody>{shown.map((x) => { const gone = x.sizes.filter((z) => !z.stock).map((z) => z.size), low = x.sizes.filter((z) => z.stock).map((z) => `${z.size} (${num(z.stock)})`);
          return <tr key={x.style}><td><span className="stack">{x.style}<small className="faint">{[gone.length ? `${list(gone)} gone` : '', low.length ? `${list(low)} left` : ''].filter(Boolean).join(', ')}</small></span></td><BarCell value={x.per_day} max={max} /><td className="n">{x.per_day.toFixed(1)}</td></tr>; })}</tbody></Table>{more}
      {s.styles_count > s.styles.length ? <p className="under">The first {num(s.styles.length)} of {num(s.styles_count)} styles. All of them are in the Telegram message.</p> : null}
    </Block>
  );
}
