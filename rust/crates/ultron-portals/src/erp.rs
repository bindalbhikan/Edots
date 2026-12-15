//! DigiBizz ERP reports (Python: `ultron.workings.portals.erp.Erp`): the login (password AES-encrypted as the web
//! app does), then a report read whole through the report-preview API, its columns named from the report's own SQL.
//!
//! Runs on a [`wire::Session`]: live only with `ULTRON_RUST_LIVE=1`; dry run on a replay (tests/wire_parity.rs).

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use regex::Regex;
use serde_json::{Map, Value, json};
use ultron_core::wire::{self, Resp, Session, Wire};

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                      Chrome/141.0.0.0 Safari/537.36";
/// one request for the whole report, sorted, never pages (a paged read repeats and loses rows)
pub const TAKE_ALL: u64 = 1_000_000;
/// report answers whose row count and total disagree are asked again
pub const COUNT_TRIES: u64 = 4;
pub const GRN_REPORT: u32 = 58;
pub const DISPATCH_REPORT: u32 = 62;
/// key = IV of the web app's password encryption
const WEB_KEY: &[u8; 16] = b"8080808080808080";

/// view field -> header the SPF master expects
pub const GRN_HEADERS: [(&str, &str); 12] = [
    ("VOUCHER_NO", "Voucher No."),
    ("TRANS_DATE", "Voucher Date"),
    ("STOCK_TYPE", "Stock Type"),
    ("BARCODE", "Barcode"),
    ("SKU_CODE", "SKU Code"),
    ("BRAND_NAME", "Brand Name"),
    ("QTY_PIECES", "Qty (Pcs.)"),
    ("TRANS_REMARK", "Trans. Remarks"),
    ("ORDER_PORTAL_NAME", "Order Portal Name"),
    ("ORDER_TRACKING_ID", "Order Tracking Id"),
    ("ORDER_FIRM_NAME", "Order Firm Name"),
    ("ORDER_ITEM_ID", "Order Item Id"),
];
pub const DISPATCH_HEADERS: [(&str, &str); 8] = [
    ("VOUCHER_NO", "Voucher No."),
    ("TRANS_DATE", "Voucher Date"),
    ("ORDER_ID", "Order ID"),
    ("CREATED_BY", "Created By"),
    ("CREATED_DATE", "Created On"),
    ("SKU_CODE", "SKU Code"),
    ("ORDER_PORTAL_NAME", "Order Portal Name"),
    ("BARCODE", "Barcode"),
];

static ALIAS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?:ISNULL\(\s*"?(\w+)"?\s*,[^)]*\)|convert\(\s*date\s*,\s*"?(\w+)"?\s*\)|sum\(\s*"?(\w+)"?\s*\)|"?(\w+)"?)\s+AS\s+(column_\w+)"#,
    )
    .expect("alias regex")
});
static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}").expect("iso regex"));

#[derive(Debug, thiserror::Error)]
pub enum ErpError {
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

type Result<T> = std::result::Result<T, ErpError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(ErpError::Failed(msg.into()))
}

/// The ERP's address and the company the token is for (settings, never in the repo).
#[derive(Clone, Debug, Default)]
pub struct ErpIds {
    /// ERP_API_URL, ending in /api
    pub api: String,
    pub company_id: i64,
    pub company_year_id: i64,
    pub branch_id: i64,
}

impl ErpIds {
    pub fn from_env() -> anyhow::Result<Self> {
        use ultron_core::config::required;
        let num = |n: &str| -> anyhow::Result<i64> { Ok(required(n)?.trim().parse()?) };
        Ok(Self {
            api: required("ERP_API_URL")?.trim_end_matches('/').to_string(),
            company_id: num("ERP_COMPANY_ID")?,
            company_year_id: num("ERP_COMPANY_YEAR_ID")?,
            branch_id: num("ERP_BRANCH_ID")?,
        })
    }
}

/// The password as the web app sends it: AES-128-CBC, PKCS7, key = IV = WEB_KEY, base64.
pub fn web_encrypt(password: &str) -> String {
    let data = password.as_bytes();
    let mut buf = vec![0u8; (data.len() / 16 + 1) * 16];
    let enc = cbc::Encryptor::<aes::Aes128>::new(WEB_KEY.into(), WEB_KEY.into());
    let out = enc
        .encrypt_padded_b2b::<Pkcs7>(data, &mut buf)
        .map(<[u8]>::to_vec)
        .unwrap_or_default();
    wire::base64(&out)
}

pub struct Erp {
    pub s: Session,
    pub ids: ErpIds,
    body: Value,
    pub timeout: Duration,
    pub user_id: Value,
}

fn json_of(r: &Resp) -> Value {
    serde_json::from_slice(&r.body).unwrap_or(Value::Null)
}

/// Python's `json.dumps` of plain values (", " and ": " between items).
fn py_dumps(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(py_dumps).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", Value::String(k.clone()), py_dumps(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => other.to_string(),
    }
}

impl Erp {
    pub fn new(wire: Arc<dyn Wire>, username: &str, password: &str, user_token: &str, ids: ErpIds) -> Self {
        let s = Session::new(wire, Duration::from_secs(300));
        s.set_header("user-agent", UA);
        let body = json!({"Username": username, "Password": web_encrypt(password), "UserToken": user_token});
        Self {
            s,
            ids,
            body,
            timeout: Duration::from_secs(300),
            user_id: Value::Null,
        }
    }

    /// The live client from ERP_USERNAME / ERP_PASSWORD / ERP_USER_TOKEN; refuses every send unless
    /// `ULTRON_RUST_LIVE=1`.
    pub fn live() -> anyhow::Result<Self> {
        use ultron_core::config::env;
        let (user, pass) = (env("ERP_USERNAME", ""), env("ERP_PASSWORD", ""));
        if user.is_empty() || pass.is_empty() {
            anyhow::bail!("ERP_USERNAME / ERP_PASSWORD not set");
        }
        Ok(Self::new(
            Arc::new(wire::Live::new()?),
            &user,
            &pass,
            &env("ERP_USER_TOKEN", ""),
            ErpIds::from_env()?,
        ))
    }

    pub fn login(&mut self) -> Result<()> {
        let api = self.ids.api.clone();
        let j = json_of(
            &self
                .s
                .post(&format!("{api}/Login/Login"))
                .json(self.body.clone())
                .timeout(Duration::from_secs(60))
                .send()?,
        );
        if j.get("IsAuthSuccessful").and_then(Value::as_bool) != Some(true) {
            let why = j
                .get("ErrorMessage")
                .map_or("None".into(), |v| v.as_str().map_or(v.to_string(), String::from));
            return fail(format!("ERP login failed: {why}"));
        }
        if j.get("isReqOtpVerification")
            .is_some_and(|v| v.as_bool().unwrap_or(!v.is_null()))
        {
            return fail("ERP login now asks for an OTP - the bot cannot answer it");
        }
        self.user_id = j["userId"].clone();
        self.s.set_header(
            "authorization",
            &format!("Bearer {}", j["Token"].as_str().unwrap_or_default()),
        );
        let company = json!([
            {"key": "companyId", "value": self.ids.company_id},
            {"key": "companyYearId", "value": self.ids.company_year_id},
            {"key": "officeBranchId", "value": self.ids.branch_id},
        ]);
        let t = json_of(
            &self
                .s
                .post(&format!("{api}/Login/RefreshToken"))
                .json(company)
                .timeout(Duration::from_secs(60))
                .send()?,
        );
        self.s.set_header(
            "authorization",
            &format!("Bearer {}", t["Token"].as_str().unwrap_or_default()),
        );
        let token = j["UserToken"]
            .as_str()
            .filter(|t| !t.is_empty())
            .unwrap_or(self.body["UserToken"].as_str().unwrap_or_default());
        self.s.set_header("usertoken", token);
        self.s.set_header("x-requested-with", "XMLHttpRequest");
        eprintln!("Logged in to DigiBizz ERP");
        Ok(())
    }

    /// column alias -> view field, from the report's own SQL, in the SQL's order.
    fn fields(&self, report_id: u32) -> Result<Vec<(String, String)>> {
        let v = json_of(
            &self
                .s
                .get(&format!("{}/TblRptReports/GetSingleReportPreviewBE", self.ids.api))
                .query(&[("reportId", &report_id.to_string())])
                .timeout(Duration::from_secs(60))
                .send()?,
        );
        let sql = v["objBE"]["sqlQueryData"].as_str().unwrap_or_default();
        let inner = sql.find("FROM (").map_or(sql, |i| &sql[i + 6..]);
        let mut found: Vec<(String, String)> = vec![];
        for m in ALIAS.captures_iter(inner) {
            let field = (1..=4)
                .find_map(|i| m.get(i))
                .map(|g| g.as_str().to_uppercase())
                .unwrap_or_default();
            let col = m[5].to_string();
            match found.iter_mut().find(|(c, _)| *c == col) {
                Some(p) => p.1 = field,
                None => found.push((col, field)),
            }
        }
        if found.is_empty() {
            return fail(format!("ERP report {report_id}: could not read its column list"));
        }
        Ok(found)
    }

    /// Every row of a report keyed by the master's header names; `where`: (view field, operator, value), all hold.
    /// A date-time text comes as "YYYY-MM-DDTHH:MM:SS" (Python: a datetime).
    pub fn report(
        &self,
        report_id: u32,
        headers: &[(&str, &str)],
        filter: &[(&str, &str, &str)],
    ) -> Result<Vec<Map<String, Value>>> {
        let alias = self.fields(report_id)?;
        let missing: Vec<&str> = headers
            .iter()
            .map(|(f, _)| *f)
            .filter(|f| !alias.iter().any(|(_, a)| a == f))
            .collect();
        if !missing.is_empty() {
            let list = missing.iter().map(|m| format!("'{m}'")).collect::<Vec<_>>().join(", ");
            return fail(format!("ERP report {report_id} no longer has fields [{list}]"));
        }
        // written by hand: the keys in Python's order (selector, desc), which a JSON map would sort
        let sort = format!(
            "[{}]",
            alias
                .iter()
                .map(|(c, _)| format!("{{\"selector\": {}, \"desc\": false}}", Value::String(c.clone())))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let mut q: Vec<(String, String)> = vec![
            ("reportId".into(), report_id.to_string()),
            (
                "userId".into(),
                self.user_id.as_str().map_or(self.user_id.to_string(), String::from),
            ),
            ("runtimeParamJSON".into(), "[]".into()),
            ("skip".into(), "0".into()),
            ("take".into(), TAKE_ALL.to_string()),
            ("requireTotalCount".into(), "true".into()),
            ("sort".into(), sort),
        ];
        if !filter.is_empty() {
            let column = |f: &str| {
                alias
                    .iter()
                    .rev()
                    .find(|(_, a)| a == f)
                    .map(|(c, _)| c.clone())
                    .unwrap_or_default()
            };
            let parts: Vec<Value> = filter.iter().map(|(f, op, v)| json!([column(f), op, v])).collect();
            let f = if parts.len() == 1 {
                parts[0].clone()
            } else {
                Value::Array(parts.into_iter().flat_map(|p| [json!("and"), p]).skip(1).collect())
            };
            q.push(("filter".into(), py_dumps(&f)));
        }
        let mut data = vec![];
        for n in 1..=COUNT_TRIES {
            let r = self
                .s
                .get(&format!("{}/TblRptReports/GetReportPreviewDataSource", self.ids.api))
                .query_owned(q.clone())
                .timeout(self.timeout)
                .send()?;
            if r.status != 200 {
                return fail(format!("ERP report {report_id}: HTTP {}", r.status));
            }
            let v = json_of(&r);
            let (Some(rows), Some(total)) = (
                v.get("data").and_then(Value::as_array),
                v.get("totalCount").and_then(Value::as_u64),
            ) else {
                return fail(format!("ERP report {report_id}: no data in its answer"));
            };
            if rows.len() as u64 == total {
                data = rows.clone();
                break;
            }
            let msg = format!("ERP report {report_id}: {} rows came of {total}", rows.len());
            if n == COUNT_TRIES {
                return fail(format!("{msg} ({COUNT_TRIES} tries)"));
            }
            eprintln!("ERP count check failed: {msg} (data changing?) (attempt {n})");
            self.s.sleep(Duration::from_secs(5 * n));
        }
        let wanted: BTreeMap<&str, &str> = headers.iter().copied().collect();
        let rows: Vec<Map<String, Value>> = data
            .iter()
            .map(|rec| {
                let mut row = Map::new();
                for (col, field) in &alias {
                    if let Some(h) = wanted.get(field.as_str()) {
                        let mut val = rec.get(col).cloned().unwrap_or(Value::Null);
                        if let Some(t) = val.as_str().filter(|t| ISO.is_match(t)) {
                            val = Value::String(t[..19].to_string());
                        }
                        row.insert((*h).to_string(), val);
                    }
                }
                row
            })
            .collect();
        eprintln!("ERP report {report_id}: {} rows", rows.len());
        Ok(rows)
    }

    pub fn grn(&self) -> Result<Vec<Map<String, Value>>> {
        self.report(GRN_REPORT, &GRN_HEADERS, &[])
    }

    pub fn dispatch(&self) -> Result<Vec<Map<String, Value>>> {
        self.report(DISPATCH_REPORT, &DISPATCH_HEADERS, &[])
    }

    /// Packing-report lines of one portal (e.g. MYNTRA) from `since` (YYYY-MM-DD).
    pub fn packed(&self, portal: &str, since: chrono::NaiveDate) -> Result<Vec<Map<String, Value>>> {
        let from = format!("{}T00:00:00", since.format("%Y-%m-%d"));
        let portal = portal.to_uppercase();
        self.report(
            DISPATCH_REPORT,
            &DISPATCH_HEADERS,
            &[("TRANS_DATE", ">=", &from), ("ORDER_PORTAL_NAME", "=", &portal)],
        )
    }
}
