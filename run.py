#!/usr/bin/env python
"""Entry point for every bot:  python run.py <bot> [options]

  sale       daily sale report            python run.py sale --help
  vms        Myntra VMS report            python run.py vms --help
  ajio-tat   AJIO dispatch TAT            python run.py ajio-tat --help
  flipkart-tat 6 PM Flipkart dispatch TAT (sheet only)  python run.py flipkart-tat --help
  ajio-spf   10 AM AJIO SPF claims        python run.py ajio-spf --help
  returns    monthly return analysis      python run.py returns --help
  myntra-spf 10 AM Myntra SPF master  python run.py myntra-spf --help
  ajio-ads   AJIO ads / TOT gap, monthly  python run.py ajio-ads --help
  inv-push   OMSGuru inventory push, 3-hourly (failed retries at 10:15 AM and 3 PM IST with --retry-failed)  python run.py inv-push --help
  agent-watch  the agent checks a finished run  python run.py agent-watch --help
  agent-chat   answer a Telegram message      python run.py agent-chat --help
  morning    10 AM sale vs last week    python run.py morning --help
  sla        12 / 3 PM orders due, not RTS   python run.py sla --help
  labels     6 PM ERP labels vs OMSGuru      python run.py labels --help
  order-recon 11:30 AM orders stuck between two steps, by the couriers' scans  python run.py order-recon --help
  stock      10:30 AM SKUs selling, running out python run.py stock --help
  evening    8 PM summary of the day        python run.py evening --help
  weekly     Monday business review         python run.py weekly --help
  deadstock  monthly dead / slow stock      python run.py deadstock --help
  reorder    Monday 11 AM what to make, which size, how many  python run.py reorder --help
  rating-review 9 AM on the 14th rating / review counts of every portal style  python run.py rating-review --help
  myntra-otp 11 / 11:40 AM Myntra pickup / return OTPs python run.py myntra-otp --help
  listings   11:30 AM listing health        python run.py listings --help
  flipkart-price on request Flipkart settlement to Final TP  python run.py flipkart-price --help
  flipkart-calc  Monday 7 AM Flipkart TP / SP calculator workbook  python run.py flipkart-calc --help
  flipkart-listing-file 11 AM Flipkart listing file (price, settlement, stock) to Drive  python run.py flipkart-listing-file --help
  myntra-tat 6:30 PM Myntra courier pickups   python run.py myntra-tat --help
  mis        monthly MIS and plan           python run.py mis --help
  reports    9 AM morning reports batch: every report the workings read (Myntra jobs, Flipkart + AJIO files)  python run.py reports --help
  myntra-reports by hand (and inside reports) Myntra daily reports made on the portal only (+ inventory)  python run.py myntra-reports --help
  business-report sale / return / payment analysis per portal  python run.py business-report --help
  myntra-grouping Myntra colour grouping master + upload templates  python run.py myntra-grouping --help
  ticket-followup 8 PM: ticket master + daily follow-up  python run.py ticket-followup --help
  erp-oms-return  8 PM: a return booked in the ERP accepted in OMSGuru, as Good  python run.py erp-oms-return --help
  return-recon    9 PM: returns delivered per the portal that the warehouse never booked in  python run.py return-recon --help
  claims-due 12 PM: Myntra and Flipkart claims still inside their 7 days  python run.py claims-due --help
  orders-master 1 PM: every order of the financial year on one line, a workbook for each portal  python run.py orders-master --help
  bank-match 7 PM, when a file is new: what the portals say they paid vs the Tally bank file  python run.py bank-match --help
  portal-reports 2nd (+ fresh 15th): last month's order + payment reports into PORTAL REPORTS  python run.py portal-reports --help
  portal-sale 5:30 PM daily, real sale per order date with its returns + cancels  python run.py portal-sale --help
  myntra-zero-td every 2 h 7 AM-7 PM + 10 AM daily, styles live at MRP  python run.py myntra-zero-td --help
  stock-update 10 AM: the last run's ready stock out of OMSGuru, today's in  python run.py stock-update --help
  ajio-reminder 2:30 PM, AJIO orders due today and not processed  python run.py ajio-reminder --help
  sku-map      by hand: OMSGuru listings without a SKU  python run.py sku-map --help
  myntra-listing by hand: Myntra listing sheets, status + upload  python run.py myntra-listing --help
  master-sheet 1 AM daily, MasterData of the SKU master from OMSGuru  python run.py master-sheet --help
  ready-stock-orders 10:01 AM: OMSGuru orders of the ready stock SKUs, with status  python run.py ready-stock-orders --help
  myntra-calc 2 AM daily, Myntra TP / SP calculator per account  python run.py myntra-calc --help
  myntra-ads 11 AM daily, Myntra Ads spend / revenue / ROI per style  python run.py myntra-ads --help
  gst        the 7th 11 AM and the 8th 3:30 PM  last month's GST, TCS and TDS for the accountant  python run.py gst --help
  notices    11 AM daily, every portal's penalties, announcements and rating drops  python run.py notices --help
  myntra-payment 9 AM on the 3rd, last month's Myntra payment per account  python run.py myntra-payment --help
  myntra-expense 9 AM on the 7th, last month's Myntra invoices merged to PDF + the year's expense workbook  python run.py myntra-expense --help
  login-check 8 AM daily, every portal login still works (Telegram only when one needs you)  python run.py login-check --help
"""
import importlib
import sys

BOTS = {"sale": "edots.workings.sale.pipeline", "vms": "edots.workings.vms.pipeline",
        "ajio-tat": "edots.workings.ajio_tat.pipeline", "flipkart-tat": "edots.workings.flipkart_tat.pipeline", "ajio-spf": "edots.workings.ajio_spf.pipeline",
        "returns": "edots.workings.return_analysis.pipeline", "myntra-spf": "edots.workings.myntra_spf.pipeline",
        "ajio-ads": "edots.workings.ajio_ads.pipeline", "inv-push": "edots.workings.inv_push.pipeline",
        "agent-watch": "edots.agents.watch", "agent-chat": "edots.agents.chat", "morning": "edots.workings.morning.pipeline",
        "sla": "edots.workings.sla.pipeline", "labels": "edots.workings.labels.pipeline",
        "order-recon": "edots.workings.order_recon.pipeline",
        "stock": "edots.workings.stock.pipeline", "evening": "edots.workings.evening.pipeline",
        "weekly": "edots.workings.weekly.pipeline", "deadstock": "edots.workings.deadstock.pipeline",
        "reorder": "edots.workings.reorder.pipeline", "gst": "edots.workings.gst_report.pipeline",
        "rating-review": "edots.workings.rating_review.pipeline",
        "listings": "edots.workings.listings.pipeline", "myntra-tat": "edots.workings.myntra_tat.pipeline",
        "mis": "edots.workings.mis.pipeline", "myntra-otp": "edots.workings.myntra_otp.pipeline",
        "myntra-reports": "edots.workings.myntra_reports.pipeline",
        "reports": "edots.workings.reports.pipeline",
        "myntra-zero-td": "edots.workings.myntra_zero_td.pipeline",
        "myntra-ads": "edots.workings.myntra_ads.pipeline",
        "notices": "edots.workings.notices.pipeline",
        "myntra-payment": "edots.workings.myntra_payment.pipeline",
        "myntra-expense": "edots.workings.myntra_expense.pipeline",
        "portal-reports": "edots.workings.portal_monthly.pipeline",
        "portal-sale": "edots.workings.portal_sale.pipeline",
        "business-report": "edots.workings.business_report.pipeline",
        "claims-due": "edots.workings.claims_due.pipeline",
        "orders-master": "edots.workings.orders_master.pipeline",
        "bank-match": "edots.workings.bank_match.pipeline",
        "myntra-grouping": "edots.workings.myntra_grouping.pipeline",
        "ticket-followup": "edots.workings.ticket_followup.pipeline",
        "erp-oms-return": "edots.workings.erp_oms_return.pipeline",
        "return-recon": "edots.workings.return_recon.pipeline",
        "work-schedule": "edots.workings.work_schedule.pipeline",
        "myntra-history": "edots.workings.myntra_history.pipeline",
        "flipkart-price": "edots.workings.flipkart_price.pipeline",
        "flipkart-calc": "edots.workings.flipkart_price.calculator",
        "flipkart-listing-file": "edots.workings.flipkart_price.listing_file",
        "stock-update": "edots.workings.stock_update.pipeline",
        "ajio-reminder": "edots.workings.ajio_tat.reminder",
        "sku-map": "edots.workings.sku_map.pipeline",
        "myntra-listing": "edots.workings.myntra_listing.pipeline",
        "master-sheet": "edots.workings.master_sheet.pipeline",
        "ready-stock-orders": "edots.workings.ready_stock_orders.pipeline",
        "myntra-calc": "edots.workings.myntra_calc.pipeline",
        "login-check": "edots.workings.login_check.pipeline"}


def main(argv: list[str]) -> int:
    if not argv or argv[0] not in BOTS:
        print(__doc__)
        return 0 if argv and argv[0] in ("-h", "--help") else 2
    return importlib.import_module(BOTS[argv[0]]).main(argv[1:])


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
