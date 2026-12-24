import { render, screen } from '@testing-library/react';
import { expect, test, vi } from 'vitest';
import { Whole } from '../web/ui/broken.tsx';

test('a page that cannot be drawn says so instead of staying empty', () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  const Bad = () => { throw new Error('no such figure'); };
  render(<Whole><Bad /></Whole>);
  expect(screen.getByRole('alert').textContent).toContain('This page could not be shown');
  expect(screen.getByRole('button').textContent).toBe('Load again');
});
