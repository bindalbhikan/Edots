// The first page of a portal: its three main figures, a line for every other part, then its day so far and what stands out. What a part is for
// stands on its own page, and here as the hint of its card.
import { CircleAlert } from 'lucide-react';
import { Link } from 'wouter';
import { headlines } from '../../lib/brief.ts';
import { can, useMe, useWorkspace } from '../../lib/data.ts';
import { num, plural, tied } from '../../lib/format.ts';
import { groupOf } from '../../lib/names.ts';
import { pathOf } from '../../lib/pages.ts';
import type { Area, Part } from '../../lib/pages.ts';
import { portalOf } from '../../lib/portals.ts';
import type { PortalId } from '../../lib/portals.ts';
import { marksOfDay } from '../../lib/schedule.ts';
import type { Numbers } from '../../lib/types.ts';
import { Tile } from '../../ui/blocks.tsx';
import { useNow } from '../../ui/kit.tsx';
import { PortalDay } from '../day.tsx';

interface Way { key: string; to: string; label: string; about: string; value?: string; says: string; note?: string; bad?: boolean; logo?: PortalId }
const first = (s: string) => s.split(/\. (?=[A-Z₹\d])/)[0].replace(/\.$/, '');
/** The parts whose figure stands large, in this order; a portal without one of them shows its next part instead. */
const MAIN = ['sale', 'orders', 'payments'];

/** `n` is this portal's share of the numbers (`numbersOf`), `under` the portals that sell through it with theirs, and
    `missing` says why a part has no figure. */
export function Overview({ area, parts, n, under, missing }: { area: Area; parts: Part[]; n: Numbers; under: { area: Area; n: Numbers }[]; missing: (p: Part) => string }) {
  const ws = useWorkspace().data, me = useMe(), now = useNow(), id = area.portal!, figures = headlines(n, id);
  const mine = (ws?.workflows || []).filter((w) => groupOf(w.name) === area.label), broke = mine.filter((w) => w.status === 'failed').length;
  const logins = can(me, 'connections.read') ? (ws?.connections || []).filter((c) => c.state && id !== 'other' && portalOf(c.name) === id) : [], ended = logins.filter((c) => c.state === 'ended').length, soon = logins.filter((c) => c.state === 'soon').length;
  const ways: Way[] = parts.filter((p) => p.id !== 'overview').map((p) => {
    const f = figures.find((h) => h.part === p.id), at = { key: p.id, to: pathOf(area, p), label: p.label, about: p.about, bad: p.bots.some((b) => n[`run_${b}`]?.ok === false) };
    if (p.id === 'workings') return { ...at, value: ws ? num(mine.length) : undefined, says: broke ? `${num(broke)} failed in the last run` : 'All worked in their last run' };
    return { ...at, value: f?.value, says: f?.label || first(missing(p)), note: f && first(f.note) };
  });
  const known = ways.filter((w) => w.note !== undefined), main = [...MAIN.flatMap((k) => known.filter((w) => w.key === k)), ...known.filter((w) => !MAIN.includes(w.key))].slice(0, 3);
  const rest: Way[] = [...ways.filter((w) => !main.includes(w)),
    ...under.map((u) => { const f = headlines(u.n, u.area.portal)[0]; return { key: u.area.id, to: `/${u.area.id}`, logo: u.area.portal, label: u.area.label, about: u.area.about, value: f?.value, says: f?.label || 'No numbers yet' }; }),
    ...(logins.length ? [{ key: 'logins', to: '/settings/connections', label: 'Portal logins', about: `The ${area.label} accounts eDots is signed in to. When one has ended, sign in again here.`, value: num(logins.length), bad: ended > 0,
      says: ended || soon ? [ended ? `${num(ended)} signed out` : '', soon ? `${plural(soon, 'login')} runs out soon` : ''].filter(Boolean).join(', ') : 'All of them work' }] : [])];
  return (
    <>
      {main.length ? <ul className="sections" aria-label={`The main figures of ${area.label}`}>{main.map((w) => (
        <li key={w.key}><Link href={w.to} title={w.about}><Name w={w} /><div><strong>{w.value ?? '—'}</strong><small className="quiet"><span className="line">{tied(w.says)}</span><span className="line faint">{tied(w.note!)}</span></small></div></Link></li>))}</ul> : null}
      <ul className="parts" aria-label={`Other parts of ${area.label}`}>{rest.map((w) => (
        <li key={w.key}><Link href={w.to} title={w.about}><Name w={w} /><small className="quiet line">{tied(w.says)}</small><strong>{w.value ?? '—'}</strong></Link></li>))}</ul>
      <PortalDay n={n} id={id} now={now} marks={ws ? marksOfDay(ws, now) : []} />
    </>
  );
}

const Name = ({ w }: { w: Way }) => <h2>{w.logo ? <Tile of={w.logo} /> : null}{w.label}{w.bad ? <CircleAlert size={16} className="bad" aria-label="Something failed here" /> : null}</h2>;
