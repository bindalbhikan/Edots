// How eDots behaves and who may use it. Every part is its own address: /settings/people.
import { Link } from 'wouter';
import type { ReactNode } from 'react';
import { useMe } from '../../lib/data.ts';
import { settingsFor } from '../../lib/pages.ts';
import { Block, Group, PageHead } from '../../ui/blocks.tsx';
import { Strip } from '../../ui/kit.tsx';
import { OnThisPhone } from '../phone.tsx';
import { Connections } from './connections.tsx';
import { GithubKeys } from './github.tsx';
import { Activity, Alone, Memory, Phones, You } from './more.tsx';
import { Keys, Model } from './model.tsx';
import { People, Roles } from './people.tsx';

const VIEWS: Record<string, () => ReactNode> = { you: () => <Block title="Your account" className="account"><You /></Block>, 'this-phone': OnThisPhone, alone: Alone, model: Model, keys: Keys, github: GithubKeys, memory: Memory, people: People, roles: Roles, phones: Phones, connections: Connections, activity: Activity };

export function Settings({ part }: { part?: string }) {
  const parts = settingsFor(useMe()), here = parts.find((p) => p.id === part) || parts[0], View = VIEWS[here.id];
  return (
    <div className="page">
      <PageHead title="Settings" />
      <div className="settings">
        <Strip label="Settings" at={here.id}>{parts.map((p) => <Link key={p.id} href={`/settings/${p.id}`} aria-current={p === here ? 'page' : undefined}>{p.label}</Link>)}</Strip>
        <Group title={here.label} sub={here.about}><View key={here.id} /></Group>
      </div>
    </div>
  );
}
