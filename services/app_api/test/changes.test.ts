// What the dashboard added to the Telegram worker (worker/control.js, changes.js, agent.js): the live overview, the
// owner's rules and code changes. A local D1 with every migration; GitHub and Telegram are the stub below.
import { after, before, beforeEach, test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';
import { makeAgent } from '../../../worker/agent.js';

const SHA = 'a'.repeat(40), REPO = 'example/test';
let server: TestHarness, db: D1Database, original: typeof fetch;
const stored = new Map<string, string>();
const kv = {
  get: async (k: string, type?: string) => { const v = stored.get(k); return v === undefined ? null : type === 'json' ? JSON.parse(v) : v; },
  put: async (k: string, v: string) => { stored.set(k, v); }, delete: async (k: string) => { stored.delete(k); },
};
type Call = { method: string; path: string; body: any };
let calls: Call[] = [];
let github: (path: string, method: string) => unknown = () => undefined;
const env = { AGENT_DB: undefined as unknown as D1Database, AGENT_KV: kv, AGENT_TOKEN: 'test-token', TELEGRAM_BOT_TOKEN: 'bot',
  ALLOWED_CHAT_IDS: 'owner-chat', EXTRA_CHAT_IDS: 'extra-chat', AGENT_ACTIONS: {
    report: { workflow: 'report.yml', inputs: ['day'], auto: true, about: 'A report' },
    inventory: { workflow: 'inventory.yml', inputs: ['dry_run'], about: 'Push the inventory' },
    codechange: { workflow: 'code-change.yml', inputs: ['request'], about: 'Change the code', always_ask: true } } };
const agent = makeAgent({ repo: REPO, allowedChat: (_: unknown, id: string) => ['owner-chat', 'extra-chat'].includes(id), ownerChat: (_: unknown, id: string) => id === 'owner-chat' });
const post = async (path: string, body: object) => {
  const r = await agent.route(new Request('https://worker.test' + path, { method: 'POST', headers: { Authorization: 'Bearer test-token', 'Content-Type': 'application/json' },
    body: JSON.stringify(body) }), env, path) as Response;
  return { status: r.status, out: await r.json() as any };
};
const owner = { source: 'app', userId: 'dash-owner' };
const JOB = '20000000-0000-4000-8000-000000000001', job = { source: 'job', jobId: JOB };
const control = (operation: string, args: object = {}, actor: object = owner, confirmed = true) => post('/api/control', { actor, operation, args, confirmed });
const workspace = async () => (await agent.route(new Request('https://worker.test/api/app/workspace', { headers: { Authorization: 'Bearer test-token' } }), env, '/api/app/workspace') as Response).json() as Promise<any>;
const started = () => calls.filter((c) => c.path.endsWith('/dispatches')).map((c) => c.path.split('/').at(-2));

before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc', secrets: { AUTH_SECRET: 'public-changes-test-secret-32-characters' } }, { configPath: 'test/ops_stub/wrangler.jsonc' }] });
  await server.listen();
  db = env.AGENT_DB = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
  await db.prepare("INSERT INTO user(id,name,email,created_at,updated_at) VALUES('dash-owner','Owner','dash@example.test',1,1)").run();
  await db.prepare("UPDATE app_access SET status='active',role_id='admin' WHERE user_id='dash-owner'").run();
  original = globalThis.fetch;
  globalThis.fetch = (async (url: unknown, init?: RequestInit) => {
    const u = new URL(String(url)), method = init?.method || 'GET';
    if (u.host !== 'api.github.com') return Response.json({ ok: true });
    const path = (u.pathname + u.search).replace(`/repos/${REPO}`, '');
    calls.push({ method, path, body: init?.body ? JSON.parse(String(init.body)) : null });
    const answer = github(path, method);
    if (answer instanceof Response) return answer;
    if (answer !== undefined) return Response.json(answer);
    if (path.endsWith('/dispatches')) return Response.json({ workflow_run_id: 7000 + calls.length });
    return path.includes('/runs') ? Response.json({ workflow_runs: [] }) : Response.json({ message: 'Not Found' }, { status: 404 });
  }) as typeof fetch;
});
after(async () => { globalThis.fetch = original; await server?.close(); });
beforeEach(async () => {
  calls = []; github = () => undefined; stored.clear();
  await db.batch(['agent_cache', 'agent_rule', 'agent_change', 'agent_approval', 'app_chat_job', 'agent_note'].map((t) => db.prepare(`DELETE FROM ${t}`)));
  await db.prepare("INSERT INTO app_chat_job(id,user_id,question,status,created_at,updated_at) VALUES(?,'dash-owner','test','running',?,?)").bind(JOB, Date.now(), Date.now()).run();
});

test('the owner decides which workings start without asking, and every way in follows it', async () => {
  const asks = async () => Object.fromEntries((await control('rules.list')).out.rules.map((r: any) => [r.action, [r.ask, r.fixed]]));
  assert.deepEqual(await asks(), { report: [false, false], inventory: [true, false], codechange: [true, true] });
  // as agent.toml says: the chat's request for the inventory waits, the report starts
  assert.ok((await control('workflow.run', { action: 'inventory' }, job)).out.proposed);
  assert.equal((await control('workflow.run', { action: 'report' }, job)).out.started, 'report.yml');
  assert.equal((await post('/api/run', { action: 'inventory', chat_id: 'owner-chat' })).status, 403);
  // the owner lets the inventory start and wants to be asked for the report
  assert.equal((await control('rules.set', { action: 'inventory', ask: false })).status, 200);
  assert.equal((await control('rules.set', { action: 'report', ask: true })).status, 200);
  assert.deepEqual(await asks(), { report: [true, false], inventory: [false, false], codechange: [true, true] });
  calls = [];
  assert.equal((await control('workflow.run', { action: 'inventory' }, job)).out.started, 'inventory.yml');
  assert.equal((await post('/api/run', { action: 'inventory', chat_id: 'owner-chat' })).out.started, 'inventory.yml');
  assert.equal((await post('/api/approval', { action: 'inventory', chat_id: 'owner-chat', summary: 'x' })).out.started, 'inventory.yml');
  assert.ok((await control('workflow.run', { action: 'report' }, job)).out.proposed);
  assert.equal((await post('/api/run', { action: 'report', chat_id: 'owner-chat' })).status, 403);
  assert.deepEqual(started(), ['inventory.yml', 'inventory.yml', 'inventory.yml']);
  // a chat that is not the owner's still asks
  assert.ok((await post('/api/approval', { action: 'inventory', chat_id: 'extra-chat', summary: 'x' })).out.id);
  // back to the usual: no row is kept
  await control('rules.set', { action: 'inventory', ask: true });
  await control('rules.set', { action: 'report', ask: false });
  assert.equal((await db.prepare('SELECT COUNT(*) n FROM agent_rule').first<{ n: number }>())!.n, 0);
});

test('some things always ask, and no model or extra chat can change a rule or make a change live', async () => {
  assert.match((await control('rules.set', { action: 'codechange', ask: false })).out.error, /always asks/);
  await db.prepare("INSERT INTO agent_rule VALUES('codechange',0,1,'someone')").run();       // even a row in the table
  assert.ok((await control('workflow.run', { action: 'codechange', inputs: { request: 'x' } }, job)).out.proposed);
  for (const [operation, args] of [['rules.set', { action: 'inventory', ask: false }], ['change.live', { pr: 3, sha: SHA }], ['change.undo', { pr: 3 }], ['change.drop', { pr: 3 }]] as const) {
    assert.equal((await control(operation, args, job)).status, 403, operation);
    assert.equal((await control(operation, args, { source: 'telegram', chatId: 'extra-chat' })).status, 403, operation);
  }
  assert.deepEqual(started(), []);
  assert.equal((await db.prepare('SELECT COUNT(*) n FROM agent_approval').first<{ n: number }>())!.n, 1, 'only the code change waits');
});

// as on GitHub, a run with a higher number started later (a second here), whatever the clock does while the test is written down
const START = Date.now() - 1000_000;
const ghRun = (id: number, file: string, more: object = {}) => {
  const at = new Date(START + id * 1000).toISOString();
  return { id, workflow_id: file === 'report.yml' ? 1 : file === 'inventory.yml' ? 2 : 3, path: '.github/workflows/' + file, name: file,
    status: 'completed', conclusion: 'success', created_at: at, run_started_at: at, updated_at: at, html_url: 'https://github.test/' + id, ...more };
};
const workflows = [['Reports - Report', 'report.yml'], ['Ops - Inventory', 'inventory.yml'], ['Dev - Tests', 'tests.yml'], ['Old - One', 'old.yml']]
  .map(([name, file], i) => ({ id: file === 'old.yml' ? 3 : file === 'tests.yml' ? 9 : i + 1, name, path: '.github/workflows/' + file, state: 'active' }));

test('the overview is kept for seconds in D1, read fresh after a tap, and names why a run failed', async () => {
  let runs = [ghRun(12, 'inventory.yml', { conclusion: 'failure' }), ghRun(11, 'report.yml')];
  github = (path) => path.startsWith('/actions/workflows?') ? { workflows } : path.startsWith('/actions/runs?') ? { workflow_runs: runs }
    : path.startsWith('/actions/workflows/3/runs') ? { workflow_runs: [ghRun(1, 'old.yml', { run_started_at: '2026-01-02T00:00:00Z', updated_at: '2026-01-02T00:03:00Z' })] } : undefined;
  await db.prepare("INSERT INTO agent_note(id,kind,text,tags,source,uses,created,updated) VALUES('abcdef12','incident','inventory.yml: 23 Dec run 12: ❌ The run failed after 0.5 min 🔍 Cause: the login expired 📦 Affected: 3 channels','[]','watch',0,1,?)")
    .bind(Math.floor(Date.now() / 1000)).run();
  await control('workflow.run', { action: 'inventory' }, job);          // waits for the owner
  calls = [];
  const first = await workspace();
  assert.equal(first.github, 'ok');
  assert.deepEqual(first.runs.map((r: any) => [r.id, r.status, r.action]), [['12', 'failed', 'inventory'], ['11', 'completed', 'report'], ['1', 'completed', null]]);
  assert.deepEqual(first.runs[0].why, { what: 'The run failed after 0.5 min', cause: 'the login expired', affected: '3 channels' });
  assert.deepEqual(first.workflows.map((w: any) => [w.id, w.status]), [['old', 'completed'], ['inventory', 'failed'], ['report', 'completed']]);
  assert.equal(first.approvals.length, 1); assert.equal(first.approvals[0].action, 'inventory');
  assert.ok(first.today <= Date.now() && Date.now() - first.today < 86400000);
  assert.ok(calls.some((c) => c.path.includes('event=workflow_dispatch')), 'the watcher\'s own runs do not fill the page');
  const asked = calls.length;
  await workspace();
  assert.equal(calls.length, asked, 'a second look within seconds asks GitHub nothing');
  runs = [ghRun(13, 'report.yml', { status: 'in_progress', conclusion: null }), ...runs];
  const out = (await control('workflow.run', { action: 'report' })).out;
  assert.match(out.run, /^70\d\d$/, 'the run GitHub started is named');
  calls = [];
  const second = await workspace();
  assert.equal(second.runs[0].status, 'running');
  assert.deepEqual(calls.map((c) => c.path.split('?')[0]), ['/actions/runs'], 'the old working\'s last run and the workflow list are remembered');
  assert.equal(stored.has('app:workspace'), false, 'nothing of it is written to KV');
  assert.equal(second.since, 0, 'every run there is was read');
  // a full page: runs older than its oldest one were not read, so the page may not say of them that they never started
  const oldest = Date.now() - 80 * 60000;
  runs = Array.from({ length: 81 }, (_, i) => ghRun(200 - i, 'report.yml', { run_started_at: new Date(oldest + (80 - i) * 60000).toISOString() }));
  await control('workflow.run', { action: 'report' });
  assert.equal((await workspace()).since, oldest);
});

const pr = (number: number, ref: string, more: object = {}) => ({ number, title: 'Change ' + number, state: 'open', merged_at: null, closed_at: null, created_at: '2026-12-23T05:00:00Z',
  updated_at: '2026-12-23T05:00:00Z', html_url: 'https://github.test/pull/' + number, body: "Built by Claude on the agent's codechange request: https://x\n\nAdds a column.\n\nCheck the change before merging.\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)",
  head: { ref, sha: SHA, repo: { full_name: REPO } }, base: { ref: 'main' }, ...more });
const merged = { state: 'closed', merged_at: '2026-12-23T06:00:00Z' };

test('a code change is asked for in private, followed while it is built, and listed with what became of it', async () => {
  const asked = (await control('change.ask', { request: '  Add the packer name to the VMS sheet  ' })).out;
  assert.match(asked.run, /^7\d+$/);
  const sent = calls.find((c) => c.path.includes('code-change.yml/dispatches'))!;
  assert.equal(sent.body.inputs.request, 'Add the packer name to the VMS sheet');
  const run = (id: string | number, more: object = {}) => ({ id, display_title: 'Agent - Code change', status: 'completed', conclusion: 'success', run_started_at: new Date().toISOString(), updated_at: new Date().toISOString(), html_url: 'https://github.test/r', ...more });
  let pulls: object[] = [pr(8, 'someones-fork', { head: { ref: 'x', sha: SHA, repo: { full_name: 'stranger/test' } } }), pr(5, 'undo/4', merged), pr(4, 'ai-change/40', merged), pr(3, 'ai-change/30', merged), pr(2, 'ai-fix/x-1', { state: 'closed' })];
  let builds: object[] = [run(asked.run, { status: 'in_progress', conclusion: null })], checks: object[] = [], turning: object[] = [];
  github = (path) => path.startsWith('/pulls?') ? pulls : /^\/pulls\/\d+$/.test(path) ? { ...(pulls.find((p: any) => path.endsWith('/' + p.number)) as object), changed_files: 2, additions: 9, deletions: 1, mergeable: true }
    : path.includes('/check-runs') ? { check_runs: checks } : path.includes('code-change.yml/runs') ? { workflow_runs: builds } : path.includes('change-live.yml/runs') ? { workflow_runs: turning } : undefined;
  const list = async () => { await db.prepare('DELETE FROM agent_cache').run(); return (await control('change.list')).out; };
  const states = (out: any) => Object.fromEntries(out.items.map((i: any) => [i.pull?.number ?? 'ask', i.state]));
  let out = await list();
  assert.deepEqual(states(out), { ask: 'building', 4: 'undone', 3: 'live', 2: 'dropped' });
  assert.equal(out.items.find((i: any) => i.state === 'building').request, 'Add the packer name to the VMS sheet');
  assert.equal(out.items.find((i: any) => i.pull?.number === 4).undoneBy, 5);
  // it ended with a pull request: its checks run, one fails, all pass
  builds = [run(asked.run)]; pulls = [pr(9, 'ai-change/' + asked.run), ...pulls];
  assert.equal(states(await list())[9], 'checking');
  checks = [{ name: 'pytest', status: 'completed', conclusion: 'failure' }, { name: 'ruff', status: 'completed', conclusion: 'success' }];
  assert.equal(states(await list())[9], 'failed');
  assert.match((await control('change.live', { pr: 9, sha: SHA })).out.error, /A check failed/);
  checks = [{ name: 'pytest', status: 'completed', conclusion: 'success' }];
  out = await list();
  const ready = out.items.find((i: any) => i.pull?.number === 9);
  assert.deepEqual([ready.state, ready.request, ready.by, ready.pull.summary, ready.pull.files], ['ready', 'Add the packer name to the VMS sheet', 'Owner', 'Adds a column.', 2]);
  assert.equal(states(out).ask, undefined, 'one line per change');
  // its checks can be started again on its own branch, unless it touches the checks themselves
  let files = [{ filename: 'worker/agent.js' }];
  const before = github;
  github = (path, method) => path.includes('/files') ? files : before(path, method);
  calls = [];
  assert.equal((await control('change.check', { pr: 9 })).out.checking, true);
  assert.deepEqual(calls.filter((c) => c.method === 'POST').map((c) => [c.path.split('/').at(-2), c.body.ref]), [['tests.yml', 'ai-change/' + asked.run], ['lint.yml', 'ai-change/' + asked.run]]);
  files = [{ filename: '.github/workflows/tests.yml' }];
  assert.match((await control('change.check', { pr: 9 })).out.error, /touches the checks/);
  // live only at the very commit the owner looked at, once
  assert.match((await control('change.live', { pr: 9, sha: 'b'.repeat(40) })).out.error, /not the one you looked at/);
  assert.equal((await control('change.live', { pr: 8, sha: SHA })).status, 403);
  assert.match((await control('change.undo', { pr: 9 })).out.error, /Only a change that is live/);
  calls = [];
  assert.equal((await control('change.live', { pr: 9, sha: SHA })).out.mode, 'live');
  assert.deepEqual(calls.find((c) => c.method === 'POST')!.body.inputs, { pr: '9', mode: 'live', sha: SHA });
  turning = [run(99, { display_title: 'Change #9: live', status: 'queued', conclusion: null })];
  assert.equal(states(await list())[9], 'going_live');
  assert.match((await control('change.live', { pr: 9, sha: SHA })).out.error, /already on its way/);
});

test('a request that came to nothing says why; one GitHub refuses is not kept', async () => {
  const { run } = (await control('change.ask', { request: 'Read the prices from another site' })).out;
  assert.equal((await post('/api/change/result', { run, note: 'NOT DONE: it needs a login' })).out.saved, true);
  assert.equal((await post('/api/change/result', { run: 'x; drop', note: 'n' })).status, 400);
  github = (path) => path.startsWith('/pulls?') ? [] : path.includes('code-change.yml/runs') ? { workflow_runs: [{ id: run, status: 'completed', conclusion: 'success', run_started_at: new Date().toISOString(), updated_at: new Date().toISOString() }] } : undefined;
  const item = (await control('change.list')).out.items[0];
  assert.deepEqual([item.state, item.note], ['not_done', 'NOT DONE: it needs a login']);
  github = (path) => path.endsWith('/dispatches') ? Response.json({ message: 'no' }, { status: 403 }) : undefined;
  assert.equal((await control('change.ask', { request: 'Something else entirely' })).status, 502);
  assert.equal((await db.prepare('SELECT COUNT(*) n FROM agent_change').first<{ n: number }>())!.n, 1);
  assert.equal((await control('change.ask', { request: 'short' })).status, 400);
});

test('the steps of a run are read, in the owner\'s words', async () => {
  github = (path) => path.includes('/jobs') ? { jobs: [{ name: 'run', status: 'in_progress', started_at: 'x', steps: [
    { name: 'Set up', status: 'completed', conclusion: 'success' }, { name: 'Run the bot', status: 'in_progress' }, { name: 'Upload', status: 'queued' }] }] } : undefined;
  const out = (await control('workflow.steps', { runId: '12' })).out;
  assert.deepEqual(out.jobs[0].steps.map((s: any) => s.state), ['done', 'running', 'waiting']);
  assert.equal((await control('workflow.steps', { runId: '12; rm' })).status, 400);
});

test('a chat question names the run that answers it and can be stopped; a late answer changes nothing', async () => {
  await db.prepare('DELETE FROM app_chat_job').run();
  const me = { userId: 'dash-owner' };
  const sent = await post('/api/app/chat', { ...me, text: 'How was the sale yesterday?' });
  assert.equal(sent.status, 202);
  assert.match(sent.out.run, /^70\d\d$/);
  assert.equal((await post('/api/app/chat/history', me)).out.messages[0].run, sent.out.run);
  assert.equal((await agent.route(new Request('https://worker.test/api/app/chat/job/' + sent.out.id, { headers: { Authorization: 'Bearer test-token' } }), env, '/api/app/chat/job/' + sent.out.id) as Response).status, 200, 'the agent took it');
  calls = [];
  assert.equal((await post('/api/app/chat/stop', { userId: 'someone-else' })).status, 403);
  assert.equal((await post('/api/app/chat/stop', me)).out.stopped, sent.out.id);
  assert.deepEqual(calls.map((c) => [c.method, c.path]), [['POST', `/actions/runs/${sent.out.run}/cancel`]]);
  const late = new Request('https://worker.test/api/app/chat/job/' + sent.out.id, { method: 'PUT', headers: { Authorization: 'Bearer test-token', 'Content-Type': 'application/json' }, body: JSON.stringify({ status: 'completed', answer: 'too late' }) });
  assert.equal((await agent.route(late, env, '/api/app/chat/job/' + sent.out.id) as Response).status, 409);
  const [message] = (await post('/api/app/chat/history', me)).out.messages;
  assert.deepEqual([message.status, message.answer], ['failed', 'Stopped.']);
  assert.equal((await post('/api/app/chat/stop', me)).status, 409, 'nothing left to stop');
  assert.equal((await post('/api/app/chat', { ...me, text: 'And today?' })).status, 202, 'the next question goes through at once');
});
