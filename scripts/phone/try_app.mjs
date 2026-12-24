// The phone app on an Android emulator, used as a person uses it (.github/workflows/phone-app.yml):
//
//   node scripts/phone/try_app.mjs FIRST.apk NEXT.apk OUT
//
// The page is the real built one (dashboard/dist) with sample data (dashboard/web/dev/mock.ts); the worker is a stand-in
// here. No real address is reached and nothing real is changed. OUT gets a picture of each step.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import { answer } from '../../dashboard/web/dev/mock.ts';

const [first, next, out] = process.argv.slice(2), APP = 'com.bindal.edots', PORT = 5199, HOME = `http://localhost:${PORT}`;
mkdirSync(out, { recursive: true });

// ------------------------------------------------------------------ the dashboard and the worker, both made up
const got = [], TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.woff2': 'font/woff2', '.png': 'image/png' };
const rule = /Content-Security-Policy: (.*)/.exec(readFileSync('dashboard/web/public/_headers', 'utf8'))[1], update = readFileSync(next);
let letIn = false;
const phones = new Map();
createServer(async (req, res) => {
  const { pathname: path } = new URL(req.url, HOME), json = (value, status = 200) => res.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(value));
  let text = '';
  for await (const chunk of req) text += chunk;
  const body = text.startsWith('{') ? JSON.parse(text) : undefined, token = (req.headers.authorization || '').replace('Bearer ', '');
  if (path.startsWith('/api/sms') || path.startsWith('/api/phone/')) got.push({ path, body, token });
  if (path === '/api/sms/register') { const t = `made-up-${'x'.repeat(40)}-${phones.size}`; phones.set(body.device_id, t); return json({ phone: body.phone, token: t, approved: letIn, blocked: false }); }
  if (path.startsWith('/api/sms') && ![...phones.values()].includes(token)) return json({ error: 'unknown token' }, 401);
  if (path === '/api/sms/state') return json({ phone: body.phone, name: 'Trial', sent: 0, approved: letIn, blocked: false });
  if (path === '/api/sms') return letIn ? res.writeHead(200).end('ok') : res.writeHead(423).end('error: waiting');
  if (path === '/api/phone/next') return json({});
  if (path === '/api/app') return json({ version: '0.2.2', build: 2, size: update.length, sha256: createHash('sha256').update(update).digest('hex'), published: new Date().toISOString() });
  if (path === '/app') return res.writeHead(200, { 'Content-Length': update.length }).end(update);
  if (path.startsWith('/api/')) { const a = answer(req.method, req.url, body); return json(a.value, a.status); }
  const file = join('dashboard/dist', path), real = extname(path) && existsSync(file) ? file : 'dashboard/dist/index.html';
  res.writeHead(200, { 'Content-Type': TYPES[extname(real)] || 'application/octet-stream', 'Content-Security-Policy': rule }).end(readFileSync(real));
}).listen(PORT);

// ------------------------------------------------------------------ the phone, and the page inside the app
const adb = (...a) => execFileSync('adb', a, { encoding: 'utf8', timeout: 120_000, maxBuffer: 5e7 }), sh = (line) => adb('shell', line);
const picture = (name) => writeFileSync(join(out, `${name}.png`), execFileSync('adb', ['exec-out', 'screencap', '-p'], { maxBuffer: 5e7 }));
async function until(what, look, seconds = 40) {
  let why = '';
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(500)) try { const v = await look(); if (v) return v; } catch (e) { why = e.message; }
  try { picture('stopped-here'); writeFileSync(join(out, 'log.txt'), adb('logcat', '-d', '-t', '1500')); } catch { /* the reason below matters */ }
  throw new Error(`Waited in vain: ${what}. ${why}`);
}
/** Runs something in the app's page and gives its result. */
async function inPage(code) {
  adb('forward', 'tcp:9333', `localabstract:webview_devtools_remote_${sh(`pidof ${APP}`).trim()}`);
  const page = (await (await fetch('http://127.0.0.1:9333/json', { signal: AbortSignal.timeout(5000) })).json()).find((p) => p.type === 'page' && p.url.startsWith(HOME));
  if (!page) throw new Error('the page is not open');
  const line = new WebSocket(page.webSocketDebuggerUrl);
  try {
    const said = await new Promise((done, fail) => {
      setTimeout(() => fail(new Error('the page did not answer')), 15_000).unref();
      line.onerror = () => fail(new Error('no line to the page'));
      line.onmessage = (e) => done(JSON.parse(e.data));
      line.onopen = () => line.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression: `(async () => { ${code} })()`, awaitPromise: true, returnByValue: true, userGesture: true } }));
    });
    if (said.result?.exceptionDetails) throw new Error(said.result.exceptionDetails.exception?.description || 'the page failed');
    return said.result?.result?.value;
  } finally { line.close(); }
}
const shows = (words, seconds) => until(`the page shows “${words}”`, () => inPage(`return document.body.innerText.includes(${JSON.stringify(words)})`), seconds);
const press = (words) => until(`a button “${words}”`, () => inPage(`const b = [...document.querySelectorAll('button, a')].find((b) => b.innerText.trim() === ${JSON.stringify(words)} && !b.disabled); b?.click(); return Boolean(b);`));
const type = (label, value) => until(`a field “${label}”`, () => inPage(`const l = [...document.querySelectorAll('label')].find((l) => l.innerText.includes(${JSON.stringify(label)})), i = l?.control || l?.querySelector('input'); if (!i) return false;
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(i, ${JSON.stringify(value)}); i.dispatchEvent(new Event('input', { bubbles: true })); return true;`));
const go = (path) => until(`the page ${path}`, async () => {
  if (await inPage(`return document.readyState === 'complete' && location.pathname`) === path) return inPage(`return document.querySelector('h1') !== null`);
  await inPage(`location.href = ${JSON.stringify(path)}`).catch(() => undefined);
  await wait(1500);
});
/** Presses a button of Android itself; a frozen app of the emulator's own in front of it is waited for first. */
const pressAndroid = (words, seconds) => until(`Android's button ${words}`, async () => {
  sh('uiautomator dump /sdcard/ui.xml');
  const seen = sh('cat /sdcard/ui.xml'), frozen = /text="((?!eDots)[^"]*) isn[^"]{1,8}t responding"/.test(seen);
  const m = new RegExp(`text="(?:${frozen ? 'Wait' : words})"[^>]*bounds="\\[(\\d+),(\\d+)\\]\\[(\\d+),(\\d+)\\]"`, 'i').exec(seen);
  if (m) sh(`input tap ${(+m[1] + +m[3]) / 2} ${(+m[2] + +m[4]) / 2}`);
  if (frozen) await wait(3000);
  return Boolean(m) && !frozen;
}, seconds);
const start = () => sh(`am start -W -n ${APP}/.MainActivity`), version = () => Number(/versionCode=(\d+)/.exec(sh(`dumpsys package ${APP}`))[1]);
const allow = () => { for (const p of ['RECEIVE_SMS', 'READ_SMS', 'POST_NOTIFICATIONS']) sh(`pm grant ${APP} android.permission.${p}`); };
const smsWith = (words) => until(`the SMS “${words}” at the worker`, () => got.find((g) => g.path === '/api/sms' && g.body.body.includes(words)), 90);
const step = (words) => console.log(`${new Date().toISOString().slice(11, 19)} ok: ${words}`);

// ------------------------------------------------------------------ the trial
adb('wait-for-device');
sh('settings put global hide_error_dialogs 1');      // the emulator's own launcher freezes at times; our app is looked at below
sh('settings put global captive_portal_mode 0');      // the emulator's network counts as internet without asking Google
sh('svc wifi disable; svc wifi enable');
adb('logcat', '-G', '16M');
await wait(30_000);      // a phone just switched on is busy with itself
adb('reverse', `tcp:${PORT}`, `tcp:${PORT}`);
adb('install', '-r', first);
start();
await shows('Asha', 90);
await wait(3000);
picture('1-today');
step('the page opens in the app');

await go('/settings/this-phone');
await type('Name of this phone', 'Trial phone');
await press('Start');
await pressAndroid('Allow|While using the app', 60);                     // Android asks for SMS, then for notifications
await pressAndroid('Allow', 15).catch(() => undefined);
await shows('What arrives until then is kept');
const code = await inPage(`return /[2-9A-HJ-NP-Z]{4}-[2-9A-HJ-NP-Z]{4}/.exec(document.body.innerText)[0]`);
const register = got.find((g) => g.path === '/api/sms/register').body;
assert.match(register.device_id, /^[0-9a-f]{32}$/);
assert.equal(register.name, 'Trial phone');
await wait(3000);
picture('2-this-phone');
step('SMS is on, Android asked for it, and the phone registered with its device id');

adb('emu', 'sms', 'send', '5551001', 'waiting 111111');
await until('the SMS is refused while the phone waits', () => got.some((g) => g.path === '/api/sms' && g.body.body.includes('111111')));
letIn = true;
adb('emu', 'sms', 'send', '5551002', 'open 222222');
assert.equal((await smsWith('222222')).body.name, 'Trial phone');
sh('input keyevent KEYCODE_HOME');
adb('emu', 'sms', 'send', '5551003', 'behind 333333');
await smsWith('333333');
sh('am kill ' + APP);
adb('emu', 'sms', 'send', '5551004', 'closed 444444');
await smsWith('444444');
step('SMS arrive with the app open, behind and closed');
await until('the one that waited is sent again', () => got.filter((g) => g.path === '/api/sms' && g.body.body.includes('111111')).length > 1, 200);
step('what arrived before the phone was let in is sent afterwards');

start();
await go('/settings/this-phone');
await press('Send a test SMS');
await shows('The test SMS is on the sheet.');
await inPage(`[...document.querySelectorAll('section')].find((s) => s.innerText.startsWith('Agent mode')).querySelector('button').click()`);
await until('Agent mode asks for work', () => got.some((g) => g.path === '/api/phone/next' && g.token.startsWith('made-up-token') && g.body.device_id === register.device_id));
await shows('Asked for work');
picture('3-agent');
step('the test SMS, and Agent mode with its own key');

await inPage(`await fetch('/api/session', { method: 'DELETE' })`);
await inPage(`location.href = '/'`);
await shows("Send this phone's SMS to the SMS sheet");
picture('4-sms-only');
step('nobody signed in: SMS only opens by itself');
await inPage(`await fetch('/api/session', { method: 'POST', body: '{}' })`);

sh(`appops set ${APP} REQUEST_INSTALL_PACKAGES allow`);
await go('/');
await shows('A newer app is ready');
await press('Update');
await pressAndroid('Update|Install', 60);
await until('the newer app is in', () => version() === 2, 120);
got.length = 0;
adb('emu', 'sms', 'send', '5551005', 'updated 555555');
assert.equal((await smsWith('555555')).body.name, 'Trial phone');
step('the app updates itself, and SMS stays on through it');
await pressAndroid('Open');
await go('/settings/this-phone');
await shows('Trial phone');
await shows('0.2.2');

adb('uninstall', APP);
adb('install', next);
allow();
start();
await go('/settings/this-phone');
await shows(code);
step(`removed and installed again: still ${code}`);

sh('cmd connectivity airplane-mode enable');
adb('reverse', '--remove-all');
sh(`am force-stop ${APP}`);
start();
await until('the screen without internet', () => { sh('uiautomator dump /sdcard/ui.xml'); return sh('cat /sdcard/ui.xml').includes('eDots cannot be reached'); });
picture('5-no-internet');
sh('cmd connectivity airplane-mode disable');
adb('reverse', `tcp:${PORT}`, `tcp:${PORT}`);
await pressAndroid('Try again');
await shows('Asha', 90);
step('without internet it says so, and comes back');
sh('cmd uimode night yes');
await go('/');
await wait(4000);
picture('6-dark');
assert.ok(await inPage(`return [...document.querySelectorAll('h2, h3, strong')].filter((e) => e.closest('.block') && e.offsetParent).every((e) => Math.max(...getComputedStyle(e).color.match(/[\\d.]+/g).slice(0, 3).map(Number)) > (getComputedStyle(e).color.startsWith('rgb') ? 150 : 0.5))`), 'words are readable in the dark');
sh('cmd uimode night no');
await wait(4000);
picture('7-light-again');
const bad = adb('logcat', '-d').split('\n').filter((l) => /ANR in com\.bindal|Process: com\.bindal|Fatal signal .*bindal/.test(l));
assert.deepEqual(bad, [], 'the app crashed or froze');
console.log('The phone app works.');
process.exit(0);
