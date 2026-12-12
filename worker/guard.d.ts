/** Shared checks (worker/guard.js), typed for the app API. */
export function clientIp(request: Request): string;
export function withinLimit(db: D1Database, key: string, limit: number, seconds: number): Promise<boolean>;
export function sha256Hex(text: string): Promise<string>;
export function newToken(): string;
