//! The chat agent (phase 4 of the rewrite plan). Its safety rules are written down here from the start, so the
//! agent is built on them, not fitted with them later:
//!
//! * [`sql`]: a model-written query reads only the tables it is given, never a file or a URL (bug report of 12 Dec
//!   2026; Python: `ultron/core/sql.py`, the same checks and the same verdicts).
//! * HTTP: only a safe request is retried after a timeout (`ultron_core::http`).
pub mod sql;
