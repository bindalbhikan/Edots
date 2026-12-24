// A made-up phone for the tests and for looking at the page: it answers as the app's Bridge.kt does.
import type { ThisPhone } from '../lib/phone.ts';

export const madeUpPhone = (): ThisPhone => ({
  app: { version: '0.2.7', build: 1007 }, device: { code: 'A99T-MBJR', model: 'Example One', maker: 'Example' }, allowed: { sms: true, notifications: true, battery: false },
  sms: { on: false, name: '', sim: '', senders: '', registered: false, sent: 0, last: 0, log: [] }, agent: { on: false, lastPoll: 0, lastJob: '', log: [] },
});
export function putPhone(on: object, state = madeUpPhone(), more: { access?: object | null; newest?: object; fails?: Record<string, string> } = {}) {
  const asked: Record<string, any>[] = [], bridge = {
    onmessage: null as ((e: { data: string }) => void) | null,
    tell: (said: object) => bridge.onmessage?.({ data: JSON.stringify(said) }),
    postMessage(text: string) {
      const m = JSON.parse(text);
      asked.push(m);
      if (m.do === 'sms-start') state.sms = { ...state.sms, on: true, registered: true, name: m.name, sim: m.sim, senders: m.senders, log: ['24-Dec 12:00:00  Phone registered', ...state.sms.log] };
      if (m.do === 'sms-stop') state.sms = { ...state.sms, on: false };
      if (m.do === 'agent-start' || m.do === 'agent-stop') state.agent = { ...state.agent, on: m.do === 'agent-start' };
      const value = { device: { id: '0123456789abcdef0123456789abcdef', model: state.device.model }, 'sms-access': more.access ?? null, 'sms-old': 12, 'sms-test': 'sent', update: { version: '0.2.7', build: 1007, newer: false, ...more.newest }, install: 'installer', bars: null, 'sign-in': null, listen: null }[m.do as string];
      const fail = more.fails?.[m.do];
      queueMicrotask(() => bridge.tell(fail ? { id: m.id, ok: false, error: fail } : { id: m.id, ok: true, value: value === undefined ? structuredClone(state) : value }));
    },
  };
  Object.assign(on, { edotsPhone: bridge });
  return { asked, state, tell: bridge.tell };
}
/** `?phone=on`: SMS on; `out`: SMS on and nobody signed in; `new`: a newer app is there; anything else: nothing on. */
export async function samplePhone(how: string | null) {
  const state = madeUpPhone(), log = ['24-Dec 11:58:02  Sent VM-DLHVRY (at once)', '24-Dec 11:40:15  Sent JD-EKARTL (at once)', '24-Dec 09:12:40  Phone registered'];
  if (how === 'on' || how === 'out') Object.assign(state.sms, { on: true, name: 'Office desk', sim: 'SIM 2', senders: 'DLHVRY, EKART', registered: true, sent: 128, last: Date.now() - 300_000, log });
  putPhone(window, state, { access: { approved: how !== 'out', blocked: false, sent: 128 }, newest: how === 'new' ? { version: '0.2.9', build: 1009, newer: true } : {} });
  await fetch('/api/session', how === 'out' ? { method: 'DELETE' } : { method: 'POST', body: '{}' });
}
