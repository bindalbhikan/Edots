// Connect: a portal login is made new. The portal's own sign-in page opens in a window, the person signs in there, and eDots
// takes that login over and tries it. A login that eDots makes itself, from a saved ID and password, is tried again.
import { Check, Copy, Download, RotateCcw } from 'lucide-react';
import { useCallback, useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { post, sentence } from '../lib/api.ts';
import { ADDON, isTried, signIn, stoppedBy, wayIn } from '../lib/connect.ts';
import type { Way } from '../lib/connect.ts';
import { can, checkLogin, runAgain, saveSecret, useGithub, useLogins, useMe, useSend, useWorkspace } from '../lib/data.ts';
import { plainName } from '../lib/names.ts';
import { pressedConnect } from '../lib/open.ts';
import { inApp } from '../lib/phone.ts';
import type { Login, Run } from '../lib/types.ts';
import { Button, Field, Note, Pending, Sheet, State, Waiting, useDo, useNow } from '../ui/kit.tsx';

export function ConnectSheet({ id, close }: { id: string; close: () => void }) {
  const live = useLogins(true), login = live.data?.logins.find((l) => l.id === id);
  if (!login) return <Sheet title="Connect" close={close}>{live.data ? <p>eDots does not know this login. Close this and choose one from the list.</p> : <Pending query={live} what="this login" />}</Sheet>;
  const One = login.window ? InWindow : ByItself;
  return <One key={login.id} login={login} all={live.data!.logins} close={close} />;
}
type Parts = { login: Login; all: Login[]; close: () => void };

type Step = 'look' | Way | 'open' | 'saving' | 'closed' | 'failed' | 'trying';
function InWindow({ login, all, close }: Parts) {
  const [step, setStep] = useState<Step>('look'), [why, setWhy] = useState(''), [saved, setSaved] = useState<Asked & { name: string; seller: string }>(), stop = useRef<() => void>(undefined);
  const save = useSend((made: { seller: string; cookies: object[] }) => post<{ id: string; name: string; seller: string }>(`/api/edots/connectors/${login.id}/session`, { ...made, from: inApp() ? 'phone' : 'chrome' }), 'connections', 'workspace', 'audit');
  const now = useRef({ all, save, portal: login.window! }), [pressed] = useState(() => pressedConnect(login.id));
  now.current = { all, save, portal: login.window! };
  const start = useCallback(() => {
    setStep('open');
    stop.current = signIn(now.current.portal, async (said) => {
      if (said.at === 'open') return;
      if (said.at !== 'in') { setWhy(said.at === 'failed' ? said.why : ''); setStep(said.at); return; }
      setStep('saving');
      try {
        const r = await now.current.save.mutateAsync({ seller: said.seller, cookies: said.cookies });
        setSaved({ ...r, before: now.current.all.find((l) => l.id === r.id)?.checked ?? 0, at: Date.now() });
        setStep('trying');
      } catch (error) { setWhy(sentence(error)); setStep('failed'); }
    });
  }, []);
  useEffect(() => {
    let gone = false;
    wayIn().then((way) => { if (gone) return; if (way === 'ready' && pressed) start(); else setStep(way); });
    return () => { gone = true; stop.current?.(); };         // closing this closes the portal's window too
  }, [pressed, start]);

  const again = <Button look="main" onClick={start}>Open the sign-in window</Button>;
  const shown: Record<Step, [ReactNode, ReactNode]> = {
    look: [<Waiting>Looking for the add-on</Waiting>, null],
    missing: [<AddIt />, null], old: [<RenewIt />, null], private: [<AllowIt />, null],
    phone: [<Note><p>A phone's browser cannot take over a login. Press Connect in the eDots app on this phone, or in Chrome on a computer.</p></Note>, null],
    other: [<Note><p>This works in Chrome and Edge on a computer. Open this page there and press Connect.</p></Note>, null],
    ready: [<><p>The sign-in page of the portal opens in a window of its own. Sign in there as <strong>{login.name}</strong>; the window closes by itself when you are in.</p><Mine /></>, again],
    open: [<><Waiting>Waiting for you to sign in</Waiting><p>A window with the portal's sign-in page is open. Sign in there as <strong>{login.name}</strong>. It closes by itself when you are in.</p><Mine /></>, <Button onClick={close}>Cancel</Button>],
    saving: [<Waiting>You are in. Saving the login</Waiting>, null],
    closed: [<p>The window was closed before the sign-in was done. Nothing has changed.</p>, again],
    failed: [<Note tone="bad"><p>{why || 'The sign-in did not work.'}</p></Note>, again],
    trying: [saved ? <>{saved.id !== login.id ? <Note tone="warn"><p>You signed in as <strong>{saved.name}</strong>, so that is the login that was made new. {login.name} still needs its own.</p></Note> : null}
      <Verdict asked={saved} all={all} again={start} said={/^\d+$/.test(saved.seller) ? `You are signed in as seller ${saved.seller}. ` : ''} /></> : null, saved && saved.id !== login.id ? <Button onClick={start}>Sign in as {login.name}</Button> : <Button onClick={close}>Close</Button>],
  };
  const [body, foot] = shown[step];
  return <Sheet title={`Connect ${login.name}`} sub={<StateOf login={login} />} close={close} foot={foot}><div className="connect">{body}</div></Sheet>;
}
const Mine = () => <p className="quiet">You type your ID and password on the portal's own page. eDots does not see them; it only gets the login that comes out.</p>;

function ByItself({ login, all, close }: Parts) {
  const look = useSend(checkLogin, 'connections', 'audit'), [asked, setAsked] = useState<Asked>(), [why, setWhy] = useState(''), may = can(useMe(), 'agent.manage'), [writing, setWriting] = useState(false);
  const send = useRef(look.mutateAsync); send.current = look.mutateAsync;
  const start = useCallback((before: number) => { setWhy(''); send.current(login.id).then(() => setAsked({ id: login.id, before, at: Date.now() }), (error: unknown) => setWhy(sentence(error))); }, [login.id]);
  // with a saved ID and password the press is enough; the others say first what to do
  const first = useRef(useState(() => pressedConnect(login.id) && Boolean(login.secrets))[0]), checked = useRef(login.checked);
  useEffect(() => { if (first.current) { first.current = false; start(checked.current); } }, [start]);
  if (writing) return <NewPassword login={login} close={close} saved={() => { setWriting(false); setAsked(undefined); start(login.checked); }} />;
  return (
    <Sheet title={`Connect ${login.name}`} sub={<StateOf login={login} />} close={close} foot={asked ? <Button onClick={close}>Close</Button> : <Button look="main" busy={look.isPending} onClick={() => start(login.checked)}>{login.secrets ? 'Sign in now' : 'Check again'}</Button>}>
      <div className="connect">
        {why ? <Note tone="bad"><p>{why}</p></Note> : null}
        {asked ? <Verdict asked={asked} all={all} again={() => start(login.checked)} said="" /> : (
          <><p>{login.secrets ? `eDots signs in to ${login.name} by itself, with the ID and password it has saved.` : login.state === 'info' ? login.detail.replace(/^\w/, (c) => c.toUpperCase()) : `eDots gets the login of ${login.name} from somewhere else.`}</p>
            {login.state !== 'ok' && login.state !== 'info' ? <Wrong login={login} /> : null}</>
        )}
        {login.secrets && may ? <p>Has the password changed? <button type="button" className="link" onClick={() => setWriting(true)}>Save the new ID or password</button></p> : null}
      </div>
    </Sheet>
  );
}
/** A new ID or password for a login that eDots makes itself: locked here, saved on GitHub, and tried at once. */
function NewPassword({ login, close, saved }: { login: Login; close: () => void; saved: () => void }) {
  const github = useGithub(), [typed, setTyped] = useState<Record<string, string>>({}), [why, setWhy] = useState('');
  const save = useSend(async (names: string[]) => { for (const name of names) await saveSecret({ name, value: typed[name].trim(), key: github.data!.key }); }, 'github', 'audit');
  const names = github.data?.groups.flatMap((g) => g.names).filter((n) => login.secrets!.includes(n.name) && (n.set || !/_OTP$/.test(n.name))) || [], filled = names.filter((n) => typed[n.name]?.trim()).map((n) => n.name);
  const go = () => { if (filled.length) { setWhy(''); save.mutateAsync(filled).then(saved, (error: unknown) => setWhy(sentence(error))); } };
  return (
    <Sheet title={`New password for ${login.name}`} close={close} foot={<Button look="main" disabled={!filled.length} busy={save.isPending} onClick={go}>Save and sign in</Button>}>
      {!github.data ? <Pending query={github} what="the saved login" /> : github.data.refused.includes('secrets') || !github.data.key
        ? <Note tone="warn"><p>GitHub does not let eDots change this yet. Open Settings, GitHub keys: it says there how to allow it, once.</p></Note> : (
          <form className="form" onSubmit={(e) => { e.preventDefault(); go(); }}>
            {why ? <Note tone="bad"><p>{why}</p></Note> : null}
            <p>Type only what has changed. The rest stays as it is.</p>
            {names.map((n) => <Field key={n.name} label={n.about}><input className="input" type={/PASSWORD|OTP/.test(n.name) ? 'password' : 'text'} autoComplete="new-password" spellCheck={false} value={typed[n.name] || ''} onChange={(e) => setTyped({ ...typed, [n.name]: e.target.value })} /></Field>)}
            <p className="quiet">It is locked in this browser. Only GitHub, where the workings run, can open it.</p>
            <button type="submit" hidden />
          </form>
        )}
    </Sheet>
  );
}
const Wrong = ({ login }: { login: Login }) => <Note tone="bad"><p><strong>{login.detail || 'The login does not work.'}</strong></p>{login.todo && !login.window ? <p>{login.todo}</p> : null}</Note>;

interface Asked { id: string; before: number; at: number }
/** The login check tries the new login; its answer is the only thing that counts as connected. */
function Verdict({ asked, all, again, said }: { asked: Asked; all: Login[]; again: () => void; said: string }) {
  const login = all.find((l) => l.id === asked.id), now = useNow(5000);
  if (!login || login.checked === asked.before) {
    return now - asked.at < 4 * 60_000 ? <><Waiting>eDots tries the login</Waiting><p>{said}This takes about a minute. You can close this; the list shows how it went.</p></>
      : <><Note tone="warn"><p>The check has not answered yet. GitHub, where it runs, may be busy.</p></Note><div><Button small onClick={again}>Try again</Button></div></>;
  }
  if (login.state === 'ok' || login.state === 'soon' || login.state === 'info') return <><p className="connected"><State of="done">{login.name} is connected</State></p><Stopped login={login} /></>;
  return <><Wrong login={login} /><div><Button small icon={<RotateCcw size={16} />} onClick={again}>Try again</Button></div></>;
}

/** The workings that stopped because of this login: one press each, now that it works again. */
function Stopped({ login }: { login: Login }) {
  const ws = useWorkspace().data, me = useMe(), send = useSend(runAgain, 'workspace', 'steps'), run = useDo(), [done, setDone] = useState<string[]>([]);
  const all: Run[] = ws && can(me, 'workflows.run') ? ws.workflows.filter((w) => w.status === 'failed').flatMap((w) => ws.runs.find((r) => r.workflow === w.name && r.controllable) || []).filter((r) => stoppedBy({ name: login.name, state: 'ended' }, r)) : [];
  if (!all.length) return <p>Every working that needs it uses the new login from its next run.</p>;
  return (
    <><p>{all.length === 1 ? 'One working' : `${all.length} workings`} stopped because of it. Run {all.length === 1 ? 'it' : 'them'} again now?</p>
      <ul className="lines">{all.map((r) => <li key={r.id}><strong>{plainName(r.workflow)}</strong><Button small disabled={done.includes(r.id)} busy={send.isPending && send.variables === r.id}
        onClick={() => run(() => send.mutateAsync(r.id).then(() => setDone((d) => [...d, r.id])), `${plainName(r.workflow)} is starting again.`)}>{done.includes(r.id) ? 'Started' : 'Run again'}</Button></li>)}</ul></>
  );
}

/** Connected, signed out ...: the words for how the login check found a login. */
export function StateOf({ login }: { login: Pick<Login, 'state' | 'checked' | 'connected'> }) {
  const now = useNow();
  if (isTried(login, now)) return <State of="running">Being tried</State>;
  const [of, word] = { ok: ['done', 'Connected'], soon: ['asks', 'Runs out soon'], ended: ['failed', 'Signed out'], unsure: ['asks', 'Could not be checked'], info: ['done', 'Signs in by itself'] }[login.state];
  return <State of={of}>{word}</State>;
}

// ------------------------------------------------------------------ the add-on, once per computer

const edge = () => /Edg\//.test(navigator.userAgent), place = () => `${edge() ? 'edge' : 'chrome'}://extensions`, hidden = () => (edge() ? 'Allow in InPrivate' : 'Allow in Incognito');
function Address({ of }: { of: string }) {
  const [copied, setCopied] = useState(false);
  return <><code className="token">{of}</code><div><Button small icon={copied ? <Check size={16} /> : <Copy size={16} />} onClick={() => navigator.clipboard.writeText(of).then(() => setCopied(true), () => undefined)}>{copied ? 'Copied' : 'Copy the address'}</Button></div></>;
}
const Ready = ({ children }: { children: ReactNode }) => <div><Button look="main" onClick={() => location.reload()}>{children}</Button></div>;
const AddIt = () => (
  <>
    <p>This computer needs a small eDots add-on once. After that, Connect opens the portal's sign-in window right away.</p>
    <ol className="how">
      <li><strong>Download the add-on and unpack it</strong><span className="quiet">Open the downloaded file and choose Extract all. Keep the folder where it is: the browser reads the add-on from there.</span>
        <div><a className="btn btn-line btn-small" href="/connect.zip" download><Download size={16} aria-hidden />Download the add-on</a></div></li>
      <li><strong>Open this address in a new tab</strong><Address of={place()} /><span className="quiet">Switch on Developer mode there and leave it on.</span></li>
      <li><strong>Press Load unpacked and choose the folder</strong><span className="quiet">It is called eDots-Connect.</span></li>
      <li><strong>Press Details on eDots Connect and switch on {hidden()}</strong><span className="quiet">Then a sign-in for eDots never mixes with your own login in this browser.</span></li>
      <li><strong>Come back here</strong><Ready>I have added it</Ready></li>
    </ol>
  </>
);
const RenewIt = () => (
  <>
    <p>The eDots add-on on this computer is an older one that cannot take over this login. Replace it once.</p>
    <ol className="how">
      <li><strong>Download the new one and unpack it</strong><span className="quiet">Open the downloaded file and choose Extract all.</span>
        <div><a className="btn btn-line btn-small" href="/connect.zip" download><Download size={16} aria-hidden />Download the add-on</a></div></li>
      <li><strong>Open this address in a new tab</strong><Address of={place()} /></li>
      <li><strong>Press Load unpacked and choose the new folder</strong><span className="quiet">It takes the place of the old one, and its switches stay as they are.</span></li>
      <li><strong>Come back here</strong><Ready>I have replaced it</Ready></li>
    </ol>
  </>
);
const AllowIt = () => (
  <>
    <p>The add-on is there. One switch is still off.</p>
    <ol className="how">
      <li><strong>Open this address in a new tab</strong><Address of={`${place()}/?id=${ADDON}`} /></li>
      <li><strong>Switch on {hidden()}</strong><span className="quiet">Then a sign-in for eDots never mixes with your own login in this browser.</span></li>
      <li><strong>Come back here</strong><Ready>It is on</Ready></li>
    </ol>
  </>
);
