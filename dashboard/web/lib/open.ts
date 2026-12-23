// Panels over the page live in its address (?run=123, ?working=sale, ?ask=1), so a reload or a shared link shows the same.
import { useCallback, useSyncExternalStore } from 'react';
import { useLocation, useSearchParams } from 'wouter';

export type Panel = { run?: string; working?: string; ask?: string; connect?: string };
export function useOpen() {
  const [, set] = useSearchParams();
  return useCallback((panel: Panel = {}) => set(new URLSearchParams(panel as Record<string, string>), { replace: true }), [set]);
}
// Pressing Connect starts the sign-in at once; the same panel opened by a reload or a link waits for a press.
let pressed = '';
export function useConnect() {
  const open = useOpen();
  return useCallback((login: string) => { pressed = login; open({ connect: login }); }, [open]);
}
export function pressedConnect(login: string) {
  const yes = pressed === login;
  pressed = '';
  return yes;
}
// The conversation beside Today stays open until it is closed there; this device remembers it.
const CHAT = 'edots-chat', watching = new Set<() => void>();
let closed = false;                              // where the browser keeps nothing: until the page is loaded again
const isClosed = () => { try { return localStorage.getItem(CHAT) === 'closed'; } catch { return closed; } };
const watch = (one: () => void) => { watching.add(one); return () => { watching.delete(one); }; };
export const useChatDocked = () => !useSyncExternalStore(watch, isClosed);
export function dockChat(on: boolean) {
  closed = !on;
  try { if (on) localStorage.removeItem(CHAT); else localStorage.setItem(CHAT, 'closed'); } catch { /* see closed */ }
  for (const one of watching) one();
}
/** Goes to the change box with the request already written. */
export function useAskForChange() {
  const [, go] = useLocation();
  return useCallback((text = '') => go(text ? `/changes?text=${encodeURIComponent(text)}` : '/changes'), [go]);
}
