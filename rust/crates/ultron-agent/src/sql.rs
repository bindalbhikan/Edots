//! Read-only SQL over the agent's own tables: one SELECT, only the named tables, no file or URL ever (Python:
//! `ultron/core/sql.py`; the same tokeniser and checks, so both give the same verdict on every query).
//!
//! Polars SQL (and DuckDB) have table functions (`read_csv`, `read_parquet` ...) that read any local path or URL in
//! a FROM clause. A model-written query could read `.env` or a service account with them, and planning such a query
//! already opens the file, so the query is checked before any engine sees it:
//!
//! * it is tokenised the way the SQL parser reads it (strings, quoted names, comments); anything the tokeniser
//!   cannot read surely (a backslash in a string, `$`, `#`, an unterminated string) is refused;
//! * one statement only, starting with SELECT or WITH;
//! * every table a FROM / JOIN / comma names is one of the given tables or a WITH name, never a call, a string or
//!   anything else; a parenthesis there may only open a subquery or a nested join, checked the same way;
//! * belt and braces: a call to any `read_*` / `scan_*` function is refused anywhere in the query.
//!
//! Every refusal is fail closed. The engine that runs a checked query must also be shut off from files where it
//! can be (DuckDB: load the tables, then `SET enable_external_access = false`).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

/// The query is not one plain SELECT over the given tables; nothing was run.
#[derive(Debug, PartialEq, Eq)]
pub struct QueryRefused(pub String);

impl std::fmt::Display for QueryRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for QueryRefused {}

fn refuse<T>(why: impl Into<String>) -> Result<T, QueryRefused> {
    Err(QueryRefused(why.into()))
}

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*").expect("word"));
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?").expect("number"));
static READ_CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(read|scan)_").expect("read call"));

const PUNCT: [&str; 32] = [
    "<>", "<=", ">=", "!=", "||", "::", "->>", "->", "(", ")", ",", ".", "*", "+", "-", "/", "%", "=", "<", ">", "[",
    "]", ":", ";", "&", "|", "^", "~", "!", "?", "{", "}",
];
const FROM_CALLS: [&str; 7] = [
    "extract",
    "substring",
    "substr",
    "trim",
    "overlay",
    "position",
    "date_part",
];
const SUBQUERY: [&str; 3] = ["select", "with", "values"];
const CLAUSE_END: [&str; 12] = [
    "where",
    "group",
    "having",
    "order",
    "limit",
    "offset",
    "union",
    "intersect",
    "except",
    "qualify",
    "window",
    "fetch",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Word,
    Ident,
    Str,
    Number,
    Punct,
}

type Tok = (Kind, String);

fn tokens(query: &str) -> Result<Vec<Tok>, QueryRefused> {
    let mut out = Vec::new();
    let mut i = 0;
    let n = query.len();
    while i < n {
        let rest = &query[i..];
        let ch = rest.chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            i += ch.len_utf8();
        } else if rest.starts_with("--") {
            i = rest.find('\n').map(|e| i + e + 1).unwrap_or(n);
        } else if let Some(body) = rest.strip_prefix("/*") {
            match body.find("*/") {
                Some(e) => i += 2 + e + 2,
                None => return refuse("unterminated comment"),
            }
        } else if ch == '\'' {
            let mut text = String::new();
            let mut j = i + 1;
            loop {
                let Some(c) = query[j..].chars().next() else {
                    return refuse("unterminated string");
                };
                if c == '\\' {
                    return refuse("a backslash in a string is not allowed");
                }
                if c == '\'' {
                    if query[j..].starts_with("''") {
                        text.push('\'');
                        j += 2;
                        continue;
                    }
                    break;
                }
                text.push(c);
                j += c.len_utf8();
            }
            out.push((Kind::Str, text));
            i = j + 1;
        } else if ch == '"' || ch == '`' {
            let mut text = String::new();
            let mut j = i + 1;
            let twice: String = [ch, ch].iter().collect();
            loop {
                let Some(c) = query[j..].chars().next() else {
                    return refuse("unterminated quoted name");
                };
                if c == ch {
                    if query[j..].starts_with(&twice) {
                        text.push(ch);
                        j += 2;
                        continue;
                    }
                    break;
                }
                text.push(c);
                j += c.len_utf8();
            }
            out.push((Kind::Ident, text));
            i = j + 1;
        } else if let Some(m) = WORD.find(rest) {
            out.push((Kind::Word, m.as_str().to_string()));
            i += m.end();
        } else if let Some(m) = NUMBER.find(rest) {
            out.push((Kind::Number, m.as_str().to_string()));
            i += m.end();
        } else {
            match PUNCT.iter().find(|p| rest.starts_with(**p)) {
                Some(p) => {
                    out.push((Kind::Punct, (*p).to_string()));
                    i += p.len();
                }
                None => return refuse(format!("character {ch:?} is not allowed")),
            }
        }
    }
    Ok(out)
}

fn is(tok: Option<&Tok>, words: &[&str]) -> bool {
    tok.is_some_and(|(k, t)| *k == Kind::Word && words.contains(&t.to_lowercase().as_str()))
}

fn name(tok: Option<&Tok>) -> Option<&str> {
    tok.filter(|(k, _)| matches!(k, Kind::Word | Kind::Ident))
        .map(|(_, t)| t.as_str())
}

fn punct(tok: Option<&Tok>, p: &str) -> bool {
    tok.is_some_and(|(k, t)| *k == Kind::Punct && t == p)
}

struct Frame {
    from: bool,
    call: Option<String>,
}

/// The query with any one trailing `;` removed, or [`QueryRefused`]. `tables`: the names the query may read.
pub fn check(query: &str, tables: &[&str]) -> Result<String, QueryRefused> {
    let mut toks = tokens(query)?;
    if punct(toks.last(), ";") {
        toks.pop();
    }
    if toks.is_empty() || !is(toks.first(), &["select", "with"]) {
        return refuse("one SELECT query only");
    }
    if toks.iter().any(|t| punct(Some(t), ";")) {
        return refuse("one SELECT query only");
    }
    let mut sorted: Vec<&str> = tables.to_vec();
    sorted.sort_unstable();
    let only = sorted.join(", ");
    let mut allowed: HashSet<String> = tables.iter().map(|t| t.to_lowercase()).collect();
    // WITH names: `name AS (` or `name (cols) AS (`
    for k in 0..toks.len() {
        if is(toks.get(k), &["as"]) && punct(toks.get(k + 1), "(") {
            let mut j = k as isize - 1;
            if j >= 0 && punct(toks.get(j as usize), ")") {
                let mut depth = 0;
                while j >= 0 {
                    let t = toks.get(j as usize);
                    depth += i32::from(punct(t, ")"));
                    depth -= i32::from(punct(t, "("));
                    if depth == 0 {
                        break;
                    }
                    j -= 1;
                }
                j -= 1;
            }
            if j >= 0
                && let Some(n) = name(toks.get(j as usize))
            {
                allowed.insert(n.to_lowercase());
            }
        }
    }
    // anywhere: no read_* / scan_* call
    for k in 0..toks.len().saturating_sub(1) {
        if let Some(n) = name(toks.get(k))
            && punct(toks.get(k + 1), "(")
            && READ_CALL.is_match(n)
        {
            return refuse(format!("{n}() is not allowed: the query may read only {only}"));
        }
    }
    // every table position names an allowed table, a subquery or a nested join
    let mut frames = vec![Frame {
        from: false,
        call: None,
    }];
    let mut expect = false;
    let mut k = 0;
    while k < toks.len() {
        let tok = toks.get(k);
        if expect {
            if punct(tok, "(") {
                frames.push(Frame { from: true, call: None });
                k += 1;
                continue;
            }
            if is(tok, &SUBQUERY) {
                expect = false;
                if let Some(top) = frames.last_mut() {
                    top.from = false;
                }
                k += 1;
                continue;
            }
            let Some(first) = name(tok) else {
                let text = tok.map(|(_, t)| t.as_str()).unwrap_or("");
                return refuse(format!("{text:?} is not a table: the query may read only {only}"));
            };
            let mut parts = vec![first.to_string()];
            while punct(toks.get(k + 1), ".") && name(toks.get(k + 2)).is_some() {
                parts.push(toks[k + 2].1.clone());
                k += 2;
            }
            if punct(toks.get(k + 1), "(") {
                return refuse(format!(
                    "{}() is not allowed in FROM: table functions read files",
                    parts.join(".")
                ));
            }
            if parts.len() > 1 || !allowed.contains(&parts[0].to_lowercase()) {
                return refuse(format!(
                    "unknown table {:?}: the query may read only {only}",
                    parts.join(".")
                ));
            }
            expect = false;
            k += 1;
            continue;
        }
        if punct(tok, "(") {
            let prev = if k > 0 { name(toks.get(k - 1)) } else { None };
            frames.push(Frame {
                from: false,
                call: prev.map(str::to_lowercase),
            });
        } else if punct(tok, ")") {
            if frames.len() == 1 {
                return refuse("unbalanced parentheses");
            }
            frames.pop();
        } else if is(tok, &["from"]) {
            if let Some(top) = frames.last_mut()
                && !top.call.as_deref().is_some_and(|c| FROM_CALLS.contains(&c))
            {
                top.from = true;
                expect = true;
            }
        } else if is(tok, &["join"]) {
            if let Some(top) = frames.last_mut() {
                top.from = true;
            }
            expect = true;
        } else if punct(tok, ",") && frames.last().is_some_and(|f| f.from) {
            expect = true;
        } else if (is(tok, &CLAUSE_END) || is(tok, &["select"]))
            && let Some(top) = frames.last_mut()
        {
            top.from = false;
        }
        k += 1;
    }
    if expect || frames.len() != 1 {
        return refuse("the query is not complete");
    }
    Ok(query.trim().trim_end_matches(';').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: [&str; 2] = ["orders", "returns"];

    #[test]
    fn plain_selects_pass() {
        for q in [
            "SELECT * FROM orders",
            "select a, b from orders o join returns r on o.id = r.id where a > 1;",
            "WITH x AS (SELECT * FROM orders) SELECT * FROM x, returns",
            "SELECT EXTRACT(YEAR FROM d) FROM orders",
            "SELECT * FROM (SELECT * FROM orders) t",
        ] {
            assert!(check(q, &T).is_ok(), "{q}");
        }
    }

    #[test]
    fn files_and_other_tables_are_refused() {
        for q in [
            "SELECT * FROM read_csv('.env')",
            "SELECT * FROM '.env'",
            "SELECT * FROM secrets",
            "SELECT * FROM main.orders",
            "SELECT 1; SELECT * FROM orders",
            "DELETE FROM orders",
            "SELECT * FROM orders WHERE x = 'a\\'b'",
            "SELECT scan_parquet('x')",
            "SELECT * FROM",
            "SELECT * FROM orders o, \"read_csv\"('x')",
        ] {
            assert!(check(q, &T).is_err(), "{q}");
        }
    }
}
