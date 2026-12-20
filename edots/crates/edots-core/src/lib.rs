//! eDots basics (docs/edots/architecture.md): the task board's types, the [`Store`] it is kept in (in memory for
//! tests and offline runs, D1 through the Telegram worker in production) and the settings from `agent.toml`.

pub mod config;
pub mod model;
pub mod store;
pub mod worker;

pub use config::{Action, EdotsConfig};
pub use model::*;
pub use store::{MemStore, Store, StoreError};
pub use worker::{WorkerClient, WorkerStore};

/// Seconds since 1970 (UTC).
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A new id: 16 hex characters, random.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}

/// SHA-256 of a text, in hex (MCP tokens are kept only as their hash).
pub fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}
