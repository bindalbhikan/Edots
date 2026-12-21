// The app's eDots routes (src/edots.ts, docs/edots/app-api.md): the app API as `wrangler dev` runs it, its OPS
// binding answered by test/edots_ops (the worker's real /api/edots/* routes on the same local D1, and stand-ins for
// the app chat and approval routes).
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';
import { ACTIONS, BUILTIN_AGENTS } from '../src/edots';

let server: TestHarness;
let db: D1Database;
let ip = 0;
const password = 'public-test-password-only';
type Json = Record<string, any>;
async function call(path: string, method = 'GET', body?: unknown, token?: string) {
  return server.fetch(`https://api.example.test${path}`, { method, headers: {
    Origin: 'https://app.example.test', 'CF-Connecting-IP': `192.0.2.${++ip % 250}`,
    ...(body !== undefined ? { 'Content-Type': 'application/json' } : {}), ...(token ? { Authorization: `Bearer ${token}` } : {}),
  }, ...(body !== undefined ? { body: JSON.stringify(body) } : {}) });
}
async function read(response: { status: number; json(): Promise<unknown> }, status = 200): Promise<Json> {
  const data = await response.json() as Json;
  assert.equal(response.status, status, JSON.stringify(data));
  return data;
}
// an active account with the given role, signed in
async function account(name: string, roleId: string) {
  const response = await call('/api/auth/sign-up/email', 'POST', { name: 'Test User', email: `${name}@example.test`, username: name, password });
  assert.equal(response.status, 200);
  await db.prepare("UPDATE app_access SET status='active',role_id=? WHERE user_id=(SELECT id FROM user WHERE username=?)")
    .bind(roleId, name).run();
  const signin = await call('/api/auth/sign-in/email', 'POST', { email: `${name}@example.test`, password });
  assert.equal(signin.status, 200);
  return signin.headers.get('set-auth-token') || ((await signin.json()) as Json).token as string;
}
const worker = (path: string, method = 'GET', body?: unknown) => server.getWorker('bindal-telegram-bot').fetch(`https://ops.test${path}`, {
  method, headers: { Authorization: 'Bearer test-worker-token', 'Content-Type': 'application/json' },
  ...(body !== undefined ? { body: JSON.stringify(body) } : {}) });

let admin = '', chatter = '', reader = '', nobody = '';
before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc',
    vars: { AUTH_BASE_URL: 'https://api.example.test', APP_ORIGIN: 'https://app.example.test', MODEL_LIST_ORIGIN: 'http://127.0.0.1:9' },
    secrets: { AUTH_SECRET: 'edots-app-tests-only-secret-32-characters-minimum', WORKER_TOKEN: 'test-worker-token' } },
  { configPath: 'test/edots_ops/wrangler.jsonc' }] });
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
  await db.batch([
    db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('chatter','Chatter','["app.access","agent.chat"]')`),
    db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('edots-reader','eDots reader','["app.access","edots.read"]')`),
    db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('bare','Bare','["app.access"]')`),
  ]);
  admin = await account('edotsowner', 'admin');
  chatter = await account('edotschat', 'chatter');
  reader = await account('edotsread', 'edots-reader');
  nobody = await account('edotsbare', 'bare');
});
after(async () => { await server?.close(); });

const now = () => Math.floor(Date.now() / 1000);
const task = (id: string, extra: Json = {}) => ({ id, title: 'Nov P&L by portal', source: 'app', chat: 'owner-chat', status: 'working',
  created: now() - 100, updated: now() - 50, result: '', tokens: 10, cost_usd: 0.01, ...extra });

test('every eDots route needs a session and the right permission', async () => {
  assert.equal((await call('/api/edots/tasks')).status, 401);
  for (const path of ['/api/edots/tasks', '/api/edots/chat', '/api/edots/agents', '/api/edots/ai-priority', '/api/edots/approvals']) {
    assert.equal((await call(path, 'GET', undefined, nobody)).status, 403, path);
  }
  // edots.read sees the board and the settings, but cannot chat, decide or change anything
  assert.equal((await call('/api/edots/tasks', 'GET', undefined, reader)).status, 200);
  assert.equal((await call('/api/edots/ai-priority', 'GET', undefined, reader)).status, 200);
  assert.equal((await call('/api/edots/chat', 'GET', undefined, reader)).status, 403);
  assert.equal((await call('/api/edots/approvals/abcdef123456', 'POST', { decision: 'approve' }, reader)).status, 403);
  assert.equal((await call('/api/edots/ai-priority', 'PUT', { tier: 'fast', providers: ['groq'], revision: 0 }, reader)).status, 403);
  assert.equal((await call('/api/edots/agents', 'POST', { name: 'x', role: 'y' }, chatter)).status, 403);
  assert.equal((await call('/api/edots/tasks/t1/stop', 'POST', undefined, reader)).status, 403);
  assert.equal((await call('/api/edots/nothing', 'GET', undefined, admin)).status, 404);
});

test('tasks and the task page come from the worker board, without the chat id and with the agents of its steps', async () => {
  assert.equal((await worker('/api/edots/tasks', 'POST', task('t_report'))).status, 200);
  assert.equal((await worker('/api/edots/tasks', 'POST', task('t_done', { status: 'done', updated: now() - 10 }))).status, 200);
  for (const [agent, kind] of [['coordinator', 'plan'], ['reports', 'tool_call'], ['analyst', 'report'], ['reports', 'check']])
    assert.equal((await worker('/api/edots/steps', 'POST', { task_id: 't_report', agent, kind, text: 'step', at: now() - 40 })).status, 200);
  assert.equal((await worker('/api/edots/runs/r1', 'PUT', { id: 'r1', task_id: 't_report', action: 'reports', workflow: 'reports.yml',
    inputs: {}, github_run_id: 5, status: 'running', started: now() - 30, finished: null })).status, 200);

  const list = await read(await call('/api/edots/tasks', 'GET', undefined, chatter));
  assert.deepEqual(list.tasks.map((t: Json) => t.id), ['t_done', 't_report']);
  assert.equal(list.tasks[0].chat, undefined);
  const open = await read(await call('/api/edots/tasks?status=working', 'GET', undefined, chatter));
  assert.deepEqual(open.tasks.map((t: Json) => t.id), ['t_report']);
  assert.equal((await call('/api/edots/tasks?status=sleeping', 'GET', undefined, chatter)).status, 400);

  const page = await read(await call('/api/edots/tasks/t_report', 'GET', undefined, reader));
  assert.deepEqual(page.task.agents, ['reports', 'analyst']);
  assert.equal(page.task.chat, undefined);
  assert.deepEqual(page.steps.map((s: Json) => s.agent), ['coordinator', 'reports', 'analyst', 'reports']);
  assert.equal(page.runs[0].workflow, 'reports.yml');
  assert.deepEqual(page.runs[0].files, []);
  assert.equal((await call('/api/edots/tasks/missing', 'GET', undefined, reader)).status, 404);
  assert.equal((await call('/api/edots/tasks/bad%20id', 'GET', undefined, reader)).status, 404);
});

test('stop marks an open task stopped with a step, and leaves a finished one as it is', async () => {
  const stopped = await read(await call('/api/edots/tasks/t_report/stop', 'POST', undefined, chatter));
  assert.equal(stopped.task.status, 'stopped');
  const page = await read(await worker('/api/edots/tasks/t_report'));
  assert.equal(page.task.status, 'stopped');
  assert.equal(page.task.chat, 'owner-chat');            // the worker keeps the chat it had
  assert.match(page.steps.at(-1).text, /Stopped in the eDots app/);
  const done = await read(await call('/api/edots/tasks/t_done/stop', 'POST', undefined, chatter));
  assert.equal(done.task.status, 'done');
  assert.equal((await call('/api/edots/tasks/missing/stop', 'POST', undefined, chatter)).status, 404);
  const audit = await db.prepare("SELECT target_id FROM app_audit WHERE action='edots.task.stop'").all();
  assert.deepEqual(audit.results.map((r) => r.target_id), ['t_report']);
});

test('a decision goes through the app approval flow and marks the board; an expired or used one answers 410', async () => {
  const put = (id: string, extra: Json = {}) => worker(`/api/edots/approvals/${id}`, 'PUT', { id, task_id: 't_report', action: 'ajiospf',
    inputs: { n: 12 }, summary: 'Raise 12 AJIO SPF claims', status: 'pending', expires: now() + 3600, ...extra });
  for (const id of ['abcdef123456', 'abcdef654321', 'dead00000000', 'shadow-x1']) assert.equal((await put(id)).status, 200);
  assert.equal((await put('abcdef000000', { expires: now() - 5 })).status, 200);

  const pending = await read(await call('/api/edots/approvals?status=pending', 'GET', undefined, chatter));
  assert.equal(pending.approvals.length, 5);
  assert.equal(pending.approvals[0].decided_by, null);
  assert.equal((await call('/api/edots/approvals?status=maybe', 'GET', undefined, chatter)).status, 400);
  assert.equal((await call('/api/edots/approvals/abcdef123456', 'POST', { decision: 'maybe' }, admin)).status, 400);
  assert.equal((await call('/api/edots/approvals/abcdef123456', 'POST', { decision: 'approve' }, chatter)).status, 403);

  const approved = await read(await call('/api/edots/approvals/abcdef123456', 'POST', { decision: 'approve' }, admin));
  assert.equal(approved.approval.status, 'approved');
  assert.equal(approved.approval.decided_by, 'Test User');
  const rejected = await read(await call('/api/edots/approvals/abcdef654321', 'POST', { decision: 'reject' }, admin));
  assert.equal(rejected.approval.status, 'rejected');
  const decided = (await read(await worker('/test/decided'))).decided;
  assert.deepEqual(decided.map((d: Json) => [d.id, d.approve]), [['abcdef123456', true], ['abcdef654321', false]]);

  await read(await call('/api/edots/approvals/abcdef123456', 'POST', { decision: 'approve' }, admin), 410);   // already used
  await read(await call('/api/edots/approvals/dead00000000', 'POST', { decision: 'approve' }, admin), 410);   // the worker said expired
  await read(await call('/api/edots/approvals/abcdef000000', 'POST', { decision: 'approve' }, admin), 410);   // past its time
  await read(await call('/api/edots/approvals/shadow-x1', 'POST', { decision: 'approve' }, admin), 410);      // never a real card
  await read(await call('/api/edots/approvals/abcabc999999', 'POST', { decision: 'approve' }, admin), 404);
  const board = (await read(await worker('/api/edots/approvals'))).approvals as Json[];
  const status = Object.fromEntries(board.map((a) => [a.id, a.status]));
  assert.deepEqual(status, { abcdef123456: 'approved', abcdef654321: 'rejected', dead00000000: 'expired', abcdef000000: 'expired',
    'shadow-x1': 'pending' });
  assert.equal((await read(await worker('/test/decided'))).decided.length, 2);
  const audit = await db.prepare("SELECT COUNT(*) AS n FROM app_audit WHERE action='approval.decide'").first<{ n: number }>();
  assert.equal(audit!.n, 2);
});

test('chat sends through the private app chat; the history becomes messages linked to the task eDots made', async () => {
  assert.equal((await call('/api/edots/chat', 'POST', { text: '  ' }, chatter)).status, 400);
  assert.equal((await call('/api/edots/chat', 'POST', { text: 'x'.repeat(2001) }, chatter)).status, 400);
  const sent = await read(await call('/api/edots/chat', 'POST', { text: 'Nov P&L please [done]', task_id: null }, chatter), 202);
  assert.equal(sent.message.role, 'user');
  assert.equal(sent.message.text, 'Nov P&L please [done]');
  assert.equal(sent.task, null);
  const job = String(sent.message.id).replace(/:q$/, '');
  // eDots's task for this chat request, with an approval waiting
  assert.equal((await worker('/api/edots/tasks', 'POST', task('t_chat', { chat: `app:${job}`, status: 'waiting_you' }))).status, 200);
  assert.equal((await worker('/api/edots/approvals/abcdef777777', 'PUT', { id: 'abcdef777777', task_id: 't_chat', action: 'ajiospf',
    inputs: {}, summary: 'Raise claims', status: 'pending', expires: now() + 3600 })).status, 200);
  await read(await call('/api/edots/chat', 'POST', { text: 'And stock?' }, chatter), 202);

  const feed = await read(await call('/api/edots/chat', 'GET', undefined, chatter));
  assert.deepEqual(feed.messages.map((m: Json) => [m.role, m.text]), [['user', 'Nov P&L please [done]'],
    ['edots', 'Answer to: Nov P&L please [done]'], ['user', 'And stock?']]);
  assert.equal(feed.messages[1].task_id, 't_chat');
  assert.deepEqual(feed.messages[1].approval_ids, ['abcdef777777']);
  assert.equal(feed.messages[2].task_id, null);
  assert.ok(!Number.isNaN(Date.parse(feed.messages[0].at)));
  assert.deepEqual(feed.approvals.map((a: Json) => a.id), ['abcdef777777']);
  const later = await read(await call(`/api/edots/chat?after=${encodeURIComponent(feed.messages[1].id)}`, 'GET', undefined, chatter));
  assert.deepEqual(later.messages.map((m: Json) => m.text), ['And stock?']);
  // another user sees none of it
  assert.deepEqual((await read(await call('/api/edots/chat', 'GET', undefined, admin))).messages, []);
});

test('AI priority: the catalogue with key flags, every tier (default order when none is saved), saved per tier revision', async () => {
  await db.prepare(`INSERT INTO api_key(id,provider,label,iv,ciphertext,last4,position,created_by,created_at,status,resting_until)
    SELECT 'k1','groq','','iv','ct','1234',0,id,1,'ok',0 FROM user WHERE username='edotsowner'
    UNION ALL SELECT 'k2','openai','','iv','ct','5678',0,id,1,'limit',? FROM user WHERE username='edotsowner'
    UNION ALL SELECT 'k3','anthropic','','iv','ct','9999',0,id,1,'bad',0 FROM user WHERE username='edotsowner'`)
    .bind(Date.now() + 600000).run();
  const first = await read(await call('/api/edots/ai-priority', 'GET', undefined, chatter));
  const byId = Object.fromEntries(first.providers.map((p: Json) => [p.id, p]));
  assert.deepEqual(first.providers.map((p: Json) => p.id),
    ['openrouter', 'cloudflare', 'groq', 'nvidia', 'deepseek', 'openai', 'anthropic', 'local', 'google']);
  assert.equal(byId.groq.has_key, true); assert.equal(byId.groq.free, true); assert.equal(byId.groq.resting_until, null);
  assert.equal(byId.openai.has_key, true); assert.equal(byId.openai.free, false); assert.ok(byId.openai.resting_until);
  assert.equal(byId.anthropic.has_key, false);             // its only key was refused
  assert.equal(byId.cloudflare.has_key, true);             // Workers AI needs no key
  assert.equal(byId.google.has_key, false);
  assert.ok(!JSON.stringify(first).includes('ciphertext'));
  assert.deepEqual(first.tiers.fast[0], { name: 'openrouter', on: true });
  assert.equal(first.tiers.tiny[0].name, 'local');
  assert.deepEqual(first.tiers.strong.map((s: Json) => s.name), ['deepseek', 'openai', 'anthropic']);
  assert.deepEqual(first.revisions, { fast: 0, smart: 0, strong: 0, tiny: 0 });

  const order = [{ name: 'google', on: true }, { name: 'groq', on: false }, { name: 'cloudflare', on: true }];
  assert.equal((await call('/api/edots/ai-priority', 'PUT', { tier: 'fast', providers: order, revision: 0 }, chatter)).status, 403);
  assert.equal((await call('/api/edots/ai-priority', 'PUT', { tier: 'huge', providers: order, revision: 0 }, admin)).status, 400);
  assert.equal((await call('/api/edots/ai-priority', 'PUT', { tier: 'fast', providers: [{ name: 'madeup' }], revision: 0 }, admin)).status, 400);
  assert.equal((await call('/api/edots/ai-priority', 'PUT', { tier: 'fast', providers: [{ name: 'groq', on: false }], revision: 0 }, admin)).status, 400);
  const saved = await read(await call('/api/edots/ai-priority', 'PUT', { tier: 'fast', providers: order, revision: 0 }, admin));
  assert.deepEqual(saved.tiers.fast, order);
  assert.equal(saved.revisions.fast, 1);
  assert.equal(saved.revision, 1);
  const stale = await read(await call('/api/edots/ai-priority', 'PUT', { tier: 'fast', providers: order, revision: 0 }, admin), 409);
  assert.equal(stale.revision, 1);
  // other tiers keep their own revision
  assert.equal((await read(await call('/api/edots/ai-priority', 'PUT', { tier: 'smart', providers: ['groq', 'google'], revision: 0 }, admin))).revisions.smart, 1);
  const priority = await read(await worker('/api/edots/priority/fast'));
  assert.equal(priority.priority.updated_by, undefined);
  assert.deepEqual(priority.priority.providers, order);
});

test('agents: built-ins with the owner\'s rows on top, new agents, saves checked by revision, delete and test', async () => {
  const first = await read(await call('/api/edots/agents', 'GET', undefined, reader));
  assert.deepEqual(first.agents.map((a: Json) => a.name), ['ajio', 'myntra', 'flipkart', 'reports', 'stock', 'runs', 'analyst']);
  assert.ok(first.agents.every((a: Json) => a.builtin && a.id === a.name && a.revision === 0));
  assert.ok(first.tools.some((t: Json) => t.id === 'propose' && t.outward));
  assert.ok(first.actions.includes('ajiospf'));
  assert.ok(first.portals.includes('omsguru'));

  const ajio = first.agents[0];
  const edited = await read(await call('/api/edots/agents/ajio', 'PUT', { ...ajio, enabled: false, approval_rules: 'Tickets need my yes',
    daily_runs: 5 }, admin));
  assert.equal(edited.agent.enabled, false);
  assert.equal(edited.agent.builtin, true);
  assert.equal(edited.agent.revision, 1);
  assert.equal(edited.agent.approval_rules, 'Tickets need my yes');
  const conflict = await read(await call('/api/edots/agents/ajio', 'PUT', { ...ajio, revision: 0 }, admin), 409);
  assert.equal(conflict.revision, 1);
  assert.equal((await call('/api/edots/agents/ajio', 'PUT', { ...ajio, name: 'renamed', revision: 1 }, admin)).status, 400);
  assert.equal((await call('/api/edots/agents/ajio', 'PUT', { ...ajio, tools: ['launch_rockets'], revision: 1 }, admin)).status, 400);

  const created = await read(await call('/api/edots/agents', 'POST', { name: 'Returns Desk', role: 'Watches returns.', tools: ['read_file'],
    actions: ['returns'], portals: ['myntra'], tier: 'smart', daily_calls: 50, daily_runs: 3, approval_rules: '' }, admin), 201);
  assert.equal(created.agent.id, 'returns_desk');
  assert.equal(created.agent.builtin, false);
  assert.equal(created.agent.revision, 1);
  assert.equal((await call('/api/edots/agents', 'POST', { name: 'Returns desk', role: 'Again.' }, admin)).status, 409);
  assert.equal((await call('/api/edots/agents', 'POST', { name: 'ajio', role: 'Again.' }, admin)).status, 409);
  assert.equal((await call('/api/edots/agents', 'POST', { name: '9', role: 'x' }, admin)).status, 400);
  assert.equal((await call('/api/edots/agents', 'POST', { name: 'empty_role', role: ' ' }, admin)).status, 400);

  const list = await read(await call('/api/edots/agents', 'GET', undefined, chatter));
  assert.equal(list.agents.length, 8);
  assert.equal(list.agents[0].enabled, false);
  assert.equal(list.agents[0].daily_runs, 5);
  assert.equal(list.agents[7].tier, 'smart');

  await read(await call('/api/edots/agents/ajio', 'DELETE', undefined, admin), 400);
  assert.deepEqual(await read(await call('/api/edots/agents/returns_desk', 'DELETE', undefined, admin)), { deleted: true });
  await read(await call('/api/edots/agents/returns_desk', 'DELETE', undefined, admin), 404);
  await read(await call('/api/edots/agents/returns_desk', 'PUT', { name: 'returns_desk', role: 'x', revision: 1 }, admin), 404);
  await read(await call('/api/edots/agents/ajio/test', 'POST', { question: 'Any TAT breach?' }, admin), 501);
});

test('the built-in agents and the action list match the eDots core and agent.toml', () => {
  const config = readFileSync('../../edots/crates/edots-core/src/config.rs', 'utf8');
  const builtins = config.slice(config.indexOf('pub fn builtin_agents'));
  const core = [...builtins.matchAll(/agent\(\s*"([a-z_]+)",/g)].map((m) => m[1]);
  assert.deepEqual(BUILTIN_AGENTS.map((a) => a.name), core);
  const toml = readFileSync('../../agent.toml', 'utf8');
  const section = (name: string) => {
    const start = toml.indexOf(`\n[${name}]\n`);
    const rest = toml.slice(start + name.length + 3);
    return rest.slice(0, rest.search(/\n\[/) === -1 ? undefined : rest.search(/\n\[/));
  };
  const keys = (text: string) => [...text.matchAll(/^([a-z0-9]+) = \{/gm)].map((m) => m[1]);
  assert.deepEqual([...ACTIONS].sort(), [...new Set([...keys(section('actions')), ...keys(section('edots.actions'))])].sort());
  for (const agent of BUILTIN_AGENTS) for (const action of agent.actions) assert.ok(ACTIONS.includes(action), action);
});
