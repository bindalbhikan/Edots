import { Ellipsis, LogOut, MessageCircle } from 'lucide-react';
import { useCallback, useEffect, useRef } from 'react';
import type { ReactNode } from 'react';
import { Link, Redirect, Route, Switch, useLocation, useSearchParams } from 'wouter';
import { can, client, mayConnect, useNumbers, useSession, useWorkspace } from './lib/data.ts';
import { dockChat, useOpen } from './lib/open.ts';
import { NAV, settingsFor } from './lib/pages.ts';
import { followLook, inApp, usePhone } from './lib/phone.ts';
import type { Session, User } from './lib/types.ts';
import { Block, PageHead } from './ui/blocks.tsx';
import { Button, IconButton, OverPage, Pending, Sheet, useOver } from './ui/kit.tsx';
import { Changes } from './views/changes.tsx';
import { ConnectSheet } from './views/connect.tsx';
import { Numbers } from './views/numbers/index.tsx';
import { NewerApp, SmsOnly } from './views/phone.tsx';
import { RunSheet } from './views/run.tsx';
import { Schedule } from './views/schedule.tsx';
import { Settings } from './views/settings/index.tsx';
import { AskForAccount, SignIn, WaitingForRole, signOut } from './views/sign-in.tsx';
import { Thread } from './views/thread.tsx';
import { Today, useNeeds } from './views/today.tsx';
import { WorkingSheet, Workings } from './views/workings.tsx';

export function App() {
  return <OverPage><Door /></OverPage>;
}

function Door() {
  const session = useSession(), phone = usePhone(), [path] = useLocation();
  useEffect(followLook, []);
  if (session.data === undefined) return <main className="alone"><Pending query={session} what="eDots" /></main>;
  if (!session.data) {
    // nobody signed in: a phone that passes on its SMS opens with that, and never when someone is
    if (inApp() && phone.data === undefined && !phone.error) return <main className="alone"><Pending query={phone} what="this phone" /></main>;
    if (inApp() && (path === '/sms' || (phone.data?.sms.on && !['/sign-in', '/new-account'].includes(path)))) return <SmsOnly />;
    return path === '/new-account' ? <AskForAccount /> : <SignIn />;
  }
  if (session.data.user && !can(session.data.user, 'app.access')) return <WaitingForRole user={session.data.user} />;
  return <Shell session={session.data} />;
}

function Shell({ session }: { session: Session }) {
  const [path] = useLocation(), open = useOpen(), [params] = useSearchParams(), chat = can(session.user, 'agent.chat');
  const pages = NAV.filter((p) => p.may(session)), here = (to: string) => (to === '/' ? path === '/' : path === to || path.startsWith(`${to}/`));
  useTitle(pages.find((p) => here(p.to))?.label);
  useFreshPage();
  const first = useRef(true);
  // a new page starts at its top, and a screen reader goes on from there
  useEffect(() => {
    if (first.current) { first.current = false; return; }
    scrollTo(0, 0);
    document.getElementById('main')?.focus({ preventScroll: true });
  }, [path]);
  // to the conversation: the one beside Today where there is room for it, else the panel over the page
  const talk = useCallback(() => {
    const box = document.querySelector<HTMLTextAreaElement>('.docked textarea');
    if (box?.offsetParent) box.focus();
    else if (path === '/' && window.matchMedia?.('(min-width: 73.5rem)').matches) dockChat(true);
    else open({ ask: '1' });
  }, [path, open]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k' && chat) {
        e.preventDefault();
        talk();
      }
    };
    addEventListener('keydown', key);
    return () => removeEventListener('keydown', key);
  }, [chat, talk]);
  const item = ({ to, label, icon: Icon }: (typeof NAV)[number], extra?: ReactNode) => (
    <Link key={to} href={to} aria-current={here(to) ? 'page' : undefined}><Icon size={20} aria-hidden /><span>{label}</span>{extra}</Link>
  );
  const bar = pages.length > 5 ? pages.filter((p) => !['/schedule', '/settings'].includes(p.to)) : pages;
  return (
    <div className="shell">
      <a className="skip" href="#main">Skip to the page</a>
      <nav className="rail" aria-label="Pages">
        <Link href={pages[0]?.to || '/numbers'} className="mark"><img src="/favicon.svg" alt="" width={28} height={28} />eDots</Link>
        {pages.map((p) => item(p))}
        <div className="rail-end">
          {chat ? <Button icon={<MessageCircle size={18} />} onClick={talk}>Ask eDots <kbd>Ctrl K</kbd></Button> : null}
          {session.user ? <div className="who"><p><strong>{session.user.name}</strong><span className="faint">{session.user.roleName}</span></p><IconButton label="Sign out" onClick={signOut}><LogOut size={20} /></IconButton></div> : <Link href="/sign-in" className="btn btn-line">Sign in</Link>}
        </div>
      </nav>
      <main id="main" tabIndex={-1}>
        <Offline />
        <NewerApp />
        <Switch>
          {/* a Telegram link opens the numbers, whatever address it came to */}
          {session.link && !/^\/(numbers|sign-in)(\/|$)/.test(path) ? <Route><Redirect to="/numbers" replace /></Route> : null}
          <Route path="/"><Today /></Route>
          <Route path="/numbers/:topic?">{({ topic }) => <Numbers topic={topic} />}</Route>
          <Route path="/workings"><Workings /></Route>
          <Route path="/schedule"><Schedule /></Route>
          <Route path="/changes"><Changes /></Route>
          <Route path="/settings/:part?">{({ part }) => <Settings part={part} />}</Route>
          <Route path="/more"><More pages={pages} me={session.user} /></Route>
          <Route path="/sign-in">{session.user ? <Redirect to="/" replace /> : <SignIn inside />}</Route>
          <Route><Redirect to="/" replace /></Route>
        </Switch>
      </main>
      <nav className="bar" aria-label="Pages">
        {bar.map((p) => item(p))}
        {bar.length < pages.length ? <Link href="/more" aria-current={['/more', '/schedule', '/settings'].some(here) ? 'page' : undefined}><Ellipsis size={20} aria-hidden /><span>More</span></Link> : null}
      </nav>
      {params.get('run') ? <RunSheet key={params.get('run')} id={params.get('run')!} close={() => open()} />
        : params.get('working') ? <WorkingSheet key={params.get('working')} action={params.get('working')!} close={() => open()} />
        : params.get('connect') && mayConnect(session.user) ? <ConnectSheet key={params.get('connect')} id={params.get('connect')!} close={() => open()} />
        : params.get('ask') && chat ? <Sheet title="eDots" close={() => open()}><Thread focus /></Sheet> : null}
    </div>
  );
}

/** On a phone: the pages that do not fit the bar. */
const More = ({ pages, me }: { pages: typeof NAV; me?: User }) => (
  <div className="page">
    <PageHead title="More" />
    {pages.some((p) => p.to === '/schedule') ? <Block title="Pages"><ul className="lines">{pages.filter((p) => p.to === '/schedule').map(({ to, label, icon: Icon }) => <li key={to}><Link href={to} className="row-link"><Icon size={20} aria-hidden /><strong>{label}</strong></Link></li>)}</ul></Block> : null}
    <Block title="Settings"><ul className="lines">{settingsFor(me).map((s) => <li key={s.id}><Link href={`/settings/${s.id}`} className="row-link"><span className="stack"><strong>{s.label}</strong><small className="quiet">{s.about}</small></span></Link></li>)}</ul></Block>
    {me ? <Block title={me.name} sub={me.roleName} end={<Button look="stop" icon={<LogOut size={18} />} onClick={signOut}>Sign out</Button>} /> : null}
  </div>
);

function useTitle(page = 'eDots') {
  const needs = useNeeds().list.length;
  useEffect(() => { document.title = `${needs ? `(${needs}) ` : ''}${page === 'eDots' ? '' : `${page} - `}eDots`; }, [page, needs]);
}

/** Said once, at the top, when the live data stopped coming: what is on the page is then the last known. */
function Offline() {
  const live = useWorkspace(), numbers = useNumbers(), gone = [live, numbers].find((q) => q.isError && q.data);
  return gone ? <p className="offline" role="status">These are the last known figures: eDots could not be reached. <Button look="text" small busy={gone.isFetching} onClick={() => client.refetchQueries({ type: 'active' })}>Try again</Button></p> : null;
}

/** After a change went live the open page is the old one: offered once, never forced on someone who is typing. */
function useFreshPage() {
  const { say } = useOver();
  useEffect(() => {
    let last = Date.now(), told = false;
    const look = async () => {
      if (document.hidden || told || Date.now() - last < 5 * 60_000) return;
      last = Date.now();
      const mine = document.querySelector<HTMLScriptElement>('script[type="module"][src]')?.getAttribute('src');
      const page = await fetch('/', { cache: 'no-cache' }).then((r) => (r.ok ? r.text() : '')).catch(() => '');
      if (!mine || !page || page.includes(mine)) return;
      told = true;
      say({ text: 'A newer version of this page is live.', act: { label: 'Reload', run: () => location.reload() } });
    };
    const timer = setInterval(look, 60_000);
    document.addEventListener('visibilitychange', look);
    return () => { clearInterval(timer); document.removeEventListener('visibilitychange', look); };
  }, [say]);
}
