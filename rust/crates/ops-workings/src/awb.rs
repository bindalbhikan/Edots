//! The AWB tracker's rules (awb_tracker/models.py and attribution.py): courier wording onto a status bucket, the
//! direction of travel, the summary a finished track gets, and who caused a cancel, RTO or failed delivery.
//!
//! Only the rules: fetching scans from the couriers stays in Python. AJIO TAT, AJIO SPF pickups and Myntra SPF
//! tickets all lean on these, so they are tested against the Python ones on made-up courier wording.

use std::sync::LazyLock;

use regex::Regex;

pub const PENDING: &str = "PENDING";
pub const PICKED_UP: &str = "PICKED_UP";
pub const IN_TRANSIT: &str = "IN_TRANSIT";
pub const OUT_FOR_PICKUP: &str = "OUT_FOR_PICKUP";
pub const OUT_FOR_DELIVERY: &str = "OUT_FOR_DELIVERY";
pub const DELIVERED: &str = "DELIVERED";
pub const UNDELIVERED: &str = "UNDELIVERED";
pub const PICKUP_FAILED: &str = "PICKUP_FAILED";
pub const RTO: &str = "RTO";
pub const CANCELLED: &str = "CANCELLED";
pub const LOST: &str = "LOST";
pub const UNKNOWN: &str = "UNKNOWN";
pub const FORWARD: &str = "FORWARD";
pub const RETURN: &str = "RETURN";
pub const RETURN_DELIVERED: &str = "RETURN_DELIVERED";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("awb_tracker pattern")
}

// `rto(?=...)` in Python: the regex crate has no lookahead, and for a yes/no search the plain group is the same.
static RETURN_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\brvp|\brto\b|rto(?:cancel|deliver|initiat|confirm|marked|scan)|shipmentrto|marked rto|\brp\b|\brpcancel|reverse|return|pick ?up (from|at) customer|customer pick ?up|back to (origin|seller|shipper)",
    )
});
static RETURN_AWB: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^R\d{6,}"));
static ETA_NOISE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(will be|to be|expected|estimated|scheduled|promised|due|by)\s+(to\s+)?deliver(ed|y)?\b|deliver(y|ed)\s+(by|on|expected|scheduled)\b",
    )
});
static CAMEL: LazyLock<Regex> = LazyLock::new(|| re(r"[a-z][A-Z]"));
static DASHES: LazyLock<Regex> = LazyLock::new(|| re(r"[_\-]+"));
static DELIVER: LazyLock<Regex> = LazyLock::new(|| re(r"deliver(ed|y done)"));
static DELIVER_OTHER: LazyLock<Regex> = LazyLock::new(|| re(r"shipment delivered|\bdlvd\b"));

/// models.py `_STATUS_RULES`, most specific first. The DELIVERED rule has a lookbehind, so it is its own step.
static RULES: LazyLock<Vec<(Option<Regex>, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Some(re(
                r"\brto\b|rto(?:confirm|initiat|deliver|marked|scan|receiv)|shipmentrto|marked rto|return to origin|returned to (origin|seller|shipper)|rvp\s*delivered",
            )),
            RTO,
        ),
        (Some(re(r"cancel")), CANCELLED),
        (Some(re(r"\blost\b|damage[d]?\b|destroy")), LOST),
        (
            Some(re(
                r"pick ?up (unsuccessful|failed|not done|not attempted|rejected)|unsuccessful pick ?up|notpicked|not picked|qc ?fail|failed the qua",
            )),
            PICKUP_FAILED,
        ),
        (
            Some(re(
                r"undelivered|not delivered|delivery (failed|attempt)|failed attempt|unsuccessful delivery|customer (not available|unavailable|rejected)|refused|rejected|\bnsl\b",
            )),
            UNDELIVERED,
        ),
        (
            Some(re(r"out ?for ?pick ?up|outforpickup|pickup scheduled|agent assigned")),
            OUT_FOR_PICKUP,
        ),
        (
            Some(re(
                r"out for delivery|ofd\b|outfordelivery|reaching you|near you|arriving today|with delivery agent",
            )),
            OUT_FOR_DELIVERY,
        ),
        (None, DELIVERED),
        (
            Some(re(
                r"in ?transit|dispatched|received at|returnreceived|return received|reached|left |bagged|connected|shipped|forwarded|arrived|departed|inscan|in scan|misroute|detained|held (at|by)",
            )),
            IN_TRANSIT,
        ),
        (
            Some(re(r"picked ?up|pick ?up done|pick ?done|pickup from|collected")),
            PICKED_UP,
        ),
        (
            Some(re(
                r"pending|manifest|data received|shipment created|order (confirmed|placed|received)|ready for pickup|pick ?up requested|awaiting|reschedul|reattempt|soft ?data",
            )),
            PENDING,
        ),
    ]
});

/// `(?<!un)deliver(ed|y done)|shipment delivered|\bdlvd\b`.
fn delivered(blob: &str) -> bool {
    DELIVER.find_iter(blob).any(|m| !blob[..m.start()].ends_with("un")) || DELIVER_OTHER.is_match(blob)
}

/// models.py `_spaced`: "PickDone" -> "Pick Done", "IN_TRANSIT" -> "IN TRANSIT".
fn spaced(text: &str) -> String {
    let split = CAMEL.replace_all(text, |c: &regex::Captures| {
        let pair = &c[0];
        format!("{} {}", &pair[..1], &pair[1..])
    });
    DASHES.replace_all(&split, " ").into_owned()
}

/// models.py `classify`: the first text that any rule matches decides; each text is tried as written, then spaced.
pub fn classify(texts: &[&str]) -> &'static str {
    for text in texts.iter().filter(|t| !t.is_empty()) {
        let split = spaced(text);
        let variants: &[&str] = if split == *text { &[text] } else { &[text, &split] };
        for variant in variants {
            let blob = ETA_NOISE.replace_all(&variant.to_lowercase(), " ").into_owned();
            if blob.trim().is_empty() {
                continue;
            }
            for (pattern, bucket) in RULES.iter() {
                let hit = match pattern {
                    Some(p) => p.is_match(&blob),
                    None => delivered(&blob),
                };
                if hit {
                    return bucket;
                }
            }
        }
    }
    UNKNOWN
}

/// models.py `detect_flow`: RETURN when the AWB looks like a return AWB or any text reads like a return leg.
pub fn detect_flow(awb: &str, texts: &[&str]) -> &'static str {
    if !awb.is_empty() && RETURN_AWB.is_match(awb.trim()) {
        return RETURN;
    }
    if texts.iter().any(|t| !t.is_empty() && RETURN_TEXT.is_match(t)) {
        return RETURN;
    }
    FORWARD
}

/// models.py `apply_flow`: a progress state on the return leg gets a RETURN_ prefix.
pub fn apply_flow(status: &str, flow: &str) -> String {
    if flow == RETURN && [PENDING, PICKED_UP, IN_TRANSIT, OUT_FOR_DELIVERY, DELIVERED].contains(&status) {
        format!("RETURN_{status}")
    } else {
        status.to_string()
    }
}

/// One scan in a shipment's history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Event {
    pub timestamp: String,
    pub status: String,
    pub location: String,
    pub remark: String,
}

/// models.py `TrackResult` (all but `fetched_at` and `raw`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub awb: String,
    pub partner: String,
    pub ok: bool,
    pub status: String,
    pub status_raw: String,
    pub status_detail: String,
    pub current_location: String,
    pub last_update: String,
    pub expected_delivery: String,
    pub delivered_on: String,
    pub origin: String,
    pub destination: String,
    pub reference_no: String,
    pub flow: String,
    pub cancelled_by: String,
    pub cancel_reason: String,
    pub error: String,
    pub events: Vec<Event>,
}

fn fill(slot: &mut String, value: &str) {
    if slot.is_empty() {
        *slot = value.to_string();
    }
}

impl Track {
    /// models.py `TrackResult.finalize`: sort the scans and fill status, place, direction, delivery day and party.
    pub fn finalize(&mut self) {
        self.events.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        if let Some(latest) = self.events.last().cloned() {
            fill(&mut self.last_update, &latest.timestamp);
            fill(&mut self.current_location, &latest.location);
            fill(&mut self.status_raw, &latest.status);
            let detail = if latest.remark.is_empty() {
                &latest.status
            } else {
                &latest.remark
            };
            fill(&mut self.status_detail, detail);
        }
        if self.status == UNKNOWN {
            self.status = classify(&[&self.status_raw, &self.status_detail]).to_string();
        }
        if self.status == UNKNOWN && self.ok {
            for ev in self.events.iter().rev() {
                self.status = classify(&[&ev.status, &ev.remark]).to_string();
                if self.status != UNKNOWN {
                    break;
                }
            }
        }
        if self.flow.is_empty() {
            let mut texts: Vec<&str> = vec![&self.status_raw, &self.status_detail, &self.reference_no];
            texts.extend(self.events.iter().map(|e| e.status.as_str()));
            texts.extend(self.events.iter().map(|e| e.remark.as_str()));
            texts.extend(self.events.iter().map(|e| e.location.as_str()));
            self.flow = detect_flow(&self.awb, &texts).to_string();
        }
        self.status = apply_flow(&self.status, &self.flow);
        if (self.status == DELIVERED || self.status == RETURN_DELIVERED)
            && self.delivered_on.is_empty()
            && let Some(ev) = self
                .events
                .iter()
                .rev()
                .find(|e| classify(&[&e.status, &e.remark]) == DELIVERED)
        {
            self.delivered_on = ev.timestamp.clone();
        }
        if self.cancelled_by.is_empty() {
            let (party, evidence) = attribute(self);
            self.cancelled_by = party.to_string();
            fill(&mut self.cancel_reason, &evidence);
        }
    }
}

const SELLER_BRANDS: &str = "ajio|myntra|flipkart|amazon|meesho|nykaa|snapdeal|tatacliq|tata cliq|shopsy|jiomart|firstcry|lenskart|bigbasket|blinkit|zepto|purplle|limeroad";

/// attribution.py `_EXPLICIT`: the text names the party.
static EXPLICIT: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (re(r"qc\s*fail|qcfail|quality\s*check|failed the qua"), "QC_FAIL"),
        (
            re(
                r"\bby (the )?(customer|consignee|buyer|receiver|recipient)\b|customer (cancell?ed|refused|rejected|denied|declined|not interested)|consignee (refused|rejected|cancell?ed)|cancell?ed (at )?customer('?s)? (request|end)|(refused|rejected) by (customer|consignee)",
            ),
            "CUSTOMER",
        ),
        (
            re(&format!(
                r"\bby (the )?(etailer|e-tailer|seller|client|merchant|vendor|shipper|consignor|brand)\b|(seller|client|merchant|shipper|consignor)'?s? (instruction|request)|as per (the )?(seller|client|merchant|shipper)|cancell?ed by ({SELLER_BRANDS})\b"
            )),
            "SELLER",
        ),
        (
            re(
                r"\bby (the )?(courier|carrier|rider|agent|field executive|fe)\b|cancell?ed by (shadowfax|delhivery|xpressbees|bluedart|blue dart|ekart|valmo)",
            ),
            "COURIER",
        ),
    ]
});

/// attribution.py `_INFERRED`: the text names a cause that points at a party.
static INFERRED: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            re(
                r"pincode|pin code|out of (delivery |service )?area|non.?serviceable|not serviceable|no service|out of station|capacity|misroute|mis-route|address (issue|incorrect|incomplete|mismatch|not found|wrong)|wrong address|incomplete address|pick ?up not attempted|not attempted|no attempt|agent (not|un)available|rider (not|un)available",
            ),
            "COURIER",
        ),
        (
            re(
                r"customer (not available|unavailable|not reachable|not responding)|(phone|number) (not reachable|switched off|busy)|premises closed|door lock|self ?collect",
            ),
            "CUSTOMER",
        ),
        (
            re(r"as per (client|seller)|closed as per|order cancell?ed|cancell?ed by e?tailer"),
            "SELLER",
        ),
    ]
});
static BY_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)cancell?ed by ([a-z][a-z0-9 &.\-]{2,30})"));
static NON_SELLER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)customer|consignee|buyer|receiver|call|phone|courier|rider|agent|system|auto|ops|qc|quality")
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));

fn clean(text: &str) -> String {
    SPACES.replace_all(text, " ").trim().to_string()
}

fn first_match(texts: &[String], rules: &[(Regex, &'static str)]) -> Option<(&'static str, String)> {
    texts.iter().find_map(|text| {
        let lowered = text.to_lowercase();
        rules
            .iter()
            .find(|(p, _)| p.is_match(&lowered))
            .map(|(_, party)| (*party, text.clone()))
    })
}

/// attribution.py `attribute`: (party, the courier's own words behind it); a blank party when the outcome is not a
/// cancel, RTO, failed pickup or failed delivery.
pub fn attribute(track: &Track) -> (&'static str, String) {
    if ![CANCELLED, PICKUP_FAILED, RTO, UNDELIVERED].contains(&track.status.as_str()) {
        return ("", String::new());
    }
    let mut raw: Vec<&str> = vec![&track.status_detail, &track.status_raw];
    for ev in track.events.iter().rev() {
        raw.push(&ev.remark);
        raw.push(&ev.status);
    }
    let texts: Vec<String> = raw.into_iter().map(clean).filter(|t| !t.is_empty()).collect();
    let Some(first) = texts.first() else {
        return ("UNKNOWN", String::new());
    };
    if let Some(hit) = first_match(&texts, &EXPLICIT) {
        return hit;
    }
    for text in &texts {
        if let Some(name) = BY_NAME.captures(text).and_then(|c| c.get(1))
            && !NON_SELLER.is_match(name.as_str())
        {
            return ("SELLER", text.clone());
        }
    }
    if let Some(hit) = first_match(&texts, &INFERRED) {
        return hit;
    }
    ("UNKNOWN", first.clone())
}
