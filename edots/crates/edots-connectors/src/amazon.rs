//! Amazon Seller (India) on the Selling Partner API: the worker gives an LWA access token (`x-amz-access-token`)
//! and the endpoint (EU region, which serves amazon.in); the seller id comes from the consent.

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use chrono::{Duration, Utc};
use edots_tools::{ToolOutput, args, schema};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::builtin::{Builtin, Env, authed, clip, info, json_of, one_line};
use crate::model::{Access, Connector, ToolInfo};

/// amazon.in
pub const MARKETPLACE: &str = "A21TJRUUN4KGV";
pub const ENDPOINT: &str = "https://sellingpartnerapi-eu.amazon.com";

pub struct Amazon;

#[derive(Deserialize, JsonSchema)]
pub struct OrdersArgs {
    /// Orders created on or after this day (YYYY-MM-DD). Default: yesterday.
    #[serde(default)]
    pub created_after: String,
    /// Orders changed on or after this day instead (YYYY-MM-DD).
    #[serde(default)]
    pub updated_after: String,
    /// Only these statuses, e.g. ["Unshipped", "Shipped", "Canceled"].
    #[serde(default)]
    pub statuses: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct OrderArgs {
    /// The Amazon order id, e.g. 408-1234567-1234567.
    pub order_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct InventoryArgs {
    /// Seller SKUs (up to 50); empty = the first page of all FBA inventory.
    #[serde(default)]
    pub skus: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ListingArgs {
    pub sku: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct PatchArgs {
    pub sku: String,
    /// The listing's product type, e.g. "DRESS" or "KURTA" (amazon_listing shows it).
    pub product_type: String,
    /// JSON Patch operations, e.g. [{"op": "replace", "path": "/attributes/purchasable_offer", "value": [...]}].
    pub patches: Vec<Value>,
}

fn day(s: &str) -> Result<String> {
    chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
        .map(|d| format!("{d}T00:00:00+05:30"))
        .map_err(|_| anyhow!("not a day: {s} (YYYY-MM-DD)"))
}

fn base(a: &Access) -> String {
    let u = a.url.trim_end_matches('/');
    if u.is_empty() {
        ENDPOINT.into()
    } else {
        u.into()
    }
}

fn seller(a: &Access, c: &Connector) -> Result<String> {
    a.config["selling_partner_id"]
        .as_str()
        .or(c.config["selling_partner_id"].as_str())
        .map(String::from)
        .ok_or_else(|| anyhow!("the Amazon connector has no seller id yet: connect it again"))
}

/// A short line per order.
pub fn order_lines(v: &Value) -> String {
    let orders = v["payload"]["Orders"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if orders.is_empty() {
        return "No orders.".into();
    }
    let mut out: Vec<String> = orders
        .iter()
        .map(|o| {
            format!(
                "- {} | {} | {} | {} {} | items {} | {}",
                o["AmazonOrderId"].as_str().unwrap_or(""),
                o["PurchaseDate"].as_str().unwrap_or(""),
                o["OrderStatus"].as_str().unwrap_or(""),
                o["OrderTotal"]["CurrencyCode"].as_str().unwrap_or(""),
                o["OrderTotal"]["Amount"].as_str().unwrap_or(""),
                o["NumberOfItemsShipped"].as_u64().unwrap_or(0)
                    + o["NumberOfItemsUnshipped"].as_u64().unwrap_or(0),
                o["FulfillmentChannel"].as_str().unwrap_or("")
            )
        })
        .collect();
    if v["payload"]["NextToken"].is_string() {
        out.push("(more orders: narrow the dates)".into());
    }
    out.join("\n")
}

#[async_trait]
impl Builtin for Amazon {
    fn tools(&self, _c: &Connector) -> Vec<ToolInfo> {
        vec![
            info(
                "amazon_orders",
                "Amazon.in orders in a date range: id, date, status, total, items, FBA/merchant.",
                schema::<OrdersArgs>(),
                true,
                false,
            ),
            info(
                "amazon_order_items",
                "The items of one Amazon order: SKU, ASIN, title, quantity, price.",
                schema::<OrderArgs>(),
                true,
                false,
            ),
            info(
                "amazon_inventory",
                "FBA inventory by SKU: fulfillable, inbound, reserved, unfulfillable.",
                schema::<InventoryArgs>(),
                true,
                false,
            ),
            info(
                "amazon_listing",
                "One SKU's listing: title, product type, status, price, issues.",
                schema::<ListingArgs>(),
                true,
                false,
            ),
            info(
                "amazon_listing_patch",
                "Change a listing (price, quantity, attributes) with JSON Patch. Always waits for the owner's Approve.",
                schema::<PatchArgs>(),
                false,
                true,
            ),
        ]
    }

    async fn call(
        &self,
        c: &Connector,
        a: &Access,
        tool: &str,
        v: Value,
        env: &Env<'_>,
    ) -> Result<ToolOutput> {
        let http = env.http;
        let b = base(a);
        match tool {
            "amazon_orders" => {
                let p: OrdersArgs = args(v)?;
                let mut q = vec![("MarketplaceIds", MARKETPLACE.to_string())];
                if !p.updated_after.is_empty() {
                    q.push(("LastUpdatedAfter", day(&p.updated_after)?));
                } else if !p.created_after.is_empty() {
                    q.push(("CreatedAfter", day(&p.created_after)?));
                } else {
                    q.push((
                        "CreatedAfter",
                        (Utc::now() - Duration::days(1))
                            .format("%Y-%m-%dT%H:%M:%SZ")
                            .to_string(),
                    ));
                }
                if !p.statuses.is_empty() {
                    q.push(("OrderStatuses", p.statuses.join(",")));
                }
                let r = json_of(
                    "Amazon orders",
                    authed(http.get(format!("{b}/orders/v0/orders")), a)
                        .query(&q)
                        .send()
                        .await?,
                )
                .await?;
                Ok(ToolOutput::text(order_lines(&r)))
            }
            "amazon_order_items" => {
                let id = one_line(&args::<OrderArgs>(v)?.order_id, "order_id")?;
                if !id.chars().all(|ch| ch.is_ascii_digit() || ch == '-') {
                    bail!("not an Amazon order id: {id}");
                }
                let r = json_of(
                    "Amazon order items",
                    authed(http.get(format!("{b}/orders/v0/orders/{id}/orderItems")), a)
                        .send()
                        .await?,
                )
                .await?;
                let items = r["payload"]["OrderItems"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let lines: Vec<String> = items
                    .iter()
                    .map(|i| {
                        format!(
                            "- {} | ASIN {} | {} | qty {} | {} {}",
                            i["SellerSKU"].as_str().unwrap_or(""),
                            i["ASIN"].as_str().unwrap_or(""),
                            i["Title"].as_str().unwrap_or(""),
                            i["QuantityOrdered"].as_u64().unwrap_or(0),
                            i["ItemPrice"]["CurrencyCode"].as_str().unwrap_or(""),
                            i["ItemPrice"]["Amount"].as_str().unwrap_or("")
                        )
                    })
                    .collect();
                Ok(ToolOutput::text(if lines.is_empty() {
                    "No items.".into()
                } else {
                    lines.join("\n")
                }))
            }
            "amazon_inventory" => {
                let p: InventoryArgs = args(v)?;
                let mut q = vec![
                    ("details", "true".to_string()),
                    ("granularityType", "Marketplace".into()),
                    ("granularityId", MARKETPLACE.into()),
                    ("marketplaceIds", MARKETPLACE.into()),
                ];
                if !p.skus.is_empty() {
                    q.push((
                        "sellerSkus",
                        p.skus
                            .iter()
                            .take(50)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(","),
                    ));
                }
                let r = json_of(
                    "Amazon inventory",
                    authed(http.get(format!("{b}/fba/inventory/v1/summaries")), a)
                        .query(&q)
                        .send()
                        .await?,
                )
                .await?;
                let rows = r["payload"]["inventorySummaries"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let lines: Vec<String> = rows.iter().map(|s| {
                    let d = &s["inventoryDetails"];
                    format!("- {} | ASIN {} | fulfillable {} | inbound {} | reserved {} | unfulfillable {} | total {}",
                        s["sellerSku"].as_str().unwrap_or(""), s["asin"].as_str().unwrap_or(""),
                        d["fulfillableQuantity"].as_u64().unwrap_or(0),
                        d["inboundWorkingQuantity"].as_u64().unwrap_or(0) + d["inboundShippedQuantity"].as_u64().unwrap_or(0) + d["inboundReceivingQuantity"].as_u64().unwrap_or(0),
                        d["reservedQuantity"]["totalReservedQuantity"].as_u64().unwrap_or(0),
                        d["unfulfillableQuantity"]["totalUnfulfillableQuantity"].as_u64().unwrap_or(0),
                        s["totalQuantity"].as_u64().unwrap_or(0))
                }).collect();
                Ok(ToolOutput::text(if lines.is_empty() {
                    "No FBA inventory.".into()
                } else {
                    lines.join("\n")
                }))
            }
            "amazon_listing" => {
                let sku = one_line(&args::<ListingArgs>(v)?.sku, "sku")?;
                let enc: String = url::form_urlencoded::byte_serialize(sku.as_bytes()).collect();
                let r = json_of(
                    "Amazon listing",
                    authed(
                        http.get(format!(
                            "{b}/listings/2021-08-01/items/{}/{enc}",
                            seller(a, c)?
                        )),
                        a,
                    )
                    .query(&[
                        ("marketplaceIds", MARKETPLACE),
                        (
                            "includedData",
                            "summaries,offers,fulfillmentAvailability,issues",
                        ),
                    ])
                    .send()
                    .await?,
                )
                .await?;
                Ok(ToolOutput::text(clip(
                    &serde_json::to_string_pretty(&r)?,
                    15_000,
                )))
            }
            "amazon_listing_patch" => {
                let p: PatchArgs = args(v)?;
                if p.patches.is_empty() {
                    bail!("no change given");
                }
                let sku = one_line(&p.sku, "sku")?;
                let enc: String = url::form_urlencoded::byte_serialize(sku.as_bytes()).collect();
                let r = json_of(
                    "Amazon listing",
                    authed(
                        http.patch(format!(
                            "{b}/listings/2021-08-01/items/{}/{enc}",
                            seller(a, c)?
                        )),
                        a,
                    )
                    .query(&[("marketplaceIds", MARKETPLACE)])
                    .json(&json!({"productType": p.product_type, "patches": p.patches}))
                    .send()
                    .await?,
                )
                .await?;
                Ok(ToolOutput::text(format!(
                    "Amazon answered {} for {sku} (submission {}); issues: {}",
                    r["status"].as_str().unwrap_or("?"),
                    r["submissionId"].as_str().unwrap_or("?"),
                    r["issues"]
                )))
            }
            _ => bail!("the Amazon connector has no tool {tool}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_text() {
        let v = json!({"payload": {"Orders": [{"AmazonOrderId": "408-1", "PurchaseDate": "2026-12-20", "OrderStatus": "Shipped",
            "OrderTotal": {"CurrencyCode": "INR", "Amount": "999.00"}, "NumberOfItemsShipped": 1, "FulfillmentChannel": "AFN"}],
            "NextToken": "x"}});
        let t = order_lines(&v);
        assert!(t.contains("408-1 | 2026-12-20 | Shipped | INR 999.00 | items 1 | AFN"));
        assert!(t.contains("more orders"));
        assert_eq!(day("2026-12-01").expect("ok"), "2026-12-01T00:00:00+05:30");
    }
}
