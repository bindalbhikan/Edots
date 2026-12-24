// eDots routes for a seller's Cloudflare worker (the same for every seller):
//
//   POST /api/chat/completions  one chat-completions call to Workers AI (edots.core.llm, the OpenAI SDK;
//                       /api/ai is the same, for older agents)
//   GET  /api/models    the Workers AI models allowed, in the OpenAI list shape (core/models.py auto-select)
//   POST /api/approval  edots.agents.chat proposes an action: saved in KV, Approve / Reject buttons sent
//   POST /api/run       edots.agents.chat runs an action at once: only one marked auto (it only makes a report)
//   GET  /api/app/workspace   the app's and dashboard's workflows, runs, approvals, reports and connections (live)
//   POST /api/app/run, /api/app/decide   a signed-in app user's run / approval decision (the app API checked their role)
//   POST /api/change/result   what the coding agent said at the end of a code change (code-change.yml, changes.js)
//   /api/memory/notes[/<id>]    the agent's long-term notes (edots.core.memory): GET all, PUT one, DELETE one
//   /api/memory/chats/<chat>    the last messages of a chat: GET, POST one, DELETE all
//   GET /api/settings   the model settings the app's control panel saved (core/llm.settings)
//   GET /api/keys       the model API keys added in the app (D1 api_key, AES-GCM with KEYS_SECRET), decrypted
//                       for the Python agent only; POST /api/keys/report marks one at its limit or refused
//   PUT /api/models     the models each provider offers, as the agent read them (the app's model picker)
//   POST /api/sms/register  a phone in the app's "SMS only" mode (no account) gets its own token; the same phone
//                       again (its device id) gets a new one for the entry it has
//   POST /api/sms/state the phone asks whether it is allowed, with its token
//   POST /api/sms       one SMS from such a phone, with its token (allowed in the control panel): the
//                       worker records the phone (D1 sms_phone), and passes the SMS to the SMS sheet's
//                       Apps Script with SMS_WEBAPP_URL / SMS_WEBAPP_KEY (worker secrets), the phone's
//                       name in the sheet's User column; it answers the script's word (ok / duplicate ...)
//                       memory and settings live in the D1 database bound as `db` (tables in
//                       services/app_api/migrations/0002_agent.sql); the old KV document is moved in once
//   plain text          an owner's message starts the agent-chat workflow, which answers in the chat
//   ap:<id> / rj:<id>   a tap on Approve / Reject: only Approve starts the saved action
//
// The seller's setup comes from the worker's env:
//   AGENT_ACTIONS  (wrangler.toml [vars.AGENT_ACTIONS]) {name: {workflow, inputs: [..]}}: the only
//                  workflows and inputs an approval can start; the same list as agent.toml [actions]
//   GITHUB_TOKEN, TELEGRAM_BOT_TOKEN (secrets), the [ai] binding AI, the KV namespace passed as `kv`,
//   the D1 database passed as `db`.
//
// Use: const agent = makeAgent({ repo: "owner/name", token: (env) => env.AGENT_TOKEN, allowedChat, kv: "DASH" });
//      agent.route(request, env, path) -> Response | null;  agent.ask(env, chatId, messageId, text);
//      agent.isTap(data) / agent.decide(env, cb, data)

import { makeControl, ControlError, accepted, effectiveSchedule, startedRun } from "./control.js";
import { makeChanges } from "./changes.js";
import { makeGithub, makeRepository } from "./github.js";
import { clientIp, deviceOf, hasBearer, newToken, sha256Hex, withinLimit } from "./guard.js";
import { makeLogins } from "./logins.js";
export const FREE_MODELS = ["@cf/openai/gpt-oss-120b", "@cf/qwen/qwen3.8-27b", "@cf/nvidia/nemotron-3-120b-a12b",
                            "@cf/openai/gpt-oss-20b"];

export function makeAgent({
  repo,                                  // "owner/name" of the seller's bots repo
  token = (env) => env.AGENT_TOKEN,      // bearer token the Python side sends
  allowedChat = (env, chatId) => String(env.ALLOWED_CHAT_IDS || "").split(",").map((s) => s.trim()).includes(String(chatId)),
  // owner chats get every control; other allowed chats (EXTRA_CHAT_IDS) a reduced set (control.js)
  ownerChat = (env, chatId) => String(env.ALLOWED_CHAT_IDS || "").split(",").map((s) => s.trim()).includes(String(chatId)),
  kv = "AGENT_KV",                       // KV binding name for pending approvals
  db = "AGENT_DB",                       // D1 binding name for the memory and the settings
  chatWorkflow = "agent-chat.yml",
  ref = "main",
  models = FREE_MODELS,                  // Workers AI models allowed on /api/ai
  approvalHours = 24,
  smsPerHour = 300,                      // SMS one phone may send in an hour ("SMS only" mode)
  smsPerAddressHour = 1200,              // SMS from one client address in an hour (an office's phones share one)
  smsRegistrationsPerHour = 10,          // "SMS only" registrations from one client address in an hour
  userAgent = "edots-worker",
  actionDefinitions = null,
  prepareInputs = async (_env, _workflow, inputs) => inputs,
  repositoryNames = null,                // GitHub's secrets and variables in words (settings.json), for the dashboard
  schedule = [],                         // [{ist, name, portal}]: what the cron triggers start, for the app
} = {}) {
  const allowedModels = new Set(models);

  const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

  const github = makeGithub({ userAgent, db });

  // Telegram's answer; a network failure comes back as a 502 answer, so a caller checks only res.ok
  const telegram = async (env, method, body) => {
    let res;
    try {
      res = await fetch(`https://api.telegram.org/bot${env.TELEGRAM_BOT_TOKEN}/${method}`, {
        method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body),
      });
    } catch (e) {
      res = new Response(`Telegram not reached: ${e && e.message || e}`, { status: 502 });
    }
    if (!res.ok) console.log(`${method} ${res.status}: ${await res.clone().text()}`);
    return res;
  };
  // Plain text cut to at most `max` characters (UTF-16, as Telegram counts them), never inside an emoji;
  // escaped after cutting, so an entity is never cut either.
  const clip = (text, max) => {
    const s = String(text);
    if (s.length <= max) return s;
    let end = max - 1;
    if (/[\uD800-\uDBFF]/.test(s[end - 1])) end -= 1;
    return s.slice(0, end) + "…";
  };

  // Who is obeyed: a chat in the allowlist and, where the ALLOWED_USER_IDS secret lists Telegram user
  // ids, a sender in it too (in a group every member shares the chat id). Unset: every member, as before.
  const obeys = (env, chatId, from) => {
    const users = String(env.ALLOWED_USER_IDS || "").split(",").map((s) => s.trim()).filter(Boolean);
    return allowedChat(env, chatId) && (!users.length || users.includes(String(from?.id ?? "")));
  };
  // "/cmd@name" is for this bot only when name is its username (BOT_USERNAME, else asked of Telegram once)
  let username;
  async function addressed(env, text) {
    const to = /^\/[^\s@]*@(\S+)/.exec(String(text))?.[1];
    if (!to) return true;
    if (env.BOT_USERNAME) return to.toLowerCase() === String(env.BOT_USERNAME).replace(/^@/, "").toLowerCase();
    if (username === undefined) {
      const res = await telegram(env, "getMe", {});
      const me = res.ok ? await res.json().catch(() => null) : null;
      if (!me?.result?.username) return false;       // unknown: a command for another bot is never run
      username = me.result.username;
    }
    return to.toLowerCase() === username.toLowerCase();
  }

  const send = (env, chatId, text, replyTo, markup) => telegram(env, "sendMessage", {
    chat_id: chatId, text, parse_mode: "HTML", disable_web_page_preview: true,
    ...(replyTo ? { reply_parameters: { message_id: replyTo, allow_sending_without_reply: true } } : {}),
    ...(markup ? { reply_markup: markup } : {}),
  });

  const authorised = (request, env) => hasBearer(request, token(env));

  const actions = (env) => {
    const a = actionDefinitions || env.AGENT_ACTIONS;
    return typeof a === "string" ? JSON.parse(a) : (a || {});
  };

  // return_run_details: GitHub names the run it started (control.js startedRun), so the dashboard follows that very run
  const dispatch = async (env, workflow, inputs, branch = ref) => github(env, `/repos/${repo}/actions/workflows/${workflow}/dispatches`, {
    method: "POST", body: JSON.stringify({ ref: branch, inputs: await prepareInputs(env, workflow, { ...inputs }), return_run_details: true }),
  });

  // Answers made from GitHub and KV, kept for seconds in D1 (agent_cache, migration 0020). Not in KV: its free plan
  // writes and lists 1,000 times a day, which an open dashboard would use up. The cache only saves calls: reading or
  // writing it never fails an answer.
  async function cached(env, key, maxAge) {
    try {
      const row = await env[db].prepare("SELECT value,at FROM agent_cache WHERE key=?").bind(key).first();
      if (!row) return null;
      const value = JSON.parse(row.value);
      return Date.now() - row.at < (typeof maxAge === "function" ? maxAge(value) : maxAge) ? value : null;
    } catch (e) { console.log(`cache ${key} not read: ${e && e.message || e}`); return null; }
  }
  async function keep(env, key, value) {
    try {
      await env[db].prepare("INSERT INTO agent_cache(key,value,at) VALUES(?,?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value,at=excluded.at")
        .bind(key, JSON.stringify(value), Date.now()).run();
    } catch (e) { console.log(`cache ${key} not saved: ${e && e.message || e}`); }
  }
  // after a change of the owner's: the next look is read fresh
  const forget = async (env) => {
    try { await env[db].prepare("DELETE FROM agent_cache WHERE key IN ('workspace','changes')").run(); }
    catch (e) { console.log(`cache not cleared: ${e && e.message || e}`); }
  };

  // A waiting approval is saved twice: in KV, which ends it by itself, and in D1, which lists it (workspace) and lets
  // only one tap decide it (resolveApproval).
  async function holdApproval(env, id, saved) {
    await env[kv].put("approval:" + id, JSON.stringify(saved), { expirationTtl: approvalHours * 3600 });
    if (env[db]) await env[db].prepare("INSERT OR IGNORE INTO agent_approval(id,payload,status,expires) VALUES(?,?,'pending',?)")
      .bind(id, JSON.stringify(saved), saved.at + approvalHours * 3600000).run();
    await forget(env);
  }
  async function dropApproval(env, id) {
    await env[kv].delete("approval:" + id);
    if (env[db]) await env[db].prepare("DELETE FROM agent_approval WHERE id=? AND status='pending'").bind(id).run();
    await forget(env);
  }

  async function delegateControl(env, who, operation, args) {
    if (!env.APP) throw new ControlError(503, "The account control service is unavailable.");
    const res = await env.APP.fetch("https://app.internal/api/internal/control", {
      method: "POST", headers: { Authorization: "Bearer " + token(env), "Content-Type": "application/json" },
      body: JSON.stringify({ actor: who, operation, args }),
    });
    const out = await res.json();
    if (!res.ok) throw new ControlError(res.status, out.error || "The account control did not finish.");
    return out;
  }
  async function proposeControl(env, who, operation, args, { toOwner = false } = {}) {
    const id = crypto.randomUUID().slice(0, 12);
    const context = who.source === "telegram" ? { source: "telegram", chatId: who.chatId } : { source: "app", userId: who.id };
    // a change from an extra chat is decided in the owner chat, never in the chat that asked
    const chat = (!toOwner && who.chatId) || String(env.ALLOWED_CHAT_IDS || "").split(",")[0].trim();
    const saved = { action: args.action || operation, inputs: args.inputs || {}, chat, at: Date.now(),
      summary: operation + (args.action ? ": " + args.action : ""), control: { operation, args, actor: context } };
    await holdApproval(env, id, saved);
    if (chat) {
      const res = await send(env, chat, "Approve agent control: <b>" + esc(clip(saved.summary, 3000)) + "</b>",
        undefined, { inline_keyboard: [[{ text: "Approve", callback_data: "ap:" + id }, { text: "Reject", callback_data: "rj:" + id }]] });
      if (!res.ok) {
        await dropApproval(env, id);
        throw new ControlError(502, "Telegram did not take the approval message; nothing is waiting.");
      }
    }
    return { proposed: id, operation, message: "Waiting for approval in Approvals or Telegram. Nothing has run yet." };
  }
  const changes = makeChanges({ repo, github, dispatch, database: (env) => env[db], cached, keep });
  const repository = repositoryNames && makeRepository({ repo, github, settings: repositoryNames, database: (env) => env[db] });
  const control = makeControl({ repo, actions, github, dispatch, allowedChat, ownerChat, schedule, changes, repository,
    database: (env) => env[db], invalidate: forget, delegate: delegateControl, propose: proposeControl });
  async function controlRoute(request, env) {
    if (!await authorised(request, env)) return bad("forbidden", 403);
    const input = await jsonBody(request).catch((e) => e);
    if (input instanceof Response) return input;
    if (!["app", "job", "telegram"].includes(input.actor?.source)) return bad("verified identity required", 403);
    try {
      if (input.operation === "catalog") return Response.json(await control.catalog(env, input.actor));
      const confirmed = input.actor.source !== "job" && input.confirmed === true;
      return Response.json(await control.execute(env, input.actor, input.operation, input.args || {}, { preview: input.preview === true, confirmed }));
    } catch (e) { return bad(e instanceof ControlError ? e.message : "The control could not finish. Check its status before retrying.", e.status || 502); }
  }
  async function telegramControl(env, chatId, operation, args = {}, { preview = false, confirmed = false } = {}) {
    return control.execute(env, { source: "telegram", chatId }, operation, args, { preview, confirmed });
  }

  // eDots (docs/edots/): EDOTS_MODE (worker var) "shadow" starts edots-chat.yml next to the Python agent, which
  // still answers; "live" lets eDots answer instead; unset or "off" changes nothing.
  async function ask(env, chatId, messageId, text) {
    const edotsMode = String(env.EDOTS_MODE || "off");
    const inputs = { text: text.slice(0, 1500), chat_id: String(chatId), reply_to: messageId ? String(messageId) : "" };
    if (edotsMode === "shadow") {
      await dispatch(env, "edots-chat.yml", { text: inputs.text, chat_id: inputs.chat_id, mode: "shadow" })
        .catch((e) => console.log(`edots shadow run not started: ${e}`));
    }
    try {
      const res = edotsMode === "live"
        ? await dispatch(env, "edots-chat.yml", { text: inputs.text, chat_id: inputs.chat_id, mode: "live", reply_to: inputs.reply_to })
        : await dispatch(env, chatWorkflow, inputs);
      if (!accepted(res)) throw new Error(`GitHub said ${res.status}: ${(await res.text()).slice(0, 200)}`);
      await send(env, chatId, edotsMode === "live" ? "🤖 On it… (a few minutes)" : "🤖 On it… (about 1-2 minutes)", messageId);
    } catch (e) {
      await send(env, chatId, `❌ <b>The agent did not start</b>\n<code>${esc(e.message)}</code>`, messageId);
    }
  }

  async function saveApproval(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    let req;
    try {
      req = JSON.parse(await request.text());
    } catch {
      return new Response("not JSON", { status: 400 });
    }
    const action = actions(env)[req.action];
    if (!action) return Response.json({ error: `unknown action ${req.action}` }, { status: 400 });
    const inputs = {};
    for (const [k, v] of Object.entries(req.inputs || {})) {
      if (!(action.inputs || []).includes(k)) return Response.json({ error: `input ${k} not allowed for ${req.action}` }, { status: 400 });
      inputs[k] = String(v).slice(0, 1000);
    }
    const chat = String(req.chat_id || "");
    if (!allowedChat(env, chat)) return Response.json({ error: "chat not allowed" }, { status: 400 });
    // the owner said this one may start without asking (rules.set on the dashboard)
    if (ownerChat(env, chat) && await control.mayStart(env, req.action)) {
      try { return Response.json(await control.execute(env, { source: "telegram", chatId: chat }, "workflow.run", { action: req.action, inputs }, { confirmed: true })); }
      catch (e) { return bad(e.message || "The run did not start.", e.status || 502); }
    }
    const id = crypto.randomUUID().slice(0, 12);
    const summary = clip(String(req.summary || ""), 600);
    await holdApproval(env, id, { action: req.action, inputs, chat, summary, at: Date.now() });
    // Telegram takes at most 4,096 characters: the summary (600) and the inputs (2,800) are cut to fit;
    // the saved approval keeps the inputs whole, so what runs is what the agent asked for
    const args = clip(Object.entries(inputs).map(([k, v]) => `${k} = ${v}`).join("\n") || "(no inputs)", 2800);
    const res = await send(env, chat,
      `🙋 <b>Approve this?</b>\n\n${esc(summary || clip(req.action, 100))}\n\n` +
      `<b>Run:</b> ${esc(clip(action.workflow, 200))}\n<code>${esc(args)}</code>\n\n<i>Expires in ${approvalHours} hours.</i>`,
      undefined, { inline_keyboard: [[{ text: "✅ Approve", callback_data: `ap:${id}` }, { text: "✖️ Reject", callback_data: `rj:${id}` }]] });
    if (!res.ok) {           // no buttons reached the owner: the approval is withdrawn, the agent is told
      await dropApproval(env, id);
      return Response.json({ error: `Telegram did not take the approval message (${res.status}); nothing is waiting.` }, { status: 502 });
    }
    return Response.json({ id });
  }

  const isTap = (data) => /^(ap|rj):/.test(String(data || ""));

  async function resolveApproval(env, id, approve, chat = "", approver = null) {
    const key = `approval:${id}`;
    const database = env[db];
    // approvals are claimed in D1 so one is never started twice (wrangler.example.toml binds it)
    if (!database) return { status: 503, error: `No D1 database is bound as ${db}: bind it and apply the migrations (worker/README.md).` };
    const existing = await database.prepare("SELECT payload FROM agent_approval WHERE id=? AND expires>?").bind(id, Date.now()).first();
    const saved = existing ? JSON.parse(existing.payload) : await env[kv].get(key, "json");
    if (!saved || (chat && String(saved.chat) !== String(chat))) return { status: 404, error: "expired or already decided" };
    let approverActor = null;
    if (approve) {
      try {
        approverActor = await control.actor(env, approver || { source: "telegram", chatId: chat || saved.chat });
        const who = approverActor;
        const catalog = await control.catalog(env, approver || { source: "telegram", chatId: chat || saved.chat });
        const operation = saved.control?.operation || "workflow.run";
        if (!control.can(who, "approvals.decide") || !catalog.operations[operation]) return {status:403,error:"Your role cannot approve this operation."};
        control.plan(env, operation, saved.control?.args || {action:saved.action,inputs:saved.inputs || {}});
      } catch (e) { return {status:e.status || 400,error:e.message || "This operation is unavailable."}; }
    }
    const expires = (saved.at || Date.now()) + approvalHours * 3600000;
    if (expires <= Date.now()) return { status: 404, error: "expired or already decided" };
    const action = actions(env)[saved.action];
    if (approve && !action && !saved.control) return { status: 400, error: "action no longer allowed" };
    await database.prepare("INSERT OR IGNORE INTO agent_approval(id,payload,status,expires) VALUES(?,?,'pending',?)")
      .bind(id, JSON.stringify(saved), expires).run();
    const claimed = await database.prepare("UPDATE agent_approval SET status='dispatching' WHERE id=? AND status='pending' AND expires>? RETURNING id")
      .bind(id, Date.now()).first();
    if (!claimed) return { status: 409, error: "This approval is processing or already decided. Check the run history before trying again." };
    if (approve && saved.control) {
      try {
        await control.execute(env, saved.control.actor, saved.control.operation, saved.control.args, { confirmed: true, approver: approverActor });
      } catch (e) {
        await database.prepare("UPDATE agent_approval SET status='uncertain' WHERE id=?").bind(id).run();
        return { status: e.status || 502, error: e.message || "The control did not finish. Check status before retrying." };
      }
    } else if (approve) {
      let res;
      try {
        await control.execute(env, {source:"telegram",chatId:saved.chat}, "workflow.run",
          {action:saved.action,inputs:saved.inputs || {}},{confirmed:true});
        res = {status:204};
      }
      catch (e) {
        const uncertain = !e.status || e.status >= 500 && !e.retryable;
        await database.prepare("UPDATE agent_approval SET status=? WHERE id=?").bind(uncertain ? "uncertain" : "pending", id).run();
        return { status: e.status || 502, error: e.message || "The dispatch was not confirmed. Check run history before trying again." };
      }
      if (res.status >= 500) {
        await database.prepare("UPDATE agent_approval SET status='uncertain' WHERE id=?").bind(id).run();
        return { status: 502, error: "GitHub returned a server error. Check run history; this approval will not dispatch again." };
      }
      if (!accepted(res)) {
        await database.prepare("UPDATE agent_approval SET status='pending' WHERE id=?").bind(id).run();
        return { status: 502, error: `GitHub refused the dispatch (${res.status}). The approval is kept; try again.` };
      }
    }
    await database.prepare("UPDATE agent_approval SET status=? WHERE id=?").bind(approve ? "completed" : "rejected", id).run();
    // an eDots task's approval (edots_approval, migration 0016) shows the owner's decision on its task page
    await database.prepare("UPDATE edots_approval SET status=? WHERE id=? AND status='pending'")
      .bind(approve ? "approved" : "rejected", id).run().catch(() => {});
    await env[kv].delete(key);
    await forget(env);
    return { status: 200, saved, workflow: action?.workflow || saved.control?.operation };
  }

  async function decide(env, cb, data) {
    const edit = (text) => telegram(env, "editMessageText", { chat_id: cb.message.chat.id, message_id: cb.message.message_id,
                                                             text, parse_mode: "HTML", disable_web_page_preview: true });
    const result = await resolveApproval(env, data.slice(3), data.startsWith("ap:"), cb.message.chat.id);
    if (result.status !== 200) {
      await telegram(env, "answerCallbackQuery", { callback_query_id: cb.id, text: "Not started" });
      return edit(`${esc(cb.message.text || "")}\n\n⚠️ ${esc(result.error)}`);
    }
    const who = esc(cb.from?.first_name || "someone");
    if (data.startsWith("rj:")) {
      await telegram(env, "answerCallbackQuery", { callback_query_id: cb.id, text: "Rejected" });
      return edit(`${esc(cb.message.text || "")}\n\n✖️ <b>Rejected</b> by ${who}.`);
    }
    await telegram(env, "answerCallbackQuery", { callback_query_id: cb.id, text: "Started" });
    return edit(`${esc(cb.message.text || "")}\n\n✅ <b>Approved</b> by ${who}: ${esc(result.workflow)} started.`);
  }

  // Workers AI on the account's free daily allocation: one chat-completions call (OpenAI shape:
  // messages, tools, tool_calls), only the allowed models.
  async function runAI(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    const body = await request.text();
    if (body.length > 1_500_000) return new Response("too large", { status: 413 });
    let req;
    try {
      req = JSON.parse(body);
    } catch {
      return new Response("not JSON", { status: 400 });
    }
    const { model, ...input } = req;
    if (!allowedModels.has(model)) return new Response("model not allowed", { status: 400 });
    try {
      return Response.json(await env.AI.run(model, { ...input, stream: false }));
    } catch (e) {
      // the free allocation used up, or the model failing: the caller reports it
      return Response.json({ error: String(e && e.message || e) }, { status: 502 });
    }
  }

  async function listModels(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    return Response.json({ object: "list", data: models.map((id) => ({ id, object: "model", owned_by: "workers-ai" })) });
  }

  // The agent's memory (edots.core.memory, WorkerStore) in D1: one row per note (agent_note) and
  // per message (agent_turn), so two runs writing at once never overwrite each other.
  const KINDS = new Set(["preference", "fact", "known_issue", "decision", "incident"]);
  const OLD_MEMORY = "agent:memory", MOVED = "agent:memory:moved";
  const TRIM = `DELETE FROM agent_note WHERE id IN (SELECT id FROM agent_note ORDER BY
    CASE kind WHEN 'incident' THEN 0 WHEN 'known_issue' THEN 2 WHEN 'preference' THEN 3 ELSE 1 END, uses, updated
    LIMIT (SELECT MAX(0, COUNT(*) - ?) FROM agent_note))`;
  let moved = false;

  const bad = (why, status = 400) => Response.json({ error: why }, { status });
  async function jsonBody(request, limit = 20000) {
    const text = await request.text();
    if (text.length > limit) throw bad("too large", 413);
    try {
      const value = JSON.parse(text);
      if (value && typeof value === "object" && !Array.isArray(value)) return value;
    } catch { /* below */ }
    throw bad("not JSON");
  }

  // the KV document of older agents, copied into D1 once (then KV keeps a "moved" mark)
  async function moveOldMemory(env) {
    if (moved || await env[kv].get(MOVED)) { moved = true; return; }
    const saved = await env[kv].get(OLD_MEMORY, "json");
    const data = (saved && saved.data) || {};
    const rows = [];
    for (const n of data.notes || []) {
      if (!KINDS.has(n.kind) || !n.text) continue;
      const id = /^[a-f0-9]{6,16}$/.test(String(n.id)) ? String(n.id) : crypto.randomUUID().replace(/-/g, "").slice(0, 12);
      rows.push(env[db].prepare(`INSERT OR IGNORE INTO agent_note(id,kind,text,tags,source,uses,created,updated)
        VALUES(?,?,?,?,?,?,?,?)`).bind(id, n.kind, String(n.text), JSON.stringify(n.tags || []),
        String(n.source || ""), Number(n.uses) || 0, Number(n.created) || 0, Number(n.updated) || 0));
    }
    for (const [chat, turns] of Object.entries(data.chats || {})) {
      for (const t of turns || []) {
        rows.push(env[db].prepare("INSERT INTO agent_turn(chat,at,q,a) VALUES(?,?,?,?)")
          .bind(String(chat), Number(t.at) || 0, String(t.q || ""), String(t.a || "")));
      }
    }
    for (let i = 0; i < rows.length; i += 50) await env[db].batch(rows.slice(i, i + 50));
    await env[kv].put(MOVED, new Date().toISOString());
    moved = true;
  }

  async function memory(request, env, path) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    if (path === "/api/memory") return bad("the memory moved to D1: update ultron", 410);
    try {
      await moveOldMemory(env);
      const m = request.method;
      const note = path.match(/^\/api\/memory\/notes(?:\/([a-f0-9]{6,16}))?$/);
      if (note && !note[1] && m === "GET") {
        const { results } = await env[db].prepare(
          "SELECT id,kind,text,tags,source,uses,created,updated FROM agent_note ORDER BY created,id").all();
        return Response.json({ notes: results.map((r) => ({ ...r, tags: JSON.parse(r.tags) })) });
      }
      if (note && note[1] && m === "PUT") {
        const n = await jsonBody(request);
        const tags = Array.isArray(n.tags) ? n.tags.filter((t) => typeof t === "string").map((t) => t.slice(0, 60)).slice(0, 20) : [];
        if (!KINDS.has(n.kind) || typeof n.text !== "string" || !n.text.trim() || n.text.length > 2000) return bad("bad note");
        const max = Math.min(Math.max(Number(n.max) || 400, 1), 5000);
        await env[db].batch([
          env[db].prepare(`INSERT INTO agent_note(id,kind,text,tags,source,uses,created,updated) VALUES(?,?,?,?,?,?,?,?)
            ON CONFLICT(id) DO UPDATE SET kind=excluded.kind,text=excluded.text,tags=excluded.tags,
            uses=excluded.uses,updated=excluded.updated`).bind(note[1], n.kind, n.text, JSON.stringify(tags),
            String(n.source || "").slice(0, 40), Number(n.uses) || 0, Number(n.created) || 0, Number(n.updated) || 0),
          env[db].prepare(TRIM).bind(max),
        ]);
        return Response.json({ id: note[1] });
      }
      if (note && note[1] && m === "DELETE") {
        const r = await env[db].prepare("DELETE FROM agent_note WHERE id=?").bind(note[1]).run();
        return Response.json({ deleted: r.meta.changes > 0 });
      }
      const chat = path.match(/^\/api\/memory\/chats\/(-?[0-9A-Za-z_:-]{1,64})$/);
      if (chat && m === "GET") {
        const { results } = await env[db].prepare(
          "SELECT at,q,a FROM agent_turn WHERE chat=? ORDER BY id DESC LIMIT 100").bind(chat[1]).all();
        return Response.json({ turns: results.reverse() });
      }
      if (chat && m === "POST") {
        const t = await jsonBody(request);
        if (typeof t.q !== "string" || typeof t.a !== "string") return bad("bad turn");
        const keep = Math.min(Math.max(Number(t.keep) || 10, 1), 100);
        await env[db].batch([
          env[db].prepare("INSERT INTO agent_turn(chat,at,q,a) VALUES(?,?,?,?)")
            .bind(chat[1], Number(t.at) || Math.floor(Date.now() / 1000), t.q.slice(0, 1500), t.a.slice(0, 2500)),
          env[db].prepare(`DELETE FROM agent_turn WHERE chat=? AND id NOT IN
            (SELECT id FROM agent_turn WHERE chat=? ORDER BY id DESC LIMIT ?)`).bind(chat[1], chat[1], keep),
        ]);
        return Response.json({ ok: true });
      }
      if (chat && m === "DELETE") {
        await env[db].prepare("DELETE FROM agent_turn WHERE chat=?").bind(chat[1]).run();
        return Response.json({ ok: true });
      }
      return new Response("not found", { status: 404 });
    } catch (e) {
      if (e instanceof Response) return e;
      return Response.json({ error: String(e && e.message || e) }, { status: 500 });
    }
  }

  // The model settings the control panel saved (agent_setting: model, tier, order), for core/llm.settings.
  async function settings(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    const { results } = await env[db].prepare(
      "SELECT key,value FROM agent_setting WHERE key IN ('model','tier','order')").all();
    return Response.json(Object.fromEntries(results.map((r) => [r.key, JSON.parse(r.value)])));
  }

  // "SMS only" phones: no account. A phone registers (POST /api/sms/register, a random id and the name its person
  // typed) and gets its own token, kept here only as a SHA-256; an administrator allows it in the control panel (app
  // API, phones.block). An SMS carries that token: an unknown token is refused (401), a phone not yet allowed waits
  // (423, the phone keeps the SMS and tries again), a blocked one is refused (403), and so are too many SMS in an hour
  // from one phone or one address (429). The phone never holds the sheet's secret.
  // One phone is one entry: with its device id (`device_id`, guard.js deviceOf) a phone installed again gets its own
  // entry back, allowed or blocked as it was. An entry of before the ids learns its phone's with the next SMS.
  const PHONE_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
  const SMS_FIELDS = ["from", "body", "time", "sim", "pdf", "pdftext", "pdferror", "html", "rework"];
  const phoneName = (m) => String(m.name || "").replace(/\s+/g, " ").trim();
  const phoneModel = (m) => String(m.model || "").replace(/\s+/g, " ").trim().slice(0, 80);
  const phoneToken = (request) => (request.headers.get("Authorization") || "").replace(/^Bearer /, "");
  async function smsRegister(request, env) {
    if (request.method !== "POST") return new Response("method not allowed", { status: 405 });
    if (!await withinLimit(env[db], "sms-register:" + clientIp(request), smsRegistrationsPerHour, 3600)) {
      return new Response("error: too many registrations from this address, try again in an hour", { status: 429 });
    }
    const m = await jsonBody(request).catch((e) => e);
    if (m instanceof Response) return m;
    const id = String(m.phone || "").toLowerCase(), name = phoneName(m);
    if (!PHONE_ID.test(id)) return bad("bad phone id");
    if (name.length < 2 || name.length > 40) return bad("a name of 2 to 40 characters");
    const token = newToken(), now = Date.now(), device = await deviceOf(m.device_id);
    // a new phone starts waiting for approval; a phone known by its device gets its own entry back; one of before the
    // tokens (no token yet) keeps its approval; an entry that has a token is never given another one by its id alone
    const row = await env[db].prepare(`INSERT INTO sms_phone(id,name,first_seen,last_seen,app_version,token_hash,approved,device_hash,code,model)
      VALUES(?,?,?,?,?,?,0,?,?,?)
      ON CONFLICT(device_hash) WHERE device_hash IS NOT NULL DO UPDATE SET token_hash=excluded.token_hash,name=excluded.name,
        last_seen=excluded.last_seen,app_version=excluded.app_version,model=excluded.model
      ON CONFLICT(id) DO UPDATE SET token_hash=excluded.token_hash,name=excluded.name,last_seen=excluded.last_seen,
        device_hash=excluded.device_hash,code=excluded.code,model=excluded.model WHERE sms_phone.token_hash IS NULL
      RETURNING id,approved,blocked`)
      .bind(id, name, now, now, String(m.version || "").slice(0, 20), await sha256Hex(token), device.hash, device.code, phoneModel(m)).first();
    if (!row) return bad("this phone is registered already", 409);
    return Response.json({ phone: row.id, token, approved: Boolean(row.approved), blocked: Boolean(row.blocked) });
  }
  // The entry of this token learns which device it is on. The device's older entry, if it had one, gives it up: the one
  // in use is the phone.
  async function learnDevice(env, m, row) {
    const device = await deviceOf(m.device_id);
    if (!device.hash || device.hash === row.device_hash) return;
    await env[db].batch([
      env[db].prepare("UPDATE sms_phone SET device_hash=NULL,code='' WHERE device_hash=? AND id<>?").bind(device.hash, row.id),
      env[db].prepare("UPDATE sms_phone SET device_hash=?,code=?,model=? WHERE id=?").bind(device.hash, device.code, phoneModel(m), row.id)]);
  }
  // Whether this phone's SMS are taken: the app shows it, and tells the entry which device it is on.
  async function smsState(request, env) {
    if (request.method !== "POST") return new Response("method not allowed", { status: 405 });
    if (!await withinLimit(env[db], "sms-state:" + clientIp(request), smsPerAddressHour, 3600)) return bad("too many questions from this address, try again in an hour", 429);
    const m = await jsonBody(request).catch((e) => e);
    if (m instanceof Response) return m;
    const row = await env[db].prepare(`UPDATE sms_phone SET last_seen=?,app_version=COALESCE(NULLIF(?,''),app_version)
      WHERE id=? AND token_hash=? RETURNING id,name,sent,blocked,approved,device_hash`)
      .bind(Date.now(), String(m.version || "").slice(0, 20), String(m.phone || "").toLowerCase(), await sha256Hex(phoneToken(request))).first();
    if (!row) return bad("unknown phone or token, register this phone again", 401);
    await learnDevice(env, m, row);
    return Response.json({ phone: row.id, name: row.name, sent: row.sent, approved: Boolean(row.approved), blocked: Boolean(row.blocked) });
  }
  async function sms(request, env) {
    if (request.method !== "POST") return new Response("method not allowed", { status: 405 });
    if (!env.SMS_WEBAPP_URL || !env.SMS_WEBAPP_KEY) return bad("the SMS sheet is not set up on the worker", 503);
    const token = phoneToken(request);
    if (token.length < 40) return new Response("error: register this phone first", { status: 401 });
    if (!await withinLimit(env[db], "sms:" + clientIp(request), smsPerAddressHour, 3600)) {
      return new Response("error: too many SMS from this address this hour", { status: 429 });
    }
    let m;
    try {
      m = await jsonBody(request, 15_000_000);         // a POD PDF rides along, base64
    } catch (e) {
      return e instanceof Response ? e : bad("not JSON");
    }
    const id = String(m.phone || "").toLowerCase();
    const name = phoneName(m);
    if (!PHONE_ID.test(id)) return bad("bad phone id");
    if (name.length < 2 || name.length > 40) return bad("a name of 2 to 40 characters");
    if (typeof m.body !== "string" || m.body.length > 5000) return bad("bad message");
    const now = Date.now(), hour = Math.floor(now / 3_600_000);
    const row = await env[db].prepare(`UPDATE sms_phone SET name=?,last_seen=?,
      app_version=COALESCE(NULLIF(?,''),app_version),
      hour_count=CASE WHEN hour=? THEN hour_count+1 ELSE 1 END,hour=?
      WHERE id=? AND token_hash=? RETURNING id,device_hash,blocked,approved,hour_count`)
      .bind(name, now, String(m.version || "").slice(0, 20), hour, hour, id, await sha256Hex(token)).first();
    if (!row) return new Response("error: unknown phone or token, register this phone again", { status: 401 });
    await learnDevice(env, m, row);
    if (row.blocked) return new Response("blocked", { status: 403 });
    if (!row.approved) return new Response("error: waiting for approval in the control panel", { status: 423 });
    if (row.hour_count > smsPerHour) return new Response("error: too many SMS this hour", { status: 429 });
    const form = new URLSearchParams({ key: env.SMS_WEBAPP_KEY, user: name });
    for (const f of SMS_FIELDS) if (m[f] !== undefined && m[f] !== null) form.set(f, String(m[f]));
    let res, text;
    try {
      res = await fetch(env.SMS_WEBAPP_URL, { method: "POST", body: form, redirect: "follow" });
      text = (await res.text()).trim();
    } catch (e) {
      return new Response(`error: sheet not reached`, { status: 502 });
    }
    // only the script's own words count: Google's error page also comes with HTTP 200
    const word = text.split(/\s/)[0].replace(/:$/, "");
    if (!["ok", "duplicate", "empty", "error", "unauthorized"].includes(word)) {
      return new Response(`error: the sheet answered HTTP ${res.status}`, { status: 502 });
    }
    if (word === "unauthorized") return new Response("error: the worker's SMS_WEBAPP_KEY is wrong", { status: 502 });
    if (word === "ok") await env[db].prepare("UPDATE sms_phone SET sent=sent+1 WHERE id=?").bind(id).run();
    return new Response(text.slice(0, 200), { status: word === "error" ? 502 : 200 });
  }

  // The model API keys added in the app's control panel (services/app_api/src/keys.ts encrypts them with the same
  // KEYS_SECRET): decrypted only here, only for the agent's token. A key the agent reported at its limit is
  // still listed with its resting time, so the agent can tell how long to skip it.
  async function aesKey(env) {
    const raw = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(env.KEYS_SECRET));
    return crypto.subtle.importKey("raw", raw, "AES-GCM", false, ["decrypt"]);
  }
  const unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

  async function keys(request, env, path) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    if (path === "/api/keys" && request.method === "GET") {
      if (!env.KEYS_SECRET) return Response.json({ keys: [] });
      const { results } = await env[db].prepare(`SELECT id,provider,iv,ciphertext,resting_until FROM api_key
        WHERE status!='bad' ORDER BY provider,position,created_at`).all();
      const key = await aesKey(env);
      const out = [];
      for (const r of results) {
        try {
          const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: unb64(r.iv) }, key, unb64(r.ciphertext));
          out.push({ id: r.id, provider: r.provider, key: new TextDecoder().decode(plain), restingUntil: r.resting_until });
        } catch {
          /* a key sealed with another secret: left out, never sent broken */
        }
      }
      return Response.json({ keys: out });
    }
    if (path === "/api/keys/report" && request.method === "POST") {
      const m = await jsonBody(request).catch((e) => e);
      if (m instanceof Response) return m;
      const status = String(m.status || "");
      if (!["ok", "limit", "bad"].includes(status) || typeof m.id !== "string") return bad("bad report");
      const until = status === "limit" ? Math.max(Number(m.until) || 0, Date.now() + 60_000) : 0;
      await env[db].prepare(`UPDATE api_key SET status=?,resting_until=?,last_error=?,last_used=? WHERE id=?`)
        .bind(status, until, String(m.error || "").slice(0, 200), Date.now(), m.id).run();
      return Response.json({ ok: true });
    }
    return new Response("not found", { status: 404 });
  }

  async function putModels(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    const m = await jsonBody(request, 400_000).catch((e) => e);
    if (m instanceof Response) return m;
    const rows = Object.entries(m).filter(([p, ids]) => /^[a-z]{3,12}$/.test(p) && Array.isArray(ids));
    if (!rows.length) return bad("no models");
    await env[db].batch(rows.map(([p, ids]) => env[db].prepare(`INSERT INTO agent_model(provider,ids,updated_at) VALUES(?,?,?)
      ON CONFLICT(provider) DO UPDATE SET ids=excluded.ids,updated_at=excluded.updated_at`)
      .bind(p, JSON.stringify(ids.filter((i) => typeof i === "string").slice(0, 500)), Date.now())));
    return Response.json({ ok: true });
  }

  // An action the owner lets start without asking (AGENT_ACTIONS auto = true: it only makes a report; or their own rule,
  // rules.set): started at once, inputs limited to its list. Anything else is refused here, whatever the agent says: it
  // goes through an approval.
  async function runNow(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    const req = await jsonBody(request).catch((e) => e);
    if (req instanceof Response) return req;
    const action = actions(env)[req.action];
    if (!action) return bad("unknown action");
    if (!await control.mayStart(env, req.action)) return bad("this action needs the owner's approval: call propose_action", 403);
    const inputs = Object.fromEntries(Object.entries(req.inputs || {})
      .filter(([k]) => (action.inputs || []).includes(k)).map(([k, v]) => [k, String(v)]));
    try { return Response.json(await control.execute(env,{source:"telegram",chatId:req.chat_id || String(env.ALLOWED_CHAT_IDS || "").split(",")[0].trim()},
      "workflow.run",{action:req.action,inputs},{confirmed:true})); }
    catch (e) { return bad(e.message || "The run did not start.",e.status || 502); }
  }

  // ---- the eDots app (services/app_api calls these with this worker's token, after checking the user's role)
  const PLUMBING = new Set(["tests.yml", "lint.yml", "docs-sync.yml", "ci-fix.yml", "agent-chat.yml", "agent-watch.yml",
                            "flutter-app.yml", "branch-cleanup.yml", "change-live.yml"]);
  const portalOf = (name) => /myntra/i.test(name) ? "Myntra" : /ajio/i.test(name) ? "AJIO" : /flipkart|fk/i.test(name) ? "Flipkart" : "All";
  const runStatus = (r) => r.status !== "completed" ? "running"
    : r.conclusion === "success" ? "completed" : r.conclusion === "cancelled" || r.conclusion === "skipped" ? "partial" : "failed";
  const REPORT_KEYS = { sale: "Sale report", sale_today: "Sale today", vms: "Myntra VMS", vms_erp: "VMS vs ERP", returns: "Returns",
    returns_year: "Returns (year)", ajio_tat: "AJIO TAT", ajio_spf: "AJIO SPF", myntra_spf: "Myntra SPF", ajio_ads: "AJIO ads" };
  const logins = makeLogins({ db, kv });

  const fileOf = (x) => String(x.path || "").split("/").pop().split("@")[0];
  const DAY = 86_400_000, IST = 19_800_000, HOUR = 3_600_000;
  const dayStart = (now) => Math.floor((now + IST) / DAY) * DAY - IST;        // 12:00 AM India time
  // what of a GitHub run is kept: its own answer is 13 KB a run
  const briefRun = (r) => ({ id: String(r.id), workflow: r.workflow_id, file: fileOf(r), name: r.name, status: runStatus(r), note: r.conclusion || r.status,
    asked: r.created_at || r.run_started_at, started: r.run_started_at || r.created_at, updated: r.updated_at, done: r.status === "completed", url: r.html_url });

  // What changes rarely, read every 5 minutes: the workflows and the reports' times.
  async function slowPart(env) {
    const kept = await cached(env, "workspace:slow", 300_000);
    if (kept) return kept;
    const res = await github(env, `/repos/${repo}/actions/workflows?per_page=100`);
    const workflows = res.ok ? ((await res.json()).workflows || []).filter((w) => w.state === "active").map((w) => ({ id: w.id, name: w.name, file: fileOf(w) })) : [];
    const values = (keys) => Promise.all(Object.entries(keys).map(async ([key, name]) => ({ key, name, value: await env[kv].get(key, "json") })));
    const reports = (await values(REPORT_KEYS)).filter((r) => r.value).map(({ key, name, value }) => (
      { id: key, name, updated: value.published_at || null, notes: Array.isArray(value.notes) ? value.notes.slice(0, 5) : [] }));
    const out = { workflows, reports, status: res.status };
    if (res.ok) await keep(env, "workspace:slow", out);
    return out;
  }

  // The latest run of each workflow that has none on the first page of runs, remembered between looks (one GitHub call
  // each otherwise). A remembered run is asked again after an hour, or when so many runs came since that a newer one
  // may have gone past.
  async function latestRuns(env, workflows, page) {
    const now = Date.now(), seen = (await cached(env, "workspace:latest", 7 * DAY)) || {};
    const oldest = page.length ? Math.min(...page.map((r) => Date.parse(r.started))) : now;
    const latest = {};
    for (const r of page) if (!latest[r.workflow]) latest[r.workflow] = r;
    const missing = workflows.filter((w) => !latest[w.id] && !(seen[w.id]?.at >= oldest && now - seen[w.id].at < HOUR))
      .sort((a, b) => (seen[a.id]?.at || 0) - (seen[b.id]?.at || 0));
    const partial = missing.length > 25;           // one request may make 50 calls: the rest come with the next look
    const asked = Object.fromEntries(await Promise.all(missing.slice(0, 25).map(async (w) => {
      const r = await github(env, `/repos/${repo}/actions/workflows/${w.id}/runs?per_page=1&exclude_pull_requests=true`);
      const one = r.ok ? ((await r.json()).workflow_runs || [])[0] : undefined;
      return [w.id, r.ok ? { run: one ? briefRun(one) : null, at: now } : seen[w.id]];
    })));
    const known = Object.fromEntries(workflows.map((w) => [w.id, latest[w.id] ? { run: latest[w.id], at: now } : asked[w.id] || seen[w.id]]).filter(([, v]) => v));
    if (missing.length || page.some((r) => seen[r.workflow]?.run?.id !== latest[r.workflow].id)) await keep(env, "workspace:latest", known);
    return { latest: Object.fromEntries(Object.entries(known).map(([id, v]) => [id, v.run])), partial };
  }

  // Why a run went wrong, as the watcher noted it (src/edots/agents/watch.py note_incident): {run id: {what, cause, affected}}
  async function incidents(env, since) {
    const { results } = await env[db].prepare("SELECT text FROM agent_note WHERE kind='incident' AND updated>? ORDER BY updated DESC LIMIT 80")
      .bind(Math.floor(since / 1000)).all();
    const out = {};
    for (const { text } of results) {
      const m = /^\S+: \d{1,2} \w{3} run (\d+): (.*)$/s.exec(text);
      if (!m || out[m[1]]) continue;
      const [what, rest = ""] = m[2].split("🔍 Cause:"), [cause, affected = ""] = rest.split("📦 Affected:");
      out[m[1]] = { what: what.replace(/^❌\s*/, "").trim(), cause: cause.trim(), affected: affected.trim() };
    }
    return out;
  }

  async function waitingApprovals(env, allowed) {
    const { results } = await env[db].prepare("SELECT id,payload,expires FROM agent_approval WHERE status='pending' AND expires>? ORDER BY expires DESC LIMIT 50")
      .bind(Date.now()).all();
    return results.map((r) => {
      const a = JSON.parse(r.payload);
      return { id: r.id, action: a.action, inputs: a.inputs || {}, summary: a.summary || "", workflow: a.control?.operation || allowed[a.action]?.workflow || "",
               at: a.at || null, expires: r.expires };
    });
  }

  async function workspace(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    // seconds only: 12 while something runs, else 45
    const kept = await cached(env, "workspace", (v) => v.partial ? 2_000 : v.runs.some((r) => r.status === "running") ? 12_000 : 45_000);
    if (kept) return Response.json({ ...kept, connections: await connections(env) });
    const allowed = actions(env), now = Date.now(), today = dayStart(now);
    // only runs someone or the schedule started: the watcher checks every run with a run of its own, which would fill the page
    const [slow, rules, runRes, active, approvals, why] = await Promise.all([slowPart(env), control.rules(env),
      github(env, `/repos/${repo}/actions/runs?event=workflow_dispatch&per_page=80&exclude_pull_requests=true`),
      effectiveSchedule(env[db], schedule), waitingApprovals(env, allowed), incidents(env, now - 3 * DAY)]);
    const byFile = Object.fromEntries(rules.map((r) => [r.workflow, { key: r.action, auto: !r.ask, fields: allowed[r.action].fields || {} }]));
    const page = runRes.ok ? ((await runRes.json()).workflow_runs || []).map(briefRun) : [];
    const listed = slow.workflows.filter((w) => !PLUMBING.has(w.file));
    const { latest, partial } = runRes.ok ? await latestRuns(env, listed, page) : { latest: {}, partial: false };
    const workflows = listed.map((w) => {
      const r = latest[w.id], a = byFile[w.file];
      return { id: w.file.replace(/\.ya?ml$/, ""), name: w.name, file: w.file, marketplace: portalOf(w.name), status: r ? r.status : "none",
               updated: r ? r.updated : null, action: a?.key || null, auto: a?.auto || false, fields: a?.fields || {} };
    }).sort((a, b) => a.name.localeCompare(b.name));
    const names = Object.fromEntries(slow.workflows.map((w) => [w.id, w.name]));
    const all = new Map([...page, ...Object.values(latest).filter(Boolean)].filter((r) => !PLUMBING.has(r.file)).map((r) => [r.id, r]));
    // the whole day (the dashboard draws it), and at least the last 40
    const runs = [...all.values()].sort((x, y) => Date.parse(y.started) - Date.parse(x.started))
      .filter((r, i) => i < 40 || Date.parse(r.started) >= today).map((r) => ({
        id: r.id, controllable: Boolean(byFile[r.file]), action: byFile[r.file]?.key || null, workflow: names[r.workflow] || r.name, marketplace: portalOf(r.name),
        // asked: when it was first started; "Run again" moves GitHub's `started`, and the planned time it belongs to stays
        status: r.status, asked: r.asked, started: r.started, ended: r.done ? r.updated : null,
        minutes: r.done ? Math.max(0, Math.round((Date.parse(r.updated) - Date.parse(r.started)) / 60000)) : null,
        note: r.note, url: r.url, ...(why[r.id] ? { why: why[r.id] } : {}) }));
    // every run since `since` is in the list: only from there on can the page say that a scheduled one did not start
    const since = page.length < 80 ? 0 : Math.min(...page.map((r) => Date.parse(r.started)));
    const out = { at: now, today, since, ...(partial ? { partial } : {}), workflows, runs, approvals, reports: slow.reports, schedule: active,
                  github: slow.status === 200 && runRes.ok ? "ok" : `GitHub said ${slow.status}/${runRes.status}` };
    if (runRes.ok) await keep(env, "workspace", out);
    return Response.json({ ...out, connections: await connections(env) });
  }
  // The portal logins as the login check found them, and the Agent mode phone: read at each look, so a login made new shows at once.
  async function connections(env) {
    const [found, phone] = await Promise.all([logins.states(env), env[kv].get("phone_seen", "json")]);
    return [...found.map((l) => ({ id: l.id, name: l.name, state: l.state, available: ["ok", "soon", "info"].includes(l.state), detail: l.detail || `checked ${new Date(l.checked).toISOString()}`,
      checked: l.checked, connected: l.connected })), { name: "Agent mode phone", available: Boolean(phone && Date.now() - phone.at < 15 * 60 * 1000),
      detail: phone ? `${phone.device || "phone"} · last seen ${new Date(phone.at).toISOString()}` : "never seen" }];
  }

  // A run asked by an app user with workflows.run (the app API checked it): their tap is the approval.
  async function appRun(request, env) {
    if (!await authorised(request, env)) return bad("forbidden", 403);
    const req = await jsonBody(request).catch((e) => e);
    if (req instanceof Response) return req;
    if (!req.userId) return bad("verified app identity required", 403);
    try { return Response.json(await control.execute(env, { source: "app", userId: req.userId }, "workflow.run",
      { action: req.action, inputs: req.inputs || {} }, { preview: req.preview === true, confirmed: true })); }
    catch (e) { return bad(e.message || "The working did not start.", e.status || 502); }
  }

  // An approval decided in the app (approvals.decide checked by the app API): as a tap on Telegram would.
  async function appDecide(request, env) {
    if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
    const req = await jsonBody(request).catch((e) => e);
    if (req instanceof Response) return req;
    if (typeof req.approve !== "boolean" || !/^[a-f0-9-]{6,40}$/.test(String(req.id || ""))) return bad("invalid approval");
    const result = await resolveApproval(env, req.id, req.approve, "", {source:"app",userId:req.userId});
    if (result.status !== 200) return bad(result.error, result.status);
    const saved = result.saved;
    const who = esc(req.by || "someone");
    if (!req.approve) {
      await send(env, saved.chat, `✖️ <b>Rejected</b> in the eDots app by ${who}: ${esc(saved.action)}.`);
      return Response.json({ rejected: saved.action });
    }
    await send(env, saved.chat, `✅ <b>Approved</b> in the eDots app by ${who}: ${esc(result.workflow)} started.`);
    return Response.json({ started: result.workflow });
  }

  // A file the agent attached to an app answer (src/edots/agents/chat.py upload_files): stored with the answer
  // while the job runs, before it is marked done. base64 text in D1 (migration 0012), at most 1.4 MB a file.
  const FILE_DAYS = 30, FILE_MAX = 1400000, FILES_PER_ANSWER = 5;
  const FILE_TYPES = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp",
    xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", csv: "text/csv", txt: "text/plain",
    pdf: "application/pdf", json: "application/json", parquet: "application/vnd.apache.parquet" };
  async function appChatFile(request, database, id, now) {
    const input = await jsonBody(request, 2000000).catch((e) => e);
    if (input instanceof Response) return input;
    const name = String(input.name || "");
    const ext = (name.match(/\.([a-z0-9]{1,8})$/i) || [])[1]?.toLowerCase();
    if (!/^[^\\/:*?"<>|\x00-\x1f]{1,120}$/.test(name) || !FILE_TYPES[ext]) return bad("unsupported file");
    const data = String(input.data || "");
    if (!/^[A-Za-z0-9+/]+={0,2}$/.test(data)) return bad("invalid file data");
    const size = Math.floor(data.length * 3 / 4) - (data.endsWith("==") ? 2 : data.endsWith("=") ? 1 : 0);
    if (size < 1 || size > FILE_MAX) return bad(`a file is at most ${FILE_MAX} bytes`, 413);
    const job = await database.prepare(`SELECT id,(SELECT COUNT(*) FROM app_chat_file f WHERE f.job_id=app_chat_job.id) AS n
      FROM app_chat_job WHERE id=? AND status='running' AND created_at>?`).bind(id, now - 30 * 60000).first();
    if (!job) return bad("chat request expired or already answered", 409);
    if (job.n >= FILES_PER_ANSWER) return bad(`an answer carries at most ${FILES_PER_ANSWER} files`, 413);
    const fileId = crypto.randomUUID();
    await database.prepare(`INSERT INTO app_chat_file(id,job_id,name,mime,caption,size,data,created_at)
      VALUES(?,?,?,?,?,?,?,?)`).bind(fileId, id, name, FILE_TYPES[ext], String(input.caption || "").slice(0, 200),
      size, data, now).run();
    return Response.json({ id: fileId, size });
  }

  async function appChat(request, env, path) {
    if (!await authorised(request, env)) return bad("forbidden", 403);
    const database = env[db];
    const now = Date.now();
    if (path.startsWith("/api/app/chat/report/")) {
      const event = path.slice("/api/app/chat/report/".length);
      if (request.method !== "POST" || !/^[a-f0-9-]{36}$/.test(event)) return bad("unknown report", 404);
      const input = await jsonBody(request).catch((e) => e);
      if (input instanceof Response) return input;
      if (typeof input.text !== "string" || !input.text.trim() || input.text.length > 12000
          || !/^[a-f0-9-]{36}$/.test(input.id)) return bad("invalid report");
      const result = await database.prepare(`INSERT INTO app_chat_job(id,user_id,question,answer,status,created_at,updated_at)
        SELECT ?,u.id,'Daily sale report',?,'completed',?,? FROM agent_control_event e JOIN user u ON u.id=e.actor
        WHERE e.id=? AND e.operation='workflow.run' AND e.target='sale' AND e.created_at>?
        ON CONFLICT(id) DO NOTHING`).bind(input.id,input.text,now,now,event,now-86400000).run();
      if (!result.meta.changes && !await database.prepare("SELECT id FROM app_chat_job WHERE id=?").bind(input.id).first())
        return bad("report request expired or unavailable", 404);
      return Response.json({ saved: true });
    }
    const [id, part = ""] = path.slice("/api/app/chat/job/".length).split("/");
    if (path.startsWith("/api/app/chat/job/")) {
      if (!/^[0-9a-f-]{36}$/.test(id)) return bad("unknown chat request", 404);
      if (part === "file" && request.method === "PUT") return appChatFile(request, database, id, now);
      if (part) return bad("unknown chat request", 404);
      if (request.method === "GET") {
        const job = await database.prepare(`UPDATE app_chat_job SET status='running',updated_at=?
          WHERE id=? AND status='queued' AND created_at>? AND EXISTS (
            SELECT 1 FROM app_access a JOIN app_role r ON r.id=a.role_id
            WHERE a.user_id=app_chat_job.user_id AND a.status='active'
              AND EXISTS(SELECT 1 FROM json_each(r.permissions) WHERE value='agent.chat'))
          RETURNING id,user_id AS userId,question`).bind(now, id, now - 30 * 60000).first();
        return job ? Response.json(job) : bad("chat request expired or unavailable", 404);
      }
      if (request.method === "PUT") {
        const input = await jsonBody(request).catch((e) => e);
        if (input instanceof Response) return input;
        if (typeof input.answer !== "string" || !input.answer.trim() || input.answer.length > 12000
            || !["completed", "failed"].includes(input.status)) return bad("invalid chat result");
        const saved = await database.prepare(`UPDATE app_chat_job SET status=?,answer=?,updated_at=?
          WHERE id=? AND status='running' AND created_at>? RETURNING id`)
          .bind(input.status, input.answer, now, id, now - 30 * 60000).first();
        return saved ? Response.json({ saved: true }) : bad("chat request expired or already answered", 409);
      }
      return bad("method not allowed", 405);
    }
    const input = await jsonBody(request).catch((e) => e);
    if (input instanceof Response) return input;
    const userId = input.userId;
    if (typeof userId !== "string" || !userId || userId.length > 128) return bad("user required");
    const allowed = await database.prepare(`SELECT a.user_id FROM app_access a JOIN app_role r ON r.id=a.role_id
      WHERE a.user_id=? AND a.status='active'
        AND EXISTS(SELECT 1 FROM json_each(r.permissions) WHERE value='agent.chat')`).bind(userId).first();
    if (!allowed) return bad("chat not allowed", 403);
    await database.prepare(`UPDATE app_chat_job SET status='failed',answer='The agent did not finish in time. Please send your question again.',updated_at=?
      WHERE user_id=? AND status IN ('queued','running') AND created_at<=?`).bind(now, userId, now - 30 * 60000).run();
    if (path === "/api/app/chat/history") {
      await database.prepare("DELETE FROM app_chat_file WHERE created_at<?").bind(now - FILE_DAYS * 86400000).run();
      const { results } = await database.prepare(`SELECT id,question,answer,status,created_at,updated_at,run_id AS run,
        (SELECT json_group_array(json_object('id',f.id,'name',f.name,'mime',f.mime,'size',f.size,'caption',f.caption))
           FROM app_chat_file f WHERE f.job_id=app_chat_job.id) AS files
        FROM app_chat_job WHERE user_id=? ORDER BY created_at DESC,rowid DESC LIMIT 30`).bind(userId).all();
      return Response.json({ messages: results.reverse().map((m) => ({ ...m, files: JSON.parse(m.files || "[]") })) });
    }
    if (path === "/api/app/chat/stop") {
      // the question is closed first, so an answer that comes a moment later is refused (409) and nothing overwrites it
      const job = await database.prepare(`UPDATE app_chat_job SET status='failed',answer='Stopped.',updated_at=?
        WHERE user_id=? AND status IN ('queued','running') RETURNING id,run_id AS run`).bind(now, userId).first();
      if (!job) return bad("There is no question being answered.", 409);
      if (job.run) await github(env, `/repos/${repo}/actions/runs/${job.run}/cancel`, { method: "POST" }).catch(() => null);
      return Response.json({ stopped: job.id });
    }
    if (typeof input.text !== "string" || !input.text.trim() || input.text.trim().length > 2000) return bad("Enter a message of 1 to 2000 characters.");
    const requestId = crypto.randomUUID();
    // eDots (EDOTS_MODE, as for Telegram): "live" answers the app itself, so the request starts as running (eDots
    // saves its answer with PUT /api/app/chat/job/<id>); "shadow" runs eDots next to the Python agent, which answers.
    // EDOTS_APP_MODE switches the app apart from Telegram (unset = EDOTS_MODE).
    const edotsMode = String(env.EDOTS_APP_MODE || env.EDOTS_MODE || "off");
    const edotsChat = `app:${userId}:${requestId}`;
    try {
      await database.prepare(`INSERT INTO app_chat_job(id,user_id,question,status,created_at,updated_at)
        VALUES(?,?,?,?,?,?)`).bind(requestId, userId, input.text.trim(), edotsMode === "live" ? "running" : "queued", now, now).run();
    } catch (e) {
      if (String(e).includes("UNIQUE")) return bad("The agent is still answering your previous message.", 409);
      throw e;
    }
    if (edotsMode === "shadow") {
      await dispatch(env, "edots-chat.yml", { text: input.text.trim().slice(0, 1500), chat_id: edotsChat, mode: "shadow" })
        .catch((e) => console.log(`edots shadow run not started: ${e}`));
    }
    let started = false, run = null;
    try {
      const res = edotsMode === "live"
        ? await dispatch(env, "edots-chat.yml", { text: input.text.trim().slice(0, 1500), chat_id: edotsChat, mode: "live" })
        : await dispatch(env, chatWorkflow, { app_request: requestId, chat_id: `app:${requestId}` });
      started = accepted(res);
      run = started ? await startedRun(res) : null;
    } catch { /* mark the request failed below */ }
    if (!started) {
      await database.prepare("UPDATE app_chat_job SET status='failed',answer='The agent could not start. Please try again.',updated_at=? WHERE id=?")
        .bind(Date.now(), requestId).run();
      return bad("The agent could not start. Please try again.", 502);
    }
    if (run) await database.prepare("UPDATE app_chat_job SET run_id=? WHERE id=?").bind(run, requestId).run();
    return Response.json({ id: requestId, status: "queued", ...(run ? { run } : {}) }, { status: 202 });
  }

  async function changeResult(request, env) {
    if (!await authorised(request, env)) return bad("forbidden", 403);
    const input = await jsonBody(request).catch((e) => e);
    if (input instanceof Response) return input;
    const out = await changes.result(env, input);
    await forget(env);
    return out;
  }

  async function scheduleForReports(request, env) {
    if (!await authorised(request,env)) return bad("forbidden",403);
    const {results: history} = await env[db].prepare("SELECT id,enabled,cron,created_at,revision FROM agent_schedule_history ORDER BY created_at,revision").all();
    return Response.json({baseline:schedule,history,schedule:await effectiveSchedule(env[db],schedule)});
  }
  function route(request, env, path) {
    if (path === "/api/control/schedule" && request.method === "GET") return scheduleForReports(request,env);
    if (path === "/api/control" && request.method === "POST") return controlRoute(request, env);
    if (["/api/app/chat", "/api/app/chat/history", "/api/app/chat/stop"].includes(path) && request.method === "POST"
        || path.startsWith("/api/app/chat/job/") || path.startsWith("/api/app/chat/report/")) return appChat(request, env, path);
    if (path === "/api/ai" || path === "/api/chat/completions") return runAI(request, env);
    if (path === "/api/models" && request.method === "GET") return listModels(request, env);
    if (path === "/api/models" && request.method === "PUT") return putModels(request, env);
    if (path === "/api/approval") return saveApproval(request, env);
    if (path === "/api/memory" || path.startsWith("/api/memory/")) return memory(request, env, path);
    if (path === "/api/settings" && request.method === "GET") return settings(request, env);
    if (path === "/api/sms") return sms(request, env);
    if (path === "/api/sms/register") return smsRegister(request, env);
    if (path === "/api/sms/state") return smsState(request, env);
    if (path === "/api/run" && request.method === "POST") return runNow(request, env);
    if (path === "/api/change/result" && request.method === "POST") return changeResult(request, env);
    if (path === "/api/app/workspace" && request.method === "GET") return workspace(request, env);
    if (path === "/api/app/run" && request.method === "POST") return appRun(request, env);
    if (path === "/api/app/decide" && request.method === "POST") return appDecide(request, env);
    if (path === "/api/keys" || path === "/api/keys/report") return keys(request, env, path);
    return null;
  }

  return { route, ask, isTap, decide, runAI, saveApproval, memory, settings, control, telegramControl, obeys, addressed };
}
