//! The seller's workings (reports), ported one at a time in phase 3 of the rewrite plan. Python (`python run.py
//! <bot>`) stays the production path; a port runs in shadow next to it until its answers match.

pub mod ajio_ads;
pub mod ajio_engine;
pub mod ajio_master;
pub mod ajio_spf;
pub mod ajio_tat;
pub mod awb;
pub mod deadstock;
pub mod erp_oms_return;
pub mod evening;
pub mod failures;
pub mod inv_push;
pub mod inv_retry;
pub mod labels;
pub mod listings;
pub mod login_check;
pub mod master_files;
pub mod master_map;
pub mod master_rows;
pub mod master_sheet;
pub mod master_sku;
pub mod master_steps;
pub mod mis;
pub mod portal_reports;
pub mod ready_stock;
pub mod reports_batch;
pub mod shadow_kit;
pub mod sla;
pub mod sms_catchup;
pub mod stock_out;
pub mod stock_update;
pub mod ticket_followup;
pub mod vms;
pub mod weekly;
pub mod xlsx_look;
