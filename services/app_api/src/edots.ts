// The ULTRON app's eDots routes (docs/edots/app-api.md): the signed-in user's permission is checked here, then the
// Telegram worker's D1-backed /api/edots/* routes (worker/edots.js) and its private app chat and approval routes
// (worker/agent.js /api/app/*) are called through the OPS service binding with the worker's token. Shapes are
// mapped where the app's contract differs from the worker's (provider catalogue, agent profiles, chat messages).
import type { Env } from './auth';
import { HttpError, type Identity, type Permission } from './access';

type WorkerCall = (env: Env, path: string, init?: RequestInit) => Promise<Record<string, unknown>>;
type WorkerRaw = (env: Env, path: string, init?: RequestInit) =>
  Promise<{ status: number; ok: boolean; data: Record<string, unknown> }>;
export interface EdotsDeps {
  worker: WorkerCall;
  workerRaw: WorkerRaw;
  body: (request: Request) => Promise<Record<string, unknown>>;
  decide: (env: Env, actor: Identity, id: string, approve: boolean) => Promise<Record<string, unknown>>;
}
type Row = Record<string, unknown>;

const json = (value: unknown, status = 200) => Response.json(value, { status });

// Who may do what. The private app chat is the worker's /api/app/chat, which itself allows only agent.chat.
const CHAT: Permission[] = ['agent.chat'];
const READ: Permission[] = ['agent.chat', 'edots.read', 'edots.manage'];
const STOP: Permission[] = ['agent.chat', 'edots.manage'];
const APPROVALS_READ: Permission[] = ['agent.chat', 'edots.read', 'edots.manage', 'approvals.read', 'approvals.decide'];
const SETTINGS_READ: Permission[] = ['agent.chat', 'edots.read', 'edots.manage', 'agent.manage'];
const MANAGE: Permission[] = ['agent.manage', 'edots.manage'];
export function requireAny(user: Identity, permissions: Permission[]) {
  if (user.status !== 'active' || !user.permissions.includes('app.access')
      || !permissions.some((p) => user.permissions.includes(p))) {
    throw new HttpError(403, 'Your administrator has not granted this access.');
  }
}

const TASK_STATUS = ['working', 'waiting_you', 'waiting_run', 'done', 'failed', 'stopped'];
const OPEN = ['working', 'waiting_you', 'waiting_run'];
const APPROVAL_STATUS = ['pending', 'approved', 'rejected', 'expired'];
const TIERS = ['fast', 'smart', 'strong', 'tiny'] as const;
const TASK_ID = /^[A-Za-z0-9_.:-]{1,128}$/;
const AGENT_NAME = /^[a-z][a-z0-9_]{1,31}$/;
// the worker's approval ids (worker/agent.js /api/approval): only these can be decided
const DECIDABLE = /^[a-f0-9-]{6,40}$/;
const nowSec = () => Math.floor(Date.now() / 1000);

// The AI router's providers (edots-router providers.rs, edots-core DEFAULT_PRIORITY order). `keyless`: reached
// without a key (Workers AI through the worker, the local llama-server); the others need a key, and only the
// ones in the app's key table (api_key) can be seen here.
const PROVIDERS = [
  { id: 'groq', name: 'Groq', free: true },
  { id: 'google', name: 'Google Gemini', free: true },
  { id: 'openrouter', name: 'OpenRouter', free: true },
  { id: 'cloudflare', name: 'Cloudflare Workers AI', free: true, keyless: true },
  { id: 'nvidia', name: 'NVIDIA', free: true },
  { id: 'deepseek', name: 'DeepSeek', free: false },
  { id: 'openai', name: 'OpenAI', free: false },
  { id: 'anthropic', name: 'Anthropic', free: false },
  { id: 'local', name: 'Local model (llama.cpp)', free: true, keyless: true },
] as const;
const PROVIDER_IDS: string[] = PROVIDERS.map((p) => p.id);
// edots-core config.rs default_priority: tiny tries the local model first, strong only paid providers
function defaultOrder(tier: string) {
  if (tier === 'tiny') return ['local', ...PROVIDER_IDS.filter((p) => p !== 'local')];
  if (tier === 'strong') return PROVIDER_IDS.filter((p) => ['deepseek', 'openai', 'anthropic'].includes(p));
  return [...PROVIDER_IDS];
}

// The 7 built-in sub-agents. Keep in step with edots-core config.rs builtin_agents (test/edots_app.test.ts checks
// the names and actions against it).
const RUN = ['start_runner', 'wait_run', 'run_status', 'propose', 'knowledge_search', 'recall'];
const builtin = (name: string, role: string, tools: string[], actions: string[], portals: string[]) =>
  ({ name, role, tools, actions, portals, tier: 'fast', daily_calls: 200, enabled: true });
export const BUILTIN_AGENTS = [
  builtin('ajio', 'AJIO: TAT, SPF claims, pickup tickets, ERP to OMSGuru returns and the AJIO reports.', RUN,
    ['ajiotat', 'ajiospf', 'ajioads'], ['ajio']),
  builtin('myntra', 'Myntra: SPF, VMS, calculator, grouping, ads, zero TD, image update and courier OTPs.', RUN,
    ['myntraspf', 'vms', 'mycalc', 'myntraads', 'myntrazerotd', 'myntraotp', 'myntratat', 'myntraexp', 'myntrapay',
      'myntrareports'], ['myntra']),
  builtin('flipkart', 'Flipkart: TAT, price (Final TP), listing file and calculator.', RUN,
    ['fktat', 'fkprice', 'fklisting', 'fkcalc'], ['flipkart']),
  builtin('reports', 'Reports: sale, business report, P&L, payment recon, MIS, return analysis and rating review.',
    [...RUN, 'read_file', 'write_xlsx'],
    ['sale', 'morning', 'evening', 'weekly', 'mis', 'returns', 'ratingreview', 'reports', 'mastersheet'],
    ['myntra', 'ajio', 'flipkart']),
  builtin('stock', 'Stock: stock-out alert, ready stock, inventory push and retry, dead and slow stock, listing health.',
    [...RUN, 'read_file'],
    ['stock', 'readystock', 'invpush', 'invretry', 'deadstock', 'stockupdate', 'listings', 'sla', 'labels'], ['omsguru']),
  builtin('runs', 'Runs: reads finished runs, explains a failure and its fix, checks the portal logins.',
    ['run_status', 'wait_run', 'start_runner', 'knowledge_search', 'recall'], ['logins'], []),
  builtin('analyst', 'Analyst: answers a question no working covers from saved files, public web pages and searches, '
    + 'with a table or an Excel file.',
    ['read_file', 'write_xlsx', 'knowledge_search', 'docs_search', 'web_search', 'web_read', 'start_runner', 'wait_run',
      'run_status', 'recall'], ['scrape'], []),
];
const BUILTIN_NAMES = new Set(BUILTIN_AGENTS.map((a) => a.name));

// The tools a sub-agent may be given (the registry of edots-cli main.rs; the coordinator-only remember and
// send_file are left out). `outward`: leads to a step outside Ultron, which still waits for the owner's Approve.
const TOOLS = [
  { id: 'list_actions', name: 'List actions', description: 'Lists the actions of agent.toml it may start', outward: false },
  { id: 'start_runner', name: 'Start runner', description: 'Starts one of its allowed read-only actions', outward: false },
  { id: 'propose', name: 'Propose', description: 'Asks the owner to approve an outward step (an Approve card)', outward: true },
  { id: 'run_status', name: 'Run status', description: 'Reads a run and its result', outward: false },
  { id: 'wait_run', name: 'Wait for run', description: 'Waits for a started run to finish', outward: false },
  { id: 'knowledge_search', name: 'Knowledge search', description: 'Portal docs and bot docs', outward: false },
  { id: 'recall', name: 'Recall', description: 'Reads the long-term notes', outward: false },
  { id: 'read_file', name: 'Read file', description: "Reads a file in the task's folder", outward: false },
  { id: 'write_xlsx', name: 'Write Excel', description: "Writes an Excel file in the task's folder", outward: false },
  { id: 'docs_search', name: 'Docs search', description: 'Full-text search of the repository docs', outward: false },
  { id: 'web_search', name: 'Web search', description: 'Searches public web pages', outward: false },
  { id: 'web_read', name: 'Read a web page', description: 'Plain fetch of a public page', outward: false },
  { id: 'connector_tools', name: 'Connector tools', description: 'Lists the tools of the connected apps (Gmail, Drive, GitHub, ...)',
    outward: false },
  { id: 'connector_call', name: 'Connector call', description: 'Calls a tool of a connected app; writes wait for Approve',
    outward: true },
];
const TOOL_IDS = new Set(TOOLS.map((t) => t.id));
const PORTALS = ['ajio', 'myntra', 'flipkart', 'omsguru'];
// agent.toml [actions] and eDots' own [edots.actions] (test/edots_app.test.ts checks this list against agent.toml)
export const ACTIONS = ['mastersheet', 'sale', 'vms', 'ajiotat', 'ajiospf', 'myntraspf', 'invpush', 'invretry', 'morning',
  'sla', 'logins', 'labels', 'stock', 'evening', 'weekly', 'deadstock', 'ratingreview', 'listings', 'mis', 'myntratat',
  'fktat', 'smscatchup', 'returns', 'ajioads', 'myntraotp', 'reports', 'myntrareports', 'myntrazerotd', 'myntraads',
  'myntraexp', 'myntrapay', 'fkprice', 'fklisting', 'fkcalc', 'mycalc', 'stockupdate', 'readystock', 'erpomsreturn',
  'ticketfollowup', 'grouping', 'myntrahistory', 'businessreport', 'portalreports', 'portalsale', 'connector', 'codechange', 'deploy',
  'scrape'];

// ---- shapes ----

const iso = (ms: unknown) => typeof ms === 'number' && ms > 0 ? new Date(ms).toISOString() : undefined;
function task(t: Row, agents?: string[]) {
  const { chat: _chat, ...rest } = t;          // the Telegram chat id stays in the worker
  return agents ? { ...rest, agents } : rest;
}
const approval = (a: Row, decidedBy: string | null = null) => ({ ...a, decided_by: decidedBy });
const run = (r: Row) => ({ ...r, files: [] });

// ---- chat (the private app chat, worker/agent.js /api/app/chat) ----

type Job = { id: string; question: string; answer?: string | null; status: string; created_at?: number;
  updated_at?: number; files?: unknown[] };
async function chat(env: Env, user: Identity, url: URL, deps: EdotsDeps) {
  const history = await deps.worker(env, '/api/app/chat/history', { method: 'POST', body: JSON.stringify({ userId: user.id }) });
  const jobs = (Array.isArray(history.messages) ? history.messages : []) as Job[];
  // a task eDots made for one of these chat requests carries its chat id `app:<user>:<request id>` (worker/agent.js)
  const byChat = new Map<string, Row>();
  const pending = new Map<string, Row[]>();
  try {
    const [tasks, approvals] = await Promise.all([
      deps.worker(env, '/api/edots/tasks?limit=200'), deps.worker(env, '/api/edots/approvals?status=pending')]);
    for (const t of (tasks.tasks || []) as Row[]) {
      const c = String(t.chat || '');
      if (c.startsWith('app:')) byChat.set(c.slice(c.lastIndexOf(':') + 1), t);
    }
    for (const a of (approvals.approvals || []) as Row[]) {
      const list = pending.get(String(a.task_id)) || [];
      list.push(a);
      pending.set(String(a.task_id), list);
    }
  } catch { /* the messages are shown without their task links */ }
  const messages: Row[] = [];
  const shown: Row[] = [];
  for (const job of jobs) {
    const linked = byChat.get(String(job.id));
    const taskId = linked ? String(linked.id) : null;
    const approvals = taskId ? pending.get(taskId) || [] : [];
    shown.push(...approvals);
    const answered = ['completed', 'failed'].includes(job.status) && typeof job.answer === 'string' && job.answer.length > 0;
    messages.push({ id: `${job.id}:q`, role: 'user', text: job.question, at: iso(job.created_at), task_id: taskId,
      approval_ids: answered ? [] : approvals.map((a) => a.id) });
    if (answered) {
      messages.push({ id: `${job.id}:a`, role: 'edots', text: job.answer, at: iso(job.updated_at), task_id: taskId,
        approval_ids: approvals.map((a) => a.id), files: Array.isArray(job.files) ? job.files : [] });
    }
  }
  const after = url.searchParams.get('after');
  const from = after ? messages.findIndex((m) => m.id === after) : -1;
  return json({ messages: from >= 0 ? messages.slice(from + 1) : messages, approvals: shown.map((a) => approval(a)) });
}
async function sendChat(request: Request, env: Env, user: Identity, deps: EdotsDeps) {
  const input = await deps.body(request);
  const text = typeof input.text === 'string' ? input.text.trim() : '';
  if (!text || text.length > 2000) throw new HttpError(400, 'Enter a message of 1 to 2000 characters.');
  if (input.task_id !== undefined && input.task_id !== null && typeof input.task_id !== 'string') {
    throw new HttpError(400, 'Choose a task or none.');
  }
  // task_id is accepted but not passed on: the app chat has no task thread yet (docs/edots/app-api.md)
  const out = await deps.worker(env, '/api/app/chat', { method: 'POST', body: JSON.stringify({ userId: user.id, text }) });
  return json({ message: { id: `${out.id}:q`, role: 'user', text, at: new Date().toISOString(), task_id: null,
    approval_ids: [] }, task: null }, 202);
}

// ---- tasks ----

async function tasks(env: Env, url: URL, deps: EdotsDeps) {
  const status = url.searchParams.get('status') || '';
  if (status && !TASK_STATUS.includes(status)) throw new HttpError(400, 'Choose a valid task status.');
  const data = await deps.worker(env, `/api/edots/tasks?status=${status}&limit=100`);
  return json({ tasks: ((data.tasks || []) as Row[]).map((t) => task(t)) });
}
async function taskPage(env: Env, id: string, deps: EdotsDeps) {
  if (!TASK_ID.test(id)) throw new HttpError(404, 'This task is not on the eDots board.');
  try {
    return await deps.worker(env, `/api/edots/tasks/${encodeURIComponent(id)}`);
  } catch (e) {
    if (e instanceof HttpError && e.status === 404) throw new HttpError(404, 'This task is not on the eDots board.');
    throw e;
  }
}
const stepAgents = (steps: Row[]) =>
  [...new Set(steps.map((s) => String(s.agent || '')).filter((a) => a && a !== 'coordinator' && a !== 'app'))];
async function taskDetail(env: Env, id: string, deps: EdotsDeps) {
  const page = await taskPage(env, id, deps);
  const steps = (page.steps || []) as Row[];
  return json({ task: task(page.task as Row, stepAgents(steps)), steps, runs: ((page.runs || []) as Row[]).map(run),
    approvals: ((page.approvals || []) as Row[]).map((a) => approval(a)) });
}
// The board shows the task stopped. eDots reads the board before every model step and while it waits on a run:
// its agents stop there and it cancels the GitHub runs the task started (edots-agent, edots_tools::cancel_runs).
async function stopTask(env: Env, user: Identity, id: string, deps: EdotsDeps) {
  const page = await taskPage(env, id, deps);
  const current = page.task as Row;
  const steps = (page.steps || []) as Row[];
  if (!OPEN.includes(String(current.status))) return json({ task: task(current, stepAgents(steps)) });
  const stopped = { ...current, status: 'stopped', updated: nowSec() };
  await deps.worker(env, `/api/edots/tasks/${encodeURIComponent(id)}`, { method: 'PUT', body: JSON.stringify(stopped) });
  await deps.worker(env, '/api/edots/steps', { method: 'POST', body: JSON.stringify({ task_id: id, agent: 'app',
    kind: 'report', text: `Stopped in the ULTRON app by ${user.name}.`, at: nowSec() }) });
  await env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'edots.task.stop',?,'{}')`)
    .bind(crypto.randomUUID(), user.id, id).run();
  return json({ task: task(stopped, stepAgents(steps)) });
}

// ---- approvals ----

async function approvals(env: Env, url: URL, deps: EdotsDeps) {
  const status = url.searchParams.get('status') || '';
  if (status && !APPROVAL_STATUS.includes(status)) throw new HttpError(400, 'Choose a valid approval status.');
  const data = await deps.worker(env, `/api/edots/approvals?status=${status}`);
  return json({ approvals: ((data.approvals || []) as Row[]).map((a) => approval(a)) });
}
// Decided through the app's own approval flow (worker /api/app/decide, the same as Approvals in the app), then the
// task board's copy is marked.
async function decide(request: Request, env: Env, user: Identity, id: string, deps: EdotsDeps) {
  const input = await deps.body(request);
  if (input.decision !== 'approve' && input.decision !== 'reject') throw new HttpError(400, 'Choose approve or reject.');
  const approve = input.decision === 'approve';
  const list = await deps.worker(env, '/api/edots/approvals');
  const saved = ((list.approvals || []) as Row[]).find((a) => a.id === id);
  if (!saved) throw new HttpError(404, 'This approval is not on the eDots board.');
  const gone = new HttpError(410, 'This approval has expired or was already decided.');
  const mark = (status: string) => deps.worker(env, `/api/edots/approvals/${encodeURIComponent(id)}`,
    { method: 'PUT', body: JSON.stringify({ ...saved, status }) });
  if (saved.status !== 'pending' || !DECIDABLE.test(id)) throw gone;
  if (Number(saved.expires) <= nowSec()) {
    await mark('expired');
    throw gone;
  }
  try {
    await deps.decide(env, user, id, approve);
  } catch (e) {
    if (e instanceof HttpError && e.status === 404) { await mark('expired'); throw gone; }
    if (e instanceof HttpError && e.status === 409) throw gone;
    throw e;
  }
  const status = approve ? 'approved' : 'rejected';
  await mark(status);
  return json({ approval: approval({ ...saved, status }, user.name) });
}

// ---- AI priority ----

async function providers(env: Env) {
  const { results } = await env.DB.prepare("SELECT provider,resting_until AS restingUntil FROM api_key WHERE status!='bad'")
    .all<{ provider: string; restingUntil: number }>();
  const now = Date.now();
  return PROVIDERS.map((p) => {
    const keys = results.filter((k) => k.provider === p.id);
    const keyless = 'keyless' in p && p.keyless;
    const resting = keys.length > 0 && keys.every((k) => k.restingUntil > now)
      ? new Date(Math.min(...keys.map((k) => k.restingUntil))).toISOString() : null;
    return { id: p.id, name: p.name, free: p.free, has_key: keyless || keys.length > 0, resting_until: keyless ? null : resting };
  });
}
async function priority(env: Env, deps: EdotsDeps) {
  const saved = await Promise.all(TIERS.map((tier) => deps.worker(env, `/api/edots/priority/${tier}`)));
  const tiers: Record<string, { name: string; on: boolean }[]> = {};
  const revisions: Record<string, number> = {};
  TIERS.forEach((tier, i) => {
    const p = saved[i].priority as { providers?: { name: string; on?: boolean }[]; revision?: number } | null;
    tiers[tier] = p?.providers?.length ? p.providers.map((s) => ({ name: s.name, on: s.on !== false }))
      : defaultOrder(tier).map((name) => ({ name, on: true }));
    revisions[tier] = Number(p?.revision ?? 0);
  });
  // one number that changes whenever any tier changes; a save is checked against the tier's own revision
  const revision = Object.values(revisions).reduce((a, b) => a + b, 0);
  return { providers: await providers(env), tiers, revisions, revision };
}
async function savePriority(request: Request, env: Env, user: Identity, deps: EdotsDeps) {
  const input = await deps.body(request);
  const tier = String(input.tier || '');
  if (!(TIERS as readonly string[]).includes(tier)) throw new HttpError(400, 'Choose a tier: fast, smart, strong or tiny.');
  const list = input.providers;
  if (!Array.isArray(list) || list.length < 1 || list.length > PROVIDER_IDS.length) throw new HttpError(400, 'List the providers in order.');
  const seen = new Set<string>();
  const switches = list.map((item) => {
    const s = typeof item === 'string' ? { name: item, on: true } : item as { name?: unknown; on?: unknown };
    const name = String(s?.name ?? '');
    if (!PROVIDER_IDS.includes(name) || seen.has(name)) throw new HttpError(400, 'List each known provider at most once.');
    if (s.on !== undefined && typeof s.on !== 'boolean') throw new HttpError(400, 'Switch each provider on or off.');
    seen.add(name);
    return { name, on: s.on !== false };
  });
  if (!switches.some((s) => s.on)) throw new HttpError(400, 'Keep at least one provider on.');
  const revision = input.revision;
  if (!Number.isSafeInteger(revision) || Number(revision) < 0) throw new HttpError(400, 'A current revision is required.');
  const r = await deps.workerRaw(env, `/api/edots/priority/${tier}`, { method: 'PUT',
    body: JSON.stringify({ tier, providers: switches, revision, updated_by: user.id }) });
  if (r.status === 409) {
    throw new HttpError(409, 'The order changed since you opened it. Refresh before saving.', { revision: r.data.revision });
  }
  if (!r.ok) throw new HttpError(r.status === 400 ? 400 : 502, String(r.data.error || `The operations service said ${r.status}.`));
  await env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'edots.priority',?,?)`)
    .bind(crypto.randomUUID(), user.id, tier, JSON.stringify({ providers: switches })).run();
  return json(await priority(env, deps));
}

// ---- agents ----

type Profile = Row & { name: string };
async function savedProfiles(env: Env, deps: EdotsDeps) {
  return ((await deps.worker(env, '/api/edots/profiles')).profiles || []) as Profile[];
}
function agentOut(p: Row, isBuiltin: boolean) {
  return { daily_runs: 20, approval_rules: '', ...p, id: p.name, builtin: isBuiltin, revision: Number(p.revision ?? 0) };
}
async function agents(env: Env, deps: EdotsDeps) {
  const saved = await savedProfiles(env, deps);
  const byName = new Map(saved.map((p) => [p.name, p]));
  const list = [
    ...BUILTIN_AGENTS.map((b) => agentOut({ ...b, ...(byName.get(b.name) || {}) }, true)),
    ...saved.filter((p) => !BUILTIN_NAMES.has(p.name)).map((p) => agentOut(p, false)),
  ];
  return json({ agents: list, tools: TOOLS, portals: PORTALS, actions: ACTIONS });
}
const keyOf = (name: string) => name.trim().toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '');
const names = (value: unknown, allowed: Set<string> | string[], what: string) => {
  if (value === undefined || value === null) return [];
  const ok = Array.isArray(value) && value.length <= 50 && value.every((v) => typeof v === 'string'
    && (allowed instanceof Set ? allowed.has(v) : allowed.includes(v)));
  if (!ok) throw new HttpError(400, `Choose ${what} from the list.`);
  return [...new Set(value as string[])];
};
function profileBody(input: Row, name: string) {
  const role = typeof input.role === 'string' ? input.role.trim() : '';
  if (!role || role.length > 2000) throw new HttpError(400, "Describe the agent's job in 1 to 2000 characters.");
  const tier = input.tier === undefined ? 'fast' : String(input.tier);
  if (!(TIERS as readonly string[]).includes(tier)) throw new HttpError(400, 'Choose a model tier: fast, smart, strong or tiny.');
  const count = (v: unknown, fallback: number, max: number, what: string) => {
    if (v === undefined || v === null) return fallback;
    if (!Number.isSafeInteger(v) || Number(v) < 0 || Number(v) > max) throw new HttpError(400, `Use ${what} from 0 to ${max}.`);
    return Number(v);
  };
  const rules = input.approval_rules === undefined || input.approval_rules === null ? '' : input.approval_rules;
  if (typeof rules !== 'string' || rules.length > 2000) throw new HttpError(400, 'Keep the approval rules under 2000 characters.');
  if (input.enabled !== undefined && typeof input.enabled !== 'boolean') throw new HttpError(400, 'Switch the agent on or off.');
  return { name, role, tools: names(input.tools, TOOL_IDS, 'tools'), actions: names(input.actions, ACTIONS, 'actions'),
    portals: names(input.portals, PORTALS, 'portals'), tier, enabled: input.enabled !== false,
    daily_calls: count(input.daily_calls, 200, 100000, 'model calls a day'), daily_runs: count(input.daily_runs, 20, 10000, 'runs a day'),
    approval_rules: rules.trim() };
}
async function putProfile(env: Env, user: Identity, profile: Row, revision: number, isBuiltin: boolean, deps: EdotsDeps) {
  const name = String(profile.name);
  const r = await deps.workerRaw(env, `/api/edots/profiles/${name}`, { method: 'PUT', body: JSON.stringify({ ...profile, revision }) });
  if (r.status === 409) {
    throw new HttpError(409, 'This agent changed somewhere else. Reload and try again.', { revision: r.data.revision });
  }
  if (!r.ok) throw new HttpError(r.status === 400 ? 400 : 502, String(r.data.error || `The operations service said ${r.status}.`));
  await env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'edots.agent.save',?,?)`)
    .bind(crypto.randomUUID(), user.id, name, JSON.stringify(profile)).run();
  return agentOut({ ...profile, revision: Number(r.data.revision ?? revision + 1) }, isBuiltin);
}
async function createAgent(request: Request, env: Env, user: Identity, deps: EdotsDeps) {
  const input = await deps.body(request);
  const name = keyOf(typeof input.name === 'string' ? input.name : '');
  if (!AGENT_NAME.test(name)) {
    throw new HttpError(400, 'Name the agent with 2 to 32 letters, digits or underscores, starting with a letter.');
  }
  const profile = profileBody(input, name);
  if (BUILTIN_NAMES.has(name) || (await savedProfiles(env, deps)).some((p) => p.name === name)) {
    throw new HttpError(409, 'An agent with this name already exists.');
  }
  return json({ agent: await putProfile(env, user, profile, 0, false, deps) }, 201);
}
async function updateAgent(request: Request, env: Env, user: Identity, id: string, deps: EdotsDeps) {
  const input = await deps.body(request);
  const isBuiltin = BUILTIN_NAMES.has(id);
  if (!AGENT_NAME.test(id) || (!isBuiltin && !(await savedProfiles(env, deps)).some((p) => p.name === id))) {
    throw new HttpError(404, 'This agent does not exist.');
  }
  if (input.name !== undefined && keyOf(String(input.name)) !== id) {
    throw new HttpError(400, "An agent's name cannot be changed. Make a new agent instead.");
  }
  const revision = input.revision;
  if (!Number.isSafeInteger(revision) || Number(revision) < 0) throw new HttpError(400, 'A current revision is required.');
  return json({ agent: await putProfile(env, user, profileBody(input, id), Number(revision), isBuiltin, deps) });
}
async function deleteAgent(env: Env, user: Identity, id: string, deps: EdotsDeps) {
  if (BUILTIN_NAMES.has(id)) throw new HttpError(400, 'A built-in agent can only be switched off, not deleted.');
  if (!AGENT_NAME.test(id)) throw new HttpError(404, 'This agent is already gone.');
  const r = await deps.workerRaw(env, `/api/edots/profiles/${id}`, { method: 'DELETE' });
  if (r.status === 404) throw new HttpError(404, 'This agent is already gone.');
  if (!r.ok) throw new HttpError(502, String(r.data.error || `The operations service said ${r.status}.`));
  await env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'edots.agent.delete',?,'{}')`)
    .bind(crypto.randomUUID(), user.id, id).run();
  return json({ deleted: true });
}

// ---- routing ----

export async function edotsRoute(request: Request, env: Env, user: Identity, url: URL, deps: EdotsDeps): Promise<Response> {
  const m = request.method;
  const parts = url.pathname.slice('/api/edots/'.length).split('/');
  let id: string | undefined;
  try { id = parts[1] === undefined ? undefined : decodeURIComponent(parts[1]); } catch { throw new HttpError(404, 'Route unavailable.'); }
  const [top, , extra] = parts;
  if (parts.length > 3 || id === '') throw new HttpError(404, 'Route unavailable.');
  if (top === 'chat' && id === undefined) {
    requireAny(user, CHAT);
    if (m === 'GET') return chat(env, user, url, deps);
    if (m === 'POST') return sendChat(request, env, user, deps);
  }
  if (top === 'tasks') {
    if (id === undefined && m === 'GET') { requireAny(user, READ); return tasks(env, url, deps); }
    if (id !== undefined && extra === undefined && m === 'GET') { requireAny(user, READ); return taskDetail(env, id, deps); }
    if (id !== undefined && extra === 'stop' && m === 'POST') { requireAny(user, STOP); return stopTask(env, user, id, deps); }
  }
  if (top === 'approvals' && extra === undefined) {
    if (id === undefined && m === 'GET') { requireAny(user, APPROVALS_READ); return approvals(env, url, deps); }
    if (id !== undefined && m === 'POST') { requireAny(user, ['approvals.decide']); return decide(request, env, user, id, deps); }
  }
  if (top === 'ai-priority' && id === undefined) {
    if (m === 'GET') { requireAny(user, SETTINGS_READ); return json(await priority(env, deps)); }
    if (m === 'PUT') { requireAny(user, MANAGE); return savePriority(request, env, user, deps); }
  }
  if (top === 'agents') {
    if (id === undefined && m === 'GET') { requireAny(user, SETTINGS_READ); return agents(env, deps); }
    if (id === undefined && m === 'POST') { requireAny(user, MANAGE); return createAgent(request, env, user, deps); }
    if (id !== undefined && extra === undefined && m === 'PUT') { requireAny(user, MANAGE); return updateAgent(request, env, user, id, deps); }
    if (id !== undefined && extra === undefined && m === 'DELETE') { requireAny(user, MANAGE); return deleteAgent(env, user, id, deps); }
    if (id !== undefined && extra === 'test' && m === 'POST') {
      requireAny(user, MANAGE);
      // a read-only trial of one agent needs the eDots core's own API (edots-cli serve), which is not hosted yet
      throw new HttpError(501, 'Testing an agent needs the eDots core service, which is not running yet. Ask in the eDots chat instead.');
    }
  }
  throw new HttpError(404, 'Route unavailable.');
}
