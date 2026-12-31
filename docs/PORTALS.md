# Portals — the outside systems the bots use

One client per system in `src/edots/workings/portals/`. Logins are GitHub secrets / the local `.env`; nothing
here is a secret. Each section ends with the lessons that cost a run to learn.

## Myntra partner portal — `portals/myntra.py`

* Orders report: a line with status `F` and an `fmpu date` was cancelled after the pickup: nearly all come back to the warehouse,
  with no RTO date in the report (24 Dec 2026).
* Myntra `settlement-pricing/calculate`: `collectionCostAmount` is a share of the Sell Price per style (0 to 2.36 % incl GST;
  `maxCollectionCostAmount` = the cap) and comes off `settlementAmount`; style id 1 always answers 0, so ask with the real style id.
* **Login**: has a reCAPTCHA, never bypassed. A person's own sign-in is reused: **Connect** on the dashboard opens
  the portal in a private window of their browser and the eDots add-on hands the login over
  (`docs/apps/portal-logins.md`), saved in the worker KV (`myntra_session`, `myntra_session_<account>`). By hand:
  the `cookie:` request header of a `partnersapi.myntrainfo.com` request with
  `python scripts/myntra/myntra_session.py [ACCOUNT]` (MAIN also into the secret `MYNTRA_SESSION_JSON`).
  Login cookies `erp.at` (3 h), `erp.rt` (24 h), `session` (30 d) are httpOnly, `SameSite=Lax` without `Secure`, and host-only on
  `partnersapi`: page JavaScript and captures (netcap) cannot read them, only a browser add-on that was given that address
  (`chrome.cookies`). Who is signed in: `GET /api/boot/partners` with the app's headers, `sellerId`.
* **Keeping it alive**: every run that uses a session saves the cookies the portal renewed back
  to the worker (`save_to_worker`); the 7 AM and 3:30 PM runs touch all three accounts. A session
  used twice a day has lasted for days. **Do not log out of the portal** — that ends the bot's
  session too. Logged out = HTTP 401 → Telegram alert.
* **Portal down is not a logout** (11 Dec 2026): HTTP 5xx, the gateway's HTML error page on a 503 / 504, or
  "Internal server error while scheduling report job" (HTTP 200) raise `PortalDown`; a read is asked again after
  20, 60 and 120 s first. No answer at all (time-out, broken connection) counts as down too (24 Dec 2026). Only HTTP 401 / 403, the login page (HTML below 500) or a login message is a logout.
  A report's download too (29 Dec 2026): a 503, or HTTP 200 with something else than the file (2,827 bytes in place of 3.6 MB), is asked for again (`is_report`); it was read as an empty report before.
* **Paged lists** (`last_page`, 12 Dec 2026): SPF tickets, invoices and payment history are read to an empty page,
  or to the total when the answer names it (`status.totalCount`, `totalCount`, `totalElements`); without it, to a short page.
* **A write is never sent twice** (12 Dec 2026): a 504 on `createRnrBulkTickets` usually means the job was made. A call
  that changes something (bulk SPF claim, `createFwTicket` dispute, `updateClaim` reply, grouping `bulk-upload/submit`)
  answered by `PortalDown` raises `PortalUnsure` at once (`http.is_safe`); reads sent as POST (`getInvoice`, grouping
  `find/entries`, `export/report`, report `jobs/schedule`) pass `safe=True` and keep the retries. A lost bulk claim is
  read back from the ticket list (`resolve_raised`), never posted again; disputes and replies are checked on the claim
  (`fwTicketId`, last comment) by the next run.
* **Accounts**: MAIN 19170 (also SJIT), DBCC 32207, FMCC 35426 — separate logins.
* **Reports** (`storeId 2297`, `partnerType PPMP`, one job ≤ 1 month):
  `Seller_Orders_Report` 4, `Seller_Returns_Report` 12, `Return_Delivery_Report` 84. The SJIT reports are asked
  for with `partnerType SJIT` (`REPORT_PARTNER` / `query_for`): `SJIT_Customer_Returns_Report` 70 (by return / RTO
  date; `core_item_id` = the SJIT SPF tool's Fact Core Item ID, blank on its PPMP lines).
  `POST /api/partners/report/jobs/schedule` → poll `GET /api/partners/report/jobs/search` until
  `COMPLETED` → download via `/api/file-manager/getDownloadUrl?url=<successFile>` (redirect to a
  signed link; the blob URL itself is private). A job takes ~5–10 min.
* **Cooldown**: the same report again within 15 minutes is refused with *"Internal server error
  while scheduling…"* (HTTP 200). Different reports can be requested together. After any request
  or refusal, the next request of that report waits ~16 min (`schedule()` waits out one refusal).
* **Polling**: refresh a queued job before applying a shared deadline; a scheduling response can still
  say CREATED after the portal has completed it while another report was being waited for.
* **Reuse**: a job for exactly the same dates (`exact_job`) or covering them (`plan`, SJIT) is
  reused. Statuses like `INTERRUPTED`, `FAILED`, `EXPIRED` are dead — never reused or waited for.
  A job that will not download is asked for again (`collect_or_regenerate`).
* The same refusal also comes **outside** the cooldown (14-16 Nov 2026: a report refused again
  after the 16-minute wait), and a job can be killed (`INTERRUPTED`: "Connection refused",
  "Query killed because the cluster is out of memory"). Asking again later works.
* Backfilled months: the order report carries the return status as of the day it is generated.
* **SPF, SJIT model** (new tool, 25 Nov 2026): `getTickets?modelType=SJIT` (filter `factCoreId`),
  `GET /api/spf/fetchNewClaimSJIT?factCoreId&fetchAccio=true` (the item: `itemStatus` SHIPPED / STORED, inward /
  GRN dates, return-to-vendor `ro*`, a claim already on it), `createRnrBulkTickets` with `modelType SJIT` and a
  `FactCoreId` xlsx (sample `spf-claims/SJIT_RNR_SAMPLE_FILE.xlsx`). Bulk categories: Inward Rejections - Delay in
  Returns, Shortage in RSTN, STN GRN'd at the warehouse but not settled nor returned. Used by `myntra-spf`.
* **Stale data**: the order report is built from a copy of Myntra's data renewed once a day (it runs to
  ~03:30 AM IST), and the copy is renewed only after 7 AM: a job asked for on 6 Nov 2026 at 07:01 held
  5 Nov only up to 03:28, one asked for at 09:36 held all of 5 Nov. `data_stamp` (newest time in any
  date column) tells how fresh a file is; `reports()` (SJIT, TAT) counts a job's days only up to the
  day before it. `ensure` / `exact_job` users (portal sale, monthly, returns) do not check this yet.
* **Pricing** (`portals/myntra_pricing.py`, read only; the Myntra calculator, 8 Dec 2026): recommendations
  (`fetchRecommendationsFilter`, 100 a page: INCENTIVE anchors with `recommendedSettlementAmount` + tolerance, TP
  events with their window and PPMP breakdown; the same TP event can have two records, the latest counts; its
  `currentSettlementAmount` can be days old: use a live quote), the contract (`vendorService/contract/v2`) and the
  rate card terms (`/terms/search/v2/bulk`: commission slabs with GST, fixed fee slabs without GST with
  `incentiveValue`, seller marketing `contributionPercentage` + `brandType`), `settlement-pricing/view` (a style's
  brand / article codes, gender, level) and `calculate/CALCULATE_SETTLEMENT_AMOUNT` (style id 1 = no anchor), the
  logistics rate card PDF (`rate-cards/ratecard/user` + `file-manager/getDownloadUrl`). FMCC's login is refused
  recommendations ("PartnerType or userId is null or invalid"). Now and then a quote has no PPMP breakdown or
  answers 5xx: asked again. A fixed fee slab "start 250" is charged above 250.
* **Invoicer** (Reports > Invoicer, `myntra-expense`, read only, captured 11 Dec 2026): `POST
  /report/invoicing/getInvoice/` (`invoiceFromDate` / `invoiceToDate`, `pageNo` from 1, `pageSize` 100, answer
  `results` + `totalCount`) lists the invoices, credit notes and commercial debit notes Myntra issued the account,
  plus the return pickup invoices (`rvpSellerInvoice`, billed by Flipkart India): those come only with an empty
  `invoiceSubType`, the portal's screen sends a list that leaves them out. `GET
  /report/invoicing/sellerInvoice/getDownloadableLinkForInvoice?invoiceNumber=` gives a signed blob link to the PDF.
  The browser also sends a Basic `Authorization` header on these calls; the saved login works without it.
  `totalAmount` is with GST, except the FM reimbursement credit notes, whose `totalAmount` is the value before GST
  (the PDF's total is used). The return pickup PDFs leave the IGST cell an unfilled template.
  `getBulkInvoiceZipViaEmail` mails a zip instead (not used).
* Buyer site (`www.myntra.com`): fixed rule, bots read it with Scrapy spiders only, no browser. On
  4 Nov 2026 a Patchright page load failed with `ERR_HTTP2_PROTOCOL_ERROR` (bundled Chromium and
  installed Chrome), while the Scrapy zero TD run from the office PC took 94 seconds. GitHub's
  runners get 403, so those runs use the eDots app's Agent mode.
* Buyer-site colour groups (`www.myntra.com/gateway/v2/product/<style>`): the `colours` lists can
  differ between members of the same group (verified 4 Nov 2026). An inactive style can show the
  full group while other members omit it, including a two-style group where one member returns an
  empty `colours` list and the other explicitly lists its partner. The grouping checker uses membership in the main
  group's response; it does not require identical lists on every product page.
  Group members can also return overlapping subsets or share the same external colour partner.
  The checker joins these explicit links before comparing the live group with the intended SKUs;
  it preserves each original response separately for inspection.

* Announcements (`GET /notifications/announcements?start&fetchSize`), the seller tier overview
  (`GET /api/seller-dashboard/seller-tier/overview`) and the quarterly scorecard (`GET /seller-performance/dashboard`) are read by
  `notices` (live since 25 Dec 2026; the scorecard answers without the page's `param`). Style ratings: `sortBy: styleId` is refused, as a
  500 around "failed with status: 400", which is never asked again.
* A payment CSV leaves out a column that no line of the month fills (no `NOD_Comment` in a month without NOD lines).
* Non-order deductions in the payments: SPF and FM reimbursements are money given; a reference that matches a Myntra invoice
  is a charge; `SplitNOD...` carries no reason.

## AJIO Seller Central — `portals/ajio.py`

* Order report: an RTO stays `Shipped` for good (the ERP's GRN shows it is back), and about 5 in 100 sent parcels have no
  `Pickup Timestamp`; `Shipment Date` is filled for orders not sent yet too, so it proves nothing (24 Dec 2026).
* Login: Reliance seller OAuth form, username + password, no OTP (`AJIO_USERNAME/PASSWORD`).
* The seller's own ids are settings (GitHub secrets / .env, never in the repo): `AJIO_POB_IDS` (comma separated, the
  first is the main POB: `x-pob-id`, tickets, the pickup form), `AJIO_STORE_NAMES` (`POB=store name`, comma separated:
  a ticket's `storeName`), `AJIO_SAP_ID` (the listings call), `AJIO_CONTACT_NO` (a ticket's `sellerContactNo`). A
  missing one stops the call that needs it, named.
* Dropship **order report**: `POST /malekith/vision/v1/dropship/order/report/download?from=&to=`,
  **RTV report**: `.../dropship/rtv/report/download`; form `pobIds=<the POB ids, comma separated>`,
  headers `X-Tenant: AJIO`, `x-pob-id`, `businessModel: B2C`. Max **31 days** per download.
  Direct downloads — nothing to reuse or wait for.
* RTV `Return Type` also uses `SELF_SHIP_WITHOUT_SHIPPING_CHARGE` for customer returns (seen in
  Oct-Nov 2026). Treat it like `SELF_SHIP`, with positive Return QTY and the order month's return window.
  A return called off keeps its row in the RTV report with Return QTY 0, no Return Status and no challan; the newest file decides (`ajio.without_called_off`). A 0
  with a status did come back.
* Listings (`listings`, the MasterSheet): `GET /malekith/api/inventory/AJIO?sellerId&page&size&sapId&pobId&businessModel=B2C&productType=STYLE&status=ACTIVE`,
  **100 a page at most** (more: HTTP 500 after ~15 s), `result.totalElements` / `last`; per size: jioCode, ean, sellerSKU,
  sellerStyleCode, tradeDiscount, product.size / color / mrp / style.brand / style.hsn. No stock in it (pobATP `{}`). The dashboard's
  `POST /malekith/vision/v1/dashboard/dropship/inventory/pob/{pob}/report?dohBucket=allInventory` gave currentStock null on every
  row and stops at 10,000. `.../updateInventory` beside it **changes the stock**: never called.
* Inventory Excel per brand (`inventory_exports`, the MasterSheet; Inventory > Download): `POST /malekith/schmidt/v1/batch/create-n-initiate`
  (batchType `SID`, brandId + brand), status in `GET /malekith/schmidt/v1/batch?batchType=SID`, file `GET /malekith/lockjaw/v1/resources/{resourceId}`.
  Seconds, at times 13 minutes; a second one for the same brand within 30 minutes: HTTP 422. It has both stores' stock.
* SPF tickets (list, detail, comment, create) — used by the AJIO SPF bot.
* Announcements (`notices`, 25 Dec 2026): `GET /malekith/mantis/newsfeed/v1/story?page&size&user&category=<comma list>`, pages from 0; the
  categories are `defaultMargins[].category` of `GET /malekith/nickfury/v1/sellers/profiles` (`result.sellers[]`), `user` is `B2B_AND_B2C`, `B2B` or `B2C` by its `vendorBusinessDetails[0].businessModel`. Full text: `.../message/{id}`.
  `story/update` and POST / DELETE on `story` change them: never called.
* Seller score ("My Score", Dashboard > Performance): only for JIT sellers. The portal takes that page out of a dropship seller's menu, and its
  call (`GET /malekith/vision/v1/dashboard/sellerRating/{pob}/count?phase=1`) answers HTTP 400 for our stores (25 Dec 2026): not used.
* **A write is never sent twice** (12 Dec 2026): a ticket, comment or attachment POST / PUT is tried again only when
  it never reached AJIO (connect error / connect timeout, `http.resend_on`). After a 5xx or a read timeout AJIO may
  have made it, so `AjioUnsure` is raised and the portal is read instead: `create_spf` looks for a ticket of that
  return item (`return_tickets`, `claims_item`), `create_ticket` for one of that order in today's list, `comment`
  for the comment on the ticket; found counts as done, else the result is "unsure" and the next run checks first.
  Report downloads sent as POST are reads (`safe=True`) and keep their retries.

## Flipkart Seller Hub — `portals/flipkart.py`

* Orders report: `delivery_tracking_id` is the AWB behind a `DTr:` prefix, `order_item_id` has `OI:`; `dispatched_date` is the pickup and
  is empty for an order cancelled before it (24 Dec 2026). It is the number to track: when Ekart hands the parcel to another courier (55 of 836 on
  their way, 25 Dec 2026) it is that courier's, while OMSGuru keeps Ekart's `FMPP..`, whose page ends at "Pickup From Seller".
* `order_item_id` is the same in the Orders and the Returns report: the exact join. The order's status can stay DELIVERED or READY_TO_SHIP while its return is
  `init`, and the pieces of one parcel can come back on numbers of their own (25 Dec 2026).
* API discovery, 7 Nov 2026: [Seller Hub reverse-engineering notes](knowledge/flipkart-seller.md),
  [GraphQL operation inventory](knowledge/flipkart-graphql.md), and
  [official OAuth API reference](knowledge/flipkart-seller-api.md). Official report endpoints use
  a separate paid partner entitlement; their documented retention is not a verified Seller Hub limit.

* Login: JSON POST `/login` (`FLIPKART_EMAIL/PASSWORD`); CSRF from `/getFeaturesForSeller`. The login
  answers HTTP 500 now and then and works seconds later (15 Dec 2026): tried again up to 5 times over 200 s; any other
  refusal is asked once.
* Report centre, 4 Nov 2026: the same report and dates are refused while the link is active (HTTP 500 around a 400, "has already been requested"). The Oct-26 Orders file had no 31 Oct and fewer lines on some days (27 Oct: 377) than a 10-day range asked the same day (31 Oct: 300; 27 Oct: 414). Cause not known.
* FBF units: `/napi/metrics/search` filtered on Flipkart's own warehouses (sale bot). A day not published yet answers HTTP
  200 with no rows, not an error: ask once without the `location_id` filter; no rows there either = not published, not 0.
* Report centre (`/napi/metrics/bizReport/`): at most 20 new report requests a day; over it `submitReport` answers HTTP 500 around a 429 ("daily quota of 20 reports"). Downloading finished requests does not count.
* **Report centre**: `POST /napi/metrics/bizReport/submitReport?reportName=<name>` with
  `{"from_date","to_date","file_format":"EXCEL","type":"ONETIME","filters":[{"values":[from,to],
  "operator":"RANGE","name":"date"}]}` → poll `report/getReportsV2` (paged, 50 per page) until
  `FILE_STORED` → `GET downloadReport/<request_id>_<created_at>.xlsx?token=<id>&sellerId=<sid>`.
  Return analysis uses Tax Reports → **`Sales Report`** and Fulfilment Reports → **`Returns`**
  (the Fulfilment "Orders" report is a different one).
* **Returns retention: about four months.** Returns reports for older months are empty (~10 KB)
  or start mid-month — also when requested by hand. Such a month is left out (never shown as
  0 % returns). The Sales Report carries Return events but cannot split RTO from customer returns
  and has no reasons, so it is not used for returns.
* **Returns report columns the return reconciliation reads** (sheet `Returns`): `return_status` (`completed` = delivered back),
  `return_completion_date` (dd/mm/yyyy), `return_completion_type` (`lost`), `reverse_logistics_tracking_id` (`RTr:` before the
  AWB), `fulfilment_type` (`FBF` goes to Flipkart's warehouse), `return_type` (`courier_return` = RTO). An order (`OD...`) and
  its items (`OI:...`) share the first 16 digits.
* The local `.env` `FLIPKART_PASSWORD` was stale on 2026-10-18 (GitHub's secret works).
* **Listings and prices** (`flipkart-price`, tested live 14 Nov 2026; `fk-csrf-token` header):
  * `POST /napi/listing/listingsDataForStates` `{"search_text":"","search_filters":{"internal_state":"ACTIVE"},
    "column":{"pagination":{"batch_no":n,"batch_size":100}}}` → `count`, `listing_data_response[]` (sku_id,
    listing_id, product_id = FSN, vertical, service_profile, mrp, `ssp` selling price, `esp` bank settlement).
    500 a page → HTTP 500. **Do not sort**: with `sort` (demand_weight) pages repeat and skip rows (6,388 rows,
    5,389 listings); sku_id / listing_id sorts → HTTP 500. Unsorted pages still drop a few now and then
    (6,384 of 6,388): read again and merge by listing_id.
  * Calculator: `POST /napi/graphql` `settlements_calculator_web_getAverageSettlementPrice`, `listings` up to
    50 per call: forward `{listing_id, selling_price}` or reverse `{listing_id, type:"reverse", settlement_value}`,
    `darwin_tier` from `GET /napi/darwin/finalTier`, `new_reverse_api: true`. Answer by listing id: selling_price,
    settlement_value, settlement_status (`SETTLEMENT_VALUE_ACHIEVED`, or `DELTA_IN_SETTLEMENT_VALUE` with price 0
    when the settlement falls in a fee-slab gap), total_fees_and_taxes, zone_level_splits (FBF / NON_FBF share,
    fee groups: commission, shipping, fixed fee, collection, pick and pack, with GST). The `esp` is this blended value.
  * For fulfilment-specific pricing use the selected split’s national settlement_value. A mixed listing may return only NON_FBF. FBF can include pick_and_pack_fee.
  * Rate card: `POST /orchestrator/graphql?` `GetPlatformFeeOrchestrator` / `GetClosingFeeOrchestrator` /
    `GetCollectionFeeOrchestrator` / `GetReverseShippingFeeOrchestrator`, input `{serviceProfile, partnerContext:
    "flipkart", darwinTier, date, fsn}` → slabs by price (asp) or weight. 14 Nov, apparel set: commission 14%,
    fixed fee Rs 10 up to 1,500 / Rs 20 above, collection fee 0.
  * `GET /napi/listing/priceUpdateHistory?id=<listing_id>&attribute=esp|ssp` → channel, timestamp, old / new value.
  * **Changes the price**: `POST /napi/listing/updateSellingPrice?userName=<display name>` `{"listingUpdate":{<sku>:
    {"product_id":<FSN>,"price":{"mrp","selling_price","currency":"INR","esp"}}},"priceRecoUpdate":{}}` →
    `{<sku>:{"status":"SUCCESS"}}` or FAILURE with errors (code 25025): settlement up to +20% a time (10% on
    some listings), down to −30% a time, up only 2 times a day, discount up to 90%, price at least Rs 109 in one step.
  * Stock: `POST /napi/listing/listingsStockCount` `[{listing_id, service_profile}]` (200 a call, 0.5 s) → by listing id
    `FBF: [{quantity, locationId}]`, `NON_FBF: [{quantity, reserved, locationId}]`. States readable in the listing table:
    ACTIVE, INACTIVE, INACTIVATED_BY_FLIPKART (= blocked), READY_FOR_ACTIVATION, ARCHIVED; counts: `GET
    /napi/listing/listingsCountForStates` (3 Dec 2026: 6,622 / 103 / 175 / 0 / 15,577). **No row past 10,000** (HTTP 500): a
    bigger state is read by `vertical`, then `brand` (filters are lists; values: `POST listingsFilterValues`). Each filter
    misses the few listings without a value for it (4 and 6 of 15,577), so the re-reads take the two in turn.
  * The listing file (`POST /napi/listing/enqueueDownload`, `stockFileDownloadRequestStatus`, ~4 min for 6,388) gives a
    `file_link` under `/operations/downloadFile/`; the download path behind it was not found (the bare link and
    `/napi/...` guesses give HTML / 404). Not needed: the listing table has the same prices.

  * Penalties (`notices`): the monthly settled transactions file has a **Fines** sheet and a product cancellation fee per order;
    minus = taken, plus = given back (checked against the file's own summary, Oct and Nov 2026). Seller tier: `GET
    /napi/darwin/finalTier`, `GET /napi/metrics/darwin/v3/tiering-metrics`.
  * Notifications (`notices`, 25 Dec 2026): `GET /napi/get-notifications?mode=WEB_DASHBOARD&pageSize&priority=0&priority=1`, next page
    `after=<searchMetadataAfter>`. `mark-all-notifications`, `notifications/update` and `notifications/action` change them: never called.
  * Fines not settled yet: `GET /napi/metrics/yoda/spp-penalty/previous-penalties/{sellerId}?start_date&end_date&charge_type` (`DBD_BREACH`,
    `CANCELLATION`) gives `penalties[]`: transactionId (the Transaction ID of the Fines sheet), transactionDate, penalty.

## Reliance SRM — `portals/srm.py`

* Statement of accounts (the AJIO vendor ledger: G4 payments, IC reversals, TOT charges):
  `POST https://srm-rrscm.ril.com/srm/rdl/api/v1/report/statement-off-acc/fetch`, company 9008.
  `payment_rows()` gives the columns of the hand-downloaded `StatementOfAccount*.xlsx`
  (DT, VENDORCODE, DOCDATE `dd.mm.yyyy`, AMOUNT, TEXT, …). Used by AJIO SPF and AJIO ads gap.
* G4 is the invoice less 0.1 % income tax TDS, and an IC gives none of it back (Nov 2026, every invoice of the month). A credit note is posted
  on another day than it is made, so a month's IC lines and the return report's credit notes of the month differ by those of the edges.
  An IC's PONO is the return's Delivery Challan No in the RTV report: the exact piece it is for (4,871 of 4,876 of Mar to Nov 2026).
* DT (document type; owner, 9 Dec 2026): AB contra (ledger adjustment), G4 sale, IC return, KG GST held against a
  sale (negative = released), KP payment received, ZK portal expenses (KE seen once; its TEXT says which: "OrderCancel Chg" and "Minimum ASP" are penalties, "TOT Mkt" is marketing). A line is paid when
  CLEARINGDOC / CLEARINGDOCUMENTDATE are set (cleared in a KP payout run); a G4 without them is a sale posted, not
  paid yet (9 Dec 2026: 11,302 of 14,977 G4 lines cleared). The date can lie days ahead (the next payout): paid only from that day.

## OMSGuru returns - `workings/erp_oms_return/accept.py`

* Accept a return: Orders > Quick Returns (`/orders/quickReturns`, manual mode, searching by AWB accepts nothing) opens a form; `POST /orders/processOrderReturn` with `data[SkuQty][n][good]` and the return warehouse. It answers JSON (`"result":"OK"` or `"Fail"`).
* An order with no return yet (Ready to ship, Delivered ...) also needs `data[Invoice][confirm_return_type]` (`courier` / `customer`), else it answers "Invalid Invoice Status". One AWB can open several forms.
* Stock: accepting moves the unit from Return Transit to Putaway; In Stock does not change until someone does the Putaway (`/sku_transaction_logs/export_form` shows each move). Undo: `/orders/revertReturnReceived/<id>`.
* Order note: `POST /orders/addInvoiceNote/<id>` with `data[note]` and `oms_token` (the page's `csrf-token` meta).

## AJIO delay penalty (mails of Dec 2026)

* Rs 150 a piece not picked up by the end of its Promise Ship Date, from 15 Dec 2026 (`ajio_tat/penalty.py`). The order report's `Estimated Dispatch Date` is
  several days after the PSD: do not use it for this. AJIO's own order-level list is the "DS Pendency Report" mail, not read by a bot.

## OMSGuru stock import - `workings/stock_update/oms.py`, `workings/portals/omsguru_import.py`

* Import Data (`/import_data`), type 2 "Update InStock Qty and/or Last Purchase Price": `POST /import_data/upload` (multipart `files[]`, `oms_token` of the upload frame) holds the file for the session (`GET` lists it); `POST /import_data` with `id=2` and the page's `csrf-token` as header `X-CSRF-Token` (403 without it) gives the form, posting that form starts the import.
* CSV: DropshipWarehouseId, Item SkuCode, InventoryAction (`ADD` / `REMOVE` / `RESET`), QtyIncludesBlocked (RESET only), Qty, RackSpace, Last Purchase Price, Notes. The rack must exist in that warehouse (`/rack_spaces/add`).
* The result is a line in `/notifications` ("File Import Completed Successfully"; refused rows come as a file with `File Import Errors`).
* An `ADD` is not live yet: it waits on a `bulk_inventory` putaway (`/putaways`) until `/putaways/assignToSelf/<id>` and `/putaways/complete/<id>`.
* SKU mapping (`sku-map`), the same page: type 8 maps a listing (CSV: Channel Listing SKU Code, Channel Listing Id, Product SkuCode), type 20 unmaps it (Channel Listing Id, Channel Listing SKU Code), type 1 creates / changes products (not used). Templates: `/import_data/download_template/<type>`. Listings without a SKU: `/map_skus`.
* Channel Listings shows its export form only after a warehouse is chosen.
* Stock by rack: `/rack_spaces/index/page:<n>` of the selected warehouse: In Stock (blocked not in it), Blocked, Bad Stock.

## Slikk brand dashboard — `portals/slikk.py`

* brand.slikk.club (Bangalore quick-commerce; BINDAL sells as brand Fashfun). Login: mobile + SMS code, no password.
  `POST gateway.api.slikkclub.com/v1/auth/dashboard/login` `{mobile, deviceId, otpType: "sms"}` sends the code;
  `POST .../v1/auth/verify-otp` `{mobile, deviceId, otp}` gives `accessToken` (JWT, 15 days) and `refreshToken` (30 days).
  The SMS (`USE OTP: nnnnnn to log into your Slikk account ...`, sender `*-SLKCLB-T`) reaches the owner's phone and,
  through the eDots app's SMS only mode, the Phone OTP sheet's SMS tab (`SMS_SHEET_ID`), where the bot reads it.
  The token is kept on the Telegram worker (KV `slikk_token`, `/api/portal-token?portal=slikk`), so a code is asked
  only about twice a month. Secret `SLIKK_MOBILE`; `SLIKK_COMPANY_ID` optional (else read from the profile).
* `GET dashboard-api.slikkclub.com/dashboard/user/profile` (Bearer): `data.company[].id`.
* `GET dashboard-api.slikkclub.com/merchant/sales?from=YYYY-MM-DD&to=YYYY-MM-DD&company_id=N` (`to` not included):
  `total_quantity`, `total_amount`, `date_wise_sales_data {order_date: {total_quantity, total_amount}}`,
  `sku_wise_sales_data {sku_invoice: {sku, order_date, total_quantity, total_amount, mrp, sp, invoice_id,
  delivery_type (EXPRESS / TRY_AND_BUY / EXCHANGE), payment_mode (POD / ONLINE), payment_status (COMPLETED /
  POD_COMPLETED), customer address ...}}`. The window is not by order date (a line of order date D can come in the
  D+1 window), so the sale report reads one day more on each side and counts by `order_date`. Only completed sales:
  no cancel or return field. `&brand_data=true&download=true` gives the same as CSV (the portal's Export).

## Myntra Ads (Mint Advantage) — `portals/myntra_ads.py`

* `advertising.myntra.com`, API `spectrum-advertising-api.myntra.com/api` (`myntra-ads`). Login = the owner's own
  sign-in cookies (`erp.at`, `erp.rt`, `session`, `_xsrf`; 30 days from the last use), taken over with **Connect** on
  the dashboard (`docs/apps/portal-logins.md`) into the worker (KV `myntra_ads_session`). Myntra refuses a bot's sign-in
  (headless browser: HTTP/2 error; plain HTTP: the login POST hangs; 9 Dec 2026): never worked around.
* Headers: `x-myntra-app-name: mintadvantage`, `X-Requested-With`, and on every `/mint/` call `ad-account-id` (AA…)
  + `business-account-id` (BA…): without them HTTP 403. The ids come from `GET /boot/mintadvantage`
  (`user.teams[].values`), which also renews the cookies (Set-Cookie).
* Reporting: `POST /mint/reporting/getSummary` (per day), `getReport` with `report_view` CAMPAIGN / DAILY /
  PLACEMENT / ADGROUP (`campaign_id`) / STYLE (`campaign_id`, `ad_group_id`), `page_size` 50. Dates = epoch ms of the
  IST day (start 00:00:00.000, end 23:59:59.999). Units / revenue / roi of campaigns, ad groups and styles are
  `{direct, indirect, total}`; summary metrics are plain (some as text). The additional-report CSVs stop at 1,000 rows.
* Any 401 / 403 "Forbidden:Unauthorized" = the login ended. Fields and other calls: `docs/knowledge/myntra-ads.md`.

## Flipkart NXT Insights

* `POST /napi/metrics/search` with `x-view-name: sell_more_aggregated_groupby_view`: gross, cancellation (it holds RTO too) and return units and amounts by order date, pivoted by state; this is the NXT Insights > Earn More screen (`FlipkartClient.earn_more`). `gross_units`, `gross_amount`, `cancellation_units`, `cancellation_amount`, `return_units`, `return_amount`; net = gross less both. Interval `MONTHLY` for a whole month gives the screen's exact figures from Nov-25 on (Aug-26 checked); `DAILY` has no data before May-26 and differs a little. Its rupees run above every price column of the tax Sales Report (not explained).

## DigiBizz ERP — `portals/erp.py`

* Report preview API (`ERP_USERNAME`, `ERP_PASSWORD`, `ERP_USER_TOKEN`; password AES-encrypted
  like the web app). Its address and the company the token is for are settings, never in the repo: `ERP_API_URL` (ending in `/api`),
  `ERP_COMPANY_ID`, `ERP_COMPANY_YEAR_ID`, `ERP_BRANCH_ID` (the RefreshToken body's companyId, companyYearId,
  officeBranchId). Report **58** GR GRN (returns booked into the warehouse), report **62**
  Shipping Label Print / packing (`packed(portal, since)`).
* In report 62 the "Order ID" is the **AWB** for AJIO and the **Myntra tracking number** for Myntra.
* **Never page a report** (`skip` / `take`), measured 4 Nov 2026. Without a sort each page has its own order: a read of 28,071 rows
  repeated about 1,200 and lost about 700 with its count still right, not on every read. With a `filter`, `skip` is ignored: every
  page repeats the first 10,000 and the rest, the newest rows among them, never come. `report()` asks for everything in one request,
  sorted on every column, and raises when the rows are not `totalCount`, the status is not 200 or the answer has no data.
* The count and the rows come from two queries on the server: while the warehouse is packing, a line can land between them
  (6 Nov 2026, 5:30 PM: report 62 gave 522 rows of 521 and ERP vs VMS was skipped). `report()` now asks again up to 4 times
  (5, 10, 15 s apart) when they disagree, and raises only if they never agree. The same when the connection drops while the answer comes
  (29 Dec 2026, 1:04 PM: 15 of 17 MB of report 58).

## OMSGuru — `portals/omsguru.py`, `portals/omsguru_returns.py`

* An item's status on the order list has no suffix: `Return Received`, `Return Init`, `Cancel Init`, `Cancelled Return Received` (the status filter's names add ` - RTV` / ` - RTO`). `item_status` knows both.
* The order id of a line is the portal's seller order id: Myntra's `seller order id` (not the store order id), AJIO's `FWD Seller
  Order NO`, Flipkart's `order_id`. Checked on whole months of 2026: every line matched (24 Dec 2026, `order-recon`).
* Its status is not always the parcel's: most Flipkart orders cancelled before pickup show `Return Init`, and a returned or
  delivered parcel can stay `Ready to ship`. Where a portal's order report exists it decides (`order-recon`).
* The site answers **HTTP 500** for minutes at times, even on `/login` (15 Nov 2026, 3 AM and 6 AM):
  `get()` tries a server error / dropped connection 7 times over ~3 minutes.
* The order list's columns can move: `Channel Push` appeared before `SLA Date` on 5 Nov 2026. `sla_column` finds SLA Date by its header and stops the read if it is gone.
* The order list stops near 3,000 orders: `vms.list_rows` reads a day at a time, `order_lines` halves a window near the limit (the halves share a minute, so a line read in an earlier window is not counted twice; two equal lines inside one window are real).
* One session (`OMSGURU_EMAIL/PASSWORD/OTP`), warehouse by warehouse; list pages, order pages,
  search box (AWB / order id). The search box answers an **empty body** for no match; an HTML page is the login or an error page and raises, never "not found". `omsguru_returns.ReturnLookup`: an item counts as received only
  when its order page shows "Return Log RT… (date)". Myntra masters have no SKU, so Myntra
  lookups match the order on its AWBs / store order id.
* An order page's items are read from their own elements (`tr[data-id]`, `span.sku`, `span.status`), never from the words around them: by
  25 Dec 2026 OMSGuru wrote "Tag Loop: Enter Tag Loop" between Qty and SKU on many orders, "Tag" was read as the SKU, and returns received there were
  called not received (Flipkart and AJIO). A page whose items cannot be read raises. The page shows our own SKU: a listing under another
  name is looked for by both; an order without either says nothing about the piece (TO CHECK, and no AJIO ticket on it).
* An order list line's status carries what became of it (Return Init, Return Received, Cancel Init,
  Cancelled ...), also for channels with no portal client: `portal-sale` reads it by order date
  (`order_lines_range`, some channels, one window per month). The channel filter on the orders page needs a
  warehouse chosen first (`set_warehouse`), or `channel_names` finds no list.
* Reports > **Returns Received** (`/reports/returns_received`): units booked in per channel, at once; its
  Channel Breakup is the range's total whatever "group by" says. Not used: from mid Sep 2026 far fewer units
  are booked in than the paper register shows. Courier / Customer Returns are **queued** (2-10 minutes,
  then a notification): a POST starts a job, not used.

## VMS — `src/edots/workings/vms/vms.py`

* `fkvms.synlabs.io`: login and the AWBs that have a packing-video scan (VMS bot).

## Couriers — `src/edots/workings/awb_tracker/`

* BlueDart, Delhivery, Ekart, Shadowfax, Valmo, XpressBees. A courier with no record of an AWB
  is "not found", not an error (Delhivery forgets after ~2–3 months).
* Ekart answers another courier's AWB with an empty record (also "not found"). It writes "Dispatched to ..." within the hour of
  the label ("Shipment Created"), before any pickup: no scan of the parcel (24-25 Dec 2026, 40 of 40 new Myntra parcels).
* Which courier an AWB is of (`registry.py`, checked against the couriers 25 Dec 2026): `FMP..` / `MYSP..`, `MYSC..`, `MYEC..`, `MYEP..` and Myntra's returns `MYSR..`, `MYER..` Ekart; 11 digits Blue Dart; `SF..`
  Shadowfax; `1950` + 11 digits, `284` + 11 and `5965` + 9 Delhivery; other 13-14 digits XpressBees, then Delhivery. Amazon's `37...` (12 digits,
  Cocoblu) is known to none of them, nor are Myntra's 13 digits starting `1000` (9 asked at all of them).
* XpressBees: its POST says whether the number is its own (400 "Invalid AWB No." when not), but does not answer GitHub's runner. Its GET answers a number that
  is not its own from a second system (the answer has an `orderType`): mostly nothing, 3 of 36 times another parcel's scans, a different one each time (29 Dec 2026,
  Delhivery's numbers). Such scans are not used.
* The last scan of a return that did come back (about 1,100 checked, 25 Dec 2026): Ekart "Picked Up" (returns) or "Marked RTO" (RTOs) for most of them, 11 to 14
  days before it is with us ("return_pickup_update" is the pickup at the customer's door, "return_unpicked_update" one that failed); Shadowfax "Shipment has been received."; Blue Dart "Returned To Origin At Shipper's Request", up to 20 days before. XpressBees and
  Delhivery scan the delivery back too. So silence on a return is no proof with the first three.
* A courier's scans are fresher than what a portal or OMSGuru shows: "is this parcel moving" is asked here (`order_recon/couriers.py`).

## Google Drive — `core/drive.py`

* Service account `ajio-tat-bot@storied-port-441507-k7.iam.gserviceaccount.com` needs Editor on
  each folder / workbook. It can update and create folders but **not create files** ("Service
  Accounts do not have storage quota"): with the Drive owner's OAuth refresh token (`GOOGLE_OAUTH_*`,
  `scripts/google/oauth_token.py`) Drive is used as the owner, who can create files. Uploads are
  resumable.
* `DriveFile.upload()` refuses when the file changed on Drive since it was downloaded. Drive can
  answer a 502 on a master's upload (3 Nov 2026): a 5xx, a rate limit (429, 403 `rateLimitExceeded`),
  a timeout or a dropped connection, also on the token refresh, is tried three times (10 s, 30 s apart).
  Every read through `RetrySession` does this by itself, also for code using a folder's `.http`. A
  write is tried again only by the upload methods: the change check repeats before each try, and this
  run's own content found on Drive means the upload is done (a 502 can still have saved it). A new file
  that a failed try did create is reused, never made twice. Creating a folder is not tried again.
* The bot cannot delete files you own: to drop data it overwrites the file (e.g. header-only CSV).

Stock log (31 Dec 2026): `/archive_logs` has a zip a month (`SkuTransactionLogs-...`, all warehouses, about four months later); newer days by the
form of `/sku_transaction_logs/export_form` (15 days at most though it says a month, not older than 4 months, the chosen warehouse only, made one
after another in 1 to 2 minutes, link in the notifications, which show the newest 8). `/sku_transaction_logs?filter={"sku_id":{"0":"<id>"}}` = one SKU, newer days only.

The UnManaged tab (`/channel_listings/index/0`, 15 a page and at most 50 pages; `/limit:100` gives 100 a page, so 5,000 in all) holds listings linked to a SKU whose inventory OMSGuru does not manage; the mapped listings export has the Managed tab only (3 Dec 2026: 458 and 136,658).

The Failed tab requires a warehouse selection. Its retry form posts selected listing IDs to /channel_listings/process_failed_listings/1. The success notice confirms queuing only.
