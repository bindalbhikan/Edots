import { Check, Copy, Plus } from 'lucide-react';
import { useMemo, useState } from 'react';
import type { FormEvent } from 'react';
import type { ApiError } from '../../lib/api.ts';
import { control, patch, post, remove } from '../../lib/api.ts';
import { can, useAudit, useMe, useNotes, usePeople, usePhoneAgents, usePhones, useRules, useSend, useWorkspace } from '../../lib/data.ts';
import { day, grouped, plural, when } from '../../lib/format.ts';
import { GROUPS, aboutOf, groupOf, groupTitle, noteText, plainName, sentenceCase } from '../../lib/names.ts';
import { onePerPhone } from '../../lib/phones.ts';
import type { OnePhone } from '../../lib/phones.ts';
import type { AuditEvent, Phone } from '../../lib/types.ts';
import { Block, Table, useMore, Row } from '../../ui/blocks.tsx';
import { Button, Field, Pending, Picks, SearchBox, Sheet, Switch, useDo, useNow, useOver } from '../../ui/kit.tsx';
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
    <Row><Block w={6} title="Your account">
      <dl className="facts"><dt>Name</dt><dd>{me.name}</dd><dt>Username</dt><dd>{me.username}</dd><dt>Role</dt><dd>{me.roleName}</dd></dl>
      <div className="field"><span>Look</span><Picks label="Look" of={[{ value: 'device', label: 'As the device' }, { value: 'light', label: 'Light' }, { value: 'dark', label: 'Dark' }]} picked={look} pick={choose} /></div>
      <Address />
      <div className="field"><div><Button look="stop" onClick={signOut}>Sign out on this device</Button></div></div>
    </Block><Block w={6} title="Change your password"><Password /></Block></Row>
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
    <form className="form narrow" onSubmit={submit}>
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
              <tr key={n.id}><td><p>{noteText(n.text)}</p></td><td>{KINDS.find((k) => k.value === n.kind)?.label || n.kind}</td><td>{day(n.updated < 1e12 ? n.updated * 1000 : n.updated)}</td><td className="n">{n.uses ? plural(n.uses, 'time') : <span className="faint">Not yet</span>}</td>
                {may ? <td className="do"><Button look="text" small onClick={async () => { if (await sure({ title: 'Forget this?', text: <p>“{n.text}”</p>, yes: 'Forget it', stop: true })) run(() => drop.mutateAsync(n.id), 'Forgotten.'); }}>Forget</Button></td> : null}</tr>
            ))}</tbody></Table>
        ) : <p className="quiet">{search || kind ? 'No note matches.' : 'Nothing is remembered yet. Tell eDots “remember that …” in the conversation.'}</p>}{more}
      </Block>
    </>
  );
}

// ------------------------------------------------------------------ phones
export function Phones() {
  const sms = usePhones(), agents = usePhoneAgents(), run = useDo(), { sure } = useOver(), now = useNow(), [open, setOpen] = useState('');
  const { phones, before } = useMemo(() => onePerPhone(sms.data, agents.data), [sms.data, agents.data]), one = phones.find((p) => p.key === open);
  const access = useSend((p: Phone & { to: boolean }) => patch(`/api/admin/phones/${p.id}`, { blocked: p.to, revision: p.revision }), 'phones', 'audit');
  const clear = useSend((all: OnePhone[]) => all.reduce<Promise<unknown>>((done, p) => done.then(() => forget(p)), Promise.resolve()), 'phones', 'phone-agents', 'audit');
  const [shown, more] = useMore(before, 3);
  if (!sms.data || !agents.data) return <Pending query={sms.data ? agents : sms} what="the phones" />;
  return (
    <>
      <Block title={phones.length ? plural(phones.length, 'phone') : 'No phone yet'} end={<Button small icon={<Plus size={16} />} onClick={() => setOpen('new')}>Add a phone</Button>}>
        {phones.length ? <Table folds className="phones" label="Phones"><thead><tr><th>Phone</th><th>Passes on SMS</th><th>Reads portals</th><th>Last seen</th><th className="do"><span className="sr">Change it</span></th></tr></thead><tbody>{phones.map((p) => (
          <tr key={p.key}><td><strong>{p.name}</strong>{p.model || p.code ? <small className="quiet">{[p.model, p.code].filter(Boolean).join(', ')}</small> : null}</td>
            <td data-label="Passes on SMS">{!p.sms ? <span className="faint">No</span> : p.sms.blocked ? <span className="faint">Blocked</span> : p.waiting ? <strong className="warned">Waiting to be let in</strong> : p.sms.sent ? plural(p.sms.sent, 'message') : 'Yes, none so far'}</td>
            <td data-label="Reads portals">{!p.agent ? <span className="faint">No</span> : p.agent.lastSeen ? 'Yes' : 'Not connected yet'}</td><td data-label="Last seen">{when(p.seen, now)}</td>
            <td className="do">{p.waiting ? <Button small look="main" busy={access.isPending} onClick={() => run(() => access.mutateAsync({ ...p.sms!, to: false }), `${p.name} is let in.`)}>Let in</Button> : <Button small aria-label={`Change ${p.name}`} onClick={() => setOpen(p.key)}>Change</Button>}</td></tr>
        ))}</tbody></Table> : null}
      </Block>
      {before.length ? (
        <Block title="Added more than once" sub="Before, a phone got a new entry each time the app was set up on it. These are such entries, or switched off, and nothing uses them." end={<Button small look="stop" busy={clear.isPending} onClick={async () => { if (await sure({ title: `Remove ${before.length === 1 ? 'this entry' : `these ${before.length} entries`}?`, text: 'The phones in the list above stay as they are.', yes: 'Remove', stop: true })) run(() => clear.mutateAsync(before), 'The old entries are gone.'); }}>Remove {before.length === 1 ? 'it' : `all ${before.length}`}</Button>}>
          <Table folds label="Entries of before"><thead><tr><th>Phone</th><th>What it did</th><th>Last seen</th></tr></thead><tbody>{shown.map((p) => <tr key={p.key}><td>{p.name}</td><td className="quiet" data-label="What it did">{p.sms ? 'Passed on SMS' : 'Read portals'}</td><td className="quiet" data-label="Last seen">{when(p.seen, now)}</td></tr>)}</tbody></Table>{more}
        </Block>
      ) : null}
      {open === 'new' ? <AddPhone close={() => setOpen('')} /> : one ? <ThisOne p={one} close={() => setOpen('')} access={(to) => access.mutateAsync({ ...one.sms!, to })} busy={access.isPending} now={now} /> : null}
    </>
  );
}
/** Both entries of a phone go; one that is already gone is what was wanted. */
const gone = (path: string) => remove(path).catch((e: ApiError) => { if (e.status !== 404) throw e; });
const forget = async (p: OnePhone) => { if (p.sms) await gone(`/api/admin/phones/${p.sms.id}`); if (p.agent) await gone(`/api/admin/phone-agents/${p.agent.id}`); };

function ThisOne({ p, close, access, busy, now }: { p: OnePhone; close: () => void; access: (block: boolean) => Promise<unknown>; busy: boolean; now: number }) {
  const run = useDo(), { sure } = useOver(), off = useSend((id: string) => gone(`/api/admin/phone-agents/${id}`), 'phone-agents', 'audit'), all = useSend(() => forget(p), 'phones', 'phone-agents', 'audit');
  const ask = async (q: Parameters<typeof sure>[0], work: () => Promise<unknown>, done: string, leave?: boolean) => { if (await sure({ stop: true, ...q })) { const r = await run(() => work().then(() => true), done); if (r && leave) close(); } };
  return (
    <Sheet title={p.name} sub={p.model || undefined} close={close} foot={<>
      {p.sms ? p.sms.blocked ? <Button look="main" busy={busy} onClick={() => run(() => access(false), `${p.name} is let in.`)}>Let in again</Button>
        : <Button busy={busy} onClick={() => ask({ title: `Block ${p.name}?`, text: 'Its SMS are not used any more until you let it in again.', yes: 'Block it' }, () => access(true), `${p.name} is blocked.`)}>Block its SMS</Button> : null}
      <Button look="stop" busy={all.isPending} onClick={() => ask({ title: `Remove ${p.name}?`, text: 'Use this for a phone you do not have any more. One that still has the app on comes back here and waits to be let in.', yes: 'Remove it' }, () => all.mutateAsync(undefined), `${p.name} is removed.`, true)}>Remove</Button></>}>
      <dl className="facts">
        {p.code ? <><dt>Code of the phone</dt><dd><strong>{p.code}</strong><br /><small className="quiet">The app shows the same code under Settings, This phone.</small></dd></> : null}
        <dt>Passes on SMS</dt><dd>{!p.sms ? 'No' : p.sms.blocked ? 'Blocked' : plural(p.sms.sent, 'message')}</dd>
        <dt>Reads portals</dt><dd>{!p.agent ? 'No' : p.agent.lastSeen ? 'Yes' : 'Switched on, not connected yet'}</dd>
        <dt>Last seen</dt><dd>{when(p.seen, now)}</dd>
        {p.sms?.appVersion ? <><dt>App</dt><dd>{p.sms.appVersion}</dd></> : null}
        <dt>Added</dt><dd>{when(Math.min(...[p.sms?.firstSeen, p.agent?.createdAt].filter((t): t is number => Boolean(t))), now)}</dd>
      </dl>
      {p.agent && p.sms ? <div><Button small busy={off.isPending} onClick={() => ask({ title: `Stop ${p.name} reading portals?`, text: 'It goes on passing on its SMS. To let it read portals again, switch Agent mode on in the app.', yes: 'Stop it' }, () => off.mutateAsync(p.agent!.id), `${p.name} does not read portals any more.`)}>Stop reading portals</Button></div> : null}
    </Sheet>
  );
}
function AddPhone({ close }: { close: () => void }) {
  const address = `${location.origin}/app`, [copied, setCopied] = useState(false);
  return (
    <Sheet title="Add a phone" close={close} foot={<Button look="main" onClick={close}>Done</Button>}>
      <ol className="how">
        <li><strong>Open this address on the phone and install the app</strong><code className="token">{address}</code>
          <div><Button small icon={copied ? <Check size={16} /> : <Copy size={16} />} onClick={() => navigator.clipboard.writeText(address).then(() => setCopied(true), () => undefined)}>{copied ? 'Copied' : 'Copy the address'}</Button></div></li>
        <li><strong>Open eDots there and sign in</strong><span className="quiet">A phone that only passes on SMS needs no account: choose SMS only instead.</span></li>
        <li><strong>Let it in</strong><span className="quiet">It shows up in this list with its own code. Until you press Let in, nothing it sends is used.</span></li>
      </ol>
    </Sheet>
  );
}

// ------------------------------------------------------------------ activity
const DID: Record<string, string> = {
  'workflow.run': 'started', 'workflow.cancel': 'stopped a run', 'workflow.rerun': 'ran a working again', 'schedule.set': 'changed the schedule of', 'rules.set': 'changed whether eDots asks before', 'approval.decide': 'decided an approval',
  'change.ask': 'asked for a change to eDots', 'change.check': 'had a change checked', 'change.live': 'made a change live', 'change.undo': 'took a change back', 'change.drop': 'threw a change away',
  'github.secret': 'changed the GitHub secret', 'github.variable': 'changed the GitHub setting', 'github.token': 'changed the GitHub token of eDots',
  'agent.settings': 'changed the model settings', 'agent.key.add': 'added a model key', 'agent.key.remove': 'removed a model key', 'agent.forget': 'removed a note from the memory', 'user.create': 'added', 'user.access': 'changed the access of',
  'role.save': 'changed the role', 'phone.block': 'changed the access of an SMS phone', 'phone.agent': 'added a phone that reads portals', 'phone.agent.revoke': 'stopped a phone reading portals', 'phone.remove': 'removed a phone', 'portal.connect': 'signed in to a portal,', 'edots.connector.check': 'had a portal login checked,', 'setup.first_admin': 'set up eDots',
};
export function Activity() {
  const audit = useAudit(), people = usePeople('', 0), ws = useWorkspace().data, now = useNow(), [shown, more] = useMore(audit.data || [], 25);
  if (!audit.data) return <Pending query={audit} what="the activity" />;
  const who = new Map(people.data?.users.map((u) => [u.id, u.name])), name = (action: string) => { const w = ws?.workflows.find((x) => x.action === action); return w ? plainName(w.name) : action; };
  const said = (e: AuditEvent) => `${DID[e.action] || e.action.replace(/[._]/g, ' ')}${{ 'workflow.run': ` ${name(e.targetId)}`, 'rules.set': ` ${name(e.targetId)}`, 'schedule.set': ` ${name(ws?.schedule.find((s) => s.id === e.targetId)?.cmd || e.targetId)}`, 'role.save': ` ${e.targetId}`, 'github.secret': ` ${e.targetId}`, 'github.variable': ` ${e.targetId}`,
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
