import { LogOut, Menu as MenuIcon, MessageCircle, Settings as Cog } from 'lucide-react';
import { useCallback, useEffect, useRef } from 'react';
import { Link, Redirect, Route, Switch, useLocation, useSearchParams } from 'wouter';
import { can, client, mayConnect, useNumbers, useSession, useWorkspace } from './lib/data.ts';
import { dockChat, useOpen } from './lib/open.ts';
import { arrive, feelPresses } from './lib/motion.ts';
import { AREAS, MOVED, homeOf, menuFor, nameOf } from './lib/pages.ts';
import type { Place } from './lib/pages.ts';
import { followLook, inApp, usePhone } from './lib/phone.ts';
import type { Session, User } from './lib/types.ts';
import { Block, PageHead, Tile } from './ui/blocks.tsx';
import { Button, IconButton, OverPage, Pending, Sheet, useOver } from './ui/kit.tsx';
import { Changes } from './views/changes.tsx';
import { ConnectSheet } from './views/connect.tsx';
import { AreaPage } from './views/numbers/index.tsx';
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
  useEffect(feelPresses, []);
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
  const menu = menuFor(session), places = menu.flatMap((g) => g.places), here = (to: string) => (to === '/' ? path === '/' : path === to || path.startsWith(`${to}/`));
  const inside = (p: Place) => (p.tabs || [p]).some((t) => here(t.to)), openIn = places.find((p) => p.under && here(p.to))?.under;
  const area = AREAS.find((a) => here(`/${a.id}`)), part = area?.parts.find((p) => path === `/${area.id}/${p.id}`) || area?.parts[0];
  useTitle(area && part ? nameOf(area, part) : places.flatMap((p) => p.tabs || [p]).find((p) => here(p.to))?.label);
  useFreshPage();
  const first = useRef(true);
  // a new page starts at its top, and a screen reader goes on from there
  useEffect(() => {
    if (first.current) { first.current = false; return; }
    scrollTo(0, 0);
    document.getElementById('main')?.focus({ preventScroll: true });
    arrive(document.getElementById('main'));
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
  // the menu can be longer than the screen: the open page's place is always in sight
  useEffect(() => { document.querySelector('.rail-places [aria-current]')?.scrollIntoView?.({ block: 'nearest' }); }, [path]);
  const item = (p: Place) => <Link key={p.to} href={p.to} title={p.about} className={p.under ? 'inner' : undefined} aria-current={inside(p) ? 'page' : undefined}><Sign of={p} /><span>{p.label}</span></Link>;
  // a phone's bar has room for four and the menu: the portals first, then whatever this person may see
  const bar = [...places.filter((p) => p.quick), ...places.filter((p) => !p.quick)].slice(0, 4);
  return (
    <div className="shell">
      <a className="skip" href="#main">Skip to the page</a>
      <nav className="rail" aria-label="Pages">
        <Link href={homeOf(session)} className="mark"><img src="/favicon.svg" alt="" width={28} height={28} />eDots</Link>
        <div className="rail-places">{menu.filter((g) => g.places.some((p) => p.to !== '/settings')).map((g) => <div key={g.title} role="group" aria-label={g.title || undefined}>{g.title ? <h2>{g.title}</h2> : null}{g.places.filter((p) => p.to !== '/settings' && (!p.under || p.under === openIn || here(p.under))).map(item)}</div>)}</div>
        <div className="rail-end">
          {chat ? <Button icon={<MessageCircle size={18} />} onClick={talk}>Ask eDots <kbd>Ctrl K</kbd></Button> : null}
          {session.user ? <div className="who"><p><strong>{session.user.name}</strong><span className="faint">{session.user.roleName}</span></p><Link href="/settings" title="Settings" className="btn btn-icon" aria-current={here('/settings') ? 'page' : undefined}><Cog size={20} aria-hidden /><span className="sr">Settings</span></Link><IconButton label="Sign out" onClick={signOut}><LogOut size={20} /></IconButton></div> : <Link href="/sign-in" className="btn btn-line">Sign in</Link>}
        </div>
      </nav>
      <main id="main" tabIndex={-1}>
        <Offline />
        <NewerApp />
        <Switch>
          {/* the addresses of before, in Telegram messages and bookmarks */}
          <Route path="/numbers/:topic?">{({ topic }) => <Redirect to={MOVED[topic || ''] || '/sale'} replace />}</Route>
          {AREAS.map((a) => <Route key={a.id} path={`/${a.id}/:part?`}>{(at) => <AreaPage area={a} part={at.part} />}</Route>)}
          <Route path="/more"><Menu menu={menu} me={session.user} /></Route>
          <Route path="/sign-in">{session.user ? <Redirect to="/" replace /> : <SignIn inside />}</Route>
          {/* a Telegram link opens the numbers, whatever address it came to */}
          {session.link ? <Route><Redirect to={homeOf(session)} replace /></Route> : null}
          <Route path="/"><Today /></Route>
          <Route path="/workings"><Workings /></Route>
          <Route path="/schedule"><Schedule /></Route>
          <Route path="/changes"><Changes /></Route>
          <Route path="/settings/:part?">{({ part }) => <Settings part={part} />}</Route>
          <Route><Redirect to="/" replace /></Route>
        </Switch>
      </main>
      <nav className="bar" aria-label="Pages">
        {bar.map(item)}
        <Link href="/more" aria-current={bar.some(inside) ? undefined : 'page'}><MenuIcon size={20} aria-hidden /><span>Menu</span></Link>
      </nav>
      {params.get('run') ? <RunSheet key={params.get('run')} id={params.get('run')!} close={() => open()} />
        : params.get('working') ? <WorkingSheet key={params.get('working')} action={params.get('working')!} close={() => open()} />
        : params.get('connect') && mayConnect(session.user) ? <ConnectSheet key={params.get('connect')} id={params.get('connect')!} close={() => open()} />
        : params.get('ask') && chat ? <Sheet title="eDots" close={() => open()}><Thread focus /></Sheet> : null}
    </div>
  );
}

/** What a place looks like in the menu: a portal's logo, else an icon. */
const Sign = ({ of: { portal, icon: Icon } }: { of: Place }) => (portal ? <Tile of={portal} /> : Icon ? <Icon size={20} aria-hidden /> : null);

/** On a phone: the whole menu. */
const Menu = ({ menu, me }: { menu: ReturnType<typeof menuFor>; me?: User }) => (
  <div className="page menu">
    <PageHead title="Menu" />
    {menu.map((g) => <Block key={g.title} title={g.title || 'Start'}><ul className="lines">{g.places.map((p) => <li key={p.to}><Link href={p.to} className={p.under ? 'row-link inner' : 'row-link'}><Sign of={p} /><span><strong>{p.label}</strong></span></Link></li>)}</ul></Block>)}
    {me ? <Block title={me.name} sub={me.roleName} end={<Button look="stop" icon={<LogOut size={18} />} onClick={signOut}>Sign out</Button>} /> : <Block title="Not signed in" sub="A Telegram link shows the numbers only" end={<Link href="/sign-in" className="btn btn-line">Sign in</Link>} />}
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
