// What the app API answers (services/app_api, worker/agent.js, worker/control.js, worker/changes.js).
export interface User {
  id: string; name: string; username: string; email: string; status: 'active' | 'pending' | 'disabled';
  roleId: string; roleName: string; revision: number; permissions: string[];
}
export type Session = { user: User; link?: undefined } | { link: true; user?: undefined };

export type RunState = 'running' | 'completed' | 'partial' | 'failed';
export interface Run {
  id: string; controllable: boolean; action: string | null; workflow: string; marketplace: string; status: RunState;
  asked?: string;   // when it was first started: "Run again" moves `started`
  started: string; ended: string | null; minutes: number | null; note: string; url: string;
  why?: { what: string; cause: string; affected: string };
}
export interface Field { description: string; default: string; type: string }
export interface Working {
  id: string; name: string; file: string; marketplace: string; status: RunState | 'none'; updated: string | null;
  action: string | null; auto: boolean; fields: Record<string, Field>;
}
export interface Approval {
  id: string; action: string; inputs: Record<string, string>; summary: string; workflow: string; at: number | null; expires: number;
}
export interface Slot {
  id: string; ist: string; clock: string; cron: string; enabled: boolean; revision: number; cmd: string; name: string;
  workflow: string; portal: string; day?: number; weekdays?: number[]; ifFailedToday?: boolean; label?: string;
}
export interface Workspace {
  at: number; today: number; since: number; partial?: boolean; workflows: Working[]; runs: Run[]; approvals: Approval[];
  reports: { id: string; name: string; updated: string | null; notes: string[] }[];
  connections: Connection[]; schedule: Slot[]; github?: string;
}
/** How the login check found a login: works, runs out soon, signed out, could not be checked, or signs in by itself. */
export type LoginState = 'ok' | 'soon' | 'ended' | 'unsure' | 'info';
/** In the live overview: a portal login, or the Agent mode phone (without a state). */
export interface Connection { id?: string; name: string; available: boolean; detail: string; state?: LoginState; checked?: number; connected?: number }
/** The portal's own sign-in page, the address whose cookies are the login, and how to ask it who signed in (worker/logins.js). */
export interface PortalWindow { open: string; cookies: string; need: string[]; who: { from: string; url: string; headers: Record<string, string>; find: string[] } }
/** `window`: a person signs in in the portal's window. `secrets`: eDots signs in itself, with an ID and password kept under these names. */
export interface Login { id: string; name: string; state: LoginState; detail: string; todo: string; checked: number; connected: number; by: string; window?: PortalWindow; secrets?: string[] }

export interface Action { workflow: string; inputs: string[]; about: string; auto?: boolean; always_ask?: boolean; fields: Record<string, Field> }
export interface Catalog { operations: Record<string, { permission: string; changes: boolean; about: string }>; actions: Record<string, Action>; schedule: Slot[]; times: string[] }
export interface Rule { action: string; about: string; workflow: string; usual: boolean; ask: boolean; fixed: boolean }

export type StepState = 'running' | 'waiting' | 'done' | 'skipped' | 'stopped' | 'failed';
export interface Step { name: string; state: StepState; started: string | null; ended: string | null }
export interface Steps { runId: string; jobs: (Step & { steps: Step[] })[] }

export interface ChatFile { id: string; name: string; mime: string; size: number; caption: string }
export interface Message {
  id: string; question: string; answer: string | null; status: 'queued' | 'running' | 'completed' | 'failed';
  created_at: number; updated_at: number; run?: string | null; files?: ChatFile[];
}

export type ChangeState = 'building' | 'not_done' | 'checking' | 'failed' | 'clash' | 'ready' | 'going_live' | 'live' | 'undoing' | 'undone' | 'dropped';
export interface BriefRun { id: string; title: string; state: 'running' | 'done' | 'stopped' | 'failed'; started: string; ended: string | null; url: string }
export interface Change {
  key: string; state: ChangeState; title: string; request?: string; by?: string; at?: number; note?: string;
  kind: 'asked' | 'fix' | 'undo' | 'other'; updated: number; undoneBy?: number | null; run?: BriefRun | null;
  pull?: {
    number: number; url: string; sha: string; summary: string; files?: number; added?: number; removed?: number; clash?: boolean;
    checks?: { state: 'none' | 'running' | 'failed' | 'passed'; list: { name: string; url: string; state: string }[] };
  };
}
export interface Changes { at: number; items: Change[]; deploys: BriefRun[]; tests: BriefRun | null; lively: boolean }

export interface Settings { model: string; tier: 'smart' | 'fast'; order: string[]; revision: number; providers: string[]; tiers: string[] }
export interface ApiKey {
  id: string; provider: string; label: string; last4: string; position: number; status: 'ok' | 'limit' | 'bad';
  restingUntil: number; lastError: string; lastUsed: number; createdAt: number;
}
export interface Note { id: string; kind: string; text: string; tags: string[]; source: string; uses: number; created: number; updated: number }
export interface Person { id: string; name: string; username: string; email: string; status: User['status']; roleId: string; roleName: string; revision: number }
export interface Role { id: string; name: string; permissions: string[]; revision: number }
/** code: made from the phone's own device id (worker/guard.js), the same on every entry of one phone; '' on an entry of before. */
export interface Phone { id: string; name: string; firstSeen: number; lastSeen: number; sent: number; blocked: boolean; approved: boolean; appVersion: string | null; revision: number; code?: string; model?: string }
export interface PhoneAgent { id: string; device: string; createdAt: number; lastSeen: number | null; revoked: boolean; code?: string }
export interface AuditEvent { id: string; actorId: string | null; action: string; targetId: string; detail: Record<string, unknown>; createdAt: number }

// The numbers the workings push (src/edots/workings/*/dash.py). null = not known: its source failed. Never shown as 0.
export type Pair = [number, number];
export interface Sale { day: string; days: { date: string; gross: Record<string, number | null> }[]; channels: string[]; notes?: string[]; published_at?: string }
export interface SaleToday { at: string; gross: Record<string, number | null>; published_at?: string }
export interface Vms {
  day: string; codes: string[]; days: { date: string; codes: Record<string, Pair> }[];
  // the orders without a video from the day `from` on: the newest of them, and how many there are
  no_vms?: { awb: string; code: string; date: string }[]; no_vms_count?: number; from?: string; label_errors?: number | string; published_at?: string;
}
export interface GithubName {
  name: string; secret: boolean; about: string; also?: string; choices?: { value: string; label: string }[]; usual?: string; used: string[];
  /** null: GitHub did not say. */
  set: boolean | null; changed?: number; value?: string;
}
export interface Github {
  groups: { title: string; names: GithubName[] }[]; unused: string[]; key: { id: string; key: string } | null; refused: ('secrets' | 'variables')[];
  token: { last4: string; saved: number; by: string } | null;
}
export interface Missing { awb: string; code: string; date: string; packed_by: string; skus: string }
export interface VmsErp {
  codes: string[]; from: string; to: string; total: Record<string, Pair>; days?: { date: string; codes: Record<string, Pair> }[];
  missing: Missing[]; missing_count?: number; published_at?: string;
}
export interface Pickup { awb: string; courier: string; ready: string | null; over: boolean }
export interface AjioTat {
  // on_time / late: packed in time or not; ours: of the not correct ones, those we packed late (else the pickup was late)
  // correct: in time by AJIO's 12:00 / 12:30; same_day: picked up on the due day, whatever the hour
  days: { date: string; orders: number; correct: number; not_correct: number; pending: number; on_time?: number; late?: number; ours?: number; same_day?: number; no_time?: number }[];
  couriers: { courier: string; orders: number; done: number; pend: number; due: number; proc: number }[];
  pickup_pending: Pickup[]; lookup_errors?: number | string; published_at?: string;
}
export interface AjioSpf {
  // stand: the returns not received, by where they stand. Open are the first two: delivered by AJIO but not with us, and on their way;
  // settled = AJIO paid the sale and took nothing back, called_off = the return or its pickup was cancelled
  date: string; dry?: boolean; open: number; open_with_ticket: number; returns: number; received: number;
  stand?: Record<'not_here' | 'on_way' | 'settled' | 'called_off', { count: number; value: number; with_ticket: number }>;
  open_by_age: { age: string; count: number; value: number; not_here?: number }[]; pickup?: Record<string, number>;
  raised: { return_order: string; type: string; amount: number; result: string; reason: string }[]; replies: unknown[];
  soon?: { dispute?: number; transit?: number }; errors?: string[]; published_at?: string;
}
export interface Claim { count: number; value: number; valued?: number }
export interface MyntraAccount {
  rows: number; not_worked?: number; final: Record<string, number>; received_by: Record<string, number>; claims: Record<string, Claim>;
  open_age: Record<string, { count: number; value: number }>; months: { month: string; returns: number; open: number; received: number }[];
}
export interface MyntraSpf { day?: string; accounts: Record<string, MyntraAccount>; left_out?: string[]; notes?: string[]; published_at?: string }
export interface Split { name: string; sold: number; returned: number; rate: number }
export interface ReturnDetail {
  sold: number; returned: number; rate: number; reasons?: { name: string; qty: number; share: number }[]; brands?: Split[];
  categories?: Split[]; states?: Split[]; months?: { month: string; sold: number; returned: number; rate: number }[];
}
export interface Returns {
  month?: string; year?: number | string; portals?: { portal: string; sold: number; returned: number; rate: number }[];
  details?: Record<string, ReturnDetail>; sale?: [string, string]; returns?: [string, string]; notes?: string[]; published_at?: string;
}
export interface AjioAds { from: string; to: string; months: { month: string; g4: number; total: number | null; pct: number | null; status?: string }[]; published_at?: string }
export interface AdsRow { SPEND: number; REVENUE?: number | null; ROI?: number | null; UNITS?: number | null }
export interface MyntraAds {
  date: string; accounts: { name: string; yesterday: AdsRow; week: AdsRow; month: AdsRow; fresh?: boolean; wallet?: number | null; pla_credit?: number | null }[];
  styles?: { total?: number; pause?: number; pause_spend?: number; low_roi?: number; boost?: number }; checks?: string[]; published_at?: string;
}
export interface Brief {
  date: string; against: string; rows: { channel: string; sold: number; before: number; cancelled: number }[];
  due: { orders: number; over: number } | null; failed: string[] | null; drops: string[]; take: string; notes: string[]; published_at?: string;
}
export interface Day {
  at: string; sale: { against: string; /** null: not known for one portal alone. */ cancelled: number | null; rows: { channel: string; now: number; before: number }[] };
  due: { channel: string; over: number; today: number }[]; notes: string[]; published_at?: string;
}
export interface Stock {
  date: string; days: number; cover: number; out: number; low: number; lost: number; styles_count: number; published_at?: string;
  styles: { style: string; per_day: number; sizes: { size: string; stock: number }[] }[];
}
export interface MyntraTat { from: string; to: string; orders: number; late: number; ours: number; couriers: { courier: string; orders: number; late: number; ours: number }[]; notes?: string[]; published_at?: string }
// the orders due from `from` to `to`: left on their due day, the courier gave no time, or late by us or by the courier. A payload without `from` is an older one, of all orders since October
export interface FlipkartTat {
  at: string; from?: string; to?: string; orders: number; left?: number; no_time?: number; ours?: number; courier?: number;
  tat_pct: number | null; waiting: number; not_processed: number; failed: number; published_at?: string;
}
/** null: counted over all channels only, so not known for one portal. */
export interface Listings { at: string; listings: number; not_listed: number; over: number | null; capped: number | null; failed: number | null; failed_tab: number | null; unmanaged: number | null; days: number; channels: { channel: string; not_listed: number }[]; published_at?: string }
export interface Labels { at: string; since: string; printed: number; cancelled: number; not_rts: number; no_label: number; published_at?: string }
// step: its place in `steps`; new: null when there was no list before to compare with
export interface OrderRecon {
  at: string; from: string; parcels: number; stuck: number; new: number | null;
  /** late: past the usual time, but the courier scanned it in the last days, so not stuck. Both only for all channels together. */
  late?: number | null; not_judged?: number | null;
  steps: { step: string; n: number; todo: string }[];
  channels: { channel: string; parcels: number; n: number[] }[];
  orders: { step: number; channel: string; order: string; awb: string | null; sku: string; since: string | null; days: number | null; status: string | null; courier?: string | null; scan?: string | null;
    /** Only where this order needs something else than its step says. */
    todo?: string | null; new: boolean }[];
  notes: string[]; published_at?: string;
}
export interface DeadStock { date: string; days: number; dead: number; dead_units: number; slow: number; slow_units: number; published_at?: string }
export interface Gst {
  month: string; missing: string[]; notes: string[]; published_at?: string;
  /** `file`: false = its file was not there, so it has no figures. tcs / tds: what the portal's own files say it kept. */
  portals: { portal: string; sale: number | null; returns: number | null; net: number | null; tax: number | null; tcs: number | null; tds: number | null; complete: boolean; file: boolean }[];
  states: { state: string; net: number | null; igst: number | null; cgst: number | null; sgst: number | null }[];
  others: { name: string; net: number | null; tax: number | null }[];
  transfers: { invoices: number; value: number | null } | null;
}
export interface Reorder {
  date: string; days: number; lead: number; cover: number; pieces: number; skus: number; out: number; styles_count: number; notes: string[]; published_at?: string;
  styles: { style: string; pieces: number; per_day: number; sizes: { size: string; make: number; stock: number }[] }[];
}
export interface MyntraPayment { month: string; accounts: Record<string, { total: number }>; failed: Record<string, string>; published_at?: string }
/** amount: of the `valued` ones; null = none of them is known. */
export interface Owed { count: number; valued: number; amount: number | null }
export interface Recon {
  portal: string; date: string; paid_to: string | null; claim: Owed & { estimated: number };
  // only a portal that takes claims for some days after the settlement: those days, what is past them, what has no known last date
  window?: number | null; late?: Owed; undated?: Owed;
  // paid: the day the portal paid the other orders of that account and delivery day (null: none is paid)
  missing: Owed & { days: { account: string; day: string; count: number; amount: number; paid?: string | null }[] };
  problems: (Owed & { name: string; todo: string })[];
  // null: no order of the month is due yet, or none has a known figure
  months: { month: string; should: number | null; received: number | null; claim: number | null; late?: number | null; missing: number | null; not_due: number; orders: number }[];
  orders: { account: string; order: string; sku: string | null; date: string; problem: string; amount: number; estimated: boolean; last?: string | null }[];
  left_out: number; left_out_months: string; file?: string; published_at?: string;
}
/** The daily list of claims still inside their days. guess: the last date counts from the payout that paid the other orders of its delivery day. */
export interface ClaimsDue {
  date: string; days: number; portals: { portal: string; count: number; amount: number; estimated: number; first: string | null; new: number; paid_to: string | null }[];
  orders: { portal: string; account: string; order: string; sku: string | null; date: string | null; problem: string; amount: number; estimated: boolean; last: string; guess: boolean; new: boolean }[];
  failed: Record<string, string>; notes: string[]; file?: string; published_at?: string;
}
/** One portal's fees on its paid orders. judged false: no calculator has its rate, so only what it kept is shown. */
export interface Fees {
  portal: string; date: string; judged: boolean; from: string | null; to: string | null; orders: number; checked: number; no_rate: number;
  over: { count: number; amount: number };
  months: { month: string; orders: number; checked: number; over: number; commission_pct: number | null; fees_order: number | null }[];
  extras: { name: string; orders: number; amount: number; from: string; to: string }[];
  list: { account: string; order: string; sku: string | null; date: string; why: string; amount: number }[];
  file?: string; published_at?: string;
}
/** One portal in one month of the Tally bank file; null: its payment report is missing or not whole, so nothing was checked. */
export interface BankMonth {
  month: string; portal: string; payouts: number | null; paid: number | null; found: number | null; missing_count: number | null; missing: number | null;
  soon: number | null; received: number; unknown: number | null; state: string;
}
/** The SUMMARY sheet of a portal's yearly orders master: a row per figure, a value per order month. files: every year's workbook. */
export interface OrdersMaster {
  portal: string; date: string; year: string; months: string[]; rows: { section: string; name: string; money: boolean; values: number[]; total: number }[];
  notes: string[]; files: { year: string; file: string }[]; published_at?: string;
}
export interface BankMatch {
  from: string; to: string; months: BankMonth[]; check_count: number;
  check: { date: string; portal: string; account: string; kind: string; ref: string; amount: number; in_bank: boolean; todo: string }[];
  notes: string[]; file?: string; published_at?: string;
}
export interface ReconPortal {
  portal: string; delivered: number; received: number; missing: number; claimed: number; value: number | null; valued: number;
  oms_only: number; check: number; waiting: number; ages: Record<string, number>;
}
/** Returns delivered back to us and never booked in. `failed`: portals not read that day; `listed`: how many (null: not known for one portal), `missing` holds the latest. */
export interface ReturnRecon {
  day: string; portals: ReconPortal[]; failed: string[]; notes: string[]; listed: number | null; published_at?: string;
  missing: { portal: string; order: string; awb: string; sku: string; qty: number; delivered: string | null; value: number | null; ticket: string; why: string }[];
}
export interface BotRun { ok: boolean; started_at: string; minutes: number; error?: string }
/** One portal's month. A portal that was not read for the month is absent: unknown, never 0. */
export interface PenaltyMonth { taken: number; back: number; unexplained: number; through: string; note: string }
export interface Penalty { date: string; portal: string; account: string; kind: string; amount: number; reference: string; text: string }
export interface Notices {
  day: string; published_at?: string; months: { month: string; portals: Record<string, PenaltyMonth> }[];
  penalties: Penalty[]; /** null: the list is cut, and how many are one portal's is not known. */ penalties_count: number | null;
  notices: { portal: string; accounts: string[]; date: string; title: string; text: string; priority: string; expires: string | null; seen: string; new: boolean }[];
  standing: { portal: string; account: string; measure: string; value: string; day: string; before: string | null; before_day: string | null; worse: boolean; tier: boolean }[];
  drops: { account: string; style: string; rating: number; before: number; since: string; ratings: number }[];
  failed: Record<string, string>; notes: string[];
}
export type Bot = 'sale' | 'vms' | 'ajio_tat' | 'ajio_spf' | 'myntra_spf' | 'returns' | 'ajio_ads' | 'myntra_ads' | 'reorder' | 'gst' | 'notices' | 'return_recon' | 'order_recon' | 'bank_match' | 'claims_due' | 'orders_master';
export type Numbers = {
  brief: Brief | null; day: Day | null; stock: Stock | null; myntra_tat: MyntraTat | null; flipkart_tat: FlipkartTat | null;
  listings: Listings | null; labels: Labels | null; deadstock: DeadStock | null; reorder: Reorder | null; gst: Gst | null; myntra_payment: MyntraPayment | null;
  sale: Sale | null; sale_today: SaleToday | null; vms: Vms | null; vms_erp: VmsErp | null; ajio_tat: AjioTat | null;
  ajio_spf: AjioSpf | null; myntra_spf: MyntraSpf | null; returns: Returns | null; returns_year: Returns | null;
  order_recon: OrderRecon | null; ajio_ads: AjioAds | null; myntra_ads: MyntraAds | null; recon_myntra: Recon | null; recon_flipkart: Recon | null; recon_ajio: Recon | null; claims_due: ClaimsDue | null; orders_master_myntra: OrdersMaster | null; orders_master_flipkart: OrdersMaster | null; orders_master_ajio: OrdersMaster | null; fee_myntra: Fees | null; fee_flipkart: Fees | null; fee_ajio: Fees | null; bank_match: BankMatch | null; notices: Notices | null; return_recon: ReturnRecon | null;
} & { [K in `run_${Bot}`]: BotRun | null };
