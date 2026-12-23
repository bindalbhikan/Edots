// Panels over the page live in its address (?run=123, ?working=sale, ?ask=1), so a reload or a shared link shows the same.
import { useCallback } from 'react';
import { useLocation, useSearchParams } from 'wouter';

export type Panel = { run?: string; working?: string; ask?: string };
export function useOpen() {
  const [, set] = useSearchParams();
  return useCallback((panel: Panel = {}) => set(new URLSearchParams(panel as Record<string, string>), { replace: true }), [set]);
}
/** Goes to the change box with the request already written. */
export function useAskForChange() {
  const [, go] = useLocation();
  return useCallback((text = '') => go(text ? `/changes?text=${encodeURIComponent(text)}` : '/changes'), [go]);
}
