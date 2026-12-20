//! Ultron's seller-neutral basics in Rust (phase 2 of the rewrite plan, `rust/README.md`).
//!
//! Each module is the Rust twin of one Python module and gives the same answers:
//!
//! | Rust | Python |
//! |---|---|
//! | [`config`] | `ultron/workings/core/config.py` (settings from the environment or `.env`) |
//! | [`paths`] | `ultron/core/paths.py` (where a run's files go) |
//! | [`retry`] | `ultron/core/retry.py` (one way to try a call again) |
//! | [`http`] | `ultron/core/http.py` (HTTP, and which requests may be sent twice) |
//! | [`gauth`], [`drive`] | `ultron/workings/core/gauth.py`, `drive.py` (Google Drive) |
//! | [`telegram`] | `ultron/workings/core/telegram.py` + `ultron/integrations/telegram.py` |
//! | [`xlsx`] | `ultron/workings/core/xlsx.py` (write) and calamine reads |
//! | [`wire`] | httpx's client as the portal clients use it, on the live network (off unless `ULTRON_RUST_LIVE=1`) or on a replay of the Python client's recorded calls |
//!
//! One rule is built in from the start (bug report of 12 Dec 2026): a request that changes something (POST, PUT,
//! PATCH, DELETE) is sent again only when it provably never reached the server; only a safe request (GET) is
//! retried after a timeout or a server error. See [`http::Request`].

pub mod config;
pub mod drive;
pub mod gauth;
pub mod http;
pub mod llm;
pub mod paths;
pub mod retry;
pub mod telegram;
pub mod wire;
pub mod xlsx;
