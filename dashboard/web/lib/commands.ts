// What the words typed in the box could mean: a working to run, a page to open, a code change, or a question for eDots.
import { behindTheScenes, plainName } from './names.ts';
import type { Working } from './types.ts';

export interface Page { to: string; label: string; words: string }
export type Command = { kind: 'ask'; label: string } | { kind: 'run'; label: string; working: Working } | { kind: 'page'; label: string; to: string } | { kind: 'change'; label: string };

const words = (s: string) => s.toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g, ' ').trim().split(' ').filter(Boolean);
// words of a request that say nothing about which working is meant
const FILLER = new Set(['run', 'start', 'open', 'show', 'go', 'to', 'the', 'my', 'please', 'now', 'kar', 'karo', 'kardo', 'do', 'chalao', 'chala', 'dikhao', 'dikha', 'ka', 'ki', 'ke', 'report', 'again', 'me']);

/** 0 = no match: every meaningful word typed must begin a word of the name. Whole words and short names come first. */
export function score(typed: string, name: string) {
  const all = words(typed), asked = all.filter((w) => !FILLER.has(w)), has = words(name);
  const key = asked.length ? asked : all;
  if (!key.length || !key.every((w) => has.some((h) => h.startsWith(w)))) return 0;
  return key.reduce((a, w) => a + (has.includes(w) ? 3 : 1.5), 0) / key.length + 1 / has.length + (has[0].startsWith(key[0]) ? 0.5 : 0);
}

export function commandsFor(typed: string, { workings, pages, mayRun, mayChange, mayAsk }: { workings: Working[]; pages: Page[]; mayRun: boolean; mayChange: boolean; mayAsk: boolean }): Command[] {
  const text = typed.trim();
  if (!text) return [];
  const nothing = text.length < 2;               // one letter begins almost every name
  const wantsRun = /^(run|start|chala)/i.test(text), wantsPage = /^(open|show|go)/i.test(text);
  const found = [
    ...(mayRun ? workings.filter((w) => w.action && !behindTheScenes(w.name)).map((working) => ({ command: { kind: 'run', label: `Run ${plainName(working.name)}`, working } as Command, n: score(text, `${plainName(working.name)} ${working.action}`) + (wantsRun ? 0.5 : 0) })) : []),
    ...pages.map((p) => ({ command: { kind: 'page', label: `Open ${p.label}`, to: p.to } as Command, n: score(text, `${p.label} ${p.words}`) + (wantsPage ? 0.5 : 0) })),
  ].filter((f) => f.n >= 1.5).sort((a, b) => b.n - a.n).slice(0, 4).map((f) => f.command);
  return [...(mayAsk ? [{ kind: 'ask', label: text } as Command] : []), ...(nothing ? [] : found), ...(mayChange && text.length >= 10 ? [{ kind: 'change', label: text } as Command] : [])];
}
