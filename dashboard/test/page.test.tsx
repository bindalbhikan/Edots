// The page as a person uses it: signing in, reading, and every kind of change. The server is web/dev/mock.ts.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import { App } from '../web/app.tsx';
import { answer, freshLogins, github, numbers, owner, workspace } from '../web/dev/mock.ts';
import { madeUpPhone, putPhone } from '../web/dev/phone.ts';
import { client } from '../web/lib/data.ts';
import { AREAS, MOVED, pathOf } from '../web/lib/pages.ts';
import { numbersOf } from '../web/lib/portals.ts';
import type { User } from '../web/lib/types.ts';

// Flex and Cocoblu show once Amazon is open
const PLACES = ['Myntra', 'Flipkart', 'AJIO', 'Meesho', 'Amazon', 'Nykaa', 'Snapdeal', 'Other portals'];

// the afternoon of one Wednesday, whatever the real hour: the sample day's runs are always there
const afternoon = vi.hoisted(() => { const set = () => vi.setSystemTime(new Date('2026-12-23T15:40:00+05:30')); set(); return set; });

type Sent = { method: string; path: string; body: any };
let sent: Sent[] = [], instead: (r: Sent) => { status: number; value: unknown } | undefined = () => undefined;
const asked = (path: string, method = 'GET') => sent.filter((s) => s.path.split('?')[0] === path && s.method === method);
const changed = () => sent.filter((s) => s.method !== 'GET' && !(s.path === '/api/agent/control' && /\.(list|steps)$/.test(s.body.operation)));

beforeEach(() => {
  afternoon();                                         // a test that used other timers has put the real clock back
  sent = []; instead = () => undefined;
  answer('POST', '/api/session', {});                  // signed in, unless a test says otherwise
  freshLogins();
  localStorage.clear(); history.replaceState(null, '', '/');
  // jsdom has no top layer
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; };
  HTMLElement.prototype.showPopover = HTMLElement.prototype.hidePopover = () => undefined;
  Element.prototype.scrollIntoView = () => undefined;
  vi.stubGlobal('fetch', async (path: string, init: RequestInit = {}) => {
    const r: Sent = { method: init.method || 'GET', path, body: init.body ? JSON.parse(String(init.body)) : undefined };
    sent.push(r);
    const { status, value } = instead(r) || answer(r.method, path, r.body);
    return new Response(JSON.stringify(value), { status });
  });
  vi.spyOn(console, 'error').mockImplementation((...a) => { throw new Error(`console.error: ${a.join(' ')}`); });
});
afterEach(() => { cleanup(); delete (window as any).edotsPhone; client.clear(); vi.unstubAllGlobals(); });

const open = (at = '/') => { history.replaceState(null, '', at); return render(<QueryClientProvider client={client}><App /></QueryClientProvider>); };
const as = (user: Partial<User> | null, link = false) => { instead = (r) => (r.path === '/api/session' && r.method === 'GET' ? (link ? { status: 200, value: { link: true } } : user ? { status: 200, value: { user: { ...owner, ...user } } } : { status: 401, value: { error: 'Sign in to continue.' } }) : undefined); };
const press = async (name: RegExp | string, where: ReturnType<typeof within> | typeof screen = screen) => { const b = await where.findByRole('button', { name }); await act(async () => { fireEvent.click(b); }); };
const rail = () => within(screen.getAllByRole('navigation', { name: 'Pages' })[0]);

describe('the morning brief', () => {
  test('Today shows it, an unread figure is a dash, and yesterday\'s brief is gone', async () => {
    open();
    const block = within(await screen.findByRole('region', { name: 'Morning brief' }));
    expect(block.getByText('368')).toBeTruthy();
    expect(block.getByText('AJIO: down 60% (84 → 34)')).toBeTruthy();
    cleanup(); client.clear();
    instead = (r) => (r.path === '/api/data' ? { status: 200, value: { ...numbers(), brief: { ...(numbers() as any).brief, due: null } } } : undefined);
    open();
    expect(within(await screen.findByRole('region', { name: 'Morning brief' })).getByText('Could not be read')).toBeTruthy();
    cleanup(); client.clear();
    instead = (r) => (r.path === '/api/data' ? { status: 200, value: { ...numbers(), brief: { ...(numbers() as any).brief, published_at: '2026-12-22T10:02:00' } } } : undefined);
    open();
    await screen.findByRole('table', { name: 'Portals' });
    expect(screen.queryByRole('region', { name: 'Morning brief' })).toBeNull();
  });
  test('Sign out is beside the name and on the phone\'s Menu page', async () => {
    open('/more');
    expect((await screen.findAllByRole('button', { name: 'Sign out' })).length).toBe(2);
    await act(async () => { fireEvent.click(screen.getAllByRole('button', { name: 'Sign out' })[1]); });
    expect(await screen.findByLabelText('Username')).toBeTruthy();
  });
});

describe('refreshing the day so far', () => {
  const region = async () => within(await screen.findByRole('region', { name: 'The day so far' }));
  const state = (over: object) => { instead = (r) => (r.path === '/api/data' ? { status: 200, value: { ...numbers(), day: { ...(numbers() as any).day, ...over } } } : undefined); };
  test('it starts the quiet run, waits, and is ready again once the new figures are there', async () => {
    state({ at: '2026-12-23T15:01:00' });
    open();
    await press('Refresh', await region());
    expect(changed()).toEqual([{ method: 'POST', path: '/api/workflows/run', body: { action: 'sla', inputs: { refresh: '1' }, preview: false } }]);
    expect(((await region()).getByRole('button', { name: 'Refreshing' }) as HTMLButtonElement).disabled).toBe(true);
    state({ at: '2026-12-23T15:41:00' });
    await act(async () => { await client.invalidateQueries({ queryKey: ['numbers'] }); });
    expect(await (await region()).findByRole('button', { name: 'Refresh' })).toBeTruthy();
    expect((await region()).getByText(/Up to 3:41/)).toBeTruthy();
  });
  test('a run that failed is said, and the old figures stay', async () => {
    state({ at: '2026-12-23T15:01:00' });
    open();
    await press('Refresh', await region());
    const run = workspace().runs.filter((r) => r.action === 'sla' && r.status === 'running').sort((a, b) => Number(b.id) - Number(a.id))[0], was = instead;
    instead = (r) => (r.path === '/api/workspace' ? { status: 200, value: { ...workspace(), runs: [{ ...run, status: 'failed' }] } } : was(r));
    await act(async () => { await client.invalidateQueries({ queryKey: ['workspace'] }); });
    expect(await screen.findByText(/could not be refreshed/)).toBeTruthy();
    expect((await region()).getByText(/Up to 3:01/)).toBeTruthy();
    expect((await region()).getByRole('button', { name: 'Refresh' })).toBeTruthy();
  });
  test('who may not start a working has no such button', async () => {
    as({ permissions: ['app.access', 'reports.read'] });
    open();
    expect((await region()).queryByRole('button', { name: 'Refresh' })).toBeNull();
  });
  test('before the first run of the day the block and its button are there, without yesterday\'s figures', async () => {
    state({ at: '2026-12-22T20:03:00' });
    open();
    expect((await region()).getByText(/have not been read yet\. They come by themselves with the run at 4:30\sPM\. Refresh reads them now/)).toBeTruthy();
    expect((await region()).queryByRole('table')).toBeNull();
    await press('Refresh', await region());
    expect(changed()).toEqual([{ method: 'POST', path: '/api/workflows/run', body: { action: 'sla', inputs: { refresh: '1' }, preview: false } }]);
    expect((await region()).getByRole('button', { name: 'Refreshing' })).toBeTruthy();
    state({ at: '2026-12-23T15:41:00' });
    await act(async () => { await client.invalidateQueries({ queryKey: ['numbers'] }); });
    expect(await (await region()).findByRole('table', { name: 'The day so far' })).toBeTruthy();
    expect((await region()).getByRole('button', { name: 'Refresh' })).toBeTruthy();
  });
  test('with no figures at all the block still says so', async () => {
    instead = (r) => (r.path === '/api/data' ? { status: 200, value: { ...numbers(), day: null } } : undefined);
    open();
    expect((await region()).getByText(/have not been read yet/)).toBeTruthy();
    expect((await region()).getByRole('button', { name: 'Refresh' })).toBeTruthy();
  });
});

describe('the door', () => {
  test('a wrong password says so, the right one opens Today', async () => {
    as(null);
    open();
    fireEvent.change(await screen.findByLabelText('Username'), { target: { value: ' asha ' } });
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'wrong' } });
    await press('Sign in');
    expect((await screen.findByRole('alert')).textContent).toBe('The username or password is not right.');
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'right one' } });
    await press('Sign in');
    expect(await screen.findByRole('heading', { level: 1, name: /Asha$/ })).toBeTruthy();
    expect(asked('/api/session', 'POST').at(-1)!.body).toEqual({ username: 'asha', password: 'right one' });
    fireEvent.click(rail().getByText('Settings'));
    await press('Sign out on this device');
    expect(await screen.findByLabelText('Username')).toBeTruthy();
    expect(client.getQueryCache().getAll().filter((q) => q.state.data !== undefined).map((q) => q.queryKey[0])).toEqual(['session']);      // nothing of theirs is left
  });
  test('a Telegram link shows the numbers and nothing else', async () => {
    as(null, true);
    open('/workings');
    expect(await screen.findByText('Units a day in', { exact: false })).toBeTruthy();
    expect(rail().getAllByRole('link').map((a) => a.textContent)).toEqual(['eDots', ...PLACES, 'Sale', 'Stuck orders', 'Returns', 'Money', 'Stock', 'Sign in']);
    expect(location.pathname).toBe('/sale');
    expect(new Set(sent.map((s) => s.path))).toEqual(new Set(['/api/session', '/api/data']));
  });
  test('someone without a role waits', async () => {
    as({ status: 'pending', permissions: [], roleId: 'pending' });
    open();
    expect(await screen.findByRole('heading', { name: 'Almost there' })).toBeTruthy();
    expect(sent).toHaveLength(1);
  });
  test('a role sees and asks only for what it may', async () => {
    as({ permissions: ['app.access', 'reports.read', 'workflows.read', 'schedule.read'] });
    open('/workings');
    await screen.findByRole('heading', { name: 'Daily sale' });
    expect(rail().getAllByRole('link').map((a) => a.textContent)).toEqual(['eDots', 'Today', 'Workings', ...PLACES, 'Sale', 'Stuck orders', 'Returns', 'Money', 'Stock', 'Settings']);
    expect(screen.queryByRole('button', { name: /^Run / })).toBeNull();
    fireEvent.click(within(screen.getByRole('navigation', { name: 'Parts of Workings' })).getByText('Schedule'));
    await screen.findByRole('heading', { name: '10:00 AM' });
    expect(screen.queryByRole('switch')).toBeNull();
    expect(sent.some((s) => /chat|settings|keys|admin/.test(s.path) || s.method !== 'GET')).toBe(false);
  });
});

test('every page and panel opens without an error, with one title and a name on every control', async () => {
  const pages = ['/', ...AREAS.flatMap((a) => a.parts.map((p) => pathOf(a, p))), '/workings', '/schedule', '/changes', '/more', '/?ask=1', '/?run=5000', '/?working=sale', '/?working=nothing',
    ...['you', 'github', 'alone', 'model', 'keys', 'memory', 'people', 'roles', 'phones', 'connections', 'activity'].map((p) => `/settings/${p}`)];
  for (const at of pages) {
    open(at);
    await waitFor(() => { expect(screen.queryAllByRole('status', { hidden: true }).filter((s) => /^Loading/.test(s.textContent || ''))).toEqual([]); expect(document.querySelectorAll('h1')).toHaveLength(1); }, { timeout: 3000 });
    for (const control of document.querySelectorAll('button, a, input, select, textarea')) {
      if ((control as HTMLElement).hidden) continue;
      const name = control.getAttribute('aria-label') || control.textContent || (control as HTMLInputElement).labels?.[0]?.textContent;
      expect(name?.trim(), `${at}: ${control.outerHTML.slice(0, 120)}`).toBeTruthy();
    }
    cleanup();
  }
  expect(changed()).toEqual([]);                       // looking around never changes anything
});

describe('what needs you', () => {
  test('approving answers that one request, once', async () => {
    open();
    expect(document.title).toBeDefined();
    const row = (await screen.findByRole('heading', { name: 'OMSGuru inventory push asks to start' })).closest('li')!;
    await press('Approve', within(row));
    await waitFor(() => expect(screen.queryByRole('heading', { name: 'OMSGuru inventory push asks to start' })).toBeNull());
    expect(changed()).toEqual([{ method: 'POST', path: '/api/approvals/decide', body: { id: 'aa11bb22cc33', approve: true } }]);
  });
  test('a refusal is shown in the server\'s words', async () => {
    instead = (r) => (r.path === '/api/workflows/run' ? { status: 409, value: { error: 'It is running already.' } } : undefined);
    open('/?working=sale');
    await press('Start');
    expect(await screen.findByText('It is running already.')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Start' })).toBeTruthy();
  });
});

describe('changing things', () => {
  test('a working starts with the settings filled in, and then shows its run', async () => {
    open('/workings');
    await press('Run Daily sale');
    const from = await screen.findByLabelText(/^From/);
    expect(from.getAttribute('type')).toBe('date');
    fireEvent.change(from, { target: { value: '2026-12-01' } });
    await press('Start');
    await waitFor(() => expect(location.search).toMatch(/^\?run=\d+$/));
    expect(await screen.findByText('Run the working')).toBeTruthy();
    expect(changed()).toEqual([{ method: 'POST', path: '/api/workflows/run', body: { action: 'sale', inputs: { from: '2026-12-01' }, preview: false } }]);
  });
  test('pausing asks first, resuming does not; both carry the revision seen', async () => {
    open('/schedule');
    const sale = await screen.findByRole('switch', { name: 'Daily sale at 3:30 PM' });
    fireEvent.click(sale);
    await press('Cancel');
    expect(changed()).toEqual([]);
    fireEvent.click(sale);
    await press('Pause it');
    await waitFor(() => expect((screen.getByRole('switch', { name: 'Daily sale at 3:30 PM' }) as HTMLInputElement).checked).toBe(false));
    fireEvent.click(screen.getByRole('switch', { name: 'Daily sale at 3:30 PM' }));
    await waitFor(() => expect((screen.getByRole('switch', { name: 'Daily sale at 3:30 PM' }) as HTMLInputElement).checked).toBe(true));
    expect(changed().map((s) => [s.body.operation, s.body.args.enabled, s.body.args.revision, s.body.confirmed])).toEqual([['schedule.set', false, 0, true], ['schedule.set', true, 1, true]]);
  });
  test('a change goes live only after a second yes, and exactly as it was checked', async () => {
    open('/changes');
    await press('Make it live');
    await press('Cancel');
    expect(changed()).toEqual([]);
    await press('Make it live');
    await press('Make it live', within(screen.getByRole('dialog', { name: 'Make it live?' })));
    await waitFor(() => expect(changed()).toHaveLength(1));
    expect(changed()[0].body).toEqual({ operation: 'change.live', args: { pr: 12, sha: 'c0ffee'.padEnd(40, '0') }, preview: false, confirmed: true });
  });
  test('a change that failed its checks cannot be made live', async () => {
    open('/changes?open=pr-11');
    const row = (await screen.findByText('Read the new column of the courier file')).closest('li')!;
    await within(row).findByRole('button', { name: 'Run the checks again' });
    expect(within(row).queryByRole('button', { name: 'Make it live' })).toBeNull();
  });
  test('asking for a change from a failed run brings the cause along', async () => {
    instead = (r) => (r.path === '/api/workspace' ? { status: 200, value: { ...workspace(), connections: [] } } : undefined);
    open();
    const row = (await screen.findByRole('heading', { name: 'Myntra ads report failed' })).closest('li')!;
    await press('What happened', within(row));
    await press('Ask for a fix');
    const box = await screen.findByRole('textbox', { name: 'What should change?' }) as HTMLTextAreaElement;
    expect(box.value).toContain('Myntra ads report failed');
    expect(box.value).toContain('The Myntra Ads login has ended.');
    await press('Ask for it');
    await waitFor(() => expect(changed().map((s) => s.body.operation)).toEqual(['change.ask']));
  });
  test('a working that posts on a portal may start alone only after a clear yes', async () => {
    open('/settings/alone');
    const name = /OMSGuru inventory push may start without asking/;
    fireEvent.click(await screen.findByRole('switch', { name }));
    await press('Let it start');
    await waitFor(() => expect(changed().map((s) => s.body.args)).toEqual([{ action: 'invpush', ask: false }]));
    expect(screen.queryByRole('switch', { name: /Code change/ })).toBeNull();           // that one always asks
  });
});

describe('the address', () => {
  test('Settings > You shows the page address and a Copy button that says Copied', async () => {
    const writeText = vi.fn(async () => undefined);
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
    open('/settings/you');
    expect((await screen.findByText(window.location.origin)).textContent).toBe(window.location.origin);
    vi.useFakeTimers({ toFake: ['setTimeout'] });
    try {
      await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Copy' })); });
      expect(writeText).toHaveBeenCalledWith(window.location.origin);
      expect(screen.getByRole('button', { name: 'Copied' })).toBeTruthy();
      await act(async () => { vi.advanceTimersByTime(2100); });
      expect(screen.getByRole('button', { name: 'Copy' })).toBeTruthy();
    } finally { vi.useRealTimers(); }
  });
});

describe('the conversation', () => {
  test('beside Today it can be closed, and stays closed', async () => {
    open();
    await press('Close the chat');
    expect(screen.queryByRole('log')).toBeNull();
    cleanup(); open();
    await screen.findByRole('heading', { name: 'Needs you' });
    expect(screen.queryByRole('log')).toBeNull();
    expect(changed()).toEqual([]);
  });
  test('Enter asks eDots; the wait can be stopped', async () => {
    open();
    const box = await screen.findByRole('combobox', { name: /Ask, or tell eDots/ }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: 'How was yesterday?' } });
    await act(async () => { fireEvent.keyDown(box, { key: 'Enter' }); });
    expect(await screen.findByText(/Working on it|Starting/)).toBeTruthy();
    expect(box.value).toBe('');
    await press('Stop');
    await waitFor(() => expect(screen.getByText('Stopped.')).toBeTruthy());
    expect(changed().map((s) => [s.method, s.path, s.body?.text])).toEqual([['POST', '/api/agent/chat', 'How was yesterday?'], ['DELETE', '/api/agent/chat', undefined]]);
  });
  test('a working named in the box opens its form and starts nothing', async () => {
    open();
    const box = await screen.findByRole('combobox', { name: /Ask, or tell eDots/ });
    await screen.findByRole('heading', { name: 'Needs you' });
    fireEvent.change(box, { target: { value: 'vms' } });
    fireEvent.click(await screen.findByRole('option', { name: /Run Myntra VMS report/ }));
    expect(await screen.findByRole('dialog', { name: 'Myntra VMS report' })).toBeTruthy();
    expect(changed()).toEqual([]);
  });
  test('an answer is text: markup in it never becomes part of the page', async () => {
    const now = Date.now();
    instead = (r) => (r.path === '/api/agent/chat' ? { status: 200, value: { messages: [{ id: 'x', question: '<b>hi</b>', answer: 'See **this**:\n- <img src=x onerror=alert(1)>\n- `a<b`\nhttps://example.test/a.', status: 'completed', created_at: now, updated_at: now }] } } : undefined);
    open('/?ask=1');
    const log = (await screen.findAllByRole('log'))[0];
    await within(log).findByText('this');
    expect(log.querySelector('img, script, b')).toBeNull();
    expect(log.querySelector('strong')!.textContent).toBe('this');
    expect(log.textContent).toContain('<img src=x onerror=alert(1)>');
    expect(within(log).getByRole('link').getAttribute('href')).toBe('https://example.test/a');
  });
});

describe('phones', () => {
  test('a new phone is let in from Today', async () => {
    open();
    const line = (await screen.findByRole('heading', { name: 'Warehouse wants to pass on its SMS' })).closest('li')!;
    expect(line.textContent).toContain('Example Two, H4TN-9WCB');
    await press('Let in', within(line));
    expect(changed().at(-1)).toEqual({ method: 'PATCH', path: '/api/admin/phones/p2', body: { blocked: false, revision: 2 } });
  });
  test('one line per phone; the leftovers go in one step, and only they', async () => {
    open('/settings/phones');
    const list = await screen.findByRole('table', { name: 'Phones' }), names = () => within(screen.getByRole('table', { name: 'Phones' })).getAllByRole('row').slice(1).map((r) => r.querySelector('td')!.textContent);
    expect(names().filter((n) => n!.startsWith('Packing desk'))).toEqual(['Packing deskExample One 12, K7QM-2XRD']);
    expect(list.textContent).toContain('412 messages');
    const before = names();
    await press('Remove all 6');
    await press('Remove', within(await screen.findByRole('dialog')));
    await waitFor(() => expect(screen.queryByRole('heading', { name: 'Added more than once' })).toBeNull());
    expect(changed().map((s) => `${s.method} ${s.path}`).sort()).toEqual(['g2', 'g3', 'g4', 'g5'].map((id) => `DELETE /api/admin/phone-agents/${id}`).concat(['p4', 'p5'].map((id) => `DELETE /api/admin/phones/${id}`)));
    expect(names()).toEqual(before);
  });
  test('removing a phone takes both its entries, also when one is gone already', async () => {
    open('/settings/phones');
    await press('Change Packing desk');
    expect((await screen.findByRole('dialog')).textContent).toContain('K7QM-2XRD');
    instead = (r) => (r.path === '/api/admin/phones/p1' && r.method === 'DELETE' ? { status: 404, value: { error: 'This phone is already gone.' } } : undefined);
    await press('Remove', within(screen.getByRole('dialog')));
    await press('Remove it');
    await waitFor(() => expect(asked('/api/admin/phone-agents/g1', 'DELETE')).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(await screen.findByText('Packing desk is removed.')).toBeTruthy();
  });
  test('adding a phone gives the address of the app', async () => {
    open('/settings/phones');
    await press('Add a phone');
    expect(within(await screen.findByRole('dialog')).getByText(`${location.origin}/app`)).toBeTruthy();
  });
});

describe("GitHub's keys", () => {
  const controls = (operation: string) => sent.filter((s) => s.path === '/api/agent/control' && s.method === 'POST' && s.body.operation === operation).map((s) => s.body.args);
  test('a secret is found by its words, leaves the page locked, and never comes back', async () => {
    open('/settings/github');
    fireEvent.change(await screen.findByLabelText('Find a key or setting'), { target: { value: 'omsguru password' } });
    await press('Change OMSGURU_PASSWORD');
    const box = await screen.findByLabelText(/^New value/) as HTMLInputElement;
    expect([box.type, box.value]).toEqual(['password', '']);
    expect((screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(box, { target: { value: ' made-up pass ' } });
    await press('Save');
    expect(await screen.findByText('Saved. The next run uses it.')).toBeTruthy();
    const [args] = controls('github.secret');
    expect(Object.keys(args).sort()).toEqual(['keyId', 'name', 'sealed']);
    expect([args.name, args.keyId]).toEqual(['OMSGURU_PASSWORD', '1234567890']);
    expect(atob(args.sealed)).toHaveLength('made-up pass'.length + 48);
    expect(JSON.stringify(sent)).not.toContain('made-up pass');
  });
  test('a switch says what live means and asks before it changes', async () => {
    open('/settings/github');
    const row = (await screen.findByText('MYNTRA_SPF_REPLY')).closest('tr')!;
    expect(row.textContent).toContain('Practice');
    await press('Change MYNTRA_SPF_REPLY');
    fireEvent.click(await screen.findByLabelText('Live: really sends them'));
    await press('Save');
    expect(controls('github.variable')).toEqual([]);
    await press('Switch to live');
    expect(await screen.findByText('Saved. The next run uses it.')).toBeTruthy();
    expect(controls('github.variable')).toEqual([{ name: 'MYNTRA_SPF_REPLY', value: '1' }]);
    await waitFor(() => expect(screen.getByText('MYNTRA_SPF_REPLY').closest('tr')!.textContent).toContain('Live'));
  });
  test('what GitHub does not let eDots read is not known, never "not set", and it says how to allow it', async () => {
    instead = (r) => (r.body?.operation === 'github.list' ? { status: 200, value: { ...github(), refused: ['secrets', 'variables'], key: null, groups: github().groups.map((g) => ({ ...g, names: g.names.map(({ value, changed, ...n }) => ({ ...n, set: null })) })) } } : undefined);
    open('/settings/github');
    expect(await screen.findByRole('heading', { name: 'GitHub does not let eDots change these yet' })).toBeTruthy();
    expect(screen.queryByText('Not set')).toBeNull();
    expect(screen.queryByText('Practice')).toBeNull();
    expect(screen.getAllByText('Not known').length).toBeGreaterThan(20);
    await press('save it here');
    fireEvent.change(await screen.findByLabelText(/^Token/), { target: { value: 'made_up_token_for_the_test' } });
    await press('Try it and save');
    expect(controls('github.token')).toEqual([{ token: 'made_up_token_for_the_test' }]);
  });
  test('a new password in Connect is saved locked, only what was typed, and then tried', async () => {
    open('/settings/connections');
    await press('Connect OMSGuru again');
    await press('Save the new ID or password');
    fireEvent.change(await screen.findByLabelText('Password of the OMSGuru login'), { target: { value: 'made-up new' } });
    const before = asked('/api/edots/connectors/omsguru/check', 'POST').length;
    await press('Save and sign in');
    await waitFor(() => expect(asked('/api/edots/connectors/omsguru/check', 'POST')).toHaveLength(before + 1));
    expect(controls('github.secret').map((a) => a.name)).toEqual(['OMSGURU_PASSWORD']);
  });
  test('without the right there is no such part', async () => {
    as({ permissions: ['app.access', 'agent.tools.read'] });
    open('/settings');
    expect(await screen.findByRole('link', { name: 'You' })).toBeTruthy();
    expect(screen.queryByRole('link', { name: 'GitHub keys' })).toBeNull();
    expect(controls('github.list')).toEqual([]);
  });
});

describe('a portal login', () => {
  /** The add-on as the page sees it; `tell` is what it says about the sign-in window. */
  const addon = (allowed: boolean | null, version = '1.1') => {
    const ports: { to: string; heard: any[]; cut: boolean; tell: (said: object) => Promise<void> }[] = [];
    vi.stubGlobal('chrome', { runtime: { lastError: allowed === null ? { message: 'nobody there' } : undefined,
      sendMessage: (_: string, __: object, answered: (a?: object) => void) => queueMicrotask(() => answered(allowed === null ? undefined : { version, allowed })),
      connect: (to: string) => {
        let hear: (said: object) => void = () => undefined;
        const one = { to, heard: [] as any[], cut: false, tell: (said: object) => act(async () => { hear(said); }) };
        ports.push(one);
        return { postMessage: (m: object) => one.heard.push(m), disconnect: () => { one.cut = true; }, onMessage: { addListener: (f: typeof hear) => { hear = f; } }, onDisconnect: { addListener: () => undefined } };
      } } });
    return ports;
  };
  const cookies = [{ name: 'erp.at', value: 'made-up', domain: 'example.test', path: '/', httpOnly: true, secure: true, expires: null }];
  const connect = async (name: string) => { open('/settings/connections'); await press(`Connect ${name}`); return within(await screen.findByRole('dialog', { name: `Connect ${name.replace(/ again$/, '')}` })); };

  test('every login shows how it really is, and each has a way to be made new', async () => {
    addon(true);
    open('/settings/connections');
    const table = within(await screen.findByRole('table', { name: 'Portal logins' })), row = (name: string) => table.getByText(name).closest('tr')!.textContent;
    expect(row('Myntra MAIN')).toMatch(/^Myntra MAINConnected.+Connect again$/);
    expect(row('Myntra DBCC')).toMatch(/Runs out soon.+Connect$/);
    expect(row('Myntra FMCC')).toMatch(/^Myntra FMCCAsha signed in /);
    expect(row('Myntra Ads')).toMatch(/Signed out.+Connect$/);
    expect(row('AJIO SRM')).toMatch(/Could not be checked.+Connect$/);
    expect(row('Slikk')).toMatch(/Signs in by itself/);
    // the ones that wait for someone stand first
    expect(table.getAllByRole('row').slice(1).map((r) => r.querySelector('strong')!.textContent)).toEqual(['Myntra API EXIM', 'Myntra Ads', 'ERP', 'Myntra DBCC', 'AJIO SRM', 'Myntra MAIN', 'Myntra FMCC', 'Myntra EXIM', 'Myntra API MAIN', 'OMSGuru', 'AJIO', 'Flipkart', 'Slikk']);
    await press('Check all');
    expect(asked('/api/edots/connectors/all/check', 'POST')).toHaveLength(1);
  });
  test('an add-on that is too old is named before any window opens', async () => {
    const ports = addon(true, '1.0'), sheet = await connect('Myntra Ads');
    await sheet.findByText(/is an older one/);
    expect(sheet.getByRole('link', { name: 'Download the add-on' }).getAttribute('href')).toBe('/connect.zip');
    expect(sheet.getByRole('button', { name: 'I have replaced it' })).toBeTruthy();
    expect(ports).toHaveLength(0);
  });
  test('Connect opens the sign-in window at once, and hands the login over when the person is in', async () => {
    const ports = addon(true), sheet = await connect('Myntra Ads');
    await sheet.findByText('Waiting for you to sign in');
    expect(ports[0].to).toBe('hfgedkplniabniiloonebdgakgmpempo');
    expect(ports[0].heard).toEqual([{ do: 'sign-in', portal: expect.objectContaining({ open: 'https://advertising.myntra.com/', need: ['erp.at', 'erp.rt'] }) }]);
    expect(changed()).toEqual([]);
    await ports[0].tell({ at: 'open' });
    await ports[0].tell({ at: 'in', seller: '', cookies });
    expect(asked('/api/edots/connectors/myntra_ads/session', 'POST').map((s) => s.body)).toEqual([{ seller: '', cookies, from: 'chrome' }]);
    await sheet.findByText('Myntra Ads is connected');
    // what had stopped because of it runs again with one press
    const stopped = within((await sheet.findByText('Myntra ads report', { exact: false })).closest('li')!);
    await press('Run again', stopped);
    expect(changed().at(-1)!.body).toMatchObject({ operation: 'workflow.rerun' });
    await stopped.findByRole('button', { name: 'Started' });
  });
  test('a window that was closed changes nothing and can be opened again; closing the sheet closes the window', async () => {
    const ports = addon(true), sheet = await connect('Myntra MAIN again');
    await sheet.findByText('Waiting for you to sign in');
    await ports[0].tell({ at: 'closed' });
    await sheet.findByText('The window was closed before the sign-in was done. Nothing has changed.');
    await press('Open the sign-in window', sheet);
    await press('Cancel', sheet);
    expect(screen.queryByRole('dialog')).toBeNull();
    expect([ports.length, ports[1].cut, changed()]).toEqual([2, true, []]);
  });
  test('signed in as another account: that one is made new, and it says so', async () => {
    const ports = addon(true), sheet = await connect('Myntra DBCC');
    await sheet.findByText('Waiting for you to sign in');
    instead = (r) => (r.path.endsWith('/session') ? { status: 200, value: { id: 'myntra', name: 'Myntra MAIN', seller: '1001', checking: true } } : undefined);
    await ports[0].tell({ at: 'in', seller: '1001', cookies });
    expect((await sheet.findByText(/^You signed in as/)).textContent).toBe('You signed in as Myntra MAIN, so that is the login that was made new. Myntra DBCC still needs its own.');
    expect(sheet.getByRole('button', { name: 'Sign in as Myntra DBCC' })).toBeTruthy();
  });
  test('a login the server refuses says why', async () => {
    const ports = addon(true), sheet = await connect('Myntra DBCC');
    await sheet.findByText('Waiting for you to sign in');
    instead = (r) => (r.path.endsWith('/session') ? { status: 409, value: { error: 'This is seller 5, and eDots has no account with that number. Nothing was saved.' } } : undefined);
    await ports[0].tell({ at: 'in', seller: '5', cookies });
    await sheet.findByText('This is seller 5, and eDots has no account with that number. Nothing was saved.');
    await press('Open the sign-in window', sheet);
    await sheet.findByText('Waiting for you to sign in');
  });
  test('without the add-on it says how to add it, and with one switch missing only that', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/140.0.0.0 Safari/537.36');
    addon(null);
    let sheet = await connect('Myntra Ads');
    expect((await sheet.findByRole('link', { name: 'Download the add-on' })).getAttribute('href')).toBe('/connect.zip');
    expect(sheet.getByText('chrome://extensions')).toBeTruthy();
    cleanup();
    addon(false);
    sheet = await connect('Myntra Ads');
    await sheet.findByText('Switch on Allow in Incognito');
    expect(sheet.queryByRole('link', { name: 'Download the add-on' })).toBeNull();
  });
  test('a browser that takes no add-on says where it works', async () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Linux; Android 15) Chrome/140.0.0.0 Mobile Safari/537.36');
    await (await connect('Myntra Ads')).findByText(/^A phone's browser cannot take over a login/);
    cleanup();
    agent.mockReturnValue('Mozilla/5.0 (Windows NT 10.0; rv:140.0) Gecko/20100101 Firefox/140.0');
    await (await connect('Myntra Ads')).findByText(/^This works in Chrome and Edge on a computer/);
  });
  test('a login with a saved password is tried at once; one that comes from somewhere else says where first', async () => {
    let sheet = await connect('ERP');
    expect(asked('/api/edots/connectors/erp/check', 'POST')).toHaveLength(1);
    await sheet.findByText("The ERP refused the bot's login");
    cleanup();
    sheet = await connect('Myntra API EXIM');
    await sheet.findByText(/^Reconnect the EXIM Myntra channel in OMSGuru/);
    expect(asked('/api/edots/connectors/myntra_api_exim/check', 'POST')).toHaveLength(0);
    await press('Check again', sheet);
    expect(asked('/api/edots/connectors/myntra_api_exim/check', 'POST')).toHaveLength(1);
  });
  test('a reload with the sheet open does not open a window by itself', async () => {
    const ports = addon(true);
    open('/settings/connections?connect=myntra');
    await screen.findByRole('button', { name: 'Open the sign-in window' });
    expect(ports).toHaveLength(0);
  });
  test('someone who may only look sees the states and no button', async () => {
    as({ permissions: ['app.access', 'connections.read', 'workflows.read'] });
    open('/settings/connections?connect=myntra');
    expect((await screen.findByText('Myntra Ads')).closest('tr')!.textContent).toMatch(/Signed out/);
    expect(screen.queryByRole('button', { name: /^(Connect|Check)/ })).toBeNull();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(asked('/api/edots/connectors')).toHaveLength(0);
  });
  test('Today names a login that ended, with the button that makes it new', async () => {
    const ports = addon(true);
    open();
    const line = within((await screen.findByRole('heading', { name: 'Myntra Ads is signed out' })).closest('li')!);
    await press('Connect Myntra Ads', line);
    await within(await screen.findByRole('dialog', { name: 'Connect Myntra Ads' })).findByText('Waiting for you to sign in');
    expect(ports).toHaveLength(1);
  });
});

test('the count of an earlier day is never shown as today', async () => {
  instead = (r) => (r.path === '/api/data' ? { status: 200, value: { ...numbers(), sale_today: { at: '2026-11-26T06:40:12', gross: { MYNTRA: 20 } } } } : undefined);
  open('/sale');
  await screen.findByRole('heading', { name: /^Channels/ });
  expect(screen.queryByRole('heading', { name: 'Today so far' })).toBeNull();
});

test('a figure that is not known is a dash and a star, never a zero', async () => {
  open('/sale');
  const today = (await screen.findByRole('heading', { name: 'Today so far' })).closest('section')!;
  expect(within(today).getByText('Meesho').closest('div')!.textContent).toBe('Meesho—');
  const month = screen.getByRole('heading', { name: /^Channels/ }).closest('section')!;
  expect(within(month).getByText('Meesho').closest('tr')!.textContent).toMatch(/^Meesho[\d,]+\*/);
});

describe('the numbers add up on the page itself', () => {
  const figures = (row: Element) => [...row.querySelectorAll('td')].slice(1).map((td) => Number(td.textContent!.replace(/[,₹%*]/g, '')));
  const block = async (name: RegExp) => (await screen.findByRole('heading', { name })).closest('section')!;
  test('AJIO TAT: every column of the chart is the orders of its day, with the parcels nobody timed', async () => {
    open('/ajio/pickups');
    const chart = await block(/^Picked up on the due day/);
    await press('Show table', within(chart));
    const rows = [...chart.querySelectorAll('tbody tr')].map(figures);
    expect(rows.length).toBeGreaterThan(5);
    for (const row of rows) expect(row.slice(0, -1).reduce((a, b) => a + b, 0)).toBe(row.at(-1));
  });
  test('Flipkart: how many left on their due day is of the last 7 days, and an older count is a dash', async () => {
    open('/flipkart/orders');
    await screen.findByText('Left on their due day');
    expect(screen.getByText('98.6%')).toBeTruthy();
    expect(screen.getByText(/1,391 of 1,411 orders\. For 9 more the courier gave no time/)).toBeTruthy();
  });
  test('AJIO SPF: the ages add up to the open returns, and every return stands somewhere', async () => {
    open('/ajio/claims');
    const ages = await block(/^Open returns, by age/), all = [...ages.querySelectorAll('tbody tr')].map((r) => Number(r.querySelectorAll('td')[2].textContent!.replace(/,/g, '')));
    expect(all.reduce((a, b) => a + b, 0)).toBe(numbers().ajio_spf!.open);
    const { stand, returns, received } = numbers().ajio_spf!;       // every return is received, open, settled or called off
    expect(received + Object.values(stand!).reduce((t, g) => t + g.count, 0)).toBe(returns);
    expect(screen.getByText('No parcel to come')).toBeTruthy();
  });
  test('Returns: the accounts of a portal, then the portal, and everything together at the end', async () => {
    open('/returns');
    const table = await block(/^Return rate by portal/);
    expect([...table.querySelectorAll('tbody tr')].map((r) => r.firstElementChild!.textContent)).toEqual(['Myntra MAIN', 'Myntra DBCC', 'Myntra FMCC', 'Myntra EXIM', 'Myntra, all accounts', 'Flipkart', 'AJIO', 'All portals']);
    expect([...(await block(/^States$/)).querySelectorAll('tbody tr')].at(-1)!.firstElementChild!.textContent).toBe('Not given');
  });
  test('Penalties: a portal not read is a dash, and a deduction without a reason is no penalty', async () => {
    open('/money/penalties');
    const table = await block(/^Penalties, month by month/), now = table.querySelector('tbody tr')!;
    expect([...now.querySelectorAll('td')].slice(1).map((td) => td.textContent)).toEqual(['₹0*', '—', '₹230']);
    expect(within(await block(/^Every penalty$/)).queryByText(/Unexplained/)).toBeNull();
    expect(within(await block(/^Deductions without a reason$/)).getByText('₹2,400')).toBeTruthy();
    expect(screen.getByText(/Not read in the last run: Myntra EXIM/)).toBeTruthy();
    expect(within(await block(/^How we are rated$/)).getByText('silver, worse')).toBeTruthy();
  });
  test('Not received: a portal that was not read is not known, never 0', async () => {
    const { ReturnReconPage } = await import('../web/views/numbers/return-recon.tsx');
    render(<ReturnReconPage recon={{ ...numbers().return_recon!, portals: [], missing: [], failed: ['Flipkart'], notes: [] }} />);
    const facts = screen.getByText('Pieces not received').parentElement!;
    expect(facts.textContent).toMatch(/—/);
    expect(facts.textContent).not.toMatch(/\d/);
    expect(screen.queryByText('Nothing is missing.')).toBeNull();
    expect(screen.queryByText('Every return was booked in.')).toBeNull();
  });
  test('Myntra claims: an account that is not in the master is named, not shown as 0', async () => {
    open('/myntra/claims');
    const table = await block(/^Accounts$/);
    expect([...table.querySelectorAll('tbody tr')].map((r) => r.firstElementChild!.textContent)).toEqual(['MAIN', 'DBCC', 'FMCC']);
    expect(screen.getByText(/Without EXIM: not in the SPF master/)).toBeTruthy();
  });
  test('Stuck orders: the steps add up to the total, and a step shows only its own orders', async () => {
    open('/orders');
    const recon = numbers().order_recon!, table = await block(/^Where they are stuck/);
    const total = [...table.querySelectorAll('tbody tr.sum td.n')].at(-1)!;
    expect(Number(total.textContent!.replace(/,/g, ''))).toBe(recon.steps.reduce((a, s) => a + s.n, 0));
    fireEvent.change(await screen.findByLabelText('Stuck at'), { target: { value: '5' } });
    const list = screen.getByRole('table', { name: 'Stuck orders' });
    expect([...list.querySelectorAll('tbody tr')].every((r) => r.textContent!.includes('Return to warehouse'))).toBe(true);
    // an order that needs something else than its step says it itself, and only that one
    expect([...list.querySelectorAll('tbody tr')].filter((r) => /Claim raised, ticket 100234/.test(r.textContent!))).toHaveLength(1);
    // the courier's own word and its last scan stand beside the order; late but moving is said apart, never counted
    expect(list.querySelector('tbody tr')!.textContent).toMatch(/Ekart|Delhivery|BlueDart/);
    expect(screen.getByText('Late, but still moving').parentElement!.textContent).toContain('34');
    expect(screen.getByText(/^118 more could not be checked/)).toBeTruthy();
  });
  test('Payments: the fee check of a portal; AJIO, which has no rate, is never called right or wrong', async () => {
    open('/myntra/payments');
    await screen.findByRole('heading', { name: 'Fees Myntra charged' });
    expect(within(await block(/^Orders charged more$/)).getByText('No order was charged more.')).toBeTruthy();
    const months = screen.getByRole('table', { name: 'Myntra fees by order month' });
    expect(months.querySelector('tbody tr')!.lastElementChild!.textContent).toBe('—');
    cleanup();
    open('/ajio/payments');
    await screen.findByRole('heading', { name: 'Fees AJIO charged' });
    expect(screen.queryByText('Orders charged more')).toBeNull();
    expect(screen.getByText(/No calculator has AJIO's rate/)).toBeTruthy();
  });
  test('Money to claim: every portal beside the others with its nearest last date, what is past it is apart, and AJIO has no such date', async () => {
    open('/money');
    const table = await screen.findByRole('table', { name: 'Money to claim, by portal' }), due = numbers().claims_due!;
    const cells = (portal: string) => [...within(table).getByText(portal).closest('tr')!.cells].map((c) => c.textContent);
    expect(within(table).getAllByRole('row')).toHaveLength(4);
    expect(cells('Myntra')[1]).toBe(String(due.portals[0].count));
    expect(cells('Myntra')[4]).toBe('₹61,200');
    expect(cells('AJIO').slice(3, 5)).toEqual(['—', '—']);
    expect(within(table).getByRole('link', { name: 'Flipkart' }).getAttribute('href')).toBe('/flipkart/payments');
  });
  test('Payments: the claims still in time come first, and the monthly list repeats none of them', async () => {
    open('/myntra/payments');
    const list = await screen.findByRole('table', { name: 'Myntra claims in time' });
    expect(within(list).getAllByText('today').length).toBe(4);
    expect(screen.getByText(/Not read in the last run: Myntra DBCC/)).toBeTruthy();
    expect(screen.getByText(/seem to belong to a payout that is not in the payment reports/)).toBeTruthy();
    // the monthly list: only orders with no known last date
    expect(screen.getByRole('table', { name: 'Orders to claim' }).textContent).not.toContain('Last date');
    cleanup();
    open('/ajio/payments');
    await screen.findByRole('table', { name: 'Orders to claim' });
    expect(screen.queryByRole('table', { name: /claims in time/ })).toBeNull();
    cleanup();
    open('/flipkart/payments');
    expect(await screen.findByText(/the amount of 4 is not known/)).toBeTruthy();
    expect(screen.queryByText(/seem to belong to a payout/)).toBeNull();
    expect(screen.getByRole('link', { name: /Open the claim file/ })).toBeTruthy();
  });
  test('Bank match: a portal with no whole payment report shows a dash, never 0, and the total is the bank file\'s', async () => {
    open('/money/bank');
    const table = await screen.findByRole('table', { name: 'Bank match by portal' }), cells = (portal: string) => [...within(table).getByText(portal).closest('tr')!.cells].map((c) => c.textContent);
    expect(cells('AJIO').slice(1, 5)).toEqual(['—', '—', '—', '—']);
    expect(cells('Myntra')[4]).toBe('₹18,250');
    const bank = numbers().bank_match!, month = bank.months.at(-1)!.month;
    expect(cells('Total')[5]!.replace(/\D/g, '')).toBe(String(Math.round(bank.months.filter((m) => m.month === month).reduce((a, m) => a + m.received, 0))));
    const check = screen.getByRole('table', { name: 'Bank entries and payouts to check' });
    expect(within(check).getByText('₹18,250.40')).toBeTruthy();
    expect(within(check).getByText('Voucher 118')).toBeTruthy();
  });
  test('Whole year: the summary of a portal, its months add up to the total, and every year has its file', async () => {
    open('/myntra/year');
    const table = await screen.findByRole('table', { name: 'Orders by month' }), own = numbers().orders_master_myntra!;
    const cells = (row: string) => [...within(table).getByText(row).closest('tr')!.cells].map((c) => Number(c.textContent!.replace(/\D/g, '')));
    expect(cells('Total orders').slice(1)).toEqual([own.rows[0].total, ...own.rows[0].values]);
    expect(cells('Total orders')[1]).toBe(['Cancelled before dispatch', 'RTO', 'Delivered', 'Customer return', 'In transit'].reduce((a, r) => a + cells(r)[1], 0));
    expect(screen.getByRole('link', { name: 'Orders master 2025-26' }).getAttribute('href')).toBe(own.files[1].file);
    expect(within(screen.getByRole('table', { name: 'Profit / loss by month' })).getByText('Total loss').closest('tr')!.textContent).toContain('-');
    expect(screen.getByText(/Myntra DBCC: only the saved months/)).toBeTruthy();
    cleanup();
    open('/ajio/year');
    await screen.findByRole('table', { name: 'Orders by month' });
    expect(screen.queryByText(/Myntra DBCC: only the saved months/)).toBeNull();
    cleanup();
    open('/flipkart/year');                                                         // not made yet: it says so, never 0
    expect(await screen.findByText(/^No numbers yet/)).toBeTruthy();
    expect(screen.queryByRole('table')).toBeNull();
  });
  test('a long list opens in place, whole', async () => {
    open('/myntra/videos');
    const list = await screen.findByRole('list', { name: 'Orders without a video' });
    expect(list.children).toHaveLength(24);
    await press('Show all 234');
    expect(list.children).toHaveLength(234);
  });
});

describe('in the app on a phone', () => {
  const type = async (label: string, value: string) => { const box = await screen.findByLabelText(label, { exact: false }); fireEvent.change(box, { target: { value } }); };
  const did = (p: ReturnType<typeof putPhone>) => p.asked.map((a) => a.do).filter((d) => !['state', 'bars', 'update', 'sms-access'].includes(d));

  test('a browser shows nothing of it', async () => {
    open('/settings');
    expect(await screen.findByRole('link', { name: 'You' })).toBeTruthy();
    expect(screen.queryByRole('link', { name: 'This phone' })).toBeNull();
  });
  test('SMS on: what was typed goes to the phone, and an administrator lets this phone in with the same press', async () => {
    const list = [{ id: 'p-9', name: 'Desk', code: 'A99T-MBJR', approved: false, blocked: false, revision: 3, firstSeen: 1, lastSeen: 1, sent: 0, appVersion: '' }];
    instead = (r) => (r.path === '/api/admin/phones' && r.method === 'GET' ? { status: 200, value: { phones: list } } : undefined);
    const p = putPhone(window, undefined, { access: { approved: true, blocked: false, sent: 0 } });
    open('/settings/this-phone');
    await type('Name of this phone', 'Desk');
    await press('SIM 2');
    await type('Only from these senders', 'DLHVRY, EKART');
    await press('Start', within((await screen.findByLabelText('Name of this phone', { exact: false })).closest('form')!));
    await waitFor(() => expect(asked('/api/admin/phones/p-9', 'PATCH').map((s) => s.body)).toEqual([{ blocked: false, revision: 3 }]));
    expect(did(p)).toEqual(['permissions', 'sms-start']);
    expect(p.asked.find((a) => a.do === 'sms-start')).toMatchObject({ name: 'Desk', sim: 'SIM 2', senders: 'DLHVRY, EKART' });
    await press('Send a test SMS');
    expect(await screen.findByText('The test SMS is on the sheet.')).toBeTruthy();
    await press('Send old SMS (last 60 days)');
    await press('Send them');
    expect(await screen.findByText('12 messages on the way.')).toBeTruthy();
  });
  test('without the permission nothing starts, and the way to it is shown', async () => {
    const state = madeUpPhone(); state.allowed.sms = false;
    const p = putPhone(window, state);
    open('/settings/this-phone');
    await type('Name of this phone', 'Desk');
    await press('Start', within((await screen.findByLabelText('Name of this phone', { exact: false })).closest('form')!));
    expect(await screen.findByText(/Allow restricted settings/)).toBeTruthy();
    expect(did(p)).toEqual(['permissions']);
  });
  test('Agent mode gets its key straight from eDots, with the id of this phone', async () => {
    const p = putPhone(window, undefined);
    open('/settings/this-phone');
    const block = within((await screen.findByRole('heading', { name: 'Agent mode' })).closest('section')!);
    await press('Start', block);
    await waitFor(() => expect(did(p)).toEqual(['device', 'agent-start']));
    expect(asked('/api/admin/phone-agents', 'POST')[0].body).toEqual({ device: 'Example One', device_id: '0123456789abcdef0123456789abcdef' });
    expect(p.asked.find((a) => a.do === 'agent-start')!.token.length).toBeGreaterThan(40);
    expect(document.body.textContent).not.toContain('made-up-token');
  });
  test('nobody signed in: SMS only opens by itself while it is on, and signing in stays one press away', async () => {
    const state = madeUpPhone(); Object.assign(state.sms, { on: true, name: 'Desk', registered: true, sent: 4, last: Date.now() });
    putPhone(window, state, { access: { approved: false, blocked: false, sent: 4 } });
    as(null);
    open();
    expect(await screen.findByRole('heading', { name: "Send this phone's SMS to the SMS sheet" })).toBeTruthy();
    expect(await screen.findByText('Waiting')).toBeTruthy();
    expect(screen.getAllByText('A99T-MBJR').length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole('link', { name: 'Sign in' }));
    expect(await screen.findByLabelText('Username')).toBeTruthy();
  });
  test('someone who is signed in never lands on SMS only', async () => {
    const state = madeUpPhone(); state.sms.on = true;
    putPhone(window, state);
    open('/sms');
    expect(await screen.findByRole('heading', { level: 1, name: /Asha$/ })).toBeTruthy();
  });
  test('a newer app is offered, and the phone installs it', async () => {
    const p = putPhone(window, undefined, { newest: { version: '0.2.9', newer: true } });
    open();
    await screen.findByText('A newer app is ready: version 0.2.9.');
    await press('Update');
    expect(did(p)).toEqual(['install']);
    expect(await screen.findByText(/Android asks you now/)).toBeTruthy();
  });
  test('Connect signs in to the portal in the app itself', async () => {
    const p = putPhone(window, undefined);
    open('/settings/connections');
    await press('Connect Myntra Ads');
    await waitFor(() => expect(did(p)).toEqual(['sign-in']));
    const wish = p.asked.find((a) => a.do === 'sign-in')!;
    await act(async () => { p.tell({ event: 'sign-in', for: wish.id, at: 'in', seller: '32207', cookies: [{ name: 'a', value: 'made-up' }] }); });
    await waitFor(() => expect(asked('/api/edots/connectors/myntra_ads/session', 'POST').map((s) => s.body)).toEqual([{ seller: '32207', cookies: [{ name: 'a', value: 'made-up' }], from: 'phone' }]));
  });
  test('an account can be asked for, and waits', async () => {
    as(null);
    open('/new-account');
    await type('Your name', 'Ravi'); await type('Username', 'ravi.k'); await type('Password', 'made-up-123');
    await press('Ask for it');
    await waitFor(() => expect(asked('/api/account', 'POST').map((s) => s.body)).toEqual([{ name: 'Ravi', username: 'ravi.k', password: 'made-up-123' }]));
    expect(asked('/api/session', 'POST').at(-1)!.body).toEqual({ username: 'ravi.k', password: 'made-up-123' });
  });
});

describe('portal by portal', () => {
  test('a portal\'s first page has the figure of every part, leads to it, and marks the one that failed', async () => {
    open('/myntra');
    await screen.findByRole('list', { name: 'The main figures of Myntra' });
    const parts = within(document.querySelector<HTMLElement>('main')!), area = AREAS.find((a) => a.id === 'myntra')!, hrefs = (list: string) => within(screen.getByRole('list', { name: list })).getAllByRole('link').map((a) => a.getAttribute('href')!);
    // three figures stand large, every other part has one line: none is missing, none is there twice
    expect(hrefs('The main figures of Myntra')).toEqual(['/myntra/sale', '/myntra/orders', '/myntra/payments']);
    expect([...hrefs('The main figures of Myntra'), ...hrefs('Other parts of Myntra')].sort()).toEqual([...area.parts.slice(1).map((p) => `/myntra/${p.id}`), '/settings/connections'].sort());
    for (const p of area.parts.slice(1)) expect(parts.getByTitle(p.about)).toBeTruthy();
    const card = (name: string) => within(parts.getByRole('heading', { name: new RegExp(`^${name}`) }).closest('a')!);
    expect(card('Orders').getByText(String(numbersOf(numbers(), 'myntra').order_recon!.stuck))).toBeTruthy();
    expect(card('Ads').getByLabelText('Something failed here')).toBeTruthy();
    expect(card('Sale').queryByLabelText('Something failed here')).toBeNull();
  });
  test('a page of one portal shows nothing of another', async () => {
    for (const [at, table] of [['/flipkart/orders', 'Stuck orders'], ['/flipkart', 'The day so far']]) {
      open(at);
      const own = await screen.findByRole('table', { name: table });
      expect(own.textContent).toContain('Flipkart');
      expect(own.textContent).not.toMatch(/Myntra|AJIO|Meesho/);
      cleanup();
    }
  });
  test('its workings are only its own, and the login that ended is on its first page', async () => {
    open('/ajio/workings');
    const works = await screen.findByRole('table', { name: 'Only for AJIO' }), own = workspace().workflows.filter((w) => w.name.startsWith('AJIO - '));
    expect(works.querySelectorAll('tbody tr')).toHaveLength(own.length);
    cleanup();
    open('/myntra');
    expect((await screen.findByRole('heading', { name: /^Portal logins/ })).closest('a')!.textContent).toMatch(/signed out/);
  });
  test('Amazon has its own place, and Flex and Cocoblu are under it', async () => {
    open('/amazon');
    const main = await screen.findByRole('list', { name: 'The main figures of Amazon' }), rest = screen.getByRole('list', { name: 'Other parts of Amazon' });
    expect([main, rest].map((l) => within(l).getAllByRole('link').map((a) => a.getAttribute('href')))).toEqual([['/amazon/sale', '/amazon/orders', '/amazon/payments'], ['/amazon/not-received', '/flex', '/cocoblu']]);
    expect(rail().getAllByRole('link').filter((a) => a.className === 'inner').map((a) => a.textContent)).toEqual(['Flex', 'Cocoblu']);
    // the page, the menu and the parts show the same logo
    for (const id of ['flex', 'cocoblu']) expect(new Set([...document.querySelectorAll<HTMLImageElement>(`a[href="/${id}"] img`)].map((i) => i.getAttribute('src'))).size).toBe(1);
  });
  test('the open place in the menu is kept in sight, also where scrolling answers with a promise', async () => {
    const seen: (string | null)[] = [];
    Element.prototype.scrollIntoView = function (this: Element) { seen.push(this.textContent); return Promise.resolve() as unknown as void; };     // as Chrome does now
    try {
      open('/snapdeal');
      await screen.findByRole('heading', { level: 1, name: 'Snapdeal' });
      fireEvent.click(rail().getByText('Nykaa'));
      await screen.findByRole('heading', { level: 1, name: 'Nykaa' });
      expect(seen).toEqual(['Snapdeal', 'Nykaa']);
    } finally { delete (Element.prototype as Partial<Element>).scrollIntoView; }
  });
  test('a run that has nothing of a portal is not called "no numbers yet"', async () => {
    open('/snapdeal/orders');
    expect(await screen.findByText('The last run has nothing of Snapdeal.')).toBeTruthy();
  });
  test('before the first run it is', async () => {
    instead = (r) => (r.path === '/api/data' ? { status: 200, value: { ...numbers(), order_recon: null } } : undefined);
    open('/snapdeal/orders');
    expect(await screen.findByText(/^No numbers yet/)).toBeTruthy();
  });
  test('a portal without a payout report shows only what the bank received', async () => {
    open('/meesho/payments');
    const table = await screen.findByRole('table', { name: 'What came into the bank' });
    expect(within(table).getAllByText('₹52,000').length).toBe(2);
    expect(table.textContent).not.toMatch(/₹0|says paid/);
  });
  test('every address of before leads to its page, and one that never was to the first', async () => {
    for (const [before, now] of [...Object.entries(MOVED), ['', '/sale'], ['nothing', '/sale']]) {
      open(`/numbers/${before}`);
      await screen.findByRole('heading', { level: 1 });
      expect(location.pathname, before).toBe(now);
      cleanup();
    }
    open('/myntra/nothing');
    await screen.findByRole('heading', { level: 1, name: 'Myntra' });
    expect(location.pathname).toBe('/myntra');
  });
  test('Today has one line for each portal, and they add up to the total', async () => {
    open();
    const table = await screen.findByRole('table', { name: 'Portals' }), lines = [...table.querySelectorAll('tbody tr')].map((r) => [...(r as HTMLTableRowElement).cells].map((c) => c.textContent!));
    expect(within(table).getByRole('link', { name: 'AJIO' }).getAttribute('href')).toBe('/ajio');
    const count = (at: number) => lines.slice(0, -1).reduce((a, l) => a + Number(l[at].replace(/\D/g, '')), 0);
    for (const at of [1, 2, 3]) expect(count(at), `column ${at}`).toBe(Number(lines.at(-1)![at].replace(/\D/g, '')));
    expect(lines.find((l) => l[0] === 'Meesho')![3]).toBe('—');                                 // it has no payment report: not known, not 0
  });
  test('the bar of a portal is short, and every part of it is still there', async () => {
    const seen: string[] = [];
    open('/myntra');
    const bar = () => within(screen.getByRole('navigation', { name: 'Parts of Myntra' })).getAllByRole('link');
    await screen.findByRole('navigation', { name: 'Parts of Myntra' });
    expect(bar().map((a) => a.textContent)).toEqual(['Overview', 'Sale', 'Orders', 'Returns', 'Money', 'Workings']);
    for (let i = 0; i < 6; i++) {
      await act(async () => { fireEvent.click(bar()[i]); });
      const inside = screen.queryByRole('navigation', { name: /^(Orders|Returns|Money) of Myntra/ });
      seen.push(...(inside ? within(inside).getAllByRole('link') : [bar()[i]]).map((a) => a.getAttribute('href')!));
    }
    const area = AREAS.find((a) => a.id === 'myntra')!;
    expect(seen).toEqual(area.parts.map((p) => pathOf(area, p)));
  });
  test('what is not needed every day is folded, and opens where it is', async () => {
    open('/myntra/payments');
    const head = await screen.findByRole('heading', { name: 'The monthly reconciliation' }), fold = head.closest('details')!;
    expect(fold.open).toBe(false);
    cleanup();
    open('/ajio/payments');                                                                       // here it is all there is to claim
    expect((await screen.findByRole('heading', { name: 'The monthly reconciliation' })).closest('details')!.open).toBe(true);
  });
});
