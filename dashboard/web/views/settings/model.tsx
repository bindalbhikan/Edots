import { ArrowDown, ArrowUp, Plus, RefreshCw, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { patch, post, put, remove } from '../../lib/api.ts';
import { can, useKeys, useMe, useModels, useSend, useSettings } from '../../lib/data.ts';
import { until, when } from '../../lib/format.ts';
import type { ApiKey, Settings } from '../../lib/types.ts';
import { Block, None, Row, Table } from '../../ui/blocks.tsx';
import { Button, Field, IconButton, Pending, Picks, Sheet, useDo, useNow, useOver } from '../../ui/kit.tsx';

export const PROVIDERS: Record<string, string> = { anthropic: 'Anthropic', openai: 'OpenAI', google: 'Google Gemini', nvidia: 'NVIDIA', groq: 'Groq', openrouter: 'OpenRouter', cloudflare: 'Cloudflare Workers AI' };
const nameOf = (p: string) => PROVIDERS[p] || p;

export function Model() {
  const saved = useSettings(), models = useModels(), me = useMe(), may = can(me, 'agent.manage'), run = useDo(), [draft, setDraft] = useState<Settings | null>(null);
  useEffect(() => { if (saved.data) setDraft(saved.data); }, [saved.data]);
  const save = useSend((s: Settings) => put('/api/agent/settings', { model: s.model, tier: s.tier, order: s.order, revision: s.revision }), 'settings');
  const refresh = useSend(() => post('/api/agent/models/refresh'), 'models');
  if (!draft || !saved.data) return <Pending query={saved} what="the model settings" />;
  const changed = JSON.stringify(draft) !== JSON.stringify(saved.data), move = (i: number, by: number) => { const order = [...draft.order]; [order[i], order[i + by]] = [order[i + by], order[i]]; setDraft({ ...draft, order }); };
  const off = draft.providers.filter((p) => !draft.order.includes(p)), known = Object.entries(models.data || {}).filter(([, m]) => m.ids.length);
  return (
    <form className="group" onSubmit={(e) => { e.preventDefault(); run(() => save.mutateAsync(draft), 'Saved. The next answer uses it.'); }}>
      <Row><Block w={6} title="Which one answers">
      <Field label="Model" hint="“Best available” goes through the order and takes the first that answers.">
        <select className="input" disabled={!may} value={draft.model} onChange={(e) => setDraft({ ...draft, model: e.target.value })}>
          <option value="auto">Best available</option>
          {draft.model !== 'auto' && !known.some(([p, m]) => m.ids.some((id) => `${p}/${id}` === draft.model)) ? <option value={draft.model}>{draft.model}</option> : null}
          {known.map(([p, m]) => <optgroup key={p} label={nameOf(p)}>{m.ids.map((id) => <option key={id} value={`${p}/${id}`}>{id}</option>)}</optgroup>)}
        </select>
      </Field>
      <div className="field"><span>How it thinks</span><Picks label="How it thinks" of={[{ value: 'smart', label: 'Careful' }, { value: 'fast', label: 'Quick' }]} picked={draft.tier} pick={(tier) => may && setDraft({ ...draft, tier })} />
        <small>{draft.tier === 'smart' ? 'The better model of each company. Slower, for real questions.' : 'The smaller model of each company. Faster, for simple questions.'}</small></div>
      </Block><Block w={6} title="Order" sub="The next one steps in when one does not answer">
        <ol className="lines order">{draft.order.map((p, i) => (
          <li key={p}><span>{i + 1}. {nameOf(p)}</span>{may ? <span className="acts">
            <IconButton label={`Move ${nameOf(p)} up`} disabled={!i} onClick={() => move(i, -1)}><ArrowUp size={18} /></IconButton>
            <IconButton label={`Move ${nameOf(p)} down`} disabled={i === draft.order.length - 1} onClick={() => move(i, 1)}><ArrowDown size={18} /></IconButton>
            <IconButton label={`Leave ${nameOf(p)} out`} disabled={draft.order.length === 1} onClick={() => setDraft({ ...draft, order: draft.order.filter((x) => x !== p) })}><X size={18} /></IconButton></span> : null}</li>
        ))}</ol>
        {may && off.length ? <div className="picks">{off.map((p) => <button key={p} type="button" className="pick" onClick={() => setDraft({ ...draft, order: [...draft.order, p] })}>Add {nameOf(p)}</button>)}</div> : null}
      </Block></Row>
      {may ? <div className="acts"><Button type="submit" look="main" disabled={!changed} busy={save.isPending}>Save</Button>{changed ? <Button onClick={() => setDraft(saved.data!)}>Undo</Button> : null}
        <Button look="text" icon={<RefreshCw size={16} />} busy={refresh.isPending} onClick={() => run(() => refresh.mutateAsync(undefined), 'The list of models is up to date.')}>Read the list of models again</Button></div> : null}
    </form>
  );
}

export function Keys() {
  const keys = useKeys(), me = useMe(), may = can(me, 'agent.manage'), run = useDo(), { sure } = useOver(), now = useNow(), [adding, setAdding] = useState(false);
  const change = useSend(({ id, body }: { id: string; body: object }) => patch(`/api/agent/keys/${id}`, body), 'keys'), drop = useSend((id: string) => remove(`/api/agent/keys/${id}`), 'keys');
  if (!keys.data) return <Pending query={keys} what="the keys" />;
  const list = [...keys.data.keys].sort((a, b) => nameOf(a.provider).localeCompare(nameOf(b.provider)) || a.position - b.position), first = (k: ApiKey) => list.find((x) => x.provider === k.provider) === k;
  const state = (k: ApiKey) => k.status === 'bad' ? <span className="bad">Refused{k.lastError ? `: ${k.lastError}` : ''}</span> : k.restingUntil > now ? <>Limit reached, used again {until(k.restingUntil, now)}</> : k.lastUsed ? <>Last used {when(k.lastUsed, now).replace(/^Yesterday/, 'yesterday')}</> : <>Not used yet</>;
  return (
    <>
      <Block title="Saved keys" sub="Cloudflare Workers AI needs none" end={may ? <Button small icon={<Plus size={16} />} onClick={() => setAdding(true)}>Add a key</Button> : null}>
        <Table folds label="Saved keys"><thead><tr><th>Company</th><th>Key</th><th>State</th>{may ? <th className="do"><span className="sr">Change it</span></th> : null}</tr></thead><tbody>{list.length ? list.map((k) => (
          <tr key={k.id}><td><strong>{nameOf(k.provider)}</strong></td><td>{k.label ? `${k.label}, ending` : 'Ending'} in {k.last4}</td><td className="quiet">{state(k)}</td>
            {may ? <td className="do"><div className="acts">{!first(k) ? <Button look="text" small onClick={() => run(() => change.mutateAsync({ id: k.id, body: { move: 'up' } }))}>Use earlier</Button> : null}
              {k.status !== 'ok' ? <Button look="text" small onClick={() => run(() => change.mutateAsync({ id: k.id, body: { reset: true } }), 'It is tried again with the next answer.')}>Try again</Button> : null}
              <Button look="stop" small onClick={async () => { if (await sure({ title: 'Remove this key?', text: `The ${nameOf(k.provider)} key ending in ${k.last4} is deleted here. It stays valid at ${nameOf(k.provider)} until you revoke it there.`, yes: 'Remove it', stop: true })) run(() => drop.mutateAsync(k.id), 'Removed.'); }}>Remove</Button></div></td> : null}</tr>
        )) : <None of={may ? 4 : 3}>No keys are saved here.</None>}</tbody></Table>
      </Block>
      {adding ? <AddKey providers={keys.data.providers} close={() => setAdding(false)} /> : null}
    </>
  );
}
function AddKey({ providers, close }: { providers: string[]; close: () => void }) {
  const [provider, setProvider] = useState(providers[0]), [key, setKey] = useState(''), [label, setLabel] = useState(''), run = useDo(), add = useSend((body: object) => post('/api/agent/keys', body), 'keys', 'models');
  const save = async () => { if (await run(() => add.mutateAsync({ provider, key: key.trim(), label: label.trim() }), 'The key is saved.')) close(); };
  return (
    <Sheet title="Add a key" close={close} foot={<Button look="main" disabled={key.trim().length < 10} busy={add.isPending} onClick={save}>Save the key</Button>}>
      <form className="form" onSubmit={(e) => { e.preventDefault(); save(); }}>
        <Field label="Company"><select className="input" value={provider} onChange={(e) => setProvider(e.target.value)}>{providers.map((p) => <option key={p} value={p}>{nameOf(p)}</option>)}</select></Field>
        <Field label="Key" hint="It is stored encrypted. Only its last four characters are shown afterwards."><input className="input" type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} /></Field>
        <Field label="Name" hint="To tell two keys of one company apart. You can leave it empty."><input className="input" maxLength={40} value={label} onChange={(e) => setLabel(e.target.value)} /></Field>
        <button type="submit" hidden />
      </form>
    </Sheet>
  );
}
