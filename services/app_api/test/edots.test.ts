// eDots's worker routes (worker/edots.js) against a local D1 with every migration, as the Rust agent calls them
// (edots/crates/edots-core/src/worker.rs).
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';
import { makeEdots } from '../../../worker/edots.js';

let server: TestHarness;
let db: D1Database;
before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc', secrets: { AUTH_SECRET: 'public-worker-test-secret-32-characters' } },
    { configPath: 'test/ops_stub/wrangler.jsonc' }] });
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
});
after(async () => { await server?.close(); });

const env = () => ({ AGENT_DB: db, DASHBOARD_TOKEN: 'edots-token' } as Record<string, unknown>);
const edots = makeEdots({ trimChance: 1 });
const call = (path: string, method = 'GET', body?: unknown, auth = 'Bearer edots-token') => edots.route(
  new Request('https://worker.test' + path, { method, headers: { Authorization: auth, 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body) }),
  env(), new URL('https://worker.test' + path).pathname) as Promise<Response>;

const task = { id: 'a1b2c3d4e5f60718', title: 'AJIO SPF claims', source: 'telegram', chat: 'owner-chat', status: 'working',
  created: 1_766_000_000, updated: 1_766_000_000, result: '', tokens: 0, cost_usd: 0 };

test('only /api/edots/ paths are answered, and only with the bearer token', async () => {
  assert.equal(edots.route(new Request('https://worker.test/api/memory/notes'), env(), '/api/memory/notes'), null);
  assert.equal((await call('/api/edots/tasks', 'GET', undefined, 'Bearer wrong')).status, 403);
  assert.equal((await call('/api/edots/tasks', 'GET', undefined, '')).status, 403);
  assert.equal((await call('/api/edots/nothing')).status, 404);
  assert.equal((await call('/api/edots/tasks', 'POST', '{not json')).status, 400);
  assert.equal((await call('/api/edots/tasks', 'POST', { ...task, status: 'unknown' })).status, 400);
});

test('a task is created, updated and read back as its page with steps, runs and approvals', async () => {
  const now = Math.floor(Date.now() / 1000);
  let res = await call('/api/edots/tasks', 'POST', task);
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { ok: true });
  res = await call('/api/edots/tasks/' + task.id, 'PUT', { ...task, status: 'waiting_you', updated: 1_766_000_100, tokens: 1200, cost_usd: 0.25 });
  assert.equal(res.status, 200);
  assert.equal((await call('/api/edots/steps', 'POST', { task_id: task.id, agent: 'coordinator', kind: 'plan',
    text: 'x'.repeat(9000), at: now - 10 })).status, 200);
  assert.equal((await call('/api/edots/steps', 'POST', { task_id: task.id, agent: 'ajio', kind: 'tool_call', text: 'read', at: now - 5 })).status, 200);
  assert.equal((await call('/api/edots/steps', 'POST', { task_id: task.id, agent: 'old', kind: 'thought', text: 'old', at: now - 40 * 86_400 })).status, 200);
  assert.equal((await call('/api/edots/steps', 'POST', { task_id: task.id, agent: 'ajio', kind: 'nap', text: 'x', at: 1 })).status, 400);
  assert.equal((await call('/api/edots/runs/run1', 'PUT', { id: 'run1', task_id: task.id, action: 'ajiospf', workflow: 'ajio-spf.yml',
    inputs: { mode: 'claims' }, github_run_id: null, status: 'queued', started: 1_766_000_030, finished: null })).status, 200);
  assert.equal((await call('/api/edots/approvals/ap1', 'PUT', { id: 'ap1', task_id: task.id, action: 'ajiospf', inputs: { n: 37 },
    summary: 'raises 37 SPF claims on AJIO', status: 'pending', expires: 1_766_086_400 })).status, 200);

  res = await call('/api/edots/tasks/' + task.id);
  assert.equal(res.status, 200);
  const page = await res.json() as any;
  assert.deepEqual(page.task, { ...task, status: 'waiting_you', updated: 1_766_000_100, tokens: 1200, cost_usd: 0.25 });
  assert.deepEqual(page.steps.map((s: any) => s.agent), ['coordinator', 'ajio']);   // the 40-day-old step was trimmed
  assert.equal(page.steps[0].kind, 'plan');
  assert.equal(page.steps[0].text.length, 8000);
  assert.deepEqual(page.runs, [{ id: 'run1', task_id: task.id, action: 'ajiospf', workflow: 'ajio-spf.yml', inputs: { mode: 'claims' },
    github_run_id: null, status: 'queued', started: 1_766_000_030, finished: null }]);
  assert.deepEqual(page.approvals[0].inputs, { n: 37 });

  assert.equal((await call('/api/edots/tasks/missing0000000000')).status, 404);
  const list = await (await call('/api/edots/tasks?status=waiting_you&limit=5')).json() as any;
  assert.deepEqual(list.tasks.map((t: any) => t.id), [task.id]);
  assert.equal(((await (await call('/api/edots/tasks?status=done')).json()) as any).tasks.length, 0);
  assert.equal(((await (await call('/api/edots/approvals?status=pending')).json()) as any).approvals.length, 1);
});

test('the provider order is saved only over the revision that was read (409 with the current one otherwise)', async () => {
  assert.deepEqual(await (await call('/api/edots/priority/fast')).json(), { priority: null });
  const providers = [{ name: 'groq', on: true }, { name: 'google', on: false }];
  let res = await call('/api/edots/priority/fast', 'PUT', { tier: 'fast', providers, revision: 0 });
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { revision: 1 });
  res = await call('/api/edots/priority/fast', 'PUT', { tier: 'fast', providers, revision: 0 });
  assert.equal(res.status, 409);
  assert.equal((await res.json() as any).revision, 1);
  res = await call('/api/edots/priority/fast', 'PUT', { tier: 'fast', providers: [{ name: 'openrouter', on: true }], revision: 1 });
  assert.deepEqual(await res.json(), { revision: 2 });
  assert.equal((await call('/api/edots/priority/fast', 'PUT', { tier: 'fast', providers: [{ name: 'madeup' }], revision: 2 })).status, 400);
  assert.deepEqual(await (await call('/api/edots/priority/fast')).json(),
    { priority: { tier: 'fast', providers: [{ name: 'openrouter', on: true }], revision: 2 } });
  const history = await db.prepare("SELECT revision FROM edots_ai_priority_history WHERE tier='fast' ORDER BY revision").all();
  assert.deepEqual(history.results.map((r: any) => r.revision), [1, 2]);
  assert.equal((await call('/api/edots/priority/fast', 'DELETE')).status, 200);
  assert.deepEqual(await (await call('/api/edots/priority/fast')).json(), { priority: null });
  res = await call('/api/edots/priority/fast', 'PUT', { tier: 'fast', providers, revision: 0 });
  assert.deepEqual(await res.json(), { revision: 3 });   // revisions go on after a reset
  assert.equal((await call('/api/edots/priority/huge')).status, 404);
});

test('a daily quota gives out exactly its limit', async () => {
  const take = async () => (await (await call('/api/edots/quota', 'POST', { key: 'agent:ajio', limit: 2 })).json() as any).ok;
  assert.deepEqual([await take(), await take(), await take()], [true, true, false]);
  assert.equal((await (await call('/api/edots/quota', 'POST', { key: 'agent:other', limit: 0 })).json() as any).ok, false);
});

test('model calls add up to today\'s spend; profiles, rules and MCP tokens', async () => {
  const at = Math.floor(Date.now() / 1000);
  for (const cost of [0.5, 0.25])
    assert.equal((await call('/api/edots/calls', 'POST', { task_id: task.id, agent: 'ajio', provider: 'groq', model: 'm', key_id: 'env:1',
      tier: 'fast', tokens_in: 10, tokens_out: 5, cost_usd: cost, ms: 300, outcome: 'ok', at })).status, 200);
  assert.deepEqual(await (await call('/api/edots/spent')).json(), { usd: 0.75 });

  assert.equal((await call('/api/edots/profiles/ajio', 'PUT', { name: 'ajio', role: 'Owns AJIO.', tools: ['read'], actions: [],
    portals: ['ajio'], tier: 'fast', daily_calls: 100, enabled: false, builtin: true })).status, 200);
  assert.equal((await call('/api/edots/profiles/Bad-Name', 'PUT', { name: 'Bad-Name', role: 'x' })).status, 400);
  assert.deepEqual(await (await call('/api/edots/profiles')).json(), { profiles: [{ name: 'ajio', role: 'Owns AJIO.', tools: ['read'],
    actions: [], portals: ['ajio'], tier: 'fast', daily_calls: 100, enabled: false, builtin: false, approval_rules: '', daily_runs: 20,
    revision: 1 }] });
  // with a revision the save goes only over the one that was read; the app's extras are kept
  let saved = await call('/api/edots/profiles/ajio', 'PUT', { role: 'Owns AJIO.', revision: 0 });
  assert.equal(saved.status, 409);
  assert.equal((await saved.json() as any).revision, 1);
  saved = await call('/api/edots/profiles/ajio', 'PUT', { role: 'Owns AJIO.', approval_rules: 'Tickets need my yes', daily_runs: 4, revision: 1 });
  assert.deepEqual(await saved.json(), { ok: true, revision: 2 });
  const profile = (await (await call('/api/edots/profiles')).json() as any).profiles[0];
  assert.equal(profile.approval_rules, 'Tickets need my yes');
  assert.equal(profile.daily_runs, 4);
  assert.equal((await call('/api/edots/profiles/fresh_one', 'PUT', { role: 'New.', revision: 3 })).status, 409);
  assert.deepEqual(await (await call('/api/edots/profiles/fresh_one', 'PUT', { role: 'New.', revision: 0 })).json(), { ok: true, revision: 1 });
  assert.equal((await call('/api/edots/profiles/fresh_one', 'PUT', { role: 'New.', revision: 'x' })).status, 400);
  assert.equal((await call('/api/edots/profiles/fresh_one', 'DELETE')).status, 200);
  assert.equal((await call('/api/edots/profiles/fresh_one', 'DELETE')).status, 404);
  assert.equal((await call('/api/edots/profiles/Bad-Name', 'DELETE')).status, 400);

  await db.prepare("INSERT INTO edots_rule(id,text,scope,created,source) VALUES('r1','Never close a Myntra SPF ticket','myntra',1,'telegram')").run();
  assert.deepEqual(await (await call('/api/edots/rules')).json(), { rules: [{ id: 'r1', text: 'Never close a Myntra SPF ticket', scope: 'myntra', created: 1 }] });

  const hash = 'a'.repeat(64);
  await db.prepare("INSERT INTO edots_mcp_token(hash,client,scopes,created) VALUES(?,'laptop','[\"read\"]',1)").bind(hash).run();
  assert.deepEqual(await (await call('/api/edots/mcp/verify', 'POST', { hash })).json(), { client: 'laptop', scopes: ['read'] });
  assert.equal((await call('/api/edots/mcp/verify', 'POST', { hash: 'b'.repeat(64) })).status, 404);
  await db.prepare('UPDATE edots_mcp_token SET revoked=2 WHERE hash=?').bind(hash).run();
  assert.equal((await call('/api/edots/mcp/verify', 'POST', { hash })).status, 404);
});

test('recipes are saved by name, listed and deleted', async () => {
  const recipe = { about: 'AJIO late pickups', steps: [{ tool: 'start_runner', args: { action: 'ajiotat' } },
    { tool: 'run_query', args: { files: ['tat.csv'], sql: 'select 1' } }] };
  assert.equal((await call('/api/edots/recipes/ajio_late', 'PUT', recipe)).status, 200);
  assert.equal((await call('/api/edots/recipes/Bad Name', 'PUT', recipe)).status, 400);
  assert.equal((await call('/api/edots/recipes/empty', 'PUT', { steps: [] })).status, 400);
  const list = await (await call('/api/edots/recipes')).json() as any;
  assert.equal(list.recipes.length, 1);
  assert.equal(list.recipes[0].name, 'ajio_late');
  assert.deepEqual(list.recipes[0].steps, recipe.steps);
  assert.equal((await call('/api/edots/recipes/ajio_late', 'DELETE')).status, 200);
  assert.equal((await call('/api/edots/recipes/ajio_late', 'DELETE')).status, 404);
});

test('an MCP token is made once, checked by its hash, capped per day and revoked', async () => {
  const capped = makeEdots({ trimChance: 0, mcpDailyCalls: 2 });
  const req = (path: string, method = 'GET', body?: unknown) => capped.route(new Request('https://worker.test' + path,
    { method, headers: { Authorization: 'Bearer edots-token', 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body) }), env(), path) as Promise<Response>;
  assert.equal((await req('/api/edots/mcp/tokens', 'POST', { client: 'ravan', scopes: ['approve'] })).status, 400);
  const made = await (await req('/api/edots/mcp/tokens', 'POST', { client: 'ravan', scopes: ['read', 'run_auto'] })).json() as any;
  assert.match(made.token, /^edots_[0-9a-f]{48}$/);
  const digest = [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(made.token)))]
    .map((b) => b.toString(16).padStart(2, '0')).join('');
  const verify = () => req('/api/edots/mcp/verify', 'POST', { hash: digest });
  assert.deepEqual(await (await verify()).json(), { client: 'ravan', scopes: ['read', 'run_auto'] });
  assert.equal((await verify()).status, 200);
  assert.equal((await verify()).status, 429);
  const list = await (await req('/api/edots/mcp/tokens')).json() as any;
  assert.ok(list.tokens.some((t: any) => t.client === 'ravan' && !('hash' in t)));
  assert.equal(((await (await req('/api/edots/mcp/revoke', 'POST', { client: 'ravan' })).json()) as any).revoked, 1);
  assert.equal((await verify()).status, 404);
});
