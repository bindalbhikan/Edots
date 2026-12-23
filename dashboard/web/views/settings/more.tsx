import { Check, Copy, Plus } from 'lucide-react';
import { useMemo, useState } from 'react';
import type { FormEvent } from 'react';
import { control, patch, post, remove, sentence } from '../../lib/api.ts';
import { can, useAudit, useMe, useNotes, usePeople, usePhoneAgents, usePhones, useRules, useSend, useWorkspace } from '../../lib/data.ts';
import { day, grouped, num, plural, when } from '../../lib/format.ts';
import { GROUPS, aboutOf, groupOf, groupTitle, plainName, sentenceCase } from '../../lib/names.ts';
import type { AuditEvent, Phone } from '../../lib/types.ts';
import { Block, Table, useMore } from '../../ui/blocks.tsx';
import { Button, Empty, Field, Note, Pending, Picks, SearchBox, Sheet, State, Switch, useDo, useNow, useOver } from '../../ui/kit.tsx';
import { signOut } from '../sign-in.tsx';

// ------------------------------------------------------------------ you
type Look = 'device' | 'light' | 'dark';
export function You() {
  const me = useMe()!, [look, setLook] = useState<Look>(() => (document.documentElement.dataset.theme as Look) || 'device');
  const choose = (next: Look) => {
    setLook(next);
    if (next === 'device') delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = next;
    try { if (next === 'device') localStorage.removeItem('edots-theme'); else localStorage.setItem('edots-theme', next); } catch { /* not kept after a reload */ }
  };
  return (
    <>
      <dl className="facts"><dt>Name</dt><dd>{me.name}</dd><dt>Username</dt><dd>{me.username}</dd><dt>Role</dt><dd>{me.roleName}</dd></dl>
      <div className="field"><span>Look</span><Picks label="Look" of={[{ value: 'device', label: 'As the device' }, { value: 'light', label: 'Light' }, { value: 'dark', label: 'Dark' }]} picked={look} pick={choose} /></div>
      <Password />
      <div><Button look="stop" onClick={signOut}>Sign out on this device</Button></div>
    </>
  );
}
function Password() {
  const [now, setNow] = useState(''), [next, setNext] = useState(''), run = useDo(), send = useSend((body: object) => post('/api/auth/change-password', body));
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await run(() => send.mutateAsync({ currentPassword: now, newPassword: next, revokeOtherSessions: true }), 'Your password is changed. Other devices are signed out.')) { setNow(''); setNext(''); }
  };
  return (
    <form className="form narrow" onSubmit={submit}><h3>Change your password</h3>
      <Field label="Password now"><input className="input" type="password" autoComplete="current-password" required value={now} onChange={(e) => setNow(e.target.value)} /></Field>
      <Field label="New password" hint="At least 8 characters."><input className="input" type="password" autoComplete="new-password" minLength={8} maxLength={128} required value={next} onChange={(e) => setNext(e.target.value)} /></Field>
      <div><Button type="submit" busy={send.isPending} disabled={!now || next.length < 8}>Change it</Button></div>
    </form>
  );
}

// ------------------------------------------------------------------ what it may start without asking
export function Alone() {
  const rules = useRules(), ws = useWorkspace().data, me = useMe(), may = can(me, 'agent.manage'), run = useDo(), { sure } = useOver(), [search, setSearch] = useState('');
  const send = useSend(({ action, ask }: { action: string; ask: boolean }) => control('rules.set', { action, ask }), 'rules', 'workspace');
  const names = useMemo(() => new Map((ws?.workflows || []).map((w) => [w.file, w.name])), [ws]);
  if (!rules.data) return <Pending query={rules} what="the rules" />;
  const list = rules.data.map((r) => ({ ...r, name: names.get(r.workflow) || r.action })).filter((r) => !search.trim() || `${r.name} ${r.about}`.toLowerCase().includes(search.trim().toLowerCase()));
  const groups = grouped(list.sort((a, b) => a.name.localeCompare(b.name)), (r) => groupOf(r.name));
  const set = async (r: (typeof list)[number], alone: boolean) => {
    const name = plainName(r.name);
    if (alone && r.usual && !await sure({ title: `Let ${name} start without asking?`, text: <p>{aboutOf({ about: r.about } as never)} From now on eDots may start it in a conversation without your yes.</p>, yes: 'Let it start' })) return;
    run(() => send.mutateAsync({ action: r.action, ask: !alone }), alone ? `${name} may start without asking.` : `eDots asks you before ${name}.`);
  };
  return (
    <>
      <div className="filters"><p className="quiet">For conversations here, in the app and on Telegram. The schedule and your own taps are not affected.</p><SearchBox label="Find a working" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
      {[...groups].sort(([a], [b]) => GROUPS.indexOf(a) - GROUPS.indexOf(b)).map(([group, items]) => (
        <Block key={group} title={groupTitle(group)}>
          <Table folds className="rules" label={groupTitle(group)}><thead><tr><th>Working</th><th>What it does</th><th className="do">Without asking</th></tr></thead>
            <tbody>{items.map((r) => (
              <tr key={r.action}><td><strong>{plainName(r.name, true)}</strong></td><td className="quiet">{aboutOf({ about: r.about } as never)}</td>
                <td className="do">{r.fixed ? <span className="tag">Always asks</span> : <Switch hideLabel label={`${plainName(r.name)} may start without asking`} on={!r.ask} disabled={!may || (send.isPending && send.variables?.action === r.action)} set={(on) => set(r, on)} />}</td></tr>
            ))}</tbody></Table>
        </Block>
      ))}
      {list.length ? null : <Block title={`No working matches “${search}”`} />}
    </>
  );
}

// ------------------------------------------------------------------ memory
const KINDS = [{ value: '', label: 'All' }, { value: 'preference', label: 'How you like it' }, { value: 'fact', label: 'Facts' }, { value: 'decision', label: 'Decisions' }, { value: 'known_issue', label: 'Known problems' }, { value: 'incident', label: 'What went wrong' }];
export function Memory() {
  const [kind, setKind] = useState(''), [search, setSearch] = useState(''), notes = useNotes(kind, search.trim()), me = useMe(), run = useDo(), { sure } = useOver();
  const drop = useSend((id: string) => remove(`/api/agent/memory/${id}`), 'notes');
  const all = notes.data || [], [shown, more] = useMore(all, 15), may = can(me, 'memory.manage');
  return (
    <>
      <div className="filters"><Picks label="Kind of note" of={KINDS} picked={kind} pick={setKind} /><SearchBox label="Find a note" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
      <Block title={notes.data ? plural(all.length, 'note') : 'Notes'}>
        {!notes.data ? <Pending query={notes} what="the notes" /> : all.length ? (
          <Table folds className="memory" label="Notes"><thead><tr><th>Note</th><th>Kind</th><th>Changed</th><th className="n">Used</th>{may ? <th className="do"><span className="sr">Forget it</span></th> : null}</tr></thead>
            <tbody>{shown.map((n) => (
              <tr key={n.id}><td><p>{n.text}</p></td><td>{KINDS.find((k) => k.value === n.kind)?.label || n.kind}</td><td>{day(n.updated < 1e12 ? n.updated * 1000 : n.updated)}</td><td className="n">{n.uses ? plural(n.uses, 'time') : <span className="faint">Not yet</span>}</td>
                {may ? <td className="do"><Button look="text" small onClick={async () => { if (await sure({ title: 'Forget this?', text: <p>“{n.text}”</p>, yes: 'Forget it', stop: true })) run(() => drop.mutateAsync(n.id), 'Forgotten.'); }}>Forget</Button></td> : null}</tr>
            ))}</tbody></Table>
        ) : <p className="quiet">{search || kind ? 'No note matches.' : 'Nothing is remembered yet. Tell eDots “remember that …” in the conversation.'}</p>}{more}
      </Block>
    </>
  );
}

// ------------------------------------------------------------------ phones
export function Phones() {
  const phones = usePhones(), agents = usePhoneAgents(), run = useDo(), { sure } = useOver(), now = useNow(), [adding, setAdding] = useState(false);
  const block = useSend((p: Phone & { to: boolean }) => patch(`/api/admin/phones/${p.id}`, { blocked: p.to, revision: p.revision }), 'phones', 'audit'), revoke = useSend((id: string) => remove(`/api/admin/phone-agents/${id}`), 'phone-agents', 'audit');
  return (
    <>
      <Block title="SMS phones" sub="They pass on portal codes. A new phone waits until you let it in.">
        {!phones.data ? <Pending query={phones} what="the phones" /> : phones.data.length ? <ul className="rows">{phones.data.map((p) => (
          <li key={p.id} className="setting"><div><strong>{p.name}</strong><small className="quiet">{p.blocked ? 'Blocked' : p.approved ? `${num(p.sent)} messages, last seen ${when(p.lastSeen, now).replace(/^Yesterday/, 'yesterday')}` : 'Waiting to be let in'}{p.appVersion ? `, app ${p.appVersion}` : ''}</small></div>
            {p.approved && !p.blocked ? <Button look="stop" small onClick={async () => { if (await sure({ title: `Block ${p.name}?`, text: 'Codes from this phone are not used any more until you let it in again.', yes: 'Block it', stop: true })) run(() => block.mutateAsync({ ...p, to: true }), `${p.name} is blocked.`); }}>Block</Button>
              : <Button look="main" small onClick={() => run(() => block.mutateAsync({ ...p, to: false }), `${p.name} is let in.`)}>Let in</Button>}</li>
        ))}</ul> : <Empty><p>No phone has sent a code yet.</p></Empty>}</Block>
      <Block title="Phones that read portals" sub="Agent mode in the app: eDots uses the phone's connection where a portal refuses its own.">
        {!agents.data ? <Pending query={agents} what="these phones" /> : agents.data.length ? <ul className="rows">{agents.data.map((a) => (
          <li key={a.id} className="setting"><div><strong>{a.device}</strong><small className="quiet">{a.revoked ? 'Switched off' : a.lastSeen ? `Last seen ${when(a.lastSeen, now).replace(/^Yesterday/, 'yesterday')}` : 'Not connected yet'}</small></div>
            {a.revoked ? null : <Button look="stop" small onClick={async () => { if (await sure({ title: `Switch ${a.device} off?`, text: 'It cannot read portals for eDots any more. To use it again you add it again.', yes: 'Switch off', stop: true })) run(() => revoke.mutateAsync(a.id), `${a.device} is switched off.`); }}>Switch off</Button>}</li>
        ))}</ul> : <Empty><p>No phone reads portals for eDots.</p></Empty>}
        <div><Button icon={<Plus size={18} />} onClick={() => setAdding(true)}>Add a phone</Button></div></Block>
      {adding ? <AddPhone close={() => setAdding(false)} /> : null}
    </>
  );
}
function AddPhone({ close }: { close: () => void }) {
  const [device, setDevice] = useState(''), [copied, setCopied] = useState(false), add = useSend((name: string) => post<{ token: string }>('/api/admin/phone-agents', { device: name }), 'phone-agents', 'audit');
  const token = add.data?.token, save = () => { if (device.trim().length > 1) add.mutate(device.trim()); };
  return (
    <Sheet title="Add a phone" close={close} foot={token ? <Button look="main" onClick={close}>Done</Button> : <Button look="main" disabled={device.trim().length < 2} busy={add.isPending} onClick={save}>Make its code</Button>}>
      {token ? (
        <><p>In the eDots app on {device}, open Agent mode and enter this code. It is shown only now.</p><code className="token">{token}</code>
          <div><Button icon={copied ? <Check size={18} /> : <Copy size={18} />} onClick={() => navigator.clipboard.writeText(token).then(() => setCopied(true), () => undefined)}>{copied ? 'Copied' : 'Copy the code'}</Button></div></>
      ) : <form onSubmit={(e) => { e.preventDefault(); save(); }}><Field label="Which phone is it?"><input className="input" maxLength={60} value={device} onChange={(e) => setDevice(e.target.value)} placeholder="Office phone" /></Field></form>}
      {add.error ? <Note tone="bad"><p role="alert">{sentence(add.error)}</p></Note> : null}
    </Sheet>
  );
}

// ------------------------------------------------------------------ connections and activity
export function Connections() {
  const live = useWorkspace(), now = useNow();
  if (!live.data) return <Pending query={live} what="the connections" />;
  // the time in the text comes as ISO; the rest of the sentence is the server's
  const said = (detail: string) => detail.replace(/\d{4}-\d\d-\d\dT[\d:.]+Z?/g, (t) => when(t, now).replace(/^Yesterday/, 'yesterday')).replace(/^\w/, (c) => c.toUpperCase());
  return <Block title="Portal logins"><Table folds label="Portal logins"><thead><tr><th>Login</th><th>State</th><th>What is known</th></tr></thead><tbody>{live.data.connections.map((c) => <tr key={c.name}><td><strong>{c.name}</strong></td><td><State of={c.available ? 'done' : 'stopped'}>{c.available ? 'Connected' : 'Not connected'}</State></td><td className="quiet">{said(c.detail)}</td></tr>)}</tbody></Table></Block>;
}

const DID: Record<string, string> = {
  'workflow.run': 'started', 'workflow.cancel': 'stopped a run', 'workflow.rerun': 'ran a working again', 'schedule.set': 'changed the schedule of', 'rules.set': 'changed whether eDots asks before', 'approval.decide': 'decided an approval',
  'change.ask': 'asked for a change to eDots', 'change.check': 'had a change checked', 'change.live': 'made a change live', 'change.undo': 'took a change back', 'change.drop': 'threw a change away',
  'agent.settings': 'changed the model settings', 'agent.key.add': 'added a model key', 'agent.key.remove': 'removed a model key', 'agent.forget': 'removed a note from the memory', 'user.create': 'added', 'user.access': 'changed the access of',
  'role.save': 'changed the role', 'phone.block': 'changed the access of an SMS phone', 'phone.agent': 'added a phone that reads portals', 'phone.agent.revoke': 'switched off a phone that reads portals', 'setup.first_admin': 'set up eDots',
};
export function Activity() {
  const audit = useAudit(), people = usePeople('', 0), ws = useWorkspace().data, now = useNow(), [shown, more] = useMore(audit.data || [], 25);
  if (!audit.data) return <Pending query={audit} what="the activity" />;
  const who = new Map(people.data?.users.map((u) => [u.id, u.name])), name = (action: string) => { const w = ws?.workflows.find((x) => x.action === action); return w ? plainName(w.name) : action; };
  const said = (e: AuditEvent) => `${DID[e.action] || e.action.replace(/[._]/g, ' ')}${{ 'workflow.run': ` ${name(e.targetId)}`, 'rules.set': ` ${name(e.targetId)}`, 'schedule.set': ` ${name(ws?.schedule.find((s) => s.id === e.targetId)?.cmd || e.targetId)}`, 'role.save': ` ${e.targetId}`,
    'user.create': ` ${who.get(e.targetId) || 'a person'}`, 'user.access': ` ${who.get(e.targetId) || 'a person'}` }[e.action] || ''}`;
  return (
    <Block title={audit.data.length ? 'What was done' : 'Nothing yet'}>
      {audit.data.length ? <Table folds className="activity" label="What was done"><thead><tr><th>Who</th><th>What</th><th className="n">When</th></tr></thead>
        <tbody>{shown.map((e) => (
          <tr key={e.id}><td><strong>{e.actorId === 'telegram' ? 'You on Telegram' : e.actorId ? who.get(e.actorId) || 'Someone' : 'eDots'}</strong></td><td>{sentenceCase(said(e))}{e.detail.status === 'uncertain' ? <span className="bad"> (it did not work)</span> : null}</td><td className="n"><time>{when(e.createdAt, now)}</time></td></tr>
        ))}</tbody></Table> : null}{more}
    </Block>
  );
}
