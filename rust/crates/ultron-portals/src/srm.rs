//! Reliance SRM statement of accounts (Python: `ultron.workings.portals.srm.Srm`): the SAP BSP login on retsrm,
//! the hand-over to srm-rrscm, the ledger lines.
//!
//! Runs on a [`wire::Session`]: live only with `ULTRON_RUST_LIVE=1`; dry run on a replay (tests/wire_parity.rs).

use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Value, json};
use ultron_core::wire::{self, Session, Wire};

use crate::util::{Fields, check_text_rows, head, html_unescape, json_of, text_of};

pub const PORTAL: &str = "https://retsrm.ril.com/sap/bc/bsp/sap/zsrm_portal/Dashboard.htm?ClearMsg=X";
pub const RRSCM: &str = "https://srm-rrscm.ril.com";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                      Chrome/141.0.0.0 Safari/537.36";
/// Reliance Retail Limited
pub const COMPANY_CODE: &str = "9008";

/// PAYMENT.xlsx header -> SRM item field (the shape of the old manual ledger export)
pub const PAYMENT_COLUMNS: [(&str, &str); 14] = [
    ("DT", "DOC_TYPE"),
    ("REFERENCE", "REF_DOC_NO_LONG"),
    ("VENDORCODE", "VENDOR"),
    ("DOCDATE", "DOC_DATE"),
    ("DOCNO", "DOC_NO"),
    ("PONO", "EBELN"),
    ("FISCALYEAR", "FISC_YEAR"),
    ("AMOUNT", "amount"),
    ("DUEDATE", "due_date"),
    ("CLEARINGDOC", "CLR_DOC_NO"),
    ("CLEARINGDOCUMENTDATE", "CLEAR_DATE"),
    ("TEXT", "ITEM_TEXT"),
    ("TYPE", "type"),
    ("INVOICE REFERENCE NUMBER", "INV_REF"),
];

#[derive(Debug, thiserror::Error)]
pub enum SrmError {
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Wire(#[from] anyhow::Error),
}

type Result<T> = std::result::Result<T, SrmError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(SrmError::Failed(msg.into()))
}

fn re(p: &str) -> Result<Regex> {
    Regex::new(p).map_err(|e| SrmError::Wire(e.into()))
}

pub struct Srm {
    pub s: Session,
    user: String,
    password: String,
    pub timeout: Duration,
    pub token: String,
}

impl Srm {
    pub fn new(wire: Arc<dyn Wire>, user: &str, password: &str) -> Self {
        let s = Session::new(wire, Duration::from_secs(300));
        s.set_header("user-agent", UA);
        Self {
            s,
            user: user.into(),
            password: password.into(),
            timeout: Duration::from_secs(300),
            token: String::new(),
        }
    }

    /// The live client; refuses every send unless `ULTRON_RUST_LIVE=1`.
    pub fn live(user: &str, password: &str) -> anyhow::Result<Self> {
        Ok(Self::new(Arc::new(wire::Live::new()?), user, password))
    }

    fn inputs(form: &str) -> Result<Fields> {
        let input = re(r#"<input[^>]*name="([^"]+)"[^>]*value\s*=\s*"([^"]*)""#)?;
        let mut f = Fields::default();
        for c in input.captures_iter(form) {
            f.put(&c[1], &html_unescape(&c[2]));
        }
        Ok(f)
    }

    pub fn login(&mut self) -> Result<()> {
        let t = Duration::from_secs(60);
        self.s.set_cookie("Active", "true", "retsrm.ril.com");
        let r = self.s.get(PORTAL).timeout(t).send()?;
        let page = r.text();
        let Some(form) = re(r"(?is)<form[^>]*>.*?</form>")?.find(&page) else {
            return fail("SRM login page not found");
        };
        let form = form.as_str();
        let mut fields = Self::inputs(form)?;
        for (k, v) in [
            ("sap-user", self.user.as_str()),
            ("sap-password", self.password.as_str()),
            ("sap-system-login", "onLogin"),
            ("sap-system-login-oninputprocessing", "onLogin"),
            ("sap-language", "EN"),
        ] {
            fields.put(k, v);
        }
        fields.set_default("sap-client", "421");
        let action = re(r#"action="([^"]*)""#)?.captures(form).map(|c| c[1].to_string());
        let target = action.map_or(r.url.clone(), |a| wire::join(&r.url, &a));
        let dash = self.s.post(&target).form_owned(fields.0).timeout(t).send()?;
        let dash_text = dash.text();
        if !dash_text.contains("Welcome") {
            let stripped = re(r"(?s)<script.*?</script>|<[^>]+>")?
                .replace_all(&dash_text, " ")
                .to_string();
            let msg = re(r"\s+")?.replace_all(&stripped, " ").to_string();
            return fail(format!(
                "SRM login failed: {}",
                msg.chars().take(200).collect::<String>()
            ));
        }
        let Some(page) = re(r#"(?s)<form id="myform".*?</form>"#)?.find(&dash_text) else {
            return fail("SRM dashboard form not found");
        };
        let mut data = Self::inputs(page.as_str())?;
        data.put("OnInputProcessing", "SoaOpenSrcClick");
        data.put("ActionFlag", "");
        let soa = self.s.post(&dash.url).form_owned(data.0).timeout(t).send()?;
        let hay = format!("{} {}", soa.url, soa.text());
        let Some(link) = re(r#"https://srm-rrscm\.ril\.com/[^"' ]*sap-params=([^&"' ]+)"#)?.captures(&hay) else {
            return fail("SRM did not hand over to the statement-of-accounts portal");
        };
        let auth_text = percent_encoding::percent_decode_str(&html_unescape(&link[1]))
            .decode_utf8_lossy()
            .into_owned();
        let auth = json_of(
            &self
                .s
                .post(&format!("{RRSCM}/srm/uaa/api/v1/authenticate"))
                .json(json!({"authText": auth_text}))
                .timeout(t)
                .headers(
                    &self
                        .headers(&soa.url)
                        .iter()
                        .map(|(k, v)| (*k, v.as_str()))
                        .collect::<Vec<_>>(),
                )
                .send()?,
        );
        let token = text_of(&auth["token"]);
        if token.is_empty() {
            let why = auth.get("message").map_or("None".into(), text_of);
            return fail(format!("SRM authenticate failed: {why}"));
        }
        self.token = token;
        eprintln!("Logged in to Reliance SRM (vendor {})", text_of(&auth["vendorId"]));
        Ok(())
    }

    fn headers(&self, referer: &str) -> Vec<(&'static str, String)> {
        let mut h = vec![
            ("origin", RRSCM.to_string()),
            ("referer", referer.to_string()),
            ("accept", "application/json, text/plain, */*".to_string()),
        ];
        if !self.token.is_empty() {
            h.push(("authorization", format!("Bearer {}", self.token)));
        }
        h
    }

    /// The ledger lines (T_ITEMS) of the window.
    pub fn statement(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<Value>> {
        let h = self.headers(&format!("{RRSCM}/reports/statement-of-accounts"));
        let r = self
            .s
            .post(&format!("{RRSCM}/srm/rdl/api/v1/report/statement-off-acc/fetch"))
            .json(
                json!({"companyCode": COMPANY_CODE, "fromDate": start.format("%Y%m%d").to_string(),
                         "toDate": end.format("%Y%m%d").to_string()}),
            )
            .timeout(self.timeout)
            .headers(&h.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>())
            .send()?;
        if r.status != 200 {
            return fail(format!("SRM statement failed: HTTP {} {}", r.status, head(&r, 200)));
        }
        let items = json_of(&r)["param"]["T_ITEMS"].as_array().cloned().unwrap_or_default();
        let date = Some(r"^\d{2}\.\d{2}\.\d{4}$");
        let fields = [
            ("DOC_TYPE", None),
            ("REF_DOC_NO_LONG", None),
            ("VENDOR", None),
            ("DOC_DATE", date),
            ("DOC_NO", None),
            ("EBELN", None),
            ("FISC_YEAR", None),
            ("amount", Some(r"^-?\d+(\.\d+)?$")),
            ("due_date", None),
            ("CLR_DOC_NO", None),
            ("ITEM_TEXT", None),
            ("type", None),
            ("INV_REF", None),
        ];
        check_text_rows(&items, &fields, "SRM ledger line", "DOC_NO").map_err(SrmError::Failed)?;
        eprintln!("SRM statement {start}..{end}: {} ledger lines", items.len());
        Ok(items)
    }
}

/// SRM items in the PAYMENT.xlsx layout the master reads.
pub fn payment_rows(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|item| {
            Value::Object(
                PAYMENT_COLUMNS
                    .iter()
                    .map(|(c, f)| ((*c).to_string(), item.get(*f).cloned().unwrap_or(Value::Null)))
                    .collect(),
            )
        })
        .collect()
}
