// Pieces the number pages share.
import { Check, CircleAlert, Copy } from 'lucide-react';
import { useState } from 'react';
import type { ReactNode } from 'react';
import { BarCell } from '../../charts/charts.tsx';
import { freshness } from '../../lib/brief.ts';
import { num, percent } from '../../lib/format.ts';
import type { Split } from '../../lib/types.ts';
import { Block, None, Table } from '../../ui/blocks.tsx';
import type { Head } from '../../ui/blocks.tsx';
import { Button, useNow } from '../../ui/kit.tsx';

/** "Updated 4:42 PM"; amber when it is older than its working should leave it. `monthly`: old is how it is meant to be. */
export function Fresh({ at, monthly }: { at?: string; monthly?: boolean }) {
  const fresh = freshness(at, useNow());
  if (!fresh) return null;
  const old = fresh.old && !monthly;
  return <p className={old ? 'fresh old' : 'fresh'}>{old ? <CircleAlert size={16} aria-hidden /> : null}{fresh.text}{old ? ', older than usual' : ''}</p>;
}

export const Notes = ({ of, title = 'Notes of the last run' }: Partial<Head> & { of: string[] }) => <Block fold title={`${title} (${of.length})`}><ul className="notes">{of.map((n) => <li key={n}>{n}</li>)}</ul></Block>;

export function CopyList({ of, what = 'AWBs' }: { of: string[]; what?: string }) {
  const [state, setState] = useState<'' | 'done' | 'failed'>('');
  const copy = async () => {
    try { await navigator.clipboard.writeText(of.join('\n')); setState('done'); } catch { setState('failed'); }
    setTimeout(() => setState(''), 2000);
  };
  return <Button small disabled={!of.length} icon={state === 'done' ? <Check size={16} /> : <Copy size={16} />} onClick={copy}>{state === 'done' ? `${num(of.length)} copied` : state === 'failed' ? 'Copying is not allowed here' : `Copy ${num(of.length)} ${what}`}</Button>;
}

/** Name, sold, returned and the return rate of each. */
export function SplitTable({ of, first }: { of: Split[]; first: string }) {
  return (
    <Table className="long"><thead><tr><th>{first}</th><th className="n">Sold</th><th className="n">Returned</th><th className="n">Rate</th></tr></thead>
      <tbody>{of.length ? of.map((r) => <tr key={r.name}><td>{r.name}</td><td className="n">{num(r.sold)}</td><td className="n">{num(r.returned)}</td><td className="n"><strong>{percent(r.rate)}</strong></td></tr>) : <None of={4}>Not known for this portal.</None>}</tbody></Table>
  );
}
/** A name, its bar and its count: the shape of most small tables here. `words`: long names, so the bar gives them room. */
export function BarTable({ first, count, rows, color = 'var(--s2)', more, empty, words }: {
  first: string; count: string; rows: { name: string; n: number | null | undefined; color?: string; also?: ReactNode; strong?: boolean }[]; color?: string; more?: string; empty?: string; words?: boolean;
}) {
  const max = Math.max(1, ...rows.map((r) => r.n || 0));
  return (
    <Table bars className={words ? 'words long' : 'long'}><thead><tr><th>{first}</th><th className="barcell"><span className="sr">Compared</span></th><th className="n">{count}</th>{more ? <th className="n">{more}</th> : null}</tr></thead>
      <tbody>{rows.length ? rows.map((r) => <tr key={r.name}><td>{r.strong ? <strong>{r.name}</strong> : r.name}</td><BarCell value={r.n || 0} max={max} color={r.color || color} /><td className="n">{num(r.n)}</td>{more ? <td className="n">{r.also}</td> : null}</tr>) : <None of={more ? 4 : 3}>{empty}</None>}</tbody></Table>
  );
}
/** A change against another period: a sign and a colour, never the colour alone. Nothing to compare with is a dash, not 0%. */
export const Change = ({ of }: { of: number | null }) => <span className={of === null ? 'faint' : of < 0 ? 'bad' : 'good'}>{of === null ? '—' : `${of > 0 ? '+' : ''}${num(Math.round(of))}%`}</span>;
