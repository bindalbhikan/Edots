import react from '@vitejs/plugin-react';
import type { Plugin } from 'vite';
import { defineConfig } from 'vitest/config';

// `npm run dev` answers /api/* itself with made-up data (web/dev/mock.ts): no account, no real number, nothing started.
const madeUp: Plugin = {
  name: 'made-up-api',
  // `?phone=on` in the address: the page as the app on a phone shows it, with a made-up phone (web/dev/phone.ts)
  transformIndexHtml: (_, { originalUrl = '' }) => (/[?&]phone=/.test(originalUrl) ? [{ tag: 'script', attrs: { type: 'module' }, injectTo: 'head-prepend', children: `import { samplePhone } from '/dev/phone.ts'; samplePhone(new URLSearchParams(location.search).get('phone'));` }] : []),
  configureServer(server) {
    server.middlewares.use('/api', async (req, res) => {
      const { answer } = await server.ssrLoadModule('/dev/mock.ts') as typeof import('./web/dev/mock.ts');
      let body = '';
      for await (const chunk of req) body += chunk;
      const { status, value } = answer(req.method || 'GET', '/api' + (req.url || ''), body ? JSON.parse(body) : undefined);
      res.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(value));
    });
  },
};

export default defineConfig({
  root: 'web',
  plugins: [react(), madeUp],
  // nothing inline: the page's own rule (web/public/_headers) allows scripts, styles and fonts only as files of this site
  build: { outDir: '../dist', emptyOutDir: true, assetsInlineLimit: 0, modulePreload: { polyfill: false } },
  test: { root: '.', include: ['test/**/*.test.{ts,tsx}'], environment: 'jsdom', restoreMocks: true },
});
