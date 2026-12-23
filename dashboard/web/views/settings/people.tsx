import { Plus } from 'lucide-react';
import { useState } from 'react';
import { patch, post, put } from '../../lib/api.ts';
import { useMe, usePeople, useRoles, useSend } from '../../lib/data.ts';
import { plural } from '../../lib/format.ts';
import type { Person, Role } from '../../lib/types.ts';
import { Block, None, Table } from '../../ui/blocks.tsx';
import { Button, Field, Note, Pending, SearchBox, Sheet, Switch, useDo, useOver } from '../../ui/kit.tsx';

export function People() {
  const [search, setSearch] = useState(''), [page, setPage] = useState(0), people = usePeople(search, page), roles = useRoles(), me = useMe(), [open, setOpen] = useState<Person | 'new' | null>(null);
  return (
    <>
      <Block title="Who may sign in" end={<Button small icon={<Plus size={16} />} onClick={() => setOpen('new')}>Add a person</Button>}>
      <div className="filters"><SearchBox label="Find a person" value={search} onChange={(e) => { setSearch(e.target.value); setPage(0); }} /></div>
      {!people.data ? <Pending query={people} what="the people" /> : <Table folds label="Who may sign in"><thead><tr><th>Name</th><th>Username</th><th>Role</th><th className="do"><span className="sr">Change it</span></th></tr></thead><tbody>{people.data.users.length ? people.data.users.map((p) => (
        <tr key={p.id}><td><strong>{p.name}{p.id === me?.id ? ' (you)' : ''}</strong></td><td>{p.username}</td><td>{p.status === 'active' ? p.roleName : p.status === 'pending' ? <strong className="warned">Waiting for a role</strong> : <span className="faint">Switched off</span>}</td>
          <td className="do"><Button small look={p.status === 'pending' ? 'main' : 'line'} disabled={p.id === me?.id} title={p.id === me?.id ? 'Another administrator can change your own access' : undefined} onClick={() => setOpen(p)}>{p.status === 'pending' ? 'Let in' : 'Change'}</Button></td></tr>
      )) : <None of={4}>No one matches “{search}”.</None>}</tbody></Table>}
      {people.data && (page || people.data.hasMore) ? <div className="acts"><Button small disabled={!page} onClick={() => setPage(page - 1)}>Newer</Button><Button small disabled={!people.data.hasMore} onClick={() => setPage(page + 1)}>Older</Button></div> : null}
      </Block>
      {open === 'new' ? <Add roles={roles.data?.roles} close={() => setOpen(null)} /> : open ? <Change p={open} roles={roles.data?.roles} close={() => setOpen(null)} /> : null}
    </>
  );
}
const usable = (roles: Role[] | undefined) => (roles || []).filter((r) => r.id !== 'pending');

function Change({ p, roles, close }: { p: Person; roles?: Role[]; close: () => void }) {
  const run = useDo(), [roleId, setRole] = useState(p.roleId === 'pending' ? 'viewer' : p.roleId), { sure } = useOver(), send = useSend((body: object) => patch(`/api/admin/users/${p.id}`, { ...body, revision: p.revision }), 'people', 'audit');
  const save = async (status: Person['status'], said: string) => { if (await run(() => send.mutateAsync({ status, roleId }), said)) close(); };
  return (
    <Sheet title={p.name} sub={p.username} close={close} foot={<><Button look="main" busy={send.isPending} onClick={() => save('active', `${p.name} can sign in as ${roles?.find((r) => r.id === roleId)?.name || 'that role'}.`)}>{p.status === 'active' ? 'Save' : p.status === 'pending' ? 'Let in' : 'Switch on again'}</Button>
      {p.status !== 'disabled' ? <Button look="stop" onClick={async () => { if (await sure({ title: `Switch ${p.name} off?`, text: 'They are signed out everywhere and cannot sign in again until you switch them on.', yes: 'Switch off', stop: true })) save('disabled', `${p.name} is switched off.`); }}>Switch off</Button> : null}</>}>
      {roles ? <Field label="Role"><select className="input" value={roleId} onChange={(e) => setRole(e.target.value)}>{usable(roles).map((r) => <option key={r.id} value={r.id}>{r.name}</option>)}</select></Field> : <Note><p>Your role cannot see the list of roles.</p></Note>}
      <p className="quiet">What each role may do is under Settings, Roles.</p>
    </Sheet>
  );
}
function Add({ roles, close }: { roles?: Role[]; close: () => void }) {
  const [v, setV] = useState({ name: '', username: '', password: '', roleId: 'viewer' }), run = useDo(), send = useSend((body: object) => post('/api/admin/users', body), 'people', 'audit'), set = (k: keyof typeof v) => (e: { target: { value: string } }) => setV({ ...v, [k]: e.target.value });
  const ready = v.name.trim() && v.username.trim() && v.password.length >= 8;
  const save = async () => { if (await run(() => send.mutateAsync({ ...v, name: v.name.trim(), username: v.username.trim() }), `${v.name.trim()} can sign in now.`)) close(); };
  return (
    <Sheet title="Add a person" close={close} foot={<Button look="main" disabled={!ready} busy={send.isPending} onClick={save}>Add them</Button>}>
      <form className="form" onSubmit={(e) => { e.preventDefault(); if (ready) save(); }}>
        <Field label="Name"><input className="input" autoComplete="off" value={v.name} onChange={set('name')} /></Field>
        <Field label="Username" hint="Small letters, numbers and dots. They sign in with it."><input className="input" autoComplete="off" autoCapitalize="none" spellCheck={false} value={v.username} onChange={set('username')} /></Field>
        <Field label="Password" hint="At least 8 characters. They can change it after signing in."><input className="input" type="password" autoComplete="new-password" minLength={8} maxLength={128} value={v.password} onChange={set('password')} /></Field>
        <Field label="Role"><select className="input" value={v.roleId} onChange={set('roleId')}>{usable(roles).map((r) => <option key={r.id} value={r.id}>{r.name}</option>)}</select></Field>
        <button type="submit" hidden />
      </form>
    </Sheet>
  );
}

const MAY: Record<string, string> = {
  'app.access': 'Open the page and the app', 'reports.read': 'See the reports', 'workflows.read': 'See the workings and their runs', 'workflows.run': 'Start and stop workings', 'approvals.read': 'See what waits for approval',
  'approvals.decide': 'Approve or reject', 'analytics.read': 'See the numbers', 'connections.read': 'See the portal logins', 'phone.manage': 'Manage phones', 'schedule.read': 'See the schedule', 'agent.chat': 'Talk to eDots',
  'agent.tools.read': 'See the model, keys, memory and changes', 'agent.tools.execute': 'Let eDots act in a conversation', 'users.manage': 'Manage people', 'roles.manage': 'Manage roles', 'agent.manage': 'Change the schedule, the model and eDots itself',
  'memory.manage': 'Remove what eDots remembers', 'edots.read': 'See the new eDots engine', 'edots.manage': 'Manage the new eDots engine',
};
export function Roles() {
  const roles = useRoles(), [open, setOpen] = useState<Role | 'new' | null>(null);
  if (!roles.data) return <Pending query={roles} what="the roles" />;
  return (
    <>
      <Block title={plural(usable(roles.data.roles).length, 'role')} end={<Button small icon={<Plus size={16} />} onClick={() => setOpen('new')}>Add a role</Button>}>
        <Table folds className="rules" label="Roles"><thead><tr><th>Role</th><th>May</th><th className="do"><span className="sr">Change it</span></th></tr></thead><tbody>{usable(roles.data.roles).map((r) => <tr key={r.id}><td><strong>{r.name}</strong></td>
          <td className="quiet">{r.id === 'admin' ? 'Everything' : `${r.permissions.slice(0, 5).map((p, i) => (i ? (MAY[p] || p).replace(/^./, (c) => c.toLowerCase()) : MAY[p] || p)).join(', ')}${r.permissions.length > 5 ? `, and ${r.permissions.length - 5} more` : ''}` || 'Nothing yet'}</td>
          <td className="do"><Button small aria-label={`${r.id === 'admin' ? 'Look at' : 'Change'} ${r.name}`} onClick={() => setOpen(r)}>{r.id === 'admin' ? 'Look' : 'Change'}</Button></td></tr>)}</tbody></Table>
      </Block>
      {open ? <EditRole role={open === 'new' ? null : open} all={roles.data.permissions} close={() => setOpen(null)} /> : null}
    </>
  );
}
function EditRole({ role, all, close }: { role: Role | null; all: string[]; close: () => void }) {
  const [name, setName] = useState(role?.name || ''), [on, setOn] = useState(new Set(role?.permissions || ['app.access'])), run = useDo(), fixed = role?.id === 'admin';
  const id = role?.id || name.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
  const send = useSend((body: object) => put(`/api/admin/roles/${id}`, body), 'roles', 'people', 'audit', 'session');
  const save = async () => { if (await run(() => send.mutateAsync({ name: name.trim(), permissions: all.filter((p) => on.has(p)), revision: role?.revision ?? null }), `${name.trim()} is saved.`)) close(); };
  return (
    <Sheet title={role ? role.name : 'Add a role'} close={close} foot={fixed ? null : <Button look="main" disabled={!name.trim() || !id} busy={send.isPending} onClick={save}>Save the role</Button>}>
      {fixed ? <Note><p>An administrator may do everything. This role cannot be changed.</p></Note> : <Field label="Name"><input className="input" maxLength={60} value={name} onChange={(e) => setName(e.target.value)} /></Field>}
      <fieldset className="form"><legend className="sr">Permissions</legend>{all.map((p) => <Switch key={p} label={MAY[p] || p} disabled={fixed} on={on.has(p)} set={(yes) => { const next = new Set(on); if (yes) next.add(p); else next.delete(p); setOn(next); }} />)}</fieldset>
    </Sheet>
  );
}
