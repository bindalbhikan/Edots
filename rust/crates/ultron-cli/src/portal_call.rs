//! `ultron portal-call`: one read-only call to a portal API on the saved login, for eDots's `portal_call` tool
//! (docs/edots/tools.md). The answer goes to a file (the run's artifact), never to the log, because the run logs
//! are public: the log line has only the portal, method, path, HTTP status and size.
//!
//! Rules kept here, whatever the caller asks:
//! - only the portals below, each on its own API host; a full URL to another host is refused;
//! - GET always (unless the path names a write, e.g. cancel or push); POST only on the short read-only list;
//! - no PUT, PATCH, DELETE;
//! - one call per run, through the same clients, logins and retries as the workings, and only with the live switch
//!   (`ULTRON_RUST_LIVE=1`) on, like every other Rust call to the network.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

/// The portals portal-call knows: name, API host.
pub const PORTALS: [(&str, &str); 3] = [
    ("myntra", "https://partnersapi.myntrainfo.com"),
    ("flipkart", "https://seller.flipkart.com"),
    ("omsguru", "https://client.omsguru.com"),
];

/// POST calls that only read (from docs/knowledge/api), per portal.
pub const READ_POSTS: [(&str, &str); 16] = [
    ("myntra", "/api/birbal/fetchListing"),
    ("myntra", "/api/diy-cataloguing/style-grouping/find/entries"),
    ("myntra", "/api/diy-cataloguing/style-grouping/status/count"),
    ("myntra", "/api/diy-cataloguing/styletracker/find"),
    ("myntra", "/api/inward-assist/myasn/asnSearch"),
    ("myntra", "/api/inward-assist/myasn/v2/purchaseorders"),
    ("flipkart", "/napi/listing/conversion-insights"),
    ("flipkart", "/napi/listing/fetch-recommendations-filter-count"),
    ("flipkart", "/napi/listing/filtered-inventory-info"),
    ("flipkart", "/napi/listing/get-listings-tier"),
    ("flipkart", "/napi/listing/get-stock-reco-for-listing"),
    ("flipkart", "/napi/listing/listing-price-recommendation"),
    ("flipkart", "/napi/listing/listings-price-recommendation"),
    ("flipkart", "/napi/listing/listingsDataForStates"),
    ("flipkart", "/napi/listing/listingsFilterValues"),
    ("flipkart", "/napi/listing/listingsStockCount"),
];

/// Words in a path that mean the call changes something, even as a GET.
const WRITE_WORDS: [&str; 22] = [
    "cancel", "delete", "remove", "push", "sync", "approve", "reject", "update", "create", "save", "submit", "upload",
    "raise", "confirm", "assign", "accept", "logout", "set", "edit", "add", "pay", "fix",
];

/// A checked call.
#[derive(Debug, PartialEq)]
pub struct Checked {
    pub portal: String,
    pub method: String,
    /// The path, starting with `/`, without the host or query.
    pub path: String,
    pub query: Vec<(String, String)>,
}

fn words(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in path.chars() {
        if c.is_ascii_uppercase() && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if c.is_ascii_alphanumeric() {
            cur.push(c.to_ascii_lowercase());
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Checks a call against the rules above.
pub fn check(portal: &str, method: &str, path: &str, query: &[String]) -> Result<Checked> {
    let portal = portal.trim().to_lowercase();
    let Some((_, host)) = PORTALS.iter().find(|(p, _)| *p == portal) else {
        bail!(
            "unknown portal {portal:?} (known: {})",
            PORTALS.iter().map(|(p, _)| *p).collect::<Vec<_>>().join(", ")
        );
    };
    let method = method.trim().to_uppercase();
    let mut path = path.trim().to_string();
    if path.starts_with("http") {
        let Some(rest) = path.strip_prefix(host) else {
            bail!("{path} is not on {host}");
        };
        path = rest.to_string();
    }
    if !path.starts_with('/') || path.contains("..") || path.contains('#') || path.contains('?') {
        bail!("give the path alone, starting with / (the query goes in --query)");
    }
    let mut pairs = Vec::new();
    for q in query {
        let Some((k, v)) = q.split_once('=') else {
            bail!("a query part is name=value, not {q:?}");
        };
        pairs.push((k.to_string(), v.to_string()));
    }
    match method.as_str() {
        "GET" => {
            if let Some(w) = words(&path).into_iter().find(|w| WRITE_WORDS.contains(&w.as_str())) {
                bail!("GET {path} names a change ({w}): not a read");
            }
        }
        "POST" => {
            let ok = READ_POSTS.iter().any(|(p, allowed)| *p == portal && *allowed == path);
            if !ok {
                bail!(
                    "POST {path} is not on the read-only list for {portal} (rust/crates/ultron-cli/src/portal_call.rs)"
                );
            }
            if portal == "omsguru" {
                bail!("OMSGuru takes GET only");
            }
        }
        _ => bail!("only GET and read-only POST calls, not {method}"),
    }
    Ok(Checked {
        portal,
        method,
        path,
        query: pairs,
    })
}

/// Makes the call and writes the answer to `out`; prints one line with the status and size only.
pub fn run(c: &Checked, body: Option<Value>, account: &str, out: &Path) -> Result<()> {
    let root = ultron_core::config::project_root();
    ultron_core::config::load_dotenv(&root);
    if c.method == "GET" && body.is_some() {
        bail!("a GET takes no body");
    }
    let (status, bytes): (u16, Vec<u8>) = match c.portal.as_str() {
        "myntra" => {
            let portal = crate::run::myntra_portal(account).map_err(|e| anyhow::anyhow!("Myntra {account}: {e}"))?;
            let url = format!("{}{}", PORTALS[0].1, c.path);
            let v = portal
                .read_call(&c.method, &url, c.query.clone(), body)
                .map_err(|e| anyhow::anyhow!("Myntra {}: {e}", c.path))?;
            (200, serde_json::to_vec_pretty(&v)?)
        }
        "flipkart" => {
            let fk = ultron_portals::flipkart::FlipkartClient::live()?;
            fk.read_call(&c.method, &c.path, c.query.clone(), body.as_ref())
                .map_err(|e| anyhow::anyhow!("Flipkart {}: {e}", c.path))?
        }
        "omsguru" => {
            let client = crate::run::omsguru()?;
            let q: Vec<(&str, &str)> = c.query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let page = client
                .get(&format!("{}{}", PORTALS[2].1, c.path), &q, true)
                .map_err(|e| anyhow::anyhow!("OMSGuru {}: {e}", c.path))?;
            (200, page.body)
        }
        _ => unreachable!("checked"),
    };
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(out, &bytes).with_context(|| format!("write {}", out.display()))?;
    println!(
        "{}",
        json!({
            "portal": c.portal,
            "method": c.method,
            "path": c.path,
            "status": status,
            "bytes": bytes.len(),
            "out": out.display().to_string(),
        })
    );
    if status >= 400 {
        bail!("{} {} answered HTTP {status}", c.portal, c.path);
    }
    Ok(())
}

/// Where the answer goes by default: output/portal_call/answer.json.
pub fn default_out() -> PathBuf {
    PathBuf::from("output/portal_call/answer.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pass_and_changes_are_refused() {
        let ok = check("myntra", "get", "/api/boot/partners", &["reloaded=true".into()]).expect("get");
        assert_eq!(ok.query, vec![("reloaded".into(), "true".into())]);
        assert!(check("myntra", "POST", "/api/birbal/fetchListing", &[]).is_ok());
        assert!(
            check(
                "flipkart",
                "POST",
                "https://seller.flipkart.com/napi/listing/listingsStockCount",
                &[]
            )
            .is_ok()
        );
        // writes, other hosts and other methods
        assert!(check("flipkart", "POST", "/napi/listing/create-update-listings", &[]).is_err());
        assert!(check("omsguru", "GET", "/channel_companies/pushInventory/12", &[]).is_err());
        assert!(check("omsguru", "GET", "/orders/cancelOrder/12", &[]).is_err());
        assert!(check("myntra", "DELETE", "/api/x", &[]).is_err());
        assert!(check("myntra", "GET", "https://evil.example/api/x", &[]).is_err());
        assert!(check("myntra", "GET", "/api/x?a=1", &[]).is_err());
        assert!(check("myntra", "GET", "/api/../x", &[]).is_err());
        assert!(check("ajio", "GET", "/x", &[]).is_err());
        assert!(check("myntra", "GET", "/api/x", &["novalue".into()]).is_err());
    }
}
