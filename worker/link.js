// The dashboard's Telegram links ("Numbers only" of /dashboard), docs/apps/dashboard.md. Everything about them is here, in the
// Telegram worker: the key that signs them (SESSION_KEY), the chats that may use them, the one use of each (D1). The dashboard
// has no key and no list of its own, which could go missing or differ (it did, until 23 Dec 2026): it asks, over its service
// binding BOT.
//
//   POST /api/link {token}               what a token is worth now: {kind: "login"}, {kind: "session"} or {kind: null}
//   POST /api/link {token, open: true}   uses a link up: {session: <token for the visitor's cookie>}, {used: true} or {kind: null}
//
// A token proves itself, so the route needs no other secret: base64url(JSON) "." base64url(HMAC-SHA256).
const MINUTES = 10, DAYS = 30;

// A new link's token: works once, for 10 minutes.
export function newLink(env, chat) {
  return sign(env, { kind: "login", chat: String(chat), nonce: crypto.randomUUID(), exp: Date.now() + MINUTES * 60000 });
}

export async function answerLink(request, env, allowed) {
  if (!env.SESSION_KEY) return Response.json({ error: "SESSION_KEY is not set." }, { status: 503 });
  const { token, open } = await request.json().catch(() => ({}));
  const claim = await read(env, token);
  const kind = claim && allowed(claim.chat) ? claim.kind : null;   // a chat taken off the list is out at once
  if (!open) return Response.json({ kind });
  if (kind !== "login") return Response.json({ kind: null });
  // one INSERT claims the link: of two taps at the same moment only one gets a row back
  const first = await env.AGENT_DB.prepare("INSERT INTO dashboard_login(nonce,expires) VALUES(?,?) ON CONFLICT(nonce) DO NOTHING RETURNING nonce")
    .bind(String(claim.nonce), claim.exp).first();
  if (!first) return Response.json({ used: true });
  await env.AGENT_DB.prepare("DELETE FROM dashboard_login WHERE expires<?").bind(Date.now()).run();
  return Response.json({ session: await sign(env, { kind: "session", chat: claim.chat, exp: Date.now() + DAYS * 86400000 }) });
}

const key = (env) => crypto.subtle.importKey("raw", new TextEncoder().encode(env.SESSION_KEY), { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"]);

async function sign(env, claim) {
  const body = b64url(new TextEncoder().encode(JSON.stringify(claim)));
  return `${body}.${b64url(new Uint8Array(await crypto.subtle.sign("HMAC", await key(env), new TextEncoder().encode(body))))}`;
}

// What a token says; null when it is not one of ours, was changed or is over.
async function read(env, token) {
  try {
    const [body, sig] = String(token || "").split(".");
    if (!body || !sig || !await crypto.subtle.verify("HMAC", await key(env), unb64url(sig), new TextEncoder().encode(body))) return null;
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
