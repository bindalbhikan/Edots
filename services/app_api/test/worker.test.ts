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

test('an approval prompt fits Telegram, and one Telegram refuses is not left waiting', async () => {
  const approval = (inputs: Record<string, string>) => route('/api/approval', { method: 'POST',
    body: JSON.stringify({ action: 'report', inputs, summary: 'Ä'.repeat(900), chat_id: 'owner-chat' }) });
  const ok = await approval({ day: '<'.repeat(1000), note: '😀'.repeat(1000) });
  assert.equal(ok.status, 200);
  const message = sent.find((s) => s.url.endsWith('/sendMessage'))!.body;
  const plain = message.text.replace(/<[^>]+>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
  assert.ok(plain.length <= 4096, `prompt is ${plain.length} characters`);
  assert.ok(!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/.test(plain), 'no emoji cut in half');
  assert.ok(stored.has('approval:' + (await ok.json() as { id: string }).id));
  stored.clear(); sent = [];
  answer = (url) => url.endsWith('/sendMessage') ? Response.json({ ok: false, description: 'Bad Request: message is too long' }, { status: 400 }) : undefined;
  const refused = await approval({ day: '2026-12-01' });
  assert.equal(refused.status, 502);
  assert.equal([...stored.keys()].filter((k) => k.startsWith('approval:')).length, 0);
});

test('the standalone worker binds the D1 database its approvals use, and says so when it is missing', async () => {
  const toml = readFileSync('../../worker/wrangler.example.toml', 'utf8');
  assert.match(toml, /\[\[d1_databases\]\]\s*\nbinding = "AGENT_DB"/);
  const dir = toml.match(/migrations_dir = "([^"]+)"/)![1];
  assert.ok(readdirSync(new URL('../../../worker/' + dir + '/', import.meta.url)).some((f) => f.endsWith('.sql')));
  stored.set('approval:abc123abc123', JSON.stringify({ action: 'report', inputs: {}, chat: 'owner-chat', at: Date.now() }));
  const tap = { id: 'q', from: { first_name: 'Owner' }, message: { chat: { id: 'owner-chat' }, message_id: 2, text: 'Approve this?' } };
  const standalone = makeAgent({ repo: 'example/test' }) as unknown as { decide: (e: unknown, cb: unknown, d: string) => Promise<Response> };
  const { AGENT_DB: _, ...noDatabase } = env();
  await standalone.decide(noDatabase, tap, 'ap:abc123abc123');
  const edit = sent.find((s) => s.url.endsWith('/editMessageText'))!.body;
  assert.match(edit.text, /D1 database/);
  assert.equal(sent.filter((s) => s.url.includes('api.github.com')).length, 0);
  assert.ok(stored.has('approval:abc123abc123'));
});
