// One control service for app buttons, Telegram commands, approvals and chat tools.
export class ControlError extends Error {
  constructor(status, message) { super(message); this.status = status; }
}
export const CONTROL_OPERATIONS = {
  "workflow.run": { permission: "workflows.run", changes: true, about: "Start an allowed working", fields: ["action", "inputs"] },
  "workflow.cancel": { permission: "workflows.run", changes: true, about: "Cancel a running working", fields: ["runId"] },
  "workflow.rerun": { permission: "workflows.run", changes: true, about: "Run a completed working again", fields: ["runId"] },
  "workflow.steps": { permission: "workflows.read", changes: false, about: "Read the steps of one run", fields: ["runId"] },
  "schedule.list": { permission: "schedule.read", changes: false, about: "Read the effective schedule", fields: [] },
  "schedule.set": { permission: "agent.manage", changes: true, about: "Pause, resume or move a scheduled task to an existing trigger time", fields: ["id", "enabled", "cron", "revision"] },
  "model.get": { permission: "agent.tools.read", changes: false, about: "Read the shared model settings", fields: [] },
  "model.set": { permission: "agent.manage", changes: true, about: "Save model, tier and fallback order", fields: ["model", "tier", "order", "revision"] },
  "models.list": { permission: "agent.tools.read", changes: false, about: "List provider models", fields: [] },
  "models.refresh": { permission: "agent.manage", changes: true, about: "Refresh provider model lists", fields: [] },
  "keys.list": { permission: "agent.tools.read", changes: false, about: "List key status and last four characters only", fields: [] },
  "keys.remove": { permission: "agent.manage", changes: true, about: "Remove a stored model key", fields: ["id"] },
  "keys.change": { permission: "agent.manage", changes: true, about: "Reset or reorder a stored key", fields: ["id", "move", "reset"] },
  "memory.list": { permission: "agent.tools.read", changes: false, about: "Read shared agent notes", fields: ["kind", "search"] },
  "memory.remove": { permission: "memory.manage", changes: true, about: "Remove a shared note", fields: ["id"] },
  "phones.list": { permission: "phone.manage", changes: false, about: "Read SMS phones", fields: [] },
  "phones.block": { permission: "phone.manage", changes: true, about: "Block or unblock an SMS phone", fields: ["id", "blocked", "revision"] },
  "phoneAgents.list": { permission: "phone.manage", changes: false, about: "Read Agent mode phones", fields: [] },
  "phoneAgents.revoke": { permission: "phone.manage", changes: true, about: "Revoke an Agent mode phone", fields: ["id"] },
  "rules.list": { permission: "agent.tools.read", changes: false, about: "Read which workings may start without asking", fields: [] },
  // own: only the owner's own tap or command does it. A chat request (a model's words) and an extra chat are refused, they
  // cannot even propose it (worker/changes.js, docs/apps/dashboard.md)
  "rules.set": { permission: "agent.manage", changes: true, own: true, about: "Let a working start without asking, or make it ask first", fields: ["action", "ask"] },
  "change.list": { permission: "agent.tools.read", changes: false, about: "Read the code changes: being built, ready, live", fields: [] },
  "change.ask": { permission: "agent.manage", changes: true, about: "Ask for a code change; it comes back as a pull request", fields: ["request"] },
  "change.check": { permission: "agent.manage", changes: true, about: "Run the checks of a code change", fields: ["pr"] },
  "change.live": { permission: "agent.manage", changes: true, own: true, about: "Make a checked code change live", fields: ["pr", "sha"] },
  "change.undo": { permission: "agent.manage", changes: true, own: true, about: "Take a live code change back", fields: ["pr"] },
  "change.drop": { permission: "agent.manage", changes: true, own: true, about: "Throw a code change away", fields: ["pr"] },
  // GitHub's secrets and variables (worker/github.js). sealed: its arguments are never kept, so it cannot wait for a yes
  "github.list": { permission: "agent.manage", changes: false, own: true, about: "Read which GitHub secrets and variables are set", fields: [] },
  "github.secret": { permission: "agent.manage", changes: true, own: true, sealed: true, about: "Change a GitHub secret", fields: ["name", "sealed", "keyId"] },
  "github.variable": { permission: "agent.manage", changes: true, own: true, sealed: true, about: "Change a GitHub variable", fields: ["name", "value"] },
  "github.token": { permission: "agent.manage", changes: true, own: true, sealed: true, about: "Give eDots another GitHub token", fields: ["token"] },
};

// GitHub answers a start with 200 and the run's id (return_run_details), or with 204 where it does not name the run.
export const accepted = (res) => res.status === 200 || res.status === 204;
export async function startedRun(res) {
  if (res.status !== 200) return null;
  const id = String((await res.json().catch(() => null))?.workflow_run_id || "");
  return /^[1-9][0-9]{0,19}$/.test(id) ? id : null;
}

export async function effectiveSchedule(database, schedule) {
  const { results } = await database.prepare("SELECT id,enabled,cron,revision FROM agent_schedule").all();
  const changes = new Map(results.map((r) => [r.id, r]));
  return schedule.map((s) => {
    // saved under the run's own fixed id: editing its time or inputs in the code keeps a pause
    // (migration 0015 moved the states saved under the older keys made from those fields)
    const id = s.id, saved = changes.get(id);
    const cron = saved?.cron || s.cron;
    const [minute, hour] = String(cron || "").split(/\s+/).map(Number);
    const time = Number.isFinite(minute + hour) ? (hour * 60 + minute + 330) % 1440 : null;
    const clock = time === null ? "" : String(Math.floor(time / 60)).padStart(2, "0") + ":" + String(time % 60).padStart(2, "0");
    const suffix = String(s.ist || "").replace(/^.*? [AP]M\s*/i, "");
    const human = time === null ? s.ist : ((Math.floor(time / 60) % 12) || 12) + ":" + String(time % 60).padStart(2, "0") + (time >= 720 ? " PM" : " AM");
    return { ...s, id, cron, clock, enabled: saved ? Boolean(saved.enabled) : true, revision: saved?.revision || 0,
      ist: human + (suffix && suffix !== s.ist ? " " + suffix : "") };
  });
}

// What a Telegram chat in EXTRA_CHAT_IDS (an allowed chat that is not an owner chat) may do itself:
// start and follow workings and answer its own approvals. Every other change it asks for is
// proposed to the owner chat; reads of keys, notes, models and phones are refused.
export const EXTRA_CHAT_PERMISSIONS = ["workflows.read", "workflows.run", "schedule.read", "approvals.read", "approvals.decide"];

export function makeControl({ repo, actions, github, dispatch, allowedChat, ownerChat = allowedChat, database, invalidate, schedule = [], delegate, propose, changes, repository }) {
  const fail = (status, message) => { throw new ControlError(status, message); };
  const ids = schedule.map((s) => s.id);
  if (ids.some((id) => typeof id !== "string" || !/^[a-z0-9][a-z0-9-]{0,63}$/.test(id)) || new Set(ids).size !== ids.length) {
    throw new Error("Every scheduled run needs its own fixed id (lower-case letters, digits and -).");
  }
  async function actor(env, context) {
    if (context?.source === "system") return { source: "system", id: "scheduler", name: "Scheduler", permissions: ["workflows.run"] };
    if (context?.source === "telegram") {
      if (!allowedChat(env, context.chatId)) fail(403, "This Telegram chat is not allowed.");
      const owner = ownerChat(env, context.chatId);
      return { source: "telegram", id: "telegram:" + context.chatId, chatId: String(context.chatId),
        name: owner ? "Telegram owner" : "Telegram chat", permissions: owner ? ["*"] : EXTRA_CHAT_PERMISSIONS, asksOwner: !owner };
    }
    let userId = context?.userId;
    if (context?.source === "job") {
      const job = await database(env).prepare("SELECT user_id FROM app_chat_job WHERE id=? AND status='running' AND created_at>?")
        .bind(context.jobId, Date.now() - 1800000).first();
      if (!job) fail(403, "The chat request is expired or unavailable.");
      userId = job.user_id;
    } else if (context?.source !== "app") fail(403, "A verified identity is required.");
    if (typeof userId !== "string" || !userId || userId.length > 128) fail(403,"A verified account is required.");
    const row = await database(env).prepare("SELECT u.id,u.name,r.permissions FROM user u JOIN app_access a ON a.user_id=u.id JOIN app_role r ON r.id=a.role_id WHERE u.id=? AND a.status='active'")
      .bind(userId).first();
    const permissions = row ? JSON.parse(row.permissions) : [];
    if (!permissions.includes("app.access") || context?.source === "job" && !permissions.includes("agent.chat")) fail(403, "Your account cannot use these controls.");
    return { source: "app", id: row.id, userId: row.id, name: row.name, permissions };
  }
  const can = (who, permission) => who.permissions.includes("*") || who.permissions.includes(permission);
  // May this action start without asking? The owner's own rule (agent_rule), else agent.toml's `auto`. An action marked
  // always_ask there (code changes, deploys, outside connector calls) always asks.
  async function mayStart(env, name) {
    const action = actions(env)[name];
    if (!action || action.always_ask) return false;
    const rule = await database(env)?.prepare("SELECT ask FROM agent_rule WHERE action=?").bind(name).first();
    return rule ? !rule.ask : Boolean(action.auto);
  }
  async function rules(env) {
    const { results } = await database(env).prepare("SELECT action,ask FROM agent_rule").all();
    const own = new Map(results.map((r) => [r.action, Boolean(r.ask)]));
    return Object.entries(actions(env)).map(([action, a]) => ({ action, about: a.about || "", workflow: a.workflow,
      usual: a.always_ask || !a.auto, ask: Boolean(a.always_ask) || (own.get(action) ?? !a.auto), fixed: Boolean(a.always_ask) }));
  }
  async function catalog(env, context) {
    const who = await actor(env, context);
    return {
      operations: Object.fromEntries(Object.entries(CONTROL_OPERATIONS).filter(([, o]) => can(who, o.permission))),
      actions: can(who, "workflows.read") || can(who, "workflows.run") ? actions(env) : {},
      schedule: can(who, "schedule.read") ? await effectiveSchedule(database(env), schedule) : [],
      times: can(who, "schedule.read") ? [...new Set(schedule.map((s) => s.cron))].sort() : [],
    };
  }
  function plan(env, operation, args) {
    const definition = CONTROL_OPERATIONS[operation];
    if (!definition) fail(400, "Choose an operation from the control catalog.");
    if (!args || typeof args !== "object" || Array.isArray(args)) fail(400, "Arguments must be an object.");
    if (Object.keys(args).some((key) => !definition.fields.includes(key))) fail(400, "Unknown operation argument.");
    const out = { operation, args };
    if (operation === "workflow.run") {
      const available = actions(env);
      const action = Object.hasOwn(available, args.action || "") ? available[args.action] : null;
      if (!action) fail(400, "This working is not in the shared action catalog.");
      const input = args.inputs ?? {};
      if (!input || typeof input !== "object" || Array.isArray(input) ||
          Object.keys(input).some((k) => !(action.inputs || []).includes(k))) fail(400, "This working does not accept those inputs.");
      if (Object.values(input).some((v) => !["string", "number", "boolean"].includes(typeof v) || String(v).length > 1000)) fail(400, "Invalid workflow input.");
      out.workflow = action.workflow;
      out.inputs = Object.fromEntries(Object.entries(input).map(([k, v]) => [k, String(v)]));
      out.auto = Boolean(action.auto);
      out.chat = Boolean(action.chat);
    }
    if (["workflow.cancel", "workflow.rerun", "workflow.steps"].includes(operation) && !/^[1-9][0-9]{0,19}$/.test(String(args.runId || ""))) fail(400, "Choose a valid run.");
    if (operation === "rules.set") {
      const available = actions(env), action = Object.hasOwn(available, args.action || "") ? available[args.action] : null;
      if (!action) fail(400, "This working is not in the shared action catalog.");
      if (typeof args.ask !== "boolean") fail(400, "Choose whether it asks first.");
      if (action.always_ask) fail(400, "This one always asks first.");
    }
    if (operation === "change.ask") {
      if (typeof args.request !== "string" || args.request.trim().length < 10 || args.request.trim().length > 4000) {
        fail(400, "Describe the change in 10 to 4,000 characters.");
      }
    }
    if (["change.check", "change.live", "change.undo", "change.drop"].includes(operation) && (!Number.isSafeInteger(args.pr) || args.pr < 1)) fail(400, "Choose a change from the list.");
    if (operation === "change.live" && !/^[0-9a-f]{40}$/.test(String(args.sha || ""))) fail(400, "Refresh the change before making it live.");
    if (operation.startsWith("github.")) {
      if (!repository) fail(503, "GitHub's keys are not set up on this worker.");
      repository.check(operation, args);
    }
    if (operation === "schedule.set") {
      if (!schedule.some((s) => s.id === args.id)) fail(400, "Unknown scheduled task.");
      if (typeof args.enabled !== "boolean" || !Number.isSafeInteger(args.revision) || args.revision < 0) fail(400, "Choose enabled state and current revision.");
      if (args.cron !== undefined && !schedule.some((s) => s.cron === args.cron)) fail(400, "Choose a time from the existing cron triggers.");
    }
    return out;
  }
  async function execute(env, context, operation, args = {}, options = {}) {
    let who = await actor(env, context);
    const definition = CONTROL_OPERATIONS[operation];
    if (!definition) fail(403, "Your role does not allow this operation.");
    if (definition.own && (context?.source === "job" || who.asksOwner)) fail(403, "Only you can do this yourself, on the dashboard.");
    if (definition.sealed && context?.source !== "app") fail(403, "Change this on the dashboard. A chat would keep what you type.");
    if (!can(who, definition.permission)) {
      // a change an extra chat asked for runs only once someone allowed to make it approved it
      if (who.asksOwner && options.approver && can(options.approver, definition.permission)) who = options.approver;
      else if (!(who.asksOwner && definition.changes)) fail(403, "Your role does not allow this operation.");
    }
    const prepared = plan(env, operation, args);
    if (operation === "workflow.run") prepared.auto = await mayStart(env, args.action);
    if (options.preview && definition.sealed) return { preview: true, message: "Preview only. Nothing was started or changed." };
    if (options.preview) return { preview: true, plan: prepared, message: "Preview only. Nothing was started or changed." };
    const toOwner = !can(who, definition.permission);
    if (definition.changes && (toOwner || !options.confirmed && !(operation === "workflow.run" && prepared.auto))) {
      if (!propose || definition.sealed) fail(409, "Confirm this operation before it can run.");
      return propose(env, who, operation, args, { toOwner });
    }
    const event = crypto.randomUUID();
    if (definition.changes) await database(env).prepare("INSERT INTO agent_control_event(id,actor,operation,target,status,created_at) VALUES(?,?,?,?,'processing',?)")
      .bind(event, who.id, operation, String(args.action || args.runId || args.id || args.pr || args.name || operation), Date.now()).run();
    try {
      let result;
      if (operation === "workflow.run") {
        const inputs = { ...prepared.inputs };
        if (who.chatId && prepared.chat) inputs.chat_id = who.chatId;
        if (who.source === "app" && args.action === "sale" && !inputs.snapshot && !inputs.sjit_request) {
          inputs.chat_id = `report:${event}`;
        }
        const r = await dispatch(env, prepared.workflow, inputs);
        if (!accepted(r)) {
          const error = new ControlError(502,"GitHub did not confirm the run (" + r.status + "). Check run history before retrying.");
          error.retryable = r.status >= 400 && r.status < 500;
          throw error;
        }
        const run = await startedRun(r);
        result = { started: prepared.workflow, inputs: prepared.inputs, ...(run ? { run } : {}) };
        await changes?.remember(env, who, prepared, run);
      } else if (["workflow.cancel", "workflow.rerun"].includes(operation)) {
        const r = await github(env, "/repos/" + repo + "/actions/runs/" + args.runId);
        if (!r.ok) fail(404, "The run could not be found.");
        const run = await r.json();
        const file = String(run.path || "").split("/").pop().split("@")[0];
        if (!Object.values(actions(env)).some((a) => a.workflow === file) || run.event === "pull_request" ||
            run.head_repository?.full_name && run.head_repository.full_name !== repo) fail(403, "This run is outside the shared action catalog.");
        if (operation === "workflow.cancel" && run.status === "completed" ||
            operation === "workflow.rerun" && run.status !== "completed") fail(409, "Refresh the run; its state does not allow this operation.");
        const verb = operation === "workflow.cancel" ? "cancel" : "rerun";
        const changed = await github(env, "/repos/" + repo + "/actions/runs/" + args.runId + "/" + verb, { method: "POST" });
        if (![201, 202].includes(changed.status)) fail(502, "GitHub did not confirm " + verb + ". Check run history before retrying.");
        result = { [verb]: String(args.runId) };
      } else if (operation === "workflow.steps") {
        const r = await github(env, "/repos/" + repo + "/actions/runs/" + args.runId + "/jobs?per_page=30");
        if (!r.ok) fail(r.status === 404 ? 404 : 502, "The run's steps could not be read.");
        const state = (x) => x.status !== "completed" ? (x.status === "in_progress" ? "running" : "waiting")
          : x.conclusion === "success" ? "done" : x.conclusion === "skipped" ? "skipped" : x.conclusion === "cancelled" ? "stopped" : "failed";
        result = { runId: String(args.runId), jobs: ((await r.json()).jobs || []).map((j) => ({ name: j.name, state: state(j),
          started: j.started_at || null, ended: j.completed_at || null,
          steps: (j.steps || []).map((s) => ({ name: s.name, state: state(s), started: s.started_at || null, ended: s.completed_at || null })) })) };
      } else if (operation === "rules.list") {
        result = { rules: await rules(env) };
      } else if (operation === "rules.set") {
        const usual = !actions(env)[args.action].auto;
        await (args.ask === usual
          ? database(env).prepare("DELETE FROM agent_rule WHERE action=?").bind(args.action)
          : database(env).prepare(`INSERT INTO agent_rule(action,ask,updated_at,updated_by) VALUES(?,?,?,?) ON CONFLICT(action)
              DO UPDATE SET ask=excluded.ask,updated_at=excluded.updated_at,updated_by=excluded.updated_by`)
            .bind(args.action, args.ask ? 1 : 0, Date.now(), who.id)).run();
        result = { saved: true, action: args.action, ask: args.ask };
      } else if (operation.startsWith("change.")) {
        if (!changes) fail(503, "Code changes are not set up on this worker.");
        result = await changes.run(env, who, operation, args);
      } else if (operation.startsWith("github.")) {
        result = await repository.run(env, who, operation, args);
      } else if (operation === "schedule.list") {
        result = { schedule: await effectiveSchedule(database(env), schedule) };
      } else if (operation === "schedule.set") {
        const claim = crypto.randomUUID();
        const changed = await database(env).batch([database(env).prepare("INSERT INTO agent_schedule(id,enabled,cron,revision,updated_at,updated_by,change_id) SELECT ?,?,?,1,?,?,? WHERE ?=0 OR EXISTS(SELECT 1 FROM agent_schedule WHERE id=? AND revision=?) ON CONFLICT(id) DO UPDATE SET enabled=excluded.enabled,cron=excluded.cron,revision=agent_schedule.revision+1,updated_at=excluded.updated_at,updated_by=excluded.updated_by,change_id=excluded.change_id WHERE agent_schedule.revision=? RETURNING revision")
          .bind(args.id, args.enabled ? 1 : 0, args.cron || null, Date.now(), who.id, claim, args.revision, args.id, args.revision, args.revision),
          database(env).prepare("INSERT INTO agent_schedule_history(change_id,id,enabled,cron,created_at,revision) SELECT change_id,id,enabled,cron,updated_at,revision FROM agent_schedule WHERE change_id=?").bind(claim),
        ]);
        if (!changed[0].results.length) fail(409, "The schedule changed. Refresh before saving.");
        result = { saved: true, revision: changed[0].results[0].revision };
      } else {
        if (!delegate) fail(503, "This control service is unavailable.");
        result = await delegate(env, who, operation, args);
      }
      if (definition.changes) {
        await database(env).prepare("UPDATE agent_control_event SET status='completed' WHERE id=?").bind(event).run();
        await invalidate(env);
      }
      return result;
    } catch (error) {
      if (definition.changes) await database(env).prepare("UPDATE agent_control_event SET status='uncertain' WHERE id=?").bind(event).run();
      throw error;
    }
  }
  return { actor, catalog, execute, plan, can, mayStart, rules };
}
