// The dashboard worker (dashboard/src/index.js) as Cloudflare runs it: its own bindings (dashboard/wrangler.toml), the real app
// API behind the service binding, a local D1 with every migration. No network, and no built page (only the routes are tested).
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { crc32 } from 'node:zlib';
import { createTestHarness, unstable_readConfig, unstable_splitSqlQuery, type TestHarness } from 'wrangler';

let server: TestHarness, db: D1Database, module: { fetch: (r: Request, e: object) => Promise<Response> };
let telegram: { fetch: (r: Request, e: object, ctx: object) => Promise<Response> };
const HOME = 'https://dash.test', KEY = 'dashboard-test-session-key', PASSWORD = 'public-test-password-only';
// the real Telegram worker behind the binding BOT, with settings of its own (the harness runs test/ops_stub instead)
const botVars = { SESSION_KEY: KEY, ALLOWED_CHAT_IDS: 'owner-chat', EXTRA_CHAT_IDS: 'extra-chat' };
const bot = (extra: object = {}) => ({ fetch: (url: string, init: RequestInit) => telegram.fetch(new Request(url, init), { ...botVars, AGENT_DB: db, ...extra }, {}) });
// the same code called here with settings of its own; an app API it must not reach (502 when it does)
const unreachable = { fetch: async () => { throw new Error('unreachable'); } };
const withEnv = (request: Request, extra: object) => module.fetch(request, { DASH: { get: async () => null }, API: unreachable, BOT: bot(), ...extra });

before(async () => {
  const { name, compatibility_date, services, kv_namespaces } = unstable_readConfig({ config: '../../dashboard/wrangler.toml' });
  server = createTestHarness({ workers: [{ configPath: 'wrangler.jsonc', vars: { AUTH_BASE_URL: 'https://api.example.test', APP_ORIGIN: 'https://app.example.test' },
    secrets: { AUTH_SECRET: 'public-dashboard-test-secret-32-characters', WORKER_TOKEN: 'test-worker-token' } }, { configPath: 'test/ops_stub/wrangler.jsonc' },
    { config: { name, compatibility_date, services, kv_namespaces, main: '../../dashboard/src/index.js' } as any }] });
  await server.listen();
  db = (await server.getWorker<{ DB: D1Database }>().getEnv()).DB;
  for (const f of readdirSync('migrations').filter((f) => f.endsWith('.sql')).sort())
    await db.batch(unstable_splitSqlQuery(readFileSync('migrations/' + f, 'utf8')).map((sql) => db.prepare(sql)));
  // what a working pushed last; the others were never written
  await (await server.getWorker<{ DASH: KVNamespace }>('bindal-dashboard').getEnv()).DASH.put('sale', '{"day":"2026-12-22"}');
  await db.prepare(`INSERT INTO app_role(id,name,permissions) VALUES('door','Door only','["app.access"]')`).run();
  for (const [i, [name, role]] of [['owner', 'admin'], ['helper', 'door'], ['mover', 'admin']].entries()) {
    const r = await server.fetch('https://api.example.test/api/auth/sign-up/email', { method: 'POST',
      headers: { Origin: 'https://app.example.test', 'Content-Type': 'application/json', 'CF-Connecting-IP': '198.51.100.' + i }, body: JSON.stringify({ name, username: name, password: PASSWORD }) } as any);
    assert.equal(r.status, 200);
    await db.prepare("UPDATE app_access SET status='active',role_id=? WHERE user_id=(SELECT id FROM user WHERE username=?)").bind(role, name).run();
  }
  module = (await import('../../../dashboard/src/index.js' as string)).default;
  telegram = (await import('../../../worker/src/worker.js' as string)).default;
});
after(async () => { await server?.close(); });

const b64 = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64url');
async function signed(claim: object) {
  const body = b64(new TextEncoder().encode(JSON.stringify(claim)));
  const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(KEY), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  return body + '.' + b64(new Uint8Array(await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(body))));
}
const send = (path: string, init: RequestInit) => server.getWorker('bindal-dashboard').fetch(HOME + path, { redirect: 'manual', ...init } as any) as unknown as Promise<Response>;
const linkForm = (t: string, headers: Record<string, string> = {}) => ({ method: 'POST', body: new URLSearchParams({ t }).toString(), headers: { 'Content-Type': 'application/x-www-form-urlencoded', ...headers } });
type Options = { method?: string; body?: unknown; cookie?: string; ip?: string; headers?: Record<string, string> };
const options = ({ method = 'GET', body, cookie, ip = '192.0.2.1', headers = {} }: Options = {}): RequestInit => ({ method,
  headers: { ...(method === 'GET' ? {} : { Origin: HOME }), ...(body === undefined ? {} : { 'Content-Type': 'application/json' }), ...(cookie ? { Cookie: cookie } : {}), 'CF-Connecting-IP': ip, ...headers },
  ...(body === undefined ? {} : { body: JSON.stringify(body) }) });
const call = (path: string, o: Options = {}) => send(path, options(o));
const jar = (r: Response) => r.headers.getSetCookie().filter((c) => !c.includes('Max-Age=0')).map((c) => c.split(';')[0]).join('; ');
async function signIn(username: string, ip: string, password = PASSWORD) {
  const r = await call('/api/session', { method: 'POST', body: { username, password }, ip });
  return { r, cookie: jar(r) };
}

test('a Telegram link works once, even when it is used twice at the same moment, and never from another site', async () => {
  const t = await signed({ kind: 'login', chat: 'owner-chat', nonce: crypto.randomUUID(), exp: Date.now() + 600000 });
  assert.equal((await send('/login', linkForm(t, { Origin: 'https://elsewhere.test' }))).status, 403);
  const both = await Promise.all([send('/login', linkForm(t)), send('/login', linkForm(t, { Origin: HOME }))]);
  assert.deepEqual(both.map((r) => r.status).sort(), [303, 401]);
  assert.equal((await send('/login', linkForm(t))).status, 401);
  const set = both.find((r) => r.status === 303)!.headers.getSetCookie()[0];
  assert.match(set, /^bd_session=.*HttpOnly; Secure; SameSite=Strict$/);
});

test('an account can be asked for without one: it waits, cannot choose its role, and only the page itself may ask', async () => {
  const ask = (body: object, o: Options = {}) => call('/api/account', { method: 'POST', body, ip: '192.0.2.77', ...o });
  assert.deepEqual(await (await call('/api/account')).json(), { needed: false });
  const wanted = { name: 'New Person', username: 'new.person', password: PASSWORD };
  assert.equal((await ask(wanted, { headers: { Origin: 'https://elsewhere.test' } })).status, 403);
  assert.equal((await ask({ name: 'New Person' })).status, 400);
  const made = await ask({ ...wanted, roleId: 'admin', role_id: 'admin', status: 'active' });
  assert.deepEqual([made.status, await made.json(), jar(made)], [201, { made: true }, '']);
  const row = await db.prepare("SELECT status,role_id FROM app_access WHERE user_id=(SELECT id FROM user WHERE username='new.person')").first();
  assert.deepEqual({ ...row }, { status: 'pending', role_id: 'pending' });
  assert.ok((await ask(wanted)).status >= 400);                                           // the name is taken
  const late = await ask({ ...wanted, username: 'second.person', code: 'a-guessed-code' });      // there is an administrator already
  assert.equal(late.status, 409);
  assert.equal(await db.prepare("SELECT id FROM user WHERE username='second.person'").first(), null);
});

test('a Telegram link shows the numbers and nothing else, and ends when its chat may no longer use the bot', async () => {
  const cookie = 'bd_session=' + await signed({ kind: 'session', chat: 'extra-chat', exp: Date.now() + 86400000 });
  assert.deepEqual(await (await call('/api/session', { cookie })).json(), { link: true });
  const shown = await (await call('/api/data', { cookie })).json() as Record<string, unknown>;
  assert.deepEqual(shown.sale, { day: '2026-12-22' });
  assert.equal(shown.vms, null, 'a number that was never pushed is null, not 0');
  for (const path of ['/api/workspace', '/api/agent/control', '/api/agent/chat']) assert.equal((await call(path, { cookie })).status, 401, path);
  // the Telegram worker itself answers for its links: its key and its lists of chats, nothing of the dashboard's own
  const data = (extra: object) => withEnv(new Request(HOME + '/api/data', { headers: { Cookie: cookie } }), { BOT: bot(extra) });
  assert.equal((await data({})).status, 200);
  assert.equal((await data({ EXTRA_CHAT_IDS: '' })).status, 401, 'the chat was removed from EXTRA_CHAT_IDS');
  assert.equal((await data({ ALLOWED_CHAT_IDS: '', EXTRA_CHAT_IDS: '' })).status, 401, 'no allowlist');
  assert.equal((await data({ SESSION_KEY: 'a-new-key' })).status, 401, 'a new key ends every link');
  assert.equal((await call('/api/data', { cookie: 'bd_session=' + await signed({ kind: 'login', chat: 'owner-chat', exp: Date.now() + 86400000 }) })).status, 401, 'a link is not a session');
  assert.equal((await call('/api/data', { cookie: 'bd_session=' + await signed({ kind: 'session', chat: 'owner-chat', exp: Date.now() - 60000 }) })).status, 401, 'over');
  const fresh = await signed({ kind: 'login', chat: 'someone-else', nonce: crypto.randomUUID(), exp: Date.now() + 600000 });
  assert.equal((await send('/login', linkForm(fresh))).status, 401, 'a link for a chat that is not allowed signs no one in');
});

test('the link the bot sends opens the numbers from its button to the page, once', async () => {
  let message: any;
  const real = globalThis.fetch, waiting: Promise<unknown>[] = [];
  globalThis.fetch = (async (_: unknown, init: RequestInit) => { message = JSON.parse(String(init.body)); return Response.json({ ok: true, result: { message_id: 1 } }); }) as typeof fetch;
  try {
    await telegram.fetch(new Request('https://bot.test/', { method: 'POST', headers: { 'X-Telegram-Bot-Api-Secret-Token': 'hook' },
      body: JSON.stringify({ message: { message_id: 1, text: '/dashboard', chat: { id: 'owner-chat' }, from: { id: 1 } } }) }),
      { ...botVars, AGENT_DB: db, WEBHOOK_SECRET: 'hook', TELEGRAM_BOT_TOKEN: 'bot', DASHBOARD_PAGE: HOME }, { waitUntil: (p: Promise<unknown>) => waiting.push(p) });
    await Promise.all(waiting);
  } finally { globalThis.fetch = real; }
  const url = new URL(message.reply_markup.inline_keyboard[1][0].url);
  const page = await send(url.pathname + url.search, { method: 'GET' });
  assert.equal(page.status, 200);
  const t = (await page.text()).match(/name="t" value="([^"]+)"/)![1];
  assert.equal(t, url.searchParams.get('t'));
  const opened = await send('/login', linkForm(t, { Origin: HOME }));
  assert.equal(opened.status, 303);
  assert.equal((await call('/api/data', { cookie: jar(opened) })).status, 200);
  const again = await send('/login', linkForm(t, { Origin: HOME }));
  assert.equal(again.status, 401); assert.match(await again.text(), /was already used/);
  assert.match(await (await send('/login?t=check', { method: 'GET' })).text(), /has expired/);
});

test('the bot not answering is said, signs no link out, and does not touch who is signed in with a username', async () => {
  const down = { BOT: unreachable }, link = 'bd_session=' + await signed({ kind: 'session', chat: 'owner-chat', exp: Date.now() + 86400000 });
  const visitor = await withEnv(new Request(HOME + '/api/session', { headers: { Cookie: link } }), down);
  assert.equal(visitor.status, 502); assert.deepEqual(visitor.headers.getSetCookie(), []);
  const login = await withEnv(new Request(HOME + '/login?t=abc.def'), down);
  assert.equal(login.status, 502); assert.match(login.headers.get('Content-Type')!, /text\/html/); assert.match(await login.text(), /Try again in a minute/);
  const API = { fetch: async () => Response.json({ user: { permissions: ['reports.read'] } }) };
  assert.equal((await withEnv(new Request(HOME + '/api/data', { headers: { Cookie: '__Host-edots=token' } }), { ...down, API })).status, 200);
});

test('the eDots username signs in; the page never sees the token and each request goes on as that person', async () => {
  assert.equal((await call('/api/session')).status, 401);
  assert.equal((await signIn('owner', '192.0.2.10', 'not-the-password')).r.status, 401);
  const { r, cookie } = await signIn('Owner', '192.0.2.10');
  assert.equal(r.status, 200);
  assert.match(r.headers.getSetCookie()[0], /^__Host-edots=.*; Path=\/; Max-Age=2592000; HttpOnly; Secure; SameSite=Strict$/);
  const token = decodeURIComponent(cookie.slice('__Host-edots='.length));
  const said = await r.text();
  assert.ok(token.length > 20 && !said.includes(token) && !said.includes(token.split('.')[0]), 'the token is only in the cookie');
  assert.equal(JSON.parse(said).user.roleId, 'admin');
  assert.equal((await (await call('/api/session', { cookie })).json() as any).user.username, 'Owner'.toLowerCase());
  assert.deepEqual((await (await call('/api/data', { cookie })).json() as any).sale, { day: '2026-12-22' });
  const workspace = await (await call('/api/workspace', { cookie })).json() as any;
  assert.deepEqual([workspace.github, workspace.today], ['ok', 100]);
  assert.equal((await call('/api/workflows/run', { method: 'POST', cookie, body: { action: 'sale', preview: false } })).status, 200);
  assert.equal((await (await call('/api/agent/chat', { method: 'DELETE', cookie })).json() as any).stopped, JSON.parse(said).user.id, 'the user comes from the session');
});

test('a role that may not see or start something is refused here too', async () => {
  const { cookie } = await signIn('helper', '192.0.2.11');
  assert.equal((await call('/api/session', { cookie })).status, 200);
  assert.equal((await call('/api/data', { cookie })).status, 403);
  assert.equal((await call('/api/workflows/run', { method: 'POST', cookie, body: { action: 'sale', preview: false } })).status, 403);
  assert.deepEqual((await (await call('/api/workspace', { cookie })).json() as any).runs, []);
});

test('a change must come from the page itself, as JSON, and only to what the page needs', async () => {
  const cookie = '__Host-edots=some-token';
  // the app API behind these calls cannot be reached: a request that got through would answer 502
  const answer = async (path: string, o: Options = {}) => (await withEnv(new Request(HOME + path, options({ cookie, ...o })), {})).status;
  const run = { method: 'POST', body: { action: 'sale', preview: false } };
  assert.equal(await answer('/api/workflows/run', run), 502, 'this one goes through');
  for (const headers of [{ Origin: 'https://elsewhere.test' }, { Origin: 'null' }]) assert.equal(await answer('/api/workflows/run', { ...run, headers }), 403);
  assert.equal((await withEnv(new Request(HOME + '/api/workflows/run', { method: 'POST', headers: { Cookie: cookie }, body: '{}' }), {})).status, 403, 'no Origin at all');
  assert.equal(await answer('/api/workflows/run', { ...run, headers: { 'Content-Type': 'text/plain' } }), 415);
  for (const path of ['/api/setup', '/api/internal/control', '/api/auth/sign-up/email', '/api/auth/get-session', '/api/releases', '/api/edots/tasks', '/api/agent/chat/files/../../../me']) {
    assert.equal(await answer(path), 404, path);
  }
  assert.equal(await answer('/api/workspace', { method: 'DELETE' }), 405);
});

test('wrong passwords are counted per address, so one stranger cannot lock the owner out', async () => {
  const codes = [];
  for (let i = 0; i < 6; i++) codes.push((await signIn('owner', '192.0.2.99', 'wrong-password-' + i)).r.status);
  assert.deepEqual(codes, [401, 401, 401, 401, 401, 429]);
  assert.equal((await signIn('owner', '192.0.2.13')).r.status, 200);
});

test('signing out ends the session itself, not only the cookie; a new password can end the other sessions', async () => {
  const one = await signIn('mover', '192.0.2.14'), two = await signIn('mover', '192.0.2.15');
  assert.equal((await call('/api/session', { method: 'DELETE', cookie: one.cookie })).status, 200);
  const again = await call('/api/session', { cookie: one.cookie });
  assert.equal(again.status, 401);
  assert.match(again.headers.getSetCookie()[0], /^__Host-edots=; .*Max-Age=0/);
  const three = await signIn('mover', '192.0.2.16');
  assert.equal((await call('/api/auth/change-password', { method: 'POST', cookie: two.cookie, body: { currentPassword: 'wrong-password', newPassword: 'another-password-1' } })).status, 400);
  const changed = await call('/api/auth/change-password', { method: 'POST', cookie: two.cookie, body: { currentPassword: PASSWORD, newPassword: 'another-password-1', revokeOtherSessions: true } });
  assert.deepEqual(await changed.json(), { saved: true });
  assert.equal((await call('/api/session', { cookie: jar(changed) })).status, 200, 'this browser stays signed in');
  assert.equal((await call('/api/session', { cookie: three.cookie })).status, 401, 'the other one does not');
  assert.equal((await signIn('mover', '192.0.2.17', 'another-password-1')).r.status, 200);
});

test('the app API not answering is said, and signs no one out', async () => {
  const session = (extra: object) => withEnv(new Request(HOME + '/api/session', { headers: { Cookie: '__Host-edots=some-token' } }), extra);
  const r = await session({});
  assert.equal(r.status, 502);
  assert.deepEqual(r.headers.getSetCookie(), []);
});

test('the phone app is always at the same address, whole, and needs no account', async () => {
  const release = { version: '0.2.7', build: 1007, size: 4, sha256: 'ab'.repeat(32), published: 5, objectKey: 'releases/1007/android/x/eDots.apk', url: 'https://app-api.internal/x' };
  const asked: Request[] = [], API = { fetch: async (url: string, init: RequestInit) => { const r = new Request(url, init); asked.push(r); return r.url.includes('/latest') ? Response.json(release) : new Response('APK!'); } };
  assert.deepEqual(await (await withEnv(new Request(HOME + '/api/app'), { API })).json(), { version: '0.2.7', build: 1007, size: 4, sha256: 'ab'.repeat(32), published: 5 });
  const r = await withEnv(new Request(HOME + '/app', { headers: { Range: 'bytes=0-1', 'CF-Connecting-IP': '203.0.113.9' } }), { API });
  assert.deepEqual([r.status, await r.text(), r.headers.get('Content-Length'), r.headers.get('Content-Disposition')], [200, 'APK!', '4', 'attachment; filename="eDots.apk"']);
  assert.equal(asked.at(-1)!.url, 'https://app-api.internal/api/releases/files/releases/1007/android/x/eDots.apk');
  assert.deepEqual([asked.at(-1)!.headers.get('Range'), asked.at(-1)!.headers.get('CF-Connecting-IP')], [null, '203.0.113.9']);
  assert.equal((await withEnv(new Request(HOME + '/app'), { API: { fetch: async () => Response.json({ error: 'none' }, { status: 404 }) } })).status, 404);
  // through the real app API, where nothing is published yet; and only reading is allowed
  assert.equal((await call('/api/app')).status, 404);
  assert.equal((await call('/app', { method: 'POST', body: {} })).status, 405);
});

test('the add-on for Chrome is a whole zip that answers only the page it was downloaded from', async () => {
  const ASSETS = { fetch: async (r: Request) => { const file = `../../dashboard/web/public${new URL(r.url).pathname}`; return existsSync(file) ? new Response(readFileSync(file)) : new Response('', { status: 404 }); } };
  const r = await withEnv(new Request(HOME + '/connect.zip'), { ASSETS });
  assert.deepEqual([r.status, r.headers.get('Content-Type'), r.headers.get('Content-Disposition')], [200, 'application/zip', 'attachment; filename="eDots-Connect.zip"']);
  const bytes = Buffer.from(await r.arrayBuffer()), files: Record<string, Buffer> = {};
  let at = bytes.readUInt32LE(bytes.length - 6);
  for (let i = bytes.readUInt16LE(bytes.length - 12); i > 0; i--) {
    assert.equal(bytes.readUInt32LE(at), 0x02014b50);
    const size = bytes.readUInt32LE(at + 24), length = bytes.readUInt16LE(at + 28), local = bytes.readUInt32LE(at + 42), name = bytes.toString('utf8', at + 46, at + 46 + length), start = local + 30 + length;
    files[name] = bytes.subarray(start, start + size);
    assert.deepEqual([bytes.readUInt32LE(local), crc32(files[name]), bytes.toString('utf8', local + 30, start)], [0x04034b50, bytes.readUInt32LE(at + 16), name]);
    at += 46 + length;
  }
  assert.deepEqual(Object.keys(files), ['manifest.json', 'background.js', 'icon-16.png', 'icon-48.png', 'icon-128.png']);
  const manifest = JSON.parse(files['manifest.json'].toString());
  assert.deepEqual(manifest.externally_connectable.matches, [HOME + '/*']);
  assert.deepEqual([...manifest.permissions, ...manifest.host_permissions], ['cookies', 'scripting', '*://*.myntrainfo.com/*', '*://*.myntra.com/*']);
  // every icon and script the manifest names is in the zip, and the page knows the add-on by the id its key gives
  for (const f of [...Object.values(manifest.icons), manifest.background.service_worker]) assert.ok(files[f as string], String(f));
  const id = createHash('sha256').update(Buffer.from(manifest.key, 'base64')).digest('hex').slice(0, 32).replace(/./g, (c) => String.fromCharCode(97 + parseInt(c, 16)));
  assert.ok(readFileSync('../../dashboard/web/lib/connect.ts', 'utf8').includes(`'${id}'`));
  assert.equal((await withEnv(new Request(HOME + '/connect.zip'), {})).status, 503);
});

test('the address is permanent: the worker keeps its name, needs no secret to work, and the bot sends people there', () => {
  const { name, workers_dev } = unstable_readConfig({ config: '../../dashboard/wrangler.toml' });
  assert.deepEqual([name, workers_dev], ['bindal-dashboard', true]);
  // everything it reads is in wrangler.toml, so a deploy alone makes it work (a missing secret had it down until 23 Dec 2026)
  const reads = new Set([...readFileSync('../../dashboard/src/index.js', 'utf8').matchAll(/\benv\.([A-Z_]+)/g)].map((m) => m[1]));
  assert.deepEqual([...reads].sort(), ['API', 'ASSETS', 'BOT', 'DASH']);
  assert.match(readFileSync('../../worker/wrangler.toml', 'utf8'), /^DASHBOARD_PAGE = "https:\/\/bindal-dashboard\.[a-z0-9-]+\.workers\.dev"$/m);
});

test('the page never writes HTML of its own from what it is given', () => {
  const files = readdirSync('../../dashboard/web', { recursive: true, encoding: 'utf8' }).filter((f) => /\.tsx?$/.test(f));
  assert.ok(files.length > 10);
  for (const f of files) assert.doesNotMatch(readFileSync(join('../../dashboard/web', f), 'utf8'), /dangerouslySetInnerHTML|innerHTML|outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function\(/, f);
});
