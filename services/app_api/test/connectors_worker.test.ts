// eDots connector routes (worker/connectors.js) against a local D1 with every migration, as the app API and the
// Rust agent call them. Every provider and MCP server is answered by the stub below: no test reaches the network.
import { after, before, beforeEach, test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createTestHarness, unstable_splitSqlQuery, type TestHarness } from 'wrangler';
import {
  makeConnectors, CATALOG, parseWwwAuthenticate, protectedResourceUrls, authServerMetadataUrls, pkceChallenge,
  shopifyHmacValid, normalizeShop, safeHttpsUrl, portalIds, canonicalResource,
} from '../../../worker/connectors.js';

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

type Sent = { url: string; method: string; body: string; headers: Record<string, string> };
let sent: Sent[] = [];
let answer: (url: string, init: RequestInit) => Response | undefined = () => undefined;
beforeEach(() => { sent = []; answer = () => undefined; });
const fetchImpl = async (input: string | URL | Request, init: RequestInit = {}) => {
  const url = String(input);
  const body = typeof init.body === 'string' ? init.body : init.body instanceof URLSearchParams ? init.body.toString() : '';
  sent.push({ url, method: init.method || 'GET', body, headers: Object.fromEntries(new Headers(init.headers).entries()) });
  const got = answer(url, init);
  if (!got) throw new TypeError('no network in tests: ' + url);
  return got;
};
const dispatched: { workflow: string; inputs: Record<string, string> }[] = [];
const told: string[][] = [], stored = new Map<string, string>();
const connectors = makeConnectors({ trimChance: 1, fetchImpl,
  dispatch: async (_env, workflow, inputs) => { dispatched.push({ workflow, inputs }); }, tell: async (_env: unknown, ...said: string[]) => { told.push(said); } });

const SECRET = 'connectors-test-secret';
let extra: Record<string, unknown> = {};
const env = () => ({ AGENT_DB: db, DASH: { put: async (k: string, v: string) => { stored.set(k, v); } }, DASHBOARD_TOKEN: 'edots-token', CONNECTORS_SECRET: SECRET, ...extra } as Record<string, unknown>);
const call = (path: string, method = 'GET', body?: unknown, auth = 'Bearer edots-token', e = env()) => connectors.route(
  new Request('https://worker.test' + path, { method, headers: { Authorization: auth, 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body) }),
  e, new URL('https://worker.test' + path).pathname) as Promise<Response>;
const json = async (r: Response | Promise<Response>) => (await r).json() as Promise<any>;
const connector = async (id: string) => (await json(call('/api/edots/connectors'))).connectors.find((c: any) => c.id === id);
const callback = (query: string) => connectors.route(new Request('https://worker.test/oauth/callback?' + query), env(),
  '/oauth/callback') as Promise<Response>;
const stateOf = (url: string) => new URL(url).searchParams.get('state')!;

test('only connector paths are answered, and the API only with the bearer token', async () => {
  assert.equal(connectors.route(new Request('https://worker.test/api/edots/tasks'), env(), '/api/edots/tasks'), null);
  assert.equal(connectors.route(new Request('https://worker.test/api/edots/connectorsx'), env(), '/api/edots/connectorsx'), null);
  assert.equal((await call('/api/edots/connectors', 'GET', undefined, 'Bearer wrong')).status, 403);
  assert.equal((await call('/api/edots/connectors', 'GET', undefined, '')).status, 403);
  assert.equal((await call('/api/edots/connectors/nothing/else/here')).status, 404);
  assert.equal((await call('/api/edots/connectors/github', 'PUT', '{not json')).status, 400);
});

test('the list has the catalogue and every session portal, saved or not', async () => {
  const got = await json(call('/api/edots/connectors'));
  assert.deepEqual(got.catalog.map((k: any) => k.kind), ['google', 'github', 'huggingface', 'custom', 'amazon', 'shopify', 'myntra',
    'ajio', 'flipkart', 'meesho', 'nykaa']);
  assert.deepEqual(CATALOG.filter((k) => k.status === 'coming').map((k) => k.kind), ['meesho', 'nykaa']);
  assert.ok(got.catalog.find((k: any) => k.kind === 'ajio').workings.includes('ajiospf'));
  const ids = got.connectors.map((c: any) => c.id);
  for (const id of ['myntra', 'myntra_dbcc', 'myntra_fmcc', 'myntra_exim', 'ajio', 'flipkart', 'meesho', 'nykaa']) assert.ok(ids.includes(id), id);
  const nykaa = got.connectors.find((c: any) => c.id === 'nykaa');
  assert.equal(nykaa.status, 'coming');
  assert.equal(nykaa.revision, 0);
  assert.deepEqual(got.connectors.find((c: any) => c.id === 'myntra_dbcc').config, { account: 'DBCC' });
});

test('a connector is saved only over the revision that was read; bad input is refused', async () => {
  let res = await call('/api/edots/connectors/github', 'PUT', { kind: 'github', revision: 0 });
  assert.equal(res.status, 200);
  let row = (await res.json() as any).connector;
  assert.equal(row.url, 'https://api.githubcopilot.com/mcp/');
  assert.equal(row.status, 'needs_auth');
  assert.equal(row.revision, 1);
  res = await call('/api/edots/connectors/github', 'PUT', { kind: 'github', revision: 0 });
  assert.equal(res.status, 409);
  assert.equal((await res.json() as any).revision, 1);
  res = await call('/api/edots/connectors/github', 'PUT', { kind: 'github', name: 'My GitHub', tools: { list_issues: 'on' }, revision: 1 });
  row = (await res.json() as any).connector;
  assert.deepEqual([row.name, row.revision, row.tools], ['My GitHub', 2, { list_issues: 'on' }]);
  assert.equal((await call('/api/edots/connectors/github_2', 'PUT', { kind: 'github', revision: 0 })).status, 409, 'one GitHub only');
  assert.equal((await call('/api/edots/connectors/github', 'PUT', { kind: 'google', revision: 2 })).status, 400);
  assert.equal((await call('/api/edots/connectors/Bad-Id', 'PUT', { kind: 'custom', revision: 0 })).status, 404);
  assert.equal((await call('/api/edots/connectors/calls', 'PUT', { kind: 'custom', revision: 0 })).status, 404);
  assert.equal((await call('/api/edots/connectors/x1', 'PUT', { kind: 'madeup', revision: 0 })).status, 400);
  for (const url of ['http://mcp.example.com/', 'https://127.0.0.1/mcp', 'https://localhost/mcp', 'https://10.1.2.3/', 'https://[::1]/',
    'https://user:pw@mcp.example.com/'])
    assert.equal((await call('/api/edots/connectors/mine', 'PUT', { kind: 'custom', url, revision: 0 })).status, 400, url);
  assert.equal((await call('/api/edots/connectors/mine', 'PUT', { kind: 'custom', url: 'https://mcp.example.com/mcp', header: 'Bad Header',
    revision: 0 })).status, 400);
  assert.equal((await call('/api/edots/connectors/mine', 'PUT', { kind: 'custom', url: 'https://mcp.example.com/mcp',
    tools: { x: 'maybe' }, revision: 0 })).status, 400);
  assert.equal((await call('/api/edots/connectors/ajio_2', 'PUT', { kind: 'ajio', revision: 0 })).status, 400, 'portal rows have fixed ids');
  // a locked tool is never free
  res = await call('/api/edots/connectors/google', 'PUT', { kind: 'google', config: { services: ['gmail', 'calendar'] },
    tools: { gmail_send: 'on', gmail_search: 'on' }, revision: 0 });
  row = (await res.json() as any).connector;
  assert.deepEqual(row.tools, { gmail_send: 'ask', gmail_search: 'on' });
  assert.deepEqual(row.config.services, ['gmail', 'calendar']);
  assert.equal((await call('/api/edots/connectors/google', 'PUT', { kind: 'google', config: { services: ['fax'] }, revision: 1 })).status, 400);
  // delete with a stale revision is refused, then works
  assert.equal((await call('/api/edots/connectors/github?revision=1', 'DELETE')).status, 409);
  assert.deepEqual(await json(call('/api/edots/connectors/github?revision=2', 'DELETE')), { deleted: true });
  assert.equal((await call('/api/edots/connectors/github', 'DELETE')).status, 404);
});

test('a pasted token is kept encrypted, never listed, and given only to the agent', async () => {
  await call('/api/edots/connectors/huggingface', 'PUT', { kind: 'huggingface', revision: 0 });
  const token = 'hf_secretvalue_1234567890';
  extra = { CONNECTORS_SECRET: undefined, KEYS_SECRET: undefined };
  assert.equal((await call('/api/edots/connectors/huggingface/secret', 'PUT', { token })).status, 503);
  extra = {};
  assert.equal((await call('/api/edots/connectors/huggingface/secret', 'PUT', { token: '' })).status, 400);
  assert.equal((await call('/api/edots/connectors/huggingface/secret', 'PUT', { token: 'x'.repeat(8193) })).status, 400);
  assert.equal((await call('/api/edots/connectors/myntra/secret', 'PUT', { token })).status, 404);
  const res = await call('/api/edots/connectors/huggingface/secret', 'PUT', { token });
  const text = await res.text();
  assert.equal(res.status, 200);
  assert.ok(!text.includes(token) && !text.includes('secret_ct') && !text.includes('access_ct'));
  assert.equal(JSON.parse(text).connector.status, 'connected');
  assert.equal(JSON.parse(text).connector.auth, 'token');
  const listed = await (await call('/api/edots/connectors')).text();
  assert.ok(!listed.includes(token) && !listed.includes('secret_') && !listed.includes('access_'));
  const stored = await db.prepare("SELECT secret_ct FROM edots_connector WHERE id='huggingface'").first<any>();
  assert.ok(stored.secret_ct && !stored.secret_ct.includes(token));
  const got = await json(call('/api/edots/connectors/huggingface/access', 'POST'));
  assert.deepEqual(got, { kind: 'huggingface', url: 'https://huggingface.co/mcp', header: 'Authorization', token, expires: 0, config: {} });
  // another worker secret cannot read it: the connector reads as not connected
  extra = { CONNECTORS_SECRET: 'another-secret' };
  const refused = await call('/api/edots/connectors/huggingface/access', 'POST');
  assert.equal(refused.status, 409);
  extra = {};
  assert.equal((await connector('huggingface')).status, 'needs_auth');
});

test('the tool list the agent read is saved, cut to size, and a locked tool stops being free', async () => {
  await call('/api/edots/connectors/shop_tools', 'PUT', { kind: 'custom', url: 'https://tools.example.com/mcp', auth: 'none',
    tools: { delete_all: 'on' }, revision: 0 });
  const tools = Array.from({ length: 205 }, (_, i) => ({ name: 'tool_' + i, description: 'd'.repeat(600), read_only: true }));
  tools[0] = { name: 'delete_all', description: 'Deletes', read_only: false, locked: true } as any;
  assert.deepEqual(await json(call('/api/edots/connectors/shop_tools/tools', 'PUT', { tools, error: '' })), { ok: true, tools: 200 });
  const row = await connector('shop_tools');
  assert.equal(row.tool_cache.length, 200);
  assert.equal(row.tool_cache[1].description.length, 500);
  assert.equal(row.tools.delete_all, 'ask');
  assert.equal(row.status, 'connected');
  assert.equal(row.auth, 'none');
  assert.deepEqual(await json(call('/api/edots/connectors/shop_tools/access', 'POST')),
    { kind: 'custom', url: 'https://tools.example.com/mcp', header: 'Authorization', token: '', expires: 0, config: {} });
  assert.equal((await call('/api/edots/connectors/shop_tools/tools', 'PUT', { tools: [{ name: 'bad name' }] })).status, 400);
});

test('the login check updates the session portal rows', async () => {
  const res = await call('/api/edots/connectors/portal-status', 'PUT', { logins: [
    { name: 'Myntra MAIN', state: 'ok', detail: '', todo: '' },
    { name: 'Myntra DBCC', state: 'ended', detail: 'portal answered HTTP 401', todo: 'Press Connect' },
    { name: 'Myntra FMCC', state: 'soon', detail: 'expires 16 Dec', todo: 'Sign in again before then' },
    { name: 'Myntra Ads', state: 'ended', detail: 'x', todo: 'y' },
    { name: 'Myntra API DBCC', state: 'ok' },
    { name: 'AJIO', state: 'unsure', detail: 'could not be checked', todo: '' },
    { name: 'Flipkart', state: 'ok' },
    { name: 'OMSGuru', state: 'ended', detail: 'x' },
  ] });
  assert.deepEqual(await res.json(), { updated: 5 });
  const list = (await json(call('/api/edots/connectors'))).connectors;
  const by = Object.fromEntries(list.map((c: any) => [c.id, c]));
  assert.deepEqual([by.myntra.status, by.myntra.last_error, by.myntra.auth, by.myntra.revision], ['connected', '', 'session', 1]);
  assert.equal(by.myntra_dbcc.status, 'ended');
  assert.equal(by.myntra_dbcc.last_error, 'portal answered HTTP 401 - Press Connect');
  assert.equal(by.myntra_dbcc.name, 'Myntra seller (DBCC)');
  assert.ok(by.myntra_dbcc.checked > 0);
  assert.deepEqual([by.myntra_fmcc.status, by.myntra_fmcc.last_error], ['connected', 'expires 16 Dec - Sign in again before then']);
  assert.equal(by.myntra_exim.saved, false);
  assert.equal(by.ajio.status, 'error');
  assert.equal(by.flipkart.status, 'connected');
  assert.ok(!list.some((c: any) => c.id === 'myntra_ads' || c.id === 'omsguru'));
  const access = await json(call('/api/edots/connectors/myntra_dbcc/access', 'POST'));
  assert.equal(access.kind, 'myntra');
  assert.equal(access.status, 'ended');
  assert.equal(access.token, undefined);
  assert.equal((await call('/api/edots/connectors/portal-status', 'PUT', { logins: 'x' })).status, 400);
});

const logins = async () => (await json(call('/api/edots/connectors'))).logins as any[];
const status = (names: Record<string, Record<string, string>>, full = false) => call('/api/edots/connectors/portal-status', 'PUT', { full, logins: Object.entries(names).map(([name, l]) => ({ name, state: 'ok', detail: '', todo: '', ...l })) });
const NAMES = { 'Myntra MAIN': { seller: '19170' }, 'Myntra DBCC': { seller: '32207', state: 'ended', detail: 'logged out' }, 'Myntra Ads': { state: 'ended' }, OMSGuru: {}, 'Myntra API MAIN': {}, 'AJIO SRM': {}, Slikk: { state: 'info', detail: 'by SMS code' } };
const cookie = (name: string, value = 'v', more: object = {}) => ({ name, value, domain: 'partnersapi.myntrainfo.com', path: '/', httpOnly: true, secure: true, expires: null, ...more });
const LOGIN = [cookie('erp.at', 'at-1', { expires: 1_900_000_000 }), cookie('erp.rt', 'rt-1', { expires: 1_900_000_000 }), cookie('session', 's-1', { expires: 4_000_000_000.7 })];

test('every login is listed as the login check found it, and how it is signed in again', async () => {
  assert.equal((await status({ ...NAMES, 'Myntra GONE': {} }, true)).status, 200);
  assert.equal((await status(NAMES, true)).status, 200);
  const list = await logins(), by = Object.fromEntries(list.map((l) => [l.id, l]));
  assert.deepEqual(list.map((l) => l.id), ['myntra', 'myntra_dbcc', 'myntra_ads', 'omsguru', 'myntra_api_main', 'ajio_srm', 'slikk'], "in the login check's order, and one that is gone is gone");
  assert.deepEqual([by.myntra_dbcc.name, by.myntra_dbcc.state, by.myntra_dbcc.detail, by.myntra_dbcc.connected], ['Myntra DBCC', 'ended', 'logged out', 0]);
  assert.ok(Date.now() - by.myntra.checked < 60_000);
  assert.deepEqual([by.myntra.window.open, by.myntra_ads.window.open], ['https://partners.myntrainfo.com/', 'https://advertising.myntra.com/']);
  assert.deepEqual([by.omsguru.secrets, by.ajio_srm.secrets], [['OMSGURU_EMAIL', 'OMSGURU_PASSWORD', 'OMSGURU_OTP'], ['SRM_USERNAME', 'SRM_PASSWORD']]);
  for (const id of ['myntra_api_main', 'slikk']) assert.deepEqual([by[id].window, by[id].secrets], [undefined, undefined], id);
  // a look at one login changes that one only, and the whole portal failing keeps the accounts' names
  await status({ 'Myntra DBCC': {} });
  assert.deepEqual((await logins()).slice(0, 3).map((l) => [l.id, l.state]), [['myntra', 'ok'], ['myntra_dbcc', 'ok'], ['myntra_ads', 'ended']]);
  await status({ Myntra: { state: 'unsure', detail: 'the check itself failed' } });
  assert.deepEqual((await logins()).slice(0, 3).map((l) => [l.name, l.state]), [['Myntra MAIN', 'unsure'], ['Myntra DBCC', 'unsure'], ['Myntra Ads', 'ended']]);
});

test("a sign-in from the portal's own window is saved as the workings read it, and looked at right away", async () => {
  await status(NAMES, true);
  dispatched.length = 0; told.length = 0; stored.clear();
  const post = (id: string, body: object) => call(`/api/edots/connectors/${id}/session`, 'POST', body);
  const strange = [cookie('other', 'x', { domain: 'elsewhere.test' }), cookie('wide', 'w', { domain: '.myntrainfo.com', httpOnly: false }), cookie('bad', 'a;b'), cookie('all', 'x', { domain: 'com' }), null];
  assert.deepEqual(await json(post('myntra_dbcc', { cookies: [...LOGIN, ...strange], seller: '32207', by: 'Asha' })), { id: 'myntra_dbcc', name: 'Myntra DBCC', seller: '32207', checking: true });
  const saved = JSON.parse(stored.get('myntra_session_dbcc')!);
  assert.equal(saved.source, 'window');
  assert.ok(Date.now() - Date.parse(saved.savedAt) < 60_000);
  // only `session` tells how long the login lasts; the short ones would read as "runs out today"
  assert.deepEqual(saved.cookies.map((c: any) => [c.name, c.value, c.domain, c.expires, c.httpOnly]), [['erp.at', 'at-1', 'partnersapi.myntrainfo.com', -1, true], ['erp.rt', 'rt-1', 'partnersapi.myntrainfo.com', -1, true],
    ['session', 's-1', 'partnersapi.myntrainfo.com', 4_000_000_000, true], ['wide', 'w', '.myntrainfo.com', -1, false]]);
  assert.deepEqual([dispatched, told], [[{ workflow: 'login-check.yml', inputs: { only: 'myntra dbcc' } }], [['Myntra DBCC', 'Asha']]]);
  const row = (await logins()).find((l) => l.id === 'myntra_dbcc');
  assert.deepEqual([row.by, row.connected > row.checked, JSON.stringify(row).includes('at-1')], ['Asha', true, false], 'and no cookie comes back');

  // signed in as the other account: saved where it belongs, never over the wrong one; both are looked at
  assert.equal((await json(post('myntra_dbcc', { cookies: LOGIN, seller: '19170', by: '' }))).id, 'myntra');
  assert.ok(stored.has('myntra_session'));
  assert.deepEqual(dispatched.at(-1)!.inputs, { only: 'myntra main,myntra dbcc' });
  stored.clear();
  const nobody = await post('myntra_dbcc', { cookies: LOGIN, seller: '999' });
  assert.equal(nobody.status, 409);
  assert.match((await nobody.json() as any).error, /seller 999.*Nothing was saved/);
  for (const body of [{ cookies: LOGIN.slice(1), seller: '32207' }, { cookies: LOGIN, seller: '' }, { cookies: 'x', seller: '32207' }, { cookies: LOGIN.map((c) => ({ ...c, domain: 'elsewhere.test' })), seller: '32207' }])
    assert.equal((await post('myntra_dbcc', body)).status, 400, JSON.stringify(body).slice(0, 80));
  for (const id of ['omsguru', 'slikk', 'unknown_one']) assert.equal((await post(id, { cookies: LOGIN, seller: '1' })).status, 404, id);
  assert.equal(stored.size, 0);

  const ads = [...LOGIN, cookie('_xsrf', 'x-1'), cookie('_ga', 'g')].map((c) => ({ ...c, domain: c.name === '_xsrf' ? '.myntra.com' : 'spectrum-advertising-api.myntra.com' }));
  assert.equal((await json(post('myntra_ads', { cookies: ads, seller: 'yes', by: 'Asha' }))).name, 'Myntra Ads');
  assert.equal(JSON.parse(stored.get('myntra_ads_session')!).cookie, 'erp.at=at-1; erp.rt=rt-1; session=s-1; _xsrf=x-1');
});

test('one login or all of them can be looked at again', async () => {
  await status(NAMES, true);
  dispatched.length = 0;
  for (const id of ['omsguru', 'myntra_dbcc', 'all']) assert.deepEqual(await json(call(`/api/edots/connectors/${id}/check`, 'POST')), { started: true }, id);
  assert.deepEqual(dispatched.map((d) => d.inputs), [{ only: 'omsguru' }, { only: 'myntra dbcc' }, {}]);
  assert.equal((await call('/api/edots/connectors/unknown_one/check', 'POST')).status, 404);
  assert.equal((await call('/api/edots/connectors/all', 'PUT', { kind: 'custom', revision: 0 })).status, 404);
});

test('Check again starts the login check for that portal; Meesho and Nykaa have no client yet', async () => {
  dispatched.length = 0;
  assert.deepEqual(await json(call('/api/edots/connectors/myntra_exim/check', 'POST')), { started: true });
  assert.deepEqual(await json(call('/api/edots/connectors/ajio/check', 'POST')), { started: true });
  assert.deepEqual(dispatched, [{ workflow: 'login-check.yml', inputs: { only: 'myntra' } },
    { workflow: 'login-check.yml', inputs: { only: 'ajio' } }]);
  const meesho = await call('/api/edots/connectors/meesho/check', 'POST');
  assert.equal(meesho.status, 400);
  assert.match((await meesho.json() as any).error, /no client yet/);
  assert.equal((await call('/api/edots/connectors/meesho/oauth', 'POST', {})).status, 404, 'a virtual portal row starts no sign-in');
  await call('/api/edots/connectors/meesho', 'PUT', { kind: 'meesho', revision: 0 });
  assert.equal((await call('/api/edots/connectors/meesho/oauth', 'POST', {})).status, 400);
  assert.equal((await connector('meesho')).status, 'coming');
});

test('an approved call is saved whole, claimed once and finished once', async () => {
  const created = await json(call('/api/edots/connectors/calls', 'POST', { connector: 'myntra', tool: 'portal_working',
    args: { working: 'myntraspf', note: 'n'.repeat(5000) }, summary: 's'.repeat(700), task_id: 'task1', chat: 'owner-chat' }));
  assert.match(created.id, /^[a-f0-9]{16}$/);
  let got = (await json(call('/api/edots/connectors/calls/' + created.id))).call;
  assert.equal(got.args.note.length, 5000);
  assert.equal(got.summary.length, 600);
  assert.equal(got.status, 'pending');
  const claimed = await call(`/api/edots/connectors/calls/${created.id}/claim`, 'POST');
  assert.equal(claimed.status, 200);
  assert.equal((await claimed.json() as any).call.status, 'running');
  assert.equal((await call(`/api/edots/connectors/calls/${created.id}/claim`, 'POST')).status, 409);
  got = (await json(call('/api/edots/connectors/calls/' + created.id, 'PUT', { status: 'done', result: 'r'.repeat(9000) }))).call;
  assert.deepEqual([got.status, got.result.length], ['done', 8000]);
  assert.equal((await call('/api/edots/connectors/calls/' + created.id, 'PUT', { status: 'failed' })).status, 409);
  assert.equal((await call('/api/edots/connectors/calls/' + created.id, 'PUT', { status: 'weird' })).status, 400);
  assert.equal((await call('/api/edots/connectors/calls/0123456789abcdef')).status, 404);
  assert.equal((await call('/api/edots/connectors/calls', 'POST', { connector: 'nobody', tool: 'x', args: {} })).status, 404);
  assert.equal((await call('/api/edots/connectors/calls', 'POST', { connector: 'myntra', tool: 'bad tool', args: {} })).status, 400);
  assert.equal((await call('/api/edots/connectors/calls', 'POST', { connector: 'myntra', tool: 'x', args: [1] })).status, 400);
  assert.equal((await call('/api/edots/connectors/calls', 'POST', { connector: 'myntra', tool: 'x',
    args: { a: 'x'.repeat(60_001) } })).status, 413);
});

test('Google: no client secrets is a plain 503; one tap signs in, and the access token is refreshed and ended', async () => {
  const res = await call('/api/edots/connectors/google/oauth', 'POST', {});
  assert.equal(res.status, 503);
  assert.match((await res.json() as any).error, /GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET/);
  extra = { GOOGLE_CLIENT_ID: 'gid', GOOGLE_CLIENT_SECRET: 'gsecret' };
  const { url } = await json(call('/api/edots/connectors/google/oauth', 'POST', {}));
  const u = new URL(url);
  assert.equal(u.origin + u.pathname, 'https://accounts.google.com/o/oauth2/v2/auth');
  const q = u.searchParams;
  assert.equal(q.get('redirect_uri'), 'https://worker.test/oauth/callback');
  assert.equal(q.get('access_type'), 'offline');
  assert.equal(q.get('prompt'), 'consent');
  assert.equal(q.get('code_challenge_method'), 'S256');
  assert.equal(q.get('scope'), 'openid email https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/gmail.compose ' +
    'https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/calendar.readonly');
  const state = stateOf(url);
  answer = (to) => {
    if (to === 'https://oauth2.googleapis.com/token') return Response.json({ access_token: 'ya29.first', refresh_token: '1//refresh', expires_in: 3599 });
    if (to === 'https://openidconnect.googleapis.com/v1/userinfo') return Response.json({ email: 'owner@example.com' });
    return undefined;
  };
  const page = await callback(`state=${state}&code=4%2Fcode`);
  const html = await page.text();
  assert.equal(page.status, 200);
  assert.match(html, /Connected: Google \(owner@example.com\)\. You can go back to the eDots app\./);
  assert.ok(!html.includes('<script'));
  const exchange = new URLSearchParams(sent[0].body);
  assert.equal(exchange.get('grant_type'), 'authorization_code');
  assert.equal(await pkceChallenge(exchange.get('code_verifier')!), q.get('code_challenge'));
  assert.equal((await callback(`state=${state}&code=again`)).status, 400, 'a state is used once');
  const row = await connector('google');
  assert.deepEqual([row.status, row.account, row.auth], ['connected', 'owner@example.com', 'oauth']);

  // the cached token while it has time left; a new one when under 5 minutes are left
  assert.equal((await json(call('/api/edots/connectors/google/access', 'POST'))).token, 'ya29.first');
  await db.prepare("UPDATE edots_connector SET access_expires=? WHERE id='google'").bind(Math.floor(Date.now() / 1000) + 60).run();
  sent = [];
  answer = (to) => to === 'https://oauth2.googleapis.com/token' ? Response.json({ access_token: 'ya29.second', expires_in: 3600 }) : undefined;
  const fresh = await json(call('/api/edots/connectors/google/access', 'POST'));
  assert.equal(fresh.token, 'ya29.second');
  assert.equal(new URLSearchParams(sent[0].body).get('refresh_token'), '1//refresh');
  await db.prepare("UPDATE edots_connector SET access_expires=1 WHERE id='google'").run();
  answer = () => Response.json({ error: 'invalid_grant' }, { status: 400 });
  const ended = await call('/api/edots/connectors/google/access', 'POST');
  assert.equal(ended.status, 409);
  const after = await connector('google');
  assert.equal(after.status, 'needs_auth');
  assert.match(after.last_error, /invalid_grant/);

  // disconnect: the grant is revoked at Google too (best effort)
  sent = [];
  answer = (to) => to.startsWith('https://oauth2.googleapis.com/revoke') ? new Response('', { status: 200 }) : undefined;
  assert.deepEqual(await json(call('/api/edots/connectors/google', 'DELETE')), { deleted: true });
  assert.equal(sent[0].url, 'https://oauth2.googleapis.com/revoke?token=1%2F%2Frefresh');
  extra = {};
});

test('a callback with an unknown or missing state, or a provider error, is a plain error page', async () => {
  for (const q of ['state=nobody&code=x', 'code=x', '']) {
    const res = await callback(q);
    assert.equal(res.status, 400, q);
    assert.equal(res.headers.get('Content-Type'), 'text/html; charset=utf-8');
    assert.match(await res.text(), /Sign-in not completed/);
  }
  extra = { GOOGLE_CLIENT_ID: 'gid', GOOGLE_CLIENT_SECRET: 'gsecret' };
  await call('/api/edots/connectors/google_2', 'PUT', { kind: 'google', revision: 0 });
  const { url } = await json(call('/api/edots/connectors/google_2/oauth', 'POST', {}));
  const res = await callback(`state=${stateOf(url)}&error=access_denied<script>`);
  const html = await res.text();
  assert.equal(res.status, 400);
  assert.ok(html.includes('access_denied') && !html.includes('<script>'));
  assert.match((await connector('google_2')).last_error, /access_denied/);
  extra = {};
});

test('Shopify: the store name is checked, the install is signed by Shopify and saved for that store', async () => {
  await call('/api/edots/connectors/shopify', 'PUT', { kind: 'shopify', revision: 0 });
  for (const shop of ['', 'bad store', 'evil.com/x.myshopify.com', '-x'])
    assert.equal((await call('/api/edots/connectors/shopify/oauth', 'POST', { shop })).status, 400, shop);
  assert.equal((await call('/api/edots/connectors/shopify/oauth', 'POST', { shop: 'bindal' })).status, 503);
  extra = { SHOPIFY_CLIENT_ID: 'sid', SHOPIFY_CLIENT_SECRET: 'ssecret' };
  const { url } = await json(call('/api/edots/connectors/shopify/oauth', 'POST', { shop: 'https://Bindal.myshopify.com/admin' }));
  const u = new URL(url);
  assert.equal(u.origin + u.pathname, 'https://bindal.myshopify.com/admin/oauth/authorize');
  assert.equal(u.searchParams.get('scope'), 'read_products,read_orders,read_inventory,write_products,write_inventory');
  assert.equal((await connector('shopify')).config.shop, 'bindal.myshopify.com');
  const state = stateOf(url);
  const signed = async (params: Record<string, string>, secret = 'ssecret') => {
    const p = new URLSearchParams(params);
    const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(secret), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
    const msg = [...p.entries()].sort(([a], [b]) => (a < b ? -1 : 1)).map(([k, v]) => `${k}=${v}`).join('&');
    p.set('hmac', [...new Uint8Array(await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(msg)))]
      .map((b) => b.toString(16).padStart(2, '0')).join(''));
    return p.toString();
  };
  // a forged signature uses up nothing: the state is single use anyway, so start again after it
  let res = await callback(await signed({ code: 'c', shop: 'bindal.myshopify.com', state, timestamp: '1' }, 'wrong'));
  assert.equal(res.status, 502);
  assert.match(await res.text(), /signature/);
  const second = stateOf((await json(call('/api/edots/connectors/shopify/oauth', 'POST', { shop: 'bindal' }))).url);
  answer = (to) => to === 'https://bindal.myshopify.com/admin/oauth/access_token' ? Response.json({ access_token: 'shpat_x', scope: 'read_orders' }) : undefined;
  res = await callback(await signed({ code: 'c', shop: 'bindal.myshopify.com', state: second, timestamp: '1', host: 'aG9zdA' }));
  assert.equal(res.status, 200);
  assert.match(await res.text(), /Connected: Shopify store \(bindal\.myshopify\.com\)/);
  assert.deepEqual(JSON.parse(sent[0].body), { client_id: 'sid', client_secret: 'ssecret', code: 'c' });
  assert.deepEqual(await json(call('/api/edots/connectors/shopify/access', 'POST')), { kind: 'shopify',
    url: 'https://bindal.myshopify.com/admin/api/2025-10/graphql.json', header: 'X-Shopify-Access-Token', token: 'shpat_x', expires: 0,
    config: { shop: 'bindal.myshopify.com' } });
  extra = {};
});

test('Amazon: the Seller Central consent page, then the LWA tokens and the seller id', async () => {
  await call('/api/edots/connectors/amazon', 'PUT', { kind: 'amazon', revision: 0 });
  assert.equal((await call('/api/edots/connectors/amazon/oauth', 'POST', {})).status, 503);
  extra = { AMAZON_SPAPI_APP_ID: 'amzn1.sp.solution.x', AMAZON_LWA_CLIENT_ID: 'lwa', AMAZON_LWA_CLIENT_SECRET: 'lwas',
    AMAZON_SPAPI_DRAFT: '1', OAUTH_REDIRECT_URI: 'https://bot.example.com/oauth/callback' };
  const { url } = await json(call('/api/edots/connectors/amazon/oauth', 'POST', {}));
  const u = new URL(url);
  assert.equal(u.origin + u.pathname, 'https://sellercentral.amazon.in/apps/authorize/consent');
  assert.deepEqual([u.searchParams.get('application_id'), u.searchParams.get('version'), u.searchParams.get('redirect_uri')],
    ['amzn1.sp.solution.x', 'beta', 'https://bot.example.com/oauth/callback']);
  answer = (to) => to === 'https://api.amazon.com/auth/o2/token' ? Response.json({ access_token: 'Atza|a', refresh_token: 'Atzr|r', expires_in: 3600 }) : undefined;
  const res = await callback(`state=${stateOf(url)}&spapi_oauth_code=sc&selling_partner_id=A1SELLER`);
  assert.equal(res.status, 200);
  assert.equal(new URLSearchParams(sent[0].body).get('code'), 'sc');
  const access = await json(call('/api/edots/connectors/amazon/access', 'POST'));
  assert.deepEqual([access.url, access.header, access.token, access.config.selling_partner_id, access.config.marketplace],
    ['https://sellingpartnerapi-eu.amazon.com', 'x-amz-access-token', 'Atza|a', 'A1SELLER', 'A21TJRUUN4KGV']);
  assert.equal((await connector('amazon')).account, 'A1SELLER');
  extra = {};
});

test('MCP: discovery from the 401, dynamic registration, PKCE and resource; open servers and servers without OAuth', async () => {
  await call('/api/edots/connectors/tracker', 'PUT', { kind: 'custom', url: 'https://mcp.tracker.example/mcp', revision: 0 });
  answer = (to, init) => {
    if (to === 'https://mcp.tracker.example/mcp' && init.method === 'POST') {
      return new Response('', { status: 401, headers: { 'WWW-Authenticate':
        'Bearer realm="mcp", resource_metadata="https://mcp.tracker.example/.well-known/oauth-protected-resource/mcp"' } });
    }
    if (to === 'https://mcp.tracker.example/.well-known/oauth-protected-resource/mcp') {
      return Response.json({ resource: 'https://mcp.tracker.example/mcp', authorization_servers: ['https://auth.tracker.example/tenant'],
        scopes_supported: ['read', 'write'] });
    }
    if (to === 'https://auth.tracker.example/.well-known/oauth-authorization-server/tenant') {
      return Response.json({ issuer: 'https://auth.tracker.example/tenant', authorization_endpoint: 'https://auth.tracker.example/tenant/authorize',
        token_endpoint: 'https://auth.tracker.example/tenant/token', registration_endpoint: 'https://auth.tracker.example/tenant/register',
        code_challenge_methods_supported: ['S256'], token_endpoint_auth_methods_supported: ['none'] });
    }
    if (to === 'https://auth.tracker.example/tenant/register') return Response.json({ client_id: 'dyn-client' }, { status: 201 });
    if (to === 'https://auth.tracker.example/tenant/token') {
      return Response.json({ access_token: 'mcp-access', refresh_token: 'mcp-refresh', expires_in: 600, token_type: 'Bearer' });
    }
    return undefined;
  };
  const { url } = await json(call('/api/edots/connectors/tracker/oauth', 'POST', {}));
  const u = new URL(url);
  assert.equal(u.origin + u.pathname, 'https://auth.tracker.example/tenant/authorize');
  assert.deepEqual([u.searchParams.get('client_id'), u.searchParams.get('resource'), u.searchParams.get('scope'),
    u.searchParams.get('code_challenge_method')], ['dyn-client', 'https://mcp.tracker.example/mcp', 'read write', 'S256']);
  const registration = JSON.parse(sent.find((s) => s.url.endsWith('/register'))!.body);
  assert.deepEqual([registration.client_name, registration.redirect_uris, registration.token_endpoint_auth_method, registration.grant_types],
    ['eDots', ['https://worker.test/oauth/callback'], 'none', ['authorization_code', 'refresh_token']]);
  sent = [];
  const page = await callback(`state=${stateOf(url)}&code=mcp-code`);
  assert.equal(page.status, 200);
  assert.match(await page.text(), /Connected: MCP server \(mcp\.tracker\.example\)/);
  const exchange = new URLSearchParams(sent[0].body);
  assert.deepEqual([exchange.get('client_id'), exchange.get('resource'), exchange.get('client_secret')],
    ['dyn-client', 'https://mcp.tracker.example/mcp', null]);
  assert.equal(await pkceChallenge(exchange.get('code_verifier')!), u.searchParams.get('code_challenge'));
  assert.equal((await json(call('/api/edots/connectors/tracker/access', 'POST'))).token, 'mcp-access');

  // a server that answers without a token needs no sign-in
  await call('/api/edots/connectors/open_one', 'PUT', { kind: 'custom', url: 'https://open.example/mcp', revision: 0 });
  answer = (to) => to === 'https://open.example/mcp' ? Response.json({ jsonrpc: '2.0', id: 1, result: {} }) : undefined;
  assert.deepEqual(await json(call('/api/edots/connectors/open_one/oauth', 'POST', {})), { connected: true });
  assert.deepEqual([(await connector('open_one')).status, (await connector('open_one')).auth], ['connected', 'none']);

  // a 401 with no OAuth metadata anywhere: paste a token
  await call('/api/edots/connectors/keyed', 'PUT', { kind: 'custom', url: 'https://keyed.example/mcp', revision: 0 });
  answer = (to) => to === 'https://keyed.example/mcp' ? new Response('', { status: 401 }) : new Response('', { status: 404 });
  const fallback = await json(call('/api/edots/connectors/keyed/oauth', 'POST', {}));
  assert.equal(fallback.fallback, 'token');
  assert.match(fallback.error, /paste a token/);

  // GitHub publishes no registration: without the owner's OAuth app it falls back, with it GitHub's endpoints are used
  await call('/api/edots/connectors/github', 'PUT', { kind: 'github', revision: 0 });
  answer = () => { throw new TypeError('offline'); };
  const noApp = await json(call('/api/edots/connectors/github/oauth', 'POST', {}));
  assert.equal(noApp.fallback, 'token');
  assert.match(noApp.error, /GITHUB_OAUTH_CLIENT_ID/);
  extra = { GITHUB_OAUTH_CLIENT_ID: 'ghid', GITHUB_OAUTH_CLIENT_SECRET: 'ghsecret' };
  const gh = new URL((await json(call('/api/edots/connectors/github/oauth', 'POST', {}))).url);
  assert.equal(gh.origin + gh.pathname, 'https://github.com/login/oauth/authorize');
  assert.equal(gh.searchParams.get('client_id'), 'ghid');
  answer = (to) => {
    if (to === 'https://github.com/login/oauth/access_token') return Response.json({ access_token: 'gho_x', token_type: 'bearer', scope: '' });
    if (to === 'https://api.github.com/user') return Response.json({ login: 'bindalbhikan' });
    return undefined;
  };
  sent = [];
  const done = await callback(`state=${gh.searchParams.get('state')}&code=ghcode`);
  assert.match(await done.text(), /Connected: GitHub \(bindalbhikan\)/);
  assert.equal(new URLSearchParams(sent[0].body).get('client_secret'), 'ghsecret');
  assert.equal(sent[0].headers.accept, 'application/json');
  const access = await json(call('/api/edots/connectors/github/access', 'POST'));
  assert.deepEqual([access.token, access.expires, access.url], ['gho_x', 0, 'https://api.githubcopilot.com/mcp/']);
  extra = {};
});

test('the pure helpers: WWW-Authenticate, metadata URLs, PKCE, Shopify HMAC, store names, safe URLs, portal names', async () => {
  assert.deepEqual(parseWwwAuthenticate('Bearer error="invalid_token", resource_metadata="https://x.example/.well-known/oauth-protected-resource", scope=read'),
    { error: 'invalid_token', resource_metadata: 'https://x.example/.well-known/oauth-protected-resource', scope: 'read' });
  assert.deepEqual(parseWwwAuthenticate(null), {});
  assert.deepEqual(protectedResourceUrls('https://api.githubcopilot.com/mcp/'), ['https://api.githubcopilot.com/.well-known/oauth-protected-resource/mcp/',
    'https://api.githubcopilot.com/.well-known/oauth-protected-resource/mcp', 'https://api.githubcopilot.com/.well-known/oauth-protected-resource']);
  assert.deepEqual(protectedResourceUrls('https://x.example'), ['https://x.example/.well-known/oauth-protected-resource']);
  assert.deepEqual(authServerMetadataUrls('https://auth.example'), ['https://auth.example/.well-known/oauth-authorization-server',
    'https://auth.example/.well-known/openid-configuration']);
  assert.deepEqual(authServerMetadataUrls('https://auth.example/t1/'), ['https://auth.example/.well-known/oauth-authorization-server/t1',
    'https://auth.example/.well-known/openid-configuration/t1', 'https://auth.example/t1/.well-known/openid-configuration']);
  assert.equal(canonicalResource('HTTPS://MCP.Example.com/#frag'), 'https://mcp.example.com');
  // RFC 7636 appendix B
  assert.equal(await pkceChallenge('dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk'), 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM');
  // Shopify's documented example (hush)
  const params = new URLSearchParams('code=0907a61c0c8d55e99db179b68161bc00&hmac=700e2dadb827fcc8609e9d5ce208b2e9cdaab9df07390d2cbca10d7c328fc4bf' +
    '&shop=some-shop.myshopify.com&state=0.6784241404160823&timestamp=1337178173');
  assert.equal(await shopifyHmacValid(params, 'hush'), true);
  assert.equal(await shopifyHmacValid(params, 'other'), false);
  params.set('shop', 'evil.myshopify.com');
  assert.equal(await shopifyHmacValid(params, 'hush'), false);
  assert.equal(normalizeShop(' MyStore '), 'mystore.myshopify.com');
  assert.equal(normalizeShop('mystore.myshopify.com/admin'), 'mystore.myshopify.com');
  assert.equal(normalizeShop('my store'), null);
  assert.equal(safeHttpsUrl('https://192.168.1.4/mcp'), null);
  assert.equal(safeHttpsUrl('https://172.20.0.1/'), null);
  assert.equal(safeHttpsUrl('https://mcp.example.com/a#b')!.href, 'https://mcp.example.com/a');
  assert.deepEqual(portalIds('Myntra MAIN'), ['myntra']);
  assert.deepEqual(portalIds('myntra  exim'), ['myntra_exim']);
  assert.deepEqual(portalIds('Myntra'), ['myntra', 'myntra_dbcc', 'myntra_fmcc', 'myntra_exim']);
  assert.deepEqual(portalIds('Myntra Ads'), []);
  assert.deepEqual(portalIds('AJIO SRM'), []);
});

test('the Telegram worker routes the connector API and the GET callback before its POST-only webhook', async () => {
  const telegramWorker = (await import('../../../worker/src/worker.js' as string)).default;
  const e = { AGENT_DB: db, DASHBOARD_TOKEN: 'edots-token', CONNECTORS_SECRET: SECRET };
  const ctx = { waitUntil: () => {} };
  const listed = await telegramWorker.fetch(new Request('https://worker.test/api/edots/connectors',
    { headers: { Authorization: 'Bearer edots-token' } }), e, ctx) as Response;
  assert.equal(listed.status, 200);
  assert.ok(Array.isArray(((await listed.json()) as any).catalog));
  const page = await telegramWorker.fetch(new Request('https://worker.test/oauth/callback?state=nobody'), e, ctx) as Response;
  assert.equal(page.status, 400);
  assert.match(await page.text(), /Sign-in not completed/);
  // the eDots task routes still answer as before
  assert.equal((await telegramWorker.fetch(new Request('https://worker.test/api/edots/tasks',
    { headers: { Authorization: 'Bearer edots-token' } }), e, ctx) as Response).status, 200);
});
