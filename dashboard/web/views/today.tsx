// The start page: the day at a glance, what needs the owner, what the numbers say, and the conversation beside it.
import { MessageCircle, X } from 'lucide-react';
import { useEffect, useMemo, useRef } from 'react';
import { Link } from 'wouter';
import { DayDots, Dot } from '../charts/day.tsx';
import { dayParts, greeting, headlines, needs, partly, saleTotal } from '../lib/brief.ts';
import type { Need } from '../lib/brief.ts';
import { patch } from '../lib/api.ts';
import { answering, can, decide, mayConnect, runAgain, useCatalog, useChanges, useChat, useMe, useNumbers, usePhones, useSend, useWorkspace } from '../lib/data.ts';
import { calendar, day, longDay, num, until, when } from '../lib/format.ts';
import { aboutOf, inputsOf, plainName } from '../lib/names.ts';
import { dockChat, useChatDocked, useConnect, useOpen } from '../lib/open.ts';
import { PORTALS } from '../lib/pages.ts';
import { UNDER, numbersOf } from '../lib/portals.ts';
import type { PortalId } from '../lib/portals.ts';
import { marksOfDay } from '../lib/schedule.ts';
import type { Mark } from '../lib/schedule.ts';
import type { Approval, Numbers, Phone, Workspace } from '../lib/types.ts';
import { Block, Table, Tile, useMore } from '../ui/blocks.tsx';
import { Button, IconButton, Note, Pending, State, useDo, useNow } from '../ui/kit.tsx';
import { DayInNumbers } from './day.tsx';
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
  const [shown, more] = useMore(list, 4), show = (m: Mark) => (m.run ? open({ run: m.run.id }) : open({ working: m.slot!.cmd }));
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
              {list.length ? <ul className="needs">{shown.map((n) => <li key={n.key}><One n={n} ws={ws} now={now} /></li>)}</ul> : null}{more}
            </Block>
            <DayInNumbers now={now} marks={marks} />
            <Portals />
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

/** One line for each portal, and all of them together. The rest of a portal's figures are on its own page. */
function Portals() {
  const numbers = useNumbers(), n = numbers.data;
  const each = useMemo(() => (n ? PORTALS.filter((a) => !UNDER[a.portal!]).map((a) => ({ a, n: numbersOf(n, a.portal!) })).filter((p) => headlines(p.n, p.a.portal).length) : []), [n]);
  if (numbers.fetchStatus === 'idle' && numbers.isPending) return null;
  if (!n) return <Pending query={numbers} what="the numbers" />;
  const last = n.sale?.days.findLast((d) => saleTotal(d) > 0)?.date, of = (x: Numbers, id?: PortalId) => {
    const d = x.sale?.days.find((y) => y.date === last), known = d && Object.values(d.gross).some((v) => v != null), figure = (key: string) => headlines(x, id).find((h) => h.key === key)?.value ?? '—';
    return <><td className="n">{known ? `${num(saleTotal(d))}${partly(d) ? '*' : ''}` : '—'}</td><td className="n">{figure('stuck')}</td><td className="n">{figure('owed')}</td></>;
  };
  return (
    <Block title="Portals" sub={each.length ? 'Units sold, orders stuck on their way, and money to claim' : undefined}>
      {each.length ? <Table label="Portals"><thead><tr><th>Portal</th><th className="n">{last ? `Sold on ${day(last)}` : 'Sold'}</th><th className="n">Stuck</th><th className="n">To claim</th></tr></thead>
        <tbody>{each.map(({ a, n: own }) => <tr key={a.id}><td><Link href={`/${a.id}`} className="portal-link"><Tile of={a.portal!} />{a.label}</Link></td>{of(own, a.portal)}</tr>)}
          <tr className="sum"><td>Total</td>{of(n)}</tr></tbody></Table> : <p className="quiet">No numbers yet. They appear after the first runs.</p>}
    </Block>
  );
}
