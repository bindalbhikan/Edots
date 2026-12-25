// What is running out, what is in stock but not for sale, and what does not sell.
import { num, plural, when } from '../../lib/format.ts';
import { calm } from '../../lib/names.ts';
import type { DeadStock, Listings, Stock } from '../../lib/types.ts';
import { Block, Facts, Row, Table } from '../../ui/blocks.tsx';
import type { Fact, Head } from '../../ui/blocks.tsx';
import { useNow } from '../../ui/kit.tsx';
import { RunsOut } from '../day.tsx';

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
