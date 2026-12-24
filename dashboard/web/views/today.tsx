// The start page: the day at a glance, what needs the owner, what the numbers say, and the conversation beside it.
import { MessageCircle, X } from 'lucide-react';
import { useEffect, useMemo, useRef } from 'react';
import { Link } from 'wouter';
import { DayDots, Dot } from '../charts/day.tsx';
import { dayParts, freshness, greeting, headlines, needs } from '../lib/brief.ts';
import type { Need } from '../lib/brief.ts';
import { patch } from '../lib/api.ts';
import { answering, can, decide, mayConnect, runAgain, useCatalog, useChanges, useChat, useMe, useNumbers, usePhones, useSend, useWorkspace } from '../lib/data.ts';
import { calendar, clock, day, dayStart, longDay, num, percent, share, toTime, took, until, when } from '../lib/format.ts';
import { aboutOf, inputsOf, plainName } from '../lib/names.ts';
import { dockChat, useChatDocked, useConnect, useOpen } from '../lib/open.ts';
import { marksOfDay } from '../lib/schedule.ts';
import type { Mark } from '../lib/schedule.ts';
import type { Approval, Phone, Run, Workspace } from '../lib/types.ts';
import { Block, Facts, Row } from '../ui/blocks.tsx';
import type { Head } from '../ui/blocks.tsx';
import { Button, IconButton, Note, Pending, State, useDo, useNow } from '../ui/kit.tsx';
import { Rich } from '../ui/rich.tsx';
import { Thread } from './thread.tsx';

/** What needs the owner, for the page and for the count in the tab's title. */
export function useNeeds() {
  const ws = useWorkspace().data, me = useMe(), changes = useChanges().data, phones = usePhones().data, now = useNow();
  return useMemo(() => {
    const marks = ws ? marksOfDay(ws, now) : [];
    const list = ws ? needs(ws, can(me, 'agent.manage') ? changes : undefined, marks, now, phones).filter((n) => n.kind !== 'approval' || can(me, 'approvals.read')) : [];
    return { marks, list, now };
  }, [ws, changes, phones, me, now]);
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
            <Block title={list.length ? 'Needs you' : 'Nothing needs you right now'} sub={list.length ? undefined : 'Approvals, failed workings and changes that are ready show up here.'}>
              {list.length ? <ul className="needs">{list.map((n) => <li key={n.key}><One n={n} ws={ws} now={now} /></li>)}</ul> : null}
            </Block>
            <Morning now={now} />
            <Figures now={now} />
            <Row slim><Latest ws={ws} now={now} /><Coming marks={marks} now={now} /></Row>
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
  const open = useOpen(), connect = useConnect(), me = useMe(), mayRun = can(me, 'workflows.run');
  if (n.kind === 'approval') return <Approve a={n.approval} ws={ws} now={now} />;
  if (n.kind === 'phone') return <LetIn phone={n.phone} />;
  if (n.kind === 'change') {
    return <><State of="change" bare /><div><h3>{n.change.title}</h3><p className="quiet">This change to eDots is built and checked. It goes live when you say so.</p></div>
      <div className="acts"><Link href={`/changes?open=${n.change.key}`} className="btn btn-main btn-small">Look at it</Link></div></>;
  }
  if (n.kind === 'failed') {
    const why = n.run.why;
    if (n.login) return <FailedAtLogin n={n} login={n.login} now={now} />;
    return <><State of="failed" bare /><div><h3>{n.title}</h3><p className="quiet">{why?.cause ? `${why.cause.replace(/\.$/, '')}. ` : ''}{why?.affected ? `${why.affected.replace(/\.$/, '')}. ` : ''}<span className="faint">{when(n.run.ended || n.run.started, now)}</span></p></div>
      <div className="acts"><Button small onClick={() => open({ run: n.run.id })}>What happened</Button></div></>;
  }
  if (n.kind === 'missed') {
    return <><State of="missed" bare /><div><h3>{n.title}</h3><p className="quiet">No run was started for it. You can start it now.</p></div>
      <div className="acts">{mayRun ? <Button small onClick={() => open({ working: n.mark.slot!.cmd })}>Start it</Button> : null}</div></>;
  }
  return <><State of={n.ended ? 'failed' : 'asks'} bare /><div><h3>{n.title}</h3><p className="quiet">{n.detail}</p></div>
    <div className="acts">{mayConnect(me) ? <Button look={n.ended ? 'main' : 'line'} small aria-label={`Connect ${n.title.replace(/ is signed out$|^The login of | runs out soon$/g, '')}`} onClick={() => connect(n.id)}>Connect</Button> : null}</div></>;
}

/** A working that stopped at a login someone has signed in to since: it only has to run again. */
function FailedAtLogin({ n, login, now }: { n: Extract<Need, { kind: 'failed' }>; login: { name: string; is: 'tried' | 'works' }; now: number }) {
  const send = useSend(runAgain, 'workspace', 'steps'), run = useDo(), open = useOpen(), me = useMe(), name = plainName(n.run.workflow);
  return <><State of="failed" bare /><div><h3>{n.title}</h3><p className="quiet">{login.name} was signed out. {login.is === 'tried' ? 'eDots is trying the new login now. ' : 'That login works again, so it can run now. '}<span className="faint">{when(n.run.ended || n.run.started, now)}</span></p></div>
    <div className="acts">{login.is === 'works' && n.run.controllable && can(me, 'workflows.run') ? <Button look="main" small busy={send.isPending} onClick={() => run(() => send.mutateAsync(n.run.id), `${name} is starting again.`)}>Run again</Button> : null}
      <Button small onClick={() => open({ run: n.run.id })}>What happened</Button></div></>;
}

/** A phone that sent its first SMS: until someone lets it in, nothing it sends is used. */
function LetIn({ phone }: { phone: Phone }) {
  const send = useSend(() => patch(`/api/admin/phones/${phone.id}`, { blocked: false, revision: phone.revision }), 'phones', 'audit'), run = useDo();
  return <><State of="asks" bare /><div><h3>{phone.name} wants to pass on its SMS</h3><p className="quiet">{[phone.model, phone.code].filter(Boolean).join(', ') || 'A phone with the eDots app'}. Let it in only if you know this phone.</p></div>
    <div className="acts"><Button look="main" small busy={send.isPending} onClick={() => run(() => send.mutateAsync(undefined), `${phone.name} is let in.`)}>Let in</Button><Link href="/settings/phones" className="btn btn-line btn-small">Look at it</Link></div></>;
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

/** What the 10 AM brief said, the whole day: the same words and figures as its Telegram message. */
function Morning({ now }: { now: number }) {
  const b = useNumbers().data?.brief, at = toTime(b?.published_at);
  if (!b || at === null || dayStart(at) !== dayStart(now)) return null;
  const add = (of: 'sold' | 'before' | 'cancelled') => b.rows.reduce((a, r) => a + r[of], 0), sold = add('sold'), before = add('before'), change = share(sold - before, before);
  const facts = [
    { label: `Sold on ${day(b.date)}`, value: num(sold), trend: before && sold !== before ? (sold < before ? 'down' as const : 'up' as const) : undefined, note: `${num(before)} on ${day(b.against)}${before ? `, ${percent(Math.abs(change ?? 0))} ${sold < before ? 'less' : 'more'} now` : ''}`, to: '/numbers/sale' },
    { label: 'Cancelled', value: num(add('cancelled')), note: sold ? `${percent(share(add('cancelled'), sold))} of what was sold` : undefined },
    { label: 'Due today, not ready to ship', value: b.due ? num(b.due.orders) : '—', note: b.due ? `${num(b.due.over)} already past their time` : 'Could not be read' },
    { label: 'Failed since last evening', value: b.failed ? num(b.failed.length) : '—', note: b.failed ? b.failed.join(', ') || 'Everything worked' : 'Could not be read' },
  ];
  return (
    <Block title="Morning brief" end={<p className="fresh">As it was at {clock(at)}</p>}>
      <Facts label="The morning brief in short" of={facts} />
      {b.drops.length ? <ul className="brief-drops">{b.drops.map((d) => <li key={d}>{d}</li>)}</ul> : null}
      {b.take ? <Rich text={b.take} /> : null}
      {b.notes.length ? <p className="quiet"><small>{b.notes.join('. ')}.</small></p> : null}
    </Block>
  );
}

function Figures({ now }: { now: number }) {
  const numbers = useNumbers(), list = numbers.data ? headlines(numbers.data) : [], fresh = numbers.data ? freshness(latest(numbers.data), now) : null;
  if (numbers.fetchStatus === 'idle' && numbers.isPending) return null;
  return (
    <Block title="The numbers" sub="Each working brings its own after its run" end={fresh ? <p className="fresh">{fresh.text}</p> : undefined}>
      {!numbers.data ? <Pending query={numbers} what="the numbers" /> : list.length ? <Facts across={3} label="The numbers in short" of={list.map(({ topic, ...h }) => ({ ...h, to: `/numbers/${topic}` }))} /> : <p className="quiet">No numbers yet. They appear after the first runs.</p>}
    </Block>
  );
}
const latest = (n: object) => Object.values(n).map((v) => (v as { published_at?: string } | null)?.published_at).filter((x): x is string => Boolean(x)).sort().at(-1);

/** What is running, and what ran just before: never an empty block. */
function Latest({ ws, now }: { ws: Workspace; now: number } & Partial<Head>) {
  const open = useOpen(), running = ws.runs.filter((r) => r.status === 'running'), list = [...running, ...ws.runs.filter((r) => r.status !== 'running').slice(0, Math.max(0, 5 - running.length))];
  const said = (r: Run) => (r.status === 'running' ? `${took(now - Date.parse(r.started))} so far${usual(ws.runs, r)}` : `${{ completed: 'Done', failed: 'Failed', partial: 'Stopped' }[r.status]} ${when(r.ended || r.started, now).replace(/^Yesterday/, 'yesterday')}`);
  return (
    <Block title={running.length ? 'Working now' : 'Last runs'} end={<Link href="/workings">All workings</Link>}>
      {list.length ? <ul className="lines">{list.map((r) => (
        <li key={r.id}><button type="button" className="row-link" onClick={() => open({ run: r.id })}><State of={r.status} bare /><span><strong>{plainName(r.workflow)}</strong><small className="quiet">{said(r)}</small></span></button></li>
      ))}</ul> : <p className="quiet">Nothing has run yet.</p>}
    </Block>
  );
}
/** ", usually 4 min": the middle of its finished runs in the list. */
function usual(runs: Run[], of: Run) {
  const minutes = runs.filter((r) => r.workflow === of.workflow && r.status === 'completed' && r.minutes).map((r) => r.minutes!).sort((a, b) => a - b);
  return minutes.length ? `, usually ${minutes[Math.floor(minutes.length / 2)]} min` : '';
}
function Coming({ marks, now }: { marks: Mark[]; now: number } & Partial<Head>) {
  const open = useOpen(), next = marks.filter((m) => m.state === 'next');
  return (
    <Block title="Coming up" end={<Link href="/schedule">Whole schedule</Link>}>
      {next.length ? <ul className="lines">{next.slice(0, 5).map((m) => (
        <li key={m.key}><button type="button" className="row-link" onClick={() => open({ working: m.slot!.cmd })}><time>{clock(m.at)}</time><span><strong>{plainName(m.name)}</strong><small className="quiet">{until(m.at, now)}</small></span></button></li>
      ))}</ul> : <p className="quiet">Nothing more is planned today.</p>}
    </Block>
  );
}
