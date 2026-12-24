// GitHub's secrets and variables from the dashboard (worker/github.js): who may, what is sent to GitHub, and what never
// leaves a trace. GitHub is the stub below, D1 a local one with every migration.
import { after, before, beforeEach, test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';
import { makeAgent } from '../../../worker/agent.js';

const REPO = 'example/test', SEALED = Buffer.alloc(70, 7).toString('base64'), NEW = 'made_up_new_token_0123456789';
const names = { workings: ['Reports - Daily sale'], groups: [{ title: 'Logins', names: [{ name: 'SHOP_PASSWORD', secret: true, about: 'Password', used: [0] }, { name: 'SHOP_USER', secret: true, about: 'User', used: [0] }] },
  { title: 'Switches', names: [{ name: 'LIVE', secret: false, about: 'Post', usual: '0', used: [0], choices: [{ value: '0', label: 'Practice' }, { value: '1', label: 'Live' }] }, { name: 'DAYS', secret: false, about: 'Days', usual: '7', used: [0] }] }] };
let server: TestHarness, db: D1Database, original: typeof fetch;
let calls: { method: string; path: string; body: any; token: string }[] = [], github: (path: string, method: string, token: string) => Response | undefined = () => undefined;
const env: Record<string, unknown> = { AGENT_TOKEN: 'test-token', GITHUB_TOKEN: 'first', KEYS_SECRET: 'public-github-test-secret-32-characters', ALLOWED_CHAT_IDS: 'owner-chat', TELEGRAM_BOT_TOKEN: 'bot', AGENT_ACTIONS: {},
  AGENT_KV: { get: async () => null, put: async () => undefined, delete: async () => undefined } };
const make = () => makeAgent({ repo: REPO, repositoryNames: names, allowedChat: () => true, ownerChat: (_: unknown, id: string) => id === 'owner-chat' });
let agent = make();
const owner = { source: 'app', userId: 'gh-owner' };
const control = async (operation: string, args: object = {}, actor: object = owner, extra: object = { confirmed: true }) => {
  const r = await agent.route(new Request('https://worker.test/api/control', { method: 'POST', headers: { Authorization: 'Bearer test-token' }, body: JSON.stringify({ actor, operation, args, ...extra }) }), env, '/api/control') as Response;
  return { status: r.status, out: await r.json() as any };
};
const writes = () => calls.filter((c) => c.method !== 'GET');

before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc', secrets: { AUTH_SECRET: 'public-github-test-secret-32-characters' } }, { configPath: 'test/ops_stub/wrangler.jsonc' }] });
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB; env.AGENT_DB = db;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
  for (const [id, role] of [['gh-owner', 'admin'], ['gh-viewer', 'viewer']]) {
    await db.prepare('INSERT INTO user(id,name,email,created_at,updated_at) VALUES(?,?,?,1,1)').bind(id, id, id + '@example.test').run();
    await db.prepare("UPDATE app_access SET status='active',role_id=? WHERE user_id=?").bind(role, id).run();
  }
  original = globalThis.fetch;
  globalThis.fetch = (async (url: unknown, init?: RequestInit) => {
    const u = new URL(String(url)), method = init?.method || 'GET', token = new Headers(init?.headers).get('Authorization')!.slice(7);
    if (u.host !== 'api.github.com') return Response.json({ ok: true });
    const path = (u.pathname + u.search).replace(`/repos/${REPO}`, '');
    calls.push({ method, path, body: init?.body ? JSON.parse(String(init.body)) : null, token });
    return github(path, method, token) || Response.json({ message: 'Not Found' }, { status: 404 });
  }) as typeof fetch;
});
after(async () => { globalThis.fetch = original; await server?.close(); });
beforeEach(async () => { calls = []; github = () => undefined; agent = make(); await db.batch(['github_token', 'agent_control_event', 'agent_approval'].map((t) => db.prepare('DELETE FROM ' + t))); });
const lists = (path: string) => path.startsWith('/actions/secrets?') ? Response.json({ total_count: 2, secrets: [{ name: 'SHOP_PASSWORD', updated_at: '2026-12-01T00:00:00Z' }, { name: 'OLD_ONE', updated_at: '2026-01-01T00:00:00Z' }] })
  : path.startsWith('/actions/variables?') ? Response.json({ total_count: 1, variables: [{ name: 'LIVE', value: '1', updated_at: '2026-12-02T00:00:00Z' }] })
  : path === '/actions/secrets/public-key' ? Response.json({ key_id: '55', key: 'a2V5' }) : undefined;

test('the list says what is set and since when; a refusal is "not known", never "not set"', async () => {
  github = lists;
  const { out } = await control('github.list'), all = Object.fromEntries(out.groups.flatMap((g: any) => g.names).map((n: any) => [n.name, n]));
  assert.deepEqual([all.SHOP_PASSWORD.set, all.SHOP_USER.set, all.LIVE.value, all.DAYS.set, all.DAYS.usual], [true, false, '1', false, '7']);
  assert.equal(all.SHOP_PASSWORD.changed, Date.parse('2026-12-01T00:00:00Z'));
  assert.deepEqual([out.unused, out.key, out.refused, out.token, all.LIVE.used], [['OLD_ONE'], { id: '55', key: 'a2V5' }, [], null, ['Reports - Daily sale']]);
  github = () => Response.json({ message: 'Resource not accessible by personal access token' }, { status: 403 });
  const no = (await control('github.list')).out;
  assert.deepEqual([no.refused, no.key, new Set(no.groups.flatMap((g: any) => g.names).map((n: any) => n.set))], [['secrets', 'variables'], null, new Set([null])]);
  github = () => new Response('', { status: 500 });
  assert.equal((await control('github.list')).status, 502);
});

test('a secret goes to GitHub as it came, sealed; the trail holds its name and nothing else', async () => {
  github = (_, method) => method === 'PUT' ? new Response(null, { status: 204 }) : undefined;
  assert.equal((await control('github.secret', { name: 'SHOP_PASSWORD', sealed: SEALED, keyId: '55' })).status, 200);
  assert.deepEqual(writes().map(({ token, ...c }) => c), [{ method: 'PUT', path: '/actions/secrets/SHOP_PASSWORD', body: { encrypted_value: SEALED, key_id: '55' } }]);
  const { results } = await db.prepare('SELECT * FROM agent_control_event').all();
  assert.equal(results.length, 1);
  assert.equal(results[0].target, 'SHOP_PASSWORD');
  assert.ok(!JSON.stringify(results).includes(SEALED));
});

test('only the names of the list, sealed secrets and listed values are sent', async () => {
  for (const [op, args] of [['github.secret', { name: 'GITHUB_TOKEN', sealed: SEALED, keyId: '55' }], ['github.secret', { name: 'SHOP_PASSWORD', sealed: 'plain words', keyId: '55' }], ['github.secret', { name: '../x', sealed: SEALED, keyId: '55' }],
    ['github.secret', { name: 'LIVE', sealed: SEALED, keyId: '55' }], ['github.variable', { name: 'SHOP_PASSWORD', value: 'x' }], ['github.variable', { name: 'LIVE', value: '2' }], ['github.variable', { name: 'DAYS', value: 'a\u0000' }],
    ['github.token', { token: 'with spaces in it, too long to be one' }]] as const) assert.equal((await control(op, args)).status, 400, JSON.stringify(args));
  assert.deepEqual(calls, []);
});

test('a chat, a model, an extra chat and other roles are refused, and nothing waits for a yes with a value in it', async () => {
  const job = '30000000-0000-4000-8000-000000000001', args = { name: 'LIVE', value: '1' };
  await db.prepare("INSERT INTO app_chat_job(id,user_id,question,status,created_at,updated_at) VALUES(?,'gh-owner','test','running',?,?)").bind(job, Date.now(), Date.now()).run();
  for (const actor of [{ source: 'job', jobId: job }, { source: 'telegram', chatId: 'extra' }, { source: 'telegram', chatId: 'owner-chat' }, { source: 'app', userId: 'gh-viewer' }])
    for (const op of actor.chatId === 'owner-chat' ? ['github.variable'] : ['github.list', 'github.variable']) assert.equal((await control(op, op === 'github.list' ? {} : args, actor)).status, 403);
  assert.equal((await control('github.variable', args, owner, {})).status, 409);
  const preview = await control('github.token', { token: NEW }, owner, { preview: true });
  assert.ok(!JSON.stringify(preview.out).includes(NEW));
  assert.equal((await db.prepare('SELECT count(*) n FROM agent_approval').first<{ n: number }>())!.n, 0);
  assert.deepEqual(calls, []);
});

test('a variable is changed, made when it is not there, and taken away for the usual value', async () => {
  github = (path, method) => new Response(null, { status: method === 'PATCH' && path.endsWith('/DAYS') ? 404 : method === 'POST' ? 201 : 204 });
  for (const args of [{ name: 'LIVE', value: '1' }, { name: 'DAYS', value: '9' }, { name: 'DAYS', value: '' }]) assert.equal((await control('github.variable', args)).status, 200);
  assert.deepEqual(writes().map((c) => `${c.method} ${c.path} ${c.body?.value ?? ''}`), ['PATCH /actions/variables/LIVE 1', 'PATCH /actions/variables/DAYS 9', 'POST /actions/variables 9', 'DELETE /actions/variables/DAYS ']);
  github = () => new Response('{}', { status: 403 });
  const no = await control('github.variable', { name: 'LIVE', value: '0' });
  assert.equal(no.status, 403);
  assert.match(no.out.error, /Secrets: Read and write/);
});

test('a new token is tried first, kept encrypted, used from then on, and given up when it has run out', async () => {
  let secrets = 403;
  github = (path, method, token) => token === NEW ? path === '' ? Response.json({ ok: 1 }) : new Response('{}', { status: path.includes('/secrets/EDOTS_TRY') ? secrets : path.includes('/variables/EDOTS_TRY') ? 404 : path.includes('dispatches') ? 422 : 200 }) : lists(path);
  const lacks = await control('github.token', { token: NEW });
  assert.equal(lacks.status, 400);
  assert.match(lacks.out.error, /lacks: Secrets \(Read and write\)\./);
  assert.equal(await db.prepare('SELECT 1 FROM github_token').first(), null);
  secrets = 422;
  assert.equal((await control('github.token', { token: NEW })).status, 200);
  const row = await db.prepare('SELECT * FROM github_token').first<any>(), trail = await db.prepare('SELECT * FROM agent_control_event').all();
  assert.equal(row.last4, NEW.slice(-4));
  assert.ok(!JSON.stringify([row, trail.results]).includes(NEW));
  calls = [];
  github = (path, _, token) => token === NEW ? new Response('{}', { status: 401 }) : lists(path);       // it has run out: the worker's own steps in
  const { out } = await control('github.list');
  assert.deepEqual([out.token.last4, out.token.by, out.refused], [NEW.slice(-4), 'gh-owner', []]);
  assert.deepEqual(new Set(calls.map((c) => c.token)), new Set([NEW, 'first']));
  assert.equal((await control('github.token', { token: '' })).status, 200);
  calls = [];
  await control('github.list');
  assert.deepEqual(new Set(calls.map((c) => c.token)), new Set(['first']));
});
