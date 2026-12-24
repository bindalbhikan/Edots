// What the page reads, how long it stays fresh, and how often it is asked again. Nothing is asked while the page is hidden.
import { QueryClient, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { ApiError, control, get, post, remove } from './api.ts';
import { isTried } from './connect.ts';
import { seal } from './seal.ts';
import type { ApiKey, AuditEvent, Catalog, Changes, Github, Login, Message, Note, Numbers, Person, Phone, PhoneAgent, Role, Rule, Session, Settings, Steps, User, Workspace } from './types.ts';

export const client = new QueryClient({
  defaultOptions: { queries: { staleTime: 10_000, retry: (n, e) => n < 2 && (e as ApiError).status >= 500, refetchOnWindowFocus: true } },
});

export const can = (user: User | undefined, permission: string) => Boolean(user && user.status === 'active' && user.permissions.includes(permission));
/** Who may make a portal login new. */
export const mayConnect = (user: User | undefined) => can(user, 'edots.manage') || can(user, 'agent.manage');

export const useSession = () => useQuery({
  queryKey: ['session'], staleTime: 5 * 60_000,
  // not signed in is an answer, not a failure
  queryFn: () => get<Session>('/api/session').catch((e: ApiError) => { if (e.status === 401) return null; throw e; }),
});
export const useMe = () => useSession().data?.user;
/** Someone else is here now, or no one: what the one before saw is dropped. (Not client.clear(): the page would go on
 *  watching the session it threw away.) */
export function become(session: Session | null) {
  client.removeQueries({ predicate: (q) => q.queryKey[0] !== 'session' });
  client.setQueryData(['session'], session);
}

/** The live overview: every 12 s while something runs, else every 45 s (as long as the worker keeps it). */
export const useWorkspace = () => {
  const me = useMe();
  return useQuery({
    queryKey: ['workspace'], enabled: can(me, 'app.access'), queryFn: () => get<Workspace>('/api/workspace'),
    refetchInterval: ({ state: { data } }) => !data ? 15_000 : data.partial ? 3_000 : data.runs.some((r) => r.status === 'running') ? 12_000 : 45_000,
  });
};
/** The workings' numbers. Each look reads 19 stored values, so they are asked again only every 5 minutes. */
export const useNumbers = () => {
  const session = useSession().data;
  return useQuery({
    queryKey: ['numbers'], enabled: Boolean(session?.link) || can(session?.user, 'reports.read') || can(session?.user, 'analytics.read'),
    queryFn: () => get<Numbers>('/api/data'), staleTime: 4 * 60_000, refetchInterval: 5 * 60_000,
  });
};
export const useCatalog = () => {
  const me = useMe();
  return useQuery({ queryKey: ['catalog'], enabled: can(me, 'app.access'), queryFn: () => get<Catalog>('/api/agent/control'), staleTime: 10 * 60_000 });
};
export const useChat = () => {
  const me = useMe();
  return useQuery({
    queryKey: ['chat'], enabled: can(me, 'agent.chat'), queryFn: () => get<{ messages: Message[] }>('/api/agent/chat').then((r) => r.messages),
    refetchInterval: ({ state: { data } }) => (data?.some(answering) ? 4_000 : 60_000),
  });
};
export const answering = (m: Message) => m.status === 'queued' || m.status === 'running';
export const useChanges = (watching = false) => {
  const me = useMe();
  return useQuery({
    queryKey: ['changes'], enabled: can(me, 'agent.tools.read'), queryFn: () => control<Changes>('change.list'), staleTime: 8_000,
    refetchInterval: ({ state: { data } }) => (data?.lively ? (watching ? 12_000 : 45_000) : watching ? 60_000 : 5 * 60_000),
  });
};
export const useSteps = (runId: string | null | undefined, live: boolean) => useQuery({
  queryKey: ['steps', runId], enabled: Boolean(runId), queryFn: () => control<Steps>('workflow.steps', { runId }), staleTime: 3_000,
  refetchInterval: live ? 6_000 : false,
});
const simple = <T, R>(key: string, permission: string, read: () => Promise<R>, pick: (r: R) => T) => () => {
  const me = useMe();
  return useQuery({ queryKey: [key], enabled: can(me, permission), queryFn: () => read().then(pick) });
};
export const useRules = simple('rules', 'agent.tools.read', () => control<{ rules: Rule[] }>('rules.list'), (r) => r.rules);
export const useSettings = simple('settings', 'agent.tools.read', () => get<{ settings: Settings }>('/api/agent/settings'), (r) => r.settings);
export const useKeys = simple('keys', 'agent.tools.read', () => get<{ keys: ApiKey[]; providers: string[] }>('/api/agent/keys'), (r) => r);
export const useModels = simple('models', 'agent.tools.read', () => get<{ models: Record<string, { ids: string[]; updatedAt: number }> }>('/api/agent/models'), (r) => r.models);
export const useGithub = simple('github', 'agent.manage', () => control<Github>('github.list'), (r) => r);
export const useRoles = simple('roles', 'roles.manage', () => get<{ roles: Role[]; permissions: string[] }>('/api/admin/roles'), (r) => r);
export const useAudit = simple('audit', 'users.manage', () => get<{ events: AuditEvent[] }>('/api/admin/audit'), (r) => r.events);
export const usePhones = simple('phones', 'phone.manage', () => get<{ phones: Phone[] }>('/api/admin/phones'), (r) => r.phones);
export const usePhoneAgents = simple('phone-agents', 'phone.manage', () => get<{ agents: PhoneAgent[] }>('/api/admin/phone-agents'), (r) => r.agents);
/** Every portal login and how it is made new, for whoever may do that. `close`: someone waits for a result right now. */
export const useLogins = (close = false) => {
  const me = useMe();
  return useQuery({ queryKey: ['connections'], enabled: mayConnect(me), queryFn: () => get<{ logins: Login[] }>('/api/edots/connectors'),
    refetchInterval: ({ state: { data } }) => (close || data?.logins.some((l) => isTried(l, Date.now())) ? 5_000 : 60_000) });
};
export const usePeople = (search: string, page: number) => {
  const me = useMe();
  return useQuery({ queryKey: ['people', search, page], enabled: can(me, 'users.manage'), placeholderData: (old) => old,
    queryFn: () => get<{ users: Person[]; hasMore: boolean }>(`/api/admin/users?page=${page}&search=${encodeURIComponent(search)}`) });
};
export const useNotes = (kind: string, search: string) => {
  const me = useMe();
  return useQuery({ queryKey: ['notes', kind, search], enabled: can(me, 'agent.tools.read'), placeholderData: (old) => old,
    queryFn: () => get<{ notes: Note[] }>(`/api/agent/memory?kind=${kind}&search=${encodeURIComponent(search)}`).then((r) => r.notes) });
};

/** One change. What it may have altered is read again afterwards, whether it worked or not. */
export function useSend<Args, Result = unknown>(send: (args: Args) => Promise<Result>, ...again: string[]) {
  const queries = useQueryClient();
  return useMutation({ mutationFn: send, onSettled: () => Promise.all(again.map((key) => queries.invalidateQueries({ queryKey: [key] }))).then(() => undefined) });
}
export type Started = { started?: string; run?: string; proposed?: string; id?: string };
export const startWorking = ({ action, inputs }: { action: string; inputs: Record<string, string> }) =>
  post<Started>('/api/workflows/run', { action, inputs, preview: false });
/** The day so far, read anew by its working (`sla`, figures only). Its numbers are asked for again until the new ones are
 *  there: the run takes about 3 minutes, and Cloudflare can show the old value for a minute more. `at`: when the shown ones
 *  were read. */
export function useDayRefresh(at: string, failed: () => void) {
  const queries = useQueryClient(), runs = useWorkspace().data?.runs, send = useMutation({ mutationFn: () => startWorking({ action: 'sla', inputs: { refresh: '1' } }) });
  const [asked, setAsked] = useState<{ at: string; run?: string; since: number } | null>(null), waits = asked !== null && asked.at === at;
  const mine = waits ? runs?.find((r) => r.id === asked.run) : undefined, over = Boolean(mine && mine.status !== 'running'), broke = over && mine!.status !== 'completed';
  useEffect(() => {
    if (!waits) return;
    if (broke) { setAsked(null); failed(); return; }
    const timer = setInterval(() => {
      if (Date.now() - asked.since > 12 * 60_000) { setAsked(null); failed(); }
      else queries.invalidateQueries({ queryKey: ['numbers'] });
    }, over ? 8_000 : 45_000);
    return () => clearInterval(timer);
  }, [waits, over, broke, asked, queries, failed]);
  const start = async () => {
    const r = await send.mutateAsync();
    if (r.started) { setAsked({ at, run: r.run, since: Date.now() }); queries.invalidateQueries({ queryKey: ['workspace'] }); }
    return r;
  };
  return { start, busy: send.isPending || waits };
}
export const stopRun = (runId: string) => control('workflow.cancel', { runId });
export const runAgain = (runId: string) => control('workflow.rerun', { runId });
/** The value is locked here; eDots only passes on what GitHub alone can open. */
export async function saveSecret({ name, value, key }: { name: string; value: string; key: Github['key'] }) {
  if (!key) throw new Error('GitHub gave no key to lock the value with. Look again in a minute.');
  return control('github.secret', { name, sealed: await seal(value, key.key), keyId: key.id });
}
export const saveVariable = (args: { name: string; value: string }) => control('github.variable', args);
export const checkLogin = (id: string) => post(`/api/edots/connectors/${id}/check`);
export const decide = ({ id, approve }: { id: string; approve: boolean }) => post('/api/approvals/decide', { id, approve });
export const askAgent = (text: string) => post<{ id: string; run?: string }>('/api/agent/chat', { text });
export const stopAnswer = () => remove('/api/agent/chat');
