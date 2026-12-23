// Charts as plain SVG: thin marks, one axis, hairline grid. A chart fills its block, so blocks side by side end together.
// Pointer and arrow keys show every value; each chart can also be read as a table. A value that is not known is a gap in a
// line and a dash in the table, never a zero.
import { useLayoutEffect, useRef, useState } from 'react';
import type { KeyboardEvent, PointerEvent, ReactNode } from 'react';
import { num } from '../lib/format.ts';
import { Block, Table, useMore } from '../ui/blocks.tsx';
import type { Head } from '../ui/blocks.tsx';

export interface Series { key: string; name: string; color: string }
export interface Row { key: string; label: string; title: string; values: Record<string, number | null | undefined>; note?: string }
type Format = (v: number | null | undefined) => string;
interface ChartProps { rows: Row[]; series: Series[]; label: string; format?: Format; tick?: Format; height?: number; total?: string }

/** The room a chart has. The drawing itself takes none, so it follows its block in both directions. */
function useRoom(least: number) {
  const ref = useRef<HTMLDivElement>(null), [room, setRoom] = useState({ width: 640, height: least });
  useLayoutEffect(() => {
    const el = ref.current!, measure = () => {
      const width = Math.max(240, Math.round(el.clientWidth) || 640), height = Math.max(120, Math.round(el.clientHeight) || least);
      setRoom((old) => (old.width === width && old.height === height ? old : { width, height }));
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, [least]);
  return [ref, room] as const;
}

/** Round steps from `lo` to at least `hi`: 0, 50, 100, 150. */
export function ticksFor(lo: number, hi: number, about = 4) {
  const raw = Math.max(hi - lo, 1e-9) / about, unit = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * unit).find((s) => s >= raw)!;
  const from = Math.floor(lo / step) * step, out = [from];
  while (out.at(-1)! < hi - step * 1e-6) out.push(Number((from + step * out.length).toPrecision(12)));
  return out;
}

const PAD = { top: 18, right: 4, bottom: 26, left: 46 };
/** Labels under the axis: every one if they fit, else every n-th, always with the last. */
function labelled(count: number, width: number, room = 44) {
  const every = Math.max(1, Math.ceil(count / Math.max(2, Math.floor(width / room))));
  return (i: number) => (count - 1 - i) % every === 0;
}
/** The columns that carry their value: all of a few, else the highest and the last. */
export function valued(values: (number | null | undefined)[], room: number) {
  const known = values.flatMap((v, i) => (v == null ? [] : [i]));
  if (!known.length || room >= 46) return new Set(known);
  const last = known.at(-1)!, top = known.reduce((a, i) => (values[i]! > values[a]! ? i : a), known[0]);
  return new Set(Math.abs(last - top) * room < 46 ? [top] : [top, last]);
}

function Frame({ label, rows, series, format = num, total, width, height, least, at, x, onMove, setAt, children, ref }: ChartProps & {
  width: number; height: number; least: number; at: number | null; x: (i: number) => number; onMove: (px: number) => number; setAt: (i: number | null) => void; children: ReactNode; ref: React.Ref<HTMLDivElement>;
}) {
  const move = (e: PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    setAt(rows.length ? Math.max(0, Math.min(rows.length - 1, onMove(((e.clientX - box.left) / box.width) * width))) : null);
  };
  const key = (e: KeyboardEvent) => {
    const now = at ?? rows.length, next = { ArrowLeft: now - 1, ArrowRight: now + 1, Home: 0, End: rows.length - 1 }[e.key];
    if (e.key === 'Escape') setAt(null);
    if (next === undefined || !rows.length) return;
    e.preventDefault();
    setAt(Math.max(0, Math.min(rows.length - 1, next)));
  };
  const row = at === null ? null : rows[at], px = at === null ? 0 : x(at), right = px > width * 0.55;
  return (
    <div ref={ref} className="chart" role="group" aria-label={`${label}. Use the arrow keys to read each value.`} tabIndex={0} style={{ minHeight: least }}
      onPointerMove={move} onPointerDown={move} onPointerLeave={() => setAt(null)} onKeyDown={key} onBlur={() => setAt(null)}>
      <svg viewBox={`0 0 ${width} ${height}`} width={width} height={height} aria-hidden>{children}</svg>
      <div className="tip" role="status" data-on={row ? '' : undefined} style={right ? { right: width - px + 12 } : { left: px + 12 }}>
        {row ? (
          <>
            <p>{row.title}</p>
            <dl>{series.map((s) => <div key={s.key}><dt><i style={{ background: s.color }} />{s.name}</dt><dd>{format(row.values[s.key])}</dd></div>)}
              {total ? <div><dt>{total}</dt><dd>{format(series.reduce((a, s) => a + (row.values[s.key] ?? 0), 0))}</dd></div> : null}</dl>
            {row.note ? <p className="faint">{row.note}</p> : null}
          </>
        ) : null}
      </div>
    </div>
  );
}

const Grid = ({ ticks, y, width, tick }: { ticks: number[]; y: (v: number) => number; width: number; tick: Format }) => (
  <>{ticks.map((t, i) => (
    <g key={t}><line x1={PAD.left} x2={width - PAD.right} y1={y(t)} y2={y(t)} className={i ? 'grid' : 'axis'} /><text x={PAD.left - 8} y={y(t) + 4} textAnchor="end">{tick(t)}</text></g>
  ))}</>
);

/** Columns, plain or stacked: a rounded top, square on the baseline, a hairline of ground between the parts. */
export function BarChart(props: ChartProps) {
  const { rows, series, height: least = 240, tick = num } = props, [ref, { width, height }] = useRoom(least), [at, setAt] = useState<number | null>(null);
  const inner = width - PAD.left - PAD.right, room = inner / Math.max(1, rows.length), bar = Math.max(2, Math.min(28, room * 0.72));
  const sums = rows.map((r) => (series.some((s) => r.values[s.key] != null) ? series.reduce((a, s) => a + (r.values[s.key] ?? 0), 0) : null));
  const ticks = ticksFor(0, Math.max(1, ...sums.map((v) => v ?? 0)));
  const floor = height - PAD.bottom, y = (v: number) => floor - (v / ticks.at(-1)!) * (floor - PAD.top), x = (i: number) => PAD.left + room * (i + 0.5);
  const shown = labelled(rows.length, inner), said = valued(sums, room);
  return (
    <Frame {...props} ref={ref} least={least} width={width} height={height} at={at} setAt={setAt} x={x} onMove={(px) => Math.floor((px - PAD.left) / room)}>
      <Grid ticks={ticks} y={y} width={width} tick={tick} />
      {at === null ? null : <rect x={PAD.left + room * at} y={PAD.top} width={room} height={floor - PAD.top} className="band" />}
      {rows.map((r, i) => {
        const parts = series.filter((s) => (r.values[s.key] ?? 0) > 0);
        let base = 0;
        return (
          <g key={r.key}>
            {parts.map((s, k) => {
              const v = r.values[s.key]!, top = y(base + v), gap = k ? 2 : 0, h = Math.max(1, y(base) - top - gap), left = x(i) - bar / 2;
              base += v;
              const round = k === parts.length - 1 ? Math.min(4, bar / 2, h) : 0;
              return <path key={s.key} style={{ fill: s.color }} d={`M${left} ${top + h}V${top + round}q0 ${-round} ${round} ${-round}h${bar - 2 * round}q${round} 0 ${round} ${round}V${top + h}Z`} />;
            })}
            {said.has(i) && at === null ? <text x={x(i)} y={y(sums[i]!) - 6} textAnchor="middle" className="name">{tick(sums[i])}</text> : null}
            {shown(i) ? <text x={x(i)} y={height - 8} textAnchor="middle">{r.label}</text> : null}
          </g>
        );
      })}
    </Frame>
  );
}

/** Lines over the same days, with a hairline and a ringed dot at the day looked at. Named where they end if the ends lie apart. */
export function LineChart({ min, max, ...props }: ChartProps & { min?: number; max?: number }) {
  const { rows, series, height: least = 240, tick = num, format = num } = props, [ref, { width, height }] = useRoom(least), [at, setAt] = useState<number | null>(null);
  const known = rows.flatMap((r) => series.map((s) => r.values[s.key])).filter((v): v is number => v != null);
  const low = Math.min(...known), high = Math.max(...known), some = known.length > 0;
  const ticks = ticksFor(min ?? (some ? Math.max(0, low - (high - low || high) * 0.15) : 0), max ?? (some ? high : 1));
  if (max !== undefined) while (ticks.length > 2 && ticks.at(-1)! > max) ticks.pop();
  const floor = height - PAD.bottom, lo = ticks[0], hi = ticks.at(-1)!, y = (v: number) => floor - ((v - lo) / (hi - lo)) * (floor - PAD.top);
  const ends = series.map((s) => { const i = rows.findLastIndex((r) => r.values[s.key] != null); return i < 0 ? null : { s, i, value: rows[i].values[s.key]!, y: y(rows[i].values[s.key]!) }; }).filter((e) => e !== null);
  const apart = [...ends].sort((a, b) => a.y - b.y).every((e, i, all) => !i || e.y - all[i - 1].y >= 16);
  const names = apart ? (series.length > 1 ? 62 : 52) : 12, inner = width - PAD.left - names;
  const x = (i: number) => PAD.left + (rows.length < 2 ? inner / 2 : (inner * i) / (rows.length - 1));
  const shown = labelled(rows.length, inner);
  return (
    <Frame {...props} ref={ref} least={least} width={width} height={height} at={at} setAt={setAt} x={x} onMove={(px) => Math.round(((px - PAD.left) / inner) * (rows.length - 1))}>
      <Grid ticks={ticks} y={y} width={width - names + PAD.right} tick={tick} />
      {rows.map((r, i) => (shown(i) ? <text key={r.key} x={x(i)} y={height - 8} textAnchor="middle">{r.label}</text> : null))}
      {at === null ? null : <line x1={x(at)} x2={x(at)} y1={PAD.top} y2={floor} className="axis" />}
      {series.map((s) => {
        let pen = false;
        const d = rows.map((r, i) => { const v = r.values[s.key]; if (v == null) { pen = false; return ''; } const step = `${pen ? 'L' : 'M'}${x(i).toFixed(1)} ${y(v).toFixed(1)}`; pen = true; return step; }).join('');
        return <path key={s.key} d={d} className="line" style={{ stroke: s.color }} />;
      })}
      {apart ? ends.map((e) => <text key={e.s.key} x={x(e.i) + 9} y={e.y + 4} className="name">{series.length > 1 ? e.s.name : format(e.value)}</text>) : null}
      {(at === null ? ends.map((e) => ({ key: e.s.key, color: e.s.color, x: x(e.i), y: e.y })) : series.flatMap((s) => { const v = rows[at].values[s.key]; return v == null ? [] : [{ key: s.key, color: s.color, x: x(at), y: y(v) }]; }))
        .map((p) => <circle key={p.key} cx={p.x} cy={p.y} r={4.5} className="point" style={{ fill: p.color }} />)}
    </Frame>
  );
}

export const Legend = ({ of }: { of: { name: string; color: string }[] }) => <ul className="legend">{of.map((s) => <li key={s.name}><i style={{ background: s.color }} />{s.name}</li>)}</ul>;

/** A block with a chart, its legend, and the same figures as a table. */
export function Figure({ title, sub, chart: Chart, first, w: _, ...props }: ChartProps & Head & { chart: (p: any) => ReactNode; first: string; min?: number; max?: number }) {
  const [table, setTable] = useState(false), { rows, series, format = num, total } = props, [shown, more] = useMore([...rows].reverse(), 9);
  return (
    <Block title={title} sub={sub} end={<button type="button" className="btn btn-text btn-small" aria-pressed={table} onClick={() => setTable(!table)}>{table ? 'Show chart' : 'Show table'}</button>}>
      {table ? (
        <><Table label={`${title}, as a table`}><thead><tr><th>{first}</th>{series.map((s) => <th key={s.key} className="n">{s.name}</th>)}{total ? <th className="n">{total}</th> : null}</tr></thead>
          <tbody>{shown.map((r) => (
            <tr key={r.key}><td>{r.title}</td>{series.map((s) => <td key={s.key} className="n">{format(r.values[s.key])}</td>)}
              {total ? <td className="n">{format(series.reduce((a, s) => a + (r.values[s.key] ?? 0), 0))}</td> : null}</tr>
          ))}</tbody></Table>{more}</>
      ) : <>{series.length > 1 ? <Legend of={series} /> : null}<Chart {...props} /></>}
    </Block>
  );
}

/** A bar inside a table row; the number stands beside it. */
export const BarCell = ({ value, max, color = 'var(--s1)' }: { value: number; max: number; color?: string }) => (
  <td className="barcell" aria-hidden><i style={{ width: `${max > 0 ? Math.max(value > 0 ? 1.5 : 0, (value / max) * 100) : 0}%`, background: color }} /></td>
);
