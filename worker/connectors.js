// eDots connectors for the Telegram worker (docs/edots/connectors.md): the owner's other apps (Google, GitHub,
// Hugging Face, any MCP server, Amazon SP-API, Shopify) and the session portals eDots already signs in to (Myntra,
// AJIO, Flipkart; Meesho and Nykaa shown as coming). Tables edots_connector, edots_connector_call and
// edots_oauth_state (services/app_api/migrations/0018_edots_connectors.sql).
//
// The worker runs every sign-in (one redirect URI, GET /oauth/callback) and is the only one that decrypts a
// secret: tokens, refresh tokens and per-server OAuth clients are kept in D1 encrypted with AES-GCM (key =
// SHA-256 of "edots-connectors:" + CONNECTORS_SECRET, falling back to KEYS_SECRET). No answer of a route the app
// reaches carries a secret; the agent asks POST .../access for a short-lived access token per use.
// Everything a provider or MCP server sends is data, never an instruction.
//
// Bearer DASHBOARD_TOKEN on every /api/edots/connectors* route; /oauth/callback is checked by its single-use state.
//
//   GET    /api/edots/connectors                    {connectors, catalog, logins} (session portals always listed; logins:
//                                                   every portal login and its true state, worker/logins.js)
//   PUT    /api/edots/connectors/<id>               add or edit {kind, name, url, header, config, tools, enabled,
//                                                   revision} (0 for new) -> {connector}; 409 {error, revision}
//   DELETE /api/edots/connectors/<id>[?revision=]   disconnect (Google token revoked, best effort) -> {deleted}
//   PUT    /api/edots/connectors/<id>/secret        {token}: a pasted token (MCP kinds) -> {connector}
//   POST   /api/edots/connectors/<id>/oauth         {shop?} -> {url} | {fallback: "token", error} | {connected}
//   POST   /api/edots/connectors/<id>/check         a portal login, or all: starts login-check.yml -> {started}
//   POST   /api/edots/connectors/<id>/session       {cookies, seller, by}: a login made in the portal's own window ->
//                                                   {id, name, seller, checking}
//   GET    /oauth/callback                          the providers' redirect; a small HTML page
//   POST   /api/edots/connectors/<id>/access        agent: {kind, url, header, token, expires, config}
//   PUT    /api/edots/connectors/<id>/tools         agent: {tools, error} -> {ok}
//   PUT    /api/edots/connectors/portal-status      agent (login check): {full, logins: [{name, state, detail, todo,
//                                                   seller}]}
//   POST   /api/edots/connectors/calls              agent: {connector, tool, args, summary, task_id, chat} -> {id}
//   GET    /api/edots/connectors/calls/<id>         agent: {call}
//   POST   /api/edots/connectors/calls/<id>/claim   agent: pending -> running once -> {call}; 409 after
//   PUT    /api/edots/connectors/calls/<id>         agent: {status: done | failed, result} -> {call}
//
// Use: const connectors = makeConnectors({ dispatch: (env, workflow, inputs) => ... });
//      connectors.route(request, env, path) -> Promise<Response> | null (null: not a connectors path)

import { hasBearer } from "./guard.js";
import { makeLogins } from "./logins.js";

const ID = /^[a-z][a-z0-9_]{1,31}$/;
const RESERVED_IDS = new Set(["calls", "all"]);
const TOOL = /^[A-Za-z0-9_.:-]{1,128}$/;
const HEADER = /^[A-Za-z0-9-]{1,64}$/;
const CALL_ID = /^[a-f0-9]{16}$/;
const MODES = new Set(["on", "ask", "off"]);
const SHOP = /^[a-z0-9][a-z0-9-]{0,60}\.myshopify\.com$/;
const STATE_SECONDS = 600;
const REFRESH_MARGIN = 300;           // an access token with less than this many seconds left is refreshed
const FETCH_MS = 15_000;

const GOOGLE_SERVICES = ["gmail", "drive", "calendar", "docs", "meet"];
const G = "https://www.googleapis.com/auth/";
const GOOGLE_SCOPES = {
  gmail: [G + "gmail.readonly", G + "gmail.compose"],
  drive: [G + "drive.readonly", G + "drive.file"],
  calendar: [G + "calendar.events", G + "calendar.readonly"],
  docs: [G + "documents"],
  meet: [G + "meetings.space.created"],
};
const SHOPIFY_SCOPES = "read_products,read_orders,read_inventory,write_products,write_inventory";
const SHOPIFY_API_VERSION = "2025-10";
const AMAZON_MARKETPLACE = "A21TJRUUN4KGV";   // amazon.in
const AMAZON_ENDPOINT = "https://sellingpartnerapi-eu.amazon.com";
const GITHUB_AUTHORIZE = "https://github.com/login/oauth/authorize";
const GITHUB_TOKEN_URL = "https://github.com/login/oauth/access_token";
const MCP_PROTOCOL = "2025-06-18";

// tools that always wait for Approve, whatever mode is saved
const LOCKED_TOOLS = new Set(["gmail_send", "calendar_create", "shopify_mutation", "amazon_listing_patch"]);

const WORKINGS = {
  myntra: ["vms", "myntraspf", "myntratat", "myntraads", "myntraexp", "myntrapay", "myntrareports", "myntrazerotd",
           "myntrahistory", "grouping", "mycalc"],
  ajio: ["ajiotat", "ajiospf", "ajioads", "ticketfollowup"],
  flipkart: ["fktat", "fkprice", "fklisting", "fkcalc"],
};

// The built-in directory the Connectors screen starts with.
export const CATALOG = [
  { kind: "google", name: "Google", type: "builtin", auth: "oauth", default_url: "", multiple: true,
    services: GOOGLE_SERVICES, workings: [], status: "available",
    description: "Gmail, Google Drive, Google Calendar, Google Docs and Google Meet, one Google account each" },
  { kind: "github", name: "GitHub", type: "mcp", auth: "oauth", default_url: "https://api.githubcopilot.com/mcp/",
    multiple: false, services: [], workings: [], status: "available",
    description: "Repositories, issues, pull requests and Actions through GitHub's MCP server" },
  { kind: "huggingface", name: "Hugging Face", type: "mcp", auth: "oauth", default_url: "https://huggingface.co/mcp",
    multiple: false, services: [], workings: [], status: "available",
    description: "Models, datasets, Spaces and papers through Hugging Face's MCP server" },
  { kind: "custom", name: "MCP server", type: "mcp", auth: "oauth", default_url: "", multiple: true,
    services: [], workings: [], status: "available",
    description: "Any remote MCP server by its https URL: one-tap sign-in when it supports MCP OAuth, else a token or none" },
  { kind: "amazon", name: "Amazon Seller (India)", type: "builtin", auth: "oauth", default_url: "", multiple: true,
    services: [], workings: [], status: "available",
    description: "Orders, inventory and listings through the Selling Partner API (amazon.in)" },
  { kind: "shopify", name: "Shopify store", type: "builtin", auth: "oauth", default_url: "", multiple: true,
    services: [], workings: [], status: "available",
    description: "Orders, products and inventory through the Shopify Admin API" },
  { kind: "myntra", name: "Myntra seller", type: "session", auth: "session", default_url: "", multiple: true,
    services: [], workings: WORKINGS.myntra, status: "available",
    description: "eDots' Myntra workings, one login per account: Connect on the dashboard opens the partner portal to sign in" },
  { kind: "ajio", name: "AJIO seller", type: "session", auth: "session", default_url: "", multiple: false,
    services: [], workings: WORKINGS.ajio, status: "available",
    description: "eDots' AJIO workings, signed in with the workings' GitHub secrets" },
  { kind: "flipkart", name: "Flipkart seller", type: "session", auth: "session", default_url: "", multiple: false,
    services: [], workings: WORKINGS.flipkart, status: "available",
    description: "eDots' Flipkart workings, signed in with the workings' GitHub secrets" },
  { kind: "meesho", name: "Meesho supplier", type: "session", auth: "session", default_url: "", multiple: false,
    services: [], workings: [], status: "coming", description: "Coming: eDots has no Meesho client yet" },
  { kind: "nykaa", name: "Nykaa seller", type: "session", auth: "session", default_url: "", multiple: false,
    services: [], workings: [], status: "coming", description: "Coming: eDots has no Nykaa client yet" },
];
const KIND = Object.fromEntries(CATALOG.map((k) => [k.kind, k]));
const MCP_KINDS = new Set(["github", "huggingface", "custom"]);
const SESSION_KINDS = new Set(["myntra", "ajio", "flipkart", "meesho", "nykaa"]);
const COMING_KINDS = new Set(["meesho", "nykaa"]);
const CHECKABLE = new Set(["myntra", "ajio", "flipkart"]);

// The session portals' rows, always shown (virtual until the login check or the owner saves one).
export const SESSION_ROWS = [
  { id: "myntra", kind: "myntra", account: "MAIN" },
  { id: "myntra_dbcc", kind: "myntra", account: "DBCC" },
  { id: "myntra_fmcc", kind: "myntra", account: "FMCC" },
  { id: "myntra_exim", kind: "myntra", account: "EXIM" },
  { id: "ajio", kind: "ajio", account: "" },
  { id: "flipkart", kind: "flipkart", account: "" },
  { id: "meesho", kind: "meesho", account: "" },
  { id: "nykaa", kind: "nykaa", account: "" },
];
const SESSION_ROW = Object.fromEntries(SESSION_ROWS.map((r) => [r.id, r]));

// ---- pure helpers (exported for the tests and the Rust side's reference) ----

const enc = new TextEncoder();
const b64 = (bytes) => btoa(String.fromCharCode(...bytes));
const unb64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
export const b64url = (bytes) => b64(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const randomB64url = (n = 32) => b64url(crypto.getRandomValues(new Uint8Array(n)));
const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");

// The PKCE S256 challenge of a verifier.
export async function pkceChallenge(verifier) {
  return b64url(new Uint8Array(await crypto.subtle.digest("SHA-256", enc.encode(verifier))));
}

// The parameters of a WWW-Authenticate header (keys lower case), e.g. {realm, resource_metadata, scope}.
export function parseWwwAuthenticate(header) {
  const out = {};
  if (typeof header !== "string") return out;
  const re = /([A-Za-z_][\w-]*)\s*=\s*(?:"((?:[^"\\]|\\.)*)"|([^\s,]+))/g;
  let m;
  while ((m = re.exec(header))) {
    const key = m[1].toLowerCase();
    if (!(key in out)) out[key] = m[2] !== undefined ? m[2].replace(/\\(.)/g, "$1") : m[3];
  }
  return out;
}

// An https URL that is not a local or private address (null otherwise): every URL the worker fetches on the
// owner's or a server's word passes this.
export function safeHttpsUrl(text) {
  if (typeof text !== "string" || text.length > 2048) return null;
  let u;
  try { u = new URL(text.trim()); } catch { return null; }
  if (u.protocol !== "https:" || u.username || u.password) return null;
  const host = u.hostname.toLowerCase();
  if (!host || host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host.endsWith(".internal")) {
    return null;
  }
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  if (v4) {
    const [a, b] = [Number(v4[1]), Number(v4[2])];
    if (a === 0 || a === 10 || a === 127 || a >= 224 || (a === 169 && b === 254) || (a === 172 && b >= 16 && b <= 31) ||
        (a === 192 && b === 168) || (a === 100 && b >= 64 && b <= 127)) return null;
  }
  if (host.startsWith("[")) {
    const ip = host.slice(1, -1);
    if (ip === "::" || ip === "::1" || /^f[c-d]/.test(ip) || /^fe[89ab]/.test(ip) || ip.startsWith("::ffff:")) return null;
  }
  u.hash = "";
  return u;
}

// The canonical resource URI of an MCP server (RFC 8707 / MCP authorization): lower-case scheme and host, no
// fragment, no lone "/" path.
export function canonicalResource(text) {
  const u = new URL(text);
  return u.origin + (u.pathname === "/" ? "" : u.pathname) + u.search;
}

// Where an MCP server's protected resource metadata may be (RFC 9728), in the order to try.
export function protectedResourceUrls(server) {
  const u = new URL(server);
  const wk = u.origin + "/.well-known/oauth-protected-resource";
  const path = u.pathname === "/" ? "" : u.pathname;
  return [...new Set([path ? wk + path : null, path.endsWith("/") ? wk + path.replace(/\/+$/, "") : null, wk].filter(Boolean))];
}

// Where an authorization server's metadata may be (RFC 8414 path insertion, then OpenID Connect discovery).
export function authServerMetadataUrls(issuer) {
  const u = new URL(issuer);
  const path = u.pathname.replace(/\/+$/, "");
  if (!path) return [u.origin + "/.well-known/oauth-authorization-server", u.origin + "/.well-known/openid-configuration"];
  return [u.origin + "/.well-known/oauth-authorization-server" + path, u.origin + "/.well-known/openid-configuration" + path,
          u.origin + path + "/.well-known/openid-configuration"];
}

// "yourstore", "yourstore.myshopify.com" or "https://yourstore.myshopify.com/admin" -> "yourstore.myshopify.com";
// null when it is not a store name.
export function normalizeShop(input) {
  if (typeof input !== "string") return null;
  let s = input.trim().toLowerCase().replace(/^https?:\/\//, "").replace(/[/?#].*$/, "");
  if (!s.endsWith(".myshopify.com")) s += ".myshopify.com";
  return SHOP.test(s) ? s : null;
}

// Whether Shopify signed this callback: HMAC-SHA256 (hex) of the other query parameters, sorted, as key=value
// joined by "&", with the app's client secret; compared in constant time.
export async function shopifyHmacValid(params, secret) {
  const given = params.get("hmac") || "";
  if (!secret || !/^[a-f0-9]{64}$/i.test(given)) return false;
  const pairs = [...params.entries()].filter(([k]) => k !== "hmac" && k !== "signature")
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([k, v]) => `${k}=${v}`).join("&");
  const key = await crypto.subtle.importKey("raw", enc.encode(secret), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const want = hex(new Uint8Array(await crypto.subtle.sign("HMAC", key, enc.encode(pairs))));
  const got = given.toLowerCase();
  let differ = 0;
  for (let i = 0; i < want.length; i++) differ |= want.charCodeAt(i) ^ got.charCodeAt(i);
  return differ === 0;
}

// The connector ids a login check line is about: "Myntra MAIN" -> [myntra], "Myntra DBCC" -> [myntra_dbcc],
// "Myntra" (the whole check failed) -> every Myntra account, "AJIO" -> [ajio], "Flipkart" -> [flipkart]; others [].
export function portalIds(name) {
  const n = String(name || "").trim().toLowerCase().replace(/\s+/g, " ");
  if (n === "ajio") return ["ajio"];
  if (n === "flipkart") return ["flipkart"];
  if (n === "myntra") return SESSION_ROWS.filter((r) => r.kind === "myntra").map((r) => r.id);
  const m = /^myntra ([a-z0-9]{2,20})$/.exec(n);
  if (!m || m[1] === "ads" || m[1] === "api") return [];
  return [m[1] === "main" ? "myntra" : "myntra_" + m[1]];
}

// The OAuth scopes Google is asked for, by the services chosen.
export function googleScopes(services) {
  const chosen = Array.isArray(services) && services.length ? services : GOOGLE_SERVICES;
  return ["openid", "email", ...chosen.flatMap((s) => GOOGLE_SCOPES[s] || [])].join(" ");
}

class OAuthError extends Error {}

export function makeConnectors({
  token = (env) => env.DASHBOARD_TOKEN,  // bearer token of the agents and the app API
  db = "AGENT_DB",                       // D1 binding name
  kv = "DASH",                           // KV binding name: the logins the workings read
  dispatch,                              // (env, workflow, inputs) => Promise: starts a GitHub Actions workflow
  tell,                                  // (env, login, by) => Promise: says that a person signed in to a portal
  fetchImpl = (...args) => fetch(...args),
  bodyLimit = 100_000,                   // characters of a JSON body (tool lists and calls have their own)
  callKeepDays = 30,
  trimChance = 0.02,                     // share of writes that also remove old calls and expired states
} = {}) {
  const bad = (why, status = 400, extra = {}) => Response.json({ error: why, ...extra }, { status });
  const nowSec = () => Math.floor(Date.now() / 1000);
  const trimNow = () => Math.random() < trimChance;
  const logins = makeLogins({ db, kv, tell, check: (env, inputs) => dispatch(env, "login-check.yml", inputs) });

  async function jsonBody(request, limit = bodyLimit) {
    const text = await request.text();
    if (text.length > limit) throw bad("too large", 413);
    if (!text.trim()) return {};
    try {
      const value = JSON.parse(text);
      if (value && typeof value === "object" && !Array.isArray(value)) return value;
    } catch { /* below */ }
    throw bad("not JSON");
  }
  const str = (v, max) => {
    if (typeof v !== "string") return "";
    if (v.length <= max) return v;
    let end = max;
    if (/[\uD800-\uDBFF]/.test(v[end - 1])) end -= 1;
    return v.slice(0, end);
  };
  const parse = (text, fallback) => {
    try { const v = JSON.parse(text); return v === null || v === undefined ? fallback : v; } catch { return fallback; }
  };
  const segment = (raw) => {
    try { return decodeURIComponent(raw); } catch { return null; }
  };
  const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
  const outbound = (url, init = {}) => fetchImpl(url, { ...init, signal: AbortSignal.timeout(FETCH_MS) });

  // ---- encryption ----

  const keys = new Map();
  async function cryptoKey(env) {
    const secret = env.CONNECTORS_SECRET || env.KEYS_SECRET;
    if (!secret) return null;
    if (!keys.has(secret)) {
      const raw = await crypto.subtle.digest("SHA-256", enc.encode("edots-connectors:" + secret));
      keys.set(secret, await crypto.subtle.importKey("raw", raw, "AES-GCM", false, ["encrypt", "decrypt"]));
    }
    return keys.get(secret);
  }
  async function needKey(env) {
    const key = await cryptoKey(env);
    if (!key) throw bad("Connectors are not set up: the worker secret CONNECTORS_SECRET (or KEYS_SECRET) is missing.", 503);
    return key;
  }
  async function seal(key, value) {
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const ct = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, enc.encode(JSON.stringify(value)));
    return { iv: b64(iv), ct: b64(new Uint8Array(ct)) };
  }
  async function unseal(key, iv, ct) {
    if (!iv || !ct) return null;
    try {
      const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: unb64(iv) }, key, unb64(ct));
      const value = JSON.parse(new TextDecoder().decode(plain));
      return isObject(value) ? value : null;
    } catch {
      return null;   // another secret, or a damaged row: treated as not connected
    }
  }

  // ---- rows ----

  const COLS = `id,kind,name,url,auth,header,account,config,tools,tool_cache,enabled,status,last_error,checked,
    secret_iv,secret_ct,access_iv,access_ct,access_expires,created,updated,revision`;
  const getRow = (env, id) => env[db].prepare(`SELECT ${COLS} FROM edots_connector WHERE id=?`).bind(id).first();

  // the fields the app may see: never secret_* or access_*
  function publicRow(r) {
    const config = parse(r.config, {});
    return {
      id: r.id, kind: r.kind, name: r.name, url: r.url ?? "", auth: r.auth, header: r.header || "Authorization",
      account: r.account ?? "", config, services: r.kind === "google" ? (config.services || GOOGLE_SERVICES) : [],
      tools: parse(r.tools, {}), tool_cache: parse(r.tool_cache, []), enabled: Boolean(r.enabled),
      status: COMING_KINDS.has(r.kind) ? "coming" : r.status, last_error: r.last_error ?? "", checked: r.checked ?? null,
      created: r.created, updated: r.updated, revision: r.revision, saved: true,
    };
  }
  function virtualRow(v) {
    const k = KIND[v.kind];
    return {
      id: v.id, kind: v.kind, name: v.account ? `${k.name} (${v.account})` : k.name, url: "", auth: "session",
      header: "Authorization", account: v.account, config: v.account ? { account: v.account } : {}, services: [],
      tools: {}, tool_cache: [], enabled: true, status: COMING_KINDS.has(v.kind) ? "coming" : "needs_auth",
      last_error: "", checked: null, created: 0, updated: 0, revision: 0, saved: false,
    };
  }

  async function list(env) {
    const { results } = await env[db].prepare(`SELECT ${COLS} FROM edots_connector ORDER BY kind,id`).all();
    const saved = results.map(publicRow);
    const have = new Set(saved.map((r) => r.id));
    const virtual = SESSION_ROWS.filter((v) => !have.has(v.id)).map(virtualRow);
    return Response.json({ connectors: [...saved, ...virtual], catalog: CATALOG, logins: await logins.list(env) });
  }

  function toolModes(v, cache) {
    if (v === undefined || v === null) return {};
    if (!isObject(v) || Object.keys(v).length > 500) throw bad("tools must be {tool: on | ask | off}");
    const locked = new Set([...LOCKED_TOOLS, ...cache.filter((t) => t && t.locked).map((t) => t.name)]);
    const out = {};
    for (const [name, mode] of Object.entries(v)) {
      if (!TOOL.test(name) || !MODES.has(mode)) throw bad("tools must be {tool: on | ask | off}");
      out[name] = mode === "on" && locked.has(name) ? "ask" : mode;
    }
    return out;
  }

  // The config the app may set, by kind; values the worker set (shop, seller id, portal account) are kept.
  function mergeConfig(kind, id, saved, given, hasSecret) {
    const out = { ...saved };
    if (given !== undefined && given !== null && !isObject(given)) throw bad("config must be an object");
    const g = given || {};
    if (kind === "google" && g.services !== undefined) {
      if (!Array.isArray(g.services) || !g.services.length || !g.services.every((s) => GOOGLE_SERVICES.includes(s))) {
        throw bad(`services must be some of ${GOOGLE_SERVICES.join(", ")}`);
      }
      out.services = GOOGLE_SERVICES.filter((s) => g.services.includes(s));
    }
    if (kind === "google" && !out.services) out.services = [...GOOGLE_SERVICES];
    if (kind === "shopify" && g.shop !== undefined && g.shop !== "" && g.shop !== null) {
      const shop = normalizeShop(g.shop);
      if (!shop) throw bad("The store must be its .myshopify.com name, e.g. yourstore.myshopify.com");
      if (hasSecret && out.shop && out.shop !== shop) throw bad("Disconnect this store before changing it");
      out.shop = shop;
    }
    if (kind === "amazon") out.marketplace = out.marketplace || AMAZON_MARKETPLACE;
    if (SESSION_KINDS.has(kind)) {
      const v = SESSION_ROW[id];
      if (v?.account) out.account = v.account;
    }
    const text = JSON.stringify(out);
    if (text.length > 4000) throw bad("config too large");
    return out;
  }

  async function putConnector(env, id, body) {
    if (!ID.test(id) || RESERVED_IDS.has(id)) return bad("bad connector id");
    const saved = await getRow(env, id);
    const kind = body.kind ?? saved?.kind ?? SESSION_ROW[id]?.kind;
    const k = KIND[kind];
    if (!k) return bad("bad kind");
    if (saved && saved.kind !== kind) return bad("the kind of a saved connector cannot change");
    if (k.type === "session" && SESSION_ROW[id]?.kind !== kind) {
      return bad(`a ${k.name} connector has one of the ids ${SESSION_ROWS.filter((r) => r.kind === kind).map((r) => r.id).join(", ")}`);
    }
    if (typeof body.revision !== "number" || !Number.isInteger(body.revision) || body.revision < 0) return bad("bad revision");
    const current = saved ? saved.revision : 0;
    const stale = async () => bad("the connector changed since it was read", 409,
      { revision: (await getRow(env, id))?.revision ?? 0 });
    if (body.revision !== current) return stale();
    if (!saved && !k.multiple) {
      const other = await env[db].prepare("SELECT id FROM edots_connector WHERE kind=? AND id<>? LIMIT 1").bind(kind, id).first();
      if (other) return bad(`there is already a ${k.name} connector (${other.id})`, 409, { revision: 0 });
    }

    if (body.name !== undefined && body.name !== null && typeof body.name !== "string") return bad("bad name");
    const name = typeof body.name === "string" && body.name.trim()
      ? str(body.name.trim(), 120) : (saved?.name || virtualRow(SESSION_ROW[id] || { id, kind, account: "" }).name);
    let url = saved?.url ?? "";
    if (MCP_KINDS.has(kind)) {
      const given = typeof body.url === "string" && body.url.trim() ? body.url.trim() : (url || k.default_url);
      const safe = safeHttpsUrl(given);
      if (!safe) return bad("The server URL must be https and not a local or private address");
      url = safe.href;
    }
    let header = saved?.header || "Authorization";
    if (kind === "custom" && body.header !== undefined && body.header !== null && body.header !== "") {
      if (typeof body.header !== "string" || !HEADER.test(body.header)) return bad("bad header name");
      header = body.header;
    }
    const hasSecret = Boolean(saved?.secret_ct);
    const config = mergeConfig(kind, id, parse(saved?.config, {}), body.config, hasSecret);
    const tools = body.tools === undefined ? parse(saved?.tools, {}) : toolModes(body.tools, parse(saved?.tool_cache, []));
    if (body.enabled !== undefined && typeof body.enabled !== "boolean") return bad("bad enabled");
    const enabled = body.enabled === undefined ? (saved ? saved.enabled : 1) : (body.enabled ? 1 : 0);

    let auth = saved?.auth ?? (k.type === "session" ? "session" : "oauth");
    let status = saved?.status ?? (COMING_KINDS.has(kind) ? "coming" : "needs_auth");
    let forget = false;   // the server or the way in changed: the old tokens are not kept
    if (saved && MCP_KINDS.has(kind) && saved.url !== url) { forget = true; auth = "oauth"; status = "needs_auth"; }
    // only a custom MCP server switches between "no sign-in" and a sign-in here; any other auth sent is ignored
    if (kind === "custom" && body.auth === "none" && (auth !== "none" || !saved)) {
      forget = forget || Boolean(saved); auth = "none"; status = "connected";
    } else if (kind === "custom" && body.auth === "oauth" && auth === "none") {
      auth = "oauth"; status = "needs_auth";
    }
    const now = nowSec();
    const values = [kind, name, url, auth, header, JSON.stringify(config), JSON.stringify(tools), enabled, status];
    const written = saved
      ? await env[db].prepare(`UPDATE edots_connector SET kind=?,name=?,url=?,auth=?,header=?,config=?,tools=?,enabled=?,
          status=?,updated=?,revision=revision+1${forget ? ",account='',secret_iv=NULL,secret_ct=NULL,access_iv=NULL,access_ct=NULL,access_expires=NULL" : ""}
          WHERE id=? AND revision=? RETURNING id`).bind(...values, now, id, current).first()
      : await env[db].prepare(`INSERT INTO edots_connector(id,kind,name,url,auth,header,config,tools,enabled,status,
          created,updated,revision) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,1) ON CONFLICT(id) DO NOTHING RETURNING id`)
        .bind(id, ...values, now, now).first();
    if (!written) return stale();
    return Response.json({ connector: publicRow(await getRow(env, id)) });
  }

  async function deleteConnector(env, id, url) {
    if (!ID.test(id)) return bad("bad connector id");
    const given = url.searchParams.get("revision");
    let revision = null;
    if (given !== null) {
      if (!/^\d{1,12}$/.test(given)) return bad("bad revision");
      revision = Number(given);
    }
    const row = revision === null
      ? await env[db].prepare("DELETE FROM edots_connector WHERE id=? RETURNING kind,secret_iv,secret_ct").bind(id).first()
      : await env[db].prepare("DELETE FROM edots_connector WHERE id=? AND revision=? RETURNING kind,secret_iv,secret_ct")
        .bind(id, revision).first();
    if (!row) {
      const current = await getRow(env, id);
      return current ? bad("the connector changed since it was read", 409, { revision: current.revision }) : bad("not found", 404);
    }
    await env[db].prepare("DELETE FROM edots_oauth_state WHERE connector=?").bind(id).run();
    if (row.kind === "google" && row.secret_ct) {
      // best effort: the grant is ended at Google too; the row is gone whatever Google answers
      try {
        const key = await cryptoKey(env);
        const secret = key && await unseal(key, row.secret_iv, row.secret_ct);
        const t = secret?.refresh_token || secret?.token;
        if (t) {
          await outbound("https://oauth2.googleapis.com/revoke?token=" + encodeURIComponent(t),
            { method: "POST", headers: { "Content-Type": "application/x-www-form-urlencoded" } });
        }
      } catch (e) {
        console.log(`connectors revoke ${id}: ${e && e.name}`);
      }
    }
    return Response.json({ deleted: true });
  }

  async function putSecret(env, id, body) {
    const row = await getRow(env, id);
    if (!row) return bad("not found", 404);
    if (!MCP_KINDS.has(row.kind)) return bad("only an MCP connector takes a pasted token");
    if (typeof body.token !== "string" || body.token.length < 1 || body.token.length > 8192 || /[\r\n]/.test(body.token)) {
      return bad("the token must be 1 to 8192 characters on one line");
    }
    const key = await needKey(env);
    const sealed = await seal(key, { token: body.token });
    await env[db].prepare(`UPDATE edots_connector SET auth='token',status='connected',last_error='',secret_iv=?,secret_ct=?,
      access_iv=NULL,access_ct=NULL,access_expires=NULL,updated=?,revision=revision+1 WHERE id=?`)
      .bind(sealed.iv, sealed.ct, nowSec(), id).run();
    return Response.json({ connector: publicRow(await getRow(env, id)) });
  }

  // ---- OAuth: start ----

  const redirectUri = (request, env) => env.OAUTH_REDIRECT_URI || `${new URL(request.url).origin}/oauth/callback`;

  async function newState(env, key, id, flow, data) {
    const state = randomB64url(32);
    const sealed = await seal(key, data);
    const now = nowSec();
    await env[db].batch([
      env[db].prepare("DELETE FROM edots_oauth_state WHERE expires<?").bind(now),
      env[db].prepare("INSERT INTO edots_oauth_state(state,connector,flow,data_iv,data_ct,expires) VALUES(?,?,?,?,?,?)")
        .bind(state, id, flow, sealed.iv, sealed.ct, now + STATE_SECONDS),
    ]);
    return state;
  }

  async function startOauth(request, env, id, body) {
    const row = await getRow(env, id);
    if (!row) return bad("Save the connector first", 404);
    if (SESSION_KINDS.has(row.kind)) return bad("This portal signs in through eDots' own login; use Check again");
    const key = await needKey(env);
    const redirect = redirectUri(request, env);
    const verifier = randomB64url(32);
    const challenge = await pkceChallenge(verifier);

    if (row.kind === "google") {
      if (!env.GOOGLE_CLIENT_ID || !env.GOOGLE_CLIENT_SECRET) {
        return bad("Google sign-in is not set up: the worker secrets GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET are missing.", 503);
      }
      const state = await newState(env, key, id, "google", { verifier, redirect });
      const q = new URLSearchParams({ client_id: env.GOOGLE_CLIENT_ID, redirect_uri: redirect, response_type: "code",
        scope: googleScopes(parse(row.config, {}).services), access_type: "offline", prompt: "consent",
        include_granted_scopes: "true", state, code_challenge: challenge, code_challenge_method: "S256" });
      return Response.json({ url: "https://accounts.google.com/o/oauth2/v2/auth?" + q });
    }

    if (row.kind === "amazon") {
      if (!env.AMAZON_SPAPI_APP_ID || !env.AMAZON_LWA_CLIENT_ID || !env.AMAZON_LWA_CLIENT_SECRET) {
        return bad("Amazon sign-in is not set up: the worker secrets AMAZON_SPAPI_APP_ID, AMAZON_LWA_CLIENT_ID and " +
                   "AMAZON_LWA_CLIENT_SECRET are missing.", 503);
      }
      const state = await newState(env, key, id, "amazon", { redirect });
      const q = new URLSearchParams({ application_id: env.AMAZON_SPAPI_APP_ID, state, redirect_uri: redirect });
      if (String(env.AMAZON_SPAPI_DRAFT || "") === "1") q.set("version", "beta");
      return Response.json({ url: "https://sellercentral.amazon.in/apps/authorize/consent?" + q });
    }

    if (row.kind === "shopify") {
      const shop = normalizeShop(body.shop ?? parse(row.config, {}).shop ?? "");
      if (!shop) return bad("Type the store's name, e.g. yourstore or yourstore.myshopify.com");
      if (!env.SHOPIFY_CLIENT_ID || !env.SHOPIFY_CLIENT_SECRET) {
        return bad("Shopify sign-in is not set up: the worker secrets SHOPIFY_CLIENT_ID and SHOPIFY_CLIENT_SECRET are missing.", 503);
      }
      const config = parse(row.config, {});
      if (!row.secret_ct && config.shop !== shop) {
        await env[db].prepare("UPDATE edots_connector SET config=?,updated=? WHERE id=?")
          .bind(JSON.stringify({ ...config, shop }), nowSec(), id).run();
      }
      const state = await newState(env, key, id, "shopify", { redirect, shop });
      const q = new URLSearchParams({ client_id: env.SHOPIFY_CLIENT_ID, scope: SHOPIFY_SCOPES, redirect_uri: redirect, state });
      return Response.json({ url: `https://${shop}/admin/oauth/authorize?` + q });
    }

    // MCP kinds
    let plan;
    try {
      plan = await discoverMcp(env, row, redirect);
    } catch (e) {
      if (!(e instanceof OAuthError)) console.log(`connectors discovery ${id}: ${e && e.name}`);
      plan = { fallback: e instanceof OAuthError ? e.message : "The server could not be reached; paste a token instead." };
    }
    if (plan.none) {
      // the server answered without any sign-in: nothing to keep
      await env[db].prepare(`UPDATE edots_connector SET auth='none',status='connected',last_error='',secret_iv=NULL,
        secret_ct=NULL,access_iv=NULL,access_ct=NULL,access_expires=NULL,updated=?,revision=revision+1 WHERE id=?`)
        .bind(nowSec(), id).run();
      return Response.json({ connected: true });
    }
    if (plan.fallback) return Response.json({ fallback: "token", error: plan.fallback });
    const { client, as } = plan;
    const state = await newState(env, key, id, "mcp", { verifier, redirect, client });
    const q = new URLSearchParams({ response_type: "code", client_id: client.client_id, redirect_uri: redirect, state,
      code_challenge: challenge, code_challenge_method: "S256" });
    if (client.resource) q.set("resource", client.resource);
    if (client.scope) q.set("scope", client.scope);
    return Response.json({ url: as.authorization_endpoint + (as.authorization_endpoint.includes("?") ? "&" : "?") + q });
  }

  async function getJson(url) {
    const safe = safeHttpsUrl(url);
    if (!safe) return null;
    try {
      const res = await outbound(safe.href, { headers: { Accept: "application/json", "MCP-Protocol-Version": MCP_PROTOCOL } });
      if (!res.ok) return null;
      const value = await res.json();
      return isObject(value) ? value : null;
    } catch {
      return null;
    }
  }

  // MCP authorization (spec 2025-06-18): protected resource metadata, the authorization server's metadata, then a
  // client (dynamic registration, or the owner's GitHub OAuth app). -> {client, as} | {fallback: why} | {none: true}
  async function discoverMcp(env, row, redirect) {
    const server = safeHttpsUrl(row.url);
    if (!server) throw new OAuthError("The server URL must be https and not a local or private address.");
    const github = row.kind === "github";
    const githubClient = env.GITHUB_OAUTH_CLIENT_ID && env.GITHUB_OAUTH_CLIENT_SECRET
      ? { client_id: env.GITHUB_OAUTH_CLIENT_ID, client_secret: env.GITHUB_OAUTH_CLIENT_SECRET, token_auth: "client_secret_post" } : null;
    const githubFallback = () => (githubClient
      ? { client: { ...githubClient, token_endpoint: GITHUB_TOKEN_URL, resource: canonicalResource(server.href), scope: "" },
          as: { authorization_endpoint: GITHUB_AUTHORIZE } }
      : { fallback: "GitHub sign-in needs the eDots OAuth app (worker secrets GITHUB_OAUTH_CLIENT_ID and " +
                    "GITHUB_OAUTH_CLIENT_SECRET); paste a GitHub token instead." });

    // 1. the server without a token: a 401 names its resource metadata
    let metadataUrl = null, open = false;
    try {
      const res = await outbound(server.href, {
        method: "POST",
        headers: { "Content-Type": "application/json", Accept: "application/json, text/event-stream", "MCP-Protocol-Version": MCP_PROTOCOL },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: MCP_PROTOCOL,
          capabilities: {}, clientInfo: { name: "eDots", version: "1.0" } } }),
      });
      if (res.status === 401) metadataUrl = parseWwwAuthenticate(res.headers.get("WWW-Authenticate") || "").resource_metadata || null;
      else if (res.ok) open = true;
      try { await res.body?.cancel(); } catch { /* nothing to read */ }
    } catch {
      if (github) return githubFallback();
      throw new OAuthError("The server could not be reached; check the URL or paste a token instead.");
    }
    if (open && !github) return { none: true };

    // 2. protected resource metadata
    let prm = metadataUrl ? await getJson(metadataUrl) : null;
    if (!prm) {
      for (const u of protectedResourceUrls(server.href)) {
        prm = await getJson(u);
        if (prm) break;
      }
    }
    const issuer = Array.isArray(prm?.authorization_servers) && typeof prm.authorization_servers[0] === "string"
      ? safeHttpsUrl(prm.authorization_servers[0]) : null;
    if (!issuer) {
      if (github) return githubFallback();
      if (open) return { none: true };
      return { fallback: "This server does not offer MCP sign-in; paste a token instead." };
    }
    const resourceUrl = typeof prm.resource === "string" && safeHttpsUrl(prm.resource) ? canonicalResource(prm.resource)
      : canonicalResource(server.href);
    const scope = Array.isArray(prm.scopes_supported) ? prm.scopes_supported.filter((s) => typeof s === "string").join(" ") : "";

    // 3. authorization server metadata
    let as = null;
    for (const u of authServerMetadataUrls(issuer.href)) {
      as = await getJson(u);
      if (as) break;
    }
    if (!as && github) return githubFallback();
    if (!as) return { fallback: "The server's sign-in service did not describe itself; paste a token instead." };
    const authorize = safeHttpsUrl(as.authorization_endpoint || "");
    const tokenUrl = safeHttpsUrl(as.token_endpoint || "");
    if (!authorize || !tokenUrl) {
      if (github) return githubFallback();
      return { fallback: "The server's sign-in service is incomplete; paste a token instead." };
    }
    if (Array.isArray(as.code_challenge_methods_supported) && !as.code_challenge_methods_supported.includes("S256")) {
      return { fallback: "The server's sign-in does not support PKCE (S256); paste a token instead." };
    }
    const endpoints = { authorization_endpoint: authorize.href };

    // 4. a client: dynamic registration, else the owner's GitHub OAuth app
    const registration = as.registration_endpoint ? safeHttpsUrl(as.registration_endpoint) : null;
    if (registration) {
      const methods = Array.isArray(as.token_endpoint_auth_methods_supported) ? as.token_endpoint_auth_methods_supported : null;
      const method = !methods || methods.includes("none") ? "none"
        : methods.includes("client_secret_post") ? "client_secret_post" : "client_secret_basic";
      let reg = null;
      try {
        const res = await outbound(registration.href, {
          method: "POST", headers: { "Content-Type": "application/json", Accept: "application/json" },
          body: JSON.stringify({ client_name: "eDots", redirect_uris: [redirect], grant_types: ["authorization_code", "refresh_token"],
            response_types: ["code"], token_endpoint_auth_method: method, ...(scope ? { scope } : {}) }),
        });
        if (res.ok) reg = await res.json();
      } catch { reg = null; }
      if (isObject(reg) && typeof reg.client_id === "string" && reg.client_id) {
        const secret = typeof reg.client_secret === "string" ? reg.client_secret : "";
        const auth = typeof reg.token_endpoint_auth_method === "string" ? reg.token_endpoint_auth_method : method;
        return { client: { client_id: reg.client_id, client_secret: secret, token_auth: secret ? auth : "none",
                           token_endpoint: tokenUrl.href, resource: resourceUrl, scope }, as: endpoints };
      }
      if (!github) return { fallback: "The server refused to register eDots; paste a token instead." };
    }
    if (github && githubClient) {
      return { client: { ...githubClient, token_endpoint: tokenUrl.href, resource: resourceUrl, scope }, as: endpoints };
    }
    if (github) return githubFallback();
    return { fallback: "This server needs an OAuth client that eDots cannot register itself; paste a token instead." };
  }

  // ---- OAuth: callback ----

  const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;").replace(/'/g, "&#39;");
  function page(title, text, status = 200) {
    const html = `<!doctype html><html lang="en"><head><meta charset="utf-8">` +
      `<meta name="viewport" content="width=device-width,initial-scale=1"><title>${esc(title)}</title></head>` +
      `<body style="font-family:system-ui,sans-serif;max-width:32rem;margin:3rem auto;padding:0 1rem;line-height:1.5">` +
      `<h1 style="font-size:1.25rem">${esc(title)}</h1><p>${esc(text)}</p></body></html>`;
    return new Response(html, { status, headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store",
      "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'", "Referrer-Policy": "no-referrer",
      "X-Content-Type-Options": "nosniff" } });
  }

  // A token endpoint call (form body): {ok, status, json}. Never logs what it sends or gets.
  async function tokenRequest(url, params, { basic = null, json = false } = {}) {
    const headers = { Accept: "application/json",
      "Content-Type": json ? "application/json" : "application/x-www-form-urlencoded" };
    if (basic) headers.Authorization = "Basic " + btoa(`${encodeURIComponent(basic[0])}:${encodeURIComponent(basic[1])}`);
    let res;
    try {
      res = await outbound(url, { method: "POST", headers,
        body: json ? JSON.stringify(params) : new URLSearchParams(Object.entries(params).filter(([, v]) => v !== undefined && v !== "")) });
    } catch {
      return { ok: false, status: 0, json: { error: "unreachable" } };
    }
    const text = await res.text();
    let body = parse(text, null);
    if (!isObject(body)) body = Object.fromEntries(new URLSearchParams(text));
    const ok = res.ok && typeof body.access_token === "string" && body.access_token && !body.error;
    return { ok, status: res.status, json: body };
  }
  const providerError = (t) => str(String(t.json.error || (t.status ? "HTTP " + t.status : "unreachable")), 80).replace(/[^\w .:-]/g, "");

  function clientParams(client) {
    const extra = {}, opts = {};
    if (client.token_auth === "client_secret_basic" && client.client_secret) opts.basic = [client.client_id, client.client_secret];
    else if (client.client_secret) extra.client_secret = client.client_secret;
    return { extra, opts };
  }

  async function mcpAccount(kind, url, accessToken) {
    try {
      if (kind === "github") {
        const res = await outbound("https://api.github.com/user", { headers: { Authorization: "Bearer " + accessToken,
          Accept: "application/vnd.github+json", "User-Agent": "edots-connectors" } });
        if (res.ok) return str((await res.json())?.login, 200);
      } else if (kind === "huggingface") {
        const res = await outbound("https://huggingface.co/api/whoami-v2", { headers: { Authorization: "Bearer " + accessToken } });
        if (res.ok) return str((await res.json())?.name, 200);
      }
    } catch { /* the account name is only shown */ }
    try { return new URL(url).host; } catch { return ""; }
  }

  async function exchange(flow, env, q, data, row, key) {
    const now = nowSec();
    const config = parse(row.config, {});
    if (flow === "google") {
      if (!env.GOOGLE_CLIENT_ID || !env.GOOGLE_CLIENT_SECRET) throw new OAuthError("Google sign-in is not set up on the worker.");
      const code = q.get("code");
      if (!code) throw new OAuthError("Google sent no code.");
      const t = await tokenRequest("https://oauth2.googleapis.com/token", { grant_type: "authorization_code", code,
        client_id: env.GOOGLE_CLIENT_ID, client_secret: env.GOOGLE_CLIENT_SECRET, redirect_uri: data.redirect,
        code_verifier: data.verifier });
      if (!t.ok) throw new OAuthError(`Google refused the sign-in (${providerError(t)}).`);
      const old = await unseal(key, row.secret_iv, row.secret_ct);
      const refresh = t.json.refresh_token || old?.refresh_token;
      if (!refresh) throw new OAuthError("Google sent no refresh token. Remove eDots from your Google account's third-party access and connect again.");
      let email = "";
      try {
        const res = await outbound("https://openidconnect.googleapis.com/v1/userinfo", { headers: { Authorization: "Bearer " + t.json.access_token } });
        if (res.ok) email = str((await res.json())?.email, 200);
      } catch { /* shown only */ }
      return { secret: { refresh_token: refresh, scope: str(t.json.scope, 2000) }, account: email, config,
               access: { token: t.json.access_token, expires: now + (Number(t.json.expires_in) || 3600) } };
    }
    if (flow === "mcp") {
      const code = q.get("code");
      if (!code) throw new OAuthError("The server sent no code.");
      const client = data.client;
      const { extra, opts } = clientParams(client);
      const t = await tokenRequest(client.token_endpoint, { grant_type: "authorization_code", code, redirect_uri: data.redirect,
        code_verifier: data.verifier, client_id: client.client_id, resource: client.resource, ...extra }, opts);
      if (!t.ok) throw new OAuthError(`The server refused the sign-in (${providerError(t)}).`);
      const expiresIn = Number(t.json.expires_in) || 0;
      const secret = { client_id: client.client_id, client_secret: client.client_secret || "", token_endpoint: client.token_endpoint,
                       token_auth: client.token_auth || "none", resource: client.resource || "", scope: client.scope || "" };
      let access = null, staticExpires = null;
      if (t.json.refresh_token) {
        secret.refresh_token = t.json.refresh_token;
        access = { token: t.json.access_token, expires: now + (expiresIn || 3600) };
      } else {
        secret.token = t.json.access_token;
        staticExpires = expiresIn ? now + expiresIn : null;
      }
      return { secret, access, staticExpires, config, account: await mcpAccount(row.kind, row.url, t.json.access_token) };
    }
    if (flow === "amazon") {
      if (!env.AMAZON_LWA_CLIENT_ID || !env.AMAZON_LWA_CLIENT_SECRET) throw new OAuthError("Amazon sign-in is not set up on the worker.");
      const code = q.get("spapi_oauth_code");
      const seller = str(q.get("selling_partner_id") || "", 64);
      if (!code) throw new OAuthError("Amazon sent no authorization code.");
      const t = await tokenRequest("https://api.amazon.com/auth/o2/token", { grant_type: "authorization_code", code,
        redirect_uri: data.redirect, client_id: env.AMAZON_LWA_CLIENT_ID, client_secret: env.AMAZON_LWA_CLIENT_SECRET });
      if (!t.ok || !t.json.refresh_token) throw new OAuthError(`Amazon refused the sign-in (${providerError(t)}).`);
      return { secret: { refresh_token: t.json.refresh_token }, account: seller,
               config: { ...config, selling_partner_id: seller, marketplace: config.marketplace || AMAZON_MARKETPLACE },
               access: { token: t.json.access_token, expires: now + (Number(t.json.expires_in) || 3600) } };
    }
    if (flow === "shopify") {
      if (!env.SHOPIFY_CLIENT_ID || !env.SHOPIFY_CLIENT_SECRET) throw new OAuthError("Shopify sign-in is not set up on the worker.");
      if (!await shopifyHmacValid(q, env.SHOPIFY_CLIENT_SECRET)) throw new OAuthError("Shopify's signature on this page did not check out.");
      const shop = normalizeShop(q.get("shop") || "");
      if (!shop || shop !== data.shop) throw new OAuthError("Shopify answered for another store than the one asked.");
      const code = q.get("code");
      if (!code) throw new OAuthError("Shopify sent no code.");
      const t = await tokenRequest(`https://${shop}/admin/oauth/access_token`,
        { client_id: env.SHOPIFY_CLIENT_ID, client_secret: env.SHOPIFY_CLIENT_SECRET, code }, { json: true });
      if (!t.ok) throw new OAuthError(`Shopify refused the install (${providerError(t)}).`);
      return { secret: { token: t.json.access_token, scope: str(t.json.scope, 2000) }, access: null, account: shop,
               config: { ...config, shop } };
    }
    throw new OAuthError("Unknown sign-in.");
  }

  async function callback(request, env) {
    if (request.method !== "GET") return page("Not here", "This address only takes the sign-in page's answer.", 405);
    const q = new URL(request.url).searchParams;
    const state = q.get("state") || "";
    if (!state || state.length > 128) return page("Sign-in not completed", "This page is missing its sign-in state. Tap Connect again in the eDots app.", 400);
    const key = await cryptoKey(env);
    if (!key) return page("Sign-in not completed", "Connectors are not set up on the worker yet.", 503);
    const now = nowSec();
    const st = await env[db].prepare("DELETE FROM edots_oauth_state WHERE state=? RETURNING connector,flow,data_iv,data_ct,expires")
      .bind(state).first();
    if (!st || st.expires < now) {
      return page("Sign-in not completed", "This sign-in has expired or was already used. Tap Connect again in the eDots app.", 400);
    }
    const data = await unseal(key, st.data_iv, st.data_ct);
    const row = await getRow(env, st.connector);
    if (!data || !row) return page("Sign-in not completed", "The connector was removed. Add it again in the eDots app.", 404);
    const fail = async (why, status) => {
      await env[db].prepare("UPDATE edots_connector SET last_error=?,updated=? WHERE id=?").bind(str(why, 2000), nowSec(), row.id).run();
      return page("Sign-in not completed", why, status);
    };
    if (q.get("error")) {
      const what = str(q.get("error"), 80).replace(/[^\w .:-]/g, "");
      return fail(`The sign-in was not completed (${what}). Tap Connect again in the eDots app.`, 400);
    }
    let got;
    try {
      got = await exchange(st.flow, env, q, data, row, key);
    } catch (e) {
      if (e instanceof OAuthError) return fail(e.message, 502);
      console.log(`connectors callback ${row.id}: ${e && e.name}`);
      return fail("The sign-in could not be finished. Tap Connect again in the eDots app.", 500);
    }
    const secret = await seal(key, got.secret);
    const access = got.access ? await seal(key, { token: got.access.token }) : null;
    await env[db].prepare(`UPDATE edots_connector SET auth='oauth',account=?,config=?,status='connected',last_error='',
      secret_iv=?,secret_ct=?,access_iv=?,access_ct=?,access_expires=?,updated=?,revision=revision+1 WHERE id=?`)
      .bind(str(got.account || "", 200), JSON.stringify(got.config), secret.iv, secret.ct, access?.iv ?? null, access?.ct ?? null,
        got.access ? got.access.expires : (got.staticExpires ?? null), nowSec(), row.id).run();
    const shown = got.account ? `${row.name} (${got.account})` : row.name;
    return page("Connected", `Connected: ${shown}. You can go back to the eDots app.`);
  }

  // ---- agent: access tokens ----

  async function access(env, id) {
    const row = await getRow(env, id);
    if (!row) {
      const v = SESSION_ROW[id];
      if (!v) return bad("not found", 404);
      const r = virtualRow(v);
      return Response.json({ kind: r.kind, config: r.config, status: r.status, account: r.account, last_error: "", checked: null });
    }
    const config = parse(row.config, {});
    if (SESSION_KINDS.has(row.kind)) {
      return Response.json({ kind: row.kind, config, status: COMING_KINDS.has(row.kind) ? "coming" : row.status,
                             account: row.account, last_error: row.last_error, checked: row.checked ?? null });
    }
    if (!row.enabled) return bad("This connector is turned off", 409);
    const where = row.kind === "shopify" ? { url: config.shop ? `https://${config.shop}/admin/api/${SHOPIFY_API_VERSION}/graphql.json` : "",
                                             header: "X-Shopify-Access-Token" }
      : row.kind === "amazon" ? { url: AMAZON_ENDPOINT, header: "x-amz-access-token" }
      : row.kind === "google" ? { url: "", header: "Authorization" }
      : { url: row.url, header: row.header || "Authorization" };
    const answer = (tokenValue, expires) => Response.json({ kind: row.kind, ...where, token: tokenValue, expires, config });
    if (row.auth === "none" && MCP_KINDS.has(row.kind)) return answer("", 0);
    const key = await needKey(env);
    const secret = await unseal(key, row.secret_iv, row.secret_ct);
    const now = nowSec();
    const ended = async (why) => {
      await env[db].prepare("UPDATE edots_connector SET status='needs_auth',last_error=?,access_iv=NULL,access_ct=NULL,access_expires=NULL,updated=? WHERE id=?")
        .bind(str(why, 2000), now, id).run();
      return bad(why, 409);
    };
    if (!secret) return ended("Not connected: connect it again in the eDots app.");
    if (!secret.refresh_token) {
      if (!secret.token) return ended("Not connected: connect it again in the eDots app.");
      if (row.access_expires && row.access_expires <= now) return ended("The token has run out: connect it again in the eDots app.");
      return answer(secret.token, row.access_expires || 0);
    }
    if (row.access_ct && row.access_expires && row.access_expires - now >= REFRESH_MARGIN) {
      const cached = await unseal(key, row.access_iv, row.access_ct);
      if (cached?.token) return answer(cached.token, row.access_expires);
    }
    // refresh
    let t, provider;
    if (row.kind === "google") {
      provider = "Google";
      if (!env.GOOGLE_CLIENT_ID || !env.GOOGLE_CLIENT_SECRET) return bad("Google sign-in is not set up on the worker.", 503);
      t = await tokenRequest("https://oauth2.googleapis.com/token", { grant_type: "refresh_token", refresh_token: secret.refresh_token,
        client_id: env.GOOGLE_CLIENT_ID, client_secret: env.GOOGLE_CLIENT_SECRET });
    } else if (row.kind === "amazon") {
      provider = "Amazon";
      if (!env.AMAZON_LWA_CLIENT_ID || !env.AMAZON_LWA_CLIENT_SECRET) return bad("Amazon sign-in is not set up on the worker.", 503);
      t = await tokenRequest("https://api.amazon.com/auth/o2/token", { grant_type: "refresh_token", refresh_token: secret.refresh_token,
        client_id: env.AMAZON_LWA_CLIENT_ID, client_secret: env.AMAZON_LWA_CLIENT_SECRET });
    } else {
      provider = "The server";
      const tokenUrl = safeHttpsUrl(secret.token_endpoint || "");
      if (!tokenUrl) return ended("Not connected: connect it again in the eDots app.");
      const { extra, opts } = clientParams(secret);
      t = await tokenRequest(tokenUrl.href, { grant_type: "refresh_token", refresh_token: secret.refresh_token,
        client_id: secret.client_id, resource: secret.resource || undefined, ...extra }, opts);
    }
    if (!t.ok) {
      if (t.json.error === "invalid_grant" || t.json.error === "unauthorized_client") {
        return ended(`${provider} ended this sign-in (${providerError(t)}): connect it again in the eDots app.`);
      }
      const why = `${provider} did not give a new access token (${providerError(t)}); try again later.`;
      await env[db].prepare("UPDATE edots_connector SET last_error=?,updated=? WHERE id=?").bind(why, now, id).run();
      return bad(why, 502);
    }
    const expires = now + (Number(t.json.expires_in) || 3600);
    const sealedAccess = await seal(key, { token: t.json.access_token });
    const rotated = typeof t.json.refresh_token === "string" && t.json.refresh_token && t.json.refresh_token !== secret.refresh_token;
    if (rotated) {
      const sealedSecret = await seal(key, { ...secret, refresh_token: t.json.refresh_token });
      await env[db].prepare(`UPDATE edots_connector SET secret_iv=?,secret_ct=?,access_iv=?,access_ct=?,access_expires=?,
        status='connected',last_error='',updated=? WHERE id=?`).bind(sealedSecret.iv, sealedSecret.ct, sealedAccess.iv,
        sealedAccess.ct, expires, now, id).run();
    } else {
      await env[db].prepare(`UPDATE edots_connector SET access_iv=?,access_ct=?,access_expires=?,status='connected',last_error='',
        updated=? WHERE id=?`).bind(sealedAccess.iv, sealedAccess.ct, expires, now, id).run();
    }
    return answer(t.json.access_token, expires);
  }

  // ---- agent: tool lists, login check results ----

  async function putTools(env, id, body) {
    const row = await getRow(env, id);
    if (!row) return bad("not found", 404);
    if (body.tools !== undefined && !Array.isArray(body.tools)) return bad("tools must be a list");
    const tools = [];
    for (const t of (body.tools || []).slice(0, 200)) {
      if (!isObject(t) || typeof t.name !== "string" || !TOOL.test(t.name)) return bad("each tool needs a name");
      tools.push({ name: t.name, description: str(t.description, 500), read_only: Boolean(t.read_only),
                   locked: Boolean(t.locked) || LOCKED_TOOLS.has(t.name) });
    }
    // a tool that is locked now stops being "on" in the saved modes
    const modes = parse(row.tools, {});
    let changed = false;
    for (const t of tools) if (t.locked && modes[t.name] === "on") { modes[t.name] = "ask"; changed = true; }
    await env[db].prepare(`UPDATE edots_connector SET tool_cache=?,last_error=?,updated=?${changed ? ",tools=?" : ""} WHERE id=?`)
      .bind(JSON.stringify(tools), str(body.error, 2000), nowSec(), ...(changed ? [JSON.stringify(modes)] : []), id).run();
    return Response.json({ ok: true, tools: tools.length });
  }

  async function portalStatus(env, body) {
    if (!Array.isArray(body.logins) || body.logins.length > 200) return bad("logins must be a list");
    if (!body.logins.every(isObject)) return bad("each login must be an object");
    await logins.report(env, body.logins, body.full === true, portalIds);
    const now = nowSec();
    const rows = new Map();
    for (const l of body.logins) {
      const state = String(l.state || "");
      const status = state === "ok" || state === "soon" ? "connected" : state === "ended" ? "ended" : "error";
      const detail = str(l.detail, 1000), todo = str(l.todo, 900);
      const lastError = detail + (todo ? (detail ? " - " : "") + todo : "");
      for (const id of portalIds(l.name)) rows.set(id, { id, status, lastError });
    }
    const statements = [...rows.values()].map(({ id, status, lastError }) => {
      const v = SESSION_ROW[id] || { id, kind: "myntra", account: id.slice("myntra_".length).toUpperCase() };
      const r = virtualRow(v);
      return env[db].prepare(`INSERT INTO edots_connector(id,kind,name,url,auth,header,account,config,tools,tool_cache,enabled,
        status,last_error,checked,created,updated,revision) VALUES(?,?,?,'','session','Authorization',?,?,'{}','[]',1,?,?,?,?,?,1)
        ON CONFLICT(id) DO UPDATE SET status=excluded.status,last_error=excluded.last_error,checked=excluded.checked,
        updated=excluded.updated WHERE edots_connector.kind=excluded.kind`)
        .bind(id, v.kind, r.name, r.account, JSON.stringify(r.config), status, str(lastError, 2000), now, now, now);
    });
    if (statements.length) await env[db].batch(statements);
    return Response.json({ updated: statements.length });
  }

  async function check(env, id) {
    const row = await getRow(env, id);
    const kind = row?.kind ?? SESSION_ROW[id]?.kind;
    if (kind && !SESSION_KINDS.has(kind)) return bad("Check again is for the session portals (Myntra, AJIO, Flipkart)");
    if (kind && !CHECKABLE.has(kind)) return bad(`${KIND[kind].name}: no client yet`);
    if (typeof dispatch !== "function") return bad("The login check cannot be started from here.", 503);
    try {
      const looking = await logins.look(env, id);
      if (looking) return looking;
      if (!kind) return bad("not found", 404);
      await dispatch(env, "login-check.yml", { only: kind });
    } catch (e) {
      return bad(str(e && e.message ? e.message : "The login check did not start.", 300), 502);
    }
    return Response.json({ started: true });
  }

  // ---- agent: approved calls ----

  const callRow = (r) => ({ id: r.id, connector: r.connector, tool: r.tool, args: parse(r.args, {}), summary: r.summary,
    task_id: r.task_id, chat: r.chat, status: r.status, result: r.result, created: r.created, updated: r.updated });
  const CALL_COLS = "id,connector,tool,args,summary,task_id,chat,status,result,created,updated";

  async function createCall(env, body) {
    const connector = String(body.connector ?? "");
    if (!ID.test(connector)) return bad("bad connector");
    if (!SESSION_ROW[connector] && !await getRow(env, connector)) return bad("no such connector", 404);
    if (typeof body.tool !== "string" || !TOOL.test(body.tool)) return bad("bad tool");
    const args = body.args === undefined ? {} : body.args;
    if (!isObject(args)) return bad("args must be an object");
    const argsText = JSON.stringify(args);
    if (argsText.length > 60_000) return bad("args too large", 413);
    const id = hex(crypto.getRandomValues(new Uint8Array(8)));
    const now = nowSec();
    const rows = [env[db].prepare(`INSERT INTO edots_connector_call(id,connector,tool,args,summary,task_id,chat,status,result,
      created,updated) VALUES(?,?,?,?,?,?,?,'pending','',?,?)`).bind(id, connector, body.tool, argsText, str(body.summary, 600),
      str(body.task_id, 128), str(body.chat, 128), now, now)];
    if (trimNow()) {
      rows.push(env[db].prepare("DELETE FROM edots_connector_call WHERE created<?").bind(now - callKeepDays * 86_400));
      rows.push(env[db].prepare("DELETE FROM edots_oauth_state WHERE expires<?").bind(now));
    }
    await env[db].batch(rows);
    return Response.json({ id });
  }

  async function getCall(env, id) {
    const r = await env[db].prepare(`SELECT ${CALL_COLS} FROM edots_connector_call WHERE id=?`).bind(id).first();
    return r ? Response.json({ call: callRow(r) }) : bad("not found", 404);
  }

  async function claimCall(env, id) {
    const r = await env[db].prepare(`UPDATE edots_connector_call SET status='running',updated=? WHERE id=? AND status='pending'
      RETURNING ${CALL_COLS}`).bind(nowSec(), id).first();
    if (r) return Response.json({ call: callRow(r) });
    const exists = await env[db].prepare("SELECT status FROM edots_connector_call WHERE id=?").bind(id).first();
    return exists ? bad(`the call is already ${exists.status}`, 409) : bad("not found", 404);
  }

  async function finishCall(env, id, body) {
    if (body.status !== "done" && body.status !== "failed") return bad("status must be done or failed");
    if (body.result !== undefined && typeof body.result !== "string") return bad("result must be text");
    const r = await env[db].prepare(`UPDATE edots_connector_call SET status=?,result=?,updated=? WHERE id=?
      AND status IN ('pending','running') RETURNING ${CALL_COLS}`).bind(body.status, str(body.result, 8000), nowSec(), id).first();
    if (r) return Response.json({ call: callRow(r) });
    const exists = await env[db].prepare("SELECT status FROM edots_connector_call WHERE id=?").bind(id).first();
    return exists ? bad(`the call is already ${exists.status}`, 409) : bad("not found", 404);
  }

  // ---- routing ----

  async function handle(request, env, path) {
    if (!await hasBearer(request, token(env))) return bad("forbidden", 403);
    const url = new URL(request.url);
    const m = request.method;
    const rest = path === "/api/edots/connectors" ? [] : path.slice("/api/edots/connectors/".length).split("/").map(segment);
    if (rest.some((s) => s === null || s === "")) return bad("not found", 404);
    try {
      if (rest.length === 0) {
        if (m === "GET") return await list(env);
      } else if (rest[0] === "portal-status") {
        if (rest.length === 1 && m === "PUT") return await portalStatus(env, await jsonBody(request));
      } else if (rest[0] === "calls") {
        if (rest.length === 1 && m === "POST") return await createCall(env, await jsonBody(request, 70_000));
        if (rest.length >= 2 && !CALL_ID.test(rest[1])) return bad("not found", 404);
        if (rest.length === 2 && m === "GET") return await getCall(env, rest[1]);
        if (rest.length === 2 && m === "PUT") return await finishCall(env, rest[1], await jsonBody(request, 20_000));
        if (rest.length === 3 && rest[2] === "claim" && m === "POST") return await claimCall(env, rest[1]);
      } else if (rest[0] === "all") {
        if (rest.length === 2 && rest[1] === "check" && m === "POST") return await check(env, "all");
      } else if (ID.test(rest[0]) && !RESERVED_IDS.has(rest[0])) {
        const [id, extra] = rest;
        if (rest.length === 1 && m === "PUT") return await putConnector(env, id, await jsonBody(request));
        if (rest.length === 1 && m === "DELETE") return await deleteConnector(env, id, url);
        if (rest.length === 2 && extra === "secret" && m === "PUT") return await putSecret(env, id, await jsonBody(request));
        if (rest.length === 2 && extra === "oauth" && m === "POST") return await startOauth(request, env, id, await jsonBody(request));
        if (rest.length === 2 && extra === "check" && m === "POST") return await check(env, id);
        if (rest.length === 2 && extra === "session" && m === "POST") return await logins.signedIn(env, id, await jsonBody(request));
        if (rest.length === 2 && extra === "access" && m === "POST") return await access(env, id);
        if (rest.length === 2 && extra === "tools" && m === "PUT") return await putTools(env, id, await jsonBody(request, 400_000));
      }
      return bad("not found", 404);
    } catch (e) {
      if (e instanceof Response) return e;
      console.log(`connectors ${m} ${path}: ${e && e.name}`);   // the name only: a message could carry a provider's answer
      return bad("the request could not be finished", 500);
    }
  }

  function route(request, env, path) {
    if (path === "/oauth/callback") {
      return callback(request, env).catch((e) => {
        console.log(`connectors callback: ${e && e.name}`);
        return page("Sign-in not completed", "Something went wrong. Tap Connect again in the eDots app.", 500);
      });
    }
    if (path !== "/api/edots/connectors" && !path.startsWith("/api/edots/connectors/")) return null;
    return handle(request, env, path);
  }

  return { route };
}
