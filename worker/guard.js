// Small checks shared by the Telegram worker, the dashboard and the app API.

// The client's address as Cloudflare saw it ("unknown" outside Cloudflare).
export function clientIp(request) {
  return request.headers.get("CF-Connecting-IP") || "unknown";
}

// One more request under `key` in the current window of `seconds`; false once more than `limit` came in it.
// Counted in D1 (table request_limit, migration 0013) with one atomic upsert, so parallel requests cannot pass it.
export async function withinLimit(db, key, limit, seconds) {
  const span = seconds * 1000, now = Date.now(), slot = Math.floor(now / span);
  const row = await db.prepare(`INSERT INTO request_limit(key,slot,count,expires) VALUES(?,?,1,?)
    ON CONFLICT(key,slot) DO UPDATE SET count=count+1 RETURNING count`).bind(key, slot, (slot + 1) * span).first();
  if (row.count === 1) await db.prepare("DELETE FROM request_limit WHERE expires<?").bind(now).run();   // a new window: old ones go
  return row.count <= limit;
}

// SHA-256 of a text, hex: tokens are kept only as their hash.
export async function sha256Hex(text) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

// A phone's own id, which the eDots app makes from the device: the same after the app is installed again, so one phone
// stays one entry. Whoever holds it may take over that phone's entry, so it is kept only as its SHA-256 and never sent
// back. `code` is the short name people see for the phone; the app makes the same one (Device.kt). No id: null and "".
const CODE = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
export async function deviceOf(id) {
  if (typeof id !== "string" || !/^[0-9a-f]{32}$/.test(id)) return { hash: null, code: "" };
  const letters = (await sha256Hex("edots-code:" + id)).slice(0, 16).match(/../g).map((b) => CODE[parseInt(b, 16) & 31]).join("");
  return { hash: await sha256Hex(id), code: letters.slice(0, 4) + "-" + letters.slice(4) };
}

// A new random token (32 bytes, base64url).
export function newToken() {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

// Whether `given` is the secret `expected`, in a time that does not depend on where or whether they differ
// (both are hashed to 32 bytes first, so their lengths do not show either). An unset secret matches nothing.
export async function sameSecret(given, expected) {
  if (typeof given !== "string" || typeof expected !== "string" || !expected) return false;
  const hash = async (text) => new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
  const [a, b] = await Promise.all([hash(given), hash(expected)]);
  let differ = 0;
  for (let i = 0; i < a.length; i++) differ |= a[i] ^ b[i];
  return differ === 0;
}

// The request's "Authorization: Bearer <secret>" is `secret`.
export function hasBearer(request, secret) {
  const header = request.headers.get("Authorization") || "";
  return sameSecret(header.startsWith("Bearer ") ? header.slice(7) : "", secret);
}
