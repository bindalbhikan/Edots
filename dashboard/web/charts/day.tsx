// Today as dots: every run is one, stacked in its half hour, with what is still to come as rings after "now".
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { CSSProperties, KeyboardEvent } from 'react';
import { clock, took } from '../lib/format.ts';
import { plainName } from '../lib/names.ts';
import type { Mark } from '../lib/schedule.ts';

const WORD: Record<Mark['state'], string> = { done: 'Done', failed: 'Failed', stopped: 'Stopped', running: 'Running', next: 'To come', missed: 'Did not start' };
/** The same small mark in the sentence, the panel and the lists. */
export const Dot = ({ state }: { state: Mark['state'] }) => (
  <svg className={`dot dot-${state}`} viewBox="0 0 16 16" aria-hidden>
    <circle cx="8" cy="8" r={state === 'next' || state === 'missed' ? 6.25 : 7.25} />
    {state === 'failed' || state === 'missed' ? <path d="M5.4 5.4l5.2 5.2M10.6 5.4l-5.2 5.2" /> : null}
  </svg>
);
function sayMark(m: Mark, now: number) {
  const time = clock(m.at);
  if (m.state === 'next') return `Starts at ${time}`;
  if (m.state === 'missed') return `Should have started at ${time}`;
  if (m.state === 'running') return `Running for ${took(now - m.at)}, since ${time}`;
  return `${WORD[m.state]} at ${m.run?.ended ? clock(m.run.ended) : time}${m.run?.minutes ? `, took ${m.run.minutes} min` : ''}`;
}

export function DayDots({ marks, midnight, now, open }: { marks: Mark[]; midnight: number; now: number; open: (m: Mark) => void }) {
  const box = useRef<HTMLDivElement>(null), [width, setWidth] = useState(900), [seen, setSeen] = useState<string | null>(null), [roving, setRoving] = useState<string | null>(null);
  useLayoutEffect(() => {
    const el = box.current!, measure = () => setWidth(el.clientWidth || 900);
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);
  const slots = width < 560 ? 24 : 48, column = width / slots, dot = Math.min(16, column - 3), step = dot + 4;
  const placed = useMemo(() => {
    const height = new Map<number, number>();
    return marks.map((m) => {
      const slot = Math.max(0, Math.min(slots - 1, Math.floor(((m.at - midnight) / 86_400_000) * slots))), row = height.get(slot) || 0;
      height.set(slot, row + 1);
      return { ...m, left: (slot + 0.5) * column, row };
    });
  }, [marks, midnight, slots, column]);
  const rows = Math.max(3, ...placed.map((p) => p.row + 1)), nowAt = Math.min(1, Math.max(0, (now - midnight) / 86_400_000)) * width;
  const shown = placed.find((p) => p.key === seen), stop = placed.some((p) => p.key === roving) ? roving : placed.find((p) => p.state === 'failed' || p.state === 'missed')?.key ?? placed[0]?.key;
  const go = (e: KeyboardEvent) => {
    const i = placed.findIndex((p) => p.key === stop), next = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: placed.length - 1 }[e.key];
    if (next === undefined || !placed[next]) return;
    e.preventDefault();
    setRoving(placed[next].key);
    box.current!.querySelector<HTMLButtonElement>(`[data-key="${CSS.escape(placed[next].key)}"]`)?.focus();
  };
  const hours = width < 560 ? [0, 6, 12, 18] : [0, 3, 6, 9, 12, 15, 18, 21];
  return (
    <div className="day">
      <div ref={box} className="day-dots" role="group" aria-label="Today's runs, by time. Use the arrow keys to go through them." style={{ height: rows * step + 26 }} onKeyDown={go}>
        <i className="day-now" style={{ left: nowAt }} aria-hidden><span data-side={nowAt > width - 70 ? 'left' : undefined}>{clock(now)}</span></i>
        {placed.map((p) => (
          <button key={p.key} type="button" data-key={p.key} tabIndex={p.key === stop ? 0 : -1} aria-label={`${plainName(p.name)}. ${sayMark(p, now)}`}
            style={{ left: p.left - column / 2, bottom: p.row * step, width: column, height: step, '--dot': `${dot}px` } as CSSProperties}
            onPointerEnter={() => setSeen(p.key)} onPointerLeave={() => setSeen(null)} onFocus={() => { setSeen(p.key); setRoving(p.key); }} onBlur={() => setSeen(null)} onClick={() => open(p)}>
            <Dot state={p.state} />
          </button>
        ))}
        {shown ? (
          <div className="tip day-tip" data-on="" style={{ bottom: (shown.row + 1) * step + 4, ...(shown.left > width * 0.6 ? { right: Math.max(0, width - shown.left - 24) } : { left: Math.max(0, shown.left - 24) }) }}>
            <p>{plainName(shown.name)}</p><span>{sayMark(shown, now)}</span>
          </div>
        ) : null}
      </div>
      <ol className="day-hours" aria-hidden>{hours.map((h) => <li key={h} style={{ left: `${(h / 24) * 100}%` }}>{h % 12 || 12} {h < 12 ? 'AM' : 'PM'}</li>)}</ol>
    </div>
  );
}
