// The portal logins as they really are, and the way to make one new.
import { checkLogin, mayConnect, useLogins, useMe, useSend, useWorkspace } from '../../lib/data.ts';
import { loginsOf } from '../../lib/connect.ts';
import type { KnownLogin } from '../../lib/connect.ts';
import { when } from '../../lib/format.ts';
import { useConnect } from '../../lib/open.ts';
import { Block, Table } from '../../ui/blocks.tsx';
import { Button, Pending, State, useDo, useNow } from '../../ui/kit.tsx';
import { StateOf } from '../connect.tsx';

const lower = (text: string) => text.replace(/^Yesterday/, 'yesterday');
// what waits for someone stands first, the rest in the order of the login check
const FIRST = ['ended', 'soon', 'unsure'], place = (l: KnownLogin) => (FIRST.indexOf(l.state) + 4) % 4;
export function Connections() {
  const me = useMe(), may = mayConnect(me), live = useWorkspace(), full = useLogins(), now = useNow(), connect = useConnect();
  const all = useSend(() => checkLogin('all'), 'audit'), run = useDo();
  if (may ? !full.data : !live.data) return <Pending query={may ? full : live} what="the connections" />;
  // a person who may only look gets the same states from the live overview
  const known: (KnownLogin & { by?: string })[] = may ? full.data!.logins.map((l) => ({ available: true, ...l })) : loginsOf(live.data!.connections), logins = known.toSorted((a, b) => place(a) - place(b));
  const last = Math.max(0, ...logins.map((l) => l.checked)), phone = live.data?.connections.find((c) => !c.state);
  return (
    <>
      <Block title="Portal logins" sub={last ? `Every login is tried each morning. Last time ${lower(when(last, now))}.` : undefined}
        end={may ? <Button small busy={all.isPending} onClick={() => run(() => all.mutateAsync(undefined), 'eDots tries every login now. The list shows the result in one to two minutes.')}>Check all</Button> : undefined}>
        {logins.length ? (
          <Table folds className="logins" label="Portal logins"><thead><tr><th>Login</th><th>State</th><th>Last tried</th>{may ? <th aria-label="Change" /> : null}</tr></thead>
            <tbody>{logins.map((l) => (
              <tr key={l.id}><td><strong>{l.name}</strong>{l.connected ? <small className="faint">{l.by ? `${l.by} signed in` : 'Signed in'} {lower(when(l.connected, now))}</small> : null}</td>
                <td><StateOf login={l} />{l.state !== 'ok' && !(l.connected > l.checked) && l.detail ? <small className="quiet">{l.detail.replace(/^\w/, (c) => c.toUpperCase())}</small> : null}</td>
                <td data-label="Last tried">{l.checked ? when(l.checked, now) : 'Never'}</td>
                {may ? <td className="do"><Button small look={l.state === 'ok' || l.state === 'info' ? 'line' : 'main'} aria-label={`Connect ${l.name}${l.state === 'ok' ? ' again' : ''}`} onClick={() => connect(l.id)}>{l.state === 'ok' ? 'Connect again' : 'Connect'}</Button></td> : null}</tr>
            ))}</tbody></Table>
        ) : <p className="quiet">The login check has not reported yet. Press Check all to start it.</p>}
      </Block>
      {phone ? <Block title="Phone that reads portals"><div><State of={phone.available ? 'done' : 'stopped'}>{phone.available ? 'Connected' : 'Not connected'}</State><p className="quiet">{phone.detail.replace(/\d{4}-\d\d-\d\dT[\d:.]+Z?/g, (t) => lower(when(t, now))).replace(/ · /, ', ').replace(/^\w/, (c) => c.toUpperCase())}</p></div></Block> : null}
    </>
  );
}
