// GitHub for the Telegram worker: every call to its API, and the repository's secrets and variables, which the owner changes
// on the dashboard (Settings > GitHub keys, docs/apps/dashboard.md).
//
// A secret's value comes sealed from the owner's browser with GitHub's own key: only GitHub can open it, so nothing here can
// read, log or keep it. Only the names of settings.json can be written (generated from .env.example and the workflows).
import { ControlError } from "./control.js";

const fail = (status, message) => { throw new ControlError(status, message); };
const SEALED = /^[A-Za-z0-9+/]{64,}={0,2}$/;
const RIGHTS = "Secrets: Read and write\", \"Variables: Read and write\" and \"Actions: Read and write";
const NEEDS = `The GitHub token eDots works with may not do this. It needs \"${RIGHTS}\" for this repository.`;

const b64 = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes))), unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
// the same way as the model keys (services/app_api/src/keys.ts)
const keyOf = async (secret) => crypto.subtle.importKey("raw", await crypto.subtle.digest("SHA-256", new TextEncoder().encode(secret)), "AES-GCM", false, ["encrypt", "decrypt"]);

/** github(env, path, init) with the token the owner saved on the dashboard, else the worker's own secret GITHUB_TOKEN. */
export function makeGithub({ userAgent, db = "AGENT_DB" }) {
  let kept = { at: 0, token: null };
  async function saved(env) {
    if (Date.now() - kept.at < 30_000) return kept.token;
    let token = null;
    try {
      const row = env.KEYS_SECRET ? await env[db].prepare("SELECT iv,ciphertext FROM github_token WHERE id=1").first() : null;
      if (row) token = new TextDecoder().decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv: unb64(row.iv) }, await keyOf(env.KEYS_SECRET), unb64(row.ciphertext)));
    } catch (e) { console.log(`saved GitHub token not read: ${e && e.message || e}`); }
    kept = { at: Date.now(), token };
    return token;
  }
  const call = (token, path, init) => fetch(`https://api.github.com${path}`, { ...init,
    headers: { Authorization: `Bearer ${token}`, Accept: "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28", "User-Agent": userAgent } });
  async function github(env, path, init = {}) {
    const token = await saved(env), res = await call(token || env.GITHUB_TOKEN, path, init);
    // a saved token that ran out: GitHub did nothing with it, so the worker's own may try
    return token && env.GITHUB_TOKEN && res.status === 401 ? call(env.GITHUB_TOKEN, path, init) : res;
  }
  github.as = call;
  github.forget = () => { kept = { at: 0, token: null }; };
  return github;
}

export function makeRepository({ repo, github, settings, database }) {
  const known = new Map(settings.groups.flatMap((g) => g.names).map((n) => [n.name, n])), at = `/repos/${repo}`;
  const refused = (r) => r.status === 403 || r.status === 404 || r.status === 401;
  const busy = (r) => fail(502, `GitHub did not answer (${r.status}). Try again in a minute.`);

  // GitHub answers a list in pages of at most 100 (secrets) or 30 (variables)
  async function all(env, what, size) {
    const out = [];
    for (let page = 1; page <= 10; page++) {
      const r = await github(env, `${at}/actions/${what}?per_page=${size}&page=${page}`);
      if (refused(r)) return null;
      if (!r.ok) busy(r);
      const part = await r.json(), list = part[what] || [];
      out.push(...list);
      if (!list.length || out.length >= part.total_count) return out;
    }
    return out;
  }

  /** Every name with its words, whether GitHub has it and since when; a variable with its value, a secret never. */
  async function list(env) {
    const [secrets, variables, key, own] = await Promise.all([all(env, "secrets", 100), all(env, "variables", 30), github(env, `${at}/actions/secrets/public-key`),
      database(env).prepare("SELECT g.last4,g.saved_at,u.name FROM github_token g LEFT JOIN user u ON u.id=g.saved_by WHERE g.id=1").first()]);
    const bySecret = new Map((secrets || []).map((s) => [s.name, s])), byVariable = new Map((variables || []).map((v) => [v.name, v]));
    const state = (n) => {
      const v = byVariable.get(n.name), s = bySecret.get(n.name), readable = n.secret ? secrets : variables;
      if (!readable) return { set: null };                                    // not known, never "not set"
      const one = n.secret ? s : v;
      return { set: Boolean(one), ...(one ? { changed: Date.parse(one.updated_at) || 0 } : {}), ...(one && !n.secret ? { value: one.value } : {}) };
    };
    return {
      groups: settings.groups.map((g) => ({ title: g.title, names: g.names.map(({ used, ...n }) => ({ ...n, used: used.map((i) => settings.workings[i]), ...state(n) })) })),
      unused: [...bySecret.keys(), ...byVariable.keys()].filter((n) => !known.has(n)).sort(),
      key: key.ok ? await key.json().then((k) => ({ id: k.key_id, key: k.key })) : null,
      refused: [!secrets && "secrets", !variables && "variables"].filter(Boolean),
      token: own ? { last4: own.last4, saved: own.saved_at, by: own.name || "" } : null,
    };
  }

  /** What is wrong with a request, before anything is sent. Never repeats the value. */
  function check(operation, args) {
    if (operation === "github.list") return;
    if (operation === "github.token") {
      if (typeof args.token !== "string" || args.token && !/^[\w-]{20,300}$/.test(args.token)) fail(400, "This is not a GitHub token. Copy it again.");
      return;
    }
    const one = known.get(args.name);
    if (!one || one.secret !== (operation === "github.secret")) fail(400, "Choose a name from the list.");
    if (operation === "github.secret") {
      if (typeof args.sealed !== "string" || !SEALED.test(args.sealed) || typeof args.keyId !== "string" || !/^[\w-]{1,64}$/.test(args.keyId)) fail(400, "The value did not arrive sealed. Reload the page and try again.");
      return;
    }
    if (typeof args.value !== "string" || args.value.length > 10_000 || /[\x00-\x08\x0b-\x1f]/.test(args.value)) fail(400, "This value cannot be saved.");
    if (args.value && one.choices && !one.choices.some((c) => c.value === args.value)) fail(400, "Choose one of the listed values.");
  }

  async function run(env, who, operation, args) {
    if (operation === "github.list") return list(env);
    if (operation === "github.token") return token(env, who, args.token);
    if (operation === "github.secret") {
      const r = await github(env, `${at}/actions/secrets/${args.name}`, { method: "PUT", body: JSON.stringify({ encrypted_value: args.sealed, key_id: args.keyId }) });
      if (refused(r)) fail(403, NEEDS);
      if (r.status === 422) fail(409, "GitHub has changed its key since this page was opened. Reload the page and try again.");
      if (!r.ok) busy(r);
      return { saved: true, name: args.name };
    }
    const path = `${at}/actions/variables/${args.name}`, body = JSON.stringify({ name: args.name, value: args.value });
    if (!args.value) {                                                         // back to the usual value
      const r = await github(env, path, { method: "DELETE" });
      if (r.status === 403 || r.status === 401) fail(403, NEEDS);
      if (!r.ok && r.status !== 404) busy(r);
      return { saved: true, name: args.name };
    }
    let r = await github(env, path, { method: "PATCH", body });
    if (r.status === 404) r = await github(env, `${at}/actions/variables`, { method: "POST", body });
    if (refused(r)) fail(403, NEEDS);
    if (!r.ok) busy(r);
    return { saved: true, name: args.name };
  }

  // A new token is tried before it is kept: each question below can change nothing (a name, a value or a branch that cannot
  // be), but GitHub answers 403 to a token without the right. "" goes back to the worker's own token.
  async function token(env, who, value) {
    if (!value) {
      await database(env).prepare("DELETE FROM github_token WHERE id=1").run();
      github.forget();
      return { saved: true };
    }
    if (!env.KEYS_SECRET || env.KEYS_SECRET.length < 32) fail(503, "Key storage is not set up.");
    const ask = (path, method, body) => github.as(value, `${at}${path}`, { method, ...(body ? { body: JSON.stringify(body) } : {}) });
    const [me, secrets, variables, actions] = await Promise.all([ask("", "GET"), ask("/actions/secrets/EDOTS_TRY", "PUT", { encrypted_value: "", key_id: "" }),
      ask("/actions/variables/EDOTS_TRY", "PATCH", { value: "" }), ask("/actions/workflows/tests.yml/dispatches", "POST", { ref: "edots-no-such-branch" })]);
    if (me.status === 401) fail(400, "GitHub does not accept this token. Copy it again, or make a new one.");
    if (!me.ok) fail(400, "This token does not reach the repository. Choose the repository when you make the token.");
    // 404 is a no as well, except for a variable that is not there
    const lacks = [secrets.status !== 422 && secrets.status !== 400 && "Secrets", ![404, 422, 400].includes(variables.status) && "Variables", actions.status !== 422 && "Actions"].filter(Boolean);
    if (lacks.length) fail(400, `This token still lacks: ${lacks.map((l) => `${l} (Read and write)`).join(", ")}. Add that on GitHub and save it here again.`);
    const iv = crypto.getRandomValues(new Uint8Array(12)), sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await keyOf(env.KEYS_SECRET), new TextEncoder().encode(value));
    await database(env).prepare(`INSERT INTO github_token(id,iv,ciphertext,last4,saved_at,saved_by) VALUES(1,?,?,?,?,?) ON CONFLICT(id)
      DO UPDATE SET iv=excluded.iv,ciphertext=excluded.ciphertext,last4=excluded.last4,saved_at=excluded.saved_at,saved_by=excluded.saved_by`)
      .bind(b64(iv), b64(sealed), value.slice(-4), Date.now(), who.id).run();
    github.forget();
    return { saved: true };
  }
  return { check, run };
}
