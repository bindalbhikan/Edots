// One ongoing conversation with eDots, and the box that also runs workings, opens pages and asks for changes.
import { ArrowUp, CirclePlay, Download, FileText, MessageCircle, Mic, PanelsTopLeft, Square, WandSparkles } from 'lucide-react';
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';
import { useLocation } from 'wouter';
import { sentence } from '../lib/api.ts';
import { commandsFor } from '../lib/commands.ts';
import type { Command } from '../lib/commands.ts';
import { answering, askAgent, can, stopAnswer, useChat, useMe, useSend, useSession, useWorkspace } from '../lib/data.ts';
import { size, took, when } from '../lib/format.ts';
import { useAskForChange, useOpen } from '../lib/open.ts';
import { pagesFor } from '../lib/pages.ts';
import type { ChatFile, Message } from '../lib/types.ts';
import { inApp, listen } from '../lib/phone.ts';
import { Button, IconButton, Note, Pending, useDo, useNow } from '../ui/kit.tsx';
import { Rich } from '../ui/rich.tsx';

export function Thread({ focus }: { focus?: boolean }) {
  const chat = useChat(), list = useRef<HTMLDivElement>(null);
  const messages = useMemo(() => [...(chat.data || [])].sort((a, b) => a.created_at - b.created_at).slice(-30), [chat.data]);
  const last = messages.at(-1), mark = last ? `${last.id} ${last.status}` : '';
  // to the newest line, inside the conversation only: the page itself never jumps
  useLayoutEffect(() => { const box = list.current; if (box) box.scrollTop = box.scrollHeight; }, [mark]);
  return (
    <section className="thread" aria-label="Conversation with eDots">
      <div ref={list} className="thread-list" tabIndex={0} role="log" aria-label="Messages">
        {!chat.data ? <Pending query={chat} what="the conversation" /> : !messages.length ? <Hello /> : messages.map((m) => <One key={m.id} m={m} />)}
      </div>
      <Composer open={messages.find(answering)} focus={focus} />
    </section>
  );
}

const Hello = () => (
  <div className="hello"><h3>Ask about your business, or tell eDots what to do</h3>
    <p className="quiet">For example “Which styles were returned the most in November?”, “Run the VMS report”, or “Send me the stock-out list every Monday”.</p></div>
);

function One({ m }: { m: Message }) {
  const open = useOpen(), now = useNow(answering(m) ? 1000 : 60_000), run = useDo();
  const stop = useSend(stopAnswer, 'chat');
  return (
    <article className="msg">
      <p className="msg-you"><span className="sr">You: </span>{m.question}</p>
      {answering(m) ? (
        <div className="msg-work" role="status">
          <span className="thinking" aria-hidden><i /><i /><i /></span>
          <span>{m.status === 'queued' && now - m.created_at < 20_000 ? 'Starting' : 'Working on it'}, {took(now - m.created_at)}{now - m.created_at < 100_000 ? '. An answer usually takes about 2 minutes.' : '.'}</span>
          <span className="acts">{m.run ? <Button look="text" small onClick={() => open({ run: m.run! })}>See the steps</Button> : null}
            <Button look="text" small busy={stop.isPending} onClick={() => run(() => stop.mutateAsync(undefined))}>Stop</Button></span>
        </div>
      ) : (
        <div className="msg-edots"><span className="sr">eDots: </span>
          {m.answer ? <Rich text={m.answer} /> : <p className="quiet">{m.status === 'failed' ? 'No answer came. Ask again.' : 'Done.'}</p>}
          {m.files?.map((f) => <File key={f.id} f={f} />)}
          <time className="faint">{when(m.updated_at, now)}</time>
        </div>
      )}
    </article>
  );
}
function File({ f }: { f: ChatFile }) {
  const href = `/api/agent/chat/files/${f.id}`;
  if (/^image\/(png|jpeg|webp|gif)$/.test(f.mime)) return <a href={href} target="_blank" rel="noreferrer" className="msg-image"><img src={href} alt={f.caption || f.name} loading="lazy" /></a>;
  return <a className="file" href={href} download={f.name}><FileText size={20} aria-hidden /><span><strong>{f.name}</strong><small className="faint">{f.caption ? `${f.caption}, ` : ''}{size(f.size)}</small></span><Download size={18} aria-hidden /></a>;
}

const ICONS = { ask: MessageCircle, run: CirclePlay, page: PanelsTopLeft, change: WandSparkles };
const TELL: Record<Command['kind'], string> = { ask: 'Ask eDots', run: 'Choose the settings, then start', page: 'Page', change: 'Ask for this as a change to eDots itself' };

function Composer({ open: busy, focus }: { open?: Message; focus?: boolean }) {
  const [text, setText] = useState(''), [at, setAt] = useState(0), [closed, setClosed] = useState(false), id = useId(), box = useRef<HTMLTextAreaElement>(null);
  const me = useMe(), session = useSession().data, ws = useWorkspace().data, open = useOpen(), change = useAskForChange(), [, go] = useLocation();
  const ask = useSend(askAgent, 'chat');
  const commands = useMemo(() => commandsFor(text, { workings: ws?.workflows || [], pages: session ? pagesFor(session) : [], mayAsk: can(me, 'agent.chat'), mayRun: can(me, 'workflows.run'), mayChange: can(me, 'agent.manage') }), [text, ws, session, me]);
  const show = commands.length > 1 && !closed, picked = commands[Math.min(at, commands.length - 1)];
  useLayoutEffect(() => { const el = box.current!; el.style.height = 'auto'; if (text && el.scrollHeight) el.style.height = `${Math.min(el.scrollHeight, 180)}px`; }, [text]);
  useEffect(() => { if (focus) box.current?.focus(); }, [focus]);
  const put = (value: string) => { setText(value); setAt(0); setClosed(false); };
  const act = async (c: Command | undefined) => {
    if (!c) return;
    if (c.kind === 'run') { put(''); return open({ working: c.working.action! }); }
    if (c.kind === 'page') { put(''); return go(c.to); }
    if (c.kind === 'change') { put(''); return change(c.label); }
    if (busy || ask.isPending) return;
    const sent = await ask.mutateAsync(c.label.slice(0, 2000)).catch(() => null);
    if (sent) put('');
  };
  const key = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); act(picked); }
    else if (show && e.key === 'ArrowDown') { e.preventDefault(); setAt((at + 1) % commands.length); }
    else if (show && e.key === 'ArrowUp') { e.preventDefault(); setAt((at - 1 + commands.length) % commands.length); }
    else if (show && e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); setClosed(true); }
  };
  return (
    <form className="composer" onSubmit={(e) => { e.preventDefault(); act(picked); }}>
      {show ? (
        <ul className="matches" id={id} role="listbox" aria-label="What this could do">
          {commands.map((c, i) => { const Icon = ICONS[c.kind]; return (
            <li key={`${c.kind}${c.label}`} id={`${id}-${i}`} role="option" aria-selected={c === picked} onPointerDown={(e) => e.preventDefault()} onPointerEnter={() => setAt(i)} onClick={() => act(c)}>
              <Icon size={18} aria-hidden /><span>{c.kind === 'ask' || c.kind === 'change' ? TELL[c.kind] : c.label}</span>{c.kind === 'run' ? <small className="faint">{TELL.run}</small> : null}</li>
          ); })}
        </ul>
      ) : null}
      {ask.error ? <Note tone="bad"><p role="alert">{sentence(ask.error)}</p></Note> : null}
      <div className="composer-box">
        <textarea ref={box} rows={1} maxLength={2000} value={text} placeholder="Ask, or tell eDots what to do" aria-label="Ask, or tell eDots what to do" onChange={(e) => put(e.target.value)} onKeyDown={key}
          role="combobox" aria-expanded={show} aria-controls={id} aria-activedescendant={show ? `${id}-${Math.min(at, commands.length - 1)}` : undefined} />
        <Voice put={(said) => put(said)} />
        <Button type="submit" look="main" className="send" aria-label={busy && picked?.kind === 'ask' ? 'eDots is still answering' : 'Send'} busy={ask.isPending} disabled={!picked || (Boolean(busy) && picked.kind === 'ask')}>{ask.isPending ? null : <ArrowUp size={20} />}</Button>
      </div>
      {busy && picked?.kind === 'ask' ? <p className="faint"><small>eDots answers one question at a time. Wait for it, or stop it.</small></p> : null}
    </form>
  );
}

// Chrome and Safari write down what is said, and in the app the phone does; where that is missing the button is not shown.
interface Listener { lang: string; interimResults: boolean; start: () => void; stop: () => void; onresult: (e: any) => void; onend: () => void; onerror: (e: { error: string }) => void }
function Voice({ put }: { put: (said: string) => void }) {
  const Kind = (window as any).SpeechRecognition || (window as any).webkitSpeechRecognition, now = useRef<Pick<Listener, 'stop'> | null>(null), [on, setOn] = useState(false), [problem, setProblem] = useState('');
  useEffect(() => () => now.current?.stop(), []);
  if (!Kind && !inApp()) return null;
  const start = () => {
    setProblem('');
    if (inApp()) { now.current = { stop: listen(put, (why) => { setOn(false); now.current = null; setProblem(why); }) }; setOn(true); return; }
    const l: Listener = new Kind();
    l.lang = 'en-IN'; l.interimResults = true;
    l.onresult = (e) => put(Array.from(e.results as ArrayLike<ArrayLike<{ transcript: string }>>).map((r) => r[0].transcript).join(' ').trim());
    l.onend = () => { setOn(false); now.current = null; };
    l.onerror = (e) => setProblem(e.error === 'not-allowed' ? 'Allow the microphone for this site to speak.' : e.error === 'no-speech' ? 'Nothing was heard. Try again.' : '');
    now.current = l; l.start(); setOn(true);
  };
  return <><IconButton label={on ? 'Stop listening' : 'Speak'} aria-pressed={on} className={on ? 'listening' : ''} onClick={() => (on ? now.current?.stop() : start())}>{on ? <Square size={18} /> : <Mic size={20} />}</IconButton>{problem ? <span className="sr" role="alert">{problem}</span> : null}</>;
}
