// The numbers each working brings after its run, one topic at a time.
import { CircleAlert } from 'lucide-react';
import { useEffect } from 'react';
import type { ReactNode } from 'react';
import { Link, Redirect } from 'wouter';
import { freshness, headlines } from '../../lib/brief.ts';
import { useNumbers } from '../../lib/data.ts';
import { when } from '../../lib/format.ts';
import { TOPICS } from '../../lib/pages.ts';
import type { Bot, Numbers as All } from '../../lib/types.ts';
import { Note, Pending, Strip, useNow } from '../../ui/kit.tsx';
import { Ads } from './ads.tsx';
import { AjioSpfPage, AjioTatPage } from './ajio.tsx';
import { MyntraSpfPage } from './myntra-spf.tsx';
import { ReturnsPage } from './returns.tsx';
import { SalePage } from './sale.tsx';
import { VmsPage } from './vms.tsx';

const LAST = 'edots-topic';
const remembered = () => { try { return localStorage.getItem(LAST); } catch { return null; } };
const VIEWS: Record<string, { has: (n: All) => unknown; view: (n: All) => ReactNode; published: (n: All) => string | undefined }> = {
  sale: { has: (n) => n.sale, view: (n) => <SalePage sale={n.sale!} today={n.sale_today} />, published: (n) => n.sale?.published_at },
  vms: { has: (n) => n.vms || n.vms_erp, view: (n) => <VmsPage vms={n.vms} erp={n.vms_erp} />, published: (n) => n.vms?.published_at || n.vms_erp?.published_at },
  'ajio-tat': { has: (n) => n.ajio_tat, view: (n) => <AjioTatPage tat={n.ajio_tat!} />, published: (n) => n.ajio_tat?.published_at },
  'ajio-spf': { has: (n) => n.ajio_spf, view: (n) => <AjioSpfPage spf={n.ajio_spf!} />, published: (n) => n.ajio_spf?.published_at },
  'myntra-spf': { has: (n) => Object.keys(n.myntra_spf?.accounts || {}).length, view: (n) => <MyntraSpfPage spf={n.myntra_spf!} />, published: (n) => n.myntra_spf?.published_at },
  returns: { has: (n) => n.returns || n.returns_year, view: (n) => <ReturnsPage month={n.returns} year={n.returns_year} />, published: (n) => n.returns?.published_at || n.returns_year?.published_at },
  ads: { has: (n) => n.myntra_ads?.accounts?.length || n.ajio_ads?.months?.length, view: (n) => <Ads myntra={n.myntra_ads} ajio={n.ajio_ads} />, published: (n) => [n.myntra_ads?.published_at, n.ajio_ads?.published_at].filter(Boolean).sort().at(-1) },
};
// said beside the monthly ones: old is how they are meant to be
const MONTHLY = new Set(['returns']);

export function Numbers({ topic }: { topic?: string }) {
  const numbers = useNumbers(), now = useNow(), here = TOPICS.find((t) => t.id === topic), n = numbers.data;
  useEffect(() => { if (here) try { localStorage.setItem(LAST, here.id); } catch { /* the first topic opens next time */ } }, [here]);
  if (!here) return <Redirect to={`/numbers/${TOPICS.find((t) => t.id === remembered())?.id || 'sale'}`} replace />;
  const head = n && headlines(n, now).find((h) => h.topic === here.id), fresh = n && freshness(VIEWS[here.id].published(n), now);
  return (
    <div className="page">
      <h1 className="sr">Numbers</h1>
      <Strip className="tabs" label="Topics" at={here.id}>{TOPICS.map((t) => <Link key={t.id} href={`/numbers/${t.id}`} aria-current={t === here ? 'page' : undefined}>{t.label}{n && t.bots.some((b) => n[`run_${b}`]?.ok === false) ? <CircleAlert aria-label="Its last run failed" /> : null}</Link>)}</Strip>
      {!n ? <Pending query={numbers} what="the numbers" /> : (
        <>
          <div className="lead">{head ? <p><span className="quiet">{head.label}</span><strong>{head.value}</strong><span className="quiet">{head.note}</span></p> : null}
            <Runs n={n} bots={here.bots} now={now} fresh={fresh && (!fresh.old || MONTHLY.has(here.id)) ? { ...fresh, old: false } : fresh} /></div>
          {VIEWS[here.id].has(n) ? VIEWS[here.id].view(n) : <Note><p>No numbers yet. They appear after the working's next run.</p></Note>}
        </>
      )}
    </div>
  );
}

function Runs({ n, bots, now, fresh }: { n: All; bots: Bot[]; now: number; fresh?: { text: string; old: boolean } | null }) {
  const names: Record<string, string> = { myntra_ads: 'Myntra ads', ajio_ads: 'AJIO ads' }, failed = bots.map((b) => ({ b, r: n[`run_${b}`] })).filter((x) => x.r && !x.r.ok);
  return (
    <div className="fresh">
      {fresh ? <span className={fresh.old ? 'old' : 'faint'}>{fresh.text}{fresh.old ? '. Older than usual.' : ''}</span> : null}
      {failed.map(({ b, r }) => <span key={b} className="bad"><CircleAlert size={16} aria-hidden />{names[b] ? `${names[b]}: the` : 'The'} last run failed {when(r!.started_at, now).replace(/^Yesterday/, 'yesterday')}{r!.error ? `: ${r!.error}` : ''}</span>)}
    </div>
  );
}
