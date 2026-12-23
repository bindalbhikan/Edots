// Pieces the number pages share: one sheet of paper per topic, its sections split by hairlines.
import { Check, Copy } from 'lucide-react';
import { useState } from 'react';
import type { ReactNode } from 'react';
import { BarCell } from '../../charts/charts.tsx';
import { num, percent } from '../../lib/format.ts';
import type { Split } from '../../lib/types.ts';
import { Button } from '../../ui/kit.tsx';

export const Paper = ({ children }: { children: ReactNode }) => <div className="paper">{children}</div>;
/** `w` = how many of twelve columns it takes on a wide screen. */
export function Part({ title, sub, w = 12, children, end }: { title?: ReactNode; sub?: ReactNode; w?: 4 | 5 | 6 | 7 | 8 | 12; children: ReactNode; end?: ReactNode }) {
  return <section data-w={w}>{title ? <div className="head"><div><h3>{title}</h3>{sub ? <p className="quiet">{sub}</p> : null}</div>{end}</div> : null}{children}</section>;
}
export const Notes = ({ of, title = 'Notes of the last run' }: { of?: string[]; title?: string }) => (of?.length ? <Part title={title}><ul className="notes">{of.map((n) => <li key={n}>{n}</li>)}</ul></Part> : null);

/** A long list with its own scroll. */
export const Scroll = ({ label, children }: { label: string; children: ReactNode }) => <div className="scroll" tabIndex={0} role="group" aria-label={label}>{children}</div>;
export const None = ({ of, children = 'Nothing here.' }: { of: number; children?: ReactNode }) => <tr><td colSpan={of} className="quiet">{children}</td></tr>;

export function CopyList({ of, what = 'AWBs' }: { of: string[]; what?: string }) {
  const [state, setState] = useState<'' | 'done' | 'failed'>('');
  const copy = async () => {
    try { await navigator.clipboard.writeText(of.join('\n')); setState('done'); } catch { setState('failed'); }
    setTimeout(() => setState(''), 2000);
  };
  return <Button small disabled={!of.length} icon={state === 'done' ? <Check size={16} /> : <Copy size={16} />} onClick={copy}>{state === 'done' ? `${num(of.length)} copied` : state === 'failed' ? 'Copying is not allowed here' : `Copy ${num(of.length)} ${what}`}</Button>;
}

/** Name, sold, returned and the return rate of each. */
export function SplitTable({ of, first }: { of?: Split[]; first: string }) {
  if (!of?.length) return <p className="quiet">Not known for this portal.</p>;
  const max = Math.max(1, ...of.map((r) => r.rate));
  return (
    <table><thead><tr><th>{first}</th><th className="n">Sold</th><th className="n">Returned</th><th aria-hidden className="barcell" /><th className="n">Rate</th></tr></thead>
      <tbody>{of.map((r) => <tr key={r.name}><td>{r.name}</td><td className="n">{num(r.sold)}</td><td className="n">{num(r.returned)}</td><BarCell value={r.rate} max={max} color="var(--s2)" /><td className="n"><strong>{percent(r.rate)}</strong></td></tr>)}</tbody></table>
  );
}
/** A change against another period: a sign and a colour, never the colour alone. */
export const Change = ({ of }: { of: number | null }) => <span className={of === null ? 'faint' : of < 0 ? 'bad' : 'good'}>{of === null ? '—' : `${of > 0 ? '+' : ''}${Math.round(of)}%`}</span>;
