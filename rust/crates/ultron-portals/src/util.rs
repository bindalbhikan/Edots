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

/// Python's truth of a JSON value: null, false, 0, "" and empty lists or objects are false.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python's `str()` of a JSON value (a string as is, null as "None", true as "True").
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        _ => py_repr(v),
    }
}

/// Python's `repr()` of a string.
pub fn py_quote(t: &str) -> String {
    let q = if t.contains('\'') && !t.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(q);
    for c in t.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// Python's `repr()` of a JSON value (objects in serde's key order; see [`PyVal`] for the answer's own order).
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(t) => py_quote(t),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", py_quote(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// A JSON answer with its objects' keys in the order the answer gave them, as Python's `json.loads` keeps them
/// (a repeated key keeps its first place and takes the last value).
#[derive(Clone, Debug, PartialEq)]
pub enum PyVal {
    Null,
    Bool(bool),
    Num(serde_json::Number),
    Str(String),
    List(Vec<PyVal>),
    Dict(Vec<(String, PyVal)>),
}

impl<'de> serde::Deserialize<'de> for PyVal {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visit;
        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = PyVal;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E>(self) -> std::result::Result<PyVal, E> {
                Ok(PyVal::Null)
            }
            fn visit_none<E>(self) -> std::result::Result<PyVal, E> {
                Ok(PyVal::Null)
            }
            fn visit_bool<E>(self, b: bool) -> std::result::Result<PyVal, E> {
                Ok(PyVal::Bool(b))
            }
            fn visit_i64<E>(self, n: i64) -> std::result::Result<PyVal, E> {
                Ok(PyVal::Num(n.into()))
            }
            fn visit_u64<E>(self, n: u64) -> std::result::Result<PyVal, E> {
                Ok(PyVal::Num(n.into()))
            }
            fn visit_f64<E>(self, n: f64) -> std::result::Result<PyVal, E> {
                Ok(serde_json::Number::from_f64(n).map_or(PyVal::Null, PyVal::Num))
            }
            fn visit_str<E>(self, s: &str) -> std::result::Result<PyVal, E> {
                Ok(PyVal::Str(s.to_string()))
            }
            fn visit_string<E>(self, s: String) -> std::result::Result<PyVal, E> {
                Ok(PyVal::Str(s))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> std::result::Result<PyVal, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = a.next_element::<PyVal>()? {
                    out.push(v);
                }
                Ok(PyVal::List(out))
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut m: M) -> std::result::Result<PyVal, M::Error> {
                let mut out: Vec<(String, PyVal)> = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, PyVal>()? {
                    match out.iter_mut().find(|(n, _)| *n == k) {
                        Some(p) => p.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(PyVal::Dict(out))
            }
        }
        d.deserialize_any(Visit)
    }
}

impl PyVal {
    /// The answer's JSON in its own order (None when it is not JSON).
    pub fn parse(data: &[u8]) -> Option<Self> {
        serde_json::from_slice(data).ok()
    }
    pub fn get(&self, key: &str) -> Option<&PyVal> {
        match self {
            PyVal::Dict(d) => d.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn truthy(&self) -> bool {
        match self {
            PyVal::Null => false,
            PyVal::Bool(b) => *b,
            PyVal::Num(n) => n.as_f64().is_some_and(|f| f != 0.0),
            PyVal::Str(s) => !s.is_empty(),
            PyVal::List(a) => !a.is_empty(),
            PyVal::Dict(d) => !d.is_empty(),
        }
    }
    /// Python's `repr()`.
    pub fn repr(&self) -> String {
        match self {
            PyVal::Null => "None".into(),
            PyVal::Bool(b) => if *b { "True" } else { "False" }.into(),
            PyVal::Num(n) => n.to_string(),
            PyVal::Str(t) => py_quote(t),
            PyVal::List(a) => format!("[{}]", a.iter().map(PyVal::repr).collect::<Vec<_>>().join(", ")),
            PyVal::Dict(d) => format!(
                "{{{}}}",
                d.iter()
                    .map(|(k, v)| format!("{}: {}", py_quote(k), v.repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
    /// Python's `str()`.
    pub fn str(&self) -> String {
        match self {
            PyVal::Str(t) => t.clone(),
            other => other.repr(),
        }
    }
}

/// A field's type in a shape check (pydantic's lax mode, as `check_rows` validates).
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Str,
    Int,
    Dict,
    ListOfDict,
    Float,
    /// a `date` ("YYYY-MM-DD" text or a number)
    Date,
    Bool,
    /// `str | None`: absent or null passes
    OptStr,
    OptInt,
    OptFloat,
    OptBool,
    /// `str | int | None`
    OptStrInt,
}

/// pydantic's lax int: why a value is not one, or None when it is.
fn int_error(v: &Value) -> Option<&'static str> {
    match v {
        Value::Bool(_) => None,
        Value::Number(n) if n.is_i64() || n.is_u64() => None,
        Value::Number(n) => n.as_f64().filter(|x| x.fract() != 0.0).map(|_| "int_from_float"),
        Value::String(s) if s.trim().parse::<i64>().is_ok() => None,
        Value::String(_) => Some("int_parsing"),
        _ => Some("int_type"),
    }
}

fn float_error(v: &Value) -> Option<&'static str> {
    match v {
        Value::Bool(_) | Value::Number(_) => None,
        Value::String(s) if s.trim().parse::<f64>().is_ok() => None,
        Value::String(_) => Some("float_parsing"),
        _ => Some("float_type"),
    }
}

fn bool_error(v: &Value) -> Option<&'static str> {
    const WORDS: [&str; 12] = ["0", "off", "f", "false", "n", "no", "1", "on", "t", "true", "y", "yes"];
    match v {
        Value::Bool(_) => None,
        Value::Number(n) if n.as_f64().is_some_and(|x| x == 0.0 || x == 1.0) => None,
        Value::Number(_) => Some("bool_parsing"),
        Value::String(s) if WORDS.contains(&s.trim().to_lowercase().as_str()) => None,
        Value::String(_) => Some("bool_parsing"),
        _ => Some("bool_type"),
    }
}

fn date_error(v: &Value) -> Option<&'static str> {
    match v {
        Value::Number(_) => None,
        Value::String(s) if chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() && s.len() == 10 => None,
        Value::String(_) => Some("date_from_datetime_parsing"),
        _ => Some("date_type"),
    }
}

/// Python's `check_rows` for a model of plain fields: the first row in another shape named as pydantic names it.
pub fn check_shape(rows: &[Value], fields: &[(&str, Kind)], what: &str, key: &str) -> Result<(), String> {
    for row in rows {
        let mut bad = vec![];
        for (f, kind) in fields {
            let optional = matches!(
                kind,
                Kind::OptStr | Kind::OptInt | Kind::OptFloat | Kind::OptBool | Kind::OptStrInt
            );
            let Some(v) = row.get(*f) else {
                if !optional {
                    bad.push(format!("{f} (missing)"));
                }
                continue;
            };
            match kind {
                Kind::Str if !v.is_string() => bad.push(format!("{f} (string_type)")),
                Kind::Dict if !v.is_object() => bad.push(format!("{f} (dict_type)")),
                Kind::Int | Kind::OptInt => {
                    if let Some(e) = int_error(v).filter(|_| !(v.is_null() && matches!(kind, Kind::OptInt))) {
                        bad.push(format!("{f} ({e})"));
                    }
                }
                Kind::Float | Kind::OptFloat => {
                    if let Some(e) = float_error(v).filter(|_| !(v.is_null() && matches!(kind, Kind::OptFloat))) {
                        bad.push(format!("{f} ({e})"));
                    }
                }
                Kind::Bool | Kind::OptBool => {
                    if let Some(e) = bool_error(v).filter(|_| !(v.is_null() && matches!(kind, Kind::OptBool))) {
                        bad.push(format!("{f} ({e})"));
                    }
                }
                Kind::Date => {
                    if let Some(e) = date_error(v) {
                        bad.push(format!("{f} ({e})"));
                    }
                }
                Kind::OptStr if !v.is_null() && !v.is_string() => bad.push(format!("{f} (string_type)")),
                Kind::OptStrInt if !v.is_null() && !v.is_string() => {
                    if let Some(e) = int_error(v) {
                        bad.push(format!("{f}.str (string_type)"));
                        bad.push(format!("{f}.int ({e})"));
                    }
                }
                Kind::ListOfDict => match v {
                    Value::Array(items) => {
                        for (i, item) in items.iter().enumerate() {
                            if !item.is_object() {
                                bad.push(format!("{f}.{i} (dict_type)"));
                            }
                        }
                    }
                    _ => bad.push(format!("{f} (list_type)")),
                },
                _ => {}
            }
        }
        if !bad.is_empty() {
            let name: String = py_str(row.get(key).unwrap_or(&Value::Null)).chars().take(30).collect();
            return Err(format!("{what} {name} came in another shape: {}", bad.join(", ")));
        }
    }
    Ok(())
}
