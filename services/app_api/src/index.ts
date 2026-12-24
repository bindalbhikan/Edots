import { createAuth, type Env } from './auth';
import { releases } from './releases';
import { attachment } from './disposition';
import { clientIp, deviceOf, hasBearer, newToken, sameSecret, sha256Hex, withinLimit } from '../../../worker/guard.js';
import { openKey, sealKey } from './keys';
import { edotsRoute } from './edots';
import { connectorsRoute } from './connectors';
import { HttpError, identity, PERMISSIONS, requireGrant, requireNotSelf, requirePermission, rolePermissions, type Identity, type Permission } from './access';

const json = (value: unknown, status = 200) => Response.json(value, { status });
const publicAuthPaths = new Set(['/sign-up/email', '/sign-in/email', '/sign-in/username', '/sign-out', '/get-session',
  '/change-password']);
async function body(request: Request, limit = 16384): Promise<Record<string, unknown>> {
  if (!request.headers.get('content-type')?.includes('application/json')) throw new HttpError(415, 'Use JSON.');
  const reader = request.body?.getReader();
  if (!reader) throw new HttpError(400, 'A request body is required.');
  const chunks: Uint8Array[] = [];
  let size = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.length;
    if (size > limit) { await reader.cancel(); throw new HttpError(413, 'Request too large.'); }
    chunks.push(value);
  }
  try {
    const bytes = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.length; }
    const value: unknown = JSON.parse(new TextDecoder().decode(bytes));
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error();
    return value as Record<string, unknown>;
  } catch { throw new HttpError(400, 'Enter valid JSON.'); }
}
function revision(value: unknown) {
  if (!Number.isSafeInteger(value) || Number(value) < 1) throw new HttpError(400, 'A current revision is required.');
  return Number(value);
}
function cleanName(value: unknown) {
  if (typeof value !== 'string' || value.trim().length < 2 || value.trim().length > 80) {
    throw new HttpError(400, 'Use a name between 2 and 80 characters.');
  }
  return value.trim();
}
const PROVIDERS = ['anthropic', 'openai', 'google', 'nvidia', 'groq', 'openrouter', 'cloudflare'] as const;
const TIERS = ['smart', 'fast'] as const;
const KINDS = ['preference', 'fact', 'known_issue', 'decision', 'incident'] as const;
const EMAIL = /^[^\s@]{1,64}@[^\s@]{1,190}\.[^\s@]{2,63}$/;
const USERNAME = /^[A-Za-z0-9_.]{3,30}$/;
// An account made without an email gets this internal address: .invalid is reserved and never mailed
const internalEmail = (username: string) => `${username.toLowerCase()}@users.edots.invalid`;
function cleanUsername(value: unknown) {
  if (typeof value !== 'string' || !USERNAME.test(value.trim())) {
    throw new HttpError(400, 'Use a username of 3 to 30 letters, digits, dots or underscores.');
  }
  return value.trim();
}

// An administrator creates an account: the user signs in with the password given here (and should
// change it); the account starts active with the chosen role. Public sign-up still starts pending.
async function roleOf(env: Env, id: unknown) {
  const row = typeof id === 'string'
    ? await env.DB.prepare('SELECT id,permissions FROM app_role WHERE id=?').bind(id).first<{ id: string; permissions: string }>() : null;
  return row ? { id: row.id, permissions: JSON.parse(row.permissions) as string[] } : null;
}
async function createUser(request: Request, env: Env, actor: Identity) {
  requirePermission(actor, 'users.manage');
  const input = await body(request);
  const name = cleanName(input.name);
  const user = cleanUsername(input.username);
  const typed = typeof input.email === 'string' ? input.email.trim().toLowerCase() : '';
  if (typed && !EMAIL.test(typed)) throw new HttpError(400, 'Enter a valid email address, or leave it empty.');
  const email = typed || internalEmail(user);
  if (typeof input.password !== 'string' || input.password.length < 8 || input.password.length > 128) {
    throw new HttpError(400, 'Use a password of 8 to 128 characters.');
  }
  const role = await roleOf(env, input.roleId);
  if (!role || role.id === 'pending') throw new HttpError(400, 'Choose an approved role.');
  requireGrant(actor, role);
  if (await env.DB.prepare('SELECT id FROM user WHERE email=? OR username=?').bind(email, user.toLowerCase()).first()) {
    throw new HttpError(409, 'An account with this username or email already exists.');
  }
  const created = await createAuth(env).api.signUpEmail({ body: { name, email, password: input.password, username: user } });
  const id = created.user.id;
  await env.DB.batch([
    env.DB.prepare(`UPDATE app_access SET status='active',role_id=?,revision=revision+1,updated_at=? WHERE user_id=?`)
      .bind(input.roleId, Date.now(), id),
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'user.create',?,?)`)
      .bind(crypto.randomUUID(), actor.id, id, JSON.stringify({ username: user, roleId: input.roleId })),
  ]);
  return json({ user: await identity(env, id) }, 201);
}

// The agent's model settings (agent_setting): what the Python agent reads through the worker.
async function agentSettings(env: Env) {
  const { results } = await env.DB.prepare('SELECT key,value,revision,updated_at AS updatedAt FROM agent_setting').all();
  const saved = Object.fromEntries(results.map((r) => [r.key, { value: JSON.parse(String(r.value)), revision: r.revision, updatedAt: r.updatedAt }]));
  return { model: saved.model?.value ?? 'auto', tier: saved.tier?.value ?? 'smart', order: saved.order?.value ?? [...PROVIDERS],
    revision: Math.max(0, ...results.map((r) => Number(r.revision))), providers: PROVIDERS, tiers: TIERS };
}
async function saveAgentSettings(request: Request, env: Env, actor: Identity) {
  requirePermission(actor, 'agent.manage');
  const input = await body(request);
  const model = typeof input.model === 'string' ? input.model.trim() : '';
  const [provider, ...rest] = model.split(':');
  if (model !== 'auto' && (!PROVIDERS.includes(provider as typeof PROVIDERS[number]) || !/^[\w.@/:-]{1,120}$/.test(rest.join(':')))) {
    throw new HttpError(400, 'Choose auto or provider:model.');
  }
  if (!TIERS.includes(input.tier as typeof TIERS[number])) throw new HttpError(400, 'Choose smart or fast.');
  const order = input.order;
  if (!Array.isArray(order) || !order.length || new Set(order).size !== order.length
      || !order.every((p) => PROVIDERS.includes(p as typeof PROVIDERS[number]))) {
    throw new HttpError(400, 'List each provider at most once.');
  }
  const expected = Number(input.revision);
  const current = (await agentSettings(env)).revision;
  if (!Number.isSafeInteger(expected) || expected !== current) throw new HttpError(409, 'Settings changed. Refresh before saving.');
  const now = Date.now();
  const put = (key: string, value: unknown) => env.DB.prepare(`INSERT INTO agent_setting(key,value,revision,updated_at,updated_by)
    VALUES(?,?,?,?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value,revision=excluded.revision,
    updated_at=excluded.updated_at,updated_by=excluded.updated_by`).bind(key, JSON.stringify(value), current + 1, now, actor.id);
  await env.DB.batch([put('model', model), put('tier', input.tier), put('order', order),
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'agent.settings','agent',?)`)
      .bind(crypto.randomUUID(), actor.id, JSON.stringify({ model, tier: input.tier, order }))]);
  return json({ settings: await agentSettings(env) });
}

// The agent's long-term notes (agent_note), newest first; a kind and words narrow them.
async function agentMemory(env: Env, url: URL) {
  const kind = url.searchParams.get('kind') || '';
  if (kind && !KINDS.includes(kind as typeof KINDS[number])) throw new HttpError(400, 'Unknown kind.');
  const search = (url.searchParams.get('search') || '').slice(0, 100).replace(/[\\%_]/g, '\\$&');
  const { results } = await env.DB.prepare(`SELECT id,kind,text,tags,source,uses,created,updated FROM agent_note
    WHERE (?='' OR kind=?) AND text LIKE ? ESCAPE '\\' ORDER BY updated DESC,id LIMIT 200`)
    .bind(kind, kind, `%${search}%`).all();
  const counts = await env.DB.prepare('SELECT kind,count(*) AS n FROM agent_note GROUP BY kind').all();
  return json({ notes: results.map((r) => ({ ...r, tags: JSON.parse(String(r.tags)) })),
    counts: Object.fromEntries(counts.results.map((r) => [r.kind, r.n])), kinds: KINDS });
}
async function forgetNote(env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'memory.manage');
  const results = await env.DB.batch([
    env.DB.prepare('DELETE FROM agent_note WHERE id=? RETURNING id').bind(id),
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) SELECT ?,?,'agent.forget',?,'{}' WHERE changes()=1`)
      .bind(crypto.randomUUID(), actor.id, id),
  ]);
  if (results[0].results.length !== 1) throw new HttpError(404, 'This note is already gone.');
  return json({ deleted: id });
}

// The phones in "SMS only" mode (sms_phone, written by the Telegram worker's POST /api/sms[/register]): newest
// first; the SMS of a phone not yet approved or blocked are refused by the worker.
async function smsPhones(env: Env) {
  const { results } = await env.DB.prepare(`SELECT id,name,first_seen AS firstSeen,last_seen AS lastSeen,sent,
    blocked,approved,app_version AS appVersion,revision,code,model FROM sms_phone ORDER BY last_seen DESC LIMIT 200`).all();
  return json({ phones: results.map((r) => ({ ...r, blocked: Boolean(r.blocked), approved: Boolean(r.approved) })) });
}
async function blockPhone(request: Request, env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'phone.manage');
  const input = await body(request);
  if (typeof input.blocked !== 'boolean') throw new HttpError(400, 'Say whether the phone is blocked.');
  const expected = revision(input.revision);
  const results = await env.DB.batch([
    // not blocked = allowed: a phone waiting for approval (migration 0013) is approved by the same tap
    env.DB.prepare(`UPDATE sms_phone SET blocked=?,approved=CASE WHEN ?=0 THEN 1 ELSE approved END,revision=revision+1
      WHERE id=? AND revision=? RETURNING id`).bind(input.blocked ? 1 : 0, input.blocked ? 1 : 0, id, expected),
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) SELECT ?,?,'phone.block',?,? WHERE changes()=1`)
      .bind(crypto.randomUUID(), actor.id, id, JSON.stringify({ blocked: input.blocked })),
  ]);
  if (results[0].results.length !== 1) throw new HttpError(409, 'This phone changed. Refresh before saving.');
  return smsPhones(env);
}

// A phone's entry goes for good. One still in use is refused from then on (401) and asks again, waiting to be allowed;
// to keep a phone out, block it.
async function removePhone(env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'phone.manage');
  const [, gone] = await env.DB.batch([
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail)
      SELECT ?,?,'phone.remove',id,json_object('name',name) FROM sms_phone WHERE id=?`).bind(crypto.randomUUID(), actor.id, id),
    env.DB.prepare('DELETE FROM sms_phone WHERE id=? RETURNING id').bind(id),
  ]);
  if (gone.results.length !== 1) throw new HttpError(404, 'This phone is already gone.');
  return smsPhones(env);
}

// Agent mode phones: a token per phone (only its SHA-256 kept), for the worker's /api/phone/next and /result.
async function phoneAgents(env: Env) {
  const { results } = await env.DB.prepare(`SELECT id,device,created_at AS createdAt,last_seen AS lastSeen,revoked,code
    FROM phone_agent ORDER BY created_at DESC LIMIT 50`).all();
  return json({ agents: results.map((r) => ({ ...r, revoked: Boolean(r.revoked) })) });
}
async function newPhoneAgent(request: Request, env: Env, actor: Identity) {
  requirePermission(actor, 'phone.manage');
  const input = await body(request);
  const device = typeof input.device === 'string' ? input.device.replace(/\s+/g, ' ').trim().slice(0, 80) : '';
  if (device.length < 2) throw new HttpError(400, 'Say which phone this is.');
  // the same phone again (its device id, worker/guard.js deviceOf) keeps its entry and gets a new token for it
  const token = newToken(), hash = await sha256Hex(token), phone = await deviceOf(input.device_id);
  const [made] = await env.DB.batch<{ id: string }>([
    env.DB.prepare(`INSERT INTO phone_agent(id,token_hash,device,created_by,created_at,device_hash,code) VALUES(?,?,?,?,?,?,?)
      ON CONFLICT(device_hash) WHERE device_hash IS NOT NULL DO UPDATE SET token_hash=excluded.token_hash,device=excluded.device,
        created_by=excluded.created_by,created_at=excluded.created_at,revoked=0 RETURNING id`)
      .bind(crypto.randomUUID(), hash, device, actor.id, Date.now(), phone.hash, phone.code),
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) SELECT ?,?,'phone.agent',id,? FROM phone_agent WHERE token_hash=?`)
      .bind(crypto.randomUUID(), actor.id, JSON.stringify({ device }), hash),
  ]);
  return json({ id: made.results[0].id, token, device }, 201);      // the token is shown once, to the phone that asked
}
// Off for good: the entry goes, so its token is refused, and switched-off entries do not pile up. The activity list keeps
// which phone it was. (An entry of before, only marked `revoked`, goes the same way.)
async function revokePhoneAgent(env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'phone.manage');
  const [, gone] = await env.DB.batch([
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail)
      SELECT ?,?,'phone.agent.revoke',id,json_object('device',device) FROM phone_agent WHERE id=?`).bind(crypto.randomUUID(), actor.id, id),
    env.DB.prepare('DELETE FROM phone_agent WHERE id=? RETURNING id').bind(id),
  ]);
  if (gone.results.length !== 1) throw new HttpError(404, 'This phone is already off.');
  return phoneAgents(env);
}

// First-time setup: while no active administrator exists, the person holding the setup code (its SHA-256 is
// the worker secret SETUP_CODE_HASH) makes the first one from the app's sign-in screen, choosing their own
// password. Once an administrator exists this answers 409, for good.
async function adminExists(env: Env) {
  return Boolean(await env.DB.prepare("SELECT 1 FROM app_access WHERE status='active' AND role_id='admin' LIMIT 1").first());
}
async function firstAdmin(request: Request, env: Env) {
  // the setup code is guessed at most 10 times an hour from one address
  if (!await withinLimit(env.DB, 'setup:' + clientIp(request), 10, 3600)) throw new HttpError(429, 'Too many tries. Wait an hour.');
  if (await adminExists(env)) throw new HttpError(409, 'eDots is already set up. Sign in instead.');
  const input = await body(request);
  const code = typeof input.code === 'string' ? input.code.trim() : '';
  const hash = await sha256Hex(code);
  if (!code || !await sameSecret(hash, env.SETUP_CODE_HASH)) throw new HttpError(403, 'The setup code is not right.');
  const name = cleanName(input.name);
  const user = cleanUsername(input.username);
  if (typeof input.password !== 'string' || input.password.length < 8 || input.password.length > 128) {
    throw new HttpError(400, 'Use a password of 8 to 128 characters.');
  }
  if (await env.DB.prepare('SELECT id FROM user WHERE username=?').bind(user.toLowerCase()).first()) {
    throw new HttpError(409, 'This username is taken.');
  }
  const created = await createAuth(env).api.signUpEmail({ body: { name, email: internalEmail(user), password: input.password, username: user } });
  // made administrator only if still no one is: two setups at once cannot both pass the check above
  const [promoted] = await env.DB.batch([
    env.DB.prepare(`UPDATE app_access SET status='active',role_id='admin',revision=revision+1,updated_at=? WHERE user_id=?
      AND NOT EXISTS(SELECT 1 FROM app_access WHERE status='active' AND role_id='admin') RETURNING user_id`)
      .bind(Date.now(), created.user.id),
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) SELECT ?,?,'setup.first_admin',?,? WHERE changes()=1`)
      .bind(crypto.randomUUID(), created.user.id, created.user.id, JSON.stringify({ username: user })),
  ]);
  if (!promoted.results.length) {
    await env.DB.prepare('DELETE FROM user WHERE id=?').bind(created.user.id).run();   // its access row, sessions go too
    throw new HttpError(409, 'eDots is already set up. Sign in instead.');
  }
  return json({ ok: true, username: user }, 201);
}

// The agent's model API keys (api_key): several per provider, tried in order; a key at its limit rests, a
// refused one is marked bad (the agent reports both). The app sees only the last four characters.
const KEY_PROVIDERS = ['anthropic', 'openai', 'google', 'nvidia', 'groq', 'openrouter'] as const;   // api_key's CHECK too
async function apiKeys(env: Env) {
  const { results } = await env.DB.prepare(`SELECT id,provider,label,last4,position,status,resting_until AS restingUntil,
    last_error AS lastError,last_used AS lastUsed,created_at AS createdAt FROM api_key ORDER BY provider,position,created_at`).all();
  return json({ keys: results, providers: KEY_PROVIDERS });
}
async function addApiKey(request: Request, env: Env, actor: Identity) {
  requirePermission(actor, 'agent.manage');
  if (!env.KEYS_SECRET || env.KEYS_SECRET.length < 32) throw new HttpError(503, 'Key storage is not configured.');
  const input = await body(request);
  const provider = String(input.provider || '');
  if (!KEY_PROVIDERS.includes(provider as typeof KEY_PROVIDERS[number])) throw new HttpError(400, 'Choose a provider.');
  const key = typeof input.key === 'string' ? input.key.trim() : '';
  if (key.length < 16 || key.length > 400 || /\s/.test(key)) throw new HttpError(400, 'Paste the whole API key (no spaces).');
  const label = typeof input.label === 'string' ? input.label.trim().slice(0, 40) : '';
  if (await env.DB.prepare('SELECT 1 FROM api_key WHERE provider=? AND last4=? AND label=?').bind(provider, key.slice(-4), label).first()) {
    throw new HttpError(409, 'This key looks added already.');
  }
  const { iv, ciphertext } = await sealKey(env.KEYS_SECRET, key);
  const models = await readModels(env, provider, key);   // the provider's models, read with the new key at once
  if (models && models.length) await saveModels(env, provider, models);
  const next = await env.DB.prepare('SELECT COALESCE(MAX(position),-1)+1 AS p FROM api_key WHERE provider=?').bind(provider).first<{ p: number }>();
  const id = crypto.randomUUID();
  await env.DB.batch([
    env.DB.prepare(`INSERT INTO api_key(id,provider,label,iv,ciphertext,last4,position,created_by,created_at)
      VALUES(?,?,?,?,?,?,?,?,?)`).bind(id, provider, label, iv, ciphertext, key.slice(-4), next?.p ?? 0, actor.id, Date.now()),
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'agent.key.add',?,?)`)
      .bind(crypto.randomUUID(), actor.id, id, JSON.stringify({ provider, label, last4: key.slice(-4) })),
  ]);
  return apiKeys(env);
}
async function changeApiKey(request: Request, env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'agent.manage');
  if (request.method === 'DELETE') {
    const r = await env.DB.batch([
      env.DB.prepare('DELETE FROM api_key WHERE id=? RETURNING id').bind(id),
      env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) SELECT ?,?,'agent.key.remove',?,'{}' WHERE changes()=1`)
        .bind(crypto.randomUUID(), actor.id, id),
    ]);
    if (r[0].results.length !== 1) throw new HttpError(404, 'This key is already gone.');
    return apiKeys(env);
  }
  const input = await body(request);
  if (input.move === 'up' || input.move === 'down') {
    const me = await env.DB.prepare('SELECT provider,position FROM api_key WHERE id=?').bind(id).first<{ provider: string; position: number }>();
    if (!me) throw new HttpError(404, 'This key is gone.');
    const other = await env.DB.prepare(input.move === 'up'
      ? 'SELECT id,position FROM api_key WHERE provider=? AND position<? ORDER BY position DESC LIMIT 1'
      : 'SELECT id,position FROM api_key WHERE provider=? AND position>? ORDER BY position LIMIT 1')
      .bind(me.provider, me.position).first<{ id: string; position: number }>();
    if (other) {
      await env.DB.batch([
        env.DB.prepare('UPDATE api_key SET position=? WHERE id=?').bind(other.position, id),
        env.DB.prepare('UPDATE api_key SET position=? WHERE id=?').bind(me.position, other.id),
      ]);
    }
  } else if (input.reset === true) {          // try a rested or refused key again now
    await env.DB.prepare(`UPDATE api_key SET status='ok',resting_until=0,last_error='' WHERE id=?`).bind(id).run();
  } else {
    throw new HttpError(400, 'Say what to change.');
  }
  return apiKeys(env);
}
// The models each provider offers, read with one of its keys (the provider's own GET /models): when a key is
// added, when the list is a day old, or on Refresh. The list is replaced, so a new model appears and a retired
// one goes. Only chat models are kept (embeddings, speech, images, moderation left out).
const MODEL_LIST: Record<string, string> = {
  anthropic: 'https://api.anthropic.com/v1/models?limit=1000',
  openai: 'https://api.openai.com/v1/models',
  google: 'https://generativelanguage.googleapis.com/v1beta/openai/models',
  nvidia: 'https://integrate.api.nvidia.com/v1/models',
  groq: 'https://api.groq.com/openai/v1/models',
  openrouter: 'https://openrouter.ai/api/v1/models',
};
const NOT_CHAT = /embed|tts|whisper|audio|image|dall-e|moderation|realtime|transcribe|search|rerank|guard/i;
// MODEL_LIST_ORIGIN (optional var) reads every list from <origin>/<provider> instead: the tests point it
// at an address that answers nothing, so they never reach a provider.
async function readModels(env: Env, provider: string, key: string): Promise<string[] | null> {
  const headers: Record<string, string> = provider === 'anthropic'
    ? { 'x-api-key': key, 'anthropic-version': '2023-06-01' } : { Authorization: `Bearer ${key}` };
  const url = env.MODEL_LIST_ORIGIN ? env.MODEL_LIST_ORIGIN.replace(/\/$/, '') + '/' + provider : MODEL_LIST[provider];
  try {
    const r = await fetch(url, { headers, signal: AbortSignal.timeout(10000) });
    if (!r.ok) return null;
    const data = await r.json() as { data?: { id?: string }[] };
    const ids = (data.data || []).map((m) => String(m.id || '').replace(/^models\//, '')).filter((id) => id && !NOT_CHAT.test(id));
    return [...new Set(ids)].sort();
  } catch { return null; }
}
async function saveModels(env: Env, provider: string, ids: string[]) {
  await env.DB.prepare(`INSERT INTO agent_model(provider,ids,updated_at) VALUES(?,?,?)
    ON CONFLICT(provider) DO UPDATE SET ids=excluded.ids,updated_at=excluded.updated_at`)
    .bind(provider, JSON.stringify(ids.slice(0, 1000)), Date.now()).run();
}
// One usable key per provider (the first not refused), opened with KEYS_SECRET.
async function firstKeys(env: Env): Promise<Record<string, string>> {
  if (!env.KEYS_SECRET) return {};
  const { results } = await env.DB.prepare(`SELECT provider,iv,ciphertext FROM api_key WHERE status!='bad'
    ORDER BY provider,position,created_at`).all<{ provider: string; iv: string; ciphertext: string }>();
  const out: Record<string, string> = {};
  for (const r of results) {
    if (out[r.provider]) continue;
    try { out[r.provider] = await openKey(env.KEYS_SECRET, r.iv, r.ciphertext); } catch { /* sealed with another secret */ }
  }
  return out;
}
async function refreshModels(env: Env, onlyStale: boolean) {
  const keys = await firstKeys(env);
  const { results } = await env.DB.prepare('SELECT provider,updated_at FROM agent_model').all<{ provider: string; updated_at: number }>();
  const age = Object.fromEntries(results.map((r) => [r.provider, r.updated_at]));
  await Promise.all(Object.entries(keys).map(async ([provider, key]) => {
    if (onlyStale && Date.now() - (age[provider] || 0) < 24 * 3600 * 1000) return;
    const ids = await readModels(env, provider, key);
    if (ids && ids.length) await saveModels(env, provider, ids);
  }));
}
async function agentModels(env: Env) {
  await refreshModels(env, true);
  const { results } = await env.DB.prepare('SELECT provider,ids,updated_at AS updatedAt FROM agent_model').all();
  return json({ models: Object.fromEntries(results.map((r) => [r.provider, { ids: JSON.parse(String(r.ids)), updatedAt: r.updatedAt }])) });
}

// The workspace (workflows, runs, approvals, reports, connections) and its actions, from the Telegram worker
// (worker/agent.js /api/app/*), after the user's own permission is checked here.
// Through the OPS service binding: a Worker that fetches another Worker of the same account by its
// workers.dev URL gets Cloudflare's 404 (error 1042), never the worker. WORKER_URL is only the fallback.
// The worker's own answer (status and JSON), for a caller that reads a refusal itself (eDots' 409 with a revision).
async function workerRaw(env: Env, path: string, init: RequestInit = {}) {
  if ((!env.OPS && !env.WORKER_URL) || !env.WORKER_TOKEN) throw new HttpError(503, 'The operations service is not connected.');
  let r: Response;
  try {
    const url = `${env.WORKER_URL || 'https://operations.internal'}${path}`;
    const req: RequestInit = { ...init, signal: AbortSignal.timeout(60000),
      headers: { Authorization: `Bearer ${env.WORKER_TOKEN}`, 'Content-Type': 'application/json' } };
    r = env.OPS ? await env.OPS.fetch(url, req) : await fetch(url, req);
  } catch { throw new HttpError(502, 'The operations service did not answer. Try again.'); }
  const data = await r.json().catch(() => ({})) as Record<string, unknown>;
  return { status: r.status, ok: r.ok, data };
}
async function worker(env: Env, path: string, init: RequestInit = {}) {
  const { status, ok, data } = await workerRaw(env, path, init);
  if (!ok) throw new HttpError([400, 403, 404, 409, 413, 429].includes(status) ? status : 502, String(data.error || `The operations service said ${status}.`));
  return data;
}
async function workflowRun(request: Request, env: Env, actor: Identity) {
  requirePermission(actor, 'workflows.run');
  const input = await body(request);
  if (typeof input.action !== 'string' || !/^[a-z0-9]{2,40}$/.test(input.action)) throw new HttpError(400, 'Choose a working.');
  if (typeof input.preview !== 'boolean') throw new HttpError(400, 'Update the app and choose Preview or Start run explicitly.');
  const inputs = input.inputs && typeof input.inputs === 'object' && !Array.isArray(input.inputs) ? input.inputs : {};
  const out = await worker(env, '/api/app/run', { method: 'POST', body: JSON.stringify({ action: input.action, inputs, preview: input.preview === true, userId: actor.id, by: actor.name }) });
  await env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'workflow.run',?,?)`)
    .bind(crypto.randomUUID(), actor.id, input.action, JSON.stringify({ inputs })).run();
  return json(out);
}
async function appChat(request: Request, env: Env, actor: Identity) {
  requirePermission(actor, 'agent.chat');
  if (request.method === 'GET') {
    return json(await worker(env, '/api/app/chat/history', { method: 'POST', body: JSON.stringify({ userId: actor.id }) }));
  }
  if (request.method === 'DELETE') {          // stop the question being answered
    return json(await worker(env, '/api/app/chat/stop', { method: 'POST', body: JSON.stringify({ userId: actor.id }) }));
  }
  const input = await body(request);
  if (typeof input.text !== 'string' || !input.text.trim() || input.text.trim().length > 2000) {
    throw new HttpError(400, 'Enter a message of 1 to 2000 characters.');
  }
  return json(await worker(env, '/api/app/chat', { method: 'POST', body: JSON.stringify({ userId: actor.id, text: input.text.trim() }) }), 202);
}
// Files the agent attached to an app answer (migration 0012): the owner of the conversation only.
type ChatFile = { id: string; name: string; mime: string; data: string };
function fileResponse(file: ChatFile) {
  const bytes = Uint8Array.from(atob(file.data), (c) => c.charCodeAt(0));
  return new Response(bytes, { headers: { 'Content-Type': file.mime, 'Content-Length': String(bytes.length),
    'Content-Disposition': attachment(file.name),
    'Content-Security-Policy': "sandbox; default-src 'none'" } });
}
async function ownFile(env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'agent.chat');
  const file = await env.DB.prepare(`SELECT f.id,f.name,f.mime,f.data FROM app_chat_file f JOIN app_chat_job j ON j.id=f.job_id
    WHERE f.id=? AND j.user_id=?`).bind(id, actor.id).first<ChatFile>();
  if (!file) throw new HttpError(404, 'That file is no longer available.');
  return file;
}
async function sha256(text: string) {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, '0')).join('');
}
async function fileLink(request: Request, env: Env, actor: Identity, id: string) {
  const file = await ownFile(env, actor, id);
  const token = [...crypto.getRandomValues(new Uint8Array(32))].map((b) => b.toString(16).padStart(2, '0')).join('');
  await env.DB.prepare('DELETE FROM app_chat_file_ticket WHERE expires_at<?').bind(Date.now()).run();
  await env.DB.prepare('INSERT INTO app_chat_file_ticket(token_hash,file_id,expires_at) VALUES(?,?,?)')
    .bind(await sha256(token), file.id, Date.now() + 5 * 60000).run();
  return json({ url: `${new URL(request.url).origin}/api/agent/chat/download/${token}`, name: file.name });
}
async function fileDownload(env: Env, token: string) {
  const ticket = await env.DB.prepare('DELETE FROM app_chat_file_ticket WHERE token_hash=? AND expires_at>? RETURNING file_id AS fileId')
    .bind(await sha256(token), Date.now()).first<{ fileId: string }>();
  const file = ticket && await env.DB.prepare('SELECT id,name,mime,data FROM app_chat_file WHERE id=?').bind(ticket.fileId).first<ChatFile>();
  if (!file) throw new HttpError(404, 'This download link has expired. Open the file again in the app.');
  return fileResponse(file);
}
// One approval decided by a signed-in user: the worker checks the approval and the user's role again, starts the
// run on Approve and tells the Telegram chat; the decision is kept in the app's audit trail.
async function decideApproval(env: Env, actor: Identity, id: string, approve: boolean) {
  requirePermission(actor, 'approvals.decide');
  const out = await worker(env, '/api/app/decide', { method: 'POST', body: JSON.stringify({ id, approve, userId: actor.id, by: actor.name }) });
  await env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,'approval.decide',?,?)`)
    .bind(crypto.randomUUID(), actor.id, id, JSON.stringify({ approve })).run();
  return out;
}
async function approvalDecide(request: Request, env: Env, actor: Identity) {
  requirePermission(actor, 'approvals.decide');
  const input = await body(request);
  if (typeof input.id !== 'string' || !/^[0-9a-f-]{6,40}$/.test(input.id) || typeof input.approve !== 'boolean') {
    throw new HttpError(400, 'Choose an approval and a decision.');
  }
  return json(await decideApproval(env, actor, input.id, input.approve));
}

async function roles(env: Env) {
  const { results } = await env.DB.prepare('SELECT id,name,permissions,revision FROM app_role ORDER BY name').all();
  return results.map((row) => ({ ...row, permissions: JSON.parse(String(row.permissions)) }));
}
async function updateUser(request: Request, env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'users.manage');
  const input = await body(request);
  if (!['active', 'pending', 'disabled'].includes(String(input.status)) || typeof input.roleId !== 'string') {
    throw new HttpError(400, 'Select a valid status and role.');
  }
  const expected = revision(input.revision);
  const role = await roleOf(env, input.roleId);
  if (!role || (input.status === 'active' && input.roleId === 'pending')) throw new HttpError(400, 'Choose an approved role.');
  requireNotSelf(actor, { user: id });
  requireGrant(actor, role);
  const current = await env.DB.prepare('SELECT role_id FROM app_access WHERE user_id=?').bind(id).first<{ role_id: string }>();
  const held = current && await roleOf(env, current.role_id);
  if (held) requireGrant(actor, held);           // nor take them away from someone who has them
  const detail = JSON.stringify({ status: input.status, roleId: input.roleId });
  try {
    const result = await env.DB.batch([
      env.DB.prepare(`UPDATE app_access SET status=?,role_id=?,revision=revision+1,updated_at=?
        WHERE user_id=? AND revision=? RETURNING user_id`).bind(input.status, input.roleId, Date.now(), id, expected),
      env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail)
        SELECT ?,?,'user.access',?,? WHERE changes()=1`).bind(crypto.randomUUID(), actor.id, id, detail),
    ]);
    // RETURNING, not meta.changes: D1 counts the rows its triggers change too (the revoked sessions)
    if (result[0].results.length !== 1) throw new HttpError(409, 'Access changed. Refresh before saving.');
  } catch (error) {
    if (error instanceof Error && error.message.includes('last_admin')) {
      throw new HttpError(409, 'Keep at least one active administrator.');
    }
    throw error;
  }
  return json({ user: await identity(env, id) });
}
async function saveRole(request: Request, env: Env, actor: Identity, id: string) {
  requirePermission(actor, 'roles.manage');
  if (!/^[a-z][a-z0-9-]{1,39}$/.test(id) || ['admin', 'pending'].includes(id)) {
    throw new HttpError(400, 'This role cannot be changed.');
  }
  requireNotSelf(actor, { role: id });
  const input = await body(request);
  const name = cleanName(input.name);
  const permissions = rolePermissions(input.permissions);
  requireGrant(actor, { id, permissions });
  const before = await roleOf(env, id);
  if (before) requireGrant(actor, before);
  const expected = input.revision === null ? null : revision(input.revision);
  const detail = JSON.stringify({ name, permissions });
  const sql = expected === null
    ? env.DB.prepare('INSERT OR IGNORE INTO app_role(id,name,permissions) VALUES(?,?,?) RETURNING id').bind(id, name, JSON.stringify(permissions))
    : env.DB.prepare(`UPDATE app_role SET name=?,permissions=?,revision=revision+1,updated_at=? WHERE id=? AND revision=? RETURNING id`)
      .bind(name, JSON.stringify(permissions), Date.now(), id, expected);
  const results = await env.DB.batch([sql,
    env.DB.prepare(`INSERT INTO app_audit(id,actor_id,action,target_id,detail)
      SELECT ?,?,'role.save',?,? WHERE changes()=1`).bind(crypto.randomUUID(), actor.id, id, detail),
  ]);
  if (results[0].results.length !== 1) throw new HttpError(409, 'Role changed. Refresh before saving.');
  return json({ roles: await roles(env) });
}


async function internalControl(request: Request, env: Env) {
  if (!await hasBearer(request, env.WORKER_TOKEN)) throw new HttpError(403, 'Forbidden.');
  const input = await body(request);
  const who = input.actor as {source?: string; id?: string};
  let userId = who?.source === 'app' ? who.id : undefined;
  if (who?.source === 'telegram') {
    const owner = await env.DB.prepare("SELECT user_id FROM app_access WHERE role_id='admin' AND status='active' ORDER BY user_id LIMIT 1").first<{user_id:string}>();
    userId = owner?.user_id;
  }
  if (!userId) throw new HttpError(403, 'A verified account is required.');
  const actor = await identity(env, userId);
  const args = (input.args || {}) as Record<string,unknown>;
  const operation = String(input.operation || '');
  const changed = new Request('https://app.internal/control', {method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(args)});
  const id = typeof args.id === 'string' ? args.id : '';
  if (operation === 'model.get') { requirePermission(actor,'agent.tools.read'); return json({settings:await agentSettings(env)}); }
  if (operation === 'model.set') return saveAgentSettings(changed,env,actor);
  if (operation === 'models.list') { requirePermission(actor,'agent.tools.read'); return agentModels(env); }
  if (operation === 'models.refresh') { requirePermission(actor,'agent.manage'); await refreshModels(env,false); return agentModels(env); }
  if (operation === 'keys.list') { requirePermission(actor,'agent.tools.read'); return apiKeys(env); }
  if (operation === 'keys.change') return changeApiKey(changed,env,actor,id);
  if (operation === 'keys.remove') return changeApiKey(new Request('https://app.internal/control',{method:'DELETE'}),env,actor,id);
  if (operation === 'memory.list') {
    requirePermission(actor,'agent.tools.read');
    const url = new URL('https://app.internal/api/agent/memory');
    if (typeof args.kind === 'string') url.searchParams.set('kind',args.kind);
    if (typeof args.search === 'string') url.searchParams.set('search',args.search);
    return agentMemory(env,url);
  }
  if (operation === 'memory.remove') return forgetNote(env,actor,id);
  if (operation === 'phones.list') { requirePermission(actor,'phone.manage'); return smsPhones(env); }
  if (operation === 'phones.block') return blockPhone(changed,env,actor,id);
  if (operation === 'phoneAgents.list') { requirePermission(actor,'phone.manage'); return phoneAgents(env); }
  if (operation === 'phoneAgents.revoke') return revokePhoneAgent(env,actor,id);
  throw new HttpError(400,'Unknown account control.');
}
async function agentControl(request: Request, env: Env, actor: Identity) {
  requirePermission(actor,'app.access');
  const input = request.method === 'GET' ? {operation:'catalog'} : await body(request);
  // The session supplies identity; client-supplied actor/user/permissions are ignored.
  return json(await worker(env,'/api/control',{method:'POST',body:JSON.stringify({
    actor:{source:'app',userId:actor.id}, operation:input.operation, args:input.args || {},
    preview:input.preview === true, confirmed:input.confirmed === true,
  })}));
}

async function route(request: Request, env: Env) {
  const url = new URL(request.url);
  const path = url.pathname;
  if (path === '/health' && request.method === 'GET') {
    await env.DB.prepare('SELECT id FROM app_role WHERE id=?').bind('admin').first();
    return json({ ok: true, service: 'ultron-app-api' });
  }
  if (path === '/api/setup' && request.method === 'GET') return json({ needed: !(await adminExists(env)) });
  if (path === '/api/setup' && request.method === 'POST') return firstAdmin(request, env);
  if (path === '/api/internal/control' && request.method === 'POST') return internalControl(request,env);
  const release = await releases(request, env);
  if (release) return release;
  const download = path.match(/^\/api\/agent\/chat\/download\/([0-9a-f]{64})$/);
  if (download && request.method === 'GET') return fileDownload(env, download[1]);
  const auth = createAuth(env);
  if (path.startsWith('/api/auth/')) {
    const authPath = path.slice('/api/auth'.length);
    if (!publicAuthPaths.has(authPath)) throw new HttpError(404, 'Route unavailable.');
    if (request.method === 'POST') {
      const input = await body(request);
      if (authPath === '/sign-up/email') {
        input.name = cleanName(input.name);
        // Public registration may never set access, roles, verification or session policy.
        for (const key of Object.keys(input)) if (!['name','email','password','username'].includes(key)) delete input[key];
        input.username = cleanUsername(input.username);
        if (!input.email) input.email = internalEmail(String(input.username));
      }
      request = new Request(request.url, { method: 'POST', headers: request.headers, body: JSON.stringify(input) });
    }
    return auth.handler(request);
  }
  const session = await auth.api.getSession({ headers: request.headers });
  if (!session) throw new HttpError(401, 'Sign in to continue.');
  const user = await identity(env, session.user.id);
  if (path === '/api/me' && request.method === 'GET') return json({ user });
  if (['/api/agent/control','/api/agent/tools','/api/agent/execute'].includes(path) && ['GET','POST'].includes(request.method)) return agentControl(request,env,user);
  if (path === '/api/admin/users' && request.method === 'GET') {
    requirePermission(user, 'users.manage');
    const page = Number(url.searchParams.get('page') || '0');
    const search = (url.searchParams.get('search') || '').slice(0, 100).replace(/[\\%_]/g, '\\$&');
    if (!Number.isSafeInteger(page) || page < 0 || page > 100000) throw new HttpError(400, 'Invalid page.');
    const { results } = await env.DB.prepare(`SELECT u.id,u.name,COALESCE(u.display_username,u.username,'') AS username,
      u.email,u.email_verified AS emailVerified,
      a.status,a.role_id AS roleId,a.revision,r.name AS roleName FROM user u JOIN app_access a ON a.user_id=u.id
      JOIN app_role r ON r.id=a.role_id WHERE u.name LIKE ? ESCAPE '\\' OR u.email LIKE ? ESCAPE '\\' OR u.username LIKE ? ESCAPE '\\'
      ORDER BY u.created_at DESC,u.id LIMIT 51 OFFSET ?`).bind(`%${search}%`, `%${search}%`, `%${search}%`, page * 50).all();
    return json({ users: results.slice(0, 50), hasMore: results.length > 50, page });
  }
  if (path === '/api/admin/roles' && request.method === 'GET') {
    requirePermission(user, 'roles.manage');
    return json({ roles: await roles(env), permissions: PERMISSIONS });
  }
  if (path === '/api/admin/users' && request.method === 'POST') return createUser(request, env, user);
  if (path === '/api/agent/settings' && request.method === 'GET') {
    requirePermission(user, 'agent.tools.read');
    return json({ settings: await agentSettings(env) });
  }
  if (path === '/api/agent/settings' && request.method === 'PUT') return saveAgentSettings(request, env, user);
  if (path === '/api/agent/memory' && request.method === 'GET') {
    requirePermission(user, 'agent.tools.read');
    return agentMemory(env, url);
  }
  if (path === '/api/admin/phones' && request.method === 'GET') {
    requirePermission(user, 'phone.manage');
    return smsPhones(env);
  }
  const phoneMatch = path.match(/^\/api\/admin\/phones\/([0-9a-f-]{36})$/);
  if (phoneMatch && request.method === 'PATCH') return blockPhone(request, env, user, phoneMatch[1]);
  if (phoneMatch && request.method === 'DELETE') return removePhone(env, user, phoneMatch[1]);
  if (path === '/api/admin/phone-agents' && request.method === 'GET') {
    requirePermission(user, 'phone.manage');
    return phoneAgents(env);
  }
  if (path === '/api/admin/phone-agents' && request.method === 'POST') return newPhoneAgent(request, env, user);
  const agentMatch = path.match(/^\/api\/admin\/phone-agents\/([0-9a-f-]{36})$/);
  if (agentMatch && request.method === 'DELETE') return revokePhoneAgent(env, user, agentMatch[1]);
  if (path === '/api/agent/keys' && request.method === 'GET') {
    requirePermission(user, 'agent.tools.read');
    return apiKeys(env);
  }
  if (path === '/api/agent/keys' && request.method === 'POST') return addApiKey(request, env, user);
  const keyMatch = path.match(/^\/api\/agent\/keys\/([0-9a-f-]{36})$/);
  if (keyMatch && (request.method === 'DELETE' || request.method === 'PATCH')) return changeApiKey(request, env, user, keyMatch[1]);
  if (path === '/api/agent/models' && request.method === 'GET') {
    requirePermission(user, 'agent.tools.read');
    return agentModels(env);
  }
  if (path === '/api/agent/models/refresh' && request.method === 'POST') {
    requirePermission(user, 'agent.manage');
    await refreshModels(env, false);
    return agentModels(env);
  }
  if (path === '/api/workspace' && request.method === 'GET') {
    requirePermission(user, 'app.access');
    const data = await worker(env, '/api/app/workspace');
    const allowed = (p: Permission) => user.permissions.includes(p);
    return json({ at: data.at, today: data.today, since: data.since, ...(data.partial ? { partial: true } : {}),
      workflows: allowed('workflows.read') ? data.workflows : [],
      runs: allowed('workflows.read') || allowed('analytics.read') ? data.runs : [],
      approvals: allowed('approvals.read') ? data.approvals : [],
      reports: allowed('reports.read') ? data.reports : [],
      connections: allowed('connections.read') ? data.connections : [],
      schedule: allowed('schedule.read') ? data.schedule : [],
      ...(allowed('workflows.read') ? { github: data.github } : {}),
    });
  }
  if (path === '/api/workflows/run' && request.method === 'POST') return workflowRun(request, env, user);
  if (path === '/api/agent/chat' && ['GET', 'POST', 'DELETE'].includes(request.method)) return appChat(request, env, user);
  const fileMatch = path.match(/^\/api\/agent\/chat\/files\/([0-9a-f-]{36})(\/link)?$/);
  if (fileMatch && request.method === 'GET' && !fileMatch[2]) return fileResponse(await ownFile(env, user, fileMatch[1]));
  if (fileMatch && request.method === 'POST' && fileMatch[2]) return fileLink(request, env, user, fileMatch[1]);
  if (path === '/api/approvals/decide' && request.method === 'POST') return approvalDecide(request, env, user);
  if (path === '/api/edots/connectors' || path.startsWith('/api/edots/connectors/')) {
    return connectorsRoute(request, env, user, url, { workerRaw, body });
  }
  if (path === '/api/edots' || path.startsWith('/api/edots/')) {
    return edotsRoute(request, env, user, url, { worker, workerRaw, body, decide: decideApproval });
  }
  const noteMatch = path.match(/^\/api\/agent\/memory\/([a-f0-9]{6,16})$/);
  if (noteMatch && request.method === 'DELETE') return forgetNote(env, user, noteMatch[1]);
  const userMatch = path.match(/^\/api\/admin\/users\/([A-Za-z0-9_-]{1,128})$/);
  if (userMatch && request.method === 'PATCH') return updateUser(request, env, user, userMatch[1]);
  const roleMatch = path.match(/^\/api\/admin\/roles\/([a-z0-9-]+)$/);
  if (roleMatch && request.method === 'PUT') return saveRole(request, env, user, roleMatch[1]);
  if (path === '/api/admin/audit' && request.method === 'GET') {
    requirePermission(user, 'users.manage');
    // What was done here, and through the shared controls (runs, schedule, rules, code changes) from the page, the app, a
    // chat or Telegram. The scheduler's own starts are no one's doing; a Telegram chat's number stays on the server.
    const { results } = await env.DB.prepare(`SELECT * FROM (SELECT id,actor_id AS actorId,action,target_id AS targetId,detail,created_at AS createdAt
        FROM app_audit WHERE action<>'workflow.run' ORDER BY created_at DESC,rowid DESC LIMIT 100)
      UNION ALL SELECT * FROM (SELECT id,CASE WHEN actor LIKE 'telegram:%' THEN 'telegram' ELSE actor END,operation,target,json_object('status',status),created_at
        FROM agent_control_event WHERE actor<>'scheduler' AND substr(operation,1,instr(operation,'.')) IN ('workflow.','schedule.','rules.','change.','github.')
        ORDER BY created_at DESC LIMIT 100)
      ORDER BY createdAt DESC LIMIT 100`).all();
    return json({ events: results.map((row) => ({ ...row, detail: JSON.parse(String(row.detail)) })) });
  }
  // Explicit fail-closed gates for future operational adapters. No generic proxy or shared token reaches clients.
  const operational: Record<string, Permission> = {
    '/api/reports': 'reports.read', '/api/workflows': 'workflows.read',
    '/api/approvals': 'approvals.read', 
    '/api/analytics': 'analytics.read', '/api/connections': 'connections.read', '/api/phone': 'phone.manage',
    '/api/schedule': 'schedule.read', '/api/agent/chat': 'agent.chat', '/api/agent/tools': 'agent.tools.read',
    '/api/agent/execute': 'agent.tools.execute',
  };
  if (operational[path]) {
    requirePermission(user, operational[path]);
    throw new HttpError(503, 'This operational service is not connected yet. Your access is enforced; no action was started.');
  }
  throw new HttpError(404, 'Route unavailable.');
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const origin = request.headers.get('origin');
    const allowed = env.APP_ORIGIN.split(',').map((value) => value.trim());
    let response: Response;
    try {
      if (origin && !allowed.includes(origin)) throw new HttpError(403, 'Origin is not allowed.');
      if (!env.AUTH_SECRET || env.AUTH_SECRET.length < 32) throw new HttpError(503, 'Authentication is not configured.');
      response = request.method === 'OPTIONS' ? new Response(null, { status: 204 }) : await route(request, env);
    } catch (error) {
      response = error instanceof HttpError ? json({ ...error.extra, error: error.message }, error.status)
        : json({ error: 'The request could not finish. Try again.' }, 500);
    }
    const headers = new Headers(response.headers);
    headers.set('Cache-Control', 'no-store');
    headers.set('X-Content-Type-Options', 'nosniff');
    headers.set('Referrer-Policy', 'no-referrer');
    headers.set('Vary', 'Origin');
    if (origin && allowed.includes(origin)) {
      headers.set('Access-Control-Allow-Origin', origin);
      headers.set('Access-Control-Allow-Methods', 'GET, POST, PATCH, PUT, DELETE, OPTIONS');
      headers.set('Access-Control-Allow-Headers', 'Content-Type, Authorization');
      headers.set('Access-Control-Expose-Headers', 'set-auth-token');
    }
    return new Response(response.body, { status: response.status, headers });
  },
};
