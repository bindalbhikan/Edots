//! AJIO TAT (Python `src/ultron/workings/ajio_tat`), in shadow: the rules run on the inputs a Python run recorded
//! and their results are compared with Python's (`ultron ajio-tat --shadow <dir>`, rust/docs/ajio-tat.md). Python
//! stays the production run; this build never raises a ticket or sends a message.

pub mod bundle;
pub mod reports;
pub mod rules;
pub mod shadow;
pub mod tickets;
