import { Check, Copy, Plus } from 'lucide-react';
import { useMemo, useState } from 'react';
import type { FormEvent } from 'react';
import { control, patch, post, remove, sentence } from '../../lib/api.ts';
import { can, useAudit, useMe, useNotes, usePeople, usePhoneAgents, usePhones, useRules, useSend, useWorkspace } from '../../lib/data.ts';
import { grouped, num, when } from '../../lib/format.ts';
import { GROUPS, aboutOf, groupOf, groupTitle, plainName } from '../../lib/names.ts';
import type { AuditEvent, Phone } from '../../lib/types.ts';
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
      <Address />
      <Password />
      <div><Button look="stop" onClick={signOut}>Sign out on this device</Button></div>
    </>
  );
}
function Address() {
  const address = window.location.origin, [copied, setCopied] = useState(false);
  const copy = () => navigator.clipboard.writeText(address).then(() => { setCopied(true); setTimeout(() => setCopied(false), 2000); }, () => undefined);
  return (
    <div className="field"><span>This dashboard's address</span>
      <p><code style={{ userSelect: 'all', overflowWrap: 'anywhere' }}>{address}</code></p>
      <div><Button icon={copied ? <Check size={18} /> : <Copy size={18} />} onClick={copy}>{copied ? 'Copied' : 'Copy'}</Button></div>
    </div>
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
      <Note><p>This is about conversations here, in the app and on Telegram. The schedule and your own taps are not affected.</p></Note>
      <SearchBox label="Find a working" value={search} onChange={(e) => setSearch(e.target.value)} />
      {[...groups].sort(([a], [b]) => GROUPS.indexOf(a) - GROUPS.indexOf(b)).map(([group, items]) => (
        <section key={group}><h3>{groupTitle(group)}</h3><ul className="rows">{items.map((r) => (
          <li key={r.action} className="setting"><div><strong>{plainName(r.name, true)}</strong><small className="quiet">{aboutOf({ about: r.about } as never)}</small></div>
            {r.fixed ? <span className="tag">Always asks</span> : <Switch hideLabel label={`${plainName(r.name)} may start without asking`} on={!r.ask} disabled={!may || (send.isPending && send.variables?.action === r.action)} set={(on) => set(r, on)} />}</li>
        ))}</ul></section>
      ))}
      {list.length ? null : <Empty><p>No working matches “{search}”.</p></Empty>}
    </>
  );
}

// ------------------------------------------------------------------ memory
const KINDS = [{ value: '', label: 'All' }, { value: 'preference', label: 'How you like it' }, { value: 'fact', label: 'Facts' }, { value: 'decision', label: 'Decisions' }, { value: 'known_issue', label: 'Known problems' }, { value: 'incident', label: 'What went wrong' }];
export function Memory() {
  const [kind, setKind] = useState(''), [search, setSearch] = useState(''), notes = useNotes(kind, search.trim()), me = useMe(), run = useDo(), { sure } = useOver(), now = useNow();
  const drop = useSend((id: string) => remove(`/api/agent/memory/${id}`), 'notes');
  return (
    <>
      <SearchBox label="Find a note" value={search} onChange={(e) => setSearch(e.target.value)} /><Picks label="Kind of note" of={KINDS} picked={kind} pick={setKind} />
      {!notes.data ? <Pending query={notes} what="the notes" /> : notes.data.length ? <ul className="rows">{notes.data.map((n) => (
        <li key={n.id} className="setting"><div><p>{n.text}</p><small className="faint">{KINDS.find((k) => k.value === n.kind)?.label || n.kind}, {when(n.updated < 1e12 ? n.updated * 1000 : n.updated, now).replace(/^Yesterday/, 'yesterday')}{n.uses ? `, used ${num(n.uses)} times` : ''}</small></div>
          {can(me, 'memory.manage') ? <Button look="text" small onClick={async () => { if (await sure({ title: 'Forget this?', text: <p>“{n.text}”</p>, yes: 'Forget it', stop: true })) run(() => drop.mutateAsync(n.id), 'Forgotten.'); }}>Forget</Button> : null}</li>
      ))}</ul> : <Empty><p>{search || kind ? 'No note matches.' : 'Nothing is remembered yet. Tell eDots “remember that …” in the conversation.'}</p></Empty>}
    </>
  );
}

// ------------------------------------------------------------------ phones
export function Phones() {
  const phones = usePhones(), agents = usePhoneAgents(), run = useDo(), { sure } = useOver(), now = useNow(), [adding, setAdding] = useState(false);
  const block = useSend((p: Phone & { to: boolean }) => patch(`/api/admin/phones/${p.id}`, { blocked: p.to, revision: p.revision }), 'phones', 'audit'), revoke = useSend((id: string) => remove(`/api/admin/phone-agents/${id}`), 'phone-agents', 'audit');
  return (
    <>
      <section><h3>SMS phones</h3><p className="quiet">They pass on portal codes. A new phone waits until you let it in.</p>
        {!phones.data ? <Pending query={phones} what="the phones" /> : phones.data.length ? <ul className="rows">{phones.data.map((p) => (
          <li key={p.id} className="setting"><div><strong>{p.name}</strong><small className="quiet">{p.blocked ? 'Blocked' : p.approved ? `${num(p.sent)} messages, last seen ${when(p.lastSeen, now).replace(/^Yesterday/, 'yesterday')}` : 'Waiting to be let in'}{p.appVersion ? `, app ${p.appVersion}` : ''}</small></div>
            {p.approved && !p.blocked ? <Button look="stop" small onClick={async () => { if (await sure({ title: `Block ${p.name}?`, text: 'Codes from this phone are not used any more until you let it in again.', yes: 'Block it', stop: true })) run(() => block.mutateAsync({ ...p, to: true }), `${p.name} is blocked.`); }}>Block</Button>
              : <Button look="main" small onClick={() => run(() => block.mutateAsync({ ...p, to: false }), `${p.name} is let in.`)}>Let in</Button>}</li>
        ))}</ul> : <Empty><p>No phone has sent a code yet.</p></Empty>}</section>
      <section><h3>Phones that read portals</h3><p className="quiet">Agent mode in the app: eDots uses the phone's connection where a portal refuses its own.</p>
        {!agents.data ? <Pending query={agents} what="these phones" /> : agents.data.length ? <ul className="rows">{agents.data.map((a) => (
          <li key={a.id} className="setting"><div><strong>{a.device}</strong><small className="quiet">{a.revoked ? 'Switched off' : a.lastSeen ? `Last seen ${when(a.lastSeen, now).replace(/^Yesterday/, 'yesterday')}` : 'Not connected yet'}</small></div>
            {a.revoked ? null : <Button look="stop" small onClick={async () => { if (await sure({ title: `Switch ${a.device} off?`, text: 'It cannot read portals for eDots any more. To use it again you add it again.', yes: 'Switch off', stop: true })) run(() => revoke.mutateAsync(a.id), `${a.device} is switched off.`); }}>Switch off</Button>}</li>
        ))}</ul> : <Empty><p>No phone reads portals for eDots.</p></Empty>}
        <div><Button icon={<Plus size={18} />} onClick={() => setAdding(true)}>Add a phone</Button></div></section>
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
  return <ul className="rows">{live.data.connections.map((c) => <li key={c.name} className="setting"><div><strong>{c.name}</strong><small className="quiet">{said(c.detail)}</small></div><State of={c.available ? 'done' : 'stopped'}>{c.available ? 'Connected' : 'Not connected'}</State></li>)}</ul>;
}

const DID: Record<string, string> = {
  'workflow.run': 'started', 'workflow.cancel': 'stopped a run', 'workflow.rerun': 'ran a working again', 'schedule.set': 'changed the schedule of', 'rules.set': 'changed whether eDots asks before', 'approval.decide': 'decided an approval',
  'change.ask': 'asked for a change to eDots', 'change.check': 'had a change checked', 'change.live': 'made a change live', 'change.undo': 'took a change back', 'change.drop': 'threw a change away',
  'agent.settings': 'changed the model settings', 'agent.key.add': 'added a model key', 'agent.key.remove': 'removed a model key', 'agent.forget': 'removed a note from the memory', 'user.create': 'added', 'user.access': 'changed the access of',
  'role.save': 'changed the role', 'phone.block': 'changed the access of an SMS phone', 'phone.agent': 'added a phone that reads portals', 'phone.agent.revoke': 'switched off a phone that reads portals', 'setup.first_admin': 'set up eDots',
};
export function Activity() {
  const audit = useAudit(), people = usePeople('', 0), ws = useWorkspace().data, now = useNow();
  if (!audit.data) return <Pending query={audit} what="the activity" />;
  const who = new Map(people.data?.users.map((u) => [u.id, u.name])), name = (action: string) => { const w = ws?.workflows.find((x) => x.action === action); return w ? plainName(w.name) : action; };
  const said = (e: AuditEvent) => `${DID[e.action] || e.action.replace(/[._]/g, ' ')}${{ 'workflow.run': ` ${name(e.targetId)}`, 'rules.set': ` ${name(e.targetId)}`, 'schedule.set': ` ${name(ws?.schedule.find((s) => s.id === e.targetId)?.cmd || e.targetId)}`, 'role.save': ` ${e.targetId}`,
    'user.create': ` ${who.get(e.targetId) || 'a person'}`, 'user.access': ` ${who.get(e.targetId) || 'a person'}` }[e.action] || ''}`;
  return audit.data.length ? <ul className="rows">{audit.data.map((e) => (
    <li key={e.id} className="setting"><div><p><strong>{e.actorId === 'telegram' ? 'You on Telegram' : e.actorId ? who.get(e.actorId) || 'Someone' : 'eDots'}</strong> {said(e)}{e.detail.status === 'uncertain' ? <span className="bad"> (it did not work)</span> : null}</p></div><time className="faint">{when(e.createdAt, now)}</time></li>
  ))}</ul> : <Empty><p>Nothing yet.</p></Empty>;
}
