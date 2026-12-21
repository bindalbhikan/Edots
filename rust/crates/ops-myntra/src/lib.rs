//! eDots's Myntra workings in Rust, in shadow next to Python (rust/docs/myntra.md). A Python run with MYNTRA_SHADOW=1
//! records what its rules read and made (output/shadow/<bot>/bundle.json); `edots-ops myntra --shadow <dir>` runs the
//! Rust port of the same rules on the same inputs and compares every answer. It sends nothing, writes no portal,
//! sheet or Drive file and never fails the run. Python stays the production path until the owner moves a working.

pub mod ads;
pub mod bundle;
pub mod calc;
pub mod compare;
pub mod expense;
pub mod grouping;
pub mod history;
pub mod otp;
pub mod payment;
pub mod pyfmt;
pub mod reports;
pub mod spf;
pub mod tat;
pub mod zero_td;

use std::path::Path;

use anyhow::{Result, bail};

use bundle::Bundle;
use compare::Report;

/// The Myntra bots that have a Rust shadow.
pub const BOTS: &[&str] = &[
    "myntra-payment",
    "myntra-otp",
    "myntra-tat",
    "myntra-expense",
    "myntra-ads",
    "myntra-reports",
    "myntra-zero-td",
    "myntra-grouping",
    "myntra-spf",
    "myntra-calc",
    "myntra-history",
];

/// The Rust port of the bundle's bot on its inputs, compared with Python's answers.
pub fn shadow(b: &Bundle) -> Result<Report> {
    match b.bot() {
        "myntra-payment" => payment::shadow(b),
        "myntra-otp" => otp::shadow(b),
        "myntra-tat" => tat::shadow(b),
        "myntra-expense" => expense::shadow(b),
        "myntra-ads" => ads::shadow(b),
        "myntra-reports" => reports::shadow(b),
        "myntra-zero-td" => zero_td::shadow(b),
        "myntra-grouping" => grouping::shadow(b),
        "myntra-spf" => spf::shadow(b),
        "myntra-calc" => calc::shadow(b),
        "myntra-history" => history::shadow(b),
        other => bail!("{other}: no Rust shadow (ported: {})", BOTS.join(", ")),
    }
}

/// `shadow` on a run's shadow folder; the report is written to <dir>/diff.json.
pub fn shadow_dir(dir: &Path) -> Result<Report> {
    let b = Bundle::read(&dir.join("bundle.json"))?;
    let report = shadow(&b)?;
    std::fs::write(dir.join("diff.json"), serde_json::to_string_pretty(&report)?)?;
    Ok(report)
}
