// Signing in to a portal in the portal's own window. No web page can read another site's login; the eDots add-on for Chrome,
// which the person added once, can: it opens the window, waits until they are in, and hands the login over
// (web/public/connect/, docs/apps/portal-logins.md).
import { inApp, signInHere } from './phone.ts';
import type { Connection, LoginState, PortalWindow, Run } from './types.ts';

export const ADDON = 'hfgedkplniabniiloonebdgakgmpempo';      // its id, which the key in its manifest.json gives it
export const NEEDS = '1.1';                                    // the oldest one that can do it: 1.0 could not see Myntra's login
/** Whether add-on version a came before b: 1.9 before 1.10. */
export const before = (a: string, b: string) => { const [x, y] = [a, b].map((v) => v.split('.').map(Number)); return (x[0] - y[0] || (x[1] || 0) - (y[1] || 0)) < 0; };
export interface Cookie { name: string; value: string; domain: string; path: string; httpOnly: boolean; secure: boolean; expires: number | null }
export type Said = { at: 'open' } | { at: 'in'; seller: string; cookies: Cookie[] } | { at: 'closed' } | { at: 'failed'; why: string };

interface Hello { version?: string; allowed?: boolean }
interface Port { postMessage(what: object): void; disconnect(): void; onMessage: { addListener(one: (said: Said) => void): void }; onDisconnect: { addListener(one: () => void): void } }
interface Runtime { sendMessage(id: string, what: object, answer: (a?: Hello) => void): void; connect(id: string): Port; lastError?: unknown }
const runtime = () => (window as { chrome?: { runtime?: Runtime } }).chrome?.runtime;

/** What this browser can do: ready; private: the add-on may not open private windows yet; missing: it is not added (or was added
 *  after this page was opened); old: it is there, but too old; phone, other: a browser that takes no such add-on. */
export type Way = 'ready' | 'private' | 'missing' | 'old' | 'phone' | 'other';
export async function wayIn(): Promise<Way> {
  if (inApp()) return 'ready';                                 // the app opens the portal's page itself
  if (/Android|iPhone|iPad|Mobile/i.test(navigator.userAgent)) return 'phone';
  const there = runtime();
  if (!there?.sendMessage) return /Chrome\//.test(navigator.userAgent) ? 'missing' : 'other';
  const hello = await new Promise<Hello | undefined>((done) => {
    setTimeout(done, 2000);
    // reading lastError says that "nobody answered" is expected here
    try { there.sendMessage(ADDON, { do: 'hello' }, (a) => done(there.lastError ? undefined : a)); } catch { done(undefined); }
  });
  return !hello ? 'missing' : before(hello.version || '0', NEEDS) ? 'old' : hello.allowed ? 'ready' : 'private';
}

/** Opens the portal's sign-in window and tells how it goes; the last word is in, closed or failed. Returns how to stop it,
 *  which also closes the window. */
export function signIn(portal: PortalWindow, tell: (said: Said) => void) {
  if (inApp()) return signInHere(portal, tell);
  const port = runtime()!.connect(ADDON);
  let over = false;
  // the add-on sleeps when it hears nothing for half a minute
  const beat = setInterval(() => port.postMessage({ do: 'still here' }), 20_000);
  const end = () => { over = true; clearInterval(beat); };
  port.onMessage.addListener((said) => { if (over) return; if (said.at !== 'open') end(); tell(said); });
  port.onDisconnect.addListener(() => { if (over) return; end(); tell({ at: 'failed', why: 'The add-on stopped before the sign-in was done.' }); });
  port.postMessage({ do: 'sign-in', portal });
  return () => { if (over) return; end(); port.disconnect(); };
}

/** The new login is saved and the check that tries it has not answered yet. */
export const isTried = (l: { checked: number; connected: number }, now: number) => l.connected > l.checked && now - l.connected < 5 * 60_000;

// the kinds of a portal's login that go by the same name: "Myntra MAIN" is not what "Myntra API MAIN" or "Myntra Ads" is about
const KINDS = ['ads', 'api', 'srm'], GONE = /log-?in|logged out|sign(ed)?[ -]?(in|out)|session|token/, PASSING = /for a moment|during the run/;
/** Whether a failed run stopped because this login had ended, by the reason written down for it. A reason that names no
 *  account ("a Myntra partner portal login") counts for the accounts that are known to be signed out. */
export function stoppedBy(login: { name: string; state?: string }, run: Run): 'surely' | 'maybe' | false {
  const cause = (run.why?.cause || '').toLowerCase(), words = login.name.toLowerCase().split(/\s+/), said = (w: string) => new RegExp(`\\b${w.replace(/\W/g, '\\$&')}\\b`).test(cause);
  if (run.status !== 'failed' || !GONE.test(cause) || PASSING.test(cause) || KINDS.some((k) => said(k) !== words.includes(k))) return false;
  return words.every(said) ? 'surely' : login.state === 'ended' && said(words[0]) && /partner/.test(cause) ? 'maybe' : false;
}
export type KnownLogin = Connection & { id: string; state: LoginState; checked: number; connected: number };
export const loginsOf = (connections: Connection[]) => connections.filter((c): c is KnownLogin => Boolean(c.id && c.state));
/** The login a failed run stopped at, and how it is now: ended (also when the run is newer than the last look at it), tried
 *  (someone has just signed in again) or works. null: the run did not stop at a login. */
export function heldBy(run: Run, logins: KnownLogin[], now: number): { login: KnownLogin; is: 'ended' | 'tried' | 'works' } | null {
  const login = logins.find((l) => stoppedBy(l, run) === 'surely') || logins.find((l) => stoppedBy(l, run));
  if (!login || login.state === 'info') return null;
  if (Date.parse(run.started) > Math.max(login.checked, login.connected)) return { login, is: 'ended' };
  if (isTried(login, now)) return { login, is: 'tried' };
  return login.state === 'ended' ? { login, is: 'ended' } : login.state === 'unsure' ? null : { login, is: 'works' };
}
