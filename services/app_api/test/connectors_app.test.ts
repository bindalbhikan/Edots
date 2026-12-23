// The app's eDots connector routes (src/connectors.ts, docs/edots/connectors.md "App API"): the app API as
// `wrangler dev` runs it, its OPS binding answered by test/connectors_ops (in-memory stand-ins for the
// worker/connectors.js routes).
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';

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
async function account(name: string, roleId: string) {
  const response = await call('/api/auth/sign-up/email', 'POST', { name: 'Test User', email: `${name}@example.test`, username: name, password });
  assert.equal(response.status, 200);
  await db.prepare("UPDATE app_access SET status='active',role_id=? WHERE user_id=(SELECT id FROM user WHERE username=?)")
    .bind(roleId, name).run();
  const signin = await call('/api/auth/sign-in/email', 'POST', { email: `${name}@example.test`, password });
  assert.equal(signin.status, 200);
  return signin.headers.get('set-auth-token') || ((await signin.json()) as Json).token as string;
}
const forwarded = async () => (await (await server.getWorker('bindal-telegram-bot')
  .fetch('https://ops.test/test/calls', { headers: { Authorization: 'Bearer test-worker-token' } })).json() as Json).calls as Json[];
const hasSecret = (value: unknown): boolean => JSON.stringify(value).match(/"(token|secret_ct|access_ct)":/) !== null;

let manager = '', reader = '', chatter = '', nobody = '';
before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc',
    vars: { AUTH_BASE_URL: 'https://api.example.test', APP_ORIGIN: 'https://app.example.test', MODEL_LIST_ORIGIN: 'http://127.0.0.1:9' },
    secrets: { AUTH_SECRET: 'connector-app-tests-only-secret-32-characters', WORKER_TOKEN: 'test-worker-token' } },
  { configPath: 'test/connectors_ops/wrangler.jsonc' }] });
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
  await db.batch([
    db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('conn-manager','Connector manager','["app.access","edots.manage"]')`),
    db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('conn-reader','eDots reader','["app.access","edots.read"]')`),
    db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('conn-chatter','Chatter','["app.access","agent.chat"]')`),
    db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('conn-bare','Bare','["app.access"]')`),
  ]);
  manager = await account('connmanager', 'conn-manager');
  reader = await account('connreader', 'conn-reader');
  chatter = await account('connchat', 'conn-chatter');
  nobody = await account('connbare', 'conn-bare');
});
after(async () => { await server?.close(); });

test('connector routes need a session and the right permission', async () => {
  assert.equal((await call('/api/edots/connectors')).status, 401);
  assert.equal((await call('/api/edots/connectors', 'GET', undefined, nobody)).status, 403);
  assert.equal((await call('/api/edots/connectors', 'GET', undefined, chatter)).status, 403);
  // edots.read sees the list but changes nothing
  assert.equal((await call('/api/edots/connectors', 'GET', undefined, reader)).status, 200);
  assert.equal((await call('/api/edots/connectors/github', 'PUT', { kind: 'github', revision: 1 }, reader)).status, 403);
  assert.equal((await call('/api/edots/connectors/github', 'DELETE', undefined, reader)).status, 403);
  assert.equal((await call('/api/edots/connectors/github/secret', 'PUT', { token: 'x' }, reader)).status, 403);
  assert.equal((await call('/api/edots/connectors/google/oauth', 'POST', {}, chatter)).status, 403);
  assert.equal((await call('/api/edots/connectors/myntra/check', 'POST', {}, reader)).status, 403);
  assert.equal((await call('/api/edots/connectors/myntra/check', 'POST', undefined, chatter)).status, 403);
  // a refused user never reached the worker
  assert.equal((await forwarded()).filter((c) => c.method !== 'GET').length, 0);
});

test('the list is forwarded with the catalogue and without any secret', async () => {
  const list = await read(await call('/api/edots/connectors', 'GET', undefined, reader));
  assert.deepEqual(list.connectors.map((c: Json) => c.id), ['github']);
  assert.deepEqual(list.catalog.map((k: Json) => k.kind), ['github', 'google']);
  assert.equal(hasSecret(list), false);
});

test('add, edit and disconnect are forwarded, with the worker 409 passed through', async () => {
  const added = await read(await call('/api/edots/connectors/huggingface', 'PUT', { kind: 'huggingface', name: 'Hugging Face',
    url: 'https://huggingface.co/mcp', revision: 0 }, manager));
  assert.equal(added.connector.revision, 1);
  const stale = await read(await call('/api/edots/connectors/huggingface', 'PUT', { kind: 'huggingface', revision: 0 }, manager), 409);
  assert.equal(stale.revision, 1);
  const last = (await forwarded()).at(-1)!;
  assert.deepEqual([last.method, last.path, last.body.kind], ['PUT', '/api/edots/connectors/huggingface', 'huggingface']);
  assert.equal((await call('/api/edots/connectors/huggingface', 'DELETE', undefined, manager)).status, 200);
  assert.equal((await call('/api/edots/connectors/huggingface', 'DELETE', undefined, manager)).status, 404);
  const audit = await db.prepare("SELECT action FROM app_audit WHERE action LIKE 'edots.connector.%' ORDER BY rowid").all();
  assert.deepEqual(audit.results.map((r) => r.action), ['edots.connector.save', 'edots.connector.delete']);
});

test('a token is forwarded to the worker and never sent back', async () => {
  const answer = await read(await call('/api/edots/connectors/github/secret', 'PUT', { token: ' ghp_test_only_value ' }, manager));
  assert.equal(answer.connector.status, 'connected');
  assert.equal(hasSecret(answer), false);
  assert.doesNotMatch(JSON.stringify(answer), /ghp_test_only_value/);
  const last = (await forwarded()).at(-1)!;
  assert.deepEqual([last.method, last.path, last.body], ['PUT', '/api/edots/connectors/github/secret', { token: 'ghp_test_only_value' }]);
  assert.equal((await call('/api/edots/connectors/github/secret', 'PUT', { token: '' }, manager)).status, 400);
  const audit = await db.prepare("SELECT detail FROM app_audit WHERE action='edots.connector.secret'").all();
  assert.equal(audit.results.length, 1);
  assert.doesNotMatch(String(audit.results[0].detail), /ghp_/);
});

test('Connect returns the Google consent page, with or without a body', async () => {
  const withBody = await read(await call('/api/edots/connectors/google/oauth', 'POST', {}, manager));
  assert.match(withBody.url, /^https:\/\/accounts\.google\.com\//);
  const without = await read(await call('/api/edots/connectors/google_2/oauth', 'POST', undefined, manager));
  assert.match(without.url, /state=test-google_2/);
});

test('Connect passes only the Shopify store on, and the fallback answer through', async () => {
  const shop = await read(await call('/api/edots/connectors/shopify/oauth', 'POST', { shop: ' teststore ', extra: 'x' }, manager));
  assert.match(shop.url, /^https:\/\/teststore\.myshopify\.com\/admin\/oauth\/authorize/);
  let last = (await forwarded()).at(-1)!;
  assert.deepEqual([last.method, last.path, last.body], ['POST', '/api/edots/connectors/shopify/oauth', { shop: 'teststore' }]);
  // no store: the worker's 400 comes back as it is
  await read(await call('/api/edots/connectors/shopify_2/oauth', 'POST', {}, manager), 400);
  last = (await forwarded()).at(-1)!;
  assert.deepEqual(last.body, {});
  assert.equal((await call('/api/edots/connectors/shopify/oauth', 'POST', { shop: 42 }, manager)).status, 400);
  const fallback = await read(await call('/api/edots/connectors/huggingface/oauth', 'POST', undefined, manager));
  assert.deepEqual(fallback, { fallback: 'token', error: 'No MCP sign-in; paste a token instead.' });
});

test('Check again is forwarded for a session portal and audited', async () => {
  const started = await read(await call('/api/edots/connectors/myntra_dbcc/check', 'POST', undefined, manager));
  assert.deepEqual(started, { started: true });
  const last = (await forwarded()).at(-1)!;
  assert.deepEqual([last.method, last.path, last.body], ['POST', '/api/edots/connectors/myntra_dbcc/check', {}]);
  await read(await call('/api/edots/connectors/github/check', 'POST', {}, manager), 400);
  const audit = await db.prepare("SELECT target_id FROM app_audit WHERE action='edots.connector.check'").all();
  assert.deepEqual(audit.results.map((r) => r.target_id), ['myntra_dbcc']);
});

test('a sign-in from the portal window goes on with who made it; the record holds no cookie', async () => {
  const path = '/api/edots/connectors/myntra_dbcc/session', cookies = [{ name: 'session', value: 'secret-cookie-value' }];
  assert.equal((await call(path, 'POST', { cookies, seller: '1' }, reader)).status, 403);
  assert.equal((await call(path, 'POST', { cookies, seller: '1' })).status, 401);
  // a login is longer than other requests may be
  const long = [...cookies, { name: 'long', value: 'x'.repeat(40_000) }];
  assert.equal((await read(await call(path, 'POST', { cookies: long, seller: '19170', from: 'phone', by: 'someone else' }, manager))).name, 'Myntra MAIN');
  const last = (await forwarded()).at(-1)!;
  assert.deepEqual([last.path, last.body.by, last.body.seller, last.body.cookies.length], [path, 'Test User', '19170', 2]);
  assert.match((await read(await call(path, 'POST', { cookies, seller: '999' }, manager), 409)).error, /seller 999/);
  await read(await call(path, 'POST', { cookies: 'x', seller: '1' }, manager), 400);
  await read(await call(path, 'POST', { cookies: [{ value: 'x'.repeat(120_000) }], seller: '1' }, manager), 413);
  const { results } = await db.prepare("SELECT target_id,detail FROM app_audit WHERE action='portal.connect'").all();
  assert.deepEqual(results.map((r) => [r.target_id, JSON.parse(String(r.detail))]), [['myntra', { from: 'phone' }]], 'under the account it was saved for');
});

test('agent-only routes and bad ids are refused before the worker', async () => {
  const before = (await forwarded()).length;
  for (const [path, method] of [['/api/edots/connectors/google/access', 'POST'], ['/api/edots/connectors/google/tools', 'PUT'],
    ['/api/edots/connectors/calls', 'POST'], ['/api/edots/connectors/calls/abc', 'GET'], ['/api/edots/connectors/calls/abc/claim', 'POST'],
    ['/api/edots/connectors/portal-status', 'PUT'], ['/api/edots/connectors/google/check', 'GET'],
    ['/api/edots/connectors/Bad-Id', 'PUT'], ['/api/edots/connectors/g', 'PUT'], ['/api/edots/connectors/github', 'GET'],
    ['/api/edots/connectors', 'POST']] as const) {
    const answer = await read(await call(path, method, method === 'GET' ? undefined : {}, manager), 404);
    assert.equal(typeof answer.error, 'string', path);
  }
  assert.equal((await forwarded()).length, before);
});
