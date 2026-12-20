//! Flipkart, sale and business report workings in Rust, run in shadow next to Python (rust/docs/shadows.md). Python
//! (`python run.py <bot>`) stays the production path: a shadow reruns a bot's rules on what a Python run recorded
//! (`output/shadow/<bot>/bundle.json`, `src/ultron/workings/core/rust_shadow.py`) and compares the answers. It sends
//! nothing, writes nothing outside its folder and never changes the run's exit code.

pub mod business;
pub mod compare;
pub mod flipkart_calc;
pub mod flipkart_calc_book;
pub mod flipkart_listing;
pub mod flipkart_price;
pub mod flipkart_tat;
pub mod morning;
pub mod portal_sale;
pub mod py;
pub mod sale;
pub mod work_schedule;

use anyhow::Result;
use ultron_workings::ajio_tat::bundle::Bundle;

use compare::Report;

/// The bots with a Rust shadow in this crate.
pub const BOTS: [&str; 9] = [
    "business-report",
    "flipkart-calc",
    "flipkart-listing-file",
    "flipkart-price",
    "flipkart-tat",
    "morning",
    "portal-sale",
    "sale",
    "work-schedule",
];

/// The shadow compare of `bot` on its bundle; None when the bot has no shadow here.
pub fn shadow(bot: &str, b: &Bundle) -> Option<Result<Report>> {
    Some(match bot {
        "business-report" => business::compare(b),
        "flipkart-calc" => flipkart_calc::compare(b),
        "flipkart-listing-file" => flipkart_listing::compare(b),
        "flipkart-price" => flipkart_price::compare(b),
        "flipkart-tat" => flipkart_tat::compare(b),
        "morning" => morning::compare(b),
        "portal-sale" => portal_sale::compare(b),
        "sale" => sale::compare(b),
        "work-schedule" => work_schedule::compare(b),
        _ => return None,
    })
}
