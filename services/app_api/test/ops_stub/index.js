// Answers like worker/agent.js /api/app/*: only with the app API's WORKER_TOKEN. The dashboard's Telegram links are the real code.
import { answerLink } from '../../../../worker/link.js';

export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname;
    if (path === '/api/link') return answerLink(request, env, (chat) => ['owner-chat', 'extra-chat'].includes(chat));
    if (request.headers.get('Authorization') !== 'Bearer test-worker-token') return new Response('forbidden', { status: 403 });
    if (path === '/api/app/workspace' && request.method === 'GET') return Response.json({ at: 123, today: 100, workflows: [{id:'sale'}], runs: [{id:'run'}], approvals: [{id:'approval'}], reports: [{id:'report'}], connections: [{id:'connection'}], schedule: [{id:'schedule'}], github: 'ok' });
    if (path === '/api/app/run' && request.method === 'POST') return Response.json({ started: 'sale.yml' });
    if (path === '/api/app/chat' || path === '/api/app/chat/history') {
      const input = await request.json();
      if (path.endsWith('/history')) return Response.json({ messages: [{ id: 'test', question: input.userId, answer: 'A private reply', status: 'completed' }] });
      return Response.json({ id: input.userId, status: 'queued' }, { status: 202 });
    }
    if (path === '/api/app/chat/stop') return Response.json({ stopped: (await request.json()).userId });
    if (path === '/api/app/decide') return Response.json({ error: 'expired or already decided' }, { status: 404 });
    return new Response('not found', { status: 404 });
  },
};
