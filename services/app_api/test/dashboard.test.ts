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

test('the page never puts a pushed value into its HTML unescaped', async () => {
  const vm = await import('node:vm');
  const page = readFileSync('../../dashboard/src/page.html', 'utf8');
  const script = page.slice(page.indexOf('<script>') + 8, page.lastIndexOf('</script>'));
  const P = '<img src=x onerror=alert(1)>';
  const written: string[] = [];
  let tab = 'sale';
  const element = (): any => new Proxy({ dataset: { tab }, style: {}, hidden: false, clientWidth: 600, value: '' }, {
    get(t: any, k) {
      if (k in t) return t[k];
      if (k === 'querySelector') return () => element();
      if (k === 'querySelectorAll') return () => [];
      return () => element();
    },
    set(t: any, k, v) { if (k === 'innerHTML') written.push(String(v)); t[k] = v; return true; },
  });
  const documentElement = element();
  const context: any = {
    document: { documentElement, querySelector: (s: string) => { const e = element(); e.dataset.tab = tab; return e; },
      querySelectorAll: () => [], createElement: () => element(), getElementById: () => element() },
    localStorage: { getItem: () => null, setItem: () => {} }, matchMedia: () => ({ matches: false }),
    getComputedStyle: () => ({ getPropertyValue: () => '#000' }), addEventListener: () => {}, setInterval: () => {},
    setTimeout: () => {}, clearTimeout: () => {}, innerWidth: 800, Intl, Math, Date, JSON, Object, String, Number, Array, Set, Map,
    fetch: async () => ({ ok: true, json: async () => ({}) }), navigator: {},
  };
  vm.createContext(context);
  vm.runInContext(script, context);
  const day = '2026-12-10';
  const data = {
    vms: { day, days: [{ date: day, codes: { [P]: [2, 1] } }], codes: [P], no_vms: [{ awb: 'A1', code: P, date: day }], label_errors: P },
    vms_erp: { codes: [P], total: { [P]: [1, 0] }, from: day, to: day, days: [], missing: [{ awb: 'A2', code: P, packed_by: 'x', date: day, skus: 's' }] },
    ajio_tat: { days: [], couriers: [], pickup_pending: [], lookup_errors: P },
    ajio_spf: { date: day, open: 1, open_with_ticket: 0, open_by_age: [{ age: P, count: 1, value: 1 }], returns: 1, received: 0, raised: [], replies: [], pickup: {} },
    myntra_spf: { day, accounts: { [P]: { rows: 1, final: { Open: 1 }, received_by: {}, claims: {}, open_age: { [P]: { count: 1, value: 1 } }, months: [] } } },
    returns_year: { year: P, portals: [{ portal: 'ALL PORTAL', sold: 1, returned: 0, rate: 0 }], details: {} },
    myntra_ads: { date: day, accounts: [{ name: 'a', yesterday: { SPEND: 1, UNITS: P }, week: { SPEND: 1 }, month: { SPEND: 1 } }],
      styles: { total: P, pause: P, low_roi: P, boost: P } },
  };
  context.__data = data;
  for (tab of ['vms', 'tat', 'spf', 'mspf', 'ret', 'ads']) {
    written.length = 0;
    vm.runInContext('DATA = __data; render();', context);
    assert.ok(written.length, tab);
    for (const html of written) assert.ok(!html.includes('<img'), `${tab}: ${html.slice(Math.max(0, html.indexOf('<img') - 80), html.indexOf('<img') + 40)}`);
  }
});
