// When each working starts by itself: pause it, resume it, or move it to another of the available times.
import { Fragment, useState } from 'react';
import { control } from '../lib/api.ts';
import { can, useCatalog, useMe, useSend, useWorkspace } from '../lib/data.ts';
import { until } from '../lib/format.ts';
import { plainName } from '../lib/names.ts';
import { useOpen } from '../lib/open.ts';
import { daysOf, nextStart } from '../lib/schedule.ts';
import type { Slot } from '../lib/types.ts';
import { Block, PageHead, Row, Table } from '../ui/blocks.tsx';
import { Button, Field, Pending, Picks, SearchBox, Sheet, Switch, useDo, useNow, useOver } from '../ui/kit.tsx';
import { WorkTabs } from './work-tabs.tsx';
import { timeOf } from './workings.tsx';

/** "30 4 * * *" (UTC) as 10:00, India time. */
export const istOf = (cron: string) => { const [m, h] = cron.split(' ').map(Number), t = (h * 60 + m + 330) % 1440; return `${String(Math.floor(t / 60)).padStart(2, '0')}:${String(t % 60).padStart(2, '0')}`; };
interface Edit { id: string; enabled: boolean; cron?: string; revision: number }
const save = (e: Edit) => control('schedule.set', { ...e });
const HALVES = [{ title: 'Until noon', has: (s: Slot) => s.clock < '12:00' }, { title: 'From noon', has: (s: Slot) => s.clock >= '12:00' }];

export function Schedule() {
  const live = useWorkspace(), ws = live.data, me = useMe(), now = useNow(), open = useOpen(), { sure } = useOver(), run = useDo(), [moving, setMoving] = useState<Slot | null>(null), [search, setSearch] = useState(''), [which, setWhich] = useState<'all' | 'paused'>('all');
  const [spread, setSpread] = useState<string[]>([]);
  const send = useSend(save, 'workspace', 'catalog');
  const about = 'When workings start by themselves, India time.';
  if (!ws) return <div className="page"><PageHead title="Schedule" sub={about} /><Pending query={live} what="the schedule" /></div>;
  const may = can(me, 'agent.manage'), names = new Map(ws.workflows.map((w) => [w.file, plainName(w.name)]));
  const nameOf = (s: Slot) => s.label || names.get(s.workflow) || s.name, words = search.trim().toLowerCase(), paused = ws.schedule.filter((s) => !s.enabled).length;
  const shown = ws.schedule.filter((s) => (which === 'all' || !s.enabled) && (!words || `${nameOf(s)} ${timeOf(s.clock)}`.toLowerCase().includes(words)));
  const halves = HALVES.map((h) => ({ ...h, slots: shown.filter(h.has) })).filter((h) => h.slots.length);
  const toggle = async (s: Slot, on: boolean) => {
    if (!on && !await sure({ title: `Pause ${nameOf(s)} at ${timeOf(s.clock)}?`, text: 'It does not start by itself at this time until you switch it on again. You can still start it yourself.', yes: 'Pause it' })) return;
    run(() => send.mutateAsync({ id: s.id, enabled: on, cron: s.cron, revision: s.revision }), on ? `${nameOf(s)} starts at ${timeOf(s.clock)} again.` : `${nameOf(s)} is paused.`);
  };
  return (
    <div className="page">
      <PageHead title="Schedule" sub={about}><div className="filters"><Picks label="Which" of={[{ value: 'all', label: 'All' }, { value: 'paused', label: `Paused (${paused})` }]} picked={which} pick={setWhich} />
        <SearchBox label="Find a working or a time" value={search} onChange={(e) => setSearch(e.target.value)} /></div></PageHead>
      <WorkTabs at="/schedule" />
      <Row>{halves.map((h) => (
        <Block key={h.title} title={h.title} sub={`${h.slots.length} ${h.slots.length === 1 ? 'start' : 'starts'}`}>
          <Table className="clock" label={h.title}><thead><tr><th>Time</th><th>Working</th>{may ? <th className="do"><span className="sr">Move it</span></th> : null}<th className="do"><span className="sr">On or paused</span></th></tr></thead>
            {[...new Set(h.slots.map((s) => s.clock))].sort().map((t) => {
              // one working on many days of the month at one time (colour grouping: ten): the next one, and the others on asking
              const all = h.slots.filter((s) => s.clock === t), kin = (s: Slot) => all.filter((o) => o.cmd === s.cmd && o.label === s.label && o.day && s.day && o.enabled === s.enabled);
              const first = (of: Slot[]) => of.reduce((a, b) => ((nextStart(b, now) ?? Infinity) < (nextStart(a, now) ?? Infinity) ? b : a));
              const folded = (s: Slot) => !words && kin(s).length > 3 && !spread.includes(`${t} ${s.cmd} ${s.label}`), same = all.filter((s) => !folded(s) || first(kin(s)) === s);
              return <tbody key={t}>{same.map((s, i) => {
                const next = nextStart(s, now);
                return (
                  <tr key={s.id} data-off={s.enabled ? undefined : ''}>
                    {i ? null : <th scope="rowgroup" rowSpan={same.length}><h3>{timeOf(t)}</h3></th>}
                    <td><button type="button" className="as-link" onClick={() => open({ working: s.cmd })}>{nameOf(s)}</button>
                      <small className="faint">{daysOf(s)}{s.enabled && next && !s.ifFailedToday && next - now > 86_400_000 ? `, next ${until(next, now)}` : ''}</small>
                      {folded(s) ? <Button look="text" small onClick={() => setSpread([...spread, `${t} ${s.cmd} ${s.label}`])}>{`Show the ${kin(s).length - 1} other days`}</Button> : null}</td>
                    {may ? <Fragment><td className="do"><Button look="text" small aria-label={`Move ${nameOf(s)}, now at ${timeOf(s.clock)}`} onClick={() => setMoving(s)}>Move</Button></td>
                      <td className="do"><Switch hideLabel label={`${nameOf(s)} at ${timeOf(s.clock)}`} on={s.enabled} disabled={send.isPending && send.variables?.id === s.id} set={(on) => toggle(s, on)} /></td></Fragment> : <td className="do">{s.enabled ? null : <span className="tag">Paused</span>}</td>}
                  </tr>
                );
              })}</tbody>;
            })}</Table>
        </Block>
      ))}</Row>
      {halves.length ? null : <Block title={words ? `Nothing matches “${search}”` : 'Nothing is paused'} />}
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
