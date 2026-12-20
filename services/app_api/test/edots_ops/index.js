// The worker's real /api/edots/* routes, plus stand-ins for worker/agent.js /api/app/chat, /api/app/chat/history
// and /api/app/decide that keep their state in memory. Every route needs the app API's WORKER_TOKEN.
import { makeEdots } from '../../../../worker/edots.js';

const edots = makeEdots({ token: (env) => env.DASHBOARD_TOKEN, db: 'AGENT_DB' });
const jobs = [];
const decided = [];

export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname;
    const routed = edots.route(request, env, path);
    if (routed) return routed;
    if (request.headers.get('Authorization') !== `Bearer ${env.DASHBOARD_TOKEN}`) return new Response('forbidden', { status: 403 });
    if (path === '/test/decided') return Response.json({ decided });
    const input = request.method === 'POST' ? await request.json() : {};
    if (path === '/api/app/chat') {
      const now = Date.now();
      // a question with "[done]" in it is answered at once; any other one stays queued
      const done = input.text.includes('[done]');
      const job = { id: crypto.randomUUID(), user: input.userId, question: input.text, status: done ? 'completed' : 'queued',
        answer: done ? `Answer to: ${input.text}` : null, created_at: now, updated_at: now + 1000, files: [] };
      jobs.push(job);
      return Response.json({ id: job.id, status: 'queued' }, { status: 202 });
    }
    if (path === '/api/app/chat/history') {
      return Response.json({ messages: jobs.filter((j) => j.user === input.userId).map(({ user, ...j }) => j) });
    }
    if (path === '/api/app/decide') {
      if (input.id === 'dead00000000') return Response.json({ error: 'expired or already decided' }, { status: 404 });
      decided.push({ id: input.id, approve: input.approve, userId: input.userId, by: input.by });
      return Response.json(input.approve ? { started: 'ajio-spf.yml' } : { rejected: 'ajiospf' });
    }
    return new Response('not found', { status: 404 });
  },
};
