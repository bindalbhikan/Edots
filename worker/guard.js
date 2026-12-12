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

// A new random token (32 bytes, base64url).
export function newToken() {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
