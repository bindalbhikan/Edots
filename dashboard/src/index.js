// The eDots dashboard (docs/apps/dashboard.md). The page itself is built by Vite from web/ into dist/ and served as
// static files; this worker is its sign-in, the workings' numbers, and the way to the app API.
//
// Two ways in:
//   * the eDots app's username and password. The session token stays in an HttpOnly cookie, so no script on the page can
//     read it, and every request goes to the app API (service binding API) as that person. Their role is checked there;
//     nothing is decided here.
//   * "Numbers only" of /dashboard in Telegram: a link that works once, for 10 minutes. It shows the numbers and nothing
//     else, for 30 days, while its chat may use the bot. The Telegram worker decides that (service binding BOT); this
//     worker has no secret of its own.

import { clientIp } from "../../worker/guard.js";
import { zip } from "./zip.js";

// The numbers the workings push to the Telegram worker (its DASH_KEYS), read here from the same KV namespace.
const KEYS = ["brief", "day", "stock", "flipkart_tat", "myntra_tat", "listings", "labels", "deadstock", "reorder", "run_reorder", "myntra_payment",
              "sale", "sale_today", "vms", "vms_erp", "ajio_tat", "ajio_spf",
              "order_recon", "run_order_recon", "returns", "returns_year", "myntra_spf", "ajio_ads", "myntra_ads", "recon_myntra", "recon_flipkart", "recon_ajio", "fee_myntra", "fee_flipkart", "fee_ajio",
              "run_sale", "run_vms", "run_ajio_tat", "run_ajio_spf", "run_returns", "run_myntra_spf", "run_ajio_ads", "run_myntra_ads",
              "notices", "run_notices", "gst", "run_gst",
              "return_recon", "run_return_recon", "bank_match", "run_bank_match", "claims_due", "run_claims_due",
              "orders_master_myntra", "orders_master_flipkart", "orders_master_ajio", "run_orders_master"];
const PERSON = "__Host-edots", LINK = "bd_session", DAYS = 30;

// What the page may ask of the app API. Everything else (first setup, releases, internal routes) stays out of reach.
const ID = "[0-9a-f-]{36}", CONNECTION = "/api/edots/connectors/[a-z][a-z0-9_]{1,31}";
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
  [`/api/admin/phones/${ID}`]: "PATCH DELETE",
  "/api/admin/phone-agents": "GET POST",
  [`/api/admin/phone-agents/${ID}`]: "DELETE",
  "/api/edots/connectors": "GET",
  [CONNECTION]: "PUT DELETE",
  [`${CONNECTION}/secret`]: "PUT",
  [`${CONNECTION}/(check|oauth|session)`]: "POST",
  "/api/auth/change-password": "POST",
}).map(([path, methods]) => [new RegExp(`^${path}$`), methods.split(" ")]);

export default {
  async fetch(request, env) {
    const url = new URL(request.url), path = url.pathname;
    try {
      if (path === "/login") return await linkLogin(request, env, url);
      if (path === "/logout") return new Response(null, { status: 303, headers: cookies({ Location: "/" }, gone(PERSON), gone(LINK)) });
      if (path === "/app" || path === "/api/app") return await phoneApp(request, env, path);
      if (path === "/connect.zip") return await addon(request, env, url);
      if (path.startsWith("/assets/")) return await asset(request, env);
      if (!path.startsWith("/api/")) return env.ASSETS ? await env.ASSETS.fetch(request) : problem(404, "Not found.");
      // a change comes only from this page itself: the cookie is SameSite=Strict, and the browser names where it came from
      if (request.method !== "GET" && request.headers.get("Origin") !== url.origin) return problem(403, "This request did not come from the dashboard.");
      if (path === "/api/session") return await session(request, env);
      if (path === "/api/account") return await account(request, env);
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

// The phone app, for anyone who has the address: /app is always the newest build, /api/app says which one that is (the app
// compares it with its own). It is the same file the app API publishes; its hash and size let the phone check what it got.
async function phoneApp(request, env, path) {
  if (!["GET", "HEAD"].includes(request.method)) return problem(405, "Not allowed.");
  const newest = env.API ? await ask(request, env, "/api/releases/latest?platform=android") : null;
  if (!newest?.ok) return problem(newest?.status === 404 ? 404 : 503, "The app cannot be downloaded right now. Try again in a minute.");
  const { version, build, size, sha256, published, objectKey } = await newest.json();
  if (path === "/api/app") return json({ version, build, size, sha256, published });
  // no time limit here: on a slow connection the download takes minutes
  const file = await env.API.fetch(`https://app-api.internal/api/releases/files/${objectKey}`, { method: request.method, headers: { "CF-Connecting-IP": clientIp(request) } });
  if (!file.ok) return problem(file.status, file.status === 429 ? "Too many downloads from this connection. Try again in an hour." : "The app cannot be downloaded right now. Try again in a minute.");
  return new Response(file.body, { headers: { "Content-Type": "application/vnd.android.package-archive", "Content-Length": String(size), "Content-Disposition": 'attachment; filename="eDots.apk"', "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" } });
}

// The eDots add-on for Chrome (web/public/connect/, docs/apps/portal-logins.md), for whoever has the address: the same files
// for everyone, and it answers only the page at the address it was downloaded from.
const ADDON = ["manifest.json", "background.js", "icon-16.png", "icon-48.png", "icon-128.png"];
async function addon(request, env, url) {
  if (!["GET", "HEAD"].includes(request.method)) return problem(405, "Not allowed.");
  const files = {};
  for (const name of ADDON) {
    const file = env.ASSETS ? await env.ASSETS.fetch(new Request(`${url.origin}/connect/${name}`)) : null;
    if (!file?.ok) return problem(503, "The add-on cannot be downloaded right now. Try again in a minute.");
    files[name] = new Uint8Array(await file.arrayBuffer());
  }
  const manifest = JSON.parse(new TextDecoder().decode(files["manifest.json"]));
  manifest.externally_connectable.matches = [`${url.origin}/*`];
  files["manifest.json"] = new TextEncoder().encode(JSON.stringify(manifest, null, 2));
  return new Response(zip(files), { headers: { ...ANSWER, "Content-Type": "application/zip", "Content-Disposition": 'attachment; filename="eDots-Connect.zip"' } });
}

/** A script, style or font of the page. While a new version spreads, a Cloudflare server may not have the file yet and
    answers with index.html; kept by the browser for a year, that was a blank page (24 Dec 2026). So: not found, not kept. */
async function asset(request, env) {
  const file = env.ASSETS ? await env.ASSETS.fetch(request) : null;
  return file && !/^text\/html/i.test(file.headers.get("Content-Type") || "") ? file : problem(404, "Not found.");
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
    return await fromLink(request, env) ? json({ link: true }, 200, ...old) : problem(401, "Sign in to continue.", ...old);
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

// GET: whether eDots still needs its first administrator. POST {name, username, password}: ask for an account, which waits for a
// role; with {code}, the setup code: make the first administrator. The app API checks and counts all of it.
async function account(request, env) {
  if (!env.API) return problem(503, "The dashboard is not connected to the app API.");
  if (request.method === "GET") {
    const r = await ask(request, env, "/api/setup");
    return r.ok ? json({ needed: Boolean((await r.json()).needed) }) : problem(502, "The app API did not answer. Try again.");
  }
  if (request.method !== "POST") return problem(405, "Not allowed.");
  const { name, username, password, code } = await request.json().catch(() => ({}));
  if (![name, username, password].every((x) => typeof x === "string" && x && x.length <= 128)) return problem(400, "Fill in your name, a username and a password.");
  const made = await ask(request, env, code === undefined ? "/api/auth/sign-up/email" : "/api/setup", { method: "POST", body: JSON.stringify({ name, username, password, ...(code === undefined ? {} : { code }) }) });
  const said = await made.json().catch(() => ({}));
  return made.ok ? json({ made: true }, 201) : problem(made.status, made.status === 429 ? "Too many tries. Wait an hour, then try again." : said.error || said.message || "The account was not made.");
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
  if (!allowed && !await fromLink(request, env)) return problem(401, "Sign in to continue.");
  const values = await Promise.all(KEYS.map((k) => env.DASH.get(k, "json")));
  return json(Object.fromEntries(KEYS.map((k, i) => [k, values[i]])));
}

// ------------------------------------------------------------------ the Telegram link

// What a link, or the session made from it, is worth now. The Telegram worker made it and answers for it (worker/link.js):
// the key, the list of chats and the one use of each link are there only.
async function link(env, token, open = false) {
  if (!token || token.length > 2000 || !env.BOT) return {};
  const r = await env.BOT.fetch("https://bot.internal/api/link", { method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ token, open }), signal: AbortSignal.timeout(15000) });
  if (!r.ok) throw new Error(`the Telegram worker answered ${r.status}`);
  return r.json();
}

const fromLink = async (request, env) => (await link(env, cookie(request, LINK))).kind === "session";

// GET /login?t=<token>: a page with a Continue button (what fetches link previews never presses it). POST: uses the link up.
async function linkLogin(request, env, url) {
  const over = (what) => linkPage(`This sign-in link ${what}. Ask the bot for a new one with /dashboard, or sign in with your eDots username.`, 401);
  try {
    if (request.method === "GET") {
      const t = url.searchParams.get("t") || "";
      if ((await link(env, t)).kind !== "login") return over("has expired");
      return linkPage("Open the numbers on this device. Changes need your eDots username.", 200,
        `<form method="post" action="/login"><input type="hidden" name="t" value="${esc(t)}"><button type="submit">Continue</button></form>`);
    }
    if (request.method !== "POST") return problem(405, "Not allowed.");
    const from = request.headers.get("Origin");
    if (from && from !== url.origin) return problem(403, "This request did not come from the dashboard.");
    const { session, used } = await link(env, String((await request.formData()).get("t") || ""), true);
    if (!session) return over(used ? "was already used" : "has expired");
    return new Response(null, { status: 303, headers: cookies({ Location: "/" }, kept(LINK, session)) });
  } catch (error) {
    console.log(`login link: ${error?.message || error}`);
    return linkPage("The link could not be checked just now. Try again in a minute, or sign in with your eDots username.", 502);
  }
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
