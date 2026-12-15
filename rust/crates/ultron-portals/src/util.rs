//! Small helpers the portal clients share.

use regex::Regex;
use serde_json::Value;
use ultron_core::wire::Resp;

/// The answer's JSON (Null when it is not JSON).
pub fn json_of(r: &Resp) -> Value {
    serde_json::from_slice(&r.body).unwrap_or(Value::Null)
}

/// A JSON value as text (a string as is, null as "").
pub fn text_of(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The first `n` characters of the answer's text.
pub fn head(r: &Resp, n: usize) -> String {
    r.text().chars().take(n).collect()
}

/// Python's `html.unescape` for what portal pages use: the named entities of HTML 4 forms and every numeric one.
pub fn html_unescape(t: &str) -> String {
    let Ok(re) = Regex::new(r"&(#[xX][0-9a-fA-F]+|#\d+|[a-zA-Z]+);?") else {
        return t.to_string();
    };
    re.replace_all(t, |c: &regex::Captures<'_>| {
        let e = &c[1];
        let ch = if let Some(hex) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else if let Some(dec) = e.strip_prefix('#') {
            dec.parse::<u32>().ok().and_then(char::from_u32)
        } else {
            match e {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => None,
            }
        };
        ch.map_or_else(|| c[0].to_string(), String::from)
    })
    .into_owned()
}

/// Python's `check_rows`: each row has its text fields (and those with a pattern match it), else the portal changed.
pub fn check_text_rows(rows: &[Value], fields: &[(&str, Option<&str>)], what: &str, key: &str) -> Result<(), String> {
    for row in rows {
        let mut bad = vec![];
        for (f, pattern) in fields {
            match row.get(*f).and_then(Value::as_str) {
                None => bad.push(format!("{f} (missing)")),
                Some(v) => {
                    if let Some(p) = pattern
                        && !Regex::new(p).is_ok_and(|re| re.is_match(v))
                    {
                        bad.push(format!("{f} (string_pattern_mismatch)"));
                    }
                }
            }
        }
        if !bad.is_empty() {
            let name: String = text_of(row.get(key).unwrap_or(&Value::Null)).chars().take(30).collect();
            return Err(format!("{what} {name} came in another shape: {}", bad.join(", ")));
        }
    }
    Ok(())
}

/// A form's fields as Python builds them in a dict: a repeated name keeps its first place and takes the last value.
#[derive(Clone, Debug, Default)]
pub struct Fields(pub Vec<(String, String)>);

impl Fields {
    pub fn put(&mut self, k: &str, v: &str) {
        match self.0.iter_mut().find(|(n, _)| n == k) {
            Some(p) => p.1 = v.to_string(),
            None => self.0.push((k.to_string(), v.to_string())),
        }
    }
    /// `dict.setdefault`
    pub fn set_default(&mut self, k: &str, v: &str) {
        if !self.0.iter().any(|(n, _)| n == k) {
            self.0.push((k.to_string(), v.to_string()));
        }
    }
}

/// httpx's `raise_for_status` for an answer of 400 or more: its message, word for word.
pub fn status_error(r: &Resp) -> Option<String> {
    if r.status < 400 {
        return None;
    }
    let reason = match r.status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Request Entity Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    };
    let kind = if r.status < 500 { "Client error" } else { "Server error" };
    Some(format!(
        "{kind} '{} {reason}' for url '{}'\nFor more information check: https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/{}",
        r.status, r.url, r.status
    ))
}
