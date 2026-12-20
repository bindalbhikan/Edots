/** eDots routes (worker/edots.js), typed for the app API and its tests. */
export const PROVIDERS: Set<string>;
export function makeEdots(options?: {
  token?: (env: Record<string, unknown>) => string | undefined;
  db?: string;
  bodyLimit?: number;
  stepKeepDays?: number;
  callKeepDays?: number;
  trimChance?: number;
  mcpDailyCalls?: number;
}): {
  route(request: Request, env: Record<string, unknown>, path: string): Promise<Response> | null;
};
