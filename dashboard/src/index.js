// The eDots dashboard (docs/apps/dashboard.md). The page itself is built by Vite from web/ into dist/ and served as
// static files; this worker is its sign-in, the workings' numbers, and the way to the app API.
//
// Two ways in:
//   * the eDots app's username and password. The session token stays in an HttpOnly cookie, so no script on the page can
//     read it, and every request goes to the app API (service binding API) as that person. Their role is checked there;
//     nothing is decided here.
//   * /dashboard in Telegram: a link signed with SESSION_KEY, valid 10 minutes, once (claimed in D1). It shows the
//     numbers only, for 30 days, while its chat is in ALLOWED_CHAT_IDS / EXTRA_CHAT_IDS (the Telegram worker's secrets).

import { clientIp } from "../../worker/guard.js";

// The numbers the workings push to the Telegram worker (its DASH_KEYS), read here from the same KV namespace.
const KEYS = ["sale", "sale_today", "vms", "vms_erp", "ajio_tat", "ajio_spf",
              "returns", "returns_year", "myntra_spf", "ajio_ads", "myntra_ads",
              "run_sale", "run_vms", "run_ajio_tat", "run_ajio_spf", "run_returns", "run_myntra_spf", "run_ajio_ads", "run_myntra_ads"];
const PERSON = "__Host-edots", LINK = "bd_session", DAYS = 30;

// What the page may ask of the app API. Everything else (first setup, releases, internal routes) stays out of reach.
const ID = "[0-9a-f-]{36}";
const ROUTES = Object.entries({
  "/api/workspace": "GET",
  "/api/workflows/run": "POST",
  "/api/approvals/decide": "POST",
  "/api/agent/control": "GET POST",
  "/api/agent/chat": "GET POST DELETE",
  [`/api/agent/chat/files/${ID}`]: "GET",
  "/api/agent/settings": "GET PUT",
  "/api/agent/keys": "GET POST",
  [`/api/agent/keys/${ID}`]: "PATCH DELETE",
  "/api/agent/models": "GET",
  "/api/agent/models/refresh": "POST",
  "/api/agent/memory": "GET",
  "/api/agent/memory/[a-f0-9]{6,16}": "DELETE",
  "/api/admin/users": "GET POST",
  "/api/admin/users/[A-Za-z0-9_-]{1,128}": "PATCH",
  "/api/admin/roles": "GET",
  "/api/admin/roles/[a-z0-9-]{1,40}": "PUT",
  "/api/admin/audit": "GET",
  "/api/admin/phones": "GET",
  [`/api/admin/phones/${ID}`]: "PATCH",
  "/api/admin/phone-agents": "GET POST",
  [`/api/admin/phone-agents/${ID}`]: "DELETE",
  "/api/auth/change-password": "POST",
}).map(([path, methods]) => [new RegExp(`^${path}$`), methods.split(" ")]);

export default {
  async fetch(request, env) {
    const url = new URL(request.url), path = url.pathname;
    try {
      if (path === "/login") return await linkLogin(request, env, url);
      if (path === "/logout") return new Response(null, { status: 303, headers: cookies({ Location: "/" }, gone(PERSON), gone(LINK)) });
      if (!path.startsWith("/api/")) return env.ASSETS ? await env.ASSETS.fetch(request) : problem(404, "Not found.");
      // a change comes only from this page itself: the cookie is SameSite=Strict, and the browser names where it came from
      if (request.method !== "GET" && request.headers.get("Origin") !== url.origin) return problem(403, "This request did not come from the dashboard.");
      if (path === "/api/session") return await session(request, env);
      if (path === "/api/data") return await numbers(request, env);
      return await api(request, env, url);
    } catch (error) {
      console.log(`${request.method} ${path}: ${error?.message || error}`);
      return problem(502, "The dashboard could not finish this. Try again.");
    }
  },
};

// ------------------------------------------------------------------ the app API, as the signed-in person

// The person's address goes along: the app API counts sign-in tries per address (from Cloudflare it always gets the
// true one, a client cannot set it). The page's Origin does not: that API knows its own app's origins only.
function ask(request, env, path, { token, method = "GET", body } = {}) {
  const headers = { "CF-Connecting-IP": clientIp(request) };
  if (token) headers.Authorization = `Bearer ${token}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";
  return env.API.fetch(`https://app-api.internal${path}`, { method, headers, body, signal: AbortSignal.timeout(65000) });
}

async function api(request, env, url) {
  const methods = ROUTES.find(([path]) => path.test(url.pathname))?.[1];
  if (!methods) return problem(404, "Not found.");
  if (!methods.includes(request.method)) return problem(405, "Not allowed.");
  if (!env.API) return problem(503, "The dashboard is not connected to the app API.");
  const token = cookie(request, PERSON);
  if (!token) return problem(401, "Sign in to continue.");
  const body = ["POST", "PUT", "PATCH"].includes(request.method) ? await request.text() : undefined;
  if (body !== undefined && !request.headers.get("Content-Type")?.startsWith("application/json")) return problem(415, "Use JSON.");
  const r = await ask(request, env, url.pathname + url.search, { token, method: request.method, body });
  const headers = { ...ANSWER };
  for (const name of ["Content-Type", "Content-Disposition", "Content-Length", "Content-Security-Policy"]) {
    if (r.headers.has(name)) headers[name] = r.headers.get(name);
  }
  // a new password may come with a new session: its token goes into the cookie, never into the page
  const renewed = r.headers.get("set-auth-token");
  if (url.pathname === "/api/auth/change-password") {
    const said = await r.json().catch(() => ({}));
    return r.ok ? json({ saved: true }, 200, ...(renewed ? [kept(PERSON, renewed)] : []))
      : problem(r.status, r.status === 429 ? "Too many tries. Wait a minute." : said.message || said.error || "The password was not changed.");
  }
  return new Response(r.body, { status: r.status, headers: cookies(headers, ...(renewed ? [kept(PERSON, renewed)] : [])) });
}

// GET: who is signed in ({user}, or {link: true} for a Telegram link). POST {username, password}: sign in. DELETE: sign out.
async function session(request, env) {
  const token = cookie(request, PERSON);
  if (request.method === "GET") {
    if (token && env.API) {
      const r = await ask(request, env, "/api/me", { token });
      // the cookie starts its 30 days again, like the session itself does while it is used
      if (r.ok) return json(await r.json(), 200, kept(PERSON, r.headers.get("set-auth-token") || token));
      if (r.status !== 401) return problem(r.status, (await r.json().catch(() => ({}))).error || "The app API did not answer.");
    }
    const old = token ? [gone(PERSON)] : [];
    return await linkChat(request, env) ? json({ link: true }, 200, ...old) : problem(401, "Sign in to continue.", ...old);
  }
  if (request.method === "POST") {
    if (!env.API) return problem(503, "The dashboard is not connected to the app API.");
    const { username, password } = await request.json().catch(() => ({}));
    if (typeof username !== "string" || typeof password !== "string" || !username.trim() || !password || password.length > 128 || username.length > 60) {
      return problem(400, "Enter your username and password.");
    }
    const r = await ask(request, env, "/api/auth/sign-in/username", { method: "POST", body: JSON.stringify({ username: username.trim(), password }) });
    const fresh = r.headers.get("set-auth-token");
    if (!r.ok || !fresh) {
      return problem(r.status === 429 ? 429 : r.status >= 500 ? 502 : 401, r.status === 429 ? "Too many tries. Wait a minute, then try again."
        : r.status >= 500 ? "The app API did not answer. Try again." : "The username or password is not right.");
    }
    const me = await ask(request, env, "/api/me", { token: fresh });
    const said = await me.json().catch(() => ({}));
    return me.ok ? json(said, 200, kept(PERSON, fresh)) : problem(me.status, said.error || "This account cannot be opened.");
  }
  if (request.method === "DELETE") {
    if (token && env.API) await ask(request, env, "/api/auth/sign-out", { token, method: "POST", body: "{}" }).catch(() => null);
    return json({ signedOut: true }, 200, gone(PERSON), gone(LINK));
  }
  return problem(405, "Not allowed.");
}

// Every working's latest numbers, for someone who may read reports or for a Telegram link.
async function numbers(request, env) {
  if (request.method !== "GET") return problem(405, "Not allowed.");
  const token = cookie(request, PERSON);
  let allowed = false;
  if (token && env.API) {
    const r = await ask(request, env, "/api/me", { token });
    if (!r.ok && r.status !== 401) return problem(r.status, "The app API did not answer.");
    if (r.ok) {
      allowed = (await r.json()).user.permissions.some((p) => p === "reports.read" || p === "analytics.read");
      if (!allowed) return problem(403, "Your role does not show the numbers.");
    }
  }
  if (!allowed && !await linkChat(request, env)) return problem(401, "Sign in to continue.");
  const values = await Promise.all(KEYS.map((k) => env.DASH.get(k, "json")));
  return json(Object.fromEntries(KEYS.map((k, i) => [k, values[i]])));
}

// ------------------------------------------------------------------ the Telegram link

// GET /login?t=<token>: a page with a Continue button (what fetches link previews never presses it).
// POST /login: checks the token, claims it once in D1, sets the cookie.
async function linkLogin(request, env, url) {
  if (!env.SESSION_KEY || !allowedChats(env).length) return linkPage("Sign-in links are not set up yet. Sign in with your eDots username instead.", 503);
  const over = (what) => linkPage(`This sign-in link ${what}. Ask the bot for a new one with /dashboard, or sign in with your eDots username.`, 401);
  if (request.method === "GET") {
    const t = url.searchParams.get("t") || "", claim = await readSigned(env, t);
    if (claim?.kind !== "login") return over("has expired");
    return linkPage("Open the numbers on this device. Changes need your eDots username.", 200,
      `<form method="post" action="/login"><input type="hidden" name="t" value="${esc(t)}"><button type="submit">Continue</button></form>`);
  }
  if (request.method !== "POST") return problem(405, "Not allowed.");
  const from = request.headers.get("Origin");
  if (from && from !== url.origin) return problem(403, "This request did not come from the dashboard.");
  const claim = await readSigned(env, String((await request.formData()).get("t") || ""));
  if (claim?.kind !== "login" || !allowedChats(env).includes(String(claim.chat))) return over("has expired");
  // one INSERT claims the link: of two taps at the same moment only one gets a row back
  const first = await env.AGENT_DB.prepare("INSERT INTO dashboard_login(nonce,expires) VALUES(?,?) ON CONFLICT(nonce) DO NOTHING RETURNING nonce")
    .bind(String(claim.nonce), claim.exp).first();
  if (!first) return over("was already used");
  await env.AGENT_DB.prepare("DELETE FROM dashboard_login WHERE expires<?").bind(Date.now()).run();
  const value = await sign(env, { kind: "session", chat: claim.chat, exp: Date.now() + DAYS * 86400000 });
  return new Response(null, { status: 303, headers: cookies({ Location: "/" }, kept(LINK, value)) });
}

// The chat of a valid link cookie, or null. Taking a chat out of the allowlist signs it out.
async function linkChat(request, env) {
  if (!env.SESSION_KEY) return null;
  const claim = await readSigned(env, cookie(request, LINK));
  return claim?.kind === "session" && allowedChats(env).includes(String(claim.chat)) ? String(claim.chat) : null;
}

function allowedChats(env) {
  return `${env.ALLOWED_CHAT_IDS || ""},${env.EXTRA_CHAT_IDS || ""}`.split(",").map((s) => s.trim()).filter(Boolean);
}

// Tokens: base64url(JSON) "." base64url(HMAC-SHA256), signed with SESSION_KEY (shared with the Telegram worker, which
// signs the links). Expired or tampered tokens read as null.
async function hmacKey(env) {
  return crypto.subtle.importKey("raw", new TextEncoder().encode(env.SESSION_KEY), { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"]);
}

async function sign(env, claim) {
  const body = b64url(new TextEncoder().encode(JSON.stringify(claim)));
  const sig = await crypto.subtle.sign("HMAC", await hmacKey(env), new TextEncoder().encode(body));
  return `${body}.${b64url(new Uint8Array(sig))}`;
}

async function readSigned(env, token) {
  try {
    const [body, sig] = String(token || "").split(".");
    if (!body || !sig) return null;
    const ok = await crypto.subtle.verify("HMAC", await hmacKey(env), unb64url(sig), new TextEncoder().encode(body));
    if (!ok) return null;
    const claim = JSON.parse(new TextDecoder().decode(unb64url(body)));
    return claim.exp > Date.now() ? claim : null;
  } catch {
    return null;
  }
}

function b64url(bytes) {
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function unb64url(s) {
  const bin = atob(s.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(s.length / 4) * 4, "="));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}

// ------------------------------------------------------------------ cookies and answers

// The session token of better-auth holds characters a cookie cannot (it is signed, base64): encoded here, decoded on reading.
function cookie(request, name) {
  const found = (request.headers.get("Cookie") || "").split(/;\s*/).find((c) => c.startsWith(`${name}=`));
  try { return found ? decodeURIComponent(found.slice(name.length + 1)) : ""; } catch { return ""; }
}
const kept = (name, value) => `${name}=${encodeURIComponent(value)}; Path=/; Max-Age=${DAYS * 86400}; HttpOnly; Secure; SameSite=Strict`;
const gone = (name) => `${name}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict`;

function cookies(headers, ...set) {
  const out = new Headers(headers);
  for (const c of set) out.append("Set-Cookie", c);
  return out;
}

const ANSWER = { "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer" };

function json(value, status = 200, ...set) {
  return Response.json(value, { status, headers: cookies(ANSWER, ...set) });
}

const problem = (status, error, ...set) => json({ error }, status, ...set);

function esc(s) {
  return String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
}

// The only page made here: the Telegram link's. Its form is sent with the page's own Origin (same-origin referrer policy).
function linkPage(message, status, inner = `<a href="/">Go to the sign-in page</a>`) {
  return new Response(`<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sign in to eDots</title><style>
:root{color-scheme:light dark}
body{margin:0;min-height:100vh;display:grid;place-items:center;background:light-dark(#f2f7f4,#0e1815);color:light-dark(#172622,#e4efea);font:16px/1.5 system-ui,sans-serif;padding:20px;box-sizing:border-box}
main{max-width:22rem}h1{font-size:1.5rem;margin:0 0 .5rem}p{margin:0 0 1.25rem;color:light-dark(#4c625a,#a9bdb4)}
button{min-height:48px;padding:0 1.5rem;border:0;border-radius:12px;background:light-dark(#007b57,#7dd9b3);color:light-dark(#fff,#0e1815);font:inherit;font-weight:600;cursor:pointer}
a{color:light-dark(#007b57,#7dd9b3)}
</style></head><body><main><h1>eDots</h1><p>${esc(message)}</p>${inner}</main></body></html>`, { status, headers: { ...ANSWER,
    "Content-Type": "text/html; charset=utf-8", "Referrer-Policy": "same-origin", "X-Frame-Options": "DENY",
    "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'" } });
}
