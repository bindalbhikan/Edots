// Names in plain words. Workflows are called "Myntra - Courier OTP": the part before the dash is their group.
import type { Action, Field, Working } from './types.ts';

export const GROUPS = ['Myntra', 'Flipkart', 'AJIO', 'OMSGuru', 'Reports', 'Ops', 'Agent', 'Dev'];
const TITLES: Record<string, string> = { Ops: 'Daily work', Agent: 'The agent', Dev: 'Behind the scenes' };
export const groupOf = (name: string) => { const at = name.indexOf(' - '); return at < 0 ? 'Ops' : name.slice(0, at); };
export const groupTitle = (group: string) => TITLES[group] || group;
/** "Myntra - Courier OTP" as "Myntra courier OTP" where it stands alone, "Courier OTP" inside its group. */
export function plainName(name: string, inGroup = false) {
  const at = name.indexOf(' - ');
  if (at < 0) return name;
  const group = name.slice(0, at), rest = name.slice(at + 3);
  if (inGroup || ['Reports', 'Ops', 'Agent', 'Dev'].includes(group)) return rest;
  return `${group} ${/^[A-Z][a-z]+(\s|$)/.test(rest) ? rest[0].toLowerCase() + rest.slice(1) : rest}`;
}
/** "MYNTRA COMBINED" as "Myntra, all accounts", "FLIPKART" as "Flipkart"; short words are codes and stay: AJIO, DBCC.
    OMSGuru's "Amazon SmartConnect" is what the owner calls Amazon Flex. */
export const calm = (text: string) => text.replace(/^Amazon SC$/i, 'Amazon Flex').replace(/^(\w+) COMBINED$/, '$1, all accounts').replace(/^ALL PORTALS?$/, 'All portals').replace(/\b[A-Z]{5,}\b/g, (w) => w[0] + w.slice(1).toLowerCase());
/** A note the watcher wrote about a run, for people: "ajio-spf, 24 Dec: ..." without the run's number, file ending and pictures. */
export const noteText = (text: string) => text.replace(/^([\w-]+)\.yml: (\d{1,2} \w{3}) run \d+: /, '$1, $2: ').replace(/\p{Extended_Pictographic}\uFE0F?\s*/gu, '').trim();
/** Not the owner's daily work: these never ask for attention on Today. */
export const behindTheScenes = (name: string) => /^(Dev|Agent) - /.test(name);

/** What a working does, without the notes its description carries for the agent ("inputs: ...", "no inputs"). */
export const aboutOf = (action: Action | undefined) => {
  const text = (action?.about || '').split(/\s*(?:\binputs:|\bno inputs\b)/i)[0].replace(/[\s.:;,]+$/, '').replace(/ now(?=:|,|$)/, '');
  return text ? `${text[0].toUpperCase()}${text.slice(1)}.` : '';
};

// How a working's input is asked for, read from its own description in the workflow file.
export type Ask = { kind: 'switch'; label: string } | { kind: 'date' | 'month'; label: string; hint: string }
  | { kind: 'choice'; label: string; options: { value: string; label: string }[] } | { kind: 'text' | 'long'; label: string; hint: string };
const LABELS: Record<string, string> = {
  from: 'From', to: 'To', day: 'Day', days: 'Days', date: 'Report day', month: 'Month', months: 'Months', since: 'Since', snapshot: 'Picture of a month',
  orders: 'Orders to add', only: 'Only these', portals: 'Portals', kinds: 'Kinds', accounts: 'Accounts', runner: 'Runs on', targets: 'What to deploy',
  request: 'Request', backfill_year: 'Rebuild a year', backfill_portals: 'Only these portals', call_id: 'Call',
};
export const sentenceCase = (s: string) => (s ? s[0].toUpperCase() + s.slice(1) : s);
export function askFor(name: string, field: Field): Ask {
  const text = field.description.trim(), label = LABELS[name] || sentenceCase(name.replaceAll('_', ' '));
  const choices = text.split(/;\s*/).map((part) => /^(\S+) = (.+)$/.exec(part));
  if (choices.length > 1 && choices.every(Boolean)) {
    const options = choices.map((c) => ({ value: c![1], label: sentenceCase(c![2]) }));
    // "1 = ...; again = ..." may also be left out; a field with a default always has a value
    return { kind: 'choice', label: label === 'Runs on' ? label : sentenceCase(name.replaceAll('_', ' ')), options: field.default ? options : [{ value: '', label: 'No' }, ...options] };
  }
  const flag = /^(?:With \w+: )?1 = (.+)$/i.exec(text);
  if (flag) return { kind: 'switch', label: sentenceCase(flag[1].replace(/, 0 = .*$/, '')) };
  if (name === 'request') return { kind: 'long', label, hint: text };
  if (/range|list|several/i.test(text) || name === 'snapshot') return { kind: 'text', label, hint: text };
  if (/YYYY-MM-DD/.test(text)) return { kind: 'date', label, hint: text.replace(/\s*\(?YYYY-MM-DD\)?/, '') };
  if (/YYYY-MM/i.test(text)) return { kind: 'month', label, hint: text.replace(/\s*\(?YYYY-MM\)?/, '') };
  return { kind: 'text', label, hint: text };
}
/** What was filled in, in words: "Dry run, Accounts: MAIN". */
export const inputsOf = (inputs: Record<string, string>) => Object.entries(inputs).filter(([k, v]) => v && k !== 'chat_id')
  .map(([k, v]) => (v === '1' ? sentenceCase(k.replaceAll('_', ' ')) : `${LABELS[k] || sentenceCase(k.replaceAll('_', ' '))}: ${v}`)).join(', ');

export const findWorking = (workings: Working[] | undefined, by: { action?: string | null; file?: string }) =>
  workings?.find((w) => (by.action ? w.action === by.action : w.file === by.file));
