// eDots routes for the Telegram worker: the multi-agent harness's task board, router settings and logs in D1
// (tables edots_* of services/app_api/migrations/0016_edots.sql). The Rust agent calls them through
// edots/crates/edots-core/src/worker.rs (WorkerStore); the app API calls them through the worker's service binding.
// Every route needs the bearer token (DASHBOARD_TOKEN, the same one the Python agent uses).
//
//   POST   /api/edots/tasks              a new task (Task JSON)                                 -> {ok}
//   PUT    /api/edots/tasks/<id>         the task's title, status, result, tokens, cost (upsert) -> {ok}
//   GET    /api/edots/tasks/<id>         the task page                -> {task, steps, runs, approvals} | 404
//   GET    /api/edots/tasks?status=&limit=   tasks, newest first (status "" = all, limit 1..200, 50) -> {tasks}
//   POST   /api/edots/steps              one step of a task (text cut to 8000; steps older than 30 days go) -> {ok}
//   PUT    /api/edots/runs/<id>          a runner started for a task (upsert)                    -> {ok}
//   PUT    /api/edots/approvals/<id>     an approval tied to a task (upsert)                     -> {ok}
//   GET    /api/edots/approvals?status=  approvals (status "" = all)                             -> {approvals}
//   GET    /api/edots/rules              the owner's standing rules (no route writes them here)  -> {rules}
//   GET    /api/edots/profiles           agent profiles the owner added or edited                -> {profiles}
//   PUT    /api/edots/profiles/<name>    one agent profile; with `revision` saved only over that revision
//                                        (0: none saved) -> {ok, revision}; else 409 {error, revision: current}
//   DELETE /api/edots/profiles/<name>    an agent profile the owner added                        -> {ok} | 404
//   POST   /api/edots/mcp/tokens         {client, scopes} -> {token} (shown once; only its hash is kept)
//   GET    /api/edots/mcp/tokens         the MCP clients and their scopes (no token)
//   POST   /api/edots/mcp/revoke         {client} -> {revoked}: that client's tokens stop working
//   GET    /api/edots/recipes            saved recipes (name, about, steps)                       -> {recipes}
//   PUT    /api/edots/recipes/<name>     one recipe (a job that worked, saved by name)            -> {ok}
//   DELETE /api/edots/recipes/<name>     one recipe                                              -> {ok} | 404
//   GET    /api/edots/priority/<tier>    the owner's provider order        -> {priority: {tier, providers, revision} | null}
//   PUT    /api/edots/priority/<tier>    {tier, providers, revision}: saved only when revision is the saved one
//                                        (0 when none is saved) -> {revision}; else 409 {error, revision: current}
//   DELETE /api/edots/priority/<tier>    back to the default order                               -> {ok}
//   POST   /api/edots/calls              one model call (LlmCall JSON)                           -> {ok}
//   GET    /api/edots/spent              US$ spent on model calls since the start of today, India time -> {usd}
//   POST   /api/edots/quota              {key, limit}: takes one unit of today's counter (India day) -> {ok: bool}
//   POST   /api/edots/mcp/verify         {hash}: an MCP token's client and scopes                -> {client, scopes} | 404
//
// Use: const edots = makeEdots({ token: (env) => env.DASHBOARD_TOKEN, db: "AGENT_DB" });
//      edots.route(request, env, path) -> Promise<Response> | null (null: not an /api/edots/ path)

import { hasBearer, sha256Hex } from "./guard.js";

const TASK_STATUS = new Set(["working", "waiting_you", "waiting_run", "done", "failed", "stopped"]);
const SOURCES = new Set(["telegram", "app", "schedule", "mcp", "cli"]);
const STEP_KINDS = new Set(["plan", "thought", "tool_call", "tool_result", "report", "check", "answer", "error"]);
const APPROVAL_STATUS = new Set(["pending", "approved", "rejected", "expired"]);
const TIERS = new Set(["tiny", "fast", "smart", "strong"]);
export const PROVIDERS = new Set(["groq", "google", "openrouter", "cloudflare", "nvidia", "deepseek", "openai",
                                  "anthropic", "local"]);
const ID = /^[A-Za-z0-9_.:-]{1,128}$/;
const PROFILE_NAME = /^[a-z][a-z0-9_]{1,31}$/;
const IST_MS = 330 * 60 * 1000;          // India is UTC+5:30, no daylight saving

export function makeEdots({
  token = (env) => env.DASHBOARD_TOKEN,  // bearer token the agents send
  db = "AGENT_DB",                       // D1 binding name
  bodyLimit = 100_000,                   // characters of a JSON body
  stepKeepDays = 30,                     // steps older than this are removed now and then
  callKeepDays = 90,                     // model call rows older than this are removed now and then
  trimChance = 0.01,                     // share of writes that also remove old rows
  mcpDailyCalls = 200,                   // calls one MCP client token may make in an IST day
} = {}) {
  const bad = (why, status = 400) => Response.json({ error: why }, { status });
  const ok = () => Response.json({ ok: true });

  async function jsonBody(request) {
    const text = await request.text();
    if (text.length > bodyLimit) throw bad("too large", 413);
    try {
      const value = JSON.parse(text);
      if (value && typeof value === "object" && !Array.isArray(value)) return value;
    } catch { /* below */ }
    throw bad("not JSON");
  }

  // a string cut to `max` characters, never inside a surrogate pair; anything else becomes ""
  const str = (v, max) => {
    if (typeof v !== "string") return "";
    if (v.length <= max) return v;
    let end = max;
    if (/[\uD800-\uDBFF]/.test(v[end - 1])) end -= 1;
    return v.slice(0, end);
  };
  // a whole number in [min, max]; `fallback` when it is not a finite number
  const int = (v, fallback, min = 0, max = Number.MAX_SAFE_INTEGER) => {
    const n = typeof v === "number" ? v : typeof v === "string" && v.trim() ? Number(v) : NaN;
    return Number.isFinite(n) ? Math.min(Math.max(Math.trunc(n), min), max) : fallback;
  };
  const money = (v) => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.min(v, 1e9) : 0);
  // JSON kept as TEXT; refused when it is too long to keep whole
  const jsonText = (v, max = 20_000) => {
    const text = JSON.stringify(v === undefined ? null : v);
    if (text.length > max) throw bad("inputs too large");
    return text;
  };
  const parse = (text, fallback) => {
    try { return JSON.parse(text); } catch { return fallback; }
  };
  const segment = (raw) => {
    try { return decodeURIComponent(raw); } catch { return null; }
  };
  const stringList = (v, maxItems = 50, maxLength = 80) => {
    if (v === undefined || v === null) return [];
    if (!Array.isArray(v) || v.length > maxItems || !v.every((s) => typeof s === "string" && s.length >= 1 && s.length <= maxLength)) {
      return null;
    }
    return [...new Set(v)];
  };

  const nowSec = () => Math.floor(Date.now() / 1000);
  const istDay = (ms = Date.now()) => new Date(ms + IST_MS).toISOString().slice(0, 10);
  // unix seconds of today's 00:00 in India
  const istDayStart = () => Math.floor((Date.now() + IST_MS) / 86_400_000) * 86_400 - IST_MS / 1000;
  const trimNow = () => Math.random() < trimChance;

  // ---- tasks ----

  function taskRow(t, id) {
    if (!ID.test(id)) throw bad("bad task id");
    if (!SOURCES.has(t.source)) throw bad("bad source");
    if (!TASK_STATUS.has(t.status)) throw bad("bad status");
    const now = nowSec();
    return {
      id, title: str(t.title, 300), source: t.source, chat: str(t.chat, 128), status: t.status,
      created: int(t.created, now), updated: int(t.updated, now), result: str(t.result, 20_000),
      tokens: int(t.tokens, 0), cost_usd: money(t.cost_usd),
    };
  }

  const UPSERT_TASK = `INSERT INTO edots_task(id,title,source,chat,status,created,updated,result,tokens,cost_usd)
    VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET title=excluded.title,status=excluded.status,
    updated=excluded.updated,result=excluded.result,tokens=excluded.tokens,cost_usd=excluded.cost_usd`;

  async function putTask(env, t) {
    await env[db].prepare(UPSERT_TASK).bind(t.id, t.title, t.source, t.chat, t.status, t.created, t.updated,
      t.result, t.tokens, t.cost_usd).run();
    return ok();
  }

  const task = (r) => ({
    id: r.id, title: r.title ?? "", source: r.source, chat: r.chat ?? "", status: r.status,
    created: r.created, updated: r.updated, result: r.result ?? "", tokens: r.tokens ?? 0, cost_usd: r.cost_usd ?? 0,
  });
  const run = (r) => ({
    id: r.id, task_id: r.task_id, action: r.action, workflow: r.workflow ?? "", inputs: parse(r.inputs, null),
    github_run_id: r.github_run_id ?? null, status: r.status, started: r.started, finished: r.finished ?? null,
  });
  const approval = (r) => ({
    id: r.id, task_id: r.task_id, action: r.action, inputs: parse(r.inputs, null), summary: r.summary ?? "",
    status: r.status, expires: r.expires,
  });

  async function taskPage(env, id) {
    if (!ID.test(id)) return bad("not found", 404);
    const row = await env[db].prepare(
      "SELECT id,title,source,chat,status,created,updated,result,tokens,cost_usd FROM edots_task WHERE id=?").bind(id).first();
    if (!row) return bad("not found", 404);
    const [steps, runs, approvals] = await env[db].batch([
      env[db].prepare("SELECT task_id,agent,kind,text,at FROM edots_step WHERE task_id=? ORDER BY id DESC LIMIT 1000").bind(id),
      env[db].prepare(`SELECT id,task_id,action,workflow,inputs,github_run_id,status,started,finished FROM edots_run
        WHERE task_id=? ORDER BY started,id`).bind(id),
      env[db].prepare("SELECT id,task_id,action,inputs,summary,status,expires FROM edots_approval WHERE task_id=? ORDER BY expires,id").bind(id),
    ]);
    return Response.json({
      task: task(row),
      steps: steps.results.reverse(),
      runs: runs.results.map(run),
      approvals: approvals.results.map(approval),
    });
  }

  async function listTasks(env, url) {
    const status = url.searchParams.get("status") || "";
    if (status && !TASK_STATUS.has(status)) return bad("bad status");
    const limit = int(url.searchParams.get("limit"), 50, 1, 200);
    const cols = "id,title,source,chat,status,created,updated,result,tokens,cost_usd";
    const stmt = status
      ? env[db].prepare(`SELECT ${cols} FROM edots_task WHERE status=? ORDER BY updated DESC,id DESC LIMIT ?`).bind(status, limit)
      : env[db].prepare(`SELECT ${cols} FROM edots_task ORDER BY updated DESC,id DESC LIMIT ?`).bind(limit);
    const { results } = await stmt.all();
    return Response.json({ tasks: results.map(task) });
  }

  // ---- steps, runs, approvals ----

  async function addStep(env, s) {
    if (!ID.test(String(s.task_id ?? ""))) return bad("bad task id");
    if (!STEP_KINDS.has(s.kind)) return bad("bad step kind");
    const agent = str(s.agent, 40);
    if (!agent) return bad("bad agent");
    const at = int(s.at, nowSec());
    const rows = [env[db].prepare("INSERT INTO edots_step(task_id,agent,kind,text,at) VALUES(?,?,?,?,?)")
      .bind(s.task_id, agent, s.kind, str(s.text, 8000), at)];
    if (trimNow()) rows.push(env[db].prepare("DELETE FROM edots_step WHERE at<?").bind(nowSec() - stepKeepDays * 86_400));
    await env[db].batch(rows);
    return ok();
  }

  async function putRun(env, id, r) {
    if (!ID.test(id)) return bad("bad run id");
    if (!ID.test(String(r.task_id ?? ""))) return bad("bad task id");
    const action = str(r.action, 80), status = str(r.status, 20);
    if (!action || !status) return bad("bad run");
    const github = r.github_run_id === null || r.github_run_id === undefined ? null : int(r.github_run_id, null);
    const finished = r.finished === null || r.finished === undefined ? null : int(r.finished, null);
    await env[db].prepare(`INSERT INTO edots_run(id,task_id,action,workflow,inputs,github_run_id,status,started,finished)
      VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET task_id=excluded.task_id,action=excluded.action,
      workflow=excluded.workflow,inputs=excluded.inputs,github_run_id=excluded.github_run_id,status=excluded.status,
      started=excluded.started,finished=excluded.finished`).bind(id, r.task_id, action, str(r.workflow, 120),
      jsonText(r.inputs), github, status, int(r.started, nowSec()), finished).run();
    return ok();
  }

  async function putApproval(env, id, a) {
    if (!ID.test(id)) return bad("bad approval id");
    if (!ID.test(String(a.task_id ?? ""))) return bad("bad task id");
    if (!APPROVAL_STATUS.has(a.status)) return bad("bad approval status");
    const action = str(a.action, 80);
    if (!action) return bad("bad approval");
    await env[db].prepare(`INSERT INTO edots_approval(id,task_id,action,inputs,summary,status,expires) VALUES(?,?,?,?,?,?,?)
      ON CONFLICT(id) DO UPDATE SET task_id=excluded.task_id,action=excluded.action,inputs=excluded.inputs,
      summary=excluded.summary,status=excluded.status,expires=excluded.expires`).bind(id, a.task_id, action,
      jsonText(a.inputs), str(a.summary, 1000), a.status, int(a.expires, nowSec())).run();
    return ok();
  }

  async function listApprovals(env, url) {
    const status = url.searchParams.get("status") || "";
    if (status && !APPROVAL_STATUS.has(status)) return bad("bad status");
    const cols = "id,task_id,action,inputs,summary,status,expires";
    const stmt = status
      ? env[db].prepare(`SELECT ${cols} FROM edots_approval WHERE status=? ORDER BY expires DESC,id LIMIT 200`).bind(status)
      : env[db].prepare(`SELECT ${cols} FROM edots_approval ORDER BY expires DESC,id LIMIT 200`);
    const { results } = await stmt.all();
    return Response.json({ approvals: results.map(approval) });
  }

  // ---- rules, profiles ----

  async function listRules(env) {
    const { results } = await env[db].prepare("SELECT id,text,scope,created FROM edots_rule ORDER BY created,id").all();
    return Response.json({ rules: results });
  }

  async function listProfiles(env) {
    const { results } = await env[db].prepare("SELECT name,body,enabled FROM edots_profile ORDER BY name").all();
    const profiles = [];
    for (const r of results) {
      const body = parse(r.body, null);
      if (!body || typeof body !== "object") continue;
      profiles.push({ ...body, name: r.name, enabled: Boolean(r.enabled), builtin: false });
    }
    return Response.json({ profiles });
  }

  // The profile is saved only over the revision that was read (`revision`, 0 for none saved; left out, the write
  // goes over whatever is saved). The saved body keeps the app's extras approval_rules and daily_runs.
  async function putProfile(env, name, p) {
    if (!PROFILE_NAME.test(name)) return bad("bad profile name");
    if (p.name !== undefined && p.name !== name) return bad("the name differs from the address");
    if (typeof p.role !== "string" || p.role.trim().length < 1 || p.role.length > 2000) return bad("bad role");
    const tools = stringList(p.tools), actions = stringList(p.actions), portals = stringList(p.portals);
    if (!tools || !actions || !portals) return bad("tools, actions and portals must be lists of short names");
    const tier = p.tier === undefined ? "fast" : p.tier;
    if (!TIERS.has(tier)) return bad("bad tier");
    if (p.approval_rules !== undefined && p.approval_rules !== null && typeof p.approval_rules !== "string") return bad("bad approval rules");
    if (p.revision !== undefined && (typeof p.revision !== "number" || !Number.isInteger(p.revision) || p.revision < 0)) {
      return bad("bad revision");
    }
    const row = await env[db].prepare("SELECT body FROM edots_profile WHERE name=?").bind(name).first();
    const savedRevision = (r) => (r ? int(parse(r.body, {})?.revision, 0) : 0);
    const current = savedRevision(row);
    const stale = async () => Response.json({ error: "the profile changed since it was read",
      revision: savedRevision(await env[db].prepare("SELECT body FROM edots_profile WHERE name=?").bind(name).first()) }, { status: 409 });
    if (p.revision !== undefined && p.revision !== current) return stale();
    const enabled = p.enabled === undefined ? true : Boolean(p.enabled);
    const profile = { name, role: p.role, tools, actions, portals, tier, daily_calls: int(p.daily_calls, 200, 0, 100_000),
                      enabled, builtin: false, approval_rules: str(p.approval_rules, 2000),
                      daily_runs: int(p.daily_runs, 20, 0, 10_000), revision: current + 1 };
    // written only over the body that was read, so two saves at once cannot both pass the check above
    const written = row
      ? await env[db].prepare("UPDATE edots_profile SET body=?,enabled=?,updated=? WHERE name=? AND body=? RETURNING name")
        .bind(JSON.stringify(profile), enabled ? 1 : 0, nowSec(), name, row.body).first()
      : await env[db].prepare(`INSERT INTO edots_profile(name,body,enabled,updated) VALUES(?,?,?,?)
          ON CONFLICT(name) DO NOTHING RETURNING name`).bind(name, JSON.stringify(profile), enabled ? 1 : 0, nowSec()).first();
    if (!written) return stale();
    return Response.json({ ok: true, revision: profile.revision });
  }

  async function deleteProfile(env, name) {
    if (!PROFILE_NAME.test(name)) return bad("bad profile name");
    const row = await env[db].prepare("DELETE FROM edots_profile WHERE name=? RETURNING name").bind(name).first();
    return row ? ok() : bad("not found", 404);
  }

  // ---- recipes: a job that worked, saved by name (calls of read tools, the SQL, the output) ----

  async function listRecipes(env) {
    const { results } = await env[db].prepare("SELECT name,body,created,updated FROM edots_recipe ORDER BY name").all();
    return Response.json({ recipes: results.map((r) => ({ ...parse(r.body, {}), name: r.name, created: r.created, updated: r.updated })) });
  }

  async function putRecipe(env, name, r) {
    if (!PROFILE_NAME.test(name)) return bad("bad recipe name");
    if (!Array.isArray(r.steps) || r.steps.length < 1 || r.steps.length > 30) return bad("a recipe has 1 to 30 steps");
    const steps = [];
    for (const st of r.steps) {
      if (!st || typeof st !== "object" || typeof st.tool !== "string" || !/^[a-z_]{2,40}$/.test(st.tool)) return bad("bad step");
      const args = st.args && typeof st.args === "object" && !Array.isArray(st.args) ? st.args : {};
      if (JSON.stringify(args).length > 8000) return bad("a step's arguments are too long");
      steps.push({ tool: st.tool, args });
    }
    const body = { about: str(r.about, 500), steps, task_id: str(r.task_id, 64) };
    const now = nowSec();
    await env[db].prepare(`INSERT INTO edots_recipe(name,body,created,updated) VALUES(?,?,?,?)
      ON CONFLICT(name) DO UPDATE SET body=excluded.body,updated=excluded.updated`).bind(name, JSON.stringify(body), now, now).run();
    return ok();
  }

  async function deleteRecipe(env, name) {
    if (!PROFILE_NAME.test(name)) return bad("bad recipe name");
    const row = await env[db].prepare("DELETE FROM edots_recipe WHERE name=? RETURNING name").bind(name).first();
    return row ? ok() : bad("not found", 404);
  }

  // ---- provider order ----

  async function getPriority(env, tier) {
    const row = await env[db].prepare("SELECT tier,providers,revision FROM edots_ai_priority WHERE tier=?").bind(tier).first();
    return Response.json({ priority: row ? { tier: row.tier, providers: parse(row.providers, []), revision: row.revision } : null });
  }

  const currentRevision = async (env, tier) =>
    (await env[db].prepare("SELECT revision FROM edots_ai_priority WHERE tier=?").bind(tier).first())?.revision ?? 0;

  async function putPriority(env, tier, p) {
    if (p.tier !== undefined && p.tier !== tier) return bad("the tier differs from the address");
    if (!Array.isArray(p.providers) || p.providers.length < 1 || p.providers.length > 20) return bad("bad providers");
    const seen = new Set(), providers = [];
    for (const s of p.providers) {
      if (!s || typeof s !== "object" || !PROVIDERS.has(s.name) || seen.has(s.name)) return bad("bad provider");
      if (s.on !== undefined && typeof s.on !== "boolean") return bad("bad provider switch");
      seen.add(s.name);
      providers.push({ name: s.name, on: s.on !== false });
    }
    if (typeof p.revision !== "number" || !Number.isInteger(p.revision) || p.revision < 0) return bad("bad revision");
    const by = str(p.updated_by, 64) || null;
    const now = Date.now(), text = JSON.stringify(providers);
    // the write applies only when the saved revision is still the one the caller read (0: none saved)
    const write = p.revision === 0
      ? env[db].prepare(`INSERT INTO edots_ai_priority(tier,providers,revision,updated_at,updated_by)
          VALUES(?,?,COALESCE((SELECT MAX(revision) FROM edots_ai_priority_history WHERE tier=?),0)+1,?,?)
          ON CONFLICT(tier) DO NOTHING RETURNING revision`).bind(tier, text, tier, now, by)
      : env[db].prepare(`UPDATE edots_ai_priority SET providers=?,revision=revision+1,updated_at=?,updated_by=?
          WHERE tier=? AND revision=? RETURNING revision`).bind(text, now, by, tier, p.revision);
    const [written] = await env[db].batch([
      write,
      env[db].prepare(`INSERT OR IGNORE INTO edots_ai_priority_history(tier,providers,revision,updated_at,updated_by)
        SELECT tier,providers,revision,updated_at,updated_by FROM edots_ai_priority WHERE tier=? AND updated_at=?
        AND providers=?`).bind(tier, now, text),
    ]);
    const revision = written.results?.[0]?.revision;
    if (revision === undefined) {
      return Response.json({ error: "the order changed since it was read", revision: await currentRevision(env, tier) },
                           { status: 409 });
    }
    await controlEvent(env, by, "edots.priority.set", tier);
    return Response.json({ revision });
  }

  async function resetPriority(env, tier, url) {
    await env[db].prepare("DELETE FROM edots_ai_priority WHERE tier=?").bind(tier).run();
    await controlEvent(env, str(url.searchParams.get("by"), 64) || null, "edots.priority.reset", tier);
    return ok();
  }

  // the shared audit trail of control changes (agent_control_event, migration 0011; created_at in milliseconds)
  async function controlEvent(env, actor, operation, target) {
    await env[db].prepare(`INSERT INTO agent_control_event(id,actor,operation,target,status,created_at)
      VALUES(?,?,?,?,'completed',?)`).bind(crypto.randomUUID(), actor || "edots", operation, target, Date.now()).run();
  }

  // ---- model calls, spend, quotas, MCP tokens ----

  async function logCall(env, c) {
    if (!TIERS.has(c.tier)) return bad("bad tier");
    const provider = str(c.provider, 40), outcome = str(c.outcome, 20);
    if (!provider || !outcome) return bad("bad call");
    const rows = [env[db].prepare(`INSERT INTO edots_llm_call(task_id,agent,provider,model,key_id,tier,tokens_in,tokens_out,
      cost_usd,ms,outcome,at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)`).bind(str(c.task_id, 128), str(c.agent, 40), provider,
      str(c.model, 120), str(c.key_id, 60), c.tier, int(c.tokens_in, 0), int(c.tokens_out, 0), money(c.cost_usd),
      int(c.ms, 0), outcome, int(c.at, nowSec()))];
    if (trimNow()) rows.push(env[db].prepare("DELETE FROM edots_llm_call WHERE at<?").bind(nowSec() - callKeepDays * 86_400));
    await env[db].batch(rows);
    return ok();
  }

  async function spent(env) {
    const row = await env[db].prepare("SELECT COALESCE(SUM(cost_usd),0) AS usd FROM edots_llm_call WHERE at>=?")
      .bind(istDayStart()).first();
    return Response.json({ usd: row?.usd ?? 0 });
  }

  async function claimQuota(env, q) {
    const key = str(q.key, 120);
    if (!key || key !== q.key) return bad("bad key");
    const limit = int(q.limit, null, 0, 10_000_000);
    if (limit === null) return bad("bad limit");
    if (limit === 0) return Response.json({ ok: false });
    const day = istDay();
    const rows = [env[db].prepare(`INSERT INTO edots_quota(key,day,used) VALUES(?,?,1)
      ON CONFLICT(key,day) DO UPDATE SET used=used+1 WHERE used<?`).bind(key, day, limit)];
    if (trimNow()) rows.push(env[db].prepare("DELETE FROM edots_quota WHERE day<?").bind(istDay(Date.now() - 7 * 86_400_000)));
    const [taken] = await env[db].batch(rows);
    return Response.json({ ok: (taken.meta?.changes ?? 0) > 0 });
  }

  async function verifyMcp(env, m) {
    if (typeof m.hash !== "string" || !/^[a-f0-9]{64}$/.test(m.hash)) return bad("bad hash");
    const day = istDay();
    const row = await env[db].prepare(`UPDATE edots_mcp_token SET calls_today=CASE WHEN day=? THEN calls_today+1 ELSE 1 END,
      day=? WHERE hash=? AND revoked IS NULL RETURNING client,scopes,calls_today`).bind(day, day, m.hash).first();
    if (!row) return bad("not found", 404);
    if (row.calls_today > mcpDailyCalls) return Response.json({ error: "daily call cap reached" }, { status: 429 });
    const scopes = parse(row.scopes, []);
    return Response.json({ client: row.client, scopes: Array.isArray(scopes) ? scopes.filter((s) => typeof s === "string") : [] });
  }

  // An MCP client's token: made here, shown once, kept only as its SHA-256.
  const MCP_SCOPES = new Set(["read", "run_auto", "propose", "task"]);
  async function makeMcpToken(env, m) {
    const client = str(m.client, 40);
    if (!/^[a-z][a-z0-9_-]{1,39}$/.test(client)) return bad("a client name is 2 to 40 lower-case letters, digits, _ or -");
    if (!Array.isArray(m.scopes) || m.scopes.length < 1 || m.scopes.some((s) => !MCP_SCOPES.has(s))) {
      return bad("scopes: one or more of read, run_auto, propose, task");
    }
    const bytes = crypto.getRandomValues(new Uint8Array(24));
    const tokenText = "edots_" + [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
    const hash = await sha256Hex(tokenText);
    await env[db].prepare("INSERT INTO edots_mcp_token(hash,client,scopes,created) VALUES(?,?,?,?)")
      .bind(hash, client, JSON.stringify([...new Set(m.scopes)]), nowSec()).run();
    return Response.json({ token: tokenText, client, scopes: [...new Set(m.scopes)] });
  }

  async function listMcpTokens(env) {
    const { results } = await env[db].prepare(
      "SELECT substr(hash,1,8) AS id,client,scopes,created,revoked,calls_today,day FROM edots_mcp_token ORDER BY created").all();
    return Response.json({ tokens: results.map((r) => ({ ...r, scopes: parse(r.scopes, []) })) });
  }

  async function revokeMcpTokens(env, m) {
    const client = str(m.client, 40);
    const r = await env[db].prepare("UPDATE edots_mcp_token SET revoked=? WHERE client=? AND revoked IS NULL")
      .bind(nowSec(), client).run();
    return Response.json({ revoked: r.meta.changes || 0 });
  }

  // ---- routing ----

  async function handle(request, env, path) {
    if (!await hasBearer(request, token(env))) return bad("forbidden", 403);
    const url = new URL(request.url);
    const m = request.method;
    const parts = path.slice("/api/edots/".length).split("/");
    const [top, rawId, extra] = parts;
    const id = rawId === undefined ? undefined : segment(rawId);
    if (extra !== undefined || id === null || id === "") return bad("not found", 404);
    try {
      switch (top) {
        case "tasks":
          if (id === undefined && m === "POST") {
            const t = await jsonBody(request);
            return await putTask(env, taskRow(t, String(t.id ?? "")));
          }
          if (id === undefined && m === "GET") return await listTasks(env, url);
          if (id !== undefined && m === "PUT") return await putTask(env, taskRow(await jsonBody(request), id));
          if (id !== undefined && m === "GET") return await taskPage(env, id);
          break;
        case "steps":
          if (id === undefined && m === "POST") return await addStep(env, await jsonBody(request));
          break;
        case "runs":
          if (id !== undefined && m === "PUT") return await putRun(env, id, await jsonBody(request));
          break;
        case "approvals":
          if (id !== undefined && m === "PUT") return await putApproval(env, id, await jsonBody(request));
          if (id === undefined && m === "GET") return await listApprovals(env, url);
          break;
        case "rules":
          if (id === undefined && m === "GET") return await listRules(env);
          break;
        case "profiles":
          if (id === undefined && m === "GET") return await listProfiles(env);
          if (id !== undefined && m === "PUT") return await putProfile(env, id, await jsonBody(request));
          if (id !== undefined && m === "DELETE") return await deleteProfile(env, id);
          break;
        case "recipes":
          if (id === undefined && m === "GET") return await listRecipes(env);
          if (id !== undefined && m === "PUT") return await putRecipe(env, id, await jsonBody(request));
          if (id !== undefined && m === "DELETE") return await deleteRecipe(env, id);
          break;
        case "priority":
          if (id === undefined || !TIERS.has(id)) break;
          if (m === "GET") return await getPriority(env, id);
          if (m === "PUT") return await putPriority(env, id, await jsonBody(request));
          if (m === "DELETE") return await resetPriority(env, id, url);
          break;
        case "calls":
          if (id === undefined && m === "POST") return await logCall(env, await jsonBody(request));
          break;
        case "spent":
          if (id === undefined && m === "GET") return await spent(env);
          break;
        case "quota":
          if (id === undefined && m === "POST") return await claimQuota(env, await jsonBody(request));
          break;
        case "mcp":
          if (id === "verify" && m === "POST") return await verifyMcp(env, await jsonBody(request));
          if (id === "tokens" && m === "POST") return await makeMcpToken(env, await jsonBody(request));
          if (id === "tokens" && m === "GET") return await listMcpTokens(env);
          if (id === "revoke" && m === "POST") return await revokeMcpTokens(env, await jsonBody(request));
          break;
      }
      return bad("not found", 404);
    } catch (e) {
      if (e instanceof Response) return e;
      console.log(`edots ${m} ${path}: ${e && e.message || e}`);
      return bad("the request could not be saved", 500);
    }
  }

  function route(request, env, path) {
    if (path !== "/api/edots" && !path.startsWith("/api/edots/")) return null;
    if (path === "/api/edots") return hasBearer(request, token(env)).then((yes) => bad(yes ? "not found" : "forbidden", yes ? 404 : 403));
    return handle(request, env, path);
  }

  return { route };
}
