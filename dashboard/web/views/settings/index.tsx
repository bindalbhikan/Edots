// How eDots behaves and who may use it. Every part is its own address: /settings/people.
import { Link } from 'wouter';
import type { ReactNode } from 'react';
import { useMe } from '../../lib/data.ts';
import { settingsFor } from '../../lib/pages.ts';
import { Strip } from '../../ui/kit.tsx';
import { Activity, Alone, Connections, Memory, Phones, You } from './more.tsx';
import { Keys, Model } from './model.tsx';
import { People, Roles } from './people.tsx';

const VIEWS: Record<string, () => ReactNode> = { you: You, alone: Alone, model: Model, keys: Keys, memory: Memory, people: People, roles: Roles, phones: Phones, connections: Connections, activity: Activity };

export function Settings({ part }: { part?: string }) {
  const parts = settingsFor(useMe()), here = parts.find((p) => p.id === part) || parts[0], View = VIEWS[here.id];
  return (
    <div className="page">
      <h1>Settings</h1>
      <div className="settings">
        <Strip label="Settings" at={here.id}>{parts.map((p) => <Link key={p.id} href={`/settings/${p.id}`} aria-current={p === here ? 'page' : undefined}>{p.label}</Link>)}</Strip>
        <section aria-labelledby="part"><div><h2 id="part">{here.label}</h2><p className="quiet">{here.about}</p></div><View key={here.id} /></section>
      </div>
    </div>
  );
}
