import type { Env } from './auth';
import { attachment } from './disposition';
import { chargeR2, reserveStorage, RELEASE_LIMITS, ReleaseLimitError } from './release_limits';
import { clientIp, withinLimit } from '../../../worker/guard.js';

const files: Record<string, string> = { android: 'ULTRON.apk', windows: 'ULTRON-Windows.zip', macos: 'ULTRON-macOS.zip', linux: 'ULTRON-Linux.tar.gz' };
const keyPattern = /^releases\/[1-9][0-9]{0,9}\/(android|windows|macos|linux)\/[a-f0-9]{64}\/ULTRON[\w.-]*$/;
const fail = (error: string, status = 400) => Response.json({ error }, { status });

// The bytes R2 answered for a Range request: "bytes=5-" is {offset} to the end, "bytes=-5" is {suffix}.
export function servedRange(range: R2Range, size: number): { offset: number; length: number } {
  if ('suffix' in range) {
    const length = Math.min(range.suffix, size);
    return { offset: size - length, length };
  }
  const offset = range.offset ?? 0;
  return { offset, length: Math.min(range.length ?? size - offset, size - offset) };
}

// Frees what a platform no longer serves: completed builds other than `current` and unfinished uploads of
// older builds. Each R2 object is deleted (or its upload aborted; both free operations) before its
// storage reservation is released, so a reservation is never dropped while its bytes may remain.
async function freeReplaced(env: Env, bucket: R2Bucket, platform: string, current: string, build: number) {
  const { results } = await env.DB.prepare(`SELECT id,object_key AS key,upload_id AS uploadId,status FROM release_upload
    WHERE object_key LIKE ? AND object_key<>?`).bind(`releases/%/${platform}/%`, current).all<{ id: string; key: string; uploadId: string | null; status: string }>();
  for (const row of results) {
    if (!keyPattern.test(row.key) || row.key.split('/')[2] !== platform) continue;
    if (row.status === 'completed') await bucket.delete(row.key);
    else if (Number(row.key.split('/')[1]) < build && row.uploadId) await bucket.resumeMultipartUpload(row.key, row.uploadId).abort();
    else continue;                 // a newer build still uploading keeps its reservation
    await env.DB.prepare('DELETE FROM release_upload WHERE id=?').bind(row.id).run();
  }
}

export async function releases(request: Request, env: Env): Promise<Response | null> {
  try { return await releaseRoute(request, env); }
  catch (error) {
    if (error instanceof ReleaseLimitError) return fail(error.message, 429);
    throw error; // A failed accounting query stops the request before another R2 call.
  }
}

// R2 is reached only after a durable allowance is claimed. Public bucket URLs must stay disabled.
async function releaseRoute(request: Request, env: Env): Promise<Response | null> {
  const url = new URL(request.url);
  const path = url.pathname;
  if (!path.startsWith('/api/releases/')) return null;
  if (!env.RELEASES) return fail('App update storage is not enabled yet.', 503);
  const bucket = env.RELEASES;
  if (path === '/api/releases/latest' && request.method === 'GET') {
    const platform = url.searchParams.get('platform') || '';
    if (!Object.hasOwn(files, platform)) return fail('Unknown platform.');
    const release = await env.DB.prepare('SELECT version,build,sha256,size,object_key AS objectKey,published FROM app_release WHERE platform=?').bind(platform).first();
    if (!release) return fail('No update has been published for this platform yet.', 404);
    return Response.json({ ...release, url: new URL('/api/releases/files/' + release.objectKey, url.origin).href });
  }
  if (path.startsWith('/api/releases/files/') && ['GET', 'HEAD'].includes(request.method)) {
    const key = path.slice('/api/releases/files/'.length);
    if (!keyPattern.test(key)) return fail('Unknown release.', 404);
    if (!await withinLimit(env.DB, 'release:' + clientIp(request), RELEASE_LIMITS.downloadsPerAddressHour, 3600))
      return fail('Too many update downloads from this address. Try again in an hour.', 429);
    await chargeR2(env.DB, 'B');
    const object = request.method === 'HEAD' ? await bucket.head(key) : await bucket.get(key, { range: request.headers });
    if (!object) return fail('Release file is unavailable.', 404);
    const headers = new Headers({ 'Content-Type': 'application/octet-stream', 'Accept-Ranges': 'bytes',
      'Content-Disposition': attachment(key.split('/').pop()!), ETag: object.httpEtag });
    const range = request.method === 'GET' && request.headers.has('Range') && 'range' in object && object.range ? servedRange(object.range, object.size) : undefined;
    headers.set('Content-Length', String(range ? range.length : object.size));
    if (range) headers.set('Content-Range', `bytes ${range.offset}-${range.offset + range.length - 1}/${object.size}`);
    return new Response('body' in object ? object.body as ReadableStream : null, { status: range ? 206 : 200, headers });
  }
  if (!env.WORKER_TOKEN || request.headers.get('Authorization') !== 'Bearer ' + env.WORKER_TOKEN) return fail('Forbidden.', 403);
  if (path === '/api/releases/usage' && request.method === 'GET') {
    const storage = await env.DB.prepare('SELECT COALESCE(SUM(size),0) AS reserved FROM release_upload').first();
    const { results } = await env.DB.prepare('SELECT period,kind,used FROM release_usage ORDER BY period DESC,kind LIMIT 4').all();
    return Response.json({ limits: RELEASE_LIMITS, storage, operations: results });
  }
  if (path === '/api/releases/upload' && request.method === 'POST') {
    const data = await request.json() as Record<string, unknown>;
    const { platform, version, sha256, size, build } = data;
    if (typeof platform !== 'string' || !Object.hasOwn(files, platform) || typeof version !== 'string' || !/^\d+\.\d+\.\d+$/.test(version) ||
        typeof sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(sha256) || !Number.isSafeInteger(build) || Number(build) < 1 ||
        Number(build) > 2147483647 || !Number.isSafeInteger(size) || Number(size) < 1 || Number(size) > RELEASE_LIMITS.maxFileBytes) return fail('Invalid release or file exceeds the free update budget.');
    const key = `releases/${build}/${platform}/${sha256}/${files[platform]}`;
    // Count the operation first; a rejected storage reservation must not consume space.
    await chargeR2(env.DB, 'A');
    const reservation = await reserveStorage(env.DB, key, Number(size));
    const upload = await bucket.createMultipartUpload(key, { storageClass: 'Standard',
      customMetadata: { platform, version, sha256, size: String(size), build: String(build), reservation } });
    await env.DB.prepare('UPDATE release_upload SET upload_id=? WHERE id=?').bind(upload.uploadId, reservation).run();
    return Response.json({ key, uploadId: upload.uploadId });
  }
  const key = url.searchParams.get('key') || '';
  const uploadId = url.searchParams.get('uploadId') || '';
  if (!keyPattern.test(key) || !uploadId || uploadId.length > 1000) return fail('Invalid upload.');
  const reserved = await env.DB.prepare("SELECT id,size FROM release_upload WHERE object_key=? AND upload_id=? AND status='pending'").bind(key, uploadId).first<{ id: string; size: number }>();
  if (!reserved) return fail('Unknown or completed upload.', 409);
  const upload = bucket.resumeMultipartUpload(key, uploadId);
  const count = Math.ceil(reserved.size / RELEASE_LIMITS.partBytes);
  if (path === '/api/releases/upload' && request.method === 'PUT') {
    const part = Number(url.searchParams.get('part'));
    const expected = part === count ? reserved.size - (count - 1) * RELEASE_LIMITS.partBytes : RELEASE_LIMITS.partBytes;
    const length = Number(request.headers.get('Content-Length'));
    if (!Number.isInteger(part) || part < 1 || part > count || length !== expected || !request.body) return fail('Part does not match its storage reservation.');
    const bytes = await request.arrayBuffer();
    if (bytes.byteLength !== expected) return fail('Part size does not match.');
    await chargeR2(env.DB, 'A');
    return Response.json(await upload.uploadPart(part, bytes));
  }
  if (path === '/api/releases/complete' && request.method === 'POST') {
    const { parts } = await request.json() as { parts: R2UploadedPart[] };
    if (!Array.isArray(parts) || parts.length !== count ||
        parts.some((p, i) => !p || p.partNumber !== i + 1 || typeof p.etag !== 'string')) return fail('Invalid upload parts.');
    await chargeR2(env.DB, 'A');
    await upload.complete(parts);
    // Read the persisted object: multipart completion responses can omit custom metadata.
    await chargeR2(env.DB, 'B');
    const object = await bucket.head(key);
    if (!object) return fail('Completed upload is not available; not published.');
    const meta = object.customMetadata || {};
    if (object.size !== reserved.size || meta.reservation !== reserved.id) return fail('Release does not match its reservation; not published.');
    const [saved] = await env.DB.batch([
      env.DB.prepare(`INSERT INTO app_release(platform,version,build,sha256,size,object_key,published) VALUES(?,?,?,?,?,?,?)
        ON CONFLICT(platform) DO UPDATE SET version=excluded.version,build=excluded.build,sha256=excluded.sha256,
        size=excluded.size,object_key=excluded.object_key,published=excluded.published WHERE excluded.build>app_release.build
        RETURNING build`)
        .bind(meta.platform, meta.version, Number(meta.build), meta.sha256, object.size, key, Date.now()),
      env.DB.prepare("UPDATE release_upload SET status='completed' WHERE id=?").bind(reserved.id),
    ]);
    if (!saved.results.length) {
      // a newer build is already published: this one is never served, so its object and space are freed
      await bucket.delete(key);
      await env.DB.prepare('DELETE FROM release_upload WHERE id=?').bind(reserved.id).run();
      return Response.json({ skipped: meta.platform, build: Number(meta.build), reason: 'A newer build is already published.' });
    }
    await freeReplaced(env, bucket, meta.platform, key, Number(meta.build));
    return Response.json({ published: meta.platform, build: Number(meta.build) });
  }
  return fail('Unknown release route.', 404);
}
