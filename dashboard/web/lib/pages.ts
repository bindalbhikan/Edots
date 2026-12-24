// The pages, who may see them, and the words that find them in the box.
import { CalendarClock, ChartColumn, House, ListChecks, Settings as Cog, WandSparkles } from 'lucide-react';
import type { Page } from './commands.ts';
import { can } from './data.ts';
import { inApp } from './phone.ts';
import type { Bot, Session, User } from './types.ts';

export const TOPICS: { id: string; label: string; bots: Bot[]; words: string }[] = [
  { id: 'sale', label: 'Sale', bots: ['sale'], words: 'daily sale units sold gross channels today month' },
  { id: 'orders', label: 'Stuck orders', bots: ['order_recon'], words: 'order reconciliation stuck orders pickup delivery return not paid' },
  { id: 'orders-master', label: 'Orders master', bots: ['orders_master'], words: 'orders master yearly year summary cancelled rto delivered customer return received paid unpaid ticket claim profit loss cost myntra flipkart ajio' },
  { id: 'vms', label: 'VMS', bots: ['vms'], words: 'vms packing videos erp packers awb' },
  { id: 'ajio-tat', label: 'AJIO TAT', bots: ['ajio_tat'], words: 'ajio tat pickup pending couriers late' },
  { id: 'ajio-spf', label: 'AJIO SPF', bots: ['ajio_spf'], words: 'ajio spf tickets open returns claims' },
  { id: 'myntra-spf', label: 'Myntra SPF', bots: ['myntra_spf'], words: 'myntra spf claims eligible open returns accounts' },
  { id: 'returns', label: 'Returns', bots: ['returns'], words: 'returns return rate analysis reasons brands states' },
  { id: 'payments', label: 'Payments', bots: ['claims_due'], words: 'payment reconciliation recon unpaid short paid money stuck claim settlement payout myntra flipkart ajio' },
  { id: 'bank', label: 'Bank match', bots: ['bank_match'], words: 'bank match tally remittance payout utr received settlement' },
  { id: 'gst', label: 'GST', bots: ['gst'], words: 'gst tax tcs tds accountant gstr filing igst cgst sgst taxable month' },
  { id: 'reorder', label: 'Reorder', bots: ['reorder'], words: 'reorder make production pieces sizes stock' },
  { id: 'return-recon', label: 'Not received', bots: ['return_recon'], words: 'returns not received missing warehouse reconciliation grn lost claim' },
  { id: 'ads', label: 'Ads', bots: ['myntra_ads', 'ajio_ads'], words: 'ads myntra ajio spend roi wallet tot gap' },
  { id: 'notices', label: 'Penalties', bots: ['notices'], words: 'penalties fines notices warnings rating tier announcements' },
];
export const NAV = [
  { to: '/', label: 'Today', icon: House, words: 'today home brief', may: (s: Session) => can(s.user, 'app.access') },
  { to: '/numbers', label: 'Numbers', icon: ChartColumn, words: 'numbers dashboard reports', may: (s: Session) => Boolean(s.link) || can(s.user, 'reports.read') || can(s.user, 'analytics.read') },
  { to: '/workings', label: 'Workings', icon: ListChecks, words: 'workings bots runs', may: (s: Session) => can(s.user, 'workflows.read') || can(s.user, 'workflows.run') },
  { to: '/schedule', label: 'Schedule', icon: CalendarClock, words: 'schedule times timing pause', may: (s: Session) => can(s.user, 'schedule.read') },
  { to: '/changes', label: 'Changes', icon: WandSparkles, words: 'changes code fixes', may: (s: Session) => can(s.user, 'agent.tools.read') },
  { to: '/settings', label: 'Settings', icon: Cog, words: 'settings password dark light sign out', may: (s: Session) => can(s.user, 'app.access') },
];
export const SETTINGS: { id: string; label: string; about: string; permission: string; words: string }[] = [
  { id: 'you', label: 'You', about: 'Your look, your password, and signing out.', permission: '', words: 'my account password dark light theme sign out' },
  { id: 'this-phone', label: 'This phone', about: 'What the eDots app on this phone does: its SMS, Agent mode, and the app itself.', permission: '', words: 'sms otp agent mode sim battery update app version' },
  { id: 'alone', label: 'Without asking', about: 'Say once which workings eDots may start by itself in a conversation, and which it has to ask you for.', permission: 'agent.tools.read', words: 'rules auto approval permission' },
  { id: 'model', label: 'Model', about: 'Which model answers you, and which ones step in when it does not.', permission: 'agent.tools.read', words: 'ai cloudflare openrouter gemini claude openai order' },
  { id: 'keys', label: 'Keys', about: 'Keys of the companies that run the models. A key is never shown again after you save it.', permission: 'agent.tools.read', words: 'api key openrouter gemini' },
  { id: 'github', label: 'GitHub keys', about: 'The logins and settings the workings read from GitHub. A secret is never shown again after you save it.', permission: 'agent.manage', words: 'secrets variables password login live dry run practice switch env token' },
  { id: 'memory', label: 'Memory', about: 'What eDots remembers about you and the business. Remove what is no longer true.', permission: 'agent.tools.read', words: 'notes remember forget' },
  { id: 'people', label: 'People', about: 'Who may sign in here and in the app.', permission: 'users.manage', words: 'users accounts add' },
  { id: 'roles', label: 'Roles', about: 'What each role may see and do.', permission: 'roles.manage', words: 'permissions rights' },
  { id: 'phones', label: 'Phones', about: 'Phones with the eDots app. They can pass their SMS on to the SMS sheet, portal codes too, and read a portal that refuses eDots its own connection.', permission: 'phone.manage', words: 'sms otp agent mode' },
  { id: 'connections', label: 'Connections', about: 'The portals eDots signs in to. When a login has ended, sign in again here.', permission: 'connections.read', words: 'logins sessions portals connect reconnect sign in myntra ajio flipkart omsguru' },
  { id: 'activity', label: 'Activity', about: 'Who did what, newest first.', permission: 'users.manage', words: 'audit history log' },
];
export const settingsFor = (me?: User) => SETTINGS.filter((p) => (!p.permission || can(me, p.permission)) && (p.id !== 'this-phone' || inApp()));
export const pagesFor = (session: Session): Page[] => NAV.filter((p) => p.may(session)).flatMap((p) => p.to === '/numbers'
  ? TOPICS.map((t) => ({ to: `/numbers/${t.id}`, label: t.label, words: t.words }))
  : p.to === '/settings' ? [{ to: p.to, label: p.label, words: p.words }, ...settingsFor(session.user).slice(1).map((s) => ({ to: `/settings/${s.id}`, label: s.label, words: `settings ${s.words}` }))]
  : [{ to: p.to, label: p.label, words: p.words }]);
