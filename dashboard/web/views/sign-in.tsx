import { Eye, EyeOff } from 'lucide-react';
import { useState } from 'react';
import type { FormEvent } from 'react';
import { post, remove, sentence } from '../lib/api.ts';
import { become, useSend } from '../lib/data.ts';
import type { Session, User } from '../lib/types.ts';
import { Button, Field, IconButton, Note } from '../ui/kit.tsx';

export async function signOut() {
  await remove('/api/session').catch(() => undefined);
  become(null);
}

export function SignIn({ inside }: { inside?: boolean }) {
  const [username, setUsername] = useState(''), [password, setPassword] = useState(''), [seen, setSeen] = useState(false);
  const enter = useSend(() => post<Session>('/api/session', { username: username.trim(), password }));
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const session = await enter.mutateAsync(undefined).catch(() => null);
    if (session) become(session);
  };
  const form = (
    <form className="door" onSubmit={submit}>
      <img src="/favicon.svg" alt="" width={48} height={48} />
      <div><h1>eDots</h1><p className="quiet">Sign in with your eDots app username and password.</p></div>
      <Field label="Username"><input className="input" name="username" autoComplete="username" autoCapitalize="none" spellCheck={false} required autoFocus value={username} onChange={(e) => setUsername(e.target.value)} /></Field>
      <Field label="Password">
        <div className="with-end"><input className="input" name="password" type={seen ? 'text' : 'password'} autoComplete="current-password" required value={password} onChange={(e) => setPassword(e.target.value)} />
          <IconButton label={seen ? 'Hide the password' : 'Show the password'} onClick={() => setSeen(!seen)}>{seen ? <EyeOff size={20} /> : <Eye size={20} />}</IconButton></div>
      </Field>
      {enter.error ? <Note tone="bad"><p role="alert">{sentence(enter.error)}</p></Note> : null}
      <Button type="submit" look="main" busy={enter.isPending}>Sign in</Button>
      <p className="faint"><small>You stay signed in on this device. To see only the numbers, send /dashboard to the Telegram bot and tap Numbers only.</small></p>
    </form>
  );
  return inside ? <div className="page">{form}</div> : <main className="alone">{form}</main>;
}

export const WaitingForRole = ({ user }: { user: User }) => (
  <main className="alone"><div className="door">
    <img src="/favicon.svg" alt="" width={48} height={48} />
    <h1>{user.status === 'disabled' ? 'This account is switched off' : 'Almost there'}</h1>
    <p className="quiet">{user.status === 'disabled' ? 'Ask an administrator to switch it on again.' : `You are signed in as ${user.name}. An administrator still has to give you a role; then this page opens by itself.`}</p>
    <Button onClick={signOut}>Sign out</Button>
  </div></main>
);
