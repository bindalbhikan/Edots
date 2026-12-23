// The start page: the day at a glance, what needs the owner, what the numbers say, and the conversation beside it.
import { ArrowDown, ArrowUp, MessageCircle, X } from 'lucide-react';
import { useEffect, useMemo, useRef } from 'react';
import { Link } from 'wouter';
import { DayDots, Dot } from '../charts/day.tsx';
import { dayParts, freshness, greeting, headlines, needs } from '../lib/brief.ts';
import type { Headline, Need } from '../lib/brief.ts';
import { answering, can, decide, useCatalog, useChanges, useChat, useMe, useNumbers, useSend, useWorkspace } from '../lib/data.ts';
import { calendar, clock, longDay, took, until, when } from '../lib/format.ts';
import { aboutOf, inputsOf, plainName } from '../lib/names.ts';
import { dockChat, useChatDocked, useOpen } from '../lib/open.ts';
import { marksOfDay } from '../lib/schedule.ts';
import type { Mark } from '../lib/schedule.ts';
import type { Approval, Run, Workspace } from '../lib/types.ts';
import { Button, IconButton, Note, Pending, State, useDo, useNow } from '../ui/kit.tsx';
import { Thread } from './thread.tsx';

/** What needs the owner, for the page and for the count in the tab's title. */
export function useNeeds() {
  const ws = useWorkspace().data, me = useMe(), changes = useChanges().data, now = useNow();
  return useMemo(() => {
    const marks = ws ? marksOfDay(ws, now) : [];
    const list = ws ? needs(ws, can(me, 'agent.manage') ? changes : undefined, marks, now).filter((n) => n.kind !== 'approval' || can(me, 'approvals.read')) : [];
    return { marks, list, now };
  }, [ws, changes, me, now]);
}

export function Today() {
  const live = useWorkspace(), ws = live.data, me = useMe()!, { marks, list, now } = useNeeds(), open = useOpen();
  const chat = can(me, 'agent.chat'), last = useChat().data?.reduce((a, b) => (b.created_at > a.created_at ? b : a), { created_at: 0 } as NonNullable<ReturnType<typeof useChat>['data']>[number]);
  const docked = useChatDocked() && chat, reopened = useRef(false);
  useEffect(() => { if (!docked) reopened.current = true; }, [docked]);
  const show = (m: Mark) => (m.run ? open({ run: m.run.id }) : open({ working: m.slot!.cmd }));
  return (
    <div className={docked ? 'today with-thread' : 'today'}>
      <div className="page">
        <section className="hero" aria-labelledby="hello">
          <h1 id="hello">{greeting(calendar(now).hour)}, {me.name.split(' ')[0]}</h1>
          {ws ? <><p className="hero-say">{dayParts(marks).map((p, i) => (p.state ? <span key={i} className="count"><Dot state={p.state} />{p.text}</span> : p.text))}</p>
            <DayDots marks={marks} midnight={ws.today} now={now} open={show} /></>
            : <p className="hero-say">{live.error ? longDay(now) : `${longDay(now)}. Looking at today's runs.`}</p>}
        </section>
        {!ws ? <Pending query={live} what="today" /> : (
          <>
            {ws.github && ws.github !== 'ok' ? <Note tone="warn"><p>GitHub, where the workings run, did not answer completely. Runs may be missing here for a moment.</p></Note> : null}
            <section aria-labelledby="needs">
              <h2 id="needs">{list.length ? `Needs you` : 'Nothing needs you right now'}</h2>
              {list.length ? <ul className="needs">{list.map((n) => <li key={n.key}><One n={n} ws={ws} now={now} /></li>)}</ul> : <p className="quiet">Approvals, failed workings and changes that are ready show up here.</p>}
            </section>
            <Figures now={now} />
            <div className="pair"><Working ws={ws} now={now} /><Coming marks={marks} now={now} /></div>
          </>
        )}
      </div>
      {docked ? <aside className="docked"><header><h2>eDots</h2><IconButton label="Close the chat" onClick={() => dockChat(false)}><X size={20} /></IconButton></header><Thread focus={reopened.current} /></aside> : null}
      {chat ? (
        <button type="button" className="ask-bar" onClick={() => open({ ask: '1' })}><MessageCircle size={20} aria-hidden />
          <span>{last?.id && answering(last) ? `Working on: ${last.question}` : 'Ask, or tell eDots what to do'}</span></button>
      ) : null}
    </div>
  );
}

function One({ n, ws, now }: { n: Need; ws: Workspace; now: number }) {
  const open = useOpen(), me = useMe(), mayRun = can(me, 'workflows.run');
  if (n.kind === 'approval') return <Approve a={n.approval} ws={ws} now={now} />;
  if (n.kind === 'change') {
    return <><State of="change" bare /><div><h3>{n.change.title}</h3><p className="quiet">This change to eDots is built and checked. It goes live when you say so.</p></div>
      <div className="acts"><Link href={`/changes?open=${n.change.key}`} className="btn btn-main btn-small">Look at it</Link></div></>;
  }
  if (n.kind === 'failed') {
    const why = n.run.why;
    return <><State of="failed" bare /><div><h3>{n.title}</h3><p className="quiet">{why?.cause ? `${why.cause.replace(/\.$/, '')}. ` : ''}{why?.affected ? `${why.affected.replace(/\.$/, '')}. ` : ''}<span className="faint">{when(n.run.ended || n.run.started, now)}</span></p></div>
      <div className="acts"><Button small onClick={() => open({ run: n.run.id })}>What happened</Button></div></>;
  }
  if (n.kind === 'missed') {
    return <><State of="missed" bare /><div><h3>{n.title}</h3><p className="quiet">No run was started for it. You can start it now.</p></div>
      <div className="acts">{mayRun ? <Button small onClick={() => open({ working: n.mark.slot!.cmd })}>Start it</Button> : null}</div></>;
  }
  return <><State of="failed" bare /><div><h3>{n.title}</h3><p className="quiet">{n.detail}</p></div></>;
}

function Approve({ a, ws, now }: { a: Approval; ws: Workspace; now: number }) {
  const send = useSend(decide, 'workspace'), run = useDo(), me = useMe(), catalog = useCatalog().data;
  const working = ws.workflows.find((w) => w.action === a.action || w.file === a.workflow), name = working ? plainName(working.name) : a.action, inputs = inputsOf(a.inputs);
  const answer = (approve: boolean) => run(() => send.mutateAsync({ id: a.id, approve }), approve ? `Approved. ${name} is starting.` : `Rejected. ${name} does not run.`);
  return (
    <><State of="asks" bare />
      <div><h3>{name} asks to start</h3>
        <p>{a.summary || aboutOf(catalog?.actions[a.action])}</p>
        <p className="faint"><small>{inputs ? `${inputs}. ` : ''}{a.at ? `Asked ${when(a.at, now).replace(/^(Yesterday)/, (s) => s.toLowerCase())}. ` : ''}Runs out {until(a.expires, now)}.</small></p></div>
      {can(me, 'approvals.decide') ? (
        <div className="acts"><Button look="main" small busy={send.isPending && send.variables?.approve} disabled={send.isPending} onClick={() => answer(true)}>Approve</Button>
          <Button small busy={send.isPending && !send.variables?.approve} disabled={send.isPending} onClick={() => answer(false)}>Reject</Button></div>
      ) : null}</>
  );
}

function Figures({ now }: { now: number }) {
  const numbers = useNumbers(), list = numbers.data ? headlines(numbers.data, now) : [];
  if (numbers.fetchStatus === 'idle' && numbers.isPending) return null;
  return (
    <section aria-labelledby="figures"><h2 id="figures">The numbers</h2>
      {!numbers.data ? <Pending query={numbers} what="the numbers" /> : list.length ? <ul className="figures">{list.map((h) => <li key={h.key}><Figure h={h} /></li>)}</ul> : <p className="quiet">No numbers yet. They appear after the first runs.</p>}
      {numbers.data?.sale?.published_at ? <p className="faint"><small>{freshness(latest(numbers.data), now)?.text}. Each working brings its own numbers after its run.</small></p> : null}
    </section>
  );
}
const latest = (n: object) => Object.values(n).map((v) => (v as { published_at?: string } | null)?.published_at).filter((x): x is string => Boolean(x)).sort().at(-1);
const Figure = ({ h }: { h: Headline }) => (
  <Link href={`/numbers/${h.topic}`}><span className="quiet">{h.label}</span>
    <strong>{h.value}{h.trend ? <span className={h.trend === 'down' ? 'bad' : 'good'}>{h.trend === 'down' ? <ArrowDown size={22} aria-label="Down" /> : <ArrowUp size={22} aria-label="Up" />}</span> : null}</strong>
    <small className="quiet">{h.note}</small></Link>
);

function Working({ ws, now }: { ws: Workspace; now: number }) {
  const open = useOpen(), running = ws.runs.filter((r) => r.status === 'running');
  return (
    <section aria-labelledby="working"><h2 id="working">Working now</h2>
      {running.length ? <ul className="rows">{running.map((r) => (
        <li key={r.id}><button type="button" className="row-link" onClick={() => open({ run: r.id })}><State of="running" bare /><span><strong>{plainName(r.workflow)}</strong><small className="quiet">{took(now - Date.parse(r.started))} so far{usual(ws.runs, r)}</small></span></button></li>
      ))}</ul> : <p className="quiet">Nothing is running.</p>}
    </section>
  );
}
/** ", usually 4 min": the middle of its finished runs in the list. */
function usual(runs: Run[], of: Run) {
  const minutes = runs.filter((r) => r.workflow === of.workflow && r.status === 'completed' && r.minutes).map((r) => r.minutes!).sort((a, b) => a - b);
  return minutes.length ? `, usually ${minutes[Math.floor(minutes.length / 2)]} min` : '';
}
function Coming({ marks, now }: { marks: Mark[]; now: number }) {
  const open = useOpen(), next = marks.filter((m) => m.state === 'next');
  return (
    <section aria-labelledby="coming"><div className="head"><h2 id="coming">Coming up</h2><Link href="/schedule">Whole schedule</Link></div>
      {next.length ? <ul className="rows">{next.slice(0, 4).map((m) => (
        <li key={m.key}><button type="button" className="row-link" onClick={() => open({ working: m.slot!.cmd })}><time>{clock(m.at)}</time><span><strong>{plainName(m.name)}</strong><small className="quiet">{until(m.at, now)}</small></span></button></li>
      ))}</ul> : <p className="quiet">Nothing more is planned today.</p>}
    </section>
  );
}
