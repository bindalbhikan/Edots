// What only the eDots app on a phone can do: the app opens this same page and gives it `window.edotsPhone`
// (apps/edots_app/android, Bridge.kt). In a browser there is none, and nothing of this is shown.
import { useQuery } from '@tanstack/react-query';
import type { PortalWindow } from './types.ts';
import type { Said } from './connect.ts';
import { can, client } from './data.ts';
import { ApiError, get, patch, post, remove } from './api.ts';
import type { Phone, PhoneAgent, User } from './types.ts';

export interface ThisPhone {
  app: { version: string; build: number };
  device: { code: string; model: string; maker: string };
  allowed: { sms: boolean; notifications: boolean; battery: boolean };
  sms: { on: boolean; name: string; sim: string; senders: string; registered: boolean; sent: number; last: number; log: string[] };
  agent: { on: boolean; lastPoll: number; lastJob: string; log: string[] };
}
export interface Access { approved: boolean; blocked: boolean; sent: number }
export interface Newest { version: string; build: number; newer: boolean }
export interface SmsWish { name: string; sim: string; senders: string }

interface Bridge { postMessage(said: string): void; onmessage: ((e: { data: string }) => void) | null }
type Heard = { id?: number; ok?: boolean; value?: unknown; error?: string; event?: string; for?: number } & Record<string, unknown>;
const bridge = () => (window as { edotsPhone?: Bridge }).edotsPhone;
export const inApp = () => Boolean(bridge());

let next = 1;
const waiting = new Map<number, { done: (value: never) => void; fail: (why: Error) => void }>(), hearing = new Map<number, (said: Heard) => void>();
function hear(e: { data: string }) {
  const said = JSON.parse(e.data) as Heard;
  if (said.event) return hearing.get(said.for!)?.(said);
  const one = waiting.get(said.id!);
  waiting.delete(said.id!);
  if (said.ok) one?.done(said.value as never); else one?.fail(new ApiError(0, said.error || 'The phone could not do this.'));
}
/** Asks the phone. `told` hears what it says later about the same thing. */
export function tellPhone<T = ThisPhone>(what: string, more: object = {}, told?: (said: Heard) => void): Promise<T> & { id: number } {
  const id = next++, to = bridge();
  const answer = new Promise<T>((done, fail) => {
    if (!to) { fail(new ApiError(0, 'This works in the eDots app on a phone.')); return; }
    to.onmessage = hear;
    waiting.set(id, { done, fail });
    if (told) hearing.set(id, told);
    to.postMessage(JSON.stringify({ ...more, id, do: what }));
  });
  if (told) answer.catch(() => hearing.delete(id));
  return Object.assign(answer, { id });
}

// ------------------------------------------------------------------ what the page shows of it
const KEY = ['this-phone'];
export const usePhone = () => useQuery({ queryKey: KEY, enabled: inApp(), queryFn: () => tellPhone('state'), staleTime: 0, refetchInterval: 5_000 });
/** Whether what this phone sends is used: the server knows. */
export const useAccess = (on: boolean) => useQuery({ queryKey: ['this-phone-access'], enabled: inApp() && on, queryFn: () => tellPhone<Access | null>('sms-access'), staleTime: 0, refetchInterval: 30_000 });
export const useNewest = () => useQuery({ queryKey: ['this-phone-app'], enabled: inApp(), queryFn: () => tellPhone<Newest>('update'), staleTime: 60 * 60_000, retry: false });
/** Does one thing on the phone that answers with its new state. */
export async function onPhone(what: string, more?: object) { const now = await tellPhone(what, more); client.setQueryData(KEY, now); return now; }

/** SMS on. When the person here may let phones in, the same press lets this one in. */
export async function startSms(wish: SmsWish, me?: User) {
  let now = await onPhone('permissions');
  if (!now.allowed.sms) throw new Error('SMS is not allowed for eDots yet. See the steps below.');
  now = await onPhone('sms-start', wish);
  for (let i = 0; can(me, 'phone.manage') && !now.sms.registered && i < 10; i++) { await new Promise((r) => setTimeout(r, 1000)); now = await onPhone('state'); }
  if (can(me, 'phone.manage') && now.sms.registered) {
    const mine = (await get<{ phones: Phone[] }>('/api/admin/phones')).phones.find((p) => p.code === now.device.code);
    if (mine && !mine.approved && !mine.blocked) await patch(`/api/admin/phones/${mine.id}`, { blocked: false, revision: mine.revision });
  }
  await Promise.all([client.invalidateQueries({ queryKey: ['this-phone-access'] }), client.invalidateQueries({ queryKey: ['phones'] })]);
}
/** This phone reads portals: eDots makes a key for it, which goes straight to the app. */
export async function startAgent() {
  const { id, model } = await tellPhone<{ id: string; model: string }>('device');
  const { token } = await post<{ token: string }>('/api/admin/phone-agents', { device: model, device_id: id });
  await onPhone('agent-start', { token });
  await client.invalidateQueries({ queryKey: ['phone-agents'] });
}
export async function stopAgent(code: string, me?: User) {
  await onPhone('agent-stop');
  if (!can(me, 'phone.manage')) return;
  const mine = (await get<{ agents: PhoneAgent[] }>('/api/admin/phone-agents')).agents.find((a) => a.code === code);
  if (mine) await remove(`/api/admin/phone-agents/${mine.id}`).catch((e: ApiError) => { if (e.status !== 404) throw e; });
  await client.invalidateQueries({ queryKey: ['phone-agents'] });
}

// ------------------------------------------------------------------ a portal's sign-in, the microphone, the bars
/** The portal's own page in a window of the app; what it says is what the add-on in Chrome says (connect.ts signIn). */
export function signInHere(portal: PortalWindow, tell: (said: Said) => void) {
  let over = false;
  const end = (said: Said) => { if (!over) { over = said.at !== 'open'; tell(said); } };
  const asked = tellPhone('sign-in', { portal }, (said) => { hearing.delete(asked.id); end(said as unknown as Said); });
  asked.catch((e: Error) => end({ at: 'failed', why: e.message }));
  return () => { over = true; };
}
export function listen(put: (text: string) => void, over: (why: string) => void) {
  const end = (why: string) => { hearing.delete(asked.id); over(why); };
  const asked = tellPhone('listen', {}, (said) => { if (said.over) end(String(said.why || '')); else put(String(said.text)); });
  asked.catch((e: Error) => end(e.message));
  return () => { tellPhone('listen-stop').catch(() => undefined); };
}
/** The clock and battery at the top stay readable on a light and on a dark page. */
export function followLook() {
  if (!inApp()) return undefined;
  const dark = window.matchMedia('(prefers-color-scheme: dark)'), root = document.documentElement;
  const say = () => { tellPhone('bars', { light: root.dataset.theme ? root.dataset.theme === 'light' : !dark.matches }).catch(() => undefined); };
  const watch = new MutationObserver(say);
  watch.observe(root, { attributeFilter: ['data-theme'] });
  dark.addEventListener('change', say);
  say();
  return () => { watch.disconnect(); dark.removeEventListener('change', say); };
}
