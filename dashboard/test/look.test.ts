// The look keeps its rules (docs/apps/dashboard.md, "How it looks"): four sizes of type, two weights beside the plain one,
// space in steps of 8 (4 inside small things), and glass only through its own names.
import { readFileSync } from 'node:fs';
import { expect, test } from 'vitest';
import { AREAS } from '../web/lib/pages.ts';

const styles = ['base', 'kit', 'charts', 'views', 'motion'].map((name) => ({ name, text: readFileSync(`web/styles/${name}.css`, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '') }));
const all = (pattern: RegExp) => styles.flatMap(({ name, text }) => [...text.matchAll(pattern)].map((m) => ({ name, at: m[0], value: m[1] })));

test('type has four sizes and three weights', () => {
  expect(all(/font-size: ([^;}]+)/g).filter((m) => !/^(var\(--(title|figure|body|small)\)|inherit)$/.test(m.value.trim()))).toEqual([]);
  expect(all(/font-weight: ([^;}]+)/g).filter((m) => !/^(var\(--(medium|strong)\)|400)$/.test(m.value.trim()))).toEqual([]);
});

test('space goes in steps of 8, and 4 inside small things', () => {
  const spaces = all(/(?<![\w-])(?:(?:row-|column-)?gap|(?:padding|margin)(?:-[a-z]+)*): ([^;}]+)/g);
  expect(spaces.length).toBeGreaterThan(200);
  const off = spaces.filter((m) => [...m.value.matchAll(/([\d.]+)rem/g)].some(([, rem]) => { const px = Number(rem) * 16; return px !== 4 && px % 8 !== 0; }));
  expect(off).toEqual([]);
});

test('what blurs the page behind it says so by the one name, so it can be switched off', () => {
  expect(all(/backdrop-filter: ([^;})]+\)?)/g).filter((m) => m.name !== 'base' && m.value !== 'var(--blur)')).toEqual([]);
});

test('what a page is for fits one line of a phone', () => {
  expect(AREAS.flatMap((a) => a.parts).map((p) => p.about).filter((about) => about.length > 48)).toEqual([]);
});
