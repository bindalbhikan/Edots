/** eDots connector routes (worker/connectors.js), typed for the app API and its tests. */
export interface ConnectorKind {
  kind: string;
  name: string;
  description: string;
  type: 'builtin' | 'mcp' | 'session';
  auth: 'none' | 'token' | 'oauth' | 'session';
  default_url: string;
  multiple: boolean;
  services: string[];
  workings: string[];
  status: 'available' | 'coming';
}
export const CATALOG: ConnectorKind[];
export const SESSION_ROWS: { id: string; kind: string; account: string }[];
export function b64url(bytes: Uint8Array): string;
export function pkceChallenge(verifier: string): Promise<string>;
export function parseWwwAuthenticate(header: string | null | undefined): Record<string, string>;
export function safeHttpsUrl(text: string): URL | null;
export function canonicalResource(text: string): string;
export function protectedResourceUrls(server: string): string[];
export function authServerMetadataUrls(issuer: string): string[];
export function normalizeShop(input: unknown): string | null;
export function shopifyHmacValid(params: URLSearchParams, secret: string | null | undefined): Promise<boolean>;
export function portalIds(name: string): string[];
export function googleScopes(services?: string[]): string;
export function makeConnectors(options?: {
  token?: (env: Record<string, unknown>) => string | undefined;
  db?: string;
  kv?: string;
  tell?: (env: Record<string, unknown>, login: string, by: string) => Promise<unknown>;
  dispatch?: (env: Record<string, unknown>, workflow: string, inputs: Record<string, string>) => Promise<unknown>;
  fetchImpl?: (input: string | URL | Request, init?: RequestInit) => Promise<Response>;
  bodyLimit?: number;
  callKeepDays?: number;
  trimChance?: number;
}): {
  route(request: Request, env: Record<string, unknown>, path: string): Promise<Response> | null;
};
