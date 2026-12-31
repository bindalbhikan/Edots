// Changes to eDots itself, from the wish to live: ask in plain words, read what was built, then make it live or take it back.
import { Check, ExternalLink, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useSearchParams } from 'wouter';
import { control } from '../lib/api.ts';
import { can, useChanges, useMe, useSend, useSteps } from '../lib/data.ts';
import { num, plural, took, when } from '../lib/format.ts';
import type { Change, ChangeState, Changes as All } from '../lib/types.ts';
import { Block, Group, PageHead } from '../ui/blocks.tsx';
import { WorkTabs } from './work-tabs.tsx';
import { Button, Note, Pending, State, useDo, useNow, useOver } from '../ui/kit.tsx';
import { Rich } from '../ui/rich.tsx';
import { StepList, stepsOf } from './run.tsx';

const OPEN: ChangeState[] = ['ready', 'going_live', 'undoing', 'building', 'checking', 'failed', 'clash'];
// how far each state is along: asked, built, checked, live
const STAGE: Record<ChangeState, number> = { building: 1, not_done: 1, checking: 2, failed: 2, clash: 2, ready: 3, going_live: 3, live: 4, undoing: 4, undone: 4, dropped: 2 };
const STAGES = ['Asked', 'Built', 'Checked', 'Live'];

export function Changes() {
  const list = useChanges(true), me = useMe(), [params, setParams] = useSearchParams(), may = can(me, 'agent.manage'), now = useNow(15_000);
  const items = list.data?.items || [], open = items.filter((c) => OPEN.includes(c.state)), done = items.filter((c) => !OPEN.includes(c.state)), wanted = params.get('open');
  return (
    <div className="page">
      <PageHead title="Changes" sub="Say what should be different. eDots builds it, tests it and shows it here. Nothing goes live until you say so." />
      <WorkTabs at="/changes" />
      {may ? <AskBox start={params.get('text') || ''} asked={() => setParams(new URLSearchParams(), { replace: true })} /> : null}
      {!list.data ? <Pending query={list} what="the changes" /> : (
        <>
          <Trouble all={list.data} />
          <Group title={open.length ? 'On the way' : 'Nothing is on the way'} end={<Site all={list.data} now={now} />}>
            {open.length ? <ul className="changes">{open.map((c) => <One key={c.key} c={c} now={now} may={may} start={c.key === wanted || c.state === 'ready'} />)}</ul> : null}</Group>
          {done.length ? <Block title="Before" sub="What went live, was taken back or was not done"><ul className="past">{done.map((c) => <One key={c.key} c={c} now={now} may={may} start={c.key === wanted} />)}</ul></Block> : null}
        </>
      )}
    </div>
  );
}

function AskBox({ start, asked }: { start: string; asked: () => void }) {
  const [text, setText] = useState(start), box = useRef<HTMLTextAreaElement>(null), run = useDo(), send = useSend((request: string) => control('change.ask', { request }), 'changes');
  useEffect(() => { if (start) { setText(start); box.current?.focus(); } }, [start]);
  const ready = text.trim().length >= 10;
  return (
    <Block title={<label htmlFor="wish">What should change?</label>}>
    <form className="ask-change" onSubmit={async (e) => {
      e.preventDefault();
      if (ready && await run(() => send.mutateAsync(text.trim()), 'eDots is building it. This usually takes 5 to 20 minutes.')) { setText(''); asked(); }
    }}>
      <textarea ref={box} id="wish" className="input" maxLength={4000} value={text} onChange={(e) => setText(e.target.value)} placeholder="For example: every Monday at 10 AM, send me the return rate of each brand for last week" />
      <div className="acts"><Button type="submit" look="main" busy={send.isPending} disabled={!ready}>Ask for it</Button>
        <small className="faint">The finished code is public on GitHub, your words here are not. Leave out passwords and customer details.</small></div>
    </form>
    </Block>
  );
}

/** Is a change on its way to the live system, and did the last one arrive? */
function Site({ all, now }: { all: All; now: number }) {
  const last = all.deploys[0];
  const word = !last ? '' : last.state === 'running' ? `The live system is being updated, since ${took(now - Date.parse(last.started))}.` : last.state === 'done' ? `The live system was last updated ${when(last.ended || last.started, now).replace(/^Yesterday/, 'yesterday')}.` : '';
  return word ? <p className="site"><State of={last!.state} bare />{word}</p> : null;
}
function Trouble({ all }: { all: All }) {
  const last = all.deploys[0], broken = all.tests?.state === 'failed';
  return (
    <>
      {last && ['failed', 'stopped'].includes(last.state) ? <Note tone="bad"><p>The last update of the live system did not finish, so it may still run the version before. <a href={last.url} target="_blank" rel="noreferrer">See why on GitHub</a></p></Note> : null}
      {broken ? <Note tone="warn"><p>The tests of the live version fail. New changes may fail their checks for that reason. <a href={all.tests!.url} target="_blank" rel="noreferrer">See which on GitHub</a></p></Note> : null}
    </>
  );
}

function One({ c, now, may, start }: { c: Change; now: number; may: boolean; start: boolean }) {
  const [open, setOpen] = useState(start), ref = useRef<HTMLLIElement>(null), [params] = useSearchParams();
  useEffect(() => { if (params.get('open') === c.key) { setOpen(true); ref.current?.scrollIntoView({ block: 'nearest' }); } }, [params, c.key]);
  const pull = c.pull, live = c.run?.state === 'running', by = c.kind === 'fix' ? 'a fix eDots proposes' : c.kind !== 'asked' || !c.by ? '' : c.by === 'Telegram' ? 'asked on Telegram' : `asked by ${c.by}`;
  // the builder's own last word: only what the rest does not say already
  const note = c.note && (c.state === 'not_done' || !pull) ? c.note.replace(/^NOT DONE:\s*/, 'Not done: ').replace(/^DONE:\s*/, '') : '', left = Boolean((c.request && c.request !== c.title) || note || pull?.summary || (live && c.run));
  return (
    <li ref={ref} className="change" data-state={c.state}>
      <button type="button" className="change-head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span><strong>{c.title}</strong><small className="quiet"><State of={c.state} /><span>{live ? `for ${took(now - Date.parse(c.run!.started))}` : when(c.updated, now)}</span>{by ? <span>{by}</span> : null}</small></span>
        <Stages state={c.state} />
      </button>
      {open ? (
        <div className="change-body">
          {left ? <div>
            {c.request && c.request !== c.title ? <blockquote>{c.request}</blockquote> : null}
            {note ? <Note tone={c.state === 'not_done' ? 'warn' : undefined}><p>{note}</p></Note> : null}
            {pull?.summary ? <Rich text={pull.summary} /> : null}
            {live && c.run ? <Building id={c.run.id} now={now} /> : null}</div> : null}
          {pull ? <div>
          {pull?.checks?.list.length ? <ul className="checks" aria-label="Checks">{pull.checks.list.map((k) => <li key={k.name}><State of={k.state}>{CHECKS[k.name.split(/[ (/]/)[0]] || k.name}</State>{k.state === 'failed' && k.url ? <a href={k.url} target="_blank" rel="noreferrer">See why</a> : null}</li>)}</ul> : null}
          {pull ? <p className="faint"><small>{pull.files != null ? `${plural(pull.files, 'file')}, ${num(pull.added)} lines added and ${num(pull.removed)} removed. ` : ''}<a href={`${pull.url}/files`} target="_blank" rel="noreferrer">Read the code<ExternalLink size={13} aria-hidden /></a></small></p> : null}
          {may ? <Acts c={c} /> : null}</div> : left ? null : <p className="quiet">Nothing more is known about it.</p>}
        </div>
      ) : null}
    </li>
  );
}
const CHECKS: Record<string, string> = { pytest: 'Workings', ruff: 'Code style', pyright: 'Code types', 'app-api': 'App and scheduler', dashboard: 'This page' };

function Stages({ state }: { state: ChangeState }) {
  const at = STAGE[state], bad = ['not_done', 'failed', 'clash', 'dropped'].includes(state), busy = ['building', 'checking', 'going_live', 'undoing'].includes(state);
  return (
    <span className="stages" aria-hidden>{STAGES.map((s, i) => {
      const mode = state === 'undone' && i === 3 ? 'off' : i < at ? 'on' : i === at ? (bad ? 'bad' : busy ? 'busy' : 'to') : 'to';
      return <span key={s} data-mode={mode}><i>{mode === 'on' ? <Check size={11} strokeWidth={3.5} /> : mode === 'bad' ? <X size={11} strokeWidth={3.5} /> : null}</i>{s}</span>;
    })}</span>
  );
}
function Building({ id, now }: { id: string; now: number }) {
  const steps = useSteps(id, true);
  return steps.data ? <StepList steps={stepsOf(steps.data)} now={now} /> : <Pending query={steps} what="the steps" />;
}

function Acts({ c }: { c: Change }) {
  const { sure } = useOver(), run = useDo(), pr = c.pull?.number;
  const send = useSend(({ op, args }: { op: string; args: Record<string, unknown> }) => control(op, args), 'changes'), on = (op: string) => send.isPending && send.variables?.op === op;
  const live = async () => {
    if (await sure({ title: 'Make it live?', text: <p>“{c.title}” becomes part of eDots. If something is not right, you can take it back here.</p>, yes: 'Make it live' })) run(() => send.mutateAsync({ op: 'change.live', args: { pr, sha: c.pull!.sha } }), 'Going live. This takes a few minutes.');
  };
  const undo = async () => {
    if (await sure({ title: 'Take it back?', text: <p>eDots goes back to how it worked before “{c.title}”.</p>, yes: 'Take it back', stop: true })) run(() => send.mutateAsync({ op: 'change.undo', args: { pr } }), 'Taking it back. This takes a few minutes.');
  };
  const drop = async () => {
    if (await sure({ title: 'Throw it away?', text: <p>“{c.title}” is not made live and leaves this list. eDots stays as it is.</p>, yes: 'Throw it away', stop: true })) run(() => send.mutateAsync({ op: 'change.drop', args: { pr } }), 'Thrown away.');
  };
  if (!pr) return null;
  const checked = c.state === 'ready', stuck = c.state === 'failed' || c.state === 'clash', unchecked = c.pull?.checks?.state === 'none';
  return (
    <div className="acts">
      {checked ? <Button look="main" busy={on('change.live')} onClick={live}>Make it live</Button> : null}
      {stuck || unchecked ? <Button busy={on('change.check')} onClick={() => run(() => send.mutateAsync({ op: 'change.check', args: { pr } }), 'The checks are running.')}>{unchecked ? 'Run the checks' : 'Run the checks again'}</Button> : null}
      {checked || stuck || unchecked ? <Button look="stop" busy={on('change.drop')} onClick={drop}>Throw it away</Button> : null}
      {c.state === 'live' && !c.undoneBy ? <Button look="stop" busy={on('change.undo')} onClick={undo}>Take it back</Button> : null}
    </div>
  );
}
