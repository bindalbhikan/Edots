//! Shopify stores on the Admin GraphQL API: the worker gives the store's GraphQL address and its offline access
//! token (`X-Shopify-Access-Token`), saved when the owner installed eDots on the store.

use anyhow::{Result, bail};
use async_trait::async_trait;
use edots_tools::{ToolOutput, args, schema};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::builtin::{Builtin, Env, authed, clip, info, json_of};
use crate::model::{Access, Connector, ToolInfo};

pub const API_VERSION: &str = "2025-10";

pub struct Shopify;

#[derive(Deserialize, JsonSchema)]
pub struct QueryArgs {
    /// A GraphQL query (for shopify_mutation: a mutation).
    pub query: String,
    #[serde(default)]
    pub variables: Value,
}

#[derive(Deserialize, JsonSchema)]
pub struct ListArgs {
    /// How many (1 to 100, default 20).
    #[serde(default)]
    pub first: Option<u32>,
    /// Shopify search syntax, e.g. "created_at:>2026-12-01 financial_status:paid" or "title:kurta".
    #[serde(default)]
    pub query: String,
}

/// True when a GraphQL document holds a mutation (outside strings and comments).
pub fn is_mutation(doc: &str) -> bool {
    let mut words = String::new();
    let mut in_str = false;
    let mut comment = false;
    let mut prev = ' ';
    for ch in doc.chars() {
        if comment {
            if ch == '\n' {
                comment = false;
            }
            continue;
        }
        if in_str {
            if ch == '"' && prev != '\\' {
                in_str = false;
            }
            prev = ch;
            continue;
        }
        match ch {
            '#' => comment = true,
            '"' => in_str = true,
            c if c.is_alphanumeric() || c == '_' => words.push(c),
            _ => words.push(' '),
        }
        prev = ch;
    }
    words
        .split_whitespace()
        .any(|w| w == "mutation" || w == "subscription")
}

fn endpoint(a: &Access, c: &Connector) -> Result<String> {
    if !a.url.is_empty() {
        return Ok(a.url.clone());
    }
    match c.config["shop"].as_str() {
        Some(shop) => Ok(format!(
            "https://{shop}/admin/api/{API_VERSION}/graphql.json"
        )),
        None => bail!("the Shopify connector has no store yet: connect it again"),
    }
}

async fn gql(
    env: &Env<'_>,
    a: &Access,
    c: &Connector,
    query: &str,
    variables: Value,
) -> Result<Value> {
    let r = json_of(
        "Shopify",
        authed(env.http.post(endpoint(a, c)?), a)
            .json(&json!({"query": query, "variables": if variables.is_null() { json!({}) } else { variables }}))
            .send()
            .await?,
    )
    .await?;
    if let Some(e) = r["errors"].as_array().filter(|e| !e.is_empty()) {
        bail!("Shopify: {}", e[0]["message"].as_str().unwrap_or("error"));
    }
    Ok(r["data"].clone())
}

const ORDERS: &str = "query($first:Int!,$query:String){orders(first:$first,query:$query,sortKey:CREATED_AT,reverse:true){nodes{name createdAt displayFinancialStatus displayFulfillmentStatus totalPriceSet{shopMoney{amount currencyCode}} lineItems(first:10){nodes{sku title quantity}}}}}";
const PRODUCTS: &str = "query($first:Int!,$query:String){products(first:$first,query:$query,sortKey:UPDATED_AT,reverse:true){nodes{id title status handle totalInventory variants(first:20){nodes{sku price inventoryQuantity}}}}}";

#[async_trait]
impl Builtin for Shopify {
    fn tools(&self, _c: &Connector) -> Vec<ToolInfo> {
        vec![
            info(
                "shopify_orders",
                "The store's newest orders: number, date, payment and fulfilment status, total, items.",
                schema::<ListArgs>(),
                true,
                false,
            ),
            info(
                "shopify_products",
                "The store's products: title, status, inventory, variants (SKU, price, stock).",
                schema::<ListArgs>(),
                true,
                false,
            ),
            info(
                "shopify_query",
                "Any read-only Admin GraphQL query (a mutation is refused; use shopify_mutation).",
                schema::<QueryArgs>(),
                true,
                false,
            ),
            info(
                "shopify_mutation",
                "An Admin GraphQL mutation (products, inventory, orders). Always waits for the owner's Approve.",
                schema::<QueryArgs>(),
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
        let out = match tool {
            "shopify_orders" | "shopify_products" => {
                let p: ListArgs = args(v)?;
                let q = if tool == "shopify_orders" {
                    ORDERS
                } else {
                    PRODUCTS
                };
                let vars = json!({"first": p.first.unwrap_or(20).clamp(1, 100),
                                  "query": if p.query.is_empty() { Value::Null } else { json!(p.query) }});
                gql(env, a, c, q, vars).await?
            }
            "shopify_query" => {
                let p: QueryArgs = args(v)?;
                if is_mutation(&p.query) {
                    bail!("shopify_query only reads: use shopify_mutation for a change");
                }
                gql(env, a, c, &p.query, p.variables).await?
            }
            "shopify_mutation" => {
                let p: QueryArgs = args(v)?;
                if !is_mutation(&p.query) {
                    bail!("not a mutation: use shopify_query to read");
                }
                gql(env, a, c, &p.query, p.variables).await?
            }
            _ => bail!("the Shopify connector has no tool {tool}"),
        };
        Ok(ToolOutput::text(clip(
            &serde_json::to_string_pretty(&out)?,
            20_000,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutations() {
        assert!(is_mutation(
            "mutation { productUpdate(input:{}) { userErrors { message } } }"
        ));
        assert!(!is_mutation(
            "{ products(first: 1, query: \"title:mutation\") { nodes { id } } }"
        ));
        assert!(!is_mutation("# mutation here\n{ shop { name } }"));
        assert!(!is_mutation(ORDERS));
    }
}
