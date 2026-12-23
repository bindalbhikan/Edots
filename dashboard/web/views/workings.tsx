// Every working: what it does, how its last run went, and a form to start it.
import { Play } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Link } from 'wouter';
import { can, startWorking, useCatalog, useMe, useSend, useWorkspace } from '../lib/data.ts';
import { score } from '../lib/commands.ts';
import { grouped, list, until, when } from '../lib/format.ts';
import { GROUPS, aboutOf, askFor, findWorking, groupOf, groupTitle, plainName } from '../lib/names.ts';
import { Block, PageHead, Table } from '../ui/blocks.tsx';
import { useOpen } from '../lib/open.ts';
import { daysOf, nextStart } from '../lib/schedule.ts';
import type { Field as Input, Working } from '../lib/types.ts';
import { Button, Field, Note, Pending, SearchBox, Sheet, State, Switch, useDo, useNow } from '../ui/kit.tsx';

export function Workings() {
  const live = useWorkspace(), ws = live.data, catalog = useCatalog().data, open = useOpen(), me = useMe(), now = useNow(), [search, setSearch] = useState('');
  const groups = useMemo(() => {
    const list = (ws?.workflows || []).filter((w) => !search.trim() || score(search, `${w.name} ${w.action || ''} ${catalog?.actions[w.action || '']?.about || ''}`) > 0);
    const names = [...new Set([...GROUPS, ...list.map((w) => groupOf(w.name))])];
    return names.map((name) => ({ name, list: list.filter((w) => groupOf(w.name) === name).sort((a, b) => a.name.localeCompare(b.name)) })).filter((g) => g.list.length);
  }, [ws, catalog, search]);
  const about = 'Everything eDots does by itself or when you start it.';
  if (!ws) return <div className="page"><PageHead title="Workings" sub={about} /><Pending query={live} what="the workings" /></div>;
  const mayRun = can(me, 'workflows.run'), said = (at: string | number | null) => when(at, now).replace(/^(Yesterday|Tomorrow)/, (d) => d.toLowerCase());
  const next = (w: Working) => { const at = Math.min(...ws.schedule.filter((s) => s.workflow === w.file).map((s) => nextStart(s, now) ?? Infinity)); return Number.isFinite(at) ? when(at, now) : null; };
  const row = (w: Working) => (
    <tr key={w.id}>
      <td><h3>{plainName(w.name, true)}</h3></td>
      <td className="quiet">{aboutOf(catalog?.actions[w.action || ''])}</td>
      <td><State of={w.status}>{w.status === 'running' ? 'Running now' : w.status === 'none' ? 'Not run yet' : `${{ completed: 'Done', failed: 'Failed', partial: 'Stopped' }[w.status]} ${said(w.updated)}`}</State></td>
      <td>{next(w) ?? <span className="faint">When you start it</span>}</td>
      <td className="do">{w.action ? <Button small icon={mayRun ? <Play size={15} aria-hidden /> : undefined} aria-label={`${mayRun ? 'Run' : 'Look at'} ${plainName(w.name)}`} onClick={() => open({ working: w.action! })}>{mayRun ? 'Run' : 'Details'}</Button> : null}</td>
    </tr>
  );
  return (
    <div className="page">
      <PageHead title="Workings" sub={about}><SearchBox label="Find a working" value={search} onChange={(e) => setSearch(e.target.value)} /></PageHead>
      {groups.map((g) => (
        <Block key={g.name} title={groupTitle(g.name)}>
          <Table folds className="works" label={groupTitle(g.name)}><thead><tr><th>Working</th><th>What it does</th><th>Last run</th><th>Next start</th><th className="do"><span className="sr">Start it</span></th></tr></thead><tbody>{g.list.map(row)}</tbody></Table>
        </Block>
      ))}
      {groups.length ? null : <Block title={`No working matches “${search}”`}><div><Button onClick={() => setSearch('')}>Show all</Button></div></Block>}
    </div>
  );
}

export function WorkingSheet({ action, close }: { action: string; close: () => void }) {
  const live = useWorkspace(), ws = live.data, catalog = useCatalog(), open = useOpen(), me = useMe(), now = useNow(), run = useDo();
  const working = findWorking(ws?.workflows, { action }), kind = catalog.data?.actions[action], [inputs, setInputs] = useState<Record<string, string>>({});
  const start = useSend(startWorking, 'workspace');
  if (!ws || !catalog.data) return <Sheet title="Working" close={close}><Pending query={ws ? catalog : live} what="the working" /></Sheet>;
  if (!kind) return <Sheet title="Working" close={close}><Note><p>There is no working called “{action}”, or your role does not show it.</p></Note></Sheet>;
  const name = working ? plainName(working.name) : action, mayRun = can(me, 'workflows.run');
  const slots = ws.schedule.filter((s) => s.cmd === action || s.workflow === kind.workflow), recent = ws.runs.filter((r) => r.action === action || (working && r.workflow === working.name)).slice(0, 5);
  const runs = recent.filter((r) => r.status === 'running');
  const go = async () => {
    const r = await run(() => start.mutateAsync({ action, inputs: Object.fromEntries(Object.entries(inputs).filter(([, v]) => v !== '')) }), `${name} is starting.`);
    if (r) open(r.run ? { run: r.run } : {});
  };
  return (
    <Sheet title={name} sub={aboutOf(kind)} close={close} foot={mayRun ? <Button look="main" busy={start.isPending} icon={<Play size={16} aria-hidden />} onClick={go}>Start</Button> : null}>
      {runs.length ? <Note tone="warn"><p>It is running already, since {when(runs[0].started, now)}. <Button look="text" small onClick={() => open({ run: runs[0].id })}>Watch it</Button></p></Note> : null}
      {mayRun && Object.keys(kind.fields).length ? (
        <form className="form" onSubmit={(e) => { e.preventDefault(); go(); }}>
          {Object.entries(kind.fields).map(([key, field]) => <Ask key={key} name={key} field={field} value={inputs[key] ?? field.default ?? ''} set={(v) => setInputs({ ...inputs, [key]: v })} />)}
          <button type="submit" hidden />
        </form>
      ) : mayRun ? <p className="quiet">It needs no settings.</p> : null}
      {slots.length ? (
        <section><h3>Starts by itself</h3><ul className="rows plain">{[...grouped(slots.filter((s) => s.enabled), daysOf)].map(([days, same]) => {
          const next = Math.min(...same.map((s) => nextStart(s, now) ?? Infinity));
          return <li key={days}><span>{days} at {list(same.map((s) => timeOf(s.clock)))}</span><small className="faint">{Number.isFinite(next) ? until(next, now) : ''}</small></li>;
        })}{slots.some((s) => !s.enabled) ? <li><span className="quiet">Paused at {list(slots.filter((s) => !s.enabled).map((s) => timeOf(s.clock)))}</span></li> : null}</ul>
          <Link href="/schedule">Change the times</Link></section>
      ) : null}
      {recent.length ? <section><h3>Last runs</h3><ul className="rows plain">{recent.map((r) => <li key={r.id}><button type="button" className="row-link" onClick={() => open({ run: r.id })}><State of={r.status}>{when(r.started, now)}</State><small className="faint">{r.minutes ? `${r.minutes} min` : ''}</small></button></li>)}</ul></section> : null}
    </Sheet>
  );
}
export const timeOf = (clock: string) => { const [h, m] = clock.split(':').map(Number); return `${h % 12 || 12}:${String(m).padStart(2, '0')} ${h < 12 ? 'AM' : 'PM'}`; };

function Ask({ name, field, value, set }: { name: string; field: Input; value: string; set: (v: string) => void }) {
  const ask = askFor(name, field);
  if (ask.kind === 'switch') return <Switch label={ask.label} on={value === '1'} set={(on) => set(on ? '1' : '')} />;
  if (ask.kind === 'choice') return <Field label={ask.label}><select className="input" value={value} onChange={(e) => set(e.target.value)}>{ask.options.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}</select></Field>;
  const hint = ask.hint && ask.hint.toLowerCase() !== ask.label.toLowerCase() ? ask.hint[0].toUpperCase() + ask.hint.slice(1) : undefined;
  if (ask.kind === 'long') return <Field label={ask.label} hint={hint}><textarea className="input" maxLength={1000} value={value} onChange={(e) => set(e.target.value)} /></Field>;
  return <Field label={ask.label} hint={hint}><input className="input" type={ask.kind === 'text' ? 'text' : ask.kind} maxLength={1000} value={value} onChange={(e) => set(e.target.value)} /></Field>;
}
