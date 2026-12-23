// The portal logins (docs/apps/portal-logins.md): how the login check found each one, how it is signed in again, and a new
// login that a person made in the portal's own sign-in window. Which logins a seller has and whose account each one is comes
// from the login check; how a portal is signed in to is the same for every seller and stands here. A cookie is only ever
// written, to the KV keys the workings read; no route gives one back.

const PARTNER = "https://partners.myntrainfo.com", PARTNER_API = "https://partnersapi.myntrainfo.com";
const ADS = "https://advertising.myntra.com", ADS_API = "https://spectrum-advertising-api.myntra.com";
const asks = (app) => ({ Accept: "application/json", "X-Requested-With": "XMLHttpRequest", "x-myntra-app-name": app, "x-myntra-knuth": "yes" });

// For the eDots add-on for Chrome and the eDots app: the sign-in page to open, the address whose cookies are the login, the
// names that must be there, and the portal's own answer to "who is signed in" (find: the first group is the seller's number).
const PARTNER_WINDOW = { open: `${PARTNER}/`, cookies: `${PARTNER_API}/`, need: ["erp.at", "erp.rt", "session"],
  who: { from: PARTNER, url: `${PARTNER_API}/api/boot/partners`, headers: asks("partners"), find: ['"sellerId":\\s*"?(\\d+)', '"partnerId":\\s*"?(\\d+)'] } };
const ADS_WINDOW = { open: `${ADS}/`, cookies: `${ADS_API}/`, need: ["erp.at", "erp.rt"],
  who: { from: ADS, url: `${ADS_API}/api/boot/mintadvantage`, headers: asks("mintadvantage"), find: ['"user":\\s*\\{\\s*"'] } };
const ADS_KEEP = ["erp.at", "erp.rt", "session", "_xsrf"];     // the rest belongs to Myntra's other sites (portals/myntra_ads.py)

// The logins eDots signs in to by itself, and the GitHub secrets that hold their ID and password.
const PASSWORDS = {
  omsguru: ["OMSGURU_EMAIL", "OMSGURU_PASSWORD", "OMSGURU_OTP"],
  ajio: ["AJIO_USERNAME", "AJIO_PASSWORD"],
  ajio_srm: ["SRM_USERNAME", "SRM_PASSWORD"],
  flipkart: ["FLIPKART_EMAIL", "FLIPKART_PASSWORD"],
  erp: ["ERP_USERNAME", "ERP_PASSWORD"],
};
const STATES = new Set(["ok", "soon", "ended", "unsure", "info"]);
const isObject = (v) => Boolean(v) && typeof v === "object" && !Array.isArray(v);
const cut = (v, max) => String(v ?? "").slice(0, max);

/** "Myntra MAIN" -> myntra, "Myntra DBCC" -> myntra_dbcc, "AJIO SRM" -> ajio_srm; "" for a name that gives none. */
export function loginId(name) {
  const id = String(name ?? "").trim().toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "");
  return id === "myntra_main" ? "myntra" : /^[a-z][a-z0-9_]{1,31}$/.test(id) ? id : "";
}

/** The KV key of a Myntra account's login: main -> myntra_session, dbcc -> myntra_session_dbcc; null for no account name. */
export const partnerKey = (account) => account === "main" ? "myntra_session" : /^(?!ads$|api$|main$)[a-z0-9]{2,20}$/.test(account) ? `myntra_session_${account}` : null;

/** How a login is made new: {window, key} by a person in the portal's own window, {secrets} by eDots with the saved ID and
    password, {} by itself or somewhere else (its `todo` says where). */
export function wayOf(id) {
  if (id === "myntra_ads") return { window: ADS_WINDOW, key: "myntra_ads_session" };
  const account = /^myntra(?:_([a-z0-9]+))?$/.exec(id), key = account && partnerKey(account[1] || "main");
  return key ? { window: PARTNER_WINDOW, key, perSeller: true } : PASSWORDS[id] ? { secrets: PASSWORDS[id] } : {};
}

/** A bot's save that would put an older login over a newer one: a person signed in while the run was going on. The cookie
    that lives longest says it: the older login's ends first. */
export function olderLogin(saved, given) {
  const ends = (v) => Math.max(0, ...(Array.isArray(v?.cookies) ? v.cookies : []).filter((c) => c?.name === "session" && c.expires > 0).map((c) => Number(c.expires)));
  return given?.source === "bot" && saved?.source === "window" && ends(given) > 0 && ends(given) < ends(saved) - 60;
}

// What the workings read (portals/myntra.py parse_session, portals/myntra_ads.py parse_cookies), or null: only cookies the
// portal's own address would get back, and all of those a login needs.
function sessionOf(way, given, now) {
  const host = new URL(way.window.cookies).hostname;
  const own = (Array.isArray(given) ? given.slice(0, 300) : []).filter((c) => {
    if (!isObject(c) || !/^[\w.\-]{1,128}$/.test(c.name) || typeof c.value !== "string" || !/^[^\x00-\x20\x7f;]{0,8192}$/.test(c.value)) return false;
    const domain = String(c.domain ?? "").toLowerCase().replace(/^\./, "");
    return domain.includes(".") && (host === domain || host.endsWith(`.${domain}`));
  });
  if (!way.window.need.every((name) => own.some((c) => c.name === name && c.value))) return null;
  const saved = { savedAt: new Date(now).toISOString(), source: "window" };
  if (!way.perSeller) return JSON.stringify({ ...saved, cookie: own.filter((c) => ADS_KEEP.includes(c.name)).map((c) => `${c.name}=${c.value}`).join("; ") });
  // only `session` says how long the login lasts; the portal renews the two others all day, their end is no warning
  return JSON.stringify({ ...saved, cookies: own.map((c) => ({ name: c.name, value: c.value, domain: c.domain, path: typeof c.path === "string" && c.path.startsWith("/") ? c.path.slice(0, 200) : "/",
    expires: c.name === "session" && Number(c.expires) > now / 1000 ? Math.floor(c.expires) : -1, httpOnly: c.httpOnly === true })) });
}

export function makeLogins({ db = "AGENT_DB", kv = "DASH", check, tell }) {
  const bad = (why, status = 400) => Response.json({ error: why }, { status });
  const rows = async (env) => (await env[db].prepare("SELECT * FROM portal_login ORDER BY position,name").all()).results;

  const shown = (r) => ({ id: r.id, name: r.name, state: r.state, detail: r.detail, todo: r.todo, checked: r.checked, connected: r.connected, by: r.connected_by });
  /** For the workspace: every login and its true state. */
  const states = async (env) => (await rows(env)).map(shown);
  /** For the Connections page: the same, and how each is signed in again. */
  const list = async (env) => (await rows(env)).map((r) => { const way = wayOf(r.id); return { ...shown(r), ...(way.window ? { window: way.window } : {}), ...(way.secrets ? { secrets: way.secrets } : {}) }; });

  // The login check's report. `full`: every portal was looked at, so a login it does not name is gone.
  async function report(env, logins, full, groups) {
    const now = Date.now(), statements = [];
    for (const [position, l] of logins.entries()) {
      const state = STATES.has(l.state) ? l.state : "unsure", detail = cut(l.detail, 1000), todo = cut(l.todo, 900), all = groups(l.name);
      if (all.length > 1) {          // the whole portal could not be checked: each of its accounts keeps its name
        for (const id of all) statements.push(env[db].prepare("UPDATE portal_login SET state=?,detail=?,todo=?,checked=? WHERE id=?").bind(state, detail, todo, now, id));
        continue;
      }
      const id = loginId(l.name);
      if (!id) continue;
      statements.push(env[db].prepare(`INSERT INTO portal_login(id,name,state,detail,todo,seller,position,checked) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
        ON CONFLICT(id) DO UPDATE SET name=excluded.name,state=excluded.state,detail=excluded.detail,todo=excluded.todo,checked=excluded.checked,
        seller=CASE excluded.seller WHEN '' THEN seller ELSE excluded.seller END,position=CASE ?9 WHEN 1 THEN excluded.position ELSE position END`)
        .bind(id, cut(l.name, 80), state, detail, todo, /^\d{1,12}$/.test(String(l.seller ?? "")) ? String(l.seller) : "", full ? position : 999, now, full ? 1 : 0));
    }
    if (full && statements.length) statements.push(env[db].prepare("DELETE FROM portal_login WHERE checked<?").bind(now));
    if (statements.length) await env[db].batch(statements);
  }

  // Looks at one login again, together with every other one a person signed in to since it was looked at (GitHub keeps only
  // the newest waiting run, so an earlier one may never start). null: this login is not known.
  async function look(env, id) {
    const all = await rows(env), one = all.find((r) => r.id === id);
    if (!one && id !== "all") return null;
    const names = id === "all" ? [] : [one, ...all.filter((r) => r !== one && r.connected > r.checked)].map((r) => r.name.toLowerCase());
    await check(env, names.length ? { only: names.join(",") } : {});
    return Response.json({ started: true });
  }

  // A person signed in to the portal in its own window (the add-on or the phone app read the cookies there): saved as the
  // workings read it, for the account it really is, and looked at right away.
  async function signedIn(env, id, body) {
    const way = wayOf(id), all = await rows(env), asked = all.find((r) => r.id === id);
    if (!asked || !way.window) return bad("This login is not made in a sign-in window.", 404);
    const now = Date.now(), text = sessionOf(way, body.cookies, now), seller = String(body.seller ?? "");
    if (!text) return bad("The sign-in was not complete: the portal gave no login. Try again.");
    let login = asked;
    if (way.perSeller) {
      if (!/^\d{1,12}$/.test(seller)) return bad("The portal did not say who signed in. Try again.");
      login = all.find((r) => r.seller === seller && wayOf(r.id).perSeller);
      if (!login) return bad(all.some((r) => r.seller) ? `This is seller ${seller}, and eDots has no account with that number. Nothing was saved.`
        : "eDots does not know yet which account has which seller number. Press Check all, wait a minute, then try again.", 409);
    }
    if (text.length > 100_000) return bad("too large", 413);
    await env[kv].put(wayOf(login.id).key, text);
    const by = cut(body.by, 80);
    await env[db].prepare("UPDATE portal_login SET connected=?,connected_by=? WHERE id=?").bind(now, by, login.id).run();
    await tell?.(env, login.name, by).catch(() => {});                         // a chat that cannot be reached changes nothing here
    const checking = await look(env, login.id).then(() => true, () => false);
    return Response.json({ id: login.id, name: login.name, seller, checking });
  }

  return { states, list, report, look, signedIn };
}
