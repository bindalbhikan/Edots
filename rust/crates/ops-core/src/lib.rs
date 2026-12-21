//! eDots's seller-neutral basics in Rust (phase 2 of the rewrite plan, `rust/README.md`).
//!
//! Each module is the Rust twin of one Python module and gives the same answers:
//!
//! | Rust | Python |
//! |---|---|
//! | [`config`] | `edots/workings/core/config.py` (settings from the environment or `.env`) |
//! | [`paths`] | `edots/core/paths.py` (where a run's files go) |
//! | [`retry`] | `edots/core/retry.py` (one way to try a call again) |
//! | [`http`] | `edots/core/http.py` (HTTP, and which requests may be sent twice) |
//! | [`gauth`], [`drive`] | `edots/workings/core/gauth.py`, `drive.py` (Google Drive) |
//! | [`telegram`] | `edots/workings/core/telegram.py` + `edots/integrations/telegram.py` |
//! | [`xlsx`] | `edots/workings/core/xlsx.py` (write) and calamine reads |
//! | [`wire`] | httpx's client as the portal clients use it, on the live network (off unless `EDOTS_RUST_LIVE=1`) or on a replay of the Python client's recorded calls |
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
