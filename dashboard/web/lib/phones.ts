// One line per phone. The same phone can pass on its SMS and read portals; the server keeps an entry for each of the two.
// Both carry the phone's code, made from its own device id (worker/guard.js deviceOf), so they belong together here.
import type { Phone, PhoneAgent } from './types.ts';

export interface OnePhone { key: string; name: string; model: string; code: string; sms?: Phone; agent?: PhoneAgent; seen: number; waiting: boolean }

const DAY = 86_400_000;
const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();
const smsSeen = (p: Phone) => Math.max(p.lastSeen || 0, p.firstSeen || 0), agentSeen = (a: PhoneAgent) => Math.max(a.lastSeen || 0, a.createdAt || 0);

/** The phones in use, those waiting to be let in first, and apart from them the entries of before.
    Before phones had a code, the same phone got a new entry each time the app was set up on it. Such an entry (it has no
    code) is one of before when it is switched off, or when the same phone was seen elsewhere in the list a day later. */
export function onePerPhone(sms: Phone[] = [], agents: PhoneAgent[] = []): { phones: OnePhone[]; before: OnePhone[] } {
  const phones: OnePhone[] = [], before: OnePhone[] = [];
  const oldSms = (p: Phone) => !p.code && p.approved && !p.blocked && sms.some((q) => q !== p && !q.blocked && same(q.name, p.name) && smsSeen(q) - smsSeen(p) > DAY);
  const oldAgent = (a: PhoneAgent) => a.revoked || (!a.code && agents.some((b) => b !== a && !b.revoked && same(b.device, a.device) && agentSeen(b) - agentSeen(a) > DAY));
  for (const p of sms) {
    (oldSms(p) ? before : phones).push({ key: p.id, name: p.name, model: p.model || '', code: p.code || '', sms: p, seen: smsSeen(p), waiting: !p.approved && !p.blocked });
  }
  for (const a of agents) {
    const known = a.code && !a.revoked ? phones.find((p) => p.code === a.code) : undefined;
    if (known) { known.agent = a; known.model ||= a.device; known.seen = Math.max(known.seen, agentSeen(a)); }
    else (oldAgent(a) ? before : phones).push({ key: a.id, name: a.device, model: '', code: a.code || '', agent: a, seen: agentSeen(a), waiting: false });
  }
  const order = (a: OnePhone, b: OnePhone) => Number(b.waiting) - Number(a.waiting) || b.seen - a.seen;
  return { phones: phones.sort(order), before: before.sort(order) };
}
