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
  assert.ok(readdirSync('../../worker/' + dir).some((f) => f.endsWith('.sql')));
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

test('an SMS needs the phone token issued at registration, only an approved phone reaches the sheet, and one address is limited', async () => {
  const e = { ...env(), SMS_WEBAPP_URL: 'https://sheet.example.test/exec', SMS_WEBAPP_KEY: 'sheet-key' };
  answer = (url) => url.startsWith('https://sheet.example.test') ? new Response('ok') : undefined;
  const post = (path: string, body: object, headers: Record<string, string> = {}) => agent.route(new Request('https://worker.test' + path,
    { method: 'POST', headers: { 'Content-Type': 'application/json', 'CF-Connecting-IP': '198.51.100.7', ...headers }, body: JSON.stringify(body) }), e, path) as Promise<Response>;
  const phone = '11111111-2222-4333-8444-555555555555';
  const sms = { phone, name: 'Packing desk', body: 'Your OTP is 1234', from: 'COURIER' };
  // a random phone id with no token: refused, nothing written, nothing forwarded
  assert.equal((await post('/api/sms', sms)).status, 401);
  assert.equal(await db.prepare('SELECT id FROM sms_phone WHERE id=?').bind(phone).first(), null);
  assert.equal(sent.filter((s) => s.url.startsWith('https://sheet.example.test')).length, 0);
  // registration issues the token once; the phone waits for an administrator
  const registered = await post('/api/sms/register', { phone, name: 'Packing desk', version: 'test' });
  assert.equal(registered.status, 200);
  const { token, approved } = await registered.json() as { token: string; approved: boolean };
  assert.ok(token.length >= 40); assert.equal(approved, false);
  assert.equal((await post('/api/sms/register', { phone, name: 'Someone else' })).status, 409);
  const row = await db.prepare('SELECT token_hash FROM sms_phone WHERE id=?').bind(phone).first<{ token_hash: string }>();
  assert.notEqual(row!.token_hash, token);
  assert.equal((await post('/api/sms', sms, { Authorization: 'Bearer ' + 'x'.repeat(43) })).status, 401);
  assert.equal((await post('/api/sms', sms, { Authorization: 'Bearer ' + token })).status, 423);
  assert.equal(sent.filter((s) => s.url.startsWith('https://sheet.example.test')).length, 0);
  // approved in the control panel: its SMS goes to the sheet
  await db.prepare('UPDATE sms_phone SET approved=1 WHERE id=?').bind(phone).run();
  const ok = await post('/api/sms', sms, { Authorization: 'Bearer ' + token });
  assert.equal(ok.status, 200); assert.equal(await ok.text(), 'ok');
  assert.equal(sent.filter((s) => s.url.startsWith('https://sheet.example.test')).length, 1);
  // a phone that already sent SMS before tokens keeps its approval when it first registers
  const old = '99999999-2222-4333-8444-555555555555';
  await db.prepare("INSERT INTO sms_phone(id,name,first_seen,last_seen,approved) VALUES(?,'Old phone',1,1,1)").bind(old).run();
  const again = await post('/api/sms/register', { phone: old, name: 'Old phone' });
  assert.equal((await again.json() as { approved: boolean }).approved, true);
  // registrations from one address are limited
  let refused = 0;
  for (let i = 0; i < 12; i++) {
    const id = `aaaaaaaa-2222-4333-8444-${String(i).padStart(12, '0')}`;
    if ((await post('/api/sms/register', { phone: id, name: 'Spam phone' }, { 'CF-Connecting-IP': '203.0.113.9' })).status === 429) refused++;
  }
  assert.ok(refused >= 2, `refused ${refused}`);
});

test('one phone is one entry: installed again it gets its own entry back, and an entry of before learns its phone', async () => {
  const e = { ...env(), SMS_WEBAPP_URL: 'https://sheet.example.test/exec', SMS_WEBAPP_KEY: 'sheet-key' };
  answer = (url) => url.startsWith('https://sheet.example.test') ? new Response('ok') : undefined;
  const post = (path: string, body: object, token = '') => agent.route(new Request('https://worker.test' + path, { method: 'POST',
    headers: { 'Content-Type': 'application/json', 'CF-Connecting-IP': '198.51.100.44', ...(token && { Authorization: 'Bearer ' + token }) },
    body: JSON.stringify(body) }), e, path) as Promise<Response>;
  type Registered = { phone: string; token: string; approved: boolean; blocked: boolean };
  const register = async (phone: string, device_id?: string) =>
    (await post('/api/sms/register', { phone, name: 'Return desk', version: '0.2.1', model: 'Maker One', device_id })).json() as Promise<Registered>;
  const uuid = (n: number) => `b0b0b0b0-2222-4333-8444-${String(n).padStart(12, '0')}`;
  const all = async () => (await db.prepare("SELECT id,code,model,device_hash,approved FROM sms_phone WHERE id LIKE 'b0b0b0b0%' ORDER BY id").all<Record<string, unknown>>()).results;
  const device = 'a1'.repeat(16), other = 'c3'.repeat(16);

  const first = await register(uuid(1), device);
  assert.equal(first.phone, uuid(1)); assert.equal(first.approved, false);
  const [row] = await all();
  assert.match(String(row.code), /^[2-9A-HJ-NP-Z]{4}-[2-9A-HJ-NP-Z]{4}$/);
  assert.equal(row.model, 'Maker One');
  assert.ok(!JSON.stringify(row).includes(device), 'the device id itself is not kept');
  await db.prepare('UPDATE sms_phone SET approved=1 WHERE id=?').bind(first.phone).run();

  // the app is installed again: a new random id, the same device
  const again = await register(uuid(2), device);
  assert.equal(again.phone, uuid(1)); assert.equal(again.approved, true); assert.notEqual(again.token, first.token);
  assert.equal((await all()).length, 1);
  assert.equal((await post('/api/sms', { phone: uuid(1), name: 'Return desk', body: 'old token' }, first.token)).status, 401);
  assert.equal((await post('/api/sms', { phone: uuid(1), name: 'Return desk', body: 'new token' }, again.token)).status, 200);
  // a blocked phone stays blocked however often it is installed
  await db.prepare('UPDATE sms_phone SET blocked=1 WHERE id=?').bind(first.phone).run();
  assert.equal((await register(uuid(3), device)).blocked, true);
  await db.prepare('UPDATE sms_phone SET blocked=0 WHERE id=?').bind(first.phone).run();

  // another phone is another entry
  assert.equal((await register(uuid(4), other)).phone, uuid(4));
  // an app of before the ids makes an entry of its own; once updated it says which device it is on, and is the phone from then on
  const before = await register(uuid(5));
  await db.prepare('UPDATE sms_phone SET approved=1 WHERE id=?').bind(before.phone).run();
  assert.equal((await post('/api/sms', { phone: uuid(5), name: 'Return desk', body: 'Your OTP is 9', device_id: device, model: 'Maker One' }, before.token)).status, 200);
  const rows = await all();
  assert.equal(rows.find((r) => r.id === uuid(1))!.device_hash, null); assert.equal(rows.find((r) => r.id === uuid(1))!.code, '');
  assert.equal(rows.find((r) => r.id === uuid(5))!.code, row.code);
  assert.equal((await register(uuid(6), device)).phone, uuid(5));
  // something that is not a device id is no id
  assert.equal((await register(uuid(7), 'not-a-device')).phone, uuid(7));
  assert.equal((await all()).find((r) => r.id === uuid(7))!.device_hash, null);
});

test('a phone asks whether its SMS are taken, and only its own token gets an answer', async () => {
  const post = (path: string, body: object, token = '') => route(path, { method: 'POST', body: JSON.stringify(body), headers: { Authorization: 'Bearer ' + token, 'CF-Connecting-IP': '198.51.100.45' } });
  const phone = 'd0d0d0d0-2222-4333-8444-000000000001', device_id = 'e5'.repeat(16);
  const { token } = await (await post('/api/sms/register', { phone, name: 'Gate' })).json() as { token: string };
  assert.equal((await post('/api/sms/state', { phone }, 'x'.repeat(43))).status, 401);
  const waiting = await post('/api/sms/state', { phone, device_id, model: 'Maker Two', version: '0.2.2' }, token);
  assert.deepEqual(await waiting.json(), { phone, name: 'Gate', sent: 0, approved: false, blocked: false });
  const row = await db.prepare('SELECT code,model,app_version FROM sms_phone WHERE id=?').bind(phone).first<Record<string, string>>();
  assert.match(row!.code, /^.{4}-.{4}$/); assert.equal(row!.model, 'Maker Two'); assert.equal(row!.app_version, '0.2.2');
  await db.prepare('UPDATE sms_phone SET approved=1,sent=3 WHERE id=?').bind(phone).run();
  assert.deepEqual(await (await post('/api/sms/state', { phone }, token)).json(), { phone, name: 'Gate', sent: 3, approved: true, blocked: false });
});

test('an Agent mode phone of before the device ids says which device it is with its next look for work', async () => {
  const telegramWorker = (await import('../../../worker/src/worker.js' as string)).default;
  const { sha256Hex, deviceOf } = await import('../../../worker/guard.js');
  const add = async (id: string, token: string) => db.prepare('INSERT INTO phone_agent(id,token_hash,device,created_at) VALUES(?,?,?,1)').bind(id, await sha256Hex(token), 'Maker Three').run();
  await add('agent-old', 'o'.repeat(43)); await add('agent-new', 'n'.repeat(43));
  const look = (token: string, device_id?: string) => telegramWorker.fetch(new Request('https://worker.test/api/phone/next', { method: 'POST',
    headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' }, body: JSON.stringify({ device: 'Maker Three', battery: 80, device_id }) }),
    { DASHBOARD_TOKEN: 'test-token', AGENT_DB: db, DASH: kv, ALLOWED_CHAT_IDS: 'owner-chat' }, { waitUntil: () => {} }) as Promise<Response>;
  const device = 'f7'.repeat(16), code = (await deviceOf(device)).code;
  const codes = async () => Object.fromEntries((await db.prepare("SELECT id,code FROM phone_agent WHERE id LIKE 'agent-%'").all<{ id: string; code: string }>()).results.map((r) => [r.id, r.code]));
  assert.equal((await look('x'.repeat(43), device)).status, 403);
  assert.equal((await look('o'.repeat(43))).status, 200);
  assert.deepEqual(await codes(), { 'agent-old': '', 'agent-new': '' });
  assert.equal((await look('o'.repeat(43), device)).status, 200);
  assert.deepEqual(await codes(), { 'agent-old': code, 'agent-new': '' });
  assert.equal((await look('n'.repeat(43), device)).status, 200);
  assert.deepEqual(await codes(), { 'agent-old': '', 'agent-new': code }, 'the entry in use is the phone');
  await db.prepare("DELETE FROM phone_agent WHERE id LIKE 'agent-%'").run();
});

test('a command is obeyed only from an allowed sender, when senders are listed, and only when it is addressed to this bot', async () => {
  const telegramWorker = (await import('../../../worker/src/worker.js' as string)).default;
  const standalone = (await import('../../../worker/index.js' as string)).default;
  const base = { WEBHOOK_SECRET: 'hook', ALLOWED_CHAT_IDS: 'group-chat', TELEGRAM_BOT_TOKEN: 'bot', DASHBOARD_TOKEN: 'test-token',
    AGENT_TOKEN: 'test-token', AGENT_REPO: 'example/test', AGENT_DB: db, DASH: kv, AGENT_KV: kv, BOT_USERNAME: 'test_bot' };
  const post = async (worker: any, e: object, update: object) => {
    const waiting: Promise<unknown>[] = [];
    const res = await worker.fetch(new Request('https://worker.test/', { method: 'POST',
      headers: { 'X-Telegram-Bot-Api-Secret-Token': 'hook' }, body: JSON.stringify(update) }), e, { waitUntil: (p: Promise<unknown>) => waiting.push(p) });
    await Promise.all(waiting);
    return res as Response;
  };
  const message = (from: string, text: string) => ({ message: { message_id: 1, text, chat: { id: 'group-chat', type: 'group' }, from: { id: from } } });
  const replies = () => sent.filter((s) => s.url.endsWith('/sendMessage')).length;
  const listed = { ...base, ALLOWED_USER_IDS: 'owner-user' };

  await post(telegramWorker, listed, message('stranger', '/help'));
  assert.equal(replies(), 0, 'a sender outside ALLOWED_USER_IDS is ignored');
  await post(telegramWorker, listed, message('owner-user', '/help@other_bot'));
  assert.equal(replies(), 0, 'a command for another bot is ignored');
  await post(telegramWorker, listed, message('owner-user', '/help@Test_Bot'));
  assert.equal(replies(), 1);
  await post(telegramWorker, base, message('stranger', '/help'));
  assert.equal(replies(), 2, 'with no ALLOWED_USER_IDS every member of an allowed chat is obeyed, as before');
  await post(telegramWorker, listed, { callback_query: { id: 'cb', data: 'm:main', from: { id: 'stranger' },
    message: { message_id: 2, chat: { id: 'group-chat' }, text: 'menu' } } });
  assert.equal(sent.filter((s) => s.url.endsWith('/editMessageText')).length, 0, 'a tap from a sender outside ALLOWED_USER_IDS changes nothing');

  sent = [];
  await post(standalone, listed, message('stranger', 'how many orders yesterday?'));
  assert.equal(sent.filter((s) => s.url.includes('api.github.com')).length, 0);
  await post(standalone, listed, message('owner-user', 'how many orders yesterday?'));
  assert.equal(sent.filter((s) => s.url.includes('api.github.com')).length, 1);

  // /dashboard: the page itself, which asks for the eDots username, and a one-time link that shows the numbers only
  sent = [];
  await post(telegramWorker, { ...listed, SESSION_KEY: 'links', DASHBOARD_PAGE: 'https://dash.test/' }, message('owner-user', '/dashboard'));
  const buttons = sent.find((s) => s.url.endsWith('/sendMessage'))!.body.reply_markup.inline_keyboard.flat() as { text: string; url: string }[];
  assert.deepEqual(buttons.map((b) => b.text), ['Open dashboard', 'Numbers only']);
  assert.equal(buttons[0].url, 'https://dash.test/');
  assert.match(buttons[1].url, /^https:\/\/dash\.test\/login\?t=[\w-]+\.[\w-]+$/);
});

test('/status reads the runs in one GitHub call, shows the live schedule, and every message fits Telegram', async () => {
  const { default: telegramWorker, COMMANDS } = await import('../../../worker/src/worker.js' as string) as any;
  const saleRow = (all: string[]) => all.join('\n\n').split('\n\n').find((b) => b.includes(`<b>${COMMANDS.sale.name}</b>`)) ?? assert.fail('no sale row');
  const actions = JSON.parse(readFileSync('../../worker/actions.json', 'utf8')) as Record<string, { workflow: string }>;
  const workflows = [...new Set(Object.values(actions).map((a) => a.workflow))];
  const e = { WEBHOOK_SECRET: 'hook', ALLOWED_CHAT_IDS: 'owner-chat', TELEGRAM_BOT_TOKEN: 'bot', DASHBOARD_TOKEN: 'test-token',
    AGENT_DB: db, DASH: kv, BOT_USERNAME: 'test_bot' };
  const at = new Date(Date.now() - 3600000).toISOString();
  answer = (url) => url.includes('/actions/runs?') ? Response.json({ total_count: workflows.length, workflow_runs: workflows.map((w, i) => ({
    path: '.github/workflows/' + w, status: 'completed', conclusion: i % 2 ? 'success' : 'startup_failure', created_at: at, updated_at: at })) }) : undefined;
  const status = async () => {
    sent = [];
    const waiting: Promise<unknown>[] = [];
    await telegramWorker.fetch(new Request('https://worker.test/', { method: 'POST', headers: { 'X-Telegram-Bot-Api-Secret-Token': 'hook' },
      body: JSON.stringify({ message: { message_id: 1, text: '/status', chat: { id: 'owner-chat' }, from: { id: 1 } } }) }), e,
      { waitUntil: (p: Promise<unknown>) => waiting.push(p) });
    await Promise.all(waiting);
    return sent.filter((s) => s.url.endsWith('/sendMessage')).map((s) => String(s.body.text));
  };
  let parts = await status();
  assert.ok(sent.filter((s) => s.url.includes('api.github.com')).length <= 3, 'one runs call (a few pages at most), not one per workflow');
  assert.ok(parts.length >= 1);
  for (const p of parts) assert.ok(p.length <= 4096, `a message of ${p.length} characters`);
  assert.match(saleRow(parts), /⏰ 3:30 PM daily/);
  assert.doesNotMatch(parts.join('\n'), /No runs yet|GitHub \d/);

  // the owner paused the 3:30 PM sale run in the app: /status no longer shows it
  const list = await (await telegramWorker.fetch(new Request('https://worker.test/api/control', { method: 'POST',
    headers: { Authorization: 'Bearer test-token', 'Content-Type': 'application/json' },
    body: JSON.stringify({ actor: { source: 'telegram', chatId: 'owner-chat' }, operation: 'schedule.list', args: {} }) }), e, {})).json() as any;
  const sale = list.schedule.find((s: any) => s.cmd === 'sale' && s.cron === '0 10 * * *');
  await db.prepare('INSERT INTO agent_schedule(id,enabled,cron,revision,updated_at,updated_by,change_id) VALUES(?,0,NULL,1,1,?,?)')
    .bind(sale.id, 'test', 'c-1').run();
  parts = await status();
  assert.doesNotMatch(saleRow(parts), /⏰ 3:30 PM daily/);
  await db.prepare('DELETE FROM agent_schedule WHERE id=?').bind(sale.id).run();

  // GitHub refused: every row says so, none says there were no runs
  answer = (url) => url.includes('/actions/runs') ? new Response('{}', { status: 500 }) : undefined;
  parts = await status();
  assert.match(parts.join('\n'), /GitHub 500/);
  assert.doesNotMatch(parts.join('\n'), /No runs yet/);
});

const command = async (text: string, e: object = {}) => {
  const telegramWorker = (await import('../../../worker/src/worker.js' as string)).default;
  const base = { WEBHOOK_SECRET: 'hook', ALLOWED_CHAT_IDS: 'owner-chat', TELEGRAM_BOT_TOKEN: 'bot', DASHBOARD_TOKEN: 'test-token',
    AGENT_DB: db, DASH: kv, BOT_USERNAME: 'test_bot', ...e };
  const waiting: Promise<unknown>[] = [];
  await telegramWorker.fetch(new Request('https://worker.test/', { method: 'POST', headers: { 'X-Telegram-Bot-Api-Secret-Token': 'hook' },
    body: JSON.stringify({ message: { message_id: 1, text, chat: { id: 'owner-chat' }, from: { id: 1 } } }) }), base,
    { waitUntil: (p: Promise<unknown>) => waiting.push(p) });
  await Promise.all(waiting);
  return sent.filter((s) => s.url.endsWith('/sendMessage')).map((s) => String(s.body.text));
};

test('a command says where its report goes as its action does, and a refused start says it did not start', async () => {
  const actions = JSON.parse(readFileSync('../../worker/actions.json', 'utf8')) as Record<string, { chat?: boolean }>;
  for (const name of ['portalsale', 'myntrapay', 'myntraexp', 'stock']) {
    sent = [];
    const replies = await command('/' + name);
    const last = replies[replies.length - 1];
    assert.match(last, /started/, name);
    assert.match(last, actions[name].chat ? /Report will come here/ : /Report will come to the main chat/, name);
  }
  sent = [];
  answer = (url) => url.endsWith('/dispatches') ? new Response('{"message":"Resource not accessible"}', { status: 403 }) : undefined;
  const replies = await command('/stock');
  assert.match(replies[replies.length - 1], /Stock.*did not start/s);
  assert.doesNotMatch(replies.join('\n'), /is not a function/);
});

test('secrets are compared through one constant-time helper', async () => {
  const { sameSecret } = await import('../../../worker/guard.js' as string);
  assert.equal(await sameSecret('a-long-shared-secret', 'a-long-shared-secret'), true);
  assert.equal(await sameSecret('a-long-shared-secreT', 'a-long-shared-secret'), false);
  assert.equal(await sameSecret('short', 'a-long-shared-secret'), false);
  assert.equal(await sameSecret('', ''), false, 'an unset secret matches nothing');
  assert.equal(await sameSecret(null, 'x'), false);
  // no secret or bearer token is compared with === / !== anywhere else
  const files = ['../../worker/agent.js', '../../worker/index.js', '../../worker/src/worker.js', '../../worker/phone.js',
    '../../worker/control.js', '../../worker/changes.js', '../../worker/link.js', '../../dashboard/src/index.js', 'src/index.ts', 'src/releases.ts'];
  for (const f of files) {
    const code = readFileSync(f, 'utf8');
    assert.doesNotMatch(code, /[!=]==\s*[`'"]Bearer|Bearer[^\n]*[`'"]\s*\)?\s*[!=]==|[!=]==\s*env\.\w*(SECRET|TOKEN|KEY|HASH)\b|\b(SECRET|TOKEN|HASH)\s*[!=]==/, f);
  }
});

test('every tap is answered: from a chat that is not allowed, and when its work fails', async () => {
  const telegramWorker = (await import('../../../worker/src/worker.js' as string)).default;
  const e = { WEBHOOK_SECRET: 'hook', ALLOWED_CHAT_IDS: 'owner-chat', TELEGRAM_BOT_TOKEN: 'bot', DASHBOARD_TOKEN: 'test-token',
    AGENT_DB: db, DASH: kv, BOT_USERNAME: 'test_bot' };
  const tap = async (chat: string, data: string) => {
    sent = [];
    const waiting: Promise<unknown>[] = [];
    await telegramWorker.fetch(new Request('https://worker.test/', { method: 'POST', headers: { 'X-Telegram-Bot-Api-Secret-Token': 'hook' },
      body: JSON.stringify({ callback_query: { id: 'cb-' + data, data, from: { id: 1 }, message: { message_id: 5, chat: { id: chat }, text: 'menu' } } }) }), e,
      { waitUntil: (p: Promise<unknown>) => waiting.push(p) });
    const settled = await Promise.allSettled(waiting);
    assert.ok(settled.every((s) => s.status === 'fulfilled'), 'no tap is left as an unhandled failure');
    return sent.filter((s) => s.url.endsWith('/answerCallbackQuery'));
  };
  const stranger = await tap('someone-else', 'm:main');
  assert.equal(stranger.length, 1, 'the button stops spinning in a chat that is not allowed');
  assert.equal(sent.filter((s) => s.url.endsWith('/editMessageText')).length, 0);
  answer = (url) => { if (url.includes('api.github.com')) throw new TypeError('network down'); return undefined; };
  const failed = await tap('owner-chat', 'st');
  assert.ok(failed.some((s) => /went wrong|did not/i.test(String(s.body.text)) ) || sent.some((s) => s.url.endsWith('/sendMessage') && /went wrong/.test(String(s.body.text))), 'the owner is told the tap failed');
});

test('a saved login whose body is not a JSON object is refused with 400, not a crash', async () => {
  const telegramWorker = (await import('../../../worker/src/worker.js' as string)).default;
  const e = { ALLOWED_CHAT_IDS: 'owner-chat', TELEGRAM_BOT_TOKEN: 'bot', DASHBOARD_TOKEN: 'test-token', AGENT_DB: db, DASH: kv };
  const save = (path: string, body: string) => telegramWorker.fetch(new Request('https://worker.test' + path, { method: 'POST',
    headers: { Authorization: 'Bearer test-token' }, body }), e, { waitUntil: () => {} }) as Promise<Response>;
  for (const body of ['null', '[]', '"text"', '7']) {
    assert.equal((await save('/api/myntra-session?account=main', body)).status, 400, body);
  }
  assert.equal((await save('/api/myntra-session?account=main', '{"cookies":[{"name":"a","value":"b"}],"source":"bot"}')).status, 200);
  assert.equal((await save('/api/myntra-session?account=../sale', '{"cookies":[{"name":"a","value":"b"}]}')).status, 404);

  // a run that began before a person signed in again: its older login never replaces the new one
  const login = (source: string, value: string, expires: number) => JSON.stringify({ source, cookies: [{ name: 'session', value, expires }] });
  const now = async () => JSON.parse((await kv.get('myntra_session_newone'))!).cookies[0].value;
  await kv.put('myntra_session_newone', login('window', 'new', 2_000_000_000));
  assert.equal((await save('/api/myntra-session?account=newone', login('bot', 'old', 1_999_000_000))).status, 200);
  assert.equal(await now(), 'new');
  await save('/api/myntra-session?account=newone', login('bot', 'renewed', 2_000_000_300));
  assert.equal(await now(), 'renewed');
  await save('/api/myntra-session?account=newone', login('bot', 'later', 1_999_000_000));
  assert.equal(await now(), 'later', "a bot's own save is replaced as before");
});

test('a command refuses a date or month that does not exist and a range that runs backwards', async () => {
  const { COMMANDS } = await import('../../../worker/src/worker.js' as string);
  const refused = (cmd: string, ...args: string[]) => assert.equal(typeof COMMANDS[cmd].inputs(args), 'string', `/${cmd} ${args.join(' ')}`);
  const taken = (cmd: string, ...args: string[]) => assert.equal(typeof COMMANDS[cmd].inputs(args), 'object', `/${cmd} ${args.join(' ')}`);
  refused('sale', '2026-13-45'); refused('sale', '2026-02-30'); refused('sale', '2026-10-05', '2026-10-01');
  refused('sale', '2026-10-01', '2026-10-02', '2026-10-03');
  taken('sale', '2026-10-01', '2026-10-05'); taken('sale', '2024-02-29');
  refused('portalsale', '2026-02-30'); refused('portalsale', '2026-10-31', '2026-10-01'); taken('portalsale', '2026-10-01', '2026-10-31');
  refused('mis', '2026-02-29'); taken('mis', '2026-10-02');
  refused('returns', '2026-13'); taken('returns', '2026-09');
  refused('myntrahistory', '2026-09', '2025-04'); taken('myntrahistory', '2025-04', '2026-09');
  refused('businessreport', '2026-10', '2026-01'); taken('businessreport', 'AJIO', '2026-01', '2026-10');
  refused('myntraexp', '2026-11:2026-04'); refused('myntraexp', '2026-00'); taken('myntraexp', '2026-04:2026-11,2026-12');
  refused('salepic', '2026-13'); taken('salepic', '2026-09');
});
