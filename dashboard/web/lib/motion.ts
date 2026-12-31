// Small movements that answer a press. They say what happened, never more: under a third of a second, and none at all for
// who asks the device for less motion, or where the browser cannot do them. What CSS can do by itself is in styles/motion.css.
export const SOFT = 'cubic-bezier(.2, .8, .2, 1)';

const still = () => typeof matchMedia !== 'function' || matchMedia('(prefers-reduced-motion: reduce)').matches;

/** Moves one element; resolves when it is done, at once when nothing moves. */
export async function move(el: Element | null | undefined, frames: Keyframe[], options: KeyframeAnimationOptions = {}): Promise<void> {
  if (!el || still() || typeof el.animate !== 'function') return;
  try { await el.animate(frames, { duration: 200, easing: SOFT, ...options }).finished; } catch { /* taken away meanwhile */ }
}

/** A new page's blocks come up one after the other; its name and tabs stay where they are. */
export function arrive(main: Element | null) {
  [...(main?.querySelectorAll('.page > :not(.page-head, .tabs, .subtabs, .ask-bar)') || [])].slice(0, 6)
    .forEach((el, i) => { void move(el, [{ opacity: 0, translate: '0 8px' }, { opacity: 1, translate: '0 0' }], { duration: 240, delay: i * 24, fill: 'backwards' }); });
}

// where the line under each row of tabs was, also when the row was drawn anew with the page
const lines = new Map<string, { left: number; width: number }>();
/** The line under the open tab slides over from the one before. */
export function slide(row: Element, name: string) {
  const one = row.querySelector<HTMLElement>('[aria-current]');
  if (!one) return;
  const now = { left: one.offsetLeft, width: one.offsetWidth }, was = lines.get(name);
  lines.set(name, now);
  if (!was || !now.width || !was.width || (was.left === now.left && was.width === now.width)) return;
  void move(one, [{ transform: `translateX(${was.left - now.left}px) scaleX(${was.width / now.width})` }, { transform: 'none' }], { pseudoElement: '::before', duration: 260 });
}

const touch = (pattern: number | number[]) => { try { navigator.vibrate?.(pattern); } catch { /* not on this device */ } };
/** A short tick in the hand for what was pressed, a double one for what went wrong. Only phones have it. */
export const tick = () => touch(8);
export const knock = () => touch([24, 48, 24]);
/** One listener for the whole page: the bar, switches, choices, and the button that does it. */
export function feelPresses() {
  const press = (e: Event) => { if ((e.target as Element).closest?.(e.type === 'change' ? '.switch' : '.bar a, .pick, .btn-main, .btn-stop, summary')) tick(); };
  document.addEventListener('click', press);
  document.addEventListener('change', press);
  return () => { document.removeEventListener('click', press); document.removeEventListener('change', press); };
}
