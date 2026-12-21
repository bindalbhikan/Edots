//! AJIO TAT (Python `src/edots/workings/ajio_tat`): the rules (`rules`, `tickets`, `reports`), checked in shadow on
//! the inputs a Python run recorded (`shadow`, `edots-ops ajio-tat --shadow <dir>`, rust/docs/ajio-tat.md), and the
//! parts the whole Rust run (`edots-ops run ajio-tat`) adds: courier tracking (`tracking`), the master workbook
//! (`book`), the Google Sheet (`gsheet`) and the other messages and numbers it sends (`outputs`).

pub mod book;
pub mod bundle;
pub mod gsheet;
pub mod outputs;
pub mod reports;
pub mod rules;
pub mod shadow;
pub mod tickets;
pub mod tracking;
