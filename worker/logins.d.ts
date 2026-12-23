/** Shared JavaScript worker module, also read by the dashboard's sample data. */
export interface PortalWindow { open: string; cookies: string; need: string[]; who: { from: string; url: string; headers: Record<string, string>; find: string[] } }
export function loginId(name: unknown): string;
export function partnerKey(account: string): string | null;
export function wayOf(id: string): { window?: PortalWindow; key?: string; perSeller?: true; secrets?: string[] };
