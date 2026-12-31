// How every page is laid out: white blocks on the ground, side by side in rows. The blocks of a row are equally high and
// their first lines stand at the same height; one that is alone takes the whole width, so no row has a hole. Every table
// in them is the same table: its lines run from edge to edge, its numbers stand under each other.
import { ArrowDown, ArrowUp, ChevronDown } from 'lucide-react';
import { Children, createContext, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import type { CSSProperties, ReactElement, ReactNode } from 'react';
import { Link } from 'wouter';
import { num, tied } from '../lib/format.ts';
import type { PortalId } from '../lib/portals.ts';

/** How many of twelve columns a block takes in its row. */
export type Wide = 4 | 5 | 6 | 7 | 8 | 12;
const Level = createContext<2 | 3>(2);

const LOGOS = import.meta.glob<string>('../portals/*.png', { eager: true, query: '?url', import: 'default' });
/** A portal's logo: the same picture in the menu, on its pages and on Today. All are one family, made by
    scripts/dashboard/portal_logo.py. The portal's name always stands beside it, so it says nothing by itself. */
export const Tile = ({ of, big }: { of: PortalId; big?: boolean }) => <img src={LOGOS[`../portals/${of}.png`]} alt="" className={big ? 'tile tile-big' : 'tile'} width={big ? 44 : 22} height={big ? 44 : 22} />;

/** The top of a page: its name, what it is for, and at the end what can be done on it. */
export const PageHead = ({ title, sub, children }: { title: string; sub?: ReactNode; children?: ReactNode }) => (
  <header className="page-head"><div><h1>{title}</h1>{sub ? <p className="quiet">{sub}</p> : null}</div>{children}</header>
);

/** Blocks side by side. One that has nothing to show is left out here (null), or its place would stay empty.
    `slim`: short lines only, so they stay side by side on a narrower page too. */
export function Row({ children, slim }: { children: ReactNode; slim?: boolean }) {
  const wide = Children.toArray(children).map((c) => (c as ReactElement<{ w?: Wide }>).props.w || 12);
  return <div className={slim ? 'row slim' : 'row'} data-n={wide.length} style={{ '--cols': wide.map((w) => `minmax(0, ${w}fr)`).join(' ') } as CSSProperties}>{children}</div>;
}
/** Two blocks on top of each other beside a tall one. */
export const Stack = ({ children }: { w?: Wide; children: ReactNode }) => <div className="stacked">{children}</div>;

export interface Head { title: ReactNode; sub?: ReactNode; end?: ReactNode; w?: Wide }
/** `fold`: only its first line, until it is pressed: for what is not needed every day. 'open' starts unfolded. */
type Fold = boolean | 'open';
export function Block({ title, sub, end, children, className = '', fold }: Head & { children?: ReactNode; className?: string; fold?: Fold }) {
  const id = useId(), Title = `h${useContext(Level)}` as 'h2' | 'h3';
  if (fold) return (
    <details className={`block fold ${className}`} aria-labelledby={id} open={fold === 'open'}>
      <summary><div><Title id={id}>{title}</Title>{sub ? <p className="quiet">{tied(sub)}</p> : null}</div><ChevronDown size={20} aria-hidden /></summary>
      <div className="block-body">{end}{children}</div>
    </details>
  );
  return (
    <section className={`block ${className}`} aria-labelledby={id}>
      <header className="block-head"><div><Title id={id}>{title}</Title>{sub ? <p className="quiet">{tied(sub)}</p> : null}</div>{end}</header>
      {children ? <div className="block-body">{children}</div> : null}
    </section>
  );
}

/** Rows that belong together, where a page has two sources: each says when it was read. */
export function Group({ title, sub, end, children, fold }: { title: string; sub?: ReactNode; end?: ReactNode; children: ReactNode; fold?: Fold }) {
  const id = useId();
  if (fold) return (
    <details className="group fold" aria-labelledby={id} open={fold === 'open'}>
      <summary className="block"><div><h2 id={id}>{title}</h2>{sub ? <p className="quiet">{sub}</p> : null}</div><ChevronDown size={20} aria-hidden /></summary>
      {end}<Level value={3}>{children}</Level>
    </details>
  );
  return <section className="group" aria-labelledby={id}><header><div><h2 id={id}>{title}</h2>{sub ? <p className="quiet">{sub}</p> : null}</div>{end}</header><Level value={3}>{children}</Level></section>;
}

/** `bars`: a column of bars takes the room that is left. `folds`: on a phone each line becomes a small card of its own. */
/** `cards`: like `folds`, and each number in the card says which one it is, by the head of its column. For tables with more words or numbers than a phone is wide.
    A cell with the class `wide` is left out on a phone: only what the rest of its line says too. */
export function Table({ children, label, bars, folds, cards, className = '' }: { children: ReactNode; label?: string; bars?: boolean; folds?: boolean; cards?: boolean; className?: string }) {
  const table = useRef<HTMLTableElement>(null);
  useLayoutEffect(() => {
    if (!cards || !table.current) return;
    const heads = [...table.current.querySelectorAll('thead th')].map((h) => h.textContent || '');
    for (const row of table.current.tBodies[0]?.rows || []) [...row.cells].forEach((c, i) => { if (c.colSpan === 1 && c.dataset.head !== heads[i]) c.dataset.head = heads[i]; });
  });
  return <div className={`table ${folds || cards ? 'folds' : ''} ${cards ? 'cards' : ''} ${className}`}><table ref={table} aria-label={label} className={bars ? 'bars' : undefined}>{children}</table></div>;
}
/** What explains the figures above it. A long one waits behind one line: the figures come first. */
export function Under({ children }: { children: ReactNode }) {
  const parts = Children.toArray(children), plain = parts.every((c) => typeof c === 'string' || typeof c === 'number') ? parts.join('') : '';
  if (plain.length < 66) return <p className="under">{children}</p>;
  return <details className="why"><summary>{plain.startsWith('*') ? '* ' : ''}About these figures</summary><p className="under">{children}</p></details>;
}
/** One line, whatever its length: what does not fit ends in "…" and is all there on a press (and in the hint). For ids and free words in tables. */
export function Clip({ children }: { children: string }) {
  const [open, setOpen] = useState(false);
  return <span className="clip" title={children} data-open={open || undefined} onClick={() => setOpen(!open)}>{children}</span>;
}
/** A cell of an order: the id, and under it what belongs to it. Two lines on purpose, neither ever breaks. */
export const Two = ({ a, b, mark }: { a?: string | null; b?: string | null; mark?: ReactNode }) => <span className="two"><span className="two-first"><Clip>{a || '—'}</Clip>{mark}</span>{b ? <small className="quiet"><Clip>{b}</Clip></small> : null}</span>;
export const None = ({ of, children = 'Nothing here.' }: { of: number; children?: ReactNode }) => <tr><td colSpan={of} className="quiet">{children}</td></tr>;

/** "Show fewer" far down a list: back to where the list begins, or the reader stands somewhere else on the page. */
function backTo(button: HTMLElement) {
  const block = button.closest('.block');
  if (block && block.getBoundingClientRect().top < 0) block.scrollIntoView?.({ block: 'start' });
}

/** The first ones of a long list, and the button that shows them all. No list scrolls inside the page. */
export function useMore<T>(all: T[], first = 10) {
  const [open, setOpen] = useState(false), more = all.length > first + 2;
  return [open || !more ? all : all.slice(0, first), more
    ? <button type="button" className="more" aria-expanded={open} onClick={(e) => { setOpen(!open); if (open) backTo(e.currentTarget); }}>{open ? 'Show fewer' : `Show all ${num(all.length)}`}</button> : null] as const;
}

/** Marks a figure that became another one while the page was open; the figure itself is always the true one, never counted up. */
function Changed({ children }: { children: ReactNode }) {
  const plain = typeof children === 'string' || typeof children === 'number' ? String(children) : null, was = useRef(plain), [times, setTimes] = useState(0);
  useEffect(() => {
    if (plain !== null && was.current !== null && was.current !== plain) setTimes((n) => n + 1);
    was.current = plain;
  }, [plain]);
  return times ? <span key={times} className="fact-new">{children}</span> : children;
}

/** `must`: the note says the figure is not the whole truth, so it always stands with it. */
export interface Fact { key?: string; label: string; value: ReactNode; note?: ReactNode; trend?: 'up' | 'down'; to?: string; must?: boolean }
const MAIN = 3;
/** The three figures that matter most, the first one with its note. The others and what there is to know about each wait behind
    "More". A figure that is not known or not whole (a dash, a *) keeps its note. */
export function Facts({ of, label, across = 4 }: { of: Fact[]; label: string; across?: 3 | 4 }) {
  const [open, setOpen] = useState(false), shown = open ? of : of.slice(0, MAIN), whole = (f: Fact) => f.value !== '—' && !String(f.value).endsWith('*') && !f.must;
  const more = of.length > MAIN || of.some((f, i) => i > 0 && f.note && whole(f));
  return (
    <ul className="facts-row" data-n={Math.min(shown.length, across)} aria-label={label}>{shown.map((f, i) => {
      const inside = <><span className="quiet">{tied(f.label)}</span>
        <strong><Changed>{f.value}</Changed>{f.trend ? <span className={f.trend === 'down' ? 'bad' : 'good'}>{f.trend === 'down' ? <ArrowDown size={20} aria-label="Down" /> : <ArrowUp size={20} aria-label="Up" />}</span> : null}</strong>
        {f.note && (open || i === 0 || !whole(f)) ? <small className="quiet">{typeof f.note === 'string' ? tied(f.note) : f.note}</small> : null}</>;
      return <li key={f.key || f.label}>{f.to ? <Link href={f.to}>{inside}</Link> : <div>{inside}</div>}</li>;
    })}{more ? <li className="facts-more"><button type="button" aria-expanded={open} aria-label={`${open ? 'Less' : 'More'}: ${label}`} onClick={() => setOpen(!open)}>{open ? 'Less' : 'More'}</button></li> : null}</ul>
  );
}
