//! OMSGuru (client.omsguru.com), the same for every seller: only the login differs (`OMSGURU_EMAIL` /
//! `OMSGURU_PASSWORD` / `OMSGURU_OTP`). Python: `ultron/portals/omsguru.py`.
//!
//! [`parse`] reads the pages (the same rows as Python, checked on saved pages in `tests/omsguru_parity.rs`);
//! [`client`] logs in and fetches them, with Python's retries for reads and **no** retry for a POST that changes
//! something (Push Inventory, an export request).

pub mod accept;
pub mod client;
pub mod html;
pub mod lines;
pub mod parse;
pub mod returns;
pub mod stock;

pub use client::{Client, OmsGuruError};
pub use parse::{HistRow, OrderRow};

pub const BASE_URL: &str = "https://client.omsguru.com";
pub const UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
/// 300 orders per list page.
pub const MAX_PAGES: u32 = 50;
/// The order list stops after about 10 pages (~3,000 orders) whatever the filter, so a long window is listed in
/// pieces of LIST_DAYS days, and a piece that comes back near LIST_CAP orders is split in two.
pub const LIST_DAYS: i64 = 7;
pub const LIST_CAP: usize = 2500;
/// Key for orders without an invoice number yet.
pub const PENDING_PREFIX: &str = "PENDING-";

pub const ORDER_COLS: [&str; 17] = [
    "Input Identifier",
    "Internal Order ID",
    "Channel Order ID",
    "Sub-Order Internal ID",
    "SKU Code",
    "Qty",
    "Item Status",
    "Order Date",
    "Invoice Date",
    "SLA Date",
    "Pack Log",
    "Dispatch Log",
    "AWB / Shipment Tracker",
    "Shipping Company",
    "Warehouse",
    "Payment Mode",
    "Channel",
];
pub const HIST_COLS: [&str; 3] = ["Internal Order ID", "Status", "Timestamp"];
