import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';

// First-time setup on an empty database: the first administrator, made with the setup code, once.
let server: TestHarness;
let db: D1Database;
let ip = 0;
const CODE = 'test-setup-code';
async function call(path: string, method = 'GET', body?: Record<string, unknown>) {
  return server.fetch(`https://api.example.test${path}`, { method, headers: {
    Origin: 'https://app.example.test', 'CF-Connecting-IP': `198.51.100.${++ip}`,
    ...(body ? { 'Content-Type': 'application/json' } : {}),
  }, ...(body ? { body: JSON.stringify(body) } : {}) });
}
before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc',
    vars: { AUTH_BASE_URL: 'https://api.example.test', APP_ORIGIN: 'https://app.example.test' },
    secrets: { AUTH_SECRET: 'integration-tests-only-secret-32-characters-minimum',
      SETUP_CODE_HASH: createHash('sha256').update(CODE).digest('hex') } },
    { configPath: 'test/ops_stub/wrangler.jsonc' }] });       // the OPS binding's worker
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const file of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort()) {
    const queries: string[] = unstable_splitSqlQuery(readFileSync(`migrations/${file}`, 'utf8'));
    await db.batch(queries.map((query) => db.prepare(query)));
  }
});
after(async () => { await server?.close(); });

test('two setup requests at the same moment make one administrator, and one address cannot keep guessing the code', async () => {
  const both = await Promise.all(['racerone', 'racertwo'].map((username) =>
    call('/api/setup', 'POST', { code: CODE, name: 'Racer', username, password: 'Eight@8c' })));
  assert.deepEqual(both.map((r) => r.status).sort(), [201, 409]);
  const admins = await db.prepare("SELECT COUNT(*) AS n FROM app_access WHERE status='active' AND role_id='admin'").first<{ n: number }>();
  assert.equal(admins!.n, 1);
  const stray = await db.prepare("SELECT COUNT(*) AS n FROM user WHERE username IN ('racerone','racertwo')").first<{ n: number }>();
  assert.equal(stray!.n, 1, 'the account of the request that lost is not left behind');
  // the rest of this file starts from an empty database again
  await db.prepare("DELETE FROM app_audit").run();
  await db.prepare("DELETE FROM session").run();
  await db.prepare("DELETE FROM account").run();
  await db.prepare("DROP TRIGGER retain_last_admin_on_delete").run();
  await db.prepare("DELETE FROM user").run();
  await db.batch(unstable_splitSqlQuery(readFileSync('migrations/0001_identity.sql', 'utf8'))
    .filter((q) => q.includes('TRIGGER retain_last_admin_on_delete')).map((q) => db.prepare(q)));
  const guesses = [];
  for (let i = 0; i < 12; i++) guesses.push((await server.fetch('https://api.example.test/api/setup', { method: 'POST',
    headers: { Origin: 'https://app.example.test', 'CF-Connecting-IP': '198.51.100.250', 'Content-Type': 'application/json' },
    body: JSON.stringify({ code: 'guess-' + i, name: 'X', username: 'guesser', password: 'Eight@8c' }) })).status);
  assert.equal(guesses[0], 403);
  assert.equal(guesses[guesses.length - 1], 429);
});

test('the code makes the first administrator, who signs in by username; then setup is closed', async () => {
  assert.deepEqual(await (await call('/api/setup')).json(), { needed: true });
  assert.equal((await call('/api/setup', 'POST', { code: 'nope', name: 'Owner', username: 'Bhikan', password: 'Eight@8c' })).status, 403);
  assert.equal((await call('/api/setup', 'POST', { code: CODE, name: 'Owner', username: 'Bhikan', password: 'short' })).status, 400);
  const made = await call('/api/setup', 'POST', { code: CODE, name: 'Bhikan Deshmukh', username: 'Bhikan', password: 'Eight@8c' });
  assert.equal(made.status, 201);
  const row = await db.prepare(`SELECT a.status,a.role_id FROM user u JOIN app_access a ON a.user_id=u.id WHERE u.username='bhikan'`)
    .first<{ status: string; role_id: string }>();
  assert.deepEqual({ ...row }, { status: 'active', role_id: 'admin' });
  const signin = await call('/api/auth/sign-in/username', 'POST', { username: 'bhikan', password: 'Eight@8c' });
  assert.equal(signin.status, 200);
  const token = signin.headers.get('set-auth-token');
  const me = await server.fetch('https://api.example.test/api/me', { headers: { Authorization: `Bearer ${token}` } });
  const { user } = await me.json() as { user: { roleId: string; permissions: string[] } };
  assert.equal(user.roleId, 'admin'); assert.ok(user.permissions.includes('users.manage'));
  assert.deepEqual(await (await call('/api/setup')).json(), { needed: false });
  assert.equal((await call('/api/setup', 'POST', { code: CODE, name: 'Second', username: 'second', password: 'Eight@8c' })).status, 409);
});
