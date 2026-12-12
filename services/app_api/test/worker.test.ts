// The Telegram worker's own routes (worker/agent.js, worker/src/worker.js) against a local D1 with every migration.
// No test reaches the network: every outside fetch is answered by the stub below.
import { after, before, beforeEach, test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';
import { makeAgent } from '../../../worker/agent.js';

let server: TestHarness;
let db: D1Database;
const stored = new Map<string, string>();
const kv = {
  get: async (k: string, type?: string) => { const v = stored.get(k); return v === undefined ? null : type === 'json' ? JSON.parse(v) : v; },
  put: async (k: string, v: string) => { stored.set(k, v); },
  delete: async (k: string) => { stored.delete(k); },
  list: async ({ prefix }: { prefix: string }) => ({ keys: [...stored.keys()].filter((k) => k.startsWith(prefix)).map((name) => ({ name })) }),
};
type Sent = { url: string; body: any };
let sent: Sent[] = [];
let answer: (url: string, init?: RequestInit) => Response | undefined = () => undefined;
let original: typeof fetch;
before(async () => {
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc', secrets: { AUTH_SECRET: 'public-worker-test-secret-32-characters' } },
    { configPath: 'test/ops_stub/wrangler.jsonc' }] });
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
  original = globalThis.fetch;
  globalThis.fetch = (async (url: unknown, init?: RequestInit) => {
    const address = String(url);
    let body: any = null;
    try { body = init?.body ? JSON.parse(String(init.body)) : null; } catch { body = String(init?.body); }
    sent.push({ url: address, body });
    return answer(address, init) ?? (address.includes('api.github.com') ? new Response(null, { status: 204 }) : Response.json({ ok: true }));
  }) as typeof fetch;
});
after(async () => { globalThis.fetch = original; await server?.close(); });
beforeEach(() => { sent = []; answer = () => undefined; stored.clear(); });

const env = () => ({ AGENT_DB: db, AGENT_KV: kv, AGENT_TOKEN: 'test-token', ALLOWED_CHAT_IDS: 'owner-chat', TELEGRAM_BOT_TOKEN: 'bot',
  AGENT_ACTIONS: { report: { workflow: 'report.yml', inputs: ['day', 'note'] } } } as Record<string, unknown>);
const agent = makeAgent({ repo: 'example/test' });
const route = (path: string, init: RequestInit = {}, e = env()) => agent.route(new Request('https://worker.test' + path,
  { ...init, headers: { Authorization: 'Bearer test-token', 'Content-Type': 'application/json', ...(init.headers || {}) } }), e, path) as Promise<Response>;

test('PUT /api/models saves the provider model lists; GET still lists the Workers AI models', async () => {
  const put = await route('/api/models', { method: 'PUT', body: JSON.stringify({ groq: ['model-a', 'model-b'] }) });
  assert.equal(put.status, 200);
  assert.deepEqual(await put.json(), { ok: true });
  const row = await db.prepare("SELECT ids FROM agent_model WHERE provider='groq'").first<{ ids: string }>();
  assert.deepEqual(JSON.parse(row!.ids), ['model-a', 'model-b']);
  const list = await route('/api/models');
  assert.equal(list.status, 200);
  assert.equal((await list.json() as { object: string }).object, 'list');
});

test('the app workspace is answered even when its KV cache cannot be written', async () => {
  answer = (url) => url.includes('/actions/workflows?') ? Response.json({ workflows: [] })
    : url.includes('/actions/runs?') ? Response.json({ workflow_runs: [] }) : undefined;
  const failing = { ...kv, put: async () => { throw new Error('KV put() limit exceeded for the day.'); } };
  const response = await route('/api/app/workspace', {}, { ...env(), AGENT_KV: failing });
  assert.equal(response.status, 200);
  const out = await response.json() as { github: string; workflows: unknown[] };
  assert.equal(out.github, 'ok');
  assert.deepEqual(out.workflows, []);
});
