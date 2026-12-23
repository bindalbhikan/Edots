/** Shared checks (worker/guard.js), typed for the app API. */
export function clientIp(request: Request): string;
export function withinLimit(db: D1Database, key: string, limit: number, seconds: number): Promise<boolean>;
export function sha256Hex(text: string): Promise<string>;
export function deviceOf(id: unknown): Promise<{ hash: string | null; code: string }>;
export function newToken(): string;
export function sameSecret(given: string | null | undefined, expected: string | null | undefined): Promise<boolean>;
export function hasBearer(request: Request, secret: string | null | undefined): Promise<boolean>;
