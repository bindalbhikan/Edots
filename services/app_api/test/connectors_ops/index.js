// Answers like worker/connectors.js, with its state in memory; every route needs the app API's WORKER_TOKEN.
// GET /test/calls lists what the app API forwarded (method, path, body), so a test can check it.
const connectors = new Map([
  ['github', { id: 'github', kind: 'github', name: 'GitHub', url: 'https://api.githubcopilot.com/mcp/', auth: 'token',
    account: 'bindalbhikan', services: [], tools: {}, tool_cache: [], enabled: true, status: 'connected', last_error: '',
    revision: 1 }],
]);
const catalog = [
  { kind: 'github', name: 'GitHub', auth: 'token', services: [], default_url: 'https://api.githubcopilot.com/mcp/', multiple: false },
  { kind: 'google', name: 'Google', auth: 'oauth', services: ['gmail', 'drive', 'calendar', 'docs', 'meet'], default_url: '',
    multiple: true },
];
const calls = [];

export default {
  async fetch(request, env) {
    if (request.headers.get('Authorization') !== `Bearer ${env.DASHBOARD_TOKEN}`) return new Response('forbidden', { status: 403 });
    const path = new URL(request.url).pathname;
    if (path === '/test/calls') return Response.json({ calls });
    const text = request.method === 'GET' || request.method === 'DELETE' ? '' : await request.text();
    const input = text ? JSON.parse(text) : {};
    calls.push({ method: request.method, path, body: input });
    if (path === '/api/edots/connectors' && request.method === 'GET') {
      // a careless worker would leak these; the app API must strip them
      return Response.json({ connectors: [...connectors.values()].map((c) => ({ ...c, secret_ct: 'xx', access_ct: 'yy' })), catalog });
    }
    const m = path.match(/^\/api\/edots\/connectors\/([a-z][a-z0-9_]{1,31})(?:\/(secret|oauth|check|session))?$/);
    if (!m) return Response.json({ error: 'not found' }, { status: 404 });
    const [, id, extra] = m;
    const saved = connectors.get(id);
    if (!extra && request.method === 'PUT') {
      const current = saved ? saved.revision : 0;
      if (input.revision !== current) return Response.json({ error: 'stale', revision: current }, { status: 409 });
      const row = { ...(saved || { tool_cache: [], status: 'needs_auth', account: '', last_error: '' }), ...input, id,
        revision: current + 1 };
      connectors.set(id, row);
      return Response.json({ connector: row });
    }
    if (!extra && request.method === 'DELETE') {
      if (!saved) return Response.json({ error: 'not found' }, { status: 404 });
      connectors.delete(id);
      return Response.json({ deleted: true });
    }
    if (extra === 'secret' && request.method === 'PUT') {
      if (!saved) return Response.json({ error: 'not found' }, { status: 404 });
      saved.status = 'connected';
      // echoes the token on purpose: the app API must never pass it back
      return Response.json({ connector: { ...saved, token: input.token }, token: input.token });
    }
    if (extra === 'oauth' && request.method === 'POST') {
      if (id.startsWith('shopify')) {
        if (!input.shop) return Response.json({ error: "Type the store's name" }, { status: 400 });
        return Response.json({ url: `https://${input.shop}.myshopify.com/admin/oauth/authorize?state=test-${id}` });
      }
      if (id === 'huggingface') return Response.json({ fallback: 'token', error: 'No MCP sign-in; paste a token instead.' });
      return Response.json({ url: `https://accounts.google.com/o/oauth2/v2/auth?state=test-${id}` });
    }
    if (extra === 'session' && request.method === 'POST') {
      if (input.seller === '999') return Response.json({ error: 'This is seller 999' }, { status: 409 });
      return Response.json({ id: 'myntra', name: 'Myntra MAIN', seller: input.seller, checking: true });
    }
    if (extra === 'check' && request.method === 'POST') {
      if (!['myntra', 'myntra_dbcc', 'ajio', 'flipkart'].includes(id)) {
        return Response.json({ error: 'Check again is for the session portals' }, { status: 400 });
      }
      return Response.json({ started: true });
    }
    return Response.json({ error: 'not found' }, { status: 404 });
  },
};
