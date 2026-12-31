# Myntra partner portal (`partnersapi.myntrainfo.com`) — what the calls are for

Learned from the owner's captures of 23–24 Oct 2026 (dashboard, OTC page, SPF tickets, pricing).
Field-level detail of every call: `api/partnersapi.myntrainfo.com.md`. Login, cooldowns and the
report jobs the bots already use: `docs/PORTALS.md` (Myntra section).

Every call needs the account's login session (worker KV `myntra_session`, `_dbcc`, `_fmcc`;
`portals/myntra.py` sends it). Answers are `{status: {statusCode, statusMessage, statusType}, data}`
unless noted. **Read** = only reads; **Changes** = saves something on Myntra: never called by the
agent without the owner's approval, and only through a working built for it.

## Already used by the bots

| Call | Kind | Used by |
|---|---|---|
| `GET /api/boot/partners` | Read | `portals/myntra.py`: which account the session belongs to (partner id), xsrf token |
| `GET /api/location/otc?trip&warehouse` | Read | `myntra-otp`: courier pickup / return OTPs (`otcDetails[]: courierCode, otc`) |
| `GET /api/partners/report/summary/payment-history` | Read | `myntra-spf`: payments (`payments[]: paymentMethod, utrNumber, paymentDate, amount, adviceId`) |
| `GET /api/partners/report/jobs/getWaitingTime` | Read | `portals/myntra.py` `check()`: a cheap call that tells a live session from an expired one (`SessionExpired`) |
| `GET /api/partners/report/summary/last-payment` (+ `/breakup?page_number&page_size&paymentAdvisorId`) | Read | `portals/myntra.py`: the payouts the dashboard still shows (`data[]: prepaid[] / postpaid[]: adviceId, utrNumber`) and an advice's line rows (`content[]`), used when the payment CSV link is broken |
| `GET /api/spf/v2/fetchClaimByTicketId`, `GET /api/file-manager/getUploadToken/spfJob`, `POST /api/spf/createRnrBulkTickets` | Read / Changes | `myntra-spf`: claims read, bulk SPF tickets (file uploaded to the signed link, then the job). A claim's `trackingId` is the order's forward AWB, its rejection is in `validationReason` (e.g. `Not_Eligible_Item_not_picked_by_Myntra`) |
| `GET /api/spf/fetchNewClaimSJIT?factCoreId&fetchAccio=true`, `GET /api/spf/v2/getTickets?modelType=SJIT` (filter `factCoreId`), `POST /api/spf/createRnrBulkTickets` with `modelType: SJIT` | Read / Changes | `myntra-spf` (25 Nov 2026, the new SJIT SPF tool): one item by Fact Core Item ID (= SJIT returns report 70's `core_item_id`): `itemStatus` (SHIPPED / STORED), `itemType`, `inwardDate`, `grnDate`, `lotBarcode`, `stnNumber`, return-to-vendor `roId / roStatus / roType / roDeliveredDate`, `ticketId / issueCategory / status` of a claim on it; SJIT claims; bulk claim from an xlsx with one `FactCoreId` column. Categories `INWARD_REJECTIONS_DELAY_IN_RETURNS`, `SHORTAGE_IN_RSTN`, `STN_GRN_AT_WAREHOUSE_NOT_SETTLED_NOR_RETURNED`. `fetchNewClaim?id=<core id>` answers "No valid orders found": SJIT has its own call |
| `GET /api/spf/getComments?fwTicketId` | Read | `myntra-spf` (`spf_comments`): the Seller Support replies on a claim taken up there (`fwTicketId` of fetchClaimByTicketId): `data[]: comment (HTML), user, createdOn` (MM-DD-YYYY HH:MM:SS IST), newest first. The SPF ticket comments come from here, not from fetchClaimByTicketId (its `history` is status -> time only) |
| `PUT /api/spf/updateClaim` | Changes | `myntra-spf` (`spf_reply`): answers a claim in AWAITING_SELLER_RESPONSE: the whole claim sent back unchanged (minus styleInfo / sellerId) with status OPEN, replyComment, no attachments |

| `GET /api/file-manager/getUploadToken/cms`, `POST /api/diy-cataloguing/style-grouping/bulk-upload/submit`, `.../find/entries`, `.../export/report` | Read / Changes | `myntra-grouping`: colour group uploads, their jobs and result reports |
| `GET /api/diy-cataloguing/v2/getTaskStatus?sortBy&sortOrder&start&fetchSize&q` | Read | `myntra-listing`: the listing sheets uploaded (lots): status, brand, `metaData` (articleType, productCount, productFailed, errorTypeCountMap, qcSummary, signedInputFilePath = the sheet itself), `messageData.errorMessage`. `q` = JSON with catalogSource [DIY], createdOnFrom / createdOnTo; without `q` it never answers |
| `GET /api/diy-cataloguing/getAllArticleTypes`, `.../v2/partnerBrands?storeId&buyerId` (a bare list), `.../getAllStudios?storeId&buyerId` | Read | `myntra-listing`: article types, the brands the account may list, studios |
| `POST /api/diy-cataloguing/v2/attributeSheet/upload` (multipart: file, buyerId, brand, articleType, studioName, source=diy) | Changes | `myntra-listing --upload`: sends a filled listing sheet, answers the lot id |
| `GET /api/diy-cataloguing/v2/attributeSheet/renderLotDetailsV2?lotId&filterStatus&catalogingDataRequired&start&fetchSize` | Read | the styles of a lot in a state (SELLER_ACTION_PENDING, QC_FAILED ...); empty for the lots failed at validation, so not used |

## Not used yet — what each could give us

### Notices and seller rating (plan item W8)

| Call | Kind | What it gives |
|---|---|---|
| `GET /api/partners/notifications/announcements?start&fetchSize` | Read | Myntra's announcements to the seller: `title`, `content`, `priority`, `activationDate`, `expiryDate`, `createdOn`. Used by `notices` (new ones since the last run). |
| `GET /api/partners/notifications/tasks?recipient&type&fetchSize` | Read | the seller's pending tasks / action items (`data` list). |
| `GET /api/partners/seller-performance/dashboard` | Read | quarterly seller scorecard: `evalQuarter`, `totalStars`, `finalSellerTier`, `metricScores[]`, and last quarter's `previous*` metrics (cancel, breach, return, rating, freshness). Used by `notices` without the page's `param`: it answers (25 Dec 2026). |
| `GET /api/partners/seller-performance/contract-tier`, `/tier-cutoff` | Read | the contract tier and the cut-offs for each tier. |
| `GET /api/seller-dashboard/home/summary` | Read | health per tab: overview, listing and inventory, pricing, customer impressions (`health`, `gmv_impact`). |
| `GET /api/seller-dashboard/summary` | Read | today / this week GMV and orders, fulfilled, cancellation and return requests, pending packing / handover — a quick cross-check for `morning` and `sla`. |
| `GET /api/seller-dashboard/actions-cards` | Read | Myntra's suggested action cards (`cardName`, `description`, `priorityWeight`, `redirectionUrl`). |

### Payments (plan item M2)

| Call | Kind | What it gives |
|---|---|---|
| `GET /api/partners/report/summary/next-payment` | Read | the next payout: `paymentDate`, `prepaidAmount`, `postpaidAmount`, `totalAmount`. |
| `GET /api/partners/report/summary/outstanding-payment` | Read | money still due: `prepaidAmount`, `postpaidAmount`, `totalAmount`, `updated_at`, `detailsLink`. |
| `GET /api/partners/report/summary/payment-history?fromDate&toDate&type&pageNo&pageSize` | Read | every payout with UTR and advice id (already read by `myntra-spf`). With the order report it is the start of payment reconciliation: delivered orders vs settled amounts. |
| `GET /api/partners/sellerreports/all-new?month&year` | Read | the list of monthly seller reports (`data.OTHERS[]: displayName, reportName, reportPath`) — settlement / commission statements to download. |

### Pricing and discounts (owner's action only)

| Call | Kind | What it does |
|---|---|---|
| `POST /api/pricing/fetchRecommendationsFilter` `{pageIndex, pageSize, tab}` | Read | Myntra's price recommendations per style: MRP, current selling price, settlement amount, commission %, GTA / pick-and-pack fees. Useful for the MIS net margin (instead of guessed `MIS_RATES`). |
| `POST /api/pricing/settlement-pricing/view` `{styleId}` | Read | one style's full price breakdown (commission, fees, settlement). |
| `GET /api/pricing/fetchSellerTerms` | Read | the seller's commercial terms. |
| `POST /api/pricing/filterDos/{partner}` | Read | discount overrides (`discountOverrideDTOs[]`: type, value, start / end, status) — which styles carry which discount (zero TD check). |
| `POST /api/pricing/jobtracker/job/filterjobs`, `GET /api/pricing/jobtracker/job/{id}` | Read | status of bulk pricing jobs (`status`, `successFileName`, `errorFileName`). |
| `GET /api/pricing/triggerDownloadStyles/2297/BulkDownloadSeller`, then `GET /api/pricing/jobtracker/download?jobId=&fileType=success-file` | Read (makes a file) | the account's style list CSV, gzipped: brand, article type, ARTICLE NO, COLOR, STYLE ID, MRP, discount. Used by the MasterSheet (`MyntraPortal.style_list`). The job list answers 502 / 503 at times: ask again. |
| `POST /api/pricing/settlement-pricing/calculate/CALCULATE_SELLING_PRICE` | Read (calculator) | selling price for a wanted settlement amount. |
| `PUT /api/pricing/settlement-pricing/approve/CALCULATE_SELLING_PRICE` | **Changes** | sets a style's selling price. Never by the agent (plan §5: prices are changed by people). |
| `PUT /api/pricing/sellerDiscountAction/{partner}` `{discountOverrideIDStatuses[]}` | **Changes** | accepts / rejects discount overrides. Never by the agent. |

### Account and warehouse

| Call | Kind | What it gives |
|---|---|---|
| `GET /api/partners/vms/v3/partner?ids` | Read | the partner record (name, status, MSME, contact persons). |
| `GET /api/partners/vendorService/v3/partnerContactAddress/partner/addressType/SHIPPING` | Read | the shipping address(es) and warehouse codes. |
| `POST /api/warehouse/getWarehouseDetailsInBulk` | Read | warehouse details (zones, capacity, status). |
| `GET /api/partners/leftnav/fbm-status` | Read | `isFbm`: whether the account is fulfilled by Myntra. |
| `GET /api/spf/v2/getTickets?status&modelType&page&pageSize` | Read | the SPF ticket list (status, compensation amount, UTR). |
| `GET /api/spf/fetchNewClaim?id` | Read | the returns that can be claimed on a new SPF ticket. |
| `POST /api/spf/createFwTicket` | **Changes** | opens a dispute on a rejected claim (`ticketId, description, orderId, returnId, trackingId, skuId, styleId, issueCategory, returnReason, attachments`), used by `myntra-spf`. The box's terms speak of notice within 7 days of RTS delivery and at least 5 images for used products; a dispute with no images was accepted on 4 Nov 2026. |

### Seller Support tickets (any issue; 12 Dec 2026 capture, not built yet: plan E6)

Partner Portal > Support > **Raise a Ticket** opens Myntra's seller helpdesk, a Freshdesk customer portal
(`myntrasellersupport.freshdesk.com`), not a partnersapi call. The owner raised the first one by hand on 12 Dec 2026
(an electricity cut stopped the day's pickup handover; a no-penalty request).

* **Sign-in**: Freshworks login page (`<org>.myfreshworks.com/org/login?redirect_uri=.../freshid/customer_authorize_callback`)
  > "Sign in with SSO" > OIDC implicit flow with Myntra's identity (`/sp/OIDC/<id>/implicit`, an `id_token` of the
  signed-in partner user) > `/support/home`. The helpdesk user is the partner portal user, so the account is the
  one chosen in the portal (`POST /api/partners/team/switch`) before opening Raise a Ticket. The sign-in button
  accepts Freshworks' terms (owner's consent).
* **Form**: `GET /support/tickets/new`, then `POST /support/tickets` (multipart, `form#new_helpdesk_ticket`, the
  page's `authenticity_token` CSRF field and `helpdesk_ticket[form_id]`), answer = redirect to
  `/support/tickets/<ticket number>`. Fields (`helpdesk_ticket[...]`):
  `email` (the signed-in user, filled by the page), `cc_emails`,
  `custom_field[cf_commercial_types_2601349]` business model: PPMP, M Direct, OMNI, SJIT-Smart assist-B2C, JIT, FBM,
  JIT / International JIT, Project-Banglore;
  `custom_field[cf_issue_request255573_2601349]` issue type: Catalog/Listings, Discounts /Deals/Event, Invoices,
  Orders and Procurement, Others, Partner Portal, Payments, Reports, Returns, Sales Growth & Ads, TDS/TCS,
  Tech issue, Training;
  `custom_field[cf_issue_category766123_2601349]` sub-category, depends on the issue type and is searchable (a long
  list: read it from the live form; e.g. Breaches/Performance Metrics, Cancellation not reflecting on OMS, Back Order
  Count Mismatch, Styles not live - with positive inventory, Commission and Marketing Fee Dispute, Customer invoice
  download, Attribute correction, Bank Details to be updated);
  optional `cf_myntra_order_release_ids`, `cf_barcode887147`, `cf_seller_id`, `cf_myntra_warehouse_id`,
  `cf_brand_business_unit`, `cf_tenurity_of_the_brand` (all `..._2601349`); required `cf_mobile_number_2601349`,
  `cf_brand_name971885_2601349`; `ticket_body_attributes[description_html]` (Froala editor, HTML);
  `cf_confirm_instructions_read_attachments_reviewed_2601349`; `attachments[][resource]` (files).
* The owner's pickup-handover ticket used PPMP > Orders and Procurement > Breaches/Performance Metrics, brand
  "all", seller / warehouse id fields left empty (the account comes from the sign-in).
* **Follow-up**: `/support/tickets/<number>` shows the ticket, its status and Myntra's replies.

### New in the 5 Dec 2026 capture (ideas for new workings, none built yet)

Field names are in `api/partnersapi.myntrainfo.com.md`.

| Call | Kind | What it gives / could feed |
|---|---|---|
| `GET /api/partners/inventory-management/health-snapshot`, `overview/bootstrap`, `overview/counts`, `overview/rows`; `POST overview/export` (makes a job, file from `jobtracker/job/{id}/success-file`) | Read | Myntra's stock health: `outOfStock`, `sizeOos`, `atRisk`, `live`, `lowStockDays`, `monthlyGmvImpact`, a trend; rows per SKU by warehouse / brand / article type. Inventory health report next to `stock-update`. |
| `POST /api/partners/seller-performance/style/ratings`, `monthly/ratings`; `GET tier-metric-thresholds` | Read | rating per style and per month, the CX metric thresholds. Style rating drop alert (W8). |
| `GET /api/seller-dashboard/seller-tier/overview` | Read | `order_performance`, `fulfillment_speed` against the tier. Tier watch per account: used by `notices`. |
| `GET /api/birbal/listing-quality`, `POST /api/birbal/fetchListing` | Read | listing quality (LQ) per listing (`/Listing/LvDashboard`). Weak listing audit. |
| `GET /api/partners/report/summary/future`, `last-payment`, `seller-status` | Read | future payouts, the last payout (M2, with `next-payment` above). |
| `GET /api/tds-reimbursement/invoicer/tds/partner/isEnabled/{id}`, `POST .../TDSClaimTicket/search` | Read | whether TDS reimbursement is on, and the TDS claim tickets. Not tracked by any working yet. |
| `GET /api/partners/selection-insights/article-types`, `seller/article-types`; `POST trends/PUBLISHED` | Read | trending article types vs the seller's own. Monthly "what to add" sheet. |
| `GET /api/inward-assist/dashboard`, `capacity`, `details`, `slot/getAll`, `transaction/blocking-transaction`; `POST myasn/asnSearch`, `myasn/v2/purchaseorders`, `myasn/v3/slots` | Read | SJIT inward: open ASNs, POs, free slots, warehouse capacity. |
| `POST /api/inward-assist/transaction/createSlot`, `POST /api/jobtracker/job` (ASN upload) | **Changes** | books a slot / creates an ASN. Only with the owner's approval. |
| `GET /api/stock-movement/partnerportal/getSTNList`, `getFilterData` | Read | stock transfer notes between warehouses (stock reconciliation). |
| `GET /api/partners/report/jobs/search`, `jobs/getWaitingTime`, `report/search` | Read | the ops report queue and its waiting time: `myntra-reports` could wait for a report instead of asking blindly. |
| `GET /api/spf/getComments` | Read | Myntra's comments on an SPF ticket (follow-up). |
| `PUT /api/spf/updateClaim` | **Changes** | changes a claim. Never used to close one (AGENTS.md). |
| `GET /api/gopi/inventory-check` | Read | Myntra's stock check list of SKUs on the dashboard. |
| `POST /api/user/logout/partners` | **Never** | logs the session out: no bot calls it (Myntra rule). |

Left out as noise: `experiments/assignments`, `navigation-badges`, `gopi/sell-with-us`, `gopi/config/onboarding`,
`partners/team/switch` (account switch in the UI), `*/card-event` (click tracking).

### Portal pages and reports seen in the UI (7 Nov 2026, no capture yet)

Read from the portal screens (calls not captured, so no paths): a netcap of each page is needed before a
working uses it. The official API for orders, returns, stock and payments: `myntra-seller-api.md`.

| Page | What is there |
|---|---|
| `/Reports/ops-reports` | Operational Reports. Besides the three the bots use: `Seller_Listings_Report`, `Seller_Inventory_Report`, `SJIT_Inward_Items`, `SJIT_Inwards_Summary`, `SJIT_Returns_To_Vendor_Report`, `SJIT_Inventory_Report`, and `MDirect_*` (Orders, Returns, Cancellation, Inventory, Listings). The list depends on store / partner type. History from 1 Jan 2024; older ones only through Partner Support. Report ids: see the table below (16 Nov 2026). |
| `/Reports/seller-reports` | Financial Reports: Monthly / Event / One Time, month picker, categories Others / Commission / Logistics. Rows seen: sales revenue, non-order settlement, restocked B2C, GSTR RTO / Packed / RT, unsettled deductions, royalty, SPF, settled / unsettled revamped reports, B2C, PnL, order flow, invoices, credit notes (M2; the list call is `sellerreports/all-new` above). |
| `/ReturnInsights` | return reasons grouped by style, filters month range / style / brand / category, "View Reasons", Return Tracking, downloads. Could feed a per-style return-cause report. |
| `/Pricing/manage` | discount overrides (DO id, status, start date, source), Discounts / Pricing / Upload History, Auto Approval Setup (calls: `filterDos`, `jobtracker` above). |
| `/Pricing/recommendations` | "Access Denied" for the account used on 7 Nov 2026 (check which account can use the `fetchRecommendationsFilter` call above before building on it). |
| `/Catalog` | Listings Management: brand / category / style / listing / approval filters, Download All, bulk update. |

**The GSTR files of that page** (`gst` reads them, downloaded by hand; 24 Dec 2026): Packed goes by `order_packed_date`, RTO by `order_cancel_date`, RT by
`fr_refunded_date`; `base_value` is the taxable value without the GTA fee, `base_amount` the value TCS is counted on (with it). Their
`tds_amount` is 1 %, but the payouts keep 0.1 % (payment reports, column `TDS`, given back on the reverse rows).

Left out as noise: `seller-activation/seller-achievements`, `actions-cards/card-event` (click
tracking), `delighted/people` (survey, 403).

### Report ids of `/report/jobs/schedule` (from the jobs list, `reportEntry.name`, 16 Nov 2026)

Dated (reportStartDate / reportEndDate): 4 Seller_Orders_Report, 12 Seller_Returns_Report, 30 MDirect_Returns_Report,
32 MDirect_Orders_Report, 50 SJIT_Inward_Items, 52 SJIT_Inwards_Summary, 54 SJIT_Returns_To_Vendor_Report,
68 SJIT_Orders_Report, 70 SJIT_Customer_Returns_Report, 76 Seller_WPR_Report, 80 SJIT_Inv_recon,
84 Return_Delivery_Report, 104 seller_notif_first_inv_push, 105 seller_notif_pmr_not_addressed, 109 Test_Whole_WPR,
116 SJIT_Inwarded_Inventory_Report.
Snapshots (no dates): 14 Seller_Listings_Report, **16 Seller_Inventory_Report** (made daily by `myntra-reports`, not
downloaded), 24 MDirect_Inventory_Report, 26 MDirect_Listings_Report, 64 SJIT_Inventory_Report, 66 SJIT_Listings_Report,
86 OMNI_Listing, 87 OMNI_SIM, 99 CatalogSnapshot00, 107 CatalogSnapshot_ITFAS_2026, 108 Style_Visibility_Report,
110 Out_of_stock_High_selling, 117 SJIT_Stock_Snapshot_Report. 78 Rebate_Event_Level_Report takes eventId / sellerId.
A dated job's rows: orders by `created on`, returns by `return_created_date` (RTO lines: `order_rto_date`),
return deliveries by `deliver_to_seller_date`.
