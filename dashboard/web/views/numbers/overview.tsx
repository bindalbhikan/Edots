// The first page of a portal: the main figure of every part of it, then its day so far and what stands out. What a part is for
// stands on its own page, and here as the hint of its card.
import { ChevronRight, CircleAlert } from 'lucide-react';
import type { ReactNode } from 'react';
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

/** Two short lines under a figure: what it is, and the first thing to know about it. The rest is on its own page. */
const Said = ({ f }: { f: { label: string; note: string } }) => <><span className="line">{tied(f.label)}</span><span className="line faint">{tied(f.note.split(/\. (?=[A-Z₹\d])/)[0])}</span></>;

/** `n` is this portal's share of the numbers (`numbersOf`), `under` the portals that sell through it with theirs, and
    `missing` says why a part has no figure. */
export function Overview({ area, parts, n, under, missing }: { area: Area; parts: Part[]; n: Numbers; under: { area: Area; n: Numbers }[]; missing: (p: Part) => string }) {
  const ws = useWorkspace().data, me = useMe(), now = useNow(), id = area.portal!, figures = headlines(n, id);
  const mine = (ws?.workflows || []).filter((w) => groupOf(w.name) === area.label), broke = mine.filter((w) => w.status === 'failed').length;
  const logins = can(me, 'connections.read') ? (ws?.connections || []).filter((c) => c.state && id !== 'other' && portalOf(c.name) === id) : [], ended = logins.filter((c) => c.state === 'ended').length, soon = logins.filter((c) => c.state === 'soon').length;
  return (
    <>
      <ul className="sections" aria-label={`Parts of ${area.label}, and what each is for`}>
        {parts.filter((p) => p.id !== 'overview').map((p) => {
          const f = figures.find((h) => h.part === p.id);
          return <Section key={p.id} to={pathOf(area, p)} label={p.label} about={p.about} bad={p.bots.some((b) => n[`run_${b}`]?.ok === false)}
            value={p.id === 'workings' ? (ws ? num(mine.length) : undefined) : f?.value} note={p.id === 'workings' ? (broke ? `${num(broke)} failed in the last run` : 'All worked in their last run') : f ? <Said f={f} /> : missing(p)} />;
        })}
        {under.map((u) => { const f = headlines(u.n, u.area.portal)[0]; return <Section key={u.area.id} to={`/${u.area.id}`} logo={u.area.portal} label={u.area.label} about={u.area.about} value={f?.value} note={f ? <Said f={f} /> : 'No numbers yet'} />; })}
        {logins.length ? <Section to="/settings/connections" label="Portal logins" about={`The ${area.label} accounts eDots is signed in to. When one has ended, sign in again here.`}
          value={num(logins.length)} bad={ended > 0} note={ended || soon ? [ended ? `${num(ended)} signed out` : '', soon ? `${plural(soon, 'login')} runs out soon` : ''].filter(Boolean).join(', ') : 'All of them work'} /> : null}
      </ul>
      <PortalDay n={n} id={id} now={now} marks={ws ? marksOfDay(ws, now) : []} />
    </>
  );
}

const Section = ({ to, logo, label, about, value, note, bad }: { to: string; logo?: PortalId; label: string; about: string; value?: string; note: ReactNode; bad?: boolean }) => (
  <li><Link href={to} title={about}>
    <h2>{logo ? <Tile of={logo} /> : null}{label}{bad ? <CircleAlert size={16} className="bad" aria-label="Something failed here" /> : null}<ChevronRight size={18} aria-hidden /></h2>
    <div><strong>{value ?? '—'}</strong><small className="quiet">{note}</small></div>
  </Link></li>
);
