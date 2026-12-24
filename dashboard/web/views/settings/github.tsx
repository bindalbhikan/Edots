// GitHub's secrets and variables in plain words. A secret is locked in this browser and never comes back; a switch between
// practice and live asks before it changes.
import { RefreshCw } from 'lucide-react';
import { useState } from 'react';
import { control } from '../../lib/api.ts';
import { saveSecret, saveVariable, useGithub, useSend } from '../../lib/data.ts';
import { plural, when } from '../../lib/format.ts';
import { plainName } from '../../lib/names.ts';
import type { Github, GithubName } from '../../lib/types.ts';
import { Block, Table, useMore } from '../../ui/blocks.tsx';
import { Button, Field, Note, Pending, SearchBox, Sheet, useDo, useNow, useOver } from '../../ui/kit.tsx';

/** The choice a switch stands on now, its usual one while it is not set. */
export const choiceOf = (n: GithubName) => n.choices?.find((c) => c.value === (n.value ?? n.usual)) || (n.value === undefined ? n.choices?.[0] : undefined);
const short = (label: string) => label.split(':')[0];
const live = (label?: string) => /^Live\b/.test(label || '');
/** Characters of one value; locked, more than this is over the app API's limit for one request. */
const LONGEST = 9_000;

export function GithubKeys() {
  const all = useGithub(), [search, setSearch] = useState(''), [open, setOpen] = useState(''), [giving, setGiving] = useState(false);
  if (!all.data) return <Pending query={all} what="GitHub's keys" />;
  const words = search.trim().toLowerCase().split(/\s+/).filter(Boolean), fits = (n: GithubName) => { const text = `${n.name} ${n.about} ${n.used.join(' ')}`.toLowerCase(); return words.every((w) => text.includes(w)); };
  const groups = all.data.groups.map((g) => ({ ...g, names: g.names.filter(fits) })).filter((g) => g.names.length), one = all.data.groups.flatMap((g) => g.names).find((n) => n.name === open);
  return (
    <>
      {all.data.refused.length ? <Refused look={() => all.refetch()} busy={all.isFetching} give={() => setGiving(true)} /> : null}
      <SearchBox label="Find a key or setting" placeholder="Find a key or setting, for example OMSGuru password" value={search} onChange={(e) => setSearch(e.target.value)} />
      {groups.map((g) => <Names key={g.title} title={g.title} names={g.names} whole={words.length > 0} open={setOpen} />)}
      {groups.length ? null : <p className="quiet">Nothing has these words.</p>}
      {all.data.unused.length && !words.length ? <Block title="No working uses these" sub="They are on GitHub, but nothing reads them any more. They do no harm."><p className="quiet names">{all.data.unused.join(', ')}</p></Block> : null}
      {words.length ? null : <TokenBlock token={all.data.token} give={() => setGiving(true)} />}
      {one ? <Change key={one.name} n={one} of={all.data} close={() => setOpen('')} /> : null}
      {giving ? <GiveToken close={() => setGiving(false)} /> : null}
    </>
  );
}

function Names({ title, names, whole, open }: { title: string; names: GithubName[]; whole: boolean; open: (name: string) => void }) {
  const [some, more] = useMore(names, 8), now = useNow(), shown = whole ? names : some;
  const state = (n: GithubName) => {
    if (n.set === null) return <span className="faint">Not known</span>;
    if (n.choices) { const c = choiceOf(n); return c ? <strong className={live(c.label) ? 'good' : undefined}>{short(c.label)}</strong> : <span className="warned">{n.value}</span>; }
    if (!n.set) return n.usual ? <>{n.usual} <small className="quiet">the usual value</small></> : <span className="faint">Not set</span>;
    return n.secret ? <>Set{n.changed ? <small className="quiet">Changed {when(n.changed, now).replace(/^(Yesterday|Today)/, (w) => w.toLowerCase())}</small> : null}</> : <>{n.value}</>;
  };
  return (
    <Block title={title}>
      <Table folds className="github" label={title}><thead><tr><th>What it is</th><th>Now</th><th className="do"><span className="sr">Change it</span></th></tr></thead><tbody>{shown.map((n) => (
        <tr key={n.name}><td>{n.about}<small className="quiet">{n.name}</small></td><td data-label="Now">{state(n)}</td>
          <td className="do"><Button small aria-label={`Change ${n.name}`} onClick={() => open(n.name)}>{n.set === false && !n.usual && !n.choices ? 'Add' : 'Change'}</Button></td></tr>
      ))}</tbody></Table>{whole ? null : more}
    </Block>
  );
}

function Change({ n, of, close }: { n: GithubName; of: Github; close: () => void }) {
  const before = n.choices ? choiceOf(n)?.value ?? '' : n.value ?? '', [value, setValue] = useState(before), run = useDo(), { sure } = useOver(), many = /JSON|RATES/.test(n.name);
  const save = useSend((v: string) => (n.secret ? saveSecret({ name: n.name, value: v, key: of.key }) : saveVariable({ name: n.name, value: v })), 'github', 'audit');
  const next = n.secret ? value.trim() : value.trim().replace(/\s*\n\s*/g, ' '), ready = n.secret ? next.length > 0 && next.length <= LONGEST : next !== before && (next !== '' || n.set === true);
  const go = async () => {
    if (!ready) return;
    const chosen = n.choices?.find((c) => c.value === next);
    if (chosen && !await sure({ title: `${n.about}?`, text: live(chosen.label) ? `${chosen.label}. From the next run on this happens on the portal and cannot be called back.` : `${chosen.label}. This counts from the next run on.`, yes: `Switch to ${short(chosen.label).toLowerCase()}`, stop: live(chosen.label) })) return;
    if (await run(() => save.mutateAsync(next).then(() => true), 'Saved. The next run uses it.')) close();
  };
  return (
    <Sheet title={n.about} sub={n.name} close={close} foot={<><Button look="main" disabled={!ready} busy={save.isPending} onClick={go}>Save</Button>
      {!n.secret && !n.choices && n.set && n.usual ? <Button look="text" onClick={() => setValue('')}>Back to the usual value, {n.usual}</Button> : null}</>}>
      <form className="form" onSubmit={(e) => { e.preventDefault(); go(); }}>
        {n.also ? <Note tone="warn"><p>{n.also}</p></Note> : null}
        {n.choices ? <fieldset className="choices"><legend className="sr">{n.about}</legend>{n.choices.map((c) => <label key={c.value}><input type="radio" name="value" checked={value === c.value} onChange={() => setValue(c.value)} /><span>{c.label}</span></label>)}</fieldset>
          : <Field label={n.secret ? 'New value' : 'Value'} hint={n.secret ? 'It is locked in this browser. Only GitHub can open it, and it is never shown again.' : n.usual ? `Leave it empty for the usual value, ${n.usual}.` : undefined}>
            {many ? <textarea className="input" rows={6} autoComplete="off" spellCheck={false} value={value} onChange={(e) => setValue(e.target.value)} />
              : <input className="input" type={n.secret ? 'password' : 'text'} autoComplete={n.secret ? 'new-password' : 'off'} spellCheck={false} value={value} onChange={(e) => setValue(e.target.value)} />}</Field>}
        {next.length > LONGEST ? <p className="bad">This is too long to save here.</p> : null}
        <Used by={n.used} />
        <p className="quiet">This changes GitHub, where the workings run. A computer that runs them by hand keeps its own copy in the file .env.</p>
        <button type="submit" hidden />
      </form>
    </Sheet>
  );
}
function Used({ by }: { by: string[] }) {
  const mine = by.filter((w) => !/^Dev - /.test(w)).map((w) => plainName(w)), list = mine.length ? mine : by.map((w) => plainName(w));
  const [shown, more] = useMore(list, 6);
  return <div className="used"><p><strong>{list.length === 1 ? 'One working uses it' : `${plural(list.length, 'working')} use it`}</strong></p><p className="quiet">{shown.join(', ')}</p>{more}</div>;
}

// ------------------------------------------------------------------ what eDots itself may do on GitHub

const RIGHTS = <strong>Actions, Secrets and Variables</strong>;
const Refused = ({ look, busy, give }: { look: () => void; busy: boolean; give: () => void }) => (
  <Block title="GitHub does not let eDots change these yet" sub="Only you can allow it, once. It takes about a minute.">
    <ol className="how">
      <li><strong>Open your tokens on GitHub</strong><div><a className="btn btn-line btn-small" href="https://github.com/settings/personal-access-tokens" target="_blank" rel="noreferrer">Open GitHub</a></div></li>
      <li><strong>Choose the token eDots uses and press Edit</strong><span className="quiet">Under Repository permissions, set {RIGHTS} to Read and write. Then save. The token itself stays the same.</span></li>
      <li><strong>Come back here</strong><div><Button small icon={<RefreshCw size={16} />} busy={busy} onClick={look}>Look again</Button></div></li>
    </ol>
    <p className="quiet">Not sure which token it is? Make a new one and <button type="button" className="link" onClick={give}>save it here</button>.</p>
  </Block>
);
function TokenBlock({ token, give }: { token: Github['token']; give: () => void }) {
  const now = useNow(), run = useDo(), { sure } = useOver(), back = useSend(() => control('github.token', { token: '' }), 'github', 'audit');
  return (
    <Block title="How eDots gets into GitHub" sub={token ? `With the token ending in ${token.last4}, saved ${when(token.saved, now).replace(/^(Yesterday|Today)/, (w) => w.toLowerCase())}${token.by ? ` by ${token.by}` : ''}` : 'With the token it was set up with'}
      end={<div className="acts">{token ? <Button small look="text" busy={back.isPending} onClick={async () => { if (await sure({ title: 'Go back to the first token?', text: 'The token saved here is deleted from eDots. On GitHub it stays valid until you delete it there.', yes: 'Go back' })) run(() => back.mutateAsync(undefined), 'eDots uses its first token again.'); }}>Use the first one</Button> : null}
        <Button small onClick={give}>Save another token</Button></div>} />
  );
}
function GiveToken({ close }: { close: () => void }) {
  const [token, setToken] = useState(''), run = useDo(), save = useSend((t: string) => control('github.token', { token: t }), 'github', 'audit');
  const go = async () => { if (token.trim() && await run(() => save.mutateAsync(token.trim()).then(() => true), 'Saved. eDots uses this token now.')) close(); };
  return (
    <Sheet title="Another GitHub token" close={close} foot={<Button look="main" disabled={token.trim().length < 20} busy={save.isPending} onClick={go}>Try it and save</Button>}>
      <form className="form" onSubmit={(e) => { e.preventDefault(); go(); }}>
        <ol className="how">
          <li><strong>Make a token on GitHub</strong><span className="quiet">Choose only the repository of eDots. Under Repository permissions, set {RIGHTS} to Read and write.</span>
            <div><a className="btn btn-line btn-small" href="https://github.com/settings/personal-access-tokens/new" target="_blank" rel="noreferrer">Open GitHub</a></div></li>
          <li><strong>Copy it and put it in here</strong><Field label="Token" hint="eDots tries it first and keeps it encrypted. Only its last four characters are shown afterwards."><input className="input" type="password" autoComplete="off" value={token} onChange={(e) => setToken(e.target.value)} /></Field></li>
        </ol>
        <button type="submit" hidden />
      </form>
    </Sheet>
  );
}
