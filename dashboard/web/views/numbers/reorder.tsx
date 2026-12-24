import { useState } from 'react';
import { day, num, plural } from '../../lib/format.ts';
import type { Reorder } from '../../lib/types.ts';
import { Block, Facts, None, Table, useMore } from '../../ui/blocks.tsx';
import { SearchBox } from '../../ui/kit.tsx';
import { Notes } from './parts.tsx';

/** What to make again: a line a style, the pieces of each size in it. */
export function ReorderPage({ r }: { r: Reorder }) {
  const [search, setSearch] = useState(''), words = search.trim().toLowerCase(), list = r.styles.filter((s) => s.style.toLowerCase().includes(words)), [shown, more] = useMore(list, 20);
  return (
    <>
      <Facts label="The reorder list in short" of={[
        { label: 'Pieces to make', value: num(r.pieces), note: `For ${plural(r.cover, 'day')} of sale, after ${plural(r.lead, 'day')} of making` },
        { label: 'Styles', value: num(r.styles_count) },
        { label: 'Sizes', value: num(r.skus), note: `${num(r.out)} of them out of stock` },
      ]} />
      <Block title="What to make" sub={`From the sale of the ${plural(r.days, 'day')} before ${day(r.date)}, the stock and the returns`}>
        <div className="filters"><SearchBox label="Find a style" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <Table label="What to make"><thead><tr><th>Style</th><th>Pieces a size</th><th className="n">Sells a day</th><th className="n">Pieces</th></tr></thead>
          <tbody>{list.length ? shown.map((s) => <tr key={s.style}><td>{s.style}</td><td>{s.sizes.map((z) => `${z.size} ${num(z.make)}`).join(', ')}</td><td className="n">{s.per_day.toFixed(1)}</td><td className="n"><strong>{num(s.pieces)}</strong></td></tr>) : <None of={4}>{words ? 'No style matches.' : 'No style is due.'}</None>}</tbody></Table>{more}
        {r.styles_count > r.styles.length ? <p className="under">The first {num(r.styles.length)} of {num(r.styles_count)} styles. All of them are in the workbook on Drive.</p> : null}
      </Block>
      <Notes title="How it is counted" of={r.notes} />
    </>
  );
}
