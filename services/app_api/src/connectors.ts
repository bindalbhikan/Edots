// The eDots app's eDots connector routes (docs/edots/connectors.md "App API"): the signed-in user's permission is
// checked here, then the call goes to the Telegram worker's /api/edots/connectors* routes (worker/connectors.js)
// through the OPS service binding, and the worker's status and JSON come back. The agent-only routes (/access,
// /tools, /calls*, portal-status) are refused, and no token or encrypted secret is ever sent back to the app.
// The portal logins (docs/apps/portal-logins.md) come with the list and are made new through /check and /session.
import type { Env } from './auth';
import { HttpError, type Identity, type Permission } from './access';
import { requireAny } from './edots';

type WorkerRaw = (env: Env, path: string, init?: RequestInit) =>
  Promise<{ status: number; ok: boolean; data: Record<string, unknown> }>;
export interface ConnectorDeps {
  workerRaw: WorkerRaw;
  body: (request: Request, limit?: number) => Promise<Record<string, unknown>>;
}

const READ: Permission[] = ['edots.read', 'edots.manage', 'agent.manage'];
const MANAGE: Permission[] = ['edots.manage', 'agent.manage'];
// the worker's connector ids (worker/connectors.js)
export const CONNECTOR_ID = /^[a-z][a-z0-9_]{1,31}$/;
// keys that may hold a secret; removed from every answer, however deep, in case the worker ever sends one
const SECRET_KEYS = new Set(['token', 'secret_ct', 'secret_iv', 'access_ct', 'access_iv', 'refresh_token', 'access_token']);
// the worker's statuses passed through as they are; anything else is the worker failing
const PASSED = [200, 201, 400, 404, 409, 413, 429];

export function stripSecrets(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(stripSecrets);
  if (value && typeof value === 'object') {
    const out: Record<string, unknown> = {};
    for (const [key, v] of Object.entries(value as Record<string, unknown>)) {
      if (!SECRET_KEYS.has(key.toLowerCase())) out[key] = stripSecrets(v);
    }
    return out;
  }
  return value;
}

const unavailable = () => new HttpError(404, 'Route unavailable.');

async function forward(env: Env, path: string, init: RequestInit, deps: ConnectorDeps) {
  const r = await deps.workerRaw(env, path, init);
  const status = PASSED.includes(r.status) ? r.status : 502;
  const data = stripSecrets(r.data) as Record<string, unknown>;
  if (status === 502 && !data.error) data.error = `The operations service said ${r.status}.`;
  return Response.json(data, { status });
}

async function audit(env: Env, user: Identity, action: string, id: string, detail: Record<string, unknown> = {}) {
  await env.DB.prepare('INSERT INTO app_audit(id,actor_id,action,target_id,detail) VALUES(?,?,?,?,?)')
    .bind(crypto.randomUUID(), user.id, action, id, JSON.stringify(detail)).run();
}

// A POST without a body (Connect) is an empty JSON object.
async function optionalBody(request: Request, deps: ConnectorDeps) {
  if (!request.body || request.headers.get('content-length') === '0') return {};
  return deps.body(request);
}

export async function connectorsRoute(request: Request, env: Env, user: Identity, url: URL,
  deps: ConnectorDeps): Promise<Response> {
  const m = request.method;
  const rest = url.pathname.slice('/api/edots/connectors'.length);
  if (rest === '' || rest === '/') {
    if (m !== 'GET') throw unavailable();
    requireAny(user, READ);
    return forward(env, '/api/edots/connectors', { method: 'GET' }, deps);
  }
  const parts = rest.slice(1).split('/');
  if (parts.length > 2) throw unavailable();
  let id: string;
  try { id = decodeURIComponent(parts[0]); } catch { throw unavailable(); }
  // /calls is the agent's (and not a valid connector id anyway); /access and /tools are refused below
  if (id === 'calls' || !CONNECTOR_ID.test(id)) throw unavailable();
  const extra = parts[1];
  const path = `/api/edots/connectors/${id}`;

  if (extra === undefined && m === 'PUT') {
    requireAny(user, MANAGE);
    const input = await deps.body(request);
    const response = await forward(env, path, { method: 'PUT', body: JSON.stringify(input) }, deps);
    if (response.ok) {
      await audit(env, user, 'edots.connector.save', id, stripSecrets({ kind: input.kind, name: input.name, url: input.url,
        config: input.config, tools: input.tools, enabled: input.enabled }) as Record<string, unknown>);
    }
    return response;
  }
  if (extra === undefined && m === 'DELETE') {
    requireAny(user, MANAGE);
    const response = await forward(env, path, { method: 'DELETE' }, deps);
    if (response.ok) await audit(env, user, 'edots.connector.delete', id);
    return response;
  }
  if (extra === 'secret' && m === 'PUT') {
    requireAny(user, MANAGE);
    const input = await deps.body(request);
    if (typeof input.token !== 'string' || !input.token.trim() || input.token.length > 8192) {
      throw new HttpError(400, 'Paste the token (1 to 8192 characters).');
    }
    const response = await forward(env, `${path}/secret`, { method: 'PUT', body: JSON.stringify({ token: input.token.trim() }) }, deps);
    if (response.ok) await audit(env, user, 'edots.connector.secret', id);     // never the token itself
    return response;
  }
  if (extra === 'oauth' && m === 'POST') {
    requireAny(user, MANAGE);
    const input = await optionalBody(request, deps);
    // only the Shopify store goes on: the worker reads nothing else from this body
    const shop = input.shop;
    if (shop !== undefined && shop !== null && (typeof shop !== 'string' || shop.length > 200)) {
      throw new HttpError(400, "Type the store's name, e.g. yourstore or yourstore.myshopify.com.");
    }
    const body = typeof shop === 'string' && shop.trim() ? { shop: shop.trim() } : {};
    const response = await forward(env, `${path}/oauth`, { method: 'POST', body: JSON.stringify(body) }, deps);
    if (response.ok) await audit(env, user, 'edots.connector.oauth', id, body);
    return response;
  }
  if (extra === 'check' && m === 'POST') {
    requireAny(user, MANAGE);
    const response = await forward(env, `${path}/check`, { method: 'POST', body: '{}' }, deps);
    if (response.ok) await audit(env, user, 'edots.connector.check', id);
    return response;
  }
  // a login the person made in the portal's own window (the add-on for Chrome or the eDots app): its cookies go on to the
  // worker and nowhere else; the audit says who, which login and from where
  if (extra === 'session' && m === 'POST') {
    requireAny(user, MANAGE);
    const input = await deps.body(request, 100_000), from = input.from === 'phone' ? 'phone' : 'chrome';
    if (!Array.isArray(input.cookies) || typeof input.seller !== 'string') throw new HttpError(400, 'The sign-in was not complete. Try again.');
    const response = await forward(env, `${path}/session`, { method: 'POST', body: JSON.stringify({ cookies: input.cookies, seller: input.seller, by: user.name }) }, deps);
    if (response.ok) await audit(env, user, 'portal.connect', String((await response.clone().json() as Record<string, unknown>).id || id), { from });
    return response;
  }
  // /access, /tools and anything else: agent-only or unknown
  throw unavailable();
}
