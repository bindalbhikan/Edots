// The phone in the hand, inside the eDots app: its SMS, its Agent mode, what Android allows it, and the app itself.
// "SMS only" is the first of these on its own, for a phone where nobody signs in.
import { useState } from 'react';
import type { FormEvent } from 'react';
import { Link } from 'wouter';
import { sentence } from '../lib/api.ts';
import { can, useMe } from '../lib/data.ts';
import { plural, when } from '../lib/format.ts';
import { onPhone, startAgent, startSms, stopAgent, tellPhone, useAccess, useNewest, usePhone } from '../lib/phone.ts';
import type { ThisPhone } from '../lib/phone.ts';
import { Block, useMore } from '../ui/blocks.tsx';
import { Button, Field, Note, Pending, Picks, State, useDo, useNow, useOver } from '../ui/kit.tsx';

const SIMS = [{ value: '', label: 'Both SIMs' }, { value: 'SIM 1', label: 'SIM 1' }, { value: 'SIM 2', label: 'SIM 2' }];

function Sms({ phone, alone }: { phone: ThisPhone; alone?: boolean }) {
  const me = useMe(), s = phone.sms, run = useDo(), { sure } = useOver(), now = useNow(), access = useAccess(s.on).data;
  const [name, setName] = useState(s.name || me?.name || ''), [sim, setSim] = useState(s.sim), [senders, setSenders] = useState(s.senders), [busy, setBusy] = useState(''), [why, setWhy] = useState(''), [changing, setChanging] = useState(false);
  const doing = async (what: string, work: () => Promise<unknown>) => { setBusy(what); try { await work(); } finally { setBusy(''); } };
  const start = (e: FormEvent) => {
    e.preventDefault(); setWhy('');
    doing('start', () => startSms({ name: name.trim(), sim, senders: senders.trim() }, me).then(() => setChanging(false), (error: unknown) => setWhy(sentence(error))));
  };
  const title = alone ? "Send this phone's SMS to the SMS sheet" : 'Pass on SMS';
  if (!s.on || changing) return (
    <Block title={title} sub={alone ? 'No account needed. Type your name once.' : 'Every SMS that arrives on this phone goes to the SMS sheet, also when the app is closed.'}>
      <form className="form" onSubmit={start}>
        <Field label="Name of this phone" hint="The sheet and the list of phones show it."><input className="input" required minLength={2} maxLength={40} value={name} onChange={(e) => setName(e.target.value)} /></Field>
        <div className="field"><span>Which SIM</span><Picks label="Which SIM" of={SIMS} picked={sim} pick={setSim} /></div>
        <Field label="Only from these senders" hint="Words separated by commas, such as DLHVRY, EKART. Empty: every sender."><input className="input" maxLength={500} autoCapitalize="none" spellCheck={false} value={senders} onChange={(e) => setSenders(e.target.value)} /></Field>
        {why ? <Note tone="bad"><p role="alert">{why}</p></Note> : null}
        {why && !phone.allowed.sms ? <Blocked /> : null}
        <div className="actions"><Button type="submit" look="main" busy={busy === 'start'}>{changing ? 'Save' : 'Start'}</Button>{changing ? <Button onClick={() => setChanging(false)}>Cancel</Button> : null}</div>
      </form>
    </Block>
  );
  return (
    <Block title={title} end={access?.blocked ? <State of="failed">Blocked</State> : access && !access.approved ? <State of="waiting">Waiting</State> : <State of="done">On</State>}>
      {access?.blocked ? <Note tone="bad"><p>An administrator has blocked this phone. Its SMS are not used.</p></Note>
        : access && !access.approved ? <Note tone="warn"><p>An administrator has to let this phone in, under Settings, Phones. It has the code <strong>{phone.device.code}</strong>. What arrives until then is kept and sent afterwards.</p></Note> : null}
      {phone.allowed.sms ? null : <><Note tone="bad"><p>Android does not let eDots read SMS any more, so nothing is passed on.</p></Note><Blocked /></>}
      <dl className="facts">
        <dt>Name</dt><dd>{s.name}</dd><dt>SIM</dt><dd>{s.sim || 'Both SIMs'}</dd><dt>Senders</dt><dd>{s.senders || 'Every sender'}</dd>
        <dt>Passed on</dt><dd>{s.sent ? `${plural(s.sent, 'message')}, last ${when(s.last, now)}` : 'Nothing so far'}</dd>
      </dl>
      <div className="actions">
        <Button busy={busy === 'test'} onClick={() => doing('test', () => run(() => tellPhone('sms-test'), 'The test SMS is on the sheet.'))}>Send a test SMS</Button>
        <Button busy={busy === 'old'} onClick={async () => { if (await sure({ title: 'Send the SMS of the last 60 days?', text: 'Those that are on the sheet already are not written twice.', yes: 'Send them' })) doing('old', () => run(() => tellPhone<number>('sms-old', { days: 60 }), (n) => (n ? `${plural(n, 'message')} on the way.` : 'There was nothing to send.'))); }}>Send old SMS (last 60 days)</Button>
        <Button onClick={() => { setName(s.name); setSim(s.sim); setSenders(s.senders); setWhy(''); setChanging(true); }}>Change</Button>
        <Button look="stop" onClick={async () => { if (await sure({ title: 'Stop passing on SMS?', text: 'New SMS of this phone do not reach the sheet until you start it again.', yes: 'Stop', stop: true })) run(() => onPhone('sms-stop'), 'SMS are not passed on any more.'); }}>Stop</Button>
      </div>
    </Block>
  );
}
const Blocked = () => {
  const run = useDo();
  return (
    <div className="blocked"><p><strong>Allow SMS for eDots.</strong> When it is greyed out (Android 13 and newer): open the settings of this app, press ⋮ at the top, then “Allow restricted settings”, and come back.</p>
      <div className="actions"><Button small onClick={() => run(() => onPhone('permissions'))}>Ask again</Button><Button small onClick={() => run(() => tellPhone('settings'))}>Open the app's settings</Button></div></div>
  );
};

function Agent({ phone }: { phone: ThisPhone }) {
  const me = useMe(), run = useDo(), now = useNow(), [busy, setBusy] = useState(false), a = phone.agent, may = can(me, 'phone.manage');
  const turn = async () => { setBusy(true); await run(() => (a.on ? stopAgent(phone.device.code, me) : startAgent()), a.on ? 'Agent mode is off.' : 'Agent mode is on.'); setBusy(false); };
  return (
    <Block title="Agent mode" sub="This phone reads public product pages for eDots when a site refuses eDots its own connection. Best on a phone that stays charged and online." end={a.on ? <State of="done">On</State> : undefined}>
      {a.on ? <dl className="facts"><dt>Asked for work</dt><dd>{a.lastPoll ? when(a.lastPoll, now) : 'Not yet'}</dd><dt>Last work</dt><dd>{a.lastJob || 'None yet'}</dd></dl> : null}
      {may || a.on ? <div className="actions"><Button look={a.on ? 'stop' : 'line'} busy={busy} onClick={turn}>{a.on ? 'Stop' : 'Start'}</Button></div> : <p className="quiet">An administrator can switch it on.</p>}
    </Block>
  );
}

/** What keeps Android from stopping it. */
function Awake({ phone }: { phone: ThisPhone }) {
  const run = useDo(), ok = phone.allowed;
  return (
    <Block title="Working in the background" sub="Android stops an app that is not open, unless it is allowed to go on.">
      <ul className="awake">
        <li><State of={ok.battery ? 'done' : 'waiting'}>{ok.battery ? 'The battery saver leaves eDots alone' : 'The battery saver may stop eDots'}</State>{ok.battery ? null : <Button small onClick={() => run(() => onPhone('battery'))}>Keep eDots awake</Button>}</li>
        <li><State of={ok.notifications ? 'done' : 'waiting'}>{ok.notifications ? 'eDots may show that it is running' : 'eDots may not show that it is running'}</State>{ok.notifications ? null : <Button small onClick={() => run(() => onPhone('permissions'))}>Allow it</Button>}</li>
        <li><span className="quiet">Some makers have a switch of their own, called Auto-start.</span><Button small onClick={() => run(() => tellPhone('autostart'))}>Open it</Button></li>
      </ul>
    </Block>
  );
}

const install = () => tellPhone<string>('install'), after = (how: string) => (how === 'permission' ? 'Allow eDots to install apps, come back, and press Update again.' : 'Android asks you now. Press Update there.');
function ItsApp({ phone }: { phone: ThisPhone }) {
  const run = useDo(), newest = useNewest(), [busy, setBusy] = useState(false);
  const update = async () => { setBusy(true); await run(install, after); setBusy(false); };
  return (
    <Block title="The app" end={newest.data?.newer ? <Button small look="main" busy={busy} onClick={update}>Update to {newest.data.version}</Button> : <Button small busy={newest.isFetching} onClick={() => newest.refetch()}>Check for an update</Button>}>
      <dl className="facts"><dt>Version</dt><dd>{phone.app.version}{newest.data ? newest.data.newer ? `, ${newest.data.version} is ready` : ', the newest' : ''}</dd><dt>Phone</dt><dd>{phone.device.model}</dd><dt>Code</dt><dd><strong>{phone.device.code}</strong><br /><small className="quiet">eDots shows the same code for this phone under Settings, Phones.</small></dd></dl>
      {newest.error ? <p className="quiet">{sentence(newest.error)}</p> : null}
      <div className="actions"><Button small onClick={() => run(() => tellPhone('settings'))}>Android's settings of this app</Button></div>
    </Block>
  );
}
function Log({ phone }: { phone: ThisPhone }) {
  const all = [...phone.sms.log.map((line) => ({ line, of: 'SMS' })), ...phone.agent.log.map((line) => ({ line, of: 'Agent mode' }))], [shown, more] = useMore(all, 8);
  return all.length ? <Block title="What this phone did"><ul className="log">{shown.map((l, i) => <li key={`${i}${l.line}`}>{l.line}</li>)}</ul>{more}</Block> : null;
}

export function OnThisPhone() {
  const query = usePhone(), phone = query.data;
  if (!phone) return <Pending query={query} what="this phone" />;
  return <><Sms phone={phone} /><Agent phone={phone} /><Awake phone={phone} /><ItsApp phone={phone} /><Log phone={phone} /></>;
}

/** A phone that only passes on its SMS: no account, and it opens like this for as long as that is on. */
export function SmsOnly() {
  const query = usePhone(), phone = query.data;
  return (
    <main className="alone sms-only"><div className="page">
      <header className="page-head"><div className="mark"><img src="/favicon.svg" alt="" width={28} height={28} /><h1>eDots</h1></div><Link href="/sign-in" className="btn btn-line btn-small">Sign in</Link></header>
      <NewerApp />
      {phone ? <><Sms phone={phone} alone /><Awake phone={phone} /><ItsApp phone={phone} /><Log phone={phone} /></> : <Pending query={query} what="this phone" />}
    </div></main>
  );
}

export function NewerApp() {
  const newest = useNewest().data, run = useDo(), [busy, setBusy] = useState(false);
  if (!newest?.newer) return null;
  return <Note><p>A newer app is ready: version {newest.version}.</p><Button small look="main" busy={busy} onClick={async () => { setBusy(true); await run(install, after); setBusy(false); }}>Update</Button></Note>;
}
