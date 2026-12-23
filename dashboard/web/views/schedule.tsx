// When each working starts by itself: pause it, resume it, or move it to another of the available times.
import { useState } from 'react';
import { control } from '../lib/api.ts';
import { can, useCatalog, useMe, useSend, useWorkspace } from '../lib/data.ts';
import { until } from '../lib/format.ts';
import { plainName } from '../lib/names.ts';
import { useOpen } from '../lib/open.ts';
import { daysOf, nextStart } from '../lib/schedule.ts';
import type { Slot } from '../lib/types.ts';
import { Button, Field, Pending, Sheet, Switch, useDo, useNow, useOver } from '../ui/kit.tsx';
import { timeOf } from './workings.tsx';

/** "30 4 * * *" (UTC) as 10:00, India time. */
export const istOf = (cron: string) => { const [m, h] = cron.split(' ').map(Number), t = (h * 60 + m + 330) % 1440; return `${String(Math.floor(t / 60)).padStart(2, '0')}:${String(t % 60).padStart(2, '0')}`; };
interface Edit { id: string; enabled: boolean; cron?: string; revision: number }
const save = (e: Edit) => control('schedule.set', { ...e });

export function Schedule() {
  const live = useWorkspace(), ws = live.data, me = useMe(), now = useNow(), open = useOpen(), { sure } = useOver(), run = useDo(), [moving, setMoving] = useState<Slot | null>(null);
  const send = useSend(save, 'workspace', 'catalog');
  if (!ws) return <div className="page"><h1>Schedule</h1><Pending query={live} what="the schedule" /></div>;
  const may = can(me, 'agent.manage'), names = new Map(ws.workflows.map((w) => [w.file, plainName(w.name)]));
  const times = [...new Set(ws.schedule.map((s) => s.clock))].sort(), paused = ws.schedule.filter((s) => !s.enabled).length;
  const nameOf = (s: Slot) => s.label || names.get(s.workflow) || s.name;
  const toggle = async (s: Slot, on: boolean) => {
    if (!on && !await sure({ title: `Pause ${nameOf(s)} at ${timeOf(s.clock)}?`, text: 'It does not start by itself at this time until you switch it on again. You can still start it yourself.', yes: 'Pause it' })) return;
    run(() => send.mutateAsync({ id: s.id, enabled: on, cron: s.cron, revision: s.revision }), on ? `${nameOf(s)} starts at ${timeOf(s.clock)} again.` : `${nameOf(s)} is paused.`);
  };
  return (
    <div className="page">
      <header className="page-head"><div><h1>Schedule</h1><p className="quiet">When workings start by themselves, India time.{paused ? ` ${paused} ${paused === 1 ? 'is' : 'are'} paused.` : ''}</p></div></header>
      <ol className="clock">{times.map((t) => (
        <li key={t}><h2>{timeOf(t)}</h2><ul className="rows">{ws.schedule.filter((s) => s.clock === t).map((s) => {
          const next = nextStart(s, now);
          return (
            <li key={s.id} className="slot" data-off={s.enabled ? undefined : ''}>
              <div><button type="button" className="as-link" onClick={() => open({ working: s.cmd })}>{nameOf(s)}</button>
                <small className="faint">{daysOf(s)}{s.enabled && next && !s.ifFailedToday && next - now > 86_400_000 ? `, next ${until(next, now)}` : ''}</small></div>
              {may ? <><Button look="text" small aria-label={`Move ${nameOf(s)}, now at ${timeOf(s.clock)}`} onClick={() => setMoving(s)}>Move</Button>
                <Switch hideLabel label={`${nameOf(s)} at ${timeOf(s.clock)}`} on={s.enabled} disabled={send.isPending && send.variables?.id === s.id} set={(on) => toggle(s, on)} /></> : s.enabled ? null : <span className="tag">Paused</span>}
            </li>
          );
        })}</ul></li>
      ))}</ol>
      {moving ? <Move slot={moving} name={nameOf(moving)} close={() => setMoving(null)} send={(cron) => run(() => send.mutateAsync({ id: moving.id, enabled: true, cron, revision: moving.revision }), `${nameOf(moving)} now starts at ${timeOf(istOf(cron))}.`)} busy={send.isPending} /> : null}
    </div>
  );
}

function Move({ slot, name, close, send, busy }: { slot: Slot; name: string; close: () => void; send: (cron: string) => Promise<unknown>; busy: boolean }) {
  const times = useCatalog(), [cron, setCron] = useState(slot.cron), options = [...(times.data?.times || [])].sort((a, b) => istOf(a).localeCompare(istOf(b)));
  return (
    <Sheet title={`Move ${name}`} sub={`${daysOf(slot)}, now at ${timeOf(slot.clock)}`} close={close}
      foot={<Button look="main" busy={busy} disabled={cron === slot.cron} onClick={async () => { if (await send(cron) !== undefined) close(); }}>Move it</Button>}>
      {times.data ? <Field label="New time" hint="These are the times the scheduler wakes up at. Ask for a change if you need another one."><select className="input" value={cron} onChange={(e) => setCron(e.target.value)}>
        {options.map((c) => <option key={c} value={c}>{timeOf(istOf(c))}</option>)}</select></Field> : <Pending query={times} what="the times" />}
    </Sheet>
  );
}
