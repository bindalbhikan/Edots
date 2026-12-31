// The building blocks every view uses.
import { AlertTriangle, Ban, Check, CircleCheck, CircleDashed, CircleDot, CircleHelp, CircleMinus, CircleX, Clock3, Info, LoaderCircle, Search, Undo2, WandSparkles, X } from 'lucide-react';
import { createContext, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ButtonHTMLAttributes, InputHTMLAttributes, PointerEvent, ReactNode } from 'react';
import { ApiError, sentence } from '../lib/api.ts';
import { tied } from '../lib/format.ts';
import { SOFT, knock, move, slide } from '../lib/motion.ts';

// ------------------------------------------------------------------ buttons
type Look = 'main' | 'line' | 'text' | 'stop' | 'icon';
type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & { look?: Look; small?: boolean; busy?: boolean; icon?: ReactNode };
export function Button({ look = 'line', small, busy, icon, children, className = '', disabled, ...rest }: ButtonProps) {
  return (
    <button type="button" className={`btn btn-${look} ${small ? 'btn-small' : ''} ${className}`} disabled={disabled || busy} aria-busy={busy || undefined} {...rest}>
      {busy ? <LoaderCircle size={18} className="turning" /> : icon}{children}
    </button>
  );
}
export const IconButton = ({ label, children, ...rest }: ButtonProps & { label: string }) => (
  <Button look="icon" aria-label={label} title={label} {...rest}>{children}</Button>
);

// ------------------------------------------------------------------ states
const WORDS: Record<string, string> = {
  completed: 'Done', done: 'Done', failed: 'Failed', running: 'Running', partial: 'Stopped', stopped: 'Stopped', none: 'Not run yet', next: 'To come', missed: 'Did not start',
  waiting: 'Waiting', skipped: 'Skipped', building: 'Being built', not_done: 'Not done', checking: 'Being checked', clash: 'Clashes with newer code', ready: 'Ready', asks: 'Asks you', change: 'Change', going_live: 'Going live',
  live: 'Live', undoing: 'Being taken back', undone: 'Taken back', dropped: 'Thrown away', passed: 'Passed',
};
const GLYPHS: Record<string, typeof Check> = {
  completed: CircleCheck, done: CircleCheck, passed: CircleCheck, live: CircleCheck, failed: CircleX, clash: CircleX, missed: CircleX, partial: CircleMinus, stopped: CircleMinus, skipped: CircleMinus,
  none: CircleDashed, waiting: CircleDashed, next: Clock3, ready: CircleDot, asks: CircleHelp, change: WandSparkles, not_done: Ban, dropped: Ban, undone: Undo2,
};
export function State({ of, children, bare }: { of: string; children?: ReactNode; bare?: boolean }) {
  const Glyph = GLYPHS[of] || LoaderCircle, word = tied(children ?? WORDS[of] ?? of);
  return <span className={`state state-${of}`}><Glyph aria-hidden className={GLYPHS[of] ? '' : 'turning'} /><span className={bare ? 'sr' : ''}>{word}</span></span>;
}

/** A row of links that scrolls sideways on a phone: the one that is open is always in sight. The page itself does not move. */
export function Strip({ label, at, className, children }: { label: string; at: string; className?: string; children: ReactNode }) {
  const strip = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const show = () => {
      const row = strip.current, one = row?.querySelector('[aria-current]');
      if (!row || !one || row.scrollWidth <= row.clientWidth) return;
      const a = one.getBoundingClientRect(), b = row.getBoundingClientRect();
      row.scrollLeft += a.left + a.width / 2 - b.left - b.width / 2;
    };
    show();
    if (strip.current && label) slide(strip.current, label);
    // the first time the words get wider when their font arrives
    document.fonts?.ready.then(show);
  }, [at, label]);
  return <nav ref={strip} className={className} aria-label={label}>{children}</nav>;
}

// ------------------------------------------------------------------ form controls
export function Field({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return <label className="field"><span>{label}</span>{children}{hint ? <small>{hint}</small> : null}</label>;
}
export function Switch({ on, set, label, hint, disabled, hideLabel }: { on: boolean; set: (on: boolean) => void; label: string; hint?: ReactNode; disabled?: boolean; hideLabel?: boolean }) {
  return (
    <label className="switch">
      <input type="checkbox" role="switch" checked={on} disabled={disabled} onChange={(e) => set(e.target.checked)} /><i aria-hidden />
      <span className={hideLabel ? 'sr' : ''}>{label}{hint ? <small className="faint"><br />{hint}</small> : null}</span>
    </label>
  );
}
export function Picks<T extends string>({ of, picked, pick, label }: { of: { value: T; label: string }[]; picked: T; pick: (v: T) => void; label: string }) {
  return <div className="picks" role="group" aria-label={label}>{of.map((o) => <button key={o.value} type="button" className="pick" aria-pressed={o.value === picked} onClick={() => pick(o.value)}>{o.label}</button>)}</div>;
}
export const SearchBox = ({ label, ...rest }: InputHTMLAttributes<HTMLInputElement> & { label: string }) => (
  <div className="search"><Search aria-hidden /><input className="input" type="search" aria-label={label} placeholder={label} {...rest} /></div>
);

// ------------------------------------------------------------------ in place of content
export const Waiting = ({ children = 'Loading' }: { children?: ReactNode }) => <p className="waiting" role="status"><LoaderCircle size={18} className="turning" aria-hidden />{children}</p>;
export const Empty = ({ children }: { children: ReactNode }) => <div className="empty">{children}</div>;
export function Note({ tone, children }: { tone?: 'bad' | 'warn'; children: ReactNode }) {
  const Glyph = tone ? AlertTriangle : Info;
  return <div className={`note ${tone ? `note-${tone}` : ''}`}><Glyph aria-hidden /><div>{children}</div></div>;
}
/** The three things a view can be before it has its data: loading, not allowed, or failed (with another try). */
export function Pending({ query, what }: { query: { error: unknown; refetch: () => unknown; isFetching: boolean; fetchStatus?: string; isPending?: boolean }; what: string }) {
  if (query.error) {
    const denied = (query.error as ApiError).status === 403;
    return <Note tone={denied ? undefined : 'bad'}><p>{denied ? `Your role does not show ${what}. An administrator can change that in Settings.` : sentence(query.error)}</p>{denied ? null : <Button small busy={query.isFetching} onClick={() => query.refetch()}>Try again</Button>}</Note>;
  }
  if (query.isPending && query.fetchStatus === 'idle') return <Note>Your role does not show {what}.</Note>;
  return <div className="shape" role="status"><span className="sr">Loading {what}</span><i /><i /><i /></div>;
}

// ------------------------------------------------------------------ over the page
export function Sheet({ title, sub, close, children, foot }: { title: ReactNode; sub?: ReactNode; close: () => void; children: ReactNode; foot?: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null), id = useId();
  // before the effects of what is inside, so that a box in it can take the focus
  useLayoutEffect(() => {
    const dialog = ref.current!;
    if (!dialog.open) dialog.showModal();
    return () => dialog.close();
  }, []);
  // it goes the way it came, then the page takes it away
  const wide = () => typeof matchMedia !== 'function' || !matchMedia('(max-width: 52rem)').matches, going = useRef(false);
  const leave = async () => {
    if (going.current) return;
    going.current = true;
    const dialog = ref.current, from = dialog?.style.translate || '0 0';
    void move(dialog, [{ opacity: 1 }, { opacity: 0 }], { duration: 160, pseudoElement: '::backdrop', fill: 'forwards' });
    await move(dialog, [{ translate: from, opacity: 1 }, wide() ? { translate: '32px 0', opacity: 0 } : { translate: '0 100%', opacity: 1 }], { duration: 180, easing: 'ease-in', fill: 'forwards' });
    close();
  };
  // on a phone: pulled down by its head, a panel closes; let go too early, it comes back
  const pull = (e: PointerEvent<HTMLElement>) => {
    const dialog = ref.current, head = e.currentTarget, id = e.pointerId, y = e.clientY;
    if (!dialog || e.pointerType !== 'touch' || wide() || (e.target as Element).closest('button, a')) return;
    let by = 0;
    const drag = (m: globalThis.PointerEvent) => { if (m.pointerId === id) { by = Math.max(0, m.clientY - y); dialog.style.translate = `0 ${by}px`; } };
    const drop = (m: globalThis.PointerEvent) => {
      if (m.pointerId !== id) return;
      head.removeEventListener('pointermove', drag); head.removeEventListener('pointerup', drop); head.removeEventListener('pointercancel', drop);
      if (m.type === 'pointerup' && by > 96) { void leave(); return; }
      dialog.style.translate = '';
      void move(dialog, [{ translate: `0 ${by}px` }, { translate: '0 0' }], { easing: SOFT });
    };
    head.setPointerCapture(id);
    head.addEventListener('pointermove', drag); head.addEventListener('pointerup', drop); head.addEventListener('pointercancel', drop);
  };
  return (
    // a press on the dark part outside closes it: only the backdrop reports the dialog itself as the target
    <dialog ref={ref} className="sheet" aria-labelledby={id} onCancel={(e) => { e.preventDefault(); void leave(); }} onMouseDown={(e) => { if (e.target === e.currentTarget) void leave(); }}>
      <header onPointerDown={pull}><div><h2 id={id}>{title}</h2>{sub ? <div className="quiet">{sub}</div> : null}</div><IconButton label="Close" onClick={leave}><X size={20} /></IconButton></header>
      <div className="sheet-body">{children}</div>
      {foot ? <footer>{foot}</footer> : null}
    </dialog>
  );
}

interface Question { title: string; text?: ReactNode; yes: string; stop?: boolean }
interface Say { text: string; tone?: 'bad'; act?: { label: string; run: () => void } }
const Over = createContext<{ sure: (q: Question) => Promise<boolean>; say: (s: Say | string) => void }>({ sure: async () => false, say: () => undefined });
export const useOver = () => useContext(Over);

export function OverPage({ children }: { children: ReactNode }) {
  const [question, setQuestion] = useState<(Question & { answer: (yes: boolean) => void }) | null>(null);
  const [said, setSaid] = useState<(Say & { id: number; leaving?: boolean })[]>([]);
  const next = useRef(1), toasts = useRef<HTMLDivElement>(null);
  const sure = useCallback((q: Question) => new Promise<boolean>((answer) => setQuestion({ ...q, answer })), []);
  const say = useCallback((s: Say | string) => {
    const id = next.current++, one = typeof s === 'string' ? { text: s } : s;
    if (one.tone === 'bad') knock();
    setSaid((all) => [...all.slice(-2), { ...one, id }]);
    const stays = one.tone === 'bad' || one.act ? 9000 : 5000;
    setTimeout(() => setSaid((all) => all.map((x) => (x.id === id ? { ...x, leaving: true } : x))), stays - 180);
    setTimeout(() => setSaid((all) => all.filter((x) => x.id !== id)), stays);
  }, []);
  // above an open sheet too: the top layer is the only place there
  useEffect(() => {
    const box = toasts.current;
    if (!box?.showPopover) return;
    if (box.matches(':popover-open')) box.hidePopover();
    if (said.length) box.showPopover();
  }, [said.length]);
  const settle = (yes: boolean) => { question?.answer(yes); setQuestion(null); };
  const value = useMemo(() => ({ sure, say }), [sure, say]);
  return (
    <Over value={value}>
      {children}
      {question ? <Sure {...question} settle={settle} /> : null}
      <div ref={toasts} className="toasts" popover="manual" role="status">
        {said.map((s) => (
          <div key={s.id} className="toast" data-tone={s.tone} data-leaving={s.leaving || undefined}>
            {s.tone === 'bad' ? <AlertTriangle size={18} aria-hidden /> : <Check size={18} aria-hidden />}<span>{s.text}</span>
            {s.act ? <button type="button" onClick={() => { s.act!.run(); setSaid((all) => all.filter((x) => x.id !== s.id)); }}>{s.act.label}</button> : null}
          </div>
        ))}
      </div>
    </Over>
  );
}
function Sure({ title, text, yes, stop, settle }: Question & { settle: (yes: boolean) => void }) {
  const ref = useRef<HTMLDialogElement>(null), id = useId();
  useEffect(() => { ref.current!.showModal(); }, []);
  return (
    <dialog ref={ref} className="ask-box" aria-labelledby={id} onCancel={(e) => { e.preventDefault(); settle(false); }}>
      <h2 id={id}>{title}</h2>{text ? <div className="quiet">{text}</div> : null}
      <div><Button onClick={() => settle(false)}>Cancel</Button><Button look={stop ? 'stop' : 'main'} autoFocus onClick={() => settle(true)}>{yes}</Button></div>
    </dialog>
  );
}

/** Runs one change and says how it went; the text of a refusal is the server's own. */
export function useDo() {
  const { say } = useOver();
  return useCallback(async <T,>(work: () => Promise<T>, done?: string | ((r: T) => Say | string)): Promise<T | undefined> => {
    try {
      const r = await work();
      if (done) say(typeof done === 'function' ? done(r) : done);
      return r;
    } catch (error) {
      say({ text: sentence(error), tone: 'bad' });
      return undefined;
    }
  }, [say]);
}

/** The time, again every `every` ms while the page is visible: "in 25 min" and the now line move by themselves. */
export function useNow(every = 30_000) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const tick = () => { if (!document.hidden) setNow(Date.now()); };
    const timer = setInterval(tick, every);
    document.addEventListener('visibilitychange', tick);
    return () => { clearInterval(timer); document.removeEventListener('visibilitychange', tick); };
  }, [every]);
  return now;
}
