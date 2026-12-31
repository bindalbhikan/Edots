// The three pages of what eDots does by itself share one place in the menu; these are their tabs.
import { Link } from 'wouter';
import { useSession } from '../lib/data.ts';
import { workFor } from '../lib/pages.ts';
import { Strip } from '../ui/kit.tsx';

export function WorkTabs({ at }: { at: string }) {
  const session = useSession().data, tabs = session ? workFor(session) : [];
  return tabs.length > 1 ? <Strip className="tabs" label="Parts of Workings" at={at}>{tabs.map((t) => <Link key={t.to} href={t.to} aria-current={t.to === at ? 'page' : undefined}>{t.label}</Link>)}</Strip> : null;
}
