// The dashboard worker (dashboard/src/index.js) against a local D1 with every migration. No network.
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';

// wrangler bundles page.html as text ([[rules]] in dashboard/wrangler.toml); node is taught the same
register('data:text/javascript,' + encodeURIComponent(`export async function load(url, context, next) {
  if (!url.endsWith('.html')) return next(url, context);
  const { readFileSync } = await import('node:fs');
  return { format: 'module', shortCircuit: true, source: 'export default ' + JSON.stringify(readFileSync(new URL(url), 'utf8')) };
}`));

let server: TestHarness, db: D1Database, dashboard: { fetch: (r: Request, e: object) => Promise<Response> };
// Workers KV is eventually consistent: a write may not be seen by another location for up to a minute.
// This stub serves reads as such a location does: writes made during the test are not seen yet.
const kv = {
  get: async (_k: string) => null,
  put: async (_k: string, _v: string) => {},
};
const KEY = 'dashboard-test-session-key';
before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc', secrets: { AUTH_SECRET: 'public-dashboard-test-secret-32-characters' } },
    { configPath: 'test/ops_stub/wrangler.jsonc' }] });
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
  dashboard = (await import('../../../dashboard/src/index.js' as string)).default;
});
after(async () => { await server?.close(); });

const b64 = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64url');
async function signed(claim: object) {
  const body = b64(new TextEncoder().encode(JSON.stringify(claim)));
  const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(KEY), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  return body + '.' + b64(new Uint8Array(await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(body))));
}
const env = (extra: object = {}) => ({ SESSION_KEY: KEY, DASH: kv, AGENT_DB: db, ALLOWED_CHAT_IDS: 'owner-chat', EXTRA_CHAT_IDS: 'extra-chat', ...extra });
const login = (t: string, e: object) => dashboard.fetch(new Request('https://dash.test/login', { method: 'POST', body: new URLSearchParams({ t }) }), e);

test('a sign-in link works once, even when it is used twice at the same moment', async () => {
  const t = await signed({ kind: 'login', chat: 'owner-chat', nonce: crypto.randomUUID(), exp: Date.now() + 600000 });
  const both = await Promise.all([login(t, env()), login(t, env())]);
  assert.deepEqual(both.map((r) => r.status).sort(), [303, 401]);
  assert.equal((await login(t, env())).status, 401);
});

test('a session stops working once its chat is no longer allowed', async () => {
  const session = await signed({ kind: 'session', chat: 'extra-chat', exp: Date.now() + 86400000 });
  const data = (e: object) => dashboard.fetch(new Request('https://dash.test/api/data', { headers: { Cookie: 'bd_session=' + session } }), e);
  assert.equal((await data(env())).status, 200);
  assert.equal((await data(env({ EXTRA_CHAT_IDS: '' }))).status, 401, 'the chat was removed from EXTRA_CHAT_IDS');
  assert.equal((await data(env({ ALLOWED_CHAT_IDS: '', EXTRA_CHAT_IDS: '' }))).status, 503, 'no allowlist: nothing is served');
  const fresh = await signed({ kind: 'login', chat: 'someone-else', nonce: crypto.randomUUID(), exp: Date.now() + 600000 });
  assert.equal((await login(fresh, env())).status, 401, 'a link for a chat that is not allowed signs no one in');
});
