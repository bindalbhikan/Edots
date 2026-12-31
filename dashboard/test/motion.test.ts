// @vitest-environment jsdom
// Movement only answers a press: without it, or for who wants none, everything still works at once.
import { afterEach, expect, test, vi } from 'vitest';
import { arrive, feelPresses, move, slide } from '../web/lib/motion.ts';

afterEach(() => { vi.unstubAllGlobals(); document.body.innerHTML = ''; });
const look = (less: boolean) => vi.stubGlobal('matchMedia', () => ({ matches: less }));
const box = (animate?: unknown) => Object.assign(document.createElement('div'), animate ? { animate } : {}) as HTMLElement;

test('nothing moves for who asks for less motion, nor where the browser cannot', async () => {
  const animate = vi.fn(() => ({ finished: Promise.resolve() }));
  look(true); await move(box(animate), []); expect(animate).not.toHaveBeenCalled();
  look(false); await move(box(), []); await move(null, []);
  await move(box(animate), []); expect(animate).toHaveBeenCalledTimes(1);
  await move(box(() => ({ finished: Promise.reject(new Error('cancelled')) })), []);
});

test("the line of the tabs starts where the last one was; a page's blocks come in, its name does not", () => {
  look(false);
  const animate = vi.fn((_frames: Keyframe[], _options: KeyframeAnimationOptions) => ({ finished: Promise.resolve() }));
  const row = (left: number) => { const r = document.createElement('nav'), a = box(animate); a.setAttribute('aria-current', 'page'); Object.defineProperties(a, { offsetLeft: { value: left }, offsetWidth: { value: 50 } }); r.append(a); return r; };
  slide(row(0), 'Parts'); expect(animate).not.toHaveBeenCalled();
  slide(row(80), 'Parts'); expect(animate.mock.calls[0][0][0].transform).toBe('translateX(-80px) scaleX(1)');
  animate.mockClear();
  const main = document.createElement('main'); main.innerHTML = '<div class="page"><header class="page-head"></header></div>'; main.firstElementChild!.append(box(animate), box(animate));
  arrive(main); expect(animate).toHaveBeenCalledTimes(2);
});

test('a phone ticks once for a press that does something, and not for the rest', () => {
  const vibrate = vi.fn(); Object.defineProperty(navigator, 'vibrate', { value: vibrate, configurable: true });
  document.body.innerHTML = '<button class="pick">A</button><p>words</p><label class="switch"><input type="checkbox"></label>';
  const stop = feelPresses();
  document.querySelector<HTMLElement>('.pick')!.click(); document.querySelector('p')!.click(); expect(vibrate).toHaveBeenCalledTimes(1);
  document.querySelector('input')!.click(); expect(vibrate).toHaveBeenCalledTimes(2);
  stop(); document.querySelector<HTMLElement>('.pick')!.click(); expect(vibrate).toHaveBeenCalledTimes(2);
});
