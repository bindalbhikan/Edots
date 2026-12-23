// Requests to this site's own worker (dashboard/src/index.js), which passes them on as the signed-in person.
export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) { super(message); this.status = status; }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  let r: Response;
  try {
    r = await fetch(path, { method, headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body) });
  } catch {
    throw new ApiError(0, navigator.onLine === false ? 'You are offline. This page updates again once you are connected.' : 'eDots could not be reached. Try again.');
  }
  const data = await r.json().catch(() => null) as { error?: string } | null;
  if (!r.ok) throw new ApiError(r.status, data?.error || `eDots answered ${r.status}. Try again.`);
  return data as T;
}

export const get = <T>(path: string) => request<T>('GET', path);
export const post = <T>(path: string, body: unknown = {}) => request<T>('POST', path, body);
export const put = <T>(path: string, body: unknown) => request<T>('PUT', path, body);
export const patch = <T>(path: string, body: unknown) => request<T>('PATCH', path, body);
export const remove = <T>(path: string) => request<T>('DELETE', path);
/** One of the shared controls (worker/control.js). A tap here is the confirmation; `preview` only checks the request. */
export const control = <T>(operation: string, args: Record<string, unknown> = {}, preview = false) =>
  post<T>('/api/agent/control', { operation, args, preview, confirmed: !preview });
export const sentence = (error: unknown) => (error instanceof Error ? error.message : 'Something went wrong. Try again.');
