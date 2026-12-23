// One run, live: its steps, why it failed, and what can be done about it.
import { ExternalLink, RotateCcw, Square, WandSparkles } from 'lucide-react';
import { heldBy, loginsOf } from '../lib/connect.ts';
import { can, mayConnect, runAgain, stopRun, useMe, useSend, useSteps, useWorkspace } from '../lib/data.ts';
import { clock, took, when } from '../lib/format.ts';
import { plainName } from '../lib/names.ts';
import { useAskForChange, useConnect } from '../lib/open.ts';
import type { Run, Step, Steps } from '../lib/types.ts';
import { Button, Note, Pending, Sheet, State, useDo, useNow, useOver } from '../ui/kit.tsx';

// GitHub's own housekeeping around the working's real steps
const PLUMBING = /^(Set up job|Complete job|Complete runner|Post |Run actions\/|Initialize containers|Stop containers|Checkout|Pre )/i;
export const stepsOf = (steps: Steps | undefined) => (steps?.jobs || []).flatMap((j) => {
  const own = j.steps.filter((s) => !PLUMBING.test(s.name) || s.state === 'failed');
  return own.length ? own : [j as Step];
});

export function StepList({ steps, now }: { steps: Step[]; now: number }) {
  return (
    <ol className="steps">{steps.map((s, i) => {
      const from = s.started && Date.parse(s.started), to = s.ended ? Date.parse(s.ended) : now;
      return <li key={i} data-state={s.state}><State of={s.state} bare /><span>{s.name.replace(/^Run (?=[^ ]+\/|\.)/, '')}</span>
        <time className="faint">{from && s.state !== 'skipped' && s.state !== 'waiting' ? took(to - from) : ''}</time></li>;
    })}</ol>
  );
}

export function RunSheet({ id, close }: { id: string; close: () => void }) {
  const ws = useWorkspace().data, run = ws?.runs.find((r) => r.id === id), over = run ? run.status !== 'running' : undefined;
  const steps = useSteps(id, over !== true), now = useNow(over ? 60_000 : 1000), list = stepsOf(steps.data);
  return (
    <Sheet title={run ? plainName(run.workflow) : 'Run'} close={close} foot={run ? <Acts run={run} close={close} /> : null}
      sub={run ? <State of={run.status}>{said(run, now)}</State> : ws ? 'An older run' : undefined}>
      {run?.why ? <Note tone="bad"><p><strong>{run.why.what || 'It stopped before it was done.'}</strong></p>{run.why.cause ? <p>{run.why.cause}</p> : null}{run.why.affected ? <p className="quiet">{run.why.affected}</p> : null}</Note> : null}
      {run?.status === 'failed' && !run.why ? <Note tone="bad"><p>The reason is not written down yet. It appears here and in Telegram a few minutes after the run.</p></Note> : null}
      {steps.data ? (list.length ? <StepList steps={list} now={now} /> : <p className="quiet">It is waiting for a machine to run on.</p>) : <Pending query={steps} what="the steps" />}
    </Sheet>
  );
}
function said(run: Run, now: number) {
  const start = Date.parse(run.started);
  if (run.status === 'running') return `Running for ${took(now - start)}, since ${clock(start)}`;
  const word = { completed: 'Done', failed: 'Failed', partial: 'Stopped' }[run.status];
  return `${word} ${when(run.ended || run.started, now).replace(/^Yesterday/, 'yesterday')}${run.minutes ? `, took ${run.minutes} min` : ''}`;
}
function Acts({ run, close }: { run: Run; close: () => void }) {
  const me = useMe(), { sure } = useOver(), act = useDo(), stop = useSend(stopRun, 'workspace', 'steps'), again = useSend(runAgain, 'workspace', 'steps'), change = useAskForChange(), connect = useConnect();
  const held = heldBy(run, loginsOf(useWorkspace().data?.connections || []), Date.now()), gone = held?.is === 'ended' && mayConnect(me) ? held.login : null;
  const may = run.controllable && can(me, 'workflows.run'), name = plainName(run.workflow);
  return (
    <>
      {may && run.status === 'running' ? <Button look="stop" icon={<Square size={16} />} busy={stop.isPending} onClick={async () => {
        if (await sure({ title: `Stop ${name}?`, text: 'What it has already done stays done. The rest is not done.', yes: 'Stop it', stop: true })) act(() => stop.mutateAsync(run.id), 'Stopping. This can take a minute.');
      }}>Stop</Button> : null}
      {gone ? <Button look="main" onClick={() => connect(gone.id)}>Connect {gone.name}</Button> : null}
      {may && run.status !== 'running' ? <Button look={run.status === 'failed' && !gone ? 'main' : 'line'} icon={<RotateCcw size={16} />} busy={again.isPending} onClick={async () => {
        if (await sure({ title: `Run ${name} again?`, text: 'It starts now, with the same settings as before.', yes: 'Run again' })) act(() => again.mutateAsync(run.id), `${name} is starting again.`);
      }}>Run again</Button> : null}
      {run.status === 'failed' && !held && can(me, 'agent.manage') ? <Button icon={<WandSparkles size={16} />} onClick={() => {
        close();
        change(`${name} failed on ${when(run.started, 0).split(',')[0]}. ${run.why?.cause ? `${run.why.cause.replace(/\.$/, '')}. ` : ''}Find the cause (run ${run.id}) and fix it, so that it does not fail like this again.`);
      }}>Ask for a fix</Button> : null}
      <a className="btn btn-text" href={run.url} target="_blank" rel="noreferrer">On GitHub<ExternalLink size={16} aria-hidden /></a>
    </>
  );
}
