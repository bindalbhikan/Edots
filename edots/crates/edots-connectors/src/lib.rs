//! eDots connectors (docs/edots/connectors.md): the owner's apps as tools. Remote MCP servers (GitHub, Hugging
//! Face, any custom one) through a small streamable-HTTP client, and built-in connectors for Google (Drive,
//! Calendar, Docs, Meet, sending mail), Amazon SP-API, Shopify and the seller portals (Myntra, AJIO, Flipkart; Meesho
//! and Nykaa once Ultron has clients). Tokens live encrypted in the worker (worker/connectors.js); the agent gets a
//! short-lived one per use. Two fixed agent tools, `connector_tools` and `connector_call`, reach them all; writes go
//! through the owner's Approve card (action `connector`, run by `edots connector run <call_id>`).

pub mod amazon;
pub mod builtin;
pub mod google;
pub mod hub;
pub mod mcp;
pub mod model;
pub mod portal;
pub mod run;
pub mod shopify;
pub mod store;
pub mod tools;

use std::sync::Arc;

use edots_core::WorkerClient;
use edots_tools::{GoogleToken, Registry};

pub use hub::Hub;
pub use store::{ConnectorStore, MemConnectors, WorkerConnectors};
pub use tools::{ConnectorCall, ConnectorTools};

/// The hub on the worker's connector routes.
pub fn hub(worker: WorkerClient) -> Arc<Hub> {
    Arc::new(Hub::new(Arc::new(WorkerConnectors::new(worker))))
}

/// Adds `connector_tools` and `connector_call` to a registry.
pub fn add_tools(registry: &mut Registry, hub: Arc<Hub>) {
    registry.add(Arc::new(ConnectorTools(hub.clone())));
    registry.add(Arc::new(tools::PortalLogins(hub.clone())));
    registry.add(Arc::new(ConnectorCall(hub)));
}

/// The Google token source for the `edots-gmail` tools: the first connected Google account with Gmail, else
/// `fallback` (the env refresh token).
pub fn google_token(
    hub: &Arc<Hub>,
    fallback: Option<Arc<dyn GoogleToken>>,
) -> Arc<dyn GoogleToken> {
    google::ConnectorGoogleToken::new(hub.store.clone(), fallback)
}

#[cfg(test)]
mod tests;
