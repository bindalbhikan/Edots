// When a scheduled working starts: the same day rules as the scheduler (worker/src/worker.js scheduled()), India time.
import { calendar, dayStart } from './format.ts';
import type { Run, Slot, Workspace } from './types.ts';

const DAY = 86_400_000, MINUTE = 60_000;
export const minutesOf = (slot: Slot) => { const [h, m] = slot.clock.split(':').map(Number); return h * 60 + m; };
export function fallsOn(slot: Slot, midnight: number) {
  const { date, weekday } = calendar(midnight);
  return (!slot.day || slot.day === date) && (!slot.weekdays || slot.weekdays.includes(weekday));
}
export function nextStart(slot: Slot, now: number): number | null {
  if (!slot.enabled || !slot.clock) return null;
  for (let midnight = dayStart(now), i = 0; i < 63; i++, midnight += DAY) {
    const at = midnight + minutesOf(slot) * MINUTE;
    if (at > now && fallsOn(slot, midnight)) return at;
  }
  return null;
}
const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
export function daysOf(slot: Slot) {
  if (slot.day) return `On the ${slot.day}${[, 'st', 'nd', 'rd'][slot.day % 100 > 10 && slot.day % 100 < 14 ? 0 : slot.day % 10] || 'th'}`;
  const on = slot.weekdays;
  if (!on || on.length === 7) return slot.ifFailedToday ? 'Only if today\'s first run failed' : 'Every day';
  if (on.length >= 5) return `Every day except ${WEEKDAYS.filter((_, i) => !on.includes(i)).join(' and ')}`;
  return on.map((d) => WEEKDAYS[d]).join(' and ');
}

/** One mark of the day on Today's panel. */
export interface Mark { key: string; at: number; state: 'done' | 'failed' | 'stopped' | 'running' | 'next' | 'missed'; name: string; run?: Run; slot?: Slot }
const LATE = 20 * MINUTE;
/** A slot's own runs, by the time each was first started: one that was run again still belongs to its planned time. */
export function runsOf(ws: Workspace, slot: Slot): { run: Run; asked: number }[] {
  const file = ws.workflows.find((w) => w.file === slot.workflow);
  return ws.runs.filter((r) => (file?.action ? r.action === file.action : r.workflow === file?.name)).map((run) => ({ run, asked: Date.parse(run.asked || run.started) }));
}
/** Today's runs, what is still to come, and what should have started but did not. */
export function marksOfDay(ws: Workspace, now: number): Mark[] {
  const state = { completed: 'done', failed: 'failed', partial: 'stopped', running: 'running' } as const;
  const runs = ws.runs.filter((r) => Date.parse(r.started) >= ws.today);
  const marks: Mark[] = runs.map((run) => ({ key: run.id, at: Date.parse(run.started), state: state[run.status], name: run.workflow, run }));
  const names = new Map(ws.workflows.map((w) => [w.file, w.name]));
  for (const slot of ws.schedule) {
    if (!slot.enabled || !slot.clock || !fallsOn(slot, ws.today)) continue;
    const at = ws.today + minutesOf(slot) * MINUTE, name = slot.label || names.get(slot.workflow) || slot.name;
    if (at > now) marks.push({ key: slot.id, at, state: 'next', name, slot });
    // said only where every run since then is in the list, and never of a second try that runs only after a failure
    else if (at < now - LATE && at > ws.since && !slot.ifFailedToday && ws.github === 'ok') {
      const came = runsOf(ws, slot).some((r) => Math.abs(r.asked - at) < LATE);
      if (!came) marks.push({ key: slot.id, at, state: 'missed', name, slot });
    }
  }
  return marks.sort((a, b) => a.at - b.at);
}
