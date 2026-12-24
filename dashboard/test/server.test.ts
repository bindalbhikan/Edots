// @vitest-environment node
import { describe, expect, test } from 'vitest';
// @ts-expect-error the server is plain JavaScript
import server from '../src/index.js';

const ask = (path: string, type: string) => (server as any).fetch(new Request(`https://page.test${path}`), {
  ASSETS: { fetch: async () => new Response('x', { headers: { 'Content-Type': type, 'Cache-Control': 'public, max-age=31536000, immutable' } }) },
}) as Promise<Response>;

describe('a file of the page', () => {
  test('is passed on as it is, and kept by the browser', async () => {
    const got = await ask('/assets/index-a.js', 'text/javascript');
    expect([got.status, got.headers.get('Cache-Control')]).toEqual([200, 'public, max-age=31536000, immutable']);
  });
  test('that is not there yet is a 404 nobody keeps, never the start page', async () => {
    const got = await ask('/assets/index-b.js', 'text/html; charset=utf-8');
    expect([got.status, got.headers.get('Cache-Control')]).toEqual([404, 'no-store']);
  });
});
