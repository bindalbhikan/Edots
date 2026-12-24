import { Eye, EyeOff } from 'lucide-react';
import { useState } from 'react';
import type { FormEvent } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Link } from 'wouter';
import { get, post, remove, sentence } from '../lib/api.ts';
import { become, useSend } from '../lib/data.ts';
import { inApp } from '../lib/phone.ts';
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
      {inside ? null : <p className="other-ways"><Link href="/new-account">Ask for an account</Link>{inApp() ? <Link href="/sms">Only pass on this phone's SMS</Link> : null}</p>}
      <p className="faint"><small>You stay signed in on this device. To see only the numbers, send /dashboard to the Telegram bot and tap Numbers only.</small></p>
    </form>
  );
  return inside ? <div className="page">{form}</div> : <main className="alone">{form}</main>;
}

/** A new account: it waits until an administrator gives it a role. While eDots has no administrator yet, this makes the first
    one, with the setup code. */
export function AskForAccount() {
  const first = useQuery({ queryKey: ['session', 'setup'], queryFn: () => get<{ needed: boolean }>('/api/account'), staleTime: Infinity }).data?.needed;
  const [typed, setTyped] = useState({ code: '', name: '', username: '', password: '' }), put = (key: keyof typeof typed) => ({ value: typed[key], onChange: (e: { target: { value: string } }) => setTyped({ ...typed, [key]: e.target.value }) });
  const make = useSend(async () => {
    const username = typed.username.trim(), { code, ...account } = typed;
    await post('/api/account', { ...account, username, ...(first ? { code } : {}) });
    return post<Session>('/api/session', { username, password: typed.password });
  });
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const session = await make.mutateAsync(undefined).catch(() => null);
    if (session) { history.replaceState(null, '', '/'); become(session); }
  };
  return (
    <main className="alone"><form className="door" onSubmit={submit}>
      <img src="/favicon.svg" alt="" width={48} height={48} />
      <div><h1>{first ? 'Set up eDots' : 'Ask for an account'}</h1><p className="quiet">{first ? 'Make the first administrator: type the setup code you were given, then choose your own username and password.' : 'An administrator lets new accounts in before they can open eDots.'}</p></div>
      {first ? <Field label="Setup code"><input className="input" required autoComplete="off" autoCapitalize="none" spellCheck={false} {...put('code')} /></Field> : null}
      <Field label="Your name"><input className="input" required minLength={2} maxLength={80} autoComplete="name" {...put('name')} /></Field>
      <Field label="Username" hint="3 to 30 letters, digits, dots or underscores."><input className="input" required pattern="[A-Za-z0-9_.]{3,30}" autoComplete="username" autoCapitalize="none" spellCheck={false} {...put('username')} /></Field>
      <Field label="Password" hint="At least 8 characters."><input className="input" type="password" required minLength={8} maxLength={128} autoComplete="new-password" {...put('password')} /></Field>
      {make.error ? <Note tone="bad"><p role="alert">{sentence(make.error)}</p></Note> : null}
      <Button type="submit" look="main" busy={make.isPending}>{first ? 'Set up' : 'Ask for it'}</Button>
      <p className="other-ways"><Link href="/sign-in">I have an account</Link></p>
    </form></main>
  );
}

export const WaitingForRole = ({ user }: { user: User }) => (
  <main className="alone"><div className="door">
    <img src="/favicon.svg" alt="" width={48} height={48} />
    <h1>{user.status === 'disabled' ? 'This account is switched off' : 'Almost there'}</h1>
    <p className="quiet">{user.status === 'disabled' ? 'Ask an administrator to switch it on again.' : `You are signed in as ${user.name}. An administrator still has to give you a role; then this page opens by itself.`}</p>
    <Button onClick={signOut}>Sign out</Button>
  </div></main>
);
