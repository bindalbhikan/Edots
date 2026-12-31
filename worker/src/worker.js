// Telegram webhook for Bindal (@bindal_exports_bot): a button menu, portal by portal, that starts the
// report workflows of github.com/bindalbhikan/Edots, and eDots, Ecom Manager, for everything typed
// in plain words. The worker also starts the daily reports on time (cron triggers) and keeps the
// dashboard's numbers, the Myntra logins and eDots' memory and approvals (KV "DASH").
//
// Secrets (wrangler secret put): TELEGRAM_BOT_TOKEN, GITHUB_TOKEN, WEBHOOK_SECRET, ALLOWED_CHAT_IDS
// ALLOWED_CHAT_IDS + EXTRA_CHAT_IDS (both secrets: the repo is public) are comma-separated chat ids;
// messages and button taps from any other chat are ignored. ALLOWED_USER_IDS (secret, optional) also limits
// who is obeyed inside those chats; BOT_USERNAME (var) is this bot, so "/cmd@another_bot" is ignored. Each run's report goes to the chat
// that asked for it (workflows with a chat_id input).
//
// Every reply is written for a phone: a bold heading line, a blank line, short lines below,
// and at most two short buttons per row.

import ACTIONS from "../actions.json" with { type: "json" };
import SETTINGS from "../settings.json" with { type: "json" };
import { makeGithub } from "../github.js";
import { effectiveSchedule } from "../control.js";
import { phoneJobs } from "../phone.js";
import { makeAgent } from "../agent.js";   // eDots' worker routes (the same for every seller)
import { makeEdots } from "../edots.js";   // eDots' task board, router settings and logs (D1 edots_*)
import { makeConnectors } from "../connectors.js";   // eDots connectors: sign-ins, encrypted tokens, approved calls
import { deviceOf, hasBearer, sameSecret, sha256Hex } from "../guard.js";
import { olderLogin, partnerKey } from "../logins.js";   // the portal logins: whose, how they are, how they are made new
import { answerLink, newLink } from "../link.js";   // the dashboard's "Numbers only" links

const OWNER = "bindalbhikan";
// The GitHub repo keeps its name until the owner renames it (docs/RENAME-EDOTS.md); a wrong name makes every
// workflow start answer 404.
const REPO = "Edots";
// A day or a month that exists (the shape alone took 2026-13-45); every command's date arguments use these.
const isDate = (s) => {
  const d = new Date(`${s}T00:00:00Z`);
  return /^\d{4}-\d{2}-\d{2}$/.test(s) && !Number.isNaN(d.getTime()) && d.toISOString().slice(0, 10) === s;
};
const isMonth = (s) => /^\d{4}-(0[1-9]|1[0-2])$/.test(s);

const none = (usage) => (args) => (args.length === 0 ? {} : `Use ${usage}`);
// a month, a range of months or a list: 2026-11 | 2026-04:2026-11 | 2026-09,2026-11
const monthList = (s) => s.split(",").every((part) => {
  const [from, to = from, ...rest] = part.split(":");
  return !rest.length && isMonth(from) && isMonth(to) && from <= to;
});
const months = (usage) => (args) => {
  if (args.length === 0) return {};
  if (args.length === 1 && monthList(args[0])) return { months: args[0] };
  return `Use ${usage}`;
};
const oneDate = (key, usage) => (args) => {
  if (args.length === 0) return {};
  if (args.length === 1 && isDate(args[0])) return { [key]: args[0] };
  return `Use ${usage}`;
};

// Each command maps to one workflow. `inputs` turns the command's arguments into workflow_dispatch
// inputs, or returns a string error to show (whether the report comes back to the chat that asked is the
// action's own `chat` flag in actions.json). `minutes` is the usual run time until the workflow has runs to measure.
// `portal` groups it in /status and /help.
const COMMANDS = {
  mastersheet: { workflow: "master-sheet.yml", name: "MasterSheet", icon: "📋", portal: "all", minutes: 5, examples: ["/mastersheet"], inputs: none("/mastersheet") },
  // Myntra
  vms: { workflow: "vms.yml", icon: "📹", name: "Myntra VMS", portal: "myntra", minutes: 2,
         examples: ["/vms", "/vms 2026-10-01 2026-10-07", "/vms erp"],
         inputs: (args) => (args.length === 1 && args[0].toLowerCase() === "erp" ? { erp_only: "1" } : dateRange(args)) },
  vmspic: { workflow: "vms.yml", icon: "🖼", name: "VMS sheet photo", portal: "myntra", picture: true, minutes: 4,
            examples: ["/vmspic", "/vmspic last", "/vmspic 2026-09", "/vmspic erp", "/vmspic erp last"],
            inputs: (args) => {
              // "erp": the ERP VS VMS sheet of that month instead of the VMS month sheet
              const erp = args.length > 0 && args[0].toLowerCase() === "erp";
              const r = monthArg(erp ? args.slice(1) : args);
              return typeof r === "string" || !erp ? r : { ...r, erp_only: "1" };
            } },
  myntraspf: { workflow: "myntra-spf.yml", icon: "🧾", name: "Myntra SPF", portal: "myntra", minutes: 30,
               examples: ["/myntraspf"], inputs: none("/myntraspf") },
  myntraotp: { workflow: "myntra-otp.yml", icon: "🔐", name: "Myntra courier OTP", portal: "myntra", minutes: 1,
               examples: ["/myntraotp"], inputs: none("/myntraotp") },
  myntrareports: { workflow: "myntra-reports.yml", icon: "📊", name: "Myntra daily reports", portal: "myntra", minutes: 8,
                   examples: ["/myntrareports", "/myntrareports 2026-10-23"],
                   inputs: oneDate("date", "/myntrareports or /myntrareports YYYY-MM-DD") },
  myntrazerotd: { workflow: "myntra-zero-td.yml", icon: "🏷", name: "Myntra zero TD", portal: "myntra", minutes: 3, office: true,
                  examples: ["/myntrazerotd"], inputs: none("/myntrazerotd") },
  myntraads: { workflow: "myntra-ads.yml", icon: "📣", name: "Myntra Ads report", portal: "myntra", minutes: 3,
                examples: ["/myntraads"], inputs: none("/myntraads") },
  myntrapay: { workflow: "myntra-payment.yml", icon: "💰", name: "Myntra monthly payment", portal: "myntra", minutes: 2,
               examples: ["/myntrapay"], inputs: none("/myntrapay") },
  myntraexp: { workflow: "myntra-expense.yml", icon: "🧾", name: "Myntra monthly expense", portal: "myntra", minutes: 4,
               examples: ["/myntraexp", "/myntraexp 2026-11", "/myntraexp 2026-04:2026-11"], inputs: months("/myntraexp or /myntraexp YYYY-MM[:YYYY-MM]") },
  myntratat: { workflow: "myntra-tat.yml", icon: "🚚", name: "Myntra courier scorecard", portal: "myntra", minutes: 3,
               examples: ["/myntratat"], inputs: none("/myntratat") },
  // Flipkart
  fkprice: { workflow: "flipkart-price.yml", icon: "💸", name: "Flipkart Final TP update", portal: "flipkart", minutes: 60,
             examples: ["/fkprice dry", "/fkprice"],
             inputs: (args) => {
               if (args.length === 0) return {};
               if (args.length === 1 && args[0].toLowerCase() === "dry") return { dry_run: "1" };
               return "Use /fkprice or /fkprice dry";
             } },
  fklisting: { workflow: "flipkart-listing-file.yml", icon: "📄", name: "Flipkart listing file", portal: "flipkart", minutes: 3,
               examples: ["/fklisting"], inputs: none("/fklisting") },
  mycalc: { workflow: "myntra-calc.yml", icon: "🧮", name: "Myntra calculator", portal: "myntra", minutes: 38,
            examples: ["/mycalc", "/mycalc MAIN"],
            inputs: (args) => args.length === 0 ? {} : args.length === 1 && /^[A-Za-z,]+$/.test(args[0])
              ? { accounts: args[0].toUpperCase() } : "Use /mycalc or /mycalc MAIN,DBCC" },
  fkcalc: { workflow: "flipkart-calc.yml", icon: "🧮", name: "Flipkart calculator", portal: "flipkart", minutes: 8,
            examples: ["/fkcalc"], inputs: none("/fkcalc") },
  fktat: { workflow: "flipkart-tat.yml", icon: "📦", name: "Flipkart TAT", portal: "flipkart", minutes: 6,
           examples: ["/fktat"], inputs: none("/fktat") },
  // the eDots app's Agent mode: courier SMS the SMS sheet's script did not file (returns OTP / POD), worked again
  smscatchup: { workflow: "sms-catchup.yml", icon: "📨", name: "Returns SMS catch-up", portal: "all", minutes: 2,
                examples: ["/smscatchup"], inputs: none("/smscatchup") },
  // AJIO
  ajiotat: { workflow: "ajio-tat.yml", icon: "📦", name: "AJIO TAT", portal: "ajio", minutes: 2,
             examples: ["/ajiotat", "/ajiotat 3"],
             inputs: (args) => {
               if (args.length === 0) return {};
               if (args.length === 1 && /^\d{1,2}$/.test(args[0])) return { days: args[0] };
               return "Days must be a number, e.g. /ajiotat 3";
             } },
  ajiospf: { workflow: "ajio-spf.yml", icon: "🧾", name: "AJIO SPF", portal: "ajio", minutes: 13,
             examples: ["/ajiospf dry", "/ajiospf master", "/ajiospf"],
             inputs: (args) => {
               if (args.length === 0) return {};
               const a = args.length === 1 ? args[0].toLowerCase() : "";
               if (a === "dry") return { dry_run: "1" };
               if (a === "master") return { master_only: "1" };
               return "Use /ajiospf, /ajiospf dry or /ajiospf master";
             } },
  ajioads: { workflow: "ajio-ads.yml", icon: "📣", name: "AJIO Ads / TOT gap", portal: "ajio", minutes: 3,
             examples: ["/ajioads"], inputs: none("/ajioads") },
  // All channels (OMSGuru)
  sale: { workflow: "sale.yml", icon: "📈", name: "Daily Sale", portal: "all", minutes: 1,
          examples: ["/sale", "/sale today", "/sale 2026-10-01 2026-10-07"],
          inputs: (args) => (args.length === 1 && args[0].toLowerCase() === "today" ? { today: "1" } : dateRange(args)) },
  salepic: { workflow: "sale.yml", icon: "🖼", name: "Sale sheet photo", portal: "all", picture: true, minutes: 4,
             examples: ["/salepic", "/salepic last", "/salepic 2026-09"], inputs: monthArg },
  morning: { workflow: "morning.yml", icon: "🌅", name: "Morning brief", portal: "all", minutes: 2,
             examples: ["/morning", "/morning 2026-10-23"], inputs: oneDate("day", "/morning or /morning YYYY-MM-DD") },
  sla: { workflow: "sla.yml", icon: "⏰", name: "SLA warning", portal: "all", minutes: 2,
         examples: ["/sla"], inputs: none("/sla") },
  slareminder: { workflow: "sla-reminder.yml", icon: "⏰", name: "SLA reminder", portal: "all", minutes: 2,
                 examples: ["/slareminder"], inputs: none("/slareminder") },
  // every portal login the workings use (Myntra accounts + Ads, Myntra API tokens, OMSGuru, AJIO, SRM, Flipkart, ERP)
  logins: { workflow: "login-check.yml", icon: "🔐", name: "Login check", portal: "all", minutes: 3,
            examples: ["/logins"], inputs: none("/logins") },
  stock: { workflow: "stock.yml", icon: "📉", name: "Stock-out alert", portal: "all", minutes: 4,
           examples: ["/stock"], inputs: none("/stock") },
  labels: { workflow: "labels.yml", icon: "🏷", name: "Label check", portal: "all", minutes: 3,
            examples: ["/labels"], inputs: none("/labels") },
  notices: { workflow: "notices.yml", icon: "🚨", name: "Penalties and notices", portal: "all", minutes: 10,
             examples: ["/notices"], inputs: none("/notices") },
  // the orders stuck between two steps, by the couriers' own scans (owner, 24-25 Dec 2026)
  orderrecon: { workflow: "order-recon.yml", icon: "🧭", name: "Order reconciliation", portal: "reports", minutes: 15,
                examples: ["/orderrecon dry", "/orderrecon"],
                inputs: (args) => {
                  if (args.length === 0) return {};
                  if (args.length === 1 && args[0].toLowerCase() === "dry") return { dry_run: "1" };
                  return "Use /orderrecon or /orderrecon dry";
                } },
  listings: { workflow: "listings.yml", icon: "🧩", name: "Listing health", portal: "all", minutes: 6,
              examples: ["/listings"], inputs: none("/listings") },
  // OMSGuru Channel > Listings > Failed (channel_listings/failed), warehouse by warehouse
  invretry: { workflow: "inv-retry.yml", icon: "❌", name: "OMSGuru failed listings retry", portal: "all", minutes: 10,
              examples: ["/invretry dry", "/invretry"],
              inputs: (args) => {
                if (args.length === 0) return {};
                if (args.length === 1 && args[0].toLowerCase() === "dry") return { dry_run: "1" };
                return "Use /invretry or /invretry dry";
              } },
  invpush: { workflow: "inv-push.yml", icon: "🔄", name: "Inventory push", portal: "all", minutes: 3,
             examples: ["/invpush dry", "/invpush"],
             inputs: (args) => {
               if (args.length === 0) return {};
               if (args.length === 1 && args[0].toLowerCase() === "dry") return { dry_run: "1" };
               return "Use /invpush or /invpush dry";
             } },
  evening: { workflow: "evening.yml", icon: "🌙", name: "Evening summary", portal: "all", minutes: 3,
             examples: ["/evening"], inputs: none("/evening") },
  // Reports & MIS
  returns: { workflow: "returns.yml", icon: "↩️", name: "Return Analysis", portal: "reports", minutes: 25,
             examples: ["/returns", "/returns 2026-09"],
             inputs: (args) => {
               if (args.length === 0) return {};
               if (args.length === 1 && isMonth(args[0])) return { month: args[0] };
               return "Month must be YYYY-MM, e.g. /returns 2026-09";
             } },
  weekly: { workflow: "weekly.yml", icon: "📅", name: "Weekly review", portal: "reports", minutes: 5,
            examples: ["/weekly"], inputs: none("/weekly") },
  stockupdate: { workflow: "stock-update.yml", icon: "📦", name: "Stock update", portal: "all", minutes: 10,
                 examples: ["/stockupdate dry", "/stockupdate"],
                 inputs: (args) => {
                   if (args.length === 0) return {};
                   if (args.length === 1 && args[0].toLowerCase() === "dry") return { dry_run: "1" };
                   return "Use /stockupdate or /stockupdate dry";
                 } },
  mylisting: { workflow: "myntra-listing.yml", icon: "👗", name: "Myntra listing sheets", portal: "myntra", minutes: 4,
               examples: ["/mylisting", "/mylisting upload 1", "/mylisting upload", "/mylisting upload exim"],
               inputs: (args) => {
                 const [what, which = "", ...more] = args.map((a) => a.toLowerCase());
                 if (!what) return {};
                 if (what === "upload" && !more.length) {
                   if (!which) return { upload: "1" };
                   if (/^[1-9]\d?$/.test(which)) return { upload: "1", limit: which };
                   if (["main", "dbcc", "fmcc", "exim"].includes(which)) return { upload: "1", account: which.toUpperCase() };
                 }
                 return "Use /mylisting (status), /mylisting upload 1 (one sheet as a test), /mylisting upload or /mylisting upload exim";
               } },
  skumap: { workflow: "sku-map.yml", icon: "🔗", name: "SKU mapping", portal: "all", minutes: 8,
            examples: ["/skumap", "/skumap upload 1", "/skumap upload"],
            inputs: (args) => {
              if (args.length === 0) return {};
              if (args[0].toLowerCase() === "upload" && args.length === 1) return { upload: "1" };
              if (args[0].toLowerCase() === "upload" && args.length === 2 && /^[1-9]\d{0,3}$/.test(args[1])) return { upload: "1", limit: args[1] };
              return "Use /skumap (the list), /skumap upload 1 (one listing as a test) or /skumap upload";
            } },
  readystock: { workflow: "ready-stock-orders.yml", icon: "📋", name: "Ready stock orders", portal: "all", minutes: 15,
                examples: ["/readystock", "/readystock 2026-12-01"],
                inputs: (args) => {
                  if (args.length === 0) return {};
                  if (args.length === 1 && isDate(args[0])) return { since: args[0] };
                  return "Use /readystock or /readystock YYYY-MM-DD";
                } },
  erpomsreturn: { workflow: "erp-oms-return.yml", icon: "↩️", name: "ERP to OMSGuru returns", portal: "reports", minutes: 30,
                  examples: ["/erpomsreturn"], inputs: none("/erpomsreturn") },
  returnrecon: { workflow: "return-recon.yml", icon: "🔎", name: "Return reconciliation", portal: "reports", minutes: 20,
                 examples: ["/returnrecon"], inputs: none("/returnrecon") },
  ticketfollowup: { workflow: "ticket-followup.yml", icon: "🎫", name: "Ticket follow-up", portal: "reports", minutes: 5,
                    examples: ["/ticketfollowup"], inputs: none("/ticketfollowup") },
  grouping: { workflow: "myntra-grouping.yml", icon: "🎨", name: "Myntra colour grouping", portal: "myntra", minutes: 20, office: true,
              examples: ["/grouping", "/grouping phone", "/grouping status", "/grouping submit", "/grouping submit phone", "/grouping submit again"], inputs: (args) => {
                const a = args.map((x) => x.toLowerCase());
                if (a.length === 0) return {};
                if (a.length === 1 && a[0] === "status") return { status_only: "1" };
                if (a.length === 1 && a[0] === "phone") return { runner: "cloud" };   // GitHub's runner, myntra.com through the eDots app's Agent mode
                // check, then submit every account's pending groups on the partner portal
                // again: also the rejected / failed / recently approved groups (only a job still waiting holds one back)
                const rest = a.slice(1);
                if (a[0] === "submit" && rest.every((x) => x === "phone" || x === "again") && new Set(rest).size === rest.length)
                  return { submit: rest.includes("again") ? "again" : "1", ...(rest.includes("phone") ? { runner: "cloud" } : {}) };
                return "Use /grouping, /grouping phone, /grouping status or /grouping submit [again] [phone]";
              } },
  myntrahistory: { workflow: "myntra-history.yml", icon: "🗄", name: "Myntra order + return history", portal: "myntra", minutes: 60,
                   examples: ["/myntrahistory", "/myntrahistory 2025-04 2026-09"], inputs: (args) => {
                     if (args.length === 0) return {};
                     return args.length === 2 && args.every(isMonth) && args[0] <= args[1] ? { from: args[0], to: args[1] }
                       : "Use /myntrahistory or /myntrahistory YYYY-MM YYYY-MM";
                   } },
  businessreport: { workflow: "business-report.yml", icon: "📑", name: "Business reporting", portal: "reports", minutes: 17,
                    examples: ["/businessreport", "/businessreport AJIO", "/businessreport AJIO,MYNTRA 2026-01 2026-10"], inputs: (args) => {
                      const usage = "Use /businessreport [MYNTRA,FLIPKART,AJIO] [YYYY-MM [YYYY-MM]]";
                      const months = args.filter(isMonth);
                      const portals = args.filter((a) => /^(MYNTRA|FLIPKART|AJIO)(,(MYNTRA|FLIPKART|AJIO))*$/i.test(a));
                      if (months.length > 2 || portals.length > 1 || months.length + portals.length !== args.length) return usage;
                      if (months.length === 2 && months[0] > months[1]) return usage;
                      return { ...(portals[0] && { portals: portals[0].toUpperCase() }),
                               ...(months[0] && { from: months[0] }), ...(months[1] && { to: months[1] }) };
                    } },
  // Myntra and Flipkart claims still inside their 7 days after the settlement (owner, 24 Dec 2026)
  claimsdue: { workflow: "claims-due.yml", icon: "⏳", name: "Claims to raise in time", portal: "reports", minutes: 20,
               examples: ["/claimsdue dry", "/claimsdue"],
               inputs: (args) => {
                 if (args.length === 0) return {};
                 if (args.length === 1 && args[0].toLowerCase() === "dry") return { dry_run: "1" };
                 return "Use /claimsdue or /claimsdue dry";
               } },
  // every order of a financial year on one line, a workbook for each portal (owner, 24 Dec 2026)
  ordersmaster: { workflow: "orders-master.yml", icon: "📒", name: "Orders master", portal: "reports", minutes: 30,
                  examples: ["/ordersmaster", "/ordersmaster 2025-26", "/ordersmaster all", "/ordersmaster ajio"],
                  inputs: (args) => {
                    const out = {};
                    for (const a of args.map((x) => x.toLowerCase())) {
                      if (a === "dry" && !out.dry_run) out.dry_run = "1";
                      else if (/^(all|20\d\d-\d\d)$/.test(a) && !out.year) out.year = a;
                      else if (/^(myntra|flipkart|ajio)$/.test(a) && !out.portal) out.portal = a.toUpperCase();
                      else return "Use /ordersmaster, with a year (2025-26 or all), a portal (myntra, flipkart, ajio) or dry";
                    }
                    return out;
                  } },
  // what the portals say they paid against the owner's Tally bank file (owner, 24 Dec 2026)
  bankmatch: { workflow: "bank-match.yml", icon: "🏦", name: "Bank match", portal: "reports", minutes: 4,
               examples: ["/bankmatch dry", "/bankmatch"],
               inputs: (args) => {
                 if (args.length === 0) return {};
                 if (args.length === 1 && args[0].toLowerCase() === "dry") return { dry_run: "1" };
                 return "Use /bankmatch or /bankmatch dry";
               } },
  // the morning reports batch (9 AM): every report the workings read (Myntra jobs, Flipkart Orders, AJIO files)
  reports: { workflow: "reports.yml", icon: "🗃", name: "Morning reports batch", portal: "reports", minutes: 45,
             examples: ["/reports", "/reports 2026-12-14", "/reports flipkart"], inputs: (args) => {
               const out = {};
               for (const a of args) {
                 if (isDate(a) && !out.date) out.date = a;
                 else if (["myntra", "flipkart", "ajio"].includes(a.toLowerCase()) && !out.only) out.only = a.toLowerCase();
                 else return "Use /reports, /reports YYYY-MM-DD or /reports myntra|flipkart|ajio";
               }
               return out;
             } },
  portalreports: { workflow: "portal-reports.yml", icon: "🗂", name: "Portal reports", portal: "reports", minutes: 30,
                 examples: ["/portalreports", "/portalreports 2026-10"], inputs: (args) => {
                   if (args.length === 0) return {};
                   return args.length === 1 && isMonth(args[0]) ? { month: args[0] } : "Use /portalreports or /portalreports YYYY-MM";
                 } },
  portalsale: { workflow: "portal-sale.yml", icon: "🧾", name: "Portal sale", portal: "reports", minutes: 30,
                examples: ["/portalsale", "/portalsale 2026-10-01 2026-10-31"], inputs: dateRange },
  mis: { workflow: "mis.yml", icon: "📆", name: "Monthly MIS", portal: "reports", minutes: 6,
         examples: ["/mis", "/mis 2026-10-02"], inputs: oneDate("day", "/mis or /mis YYYY-MM-DD") },
  deadstock: { workflow: "deadstock.yml", icon: "🪦", name: "Dead stock", portal: "reports", minutes: 6,
               examples: ["/deadstock"], inputs: none("/deadstock") },
  reorder: { workflow: "reorder.yml", icon: "🧵", name: "Reorder list", portal: "reports", minutes: 12,
             examples: ["/reorder"], inputs: none("/reorder") },
  gst: { workflow: "gst.yml", icon: "🧮", name: "GST, TCS and TDS", portal: "reports", minutes: 5,
         examples: ["/gst", "/gst 2026-11"], inputs: (args) => {
           if (args.length === 0) return {};
           return args.length === 1 && isMonth(args[0]) ? { month: args[0] } : "Use /gst or /gst YYYY-MM";
         } },
  ratingreview: { workflow: "rating-review.yml", icon: "⭐", name: "Rating review master", portal: "reports", minutes: 30,
                  examples: ["/ratingreview"], inputs: none("/ratingreview") },
};

export { COMMANDS, SCHEDULE };

const PORTALS = [["myntra", "🛍 Myntra"], ["ajio", "🟠 AJIO"], ["flipkart", "🛒 Flipkart"], ["all", "📦 All channels (OMSGuru)"], ["reports", "📊 Reports & MIS"]];

function monthArg(args) {
  if (args.length === 0) return { snapshot: "current" };
  if (args.length === 1 && args[0].toLowerCase() === "last") {
    const ist = new Date(Date.now() + 330 * 60000);   // last month in IST
    const prev = new Date(Date.UTC(ist.getUTCFullYear(), ist.getUTCMonth() - 1, 1));
    return { snapshot: prev.toISOString().slice(0, 7) };
  }
  if (args.length === 1 && isMonth(args[0])) return { snapshot: args[0] };
  return "Month must be YYYY-MM (e.g. 2026-09) or last";
}

// Every automatic run, in IST. The worker is the only scheduler: GitHub's own `schedule:` started
// runs late or not at all (25 Oct 2026: morning, stock-out and listings never ran from it).
// Cloudflare cron is UTC (IST = UTC + 5:30); each `cron` below ("minute hour") must be one of the
// times the [triggers] in wrangler.toml fire at. One trigger lists many hours (the free plan allows
// 5): ":30" past the hours, ":00" past the hours, 4:20 / 4:31 / 4:45 UTC (one trigger), and 6:10 UTC.
const INV_PUSH_HOURS = [0, 3, 6, 9, 12, 15, 18, 21];   // UTC: 6 AM, 9 AM ... 3 AM IST
// Each run's id is the key of its saved state in D1 (paused, moved to another trigger time: control.js
// schedule.set): keep an id when the run's time or inputs change here, and never reuse an old one.
const SCHEDULE = [
  // 9 AM is the one time of day the bots ask the portals for reports (owner, 12 and 14 Dec 2026; Myntra alone at
  // 9:30 AM from 16 Nov until 14 Dec): the reports batch asks Myntra for orders (30 days), returns and return
  // deliveries (the SPF master's windows and older order months), listings and inventory, Flipkart for the portal
  // sale's Orders report and AJIO for its returns, credit note and order reports (saved on Drive). The SPF masters
  // and morning start at 10 AM; they, sale, portal sale, TAT, courier scorecard and grouping only read what it made.
  // return analysis: the 10th, then a second try on the 15th with fresh reports
  { id: "returns-request-10", ist: "7:00 AM on the 10th", cron: "30 1 * * *", day: 10, cmd: "returns", label: "Return analysis report request",
    inputs: { request: "1" } },
  { id: "returns-request-15", ist: "7:00 AM on the 15th", cron: "30 1 * * *", day: 15, cmd: "returns", label: "Return analysis fresh report request",
    inputs: { request: "1", fresh: "1" } },
  // 10 AM: the AJIO SPF master (9 AM until 14 Dec 2026), on the returns and credit note files of the 9 AM reports
  // batch. AJIO tickets and replies on Wed + Sat; the other days the master and the delivery disputes due (day 6:
  // AJIO takes a dispute only within 7 days of the delivery).
  // 10 AM: the Myntra SPF master, on the reports the 9 AM reports batch asked for
  { id: "myntraspf", ist: "10:00 AM daily", cron: "30 4 * * *", cmd: "myntraspf" },
  // the real sale report: the Myntra order job and the Flipkart and AJIO files of the 9 AM reports batch
  { id: "portalsale", ist: "5:30 PM daily", cron: "0 12 * * *", cmd: "portalsale" },
  { id: "ajiospf-wed-sat", ist: "10:00 AM Wed, Sat", cron: "30 4 * * *", weekdays: [3, 6], cmd: "ajiospf" },
  { id: "ajiospf-disputes", ist: "10:00 AM other days", cron: "30 4 * * *", weekdays: [0, 1, 2, 4, 5], cmd: "ajiospf",
    label: "AJIO SPF master + disputes due", inputs: { disputes: "1" } },
  // AJIO ads / TOT gap: the 3rd, and the 5th only if the 3rd did not save the report
  { id: "ajioads-3", ist: "9:00 AM on the 3rd", cron: "30 3 * * *", day: 3, cmd: "ajioads" },
  { id: "myntrapay-3", ist: "9:00 AM on the 3rd", cron: "30 3 * * *", day: 3, cmd: "myntrapay" },
  // Myntra expense: last month's invoices merged to PDF + the year's workbook (owner, 11 Dec 2026)
  { id: "myntraexp-7", ist: "9:00 AM on the 7th", cron: "30 3 * * *", day: 7, cmd: "myntraexp" },
  { id: "ajioads-5-if-missing", ist: "9:00 AM on the 5th", cron: "30 3 * * *", day: 5, cmd: "ajioads", label: "AJIO Ads / TOT gap (if missed)",
    inputs: { if_missing: "1" } },
  // 11 AM: Myntra courier OTPs; 11:40 AM: the OTPs again for
  // couriers that had no trip yet at 11 (sent only when a new code came)
  { id: "myntraotp", ist: "11:00 AM daily", cron: "30 5 * * *", cmd: "myntraotp" },
  // Myntra Ads: spend / revenue / ROI per account, campaign and style (owner, 9 Dec 2026); Myntra's ad revenue
  // for the day before is updated by early morning
  { id: "myntraads", ist: "11:00 AM daily", cron: "30 5 * * *", cmd: "myntraads" },
  // ids "myntrareports" / "myntrareports-retry" (9:30 AM / 12:30 PM until 14 Dec 2026) are retired: never reuse them
  { id: "reports", ist: "9:00 AM daily", cron: "30 3 * * *", cmd: "reports" },
  // 12:30 PM: once more only when today's run did not succeed (owner, 23 Nov 2026: Myntra's FMCC data was a day
  // late and its report server refused): the Myntra jobs already made are reused, only the missing ones are asked
  // for; a Flipkart or AJIO file already saved is not asked for again
  { id: "reports-retry", ist: "12:30 PM daily, if the 9 AM run failed", cron: "0 7 * * *", cmd: "reports",
    label: "Morning reports batch (second try)", ifFailedToday: true },
  { id: "myntraotp-retry", ist: "11:40 AM daily", cron: "10 6 * * *", cmd: "myntraotp", label: "Myntra OTP retry", inputs: { retry: "1" } },
  // Myntra zero TD: styles live at MRP on www.myntra.com, every 2 hours 7 AM - 7 PM, Monday to Saturday
  ...[["7:00 AM", 1], ["9:00 AM", 3], ["11:00 AM", 5], ["1:00 PM", 7], ["3:00 PM", 9], ["5:00 PM", 11],
      ["7:00 PM", 13]].map(([ist, h]) => (
    { id: `myntrazerotd-${h}`, ist: `${ist} Mon-Sat`, cron: `30 ${h} * * *`, weekdays: [1, 2, 3, 4, 5, 6], cmd: "myntrazerotd" })),
  // and one fixed run every day (Sunday too) at 10 AM
  { id: "myntrazerotd-daily", ist: "10:00 AM daily", cron: "30 4 * * *", cmd: "myntrazerotd", label: "Myntra zero TD 10 AM" },
  { id: "returns-10", ist: "9:50 AM on the 10th", cron: "20 4 * * *", day: 10, cmd: "returns" },   // owner, 14 Dec 2026; was 2:00 PM
  // 1 PM (owner, 15 Dec 2026; was 9:50 AM), after the 11 AM fresh portal reports; the business report follows this run
  { id: "returns-15", ist: "1:00 PM on the 15th", cron: "30 7 * * *", day: 15, cmd: "returns", label: "Return analysis second try" },
  { id: "sale", ist: "3:30 PM daily", cron: "0 10 * * *", cmd: "sale" },
  { id: "vms", ist: "5:30 PM daily", cron: "0 12 * * *", cmd: "vms" },
  // owner, 31 Dec 2026: every portal's pending orders 30 minutes before its SLA (the same times as SLOTS in sla/reminder.py)
  { id: "slareminder-1130", ist: "11:30 AM daily", cron: "0 6 * * *", cmd: "slareminder" },    // Myntra 12:00
  { id: "slareminder-1330", ist: "1:30 PM daily", cron: "0 8 * * *", cmd: "slareminder" },     // Myntra FMCC, Nykaa, Amazon Flex, Cocoblu 2:00
  { id: "slareminder-1430", ist: "2:30 PM daily", cron: "0 9 * * *", cmd: "slareminder" },     // AJIO, Myntra EXIM 3:00
  { id: "slareminder-1530", ist: "3:30 PM daily", cron: "0 10 * * *", cmd: "slareminder" },    // Flipkart 4:00
  { id: "slareminder-2330", ist: "11:30 PM daily", cron: "0 18 * * *", cmd: "slareminder" },   // Meesho 11:59
  { id: "ajiotat", ist: "6:00 PM daily", cron: "30 12 * * *", cmd: "ajiotat" },   // 6 PM (owner, 25 Nov 2026; was 5:30 PM)
  // the reports that used GitHub's schedule until 25 Oct 2026
  // after the 9 AM reports batch made the Myntra order report it reads (9:30 AM until 14 Dec 2026)
  { id: "morning", ist: "10:00 AM daily", cron: "30 4 * * *", cmd: "morning" },
  // the OMSGuru morning runs one after another, not all at 10 AM (owner, 13 Dec 2026): the stock update first,
  // ready stock orders a minute later (10:01, owner, 13 Dec 2026), then the failed listings retry (10:15, below) on the
  // new stock and the stock-out alert on it
  { id: "stockupdate", ist: "10:00 AM daily", cron: "30 4 * * *", cmd: "stockupdate" },
  { id: "stock", ist: "10:30 AM daily", cron: "0 5 * * *", cmd: "stock" },
  { id: "readystock", ist: "10:01 AM daily", cron: "31 4 * * *", cmd: "readystock" },   // owner, 8 Dec 2026
  { id: "weekly", ist: "10:15 AM Monday", cron: "45 4 * * *", weekdays: [1], cmd: "weekly" },
  // every portal style's rating / review counts with 30-day sale and stock into AGENT WORK/RATING REVIEW MASTER, ready
  // before 10 AM, on the 14th only (owner, 15 Dec 2026)
  { id: "ratingreview", ist: "9:00 AM on the 14th", cron: "30 3 * * *", day: 14, cmd: "ratingreview" },
  { id: "deadstock", ist: "11:00 AM on the 1st", cron: "30 5 * * *", day: 1, cmd: "deadstock" },
  // what to make, which size, how many (owner, 24 Dec 2026), after the 10 AM stock update
  { id: "reorder", ist: "11:00 AM Monday", cron: "30 5 * * *", weekdays: [1], cmd: "reorder" },
  // last month's GST file for the accountant (owner, 24 Dec 2026: "make it on the 7th, update it on the 8th after 3 PM"): the 7th
  // names the files still to be downloaded, the 8th takes them in, before GSTR-1's 11th
  { id: "gst-7", ist: "11:00 AM on the 7th", cron: "30 5 * * *", day: 7, cmd: "gst" },
  { id: "gst-8", ist: "3:30 PM on the 8th", cron: "0 10 * * *", day: 8, cmd: "gst", label: "GST, TCS and TDS update" },
  { id: "mis", ist: "11:00 AM on the 2nd", cron: "30 5 * * *", day: 2, cmd: "mis" },
  // last month's order + payment reports of every portal into Drive AGENT WORK/PORTAL REPORTS
  // (return reports: the return analysis on the 10th / 15th)
  { id: "portalreports-2", ist: "11:00 AM on the 2nd", cron: "30 5 * * *", day: 2, cmd: "portalreports" },
  // last month's reports again, asked for fresh (not the 2nd's jobs); business reporting follows
  { id: "portalreports-15-fresh", ist: "11:00 AM on the 15th", cron: "30 5 * * *", day: 15, cmd: "portalreports", label: "Portal reports fresh",
    inputs: { fresh: "1" } },
  { id: "fkcalc", ist: "7:00 AM Monday", cron: "30 1 * * *", weekdays: [1], cmd: "fkcalc" },
  // 8 AM: every portal login checked before the day's runs need them (owner, 14 Dec 2026)
  { id: "logins", ist: "8:00 AM daily", cron: "30 2 * * *", cmd: "logins" },
  // Flipkart Final TP updates are manual on request.
  // { ist: "8:00 AM daily", cron: "30 2 * * *", cmd: "fkprice" },
  { id: "fklisting", ist: "11:00 AM daily", cron: "30 5 * * *", cmd: "fklisting" },
  // every portal's penalties, announcements and rating drops (owner, 24 Dec 2026)
  { id: "notices", ist: "11:00 AM daily", cron: "30 5 * * *", cmd: "notices" },
  { id: "listings", ist: "11:30 AM daily", cron: "0 6 * * *", cmd: "listings" },
  // on the 9 AM batch's order reports, before the 12 PM SLA warning (owner, 24 Dec 2026)
  { id: "orderrecon", ist: "11:30 AM daily", cron: "0 6 * * *", cmd: "orderrecon" },
  // the settlements up to today, after the 9 AM batch: a claim has only 7 days (owner, 24 Dec 2026)
  { id: "claimsdue", ist: "12:00 PM daily", cron: "30 6 * * *", cmd: "claimsdue" },
  // on the 9 AM batch and after the claims list; a message only when something could not be read (owner, 24 Dec 2026)
  { id: "ordersmaster", ist: "1:00 PM daily", cron: "30 7 * * *", cmd: "ordersmaster", inputs: { quiet: "1" } },
  { id: "sla-noon", ist: "12:00 PM daily", cron: "30 6 * * *", cmd: "sla" },
  // Myntra colour grouping, every 3 days (office PC: myntra.com refuses GitHub's runners)
  ...[1, 4, 7, 10, 13, 16, 19, 22, 25, 28].map((day) => (
    { id: `grouping-${day}`, ist: `12:00 PM on the ${day}`, cron: "30 6 * * *", day, cmd: "grouping", label: "Myntra colour grouping" })),
  // the upload jobs read again (Myntra approves during the day); says something only when a job changed
  { id: "grouping-status", ist: "8:00 PM daily", cron: "30 14 * * *", cmd: "grouping", label: "Myntra grouping status", inputs: { status_only: "changes", runner: "cloud" } },
  { id: "sla-3pm", ist: "3:00 PM daily", cron: "30 9 * * *", cmd: "sla" },
  { id: "labels", ist: "6:00 PM daily", cron: "30 12 * * *", cmd: "labels" },
  { id: "fktat", ist: "6:00 PM daily", cron: "30 12 * * *", cmd: "fktat" },
  // returns SMS the phone's sheet script missed: worked again every 3 hours, 9 AM to 9 PM
  ...[["9:00 AM", 3], ["12:00 PM", 6], ["3:00 PM", 9], ["6:00 PM", 12], ["9:00 PM", 15]].map(([ist, h]) => (
    { id: `smscatchup-${h}`, ist: `${ist} daily`, cron: `30 ${h} * * *`, cmd: "smscatchup" })),
  { id: "myntratat", ist: "6:30 PM daily", cron: "0 13 * * *", cmd: "myntratat" },
  // the owner saves the Tally bank file some day after the month: a run that finds nothing new ends at once, in silence
  { id: "bankmatch", ist: "7:00 PM daily", cron: "30 13 * * *", cmd: "bankmatch", inputs: { if_new: "1" } },
  { id: "evening", ist: "8:00 PM daily", cron: "30 14 * * *", cmd: "evening" },
  { id: "ticketfollowup", ist: "8:00 PM daily", cron: "30 14 * * *", cmd: "ticketfollowup" },
  { id: "erpomsreturn", ist: "8:00 PM daily", cron: "30 14 * * *", cmd: "erpomsreturn" },
  // after the 8 PM ERP to OMSGuru run, whose sheet says what the warehouse booked in
  { id: "returnrecon", ist: "9:00 PM daily", cron: "30 15 * * *", cmd: "returnrecon" },
  { id: "invretry-10am", ist: "10:15 AM daily", cron: "45 4 * * *", cmd: "invretry" },   // id kept: saved state
  { id: "invretry-3pm", ist: "3:00 PM daily", cron: "30 9 * * *", cmd: "invretry" },
  ...INV_PUSH_HOURS.map((h) => ({ id: `invpush-${h}`, ist: "every 3 hours from 6 AM", cron: `30 ${h} * * *`, cmd: "invpush" })),
  // the one SKU master every working and the agent read (AGENT WORK/MASTER SHEET/MasterSheet.xlsx), rebuilt from
  // OMSGuru's channel listings before the day's first report (19:30 UTC = 1:00 AM IST the next day)
  { id: "mastersheet", ist: "1:00 AM daily", cron: "30 19 * * *", cmd: "mastersheet" },
  { id: "mycalc", ist: "2:00 AM daily", cron: "30 20 * * *", cmd: "mycalc" },
];

// The button menu. Every screen edits the same message. Button data (64 bytes at most):
//   "m:<screen>" open a screen · "r:<command line>" start a run · "c:<command line>" ask first
//   "a:<question>" ask eDots · "st" status · "db" dashboard · "hp" help
const back = (to = "main") => [["⬅️ Back", `m:${to}`]];
const SCREENS = {
  main: {
    title: "🏠 <b>Bindal Exports</b>\n<i>eDots - Ecommerce Manager</i>\n\n⚡ Quick runs, or choose a portal 👇\n<i>or just write to me in plain words</i>",
    rows: [
      // the runs used most, one tap
      [["📈 Sale · yesterday", "r:sale"], ["📈 Sale · today", "r:sale today"]],
      [["📹 VMS · today", "r:vms"], ["📦 AJIO TAT · today", "r:ajiotat"]],
      [["🖼 Sale sheet photo", "r:salepic"], ["🖼 VMS sheet photo", "r:vmspic"]],
      // everything else, portal by portal
      [["🛍 Myntra", "m:myntra"], ["🟠 AJIO", "m:ajio"]],
      [["🛒 Flipkart", "m:flipkart"], ["📦 All channels", "m:all"]],
      [["📊 Reports & MIS", "m:reports"], ["📋 Status", "st"]],
      [["🖥 Dashboard", "db"], ["🤖 Ask eDots / Help", "hp"]],
    ],
  },
  myntra: {
    title: "🛍 <b>Myntra</b>\n<i>MAIN · PPMP · DBCC · FMCC</i>\n\nWhat do you need?",
    rows: [
      [["📹 VMS", "m:vms"], ["🧾 Myntra SPF", "r:myntraspf"]],
      [["🔐 Courier OTP", "r:myntraotp"], ["📊 Daily reports", "r:myntrareports"]],
      [["🚚 Courier scorecard", "r:myntratat"], ["🔑 Login check", "a:mlogin"]],
      [["📈 Orders yesterday", "a:myn_orders"], ["🏷 Zero TD", "r:myntrazerotd"]],
      [["🎨 Colour grouping", "m:grouping"], ["🗄 Order + return history", "c:myntrahistory"]],
      [["🧮 Calculator (TP ↔ SP)", "r:mycalc"], ["📣 Ads report", "r:myntraads"]],
      [["💰 Monthly payment", "r:myntrapay"], ["🧾 Monthly expense", "r:myntraexp"]],
      [["👗 Listing sheets · status", "r:mylisting"], ["⚠️ Upload listing sheets", "c:mylisting upload"]],
      back(),
    ],
  },
  grouping: {
    title: "🎨 <b>Myntra colour grouping</b>\n<i>all about you · Fashfun · Murcia · DressBerry</i>\n\n" +
      "🎨 Check = office PC, or the phone when the PC is off\n📱 Phone = always through the eDots app's Agent mode\n" +
      "🔄 Status = only the portal's jobs again\n⚠️ Submit = check, then upload every account's pending groups on the portal\n\n" +
      "📂 Drive LISTING GROUPING: MYNTRA GROUPING MASTER (account-wise) + MYNTRA GROUPING MASTER BRAND WISE",
    rows: [
      [["🎨 Check now", "r:grouping"], ["📱 Check via phone", "r:grouping phone"]],
      [["🔄 Grouping status", "r:grouping status"], ["⚠️ Submit pending groups", "c:grouping submit"]],
      [["⚠️ Submit again (rejected too)", "c:grouping submit again"], ["📱 Submit via phone", "c:grouping submit phone"]],
      back("myntra"),
    ],
  },
  vms: {
    title: "📹 <b>Myntra VMS</b>\n<i>Packing video check</i>\n\nWhich SLA dates?",
    rows: [
      [["Today", "r:vms"], ["Last 7 days", "r:vms @week"]],
      [["This month", "r:vms @month"]],
      [["🖼 Photo · this month", "r:vmspic"], ["🖼 Photo · last month", "r:vmspic last"]],
      [["🏭 ERP vs VMS", "r:vms erp"], ["🖼 ERP vs VMS photo", "r:vmspic erp"]],
      [["🖼 ERP vs VMS photo · last month", "r:vmspic erp last"]],
      back("myntra"),
    ],
  },
  ajio: {
    title: "🟠 <b>AJIO</b>\n\nWhat do you need?",
    rows: [
      [["📦 TAT + pickups", "m:tat"], ["🧾 SPF claims", "m:spf"]],
      [["📣 Ads / TOT gap", "r:ajioads"], ["📈 Orders yesterday", "a:ajio_orders"]],
      back(),
    ],
  },
  tat: {
    title: "📦 <b>AJIO TAT</b>\n<i>Dispatch TAT + courier pickup</i>\n\nWhich order dates?",
    rows: [
      [["Today", "r:ajiotat"], ["Last 3 days", "r:ajiotat 3"]],
      [["Last 7 days", "r:ajiotat 7"], ["⏰ Pending orders now", "r:slareminder"]],
      back("ajio"),
    ],
  },
  spf: {
    title: "🧾 <b>AJIO SPF</b>\n<i>SPF tickets + follow-ups</i>\n\n🧪 Dry = only lists\n📒 Master = sheet only\n⚠️ LIVE = posts on AJIO",
    rows: [
      [["🧪 Dry run", "r:ajiospf dry"], ["📒 Master only", "r:ajiospf master"]],
      [["⚠️ LIVE", "c:ajiospf"]],
      back("ajio"),
    ],
  },
  flipkart: {
    title: "🛒 <b>Flipkart</b>\n<i>incl. FBF</i>\n\nWhat do you need?",
    rows: [
      [["📈 Orders yesterday", "a:fk_orders"], ["⏰ Due today", "a:fk_due"]],
      [["📦 Flipkart TAT", "r:fktat"], ["💸 Final TP update", "m:fkprice"]],
      [["🧮 Calculator (TP ↔ SP)", "r:fkcalc"], ["📄 Listing file", "r:fklisting"]],
      [["📈 Sale report", "m:sale"], ["↩️ Return analysis", "m:returns"]],
      back(),
    ],
  },
  fkprice: {
    title: "💸 <b>Flipkart Final TP update</b>\n<i>prices toward the owner's Final TP sheet</i>\n\n" +
      "Runs on request.\n🧪 Dry run = plan only, nothing changed\n⚠️ LIVE = changes prices on Flipkart",
    rows: [
      [["🧪 Dry run", "r:fkprice dry"], ["⚠️ LIVE", "c:fkprice"]],
      back("flipkart"),
    ],
  },
  all: {
    title: "📦 <b>All channels</b>\n<i>OMSGuru: every marketplace</i>\n\nWhat do you need?",
    rows: [
      [["📈 Sale", "m:sale"], ["🌅 Morning brief", "r:morning"]],
      [["⏰ SLA warning", "r:sla"], ["📉 Stock-out", "r:stock"]],
      [["🏷 Label check", "r:labels"], ["🧩 Listing health", "r:listings"]],
      [["🔄 Inventory push", "m:inv"], ["❌ Failed listings", "m:invfailed"]],
      [["🌙 Evening summary", "r:evening"], ["🔐 Login check", "r:logins"]],
      [["📨 Returns SMS / POD catch-up", "r:smscatchup"], ["📋 MasterSheet", "r:mastersheet"]],
      [["🚨 Penalties and notices", "r:notices"]],
      back(),
    ],
  },
  sale: {
    title: "📈 <b>Daily Sale</b>\n<i>OMSGuru + FBF + SJIT</i>\n\nWhich days?",
    rows: [
      [["Yesterday", "r:sale"], ["Today", "r:sale today"]],
      [["Last 7 days", "r:sale @week"], ["This month", "r:sale @month"]],
      [["🖼 Photo · this month", "r:salepic"], ["🖼 Photo · last month", "r:salepic last"]],
      back("all"),
    ],
  },
  inv: {
    title: "🔄 <b>Inventory push</b>\n<i>OMSGuru Push Inventory, every channel</i>\n\nRuns by itself every 3 hours.",
    rows: [
      [["🧪 Dry run", "r:invpush dry"], ["⚠️ Push now", "c:invpush"]],
      [["❌ Failed listings", "m:invfailed"]],
      [["📦 Stock update · dry", "r:stockupdate dry"], ["⚠️ Stock update", "c:stockupdate"]],
      [["📋 Ready stock orders", "r:readystock"]],
      [["🔗 SKU mapping · list", "r:skumap"], ["⚠️ Map one (test)", "c:skumap upload 1"]],
      [["⚠️ Map all with YES", "c:skumap upload"]],
      back("all"),
    ],
  },
  invfailed: {
    title: "❌ <b>OMSGuru failed listings</b>\n<i>Channel listings > Failed, warehouse by warehouse</i>\n\n" +
      "Pushes the failed inventory again. Runs by itself at 10 AM and 3 PM.\n🧪 Count = only counts, pushes nothing",
    rows: [
      [["🧪 Count failed", "r:invretry dry"], ["⚠️ Push again now", "c:invretry"]],
      back("all"),
    ],
  },
  reports: {
    title: "📊 <b>Reports & MIS</b>\n\nWhich report?",
    rows: [
      [["📅 Weekly review", "r:weekly"], ["📆 Monthly MIS", "r:mis"]],
      [["↩️ Return analysis", "m:returns"], ["🪦 Dead stock", "r:deadstock"]],
      [["🧵 Reorder list", "r:reorder"], ["🧮 GST, TCS and TDS", "r:gst"]],
      [["📑 Business report", "m:business"], ["🗂 Portal reports", "c:portalreports"]],
      [["🎫 Ticket follow-up", "r:ticketfollowup"], ["↩️ ERP to OMS returns", "r:erpomsreturn"]],
      [["🔎 Returns not received", "r:returnrecon"]],
      [["📣 AJIO Ads gap", "r:ajioads"], ["🧾 Real sale (portal)", "r:portalsale"]],
      [["🗃 Morning reports batch", "c:reports"], ["⭐ Rating review", "r:ratingreview"]],
      [["🧭 Stuck orders", "r:orderrecon"], ["🏦 Bank match", "r:bankmatch"]],
      [["⏳ Claims to raise in time", "r:claimsdue"], ["📒 Orders master", "r:ordersmaster"]],
      back(),
    ],
  },
  business: {
    title: "📑 <b>Business reporting</b>\n<i>Sale / return / payment workbook per portal, from PORTAL REPORTS</i>\n\nRuns by itself after Portal reports and Return analysis. Which portal?",
    rows: [
      [["All portals", "r:businessreport"], ["🛍 Myntra", "r:businessreport MYNTRA"]],
      [["🟠 AJIO", "r:businessreport AJIO"], ["🛒 Flipkart", "r:businessreport FLIPKART"]],
      back("reports"),
    ],
  },
  returns: {
    title: "↩️ <b>Return Analysis</b>\n<i>Myntra x3 + Ajio + Flipkart, Drive + Telegram</i>\n\n" +
      "Last month: sale 1st-last day, returns up to the 14th. Runs by itself on the 10th, 9:50 AM, with a second try on the 15th, 1 PM.",
    rows: [
      [["Last month", "r:returns"]],
      back("reports"),
    ],
  },
};
// "c:" buttons: what the run does, and the screen Cancel goes back to
const CONFIRM = {
  ajiospf: { text: "⚠️ <b>AJIO SPF · LIVE</b>\n\nRaises tickets and posts replies on AJIO.\nStart it?", back: "spf" },
  invpush: { text: "⚠️ <b>Inventory push · now</b>\n\nPushes inventory to every channel on OMSGuru.\nStart it?", back: "inv" },
  grouping: { text: "⚠️ <b>Myntra colour grouping · submit</b>\n\nChecks, then uploads every account's pending groups on the partner portal.\nStart it?", back: "grouping" },
  "grouping submit again": { text: "⚠️ <b>Myntra colour grouping · submit again</b>\n\nChecks, then uploads the pending groups and again the rejected / failed ones on the partner portal.\nStart it?", back: "grouping" },
  fkprice: { text: "⚠️ <b>Flipkart Final TP update · LIVE</b>\n\nChanges prices on Flipkart toward the Final TP sheet.\nStart it?", back: "fkprice" },
  stockupdate: { text: "⚠️ <b>Stock update · LIVE</b>\n\nTakes the last run's stock out of OMSGuru's ready stock rack and adds MASTER-SKU.xlsx. Runs by itself at 10 AM; again the same day it moves only what changed in the list.\nStart it?", back: "inv" },
  "mylisting upload": { text: "⚠️ <b>Myntra listing sheets · LIVE</b>\n\nUploads every waiting sheet that passes the check (Drive, MYNTRA / LISTING UPLOAD, a folder per account) on the partner portal. See the status first.\nStart it?", back: "myntra" },
  "skumap upload 1": { text: "⚠️ <b>SKU mapping · one listing</b>\n\nMaps the first row of SKU MAPPING.xlsx with UPLOAD = YES on OMSGuru, as a test.\nStart it?", back: "inv" },
  "skumap upload": { text: "⚠️ <b>SKU mapping · LIVE</b>\n\nMaps every row of SKU MAPPING.xlsx (Drive, MASTER SHEET) with UPLOAD = YES on OMSGuru. Check the Excel first.\nStart it?", back: "inv" },
  invretry: { text: "⚠️ <b>OMSGuru failed listings · push again</b>\n\nPushes every failed listing's inventory again, in each warehouse.\nStart it?", back: "invfailed" },
  portalreports: { text: "🗂 <b>Portal reports · last month</b>\n\nFetches every portal's order, return and payment reports again and replaces last month's files in PORTAL REPORTS; the Business report follows.\nOther month: /portalreports YYYY-MM\nStart it?", back: "reports" },
  reports: { text: "🗃 <b>Morning reports batch · now</b>\n\nAsks the portals for every report the workings read: Myntra's daily report jobs, Flipkart's Orders report (one of Flipkart's ~20 report requests a day) and AJIO's returns, credit note and order reports, saved on Drive (a file already saved today is not asked for again). Runs by itself at 9 AM.\nOther day: /reports YYYY-MM-DD\nStart it?", back: "reports" },
  myntrahistory: { text: "🗄 <b>Myntra order + return history</b>\n\nA long back-fill (hours). This button takes the workflow's default months; months already saved are skipped.\nOther months: /myntrahistory YYYY-MM YYYY-MM\nStart it?", back: "myntra" },
};
// "a:" buttons: a question for eDots, sent as if typed
const ASK = {
  mlogin: "Check the Myntra portal logins (MAIN, DBCC, FMCC): logged in or out, and when they run out.",
  myn_orders: "How many Myntra orders came yesterday, account-wise, with cancels?",
  ajio_orders: "How many AJIO orders came yesterday, with cancels?",
  fk_orders: "How many Flipkart orders came yesterday, with cancels?",
  fk_due: "Which Flipkart orders are due today or overdue and not ready to ship?",
};

// Always-visible buttons under the chat box; their text arrives as a normal message.
const KEYBOARD_MENU = "📋 Menu";
const KEYBOARD_STATUS = "📊 Status";
const REPLY_KEYBOARD = {
  keyboard: [[{ text: KEYBOARD_MENU }, { text: KEYBOARD_STATUS }]],
  resize_keyboard: true,
  is_persistent: true,
};
// the bot's command list in Telegram (setMyCommands on /start; worker/setup.ps1 sets the same)
const BOT_COMMANDS = [
  ["menu", "Buttons for every portal and report"], ["status", "Last run of each report"],
  ["control", "Shared agent controls, settings and schedule"],
  ["sale", "Daily sale (optional: today, or from to dates)"], ["salepic", "Sale sheet photo (optional: YYYY-MM)"],
  ["vms", "Myntra VMS (optional: dates, or erp)"], ["vmspic", "VMS sheet photo (optional: YYYY-MM)"],
  ["ajiotat", "AJIO TAT (optional: days)"], ["slareminder", "Pending orders, SLA close"], ["ajiospf", "AJIO SPF (optional: dry, master)"],
  ["myntraspf", "Myntra SPF master"], ["returns", "Return analysis (optional: YYYY-MM)"],
  ["invretry", "OMSGuru failed listings: push again (optional: dry)"],
  ["dashboard", "Open the dashboard"], ["help", "All commands, and how to ask eDots"],
].map(([command, description]) => ({ command, description }));

function dateRange(args) {
  if (args.length === 0) return {};
  if (args.length > 2 || !args.every(isDate)) return "Dates must be real days, YYYY-MM-DD (at most two)";
  if (args.length === 2 && args[0] > args[1]) return "The first date must not be after the second";
  return args.length === 2 ? { from: args[0], to: args[1] } : { from: args[0] };
}

// "@week" / "@month" from the buttons become dates, in IST. Sale reports end yesterday,
// the VMS report (by SLA date) ends today.
function expandPeriod(name, args) {
  if (args.length !== 1 || !args[0].startsWith("@")) return args;
  const ist = (d) => new Date(d.getTime() + 330 * 60000).toISOString().slice(0, 10);
  const today = new Date();
  const end = name === "sale" ? new Date(today.getTime() - 86400000) : today;
  const from = args[0] === "@week" ? ist(new Date(end.getTime() - 6 * 86400000)) : `${ist(end).slice(0, 8)}01`;
  return [from, ist(end)];
}

function helpText() {
  const blocks = PORTALS.map(([key, title]) => [
    `<b>${title}</b>`,
    ...Object.values(COMMANDS).filter((c) => c.portal === key)
      .map((c) => `${c.icon} ${c.name}: ${c.examples.map((e) => `<code>${e}</code>`).join(" ")}`),
  ].join("\n"));
  return [
    "❓ <b>Help</b>",
    "",
    `Tap <b>${KEYBOARD_MENU}</b> below, type a command, or write to <b>eDots</b> in plain words, e.g.`,
    "<i>how many orders yesterday? · where is order FN0123456789? · check the Myntra logins</i>",
    "Anything eDots would run, it asks first with Approve / Reject.",
    "",
    ...blocks.flatMap((b) => [b, ""]),
    "🖥 <code>/dashboard</code> open the dashboard · 📋 <code>/status</code> last runs",
  ].join("\n");
}

function allowedChat(env, chatId) {
  const allowed = `${env.ALLOWED_CHAT_IDS || ""},${env.EXTRA_CHAT_IDS || ""}`.split(",").map((s) => s.trim()).filter(Boolean);
  return allowed.includes(String(chatId));
}

export default {
  async fetch(request, env, ctx) {
    const path = new URL(request.url).pathname;
    const agentApi = agent.route(request, env, path);       // its own methods (GET / PUT memory too)
    if (agentApi) return agentApi;
    const connectorsApi = connectors.route(request, env, path);   // before edots: /api/edots/connectors*, GET /oauth/callback
    if (connectorsApi) return connectorsApi;
    const edotsApi = edots.route(request, env, path);       // GET / PUT / DELETE too
    if (edotsApi) return edotsApi;
    if (request.method !== "POST") return new Response("ok");
    if (path.startsWith("/api/push/")) return pushDashboard(request, env, path.slice("/api/push/".length));
    if (path === "/api/myntra-session") return saveMyntraSession(request, env);
    if (path === "/api/myntra-session/read") return readMyntraSession(request, env);
    if (path === "/api/portal-token") return savePortalToken(request, env);
    if (path === "/api/portal-token/read") return readPortalToken(request, env);
    if (path.startsWith("/api/phone/")) return phoneApi(request, env, path.slice("/api/phone/".length));
    if (path === "/api/link") return answerLink(request, env, (chat) => allowedChat(env, chat));
    if (!await sameSecret(request.headers.get("X-Telegram-Bot-Api-Secret-Token"), env.WEBHOOK_SECRET)) {
      return new Response("forbidden", { status: 403 });
    }
    const update = await request.json().catch(() => null);

    // A tap on a button: the menu, or eDots' Approve / Reject
    const cb = update?.callback_query;
    if (cb?.message) {
      if (!agent.obeys(env, cb.message.chat.id, cb.from)) {
        console.log(`ignored button ${cb.data} from chat ${cb.message.chat.id} user ${cb.from?.id}`);
        // answered, so the button stops spinning; nothing else happens
        ctx.waitUntil(telegram(env, "answerCallbackQuery", { callback_query_id: cb.id, text: "Not allowed here." }).catch(() => {}));
        return new Response("ok");
      }
      ctx.waitUntil(handleTap(env, cb));
      return new Response("ok");
    }

    const msg = update?.message;
    let text = msg?.text?.trim();
    if (text === KEYBOARD_MENU) text = "/menu";
    if (text === KEYBOARD_STATUS) text = "/status";
    if (!text) return new Response("ok");
    if (!agent.obeys(env, msg.chat.id, msg.from)) {
      console.log(`ignored ${text.slice(0, 40)} from chat ${msg.chat.id} (${msg.chat.type} ${msg.chat.title || ""}) user ${msg.from?.id}`);
      return new Response("ok");
    }
    // plain words go to eDots (edots.agents.chat); a command runs here.
    // Reply after the 200 so Telegram never retries a slow GitHub call.
    ctx.waitUntil(text.startsWith("/") ? agent.addressed(env, text).then((mine) => mine && handle(env, msg.chat.id, msg.message_id, text))
                                       : agent.ask(env, msg.chat.id, msg.message_id, text));
    return new Response("ok");
  },

  // Cron trigger: start the reports scheduled for this time. With no chat_id input the
  // workflow sends its report to its default TELEGRAM_CHAT_ID, same as a scheduled run.
  async scheduled(event, env, ctx) {
    // Matched on the UTC minute + hour the trigger fired at: one trigger lists several hours
    // ("30 1,3,4,5,8 * * *"), and Cloudflare may hand the cron text back in another form.
    const at = (c) => String(c).trim().split(/\s+/).slice(0, 2).map(Number).join(" ");
    const fired = new Date(event.scheduledTime);
    const now = `${fired.getUTCMinutes()} ${fired.getUTCHours()}`;
    // `day` = IST day of the month, `weekdays` = IST weekdays (0 Sunday .. 6 Saturday): the free
    // plan allows 5 cron triggers, so monthly / weekly runs ride on daily ones
    const ist = new Date(event.scheduledTime + 5.5 * 3600 * 1000);
    const active = await effectiveSchedule(env.AGENT_DB, SCHEDULE);
    const due = active.filter((s) => s.enabled && at(s.cron) === now && (!s.day || s.day === ist.getUTCDate())
      && (!s.weekdays || s.weekdays.includes(ist.getUTCDay())));
    ctx.waitUntil(
      Promise.all(
        due.map(async (s) => {
          const cmd = COMMANDS[s.cmd];
          try {
            if (s.ifFailedToday && !(await failedToday(env, cmd, ist))) {
              console.log(`cron ${s.cmd}: today's run succeeded or is running, second try not needed`);
              return;
            }
            const action = Object.entries(ACTIONS).find(([, a]) => a.workflow === cmd.workflow)?.[0];
            // a start GitHub did not confirm throws (control.js) and is reported below
            await agent.control.execute(env, { source: "system" }, "workflow.run", { action, inputs: s.inputs || {} }, { confirmed: true });
            console.log(`cron ${event.cron} -> ${cmd.workflow} started`);
          } catch (e) {
            console.log(`cron ${s.cmd} failed: ${e.stack || e}`);
            const chat = ownerChat(env);
            if (chat) {
              await sendMessage(env, chat, `❌ <b>${s.label || cmd.name} did not start</b>\n<i>auto run, ${s.ist}</i>\n\n<code>${esc(e.message)}</code>`);
            }
          }
        })
      )
    );
  },
};

// A tap whose work fails is answered and told in the chat, never left spinning or failing unseen.
async function handleTap(env, cb) {
  try {
    return await tap(env, cb);
  } catch (e) {
    console.log(`tap ${cb.data} failed: ${e.stack || e}`);
    await telegram(env, "answerCallbackQuery", { callback_query_id: cb.id, text: "Something went wrong" }).catch(() => {});
    await sendMessage(env, cb.message.chat.id, `❌ <b>Something went wrong</b>\n\n<code>${esc(e.message)}</code>`).catch(() => {});
  }
}

async function tap(env, cb) {
  const chatId = cb.message.chat.id;
  const messageId = cb.message.message_id;
  const data = String(cb.data || "");
  const answer = (text) => telegram(env, "answerCallbackQuery", { callback_query_id: cb.id, ...(text ? { text } : {}) });
  const show = (text, rows) =>
    telegram(env, "editMessageText", { chat_id: chatId, message_id: messageId, text, parse_mode: "HTML",
                                       disable_web_page_preview: true, reply_markup: keyboard(rows) });

  if (agent.isTap(data)) return agent.decide(env, cb, data);        // eDots' Approve / Reject
  if (data.startsWith("m:")) {
    await answer();
    const screen = SCREENS[data.slice(2)] || SCREENS.main;
    return show(screen.title, screen.rows);
  }
  if (data === "st") {
    await answer("Checking…");
    return sendStatus(env, chatId, undefined, messageId);
  }
  if (data === "db") {
    await answer();
    return sendDashboardLink(env, chatId, undefined);
  }
  if (data === "hp") {
    await answer();
    return show(helpText(), [back()[0]]);
  }
  if (data.startsWith("a:")) {
    const question = ASK[data.slice(2)];
    await answer(question ? "Asking eDots…" : undefined);
    return question ? agent.ask(env, chatId, undefined, question) : undefined;
  }
  if (data.startsWith("c:")) {
    await answer();
    const line = data.slice(2);
    const c = CONFIRM[line] || CONFIRM[line.split(" ")[0]] || { text: `Start <code>/${esc(line)}</code>?`, back: "main" };
    return show(c.text, [[["✅ Yes, start", `r:${line}`], ["✖️ Cancel", `m:${c.back}`]]]);
  }
  if (data.startsWith("r:")) {
    await answer("Starting…");
    await show(SCREENS.main.title, SCREENS.main.rows);   // menu stays ready for the next tap
    return handle(env, chatId, undefined, `/${data.slice(2)}`);
  }
  // a button of an older menu, or anything else
  return answer("Send /menu for the current menu.");
}

async function handle(env, chatId, replyTo, text) {
  const [head, ...rawArgs] = text.split(/\s+/);
  const name = head.slice(1).split("@")[0].toLowerCase();
  const reply = (t, markup) => sendMessage(env, chatId, t, replyTo, markup);

  try {
    if (name === "start") {
      await telegram(env, "setMyCommands", { commands: BOT_COMMANDS });
      await reply("👋 <b>Bindal Exports · eDots</b>\n\nUse the buttons below the chat box any time, or write to me in plain words.",
                  REPLY_KEYBOARD);
      return await reply(SCREENS.main.title, keyboard(SCREENS.main.rows));
    }
    if (name === "control") {
      const raw = rawArgs.join(" ");
      if (!raw || raw === "catalog") {
        const catalog = await agent.control.catalog(env, { source: "telegram", chatId });
        return reply("<b>Shared agent controls</b>\n" + Object.entries(catalog.operations).map(([key, value]) =>
          esc(key + ": " + value.about + " (" + value.fields.join(", ") + ")")).join("\n") +
          "\n\n/control preview operation {arguments}\n/control execute operation {arguments}\nOther changes wait for approval. Keys and passwords are entered only in the app.");
      }
      const match = raw.match(/^(?:(preview|execute)\s+)?([a-zA-Z.]+)(?:\s+([\s\S]+))?$/);
      if (!match) return reply("Use /control [preview|execute] operation {arguments}");
      const args = match[3] ? JSON.parse(match[3]) : {};
      const result = await agent.telegramControl(env, chatId, match[2], args, { preview: match[1] === "preview", confirmed: match[1] === "execute" });
      return reply("<pre>" + esc(JSON.stringify(result, null, 2).slice(0, 3500)) + "</pre>");
    }
    if (name === "help") return await reply(helpText());
    if (name === "dashboard") return await sendDashboardLink(env, chatId, replyTo);
    if (name === "menu") return await reply(SCREENS.main.title, keyboard(SCREENS.main.rows));
    if (name === "status") return await sendStatus(env, chatId, replyTo);

    const cmd = COMMANDS[name];
    // not a command: eDots reads it like any message ("/sales yesterday", "/where is FN123")
    if (!cmd) return await agent.ask(env, chatId, replyTo, text);

    const args = expandPeriod(name, rawArgs);
    const inputs = cmd.inputs(args);
    if (typeof inputs === "string") {
      return await reply(`⚠️ <b>${cmd.name}</b>\n\n${esc(inputs)}\n\nExamples:\n${cmd.examples.map((e) => `<code>${e}</code>`).join("\n")}`);
    }

    // Measured before dispatching, so the new run is not counted as "already running".
    const eta = await estimate(env, cmd, inputs);
    // The run's report goes back to the chat that asked for it, when the workflow can.
    const action = Object.entries(ACTIONS).find(([, a]) => a.workflow === cmd.workflow)?.[0];
    try {
      await agent.telegramControl(env, chatId, "workflow.run", { action, inputs }, { confirmed: true });
    } catch (e) {          // control.js throws when GitHub did not confirm the start
      console.log(`dispatch ${cmd.workflow} failed: ${e.message}`);
      return await reply(`❌ <b>${cmd.name} did not start</b>\n\n<code>${esc(e.message)}</code>`);
    }
    console.log(`dispatch ${cmd.workflow} started`);
    const what = describe(name, inputs);
    await reply([
      `⏳ <b>${cmd.name} started</b>`,
      "",
      ...(what ? [`📅 ${esc(what)}`] : []),
      eta,
      "",
      // where the report goes is the action's own chat flag (actions.json, from agent.toml)
      `<i>${ACTIONS[action]?.chat ? "Report will come here." : "Report will come to the main chat."}</i>`,
    ].join("\n"));
  } catch (e) {
    console.log(`handle /${name} failed: ${e.stack || e}`);
    await reply(`❌ <b>Error</b>\n\n<code>${esc(e.message)}</code>`);
  }
}

function describe(name, inputs) {
  const d = (s) => new Date(`${s}T00:00:00Z`).toLocaleDateString("en-IN", { day: "numeric", month: "short", timeZone: "UTC" });
  if (inputs.today) return "Today so far";
  if (inputs.snapshot) return (inputs.erp_only ? "ERP vs VMS · " : "") + (inputs.snapshot === "current" ? "This month" : inputs.snapshot);
  if (inputs.erp_only) return "ERP vs VMS · yesterday and today";
  if (inputs.refresh) return "Only the dashboard's figures";
  if (inputs.dry_run) return "Dry run · nothing posted";
  if (inputs.master_only) return "Master sheet only · nothing posted";
  if (inputs.disputes) return "Master + delivery disputes due · LIVE";
  if (name === "returns") return inputs.month ? `Month ${inputs.month}` : "Last month";
  if (name === "ajiospf") return "LIVE · posts on AJIO";
  if (name === "invpush") return "LIVE · pushes every channel";
  if (name === "invretry") return "LIVE · pushes failed listings again";
  if (name === "mylisting") return inputs.upload ? `LIVE · uploads ${inputs.limit ? `at most ${inputs.limit}` : "every checked sheet"}${inputs.account ? ` of ${inputs.account}` : ""}` : "Only the status · nothing sent to Myntra";
  if (name === "skumap") return inputs.upload ? `LIVE · maps ${inputs.limit ? `at most ${inputs.limit}` : "every row with YES"}` : "Only the list · nothing changed on OMSGuru";
  if (name === "stockupdate") return "LIVE · last stock out, MASTER-SKU.xlsx in";
  if (name === "fkprice") return "LIVE · changes Flipkart prices";
  if (inputs.days) return `Today + ${inputs.days} days back`;
  if (inputs.day) return d(inputs.day);
  if (inputs.date) return d(inputs.date);
  if (inputs.from) return inputs.to && inputs.to !== inputs.from ? `${d(inputs.from)} → ${d(inputs.to)}` : d(inputs.from);
  return "";
}

// How long the run will take: the median of this workflow's recent successful runs
// (command to finish, so GitHub's queue time is included), plus any run already in progress.
async function estimate(env, cmd, inputs) {
  let minutes = cmd.minutes;
  let waiting = "";
  try {
    const res = await github(env, `/repos/${OWNER}/${REPO}/actions/workflows/${cmd.workflow}/runs?per_page=20`);
    if (res.ok) {
      const runs = (await res.json()).workflow_runs || [];
      const done = runs
        .filter((r) => r.status === "completed" && r.conclusion === "success")
        .map((r) => (Date.parse(r.updated_at) - Date.parse(r.created_at)) / 60000)
        .slice(0, 15)
        .sort((a, b) => a - b);
      if (!cmd.picture && done.length >= 3) minutes = done[Math.floor(done.length / 2)];
      const busy = runs.filter((r) => r.status !== "completed");
      if (busy.length) {
        const ranFor = (Date.now() - Date.parse(busy[0].created_at)) / 60000;
        const left = Math.max(1, Math.ceil(minutes - ranFor));
        minutes += left;
        waiting = `\n🚦 Waits ~${left} min for a run in progress`;
      }
    }
  } catch (e) {
    console.log(`estimate ${cmd.workflow} failed: ${e}`);
  }
  const more = inputs.from && inputs.to && inputs.from !== inputs.to ? "+" : "";
  const finish = new Date(Date.now() + minutes * 60000).toLocaleTimeString("en-IN", {
    timeZone: "Asia/Kolkata", hour: "numeric", minute: "2-digit",
  });
  return `⏱ ~${fmt(minutes)}${more} · ready by <b>${finish}</b>${waiting}`;
}

function fmt(minutes) {
  return minutes < 1.5 ? "1 min" : `${Math.round(minutes)} min`;
}

// The last run of every report, portal by portal, as Telegram messages of at most STATUS_PART characters.
// The runs come from one list of the repo's latest runs (a few pages at most), grouped by workflow: a
// call per workflow would pass the 50 subrequests a free worker may make. The times shown are the live
// schedule (paused runs left out). A run GitHub did not answer for is named, never shown as "no runs".
const STATUS_PART = 4000;       // Telegram's limit is 4,096; the HTML tags make the shown text shorter
const RUN_PAGES = 3;
async function statusText(env) {
  const wanted = new Set(Object.values(COMMANDS).filter((c) => !c.picture).map((c) => c.workflow));
  const last = new Map();
  let failed = null, complete = false;
  for (let page = 1; page <= RUN_PAGES && !complete; page++) {
    const res = await github(env, `/repos/${OWNER}/${REPO}/actions/runs?per_page=100&page=${page}`);
    if (!res.ok) { failed = `⚠️ GitHub ${res.status}`; break; }
    const runs = (await res.json()).workflow_runs || [];
    for (const run of runs) {
      const file = String(run.path || "").split("/").pop().split("@")[0];
      if (!last.has(file)) last.set(file, run);           // newest first
    }
    complete = runs.length < 100 || [...wanted].every((w) => last.has(w));
  }
  let times = new Map(), timesFailed = false;
  try {
    for (const s of await effectiveSchedule(env.AGENT_DB, SCHEDULE)) {
      if (!s.enabled || s.inputs) continue;
      times.set(s.cmd, [...new Set([...(times.get(s.cmd) || []), s.ist])]);
    }
  } catch (e) {
    console.log(`status: schedule not read: ${e.stack || e}`);
    timesFailed = true;
  }
  const row = ([key, c]) => {
    const head = `${c.icon} <b>${c.name}</b>`;
    const auto = timesFailed ? ["⚠️ schedule not read"] : (times.get(key) || []).map((t) => `⏰ ${t}`);
    const run = last.get(c.workflow);
    if (!run) return [head, failed || (complete ? "No runs yet" : `No run in the latest ${RUN_PAGES * 100}`), ...auto].join("\n");
    const when = new Date(run.created_at).toLocaleString("en-IN", {
      timeZone: "Asia/Kolkata", day: "numeric", month: "short", hour: "numeric", minute: "2-digit",
    });
    const took = ((run.status === "completed" ? Date.parse(run.updated_at) : Date.now()) - Date.parse(run.created_at)) / 60000;
    const state = run.status !== "completed"
      ? `⏳ Running · ${fmt(took)}`
      : run.conclusion === "success" ? `✅ Done · ${fmt(took)}` : `❌ ${esc(run.conclusion)}`;
    return [head, `${state} · 🕒 ${when}`, ...auto].join("\n");
  };
  const now = new Date().toLocaleTimeString("en-IN", { timeZone: "Asia/Kolkata", hour: "numeric", minute: "2-digit" });
  // blocks never split: a portal title, then its rows; a part ends before the block that would not fit
  const blocks = [`📋 <b>Status</b> · ${now}`];
  for (const [key, title] of PORTALS) {
    const rows = Object.entries(COMMANDS).filter(([, c]) => c.portal === key && !c.picture).map(row);
    rows.forEach((r, i) => blocks.push(i ? r : `<b>${title}</b>\n\n${r}`));
  }
  const parts = [];
  for (const block of blocks) {
    const tail = parts.length ? parts[parts.length - 1] : null;
    if (tail !== null && tail.length + 2 + block.length <= STATUS_PART) parts[parts.length - 1] = tail + "\n\n" + block;
    else parts.push(block);
  }
  return parts;
}

// /status and its Refresh tap: the first part in place of the old message (a tap) or as a reply,
// the rest as new messages; the buttons go under the last part.
async function sendStatus(env, chatId, replyTo, editMessageId) {
  const parts = await statusText(env);
  const buttons = keyboard([[["🔄 Refresh", "st"], ["🏠 Menu", "m:main"]]]);
  for (const [i, text] of parts.entries()) {
    const markup = i === parts.length - 1 ? buttons : undefined;
    if (i === 0 && editMessageId) {
      await telegram(env, "editMessageText", { chat_id: chatId, message_id: editMessageId, text, parse_mode: "HTML",
                                               disable_web_page_preview: true, ...(markup ? { reply_markup: markup } : {}) });
    } else {
      await sendMessage(env, chatId, text, i === 0 ? replyTo : undefined, markup);
    }
  }
}

// The bots' latest numbers for the dashboard, stored in KV under their key.
const DASH_KEYS = new Set(["brief", "day", "stock", "flipkart_tat", "myntra_tat", "listings", "labels", "deadstock", "reorder", "run_reorder", "sale", "sale_today", "vms", "vms_erp", "ajio_tat", "ajio_spf",
                           "returns", "returns_year", "myntra_spf", "ajio_ads", "myntra_ads", "run_sale", "run_vms", "run_ajio_tat", "run_ajio_spf", "run_returns", "run_myntra_spf", "run_ajio_ads", "run_myntra_ads", "myntra_payment", "run_myntra_payment", "myntra_expense", "run_myntra_expense", "recon_myntra", "recon_flipkart", "recon_ajio", "fee_myntra", "fee_flipkart", "fee_ajio",
                           "notices", "run_notices", "gst", "run_gst",
                           "return_recon", "run_return_recon", "order_recon", "run_order_recon", "bank_match", "run_bank_match", "claims_due", "run_claims_due",
                           "orders_master_myntra", "orders_master_flipkart", "orders_master_ajio", "run_orders_master"]);

async function pushDashboard(request, env, key) {
  if (!await hasBearer(request, env.DASHBOARD_TOKEN)) return new Response("forbidden", { status: 403 });
  if (!DASH_KEYS.has(key)) return new Response("unknown key", { status: 404 });
  const body = await request.text();
  if (body.length > 1_000_000) return new Response("too large", { status: 413 });
  try {
    JSON.parse(body);
  } catch {
    return new Response("not JSON", { status: 400 });
  }
  await env.DASH.put(key, body);
  return new Response("stored");
}

// Myntra partner portal login cookies, one per seller account (?account=main, or its name in lower case; the accounts are
// those of src/edots/workings/portals/myntra.py). Saved by a person's sign-in on the dashboard or in the app (logins.js), by
// scripts/myntra/myntra_session.py (both told on Telegram) and by the bot's runs with the cookies the portal renewed (quiet).
// Same DASHBOARD_TOKEN; kept in KV under keys the dashboard never reads.
const ownerChat = (env) => String(env.ALLOWED_CHAT_IDS || "").split(",")[0].trim();
const myntraAccount = (request) => new URL(request.url).searchParams.get("account") || "main";

function authorised(request, env) {
  return hasBearer(request, env.DASHBOARD_TOKEN);
}

// A saved login's body: a JSON object of at most `max` characters, else the Response that refuses it.
async function loginBody(request, max) {
  const body = await request.text();
  if (body.length > max) return new Response("too large", { status: 413 });
  let data;
  try {
    data = JSON.parse(body);
  } catch {
    return new Response("not JSON", { status: 400 });
  }
  if (!data || typeof data !== "object" || Array.isArray(data)) return new Response("not a JSON object", { status: 400 });
  return { body, data };
}

async function saveMyntraSession(request, env) {
  if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
  const account = myntraAccount(request);
  const key = partnerKey(account);
  if (!key) return new Response("unknown account", { status: 404 });
  const read = await loginBody(request, 100_000);
  if (read instanceof Response) return read;
  const { body, data } = read;
  if (!Array.isArray(data.cookies) || !data.cookies.length) return new Response("no cookies", { status: 400 });
  if (data.source === "bot" && olderLogin(await env.DASH.get(key, "json"), data)) return new Response("a newer login is saved");
  await env.DASH.put(key, body);
  const chat = ownerChat(env);
  if (chat && data.source !== "bot") {   // the bot saving renewed cookies after a run stays quiet
    const ends = data.expiresAt ? new Date(data.expiresAt).toLocaleString("en-IN", { timeZone: "Asia/Kolkata",
      day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit" }) : "not given";
    await sendMessage(env, chat, `🔐 <b>Myntra ${account.toUpperCase()} session saved</b>\n<i>new partner portal login</i>\n\n` +
      `Cookies: ${data.cookies.length}\nLogin expires: ${esc(ends)}`);
  }
  return new Response("stored");
}

async function readMyntraSession(request, env) {
  if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
  const key = partnerKey(myntraAccount(request));
  if (!key) return new Response("unknown account", { status: 404 });
  const body = await env.DASH.get(key);
  return body ? new Response(body, { headers: { "Content-Type": "application/json" } }) : new Response("none", { status: 404 });
}

// A portal login token a bot run keeps between runs (Slikk: SMS-code login, token for 15 days; portals/slikk.py).
// DASHBOARD_TOKEN, POST; ?portal= one of PORTAL_TOKENS. Saved quietly: a token is never sent to a chat.
// myntra_ads: the owner's Myntra Ads login cookies ({cookie}), renewed by each run (portals/myntra_ads.py).
const PORTAL_TOKENS = { slikk: "slikk_token", myntra_ads: "myntra_ads_session" };
const portalTokenKey = (request) => PORTAL_TOKENS[new URL(request.url).searchParams.get("portal") || ""];

async function savePortalToken(request, env) {
  if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
  const key = portalTokenKey(request);
  if (!key) return new Response("unknown portal", { status: 404 });
  const read = await loginBody(request, 20_000);
  if (read instanceof Response) return read;
  if (!read.data.accessToken && !read.data.cookie) return new Response("no accessToken / cookie", { status: 400 });
  await env.DASH.put(key, read.body);
  return new Response("stored");
}

async function readPortalToken(request, env) {
  if (!await authorised(request, env)) return new Response("forbidden", { status: 403 });
  const key = portalTokenKey(request);
  if (!key) return new Response("unknown portal", { status: 404 });
  const body = await env.DASH.get(key);
  return body ? new Response(body, { headers: { "Content-Type": "application/json" } }) : new Response("none", { status: 404 });
}

// ------------------------------------------------------------------ the eDots app's Agent mode
// The eDots app (apps/edots_app, Agent mode) as a worker for what only a phone line can do: www.myntra.com
// refuses GitHub's runners, so a bot run hands its lookups to the phone through here. All POST,
// DASHBOARD_TOKEN. One job at a time:
//   job      {id, kind, items}    a bot run queues it (kind "myntra_style": style ids)
//   next     {device, battery}    the phone asks for work; answers the open job, or {}
//   result   ?job=&part=&last=1   the phone's answers, a part at a time (JSON object)
//   collect  ?job=                the bot run reads {done, parts, taken, results}
//   status                        when the phone last asked, from which device
// KV free plan: 1,000 writes a day, so the phone's "seen" is written at most every 10 minutes.
const PHONE_SEEN = "phone_seen";


// An Agent mode phone of the eDots app: its own token, made by the app API (services/app_api, phone_agent
// table, only the SHA-256 kept) when an administrator turned the phone on; revoked there. It opens only the
// phone's own routes (next, result), never queueing or collecting jobs. The row, or null.
async function phoneAgent(request, env) {
  const token = (request.headers.get("Authorization") || "").replace(/^Bearer /, "");
  if (token.length < 40 || !env.AGENT_DB) return null;
  const row = await env.AGENT_DB.prepare("SELECT id,last_seen,device_hash FROM phone_agent WHERE token_hash=? AND revoked=0").bind(await sha256Hex(token)).first();
  if (row && Date.now() - row.last_seen > 10 * 60 * 1000) {
    await env.AGENT_DB.prepare("UPDATE phone_agent SET last_seen=? WHERE id=?").bind(Date.now(), row.id).run();
  }
  return row;
}

// An Agent mode phone of before the device ids says which device it is with its next look for work; an older entry of the
// same device gives the id up (the one in use is the phone), as for the SMS phones (agent.js learnDevice).
async function learnDevice(env, id, row) {
  const device = await deviceOf(id);
  if (!device.hash || device.hash === row.device_hash) return;
  await env.AGENT_DB.batch([
    env.AGENT_DB.prepare("UPDATE phone_agent SET device_hash=NULL,code='' WHERE device_hash=? AND id<>?").bind(device.hash, row.id),
    env.AGENT_DB.prepare("UPDATE phone_agent SET device_hash=?,code=? WHERE id=?").bind(device.hash, device.code, row.id)]);
}

async function phoneApi(request, env, action) {
  const owner = await authorised(request, env), phone = !owner && ["next", "result"].includes(action) ? await phoneAgent(request, env) : null;
  if (!owner && !phone) return new Response("forbidden", { status: 403 });
  const json = (data) => new Response(JSON.stringify(data), { headers: { "Content-Type": "application/json" } });
  if (action === "next") {
    const me = await request.json().catch(() => ({}));
    if (phone) await learnDevice(env, me?.device_id, phone);
    const seen = JSON.parse((await env.DASH.get(PHONE_SEEN)) || "{}");
    if (Date.now() - (seen.at || 0) > 10 * 60 * 1000) {
      await env.DASH.put(PHONE_SEEN, JSON.stringify({ at: Date.now(), device: String(me?.device || "").slice(0,100), battery: me?.battery ?? null, version: String(me?.version || "").slice(0,50) }));
    }
  }
  if (action !== "status") return phoneJobs(request, env, action);
  if (action === "status") return json(JSON.parse((await env.DASH.get(PHONE_SEEN)) || "{}"));
  return new Response("unknown", { status: 404 });
}

// ------------------------------------------------------------------ eDots
// The agent's routes are ../agent.js, the same for every seller. Plain text in an allowed chat goes
// to the agent-chat workflow (edots.agents.chat), which answers in the same chat. The agent can
// only read; anything it wants done it proposes with POST /api/approval, and only an Approve tap
// starts it - one of AGENT_ACTIONS (wrangler.toml, the same list as agent.toml), with only the
// inputs listed there. /api/ai serves its model (Workers AI, free daily allocation), /api/memory
// its memory.
const agent = makeAgent({ prepareInputs: async (env, workflow, inputs) => {
  if (Object.values(COMMANDS).some(c => c.workflow === workflow && c.office) && !inputs.runner)
    return {...inputs, runner: (await officeOnline(env)) ? "office" : "cloud"};
  return inputs;
}, actionDefinitions: ACTIONS, repositoryNames: SETTINGS, repo: `${OWNER}/${REPO}`, token: (env) => env.DASHBOARD_TOKEN, allowedChat, kv: "DASH",
                          userAgent: "bindal-edots-worker",
                          schedule: SCHEDULE.map((s) => ({ ...s, workflow: COMMANDS[s.cmd]?.workflow, name: s.label || COMMANDS[s.cmd]?.name || s.cmd,
                                                           portal: COMMANDS[s.cmd]?.portal || "all" })) });

// eDots (docs/edots/): the app's task board, provider order, model call log, quotas and MCP tokens in D1,
// with the same bearer token as the routes above.
const edots = makeEdots({ token: (env) => env.DASHBOARD_TOKEN, db: "AGENT_DB" });
// eDots connectors (docs/edots/connectors.md); "Check again" starts the login check like a scheduled run.
const connectors = makeConnectors({ token: (env) => env.DASHBOARD_TOKEN, db: "AGENT_DB",
  dispatch: (env, workflow, inputs) => agent.control.execute(env, { source: "system" }, "workflow.run",
    { action: Object.entries(ACTIONS).find(([, a]) => a.workflow === workflow)?.[0], inputs }, { confirmed: true }),
  tell: async (env, login, by) => { const chat = ownerChat(env);
    if (chat) await sendMessage(env, chat, `🔐 <b>${esc(login)} is signed in again</b>\n${by ? `By ${esc(by)}. ` : ""}eDots tries the new login now.`); } });

// /dashboard: the page itself, which asks for the eDots username, and a link that shows the numbers only (link.js).
// Only allowed chats ever reach this.
async function sendDashboardLink(env, chatId, replyTo) {
  const page = env.DASHBOARD_PAGE?.replace(/\/$/, "");
  if (!page) return sendMessage(env, chatId, "🖥 <b>Dashboard</b>\n\nIts address is not set up yet.", replyTo);
  const buttons = [[{ text: "Open dashboard", url: page + "/" }]];
  let text = "🖥 <b>Dashboard</b>\n\nOpen it and sign in with your eDots app username: numbers, workings, approvals, schedule and changes.";
  if (env.SESSION_KEY) {
    buttons.push([{ text: "Numbers only", url: `${page}/login?t=${await newLink(env, chatId)}` }]);
    text += "\n\n<i>The second button shows the numbers only, without signing in. It works once, for 10 minutes.</i>";
  }
  return sendMessage(env, chatId, text, replyTo, { inline_keyboard: buttons });
}

// A second try is due when no run of the working today (IST) succeeded: none ran, or the newest finished
// without success. Not while one is still running. When GitHub does not answer, it is tried.
async function failedToday(env, cmd, ist) {
  const res = await github(env, `/repos/${OWNER}/${REPO}/actions/workflows/${cmd.workflow}/runs?per_page=10&exclude_pull_requests=true`);
  if (!res.ok) return true;
  const day = ist.toISOString().slice(0, 10);
  const today = ((await res.json()).workflow_runs || [])
    .filter((r) => new Date(Date.parse(r.created_at) + 5.5 * 3600 * 1000).toISOString().slice(0, 10) === day);
  if (today.some((r) => r.status !== "completed")) return false;
  return !today.some((r) => r.conclusion === "success");
}

// Is the office PC's self-hosted runner (label bindal-office) online? When GitHub does not say, the
// office is assumed, as before the eDots app's Agent mode.
async function officeOnline(env) {
  try {
    const res = await github(env, `/repos/${OWNER}/${REPO}/actions/runners`);
    if (!res.ok) return true;
    const runners = (await res.json()).runners || [];
    return runners.some((r) => r.status === "online" && (r.labels || []).some((l) => l.name === "bindal-office"));
  } catch {
    return true;
  }
}

function keyboard(rows) {
  return { inline_keyboard: rows.map((row) => row.map(([text, data]) => ({ text, callback_data: data }))) };
}

function esc(s) {
  return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

const github = makeGithub({ userAgent: "bindal-edots-worker" });

async function telegram(env, method, body) {
  const res = await fetch(`https://api.telegram.org/bot${env.TELEGRAM_BOT_TOKEN}/${method}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!res.ok) console.log(`${method} ${res.status}: ${await res.text()}`);
  return res;
}

function sendMessage(env, chatId, text, replyTo, markup) {
  return telegram(env, "sendMessage", {
    chat_id: chatId,
    text,
    parse_mode: "HTML",
    ...(replyTo ? { reply_parameters: { message_id: replyTo, allow_sending_without_reply: true } } : {}),
    disable_web_page_preview: true,
    ...(markup ? { reply_markup: markup } : {}),
  });
}
