//! The self-check (docs/edots/plan.md, Checking its own work): every figure in an answer must appear in a tool
//! result of the same task (or in the owner's own message). Numbers come from tools, never from the model.

use std::sync::LazyLock;

use regex::Regex;

static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d[\d,]*(?:\.\d+)?").expect("num"));

/// The numbers in a text, as values. "12,480" and "12480.00" are both 12480; a word with a digit inside an id
/// ("FN2511505146", "r.xlsx") counts as its digits.
pub fn numbers(text: &str) -> Vec<(String, f64)> {
    NUM.find_iter(text)
        .filter_map(|m| {
            let raw = m.as_str().trim_end_matches(',');
            let v: f64 = raw.replace(',', "").parse().ok()?;
            Some((raw.to_string(), v))
        })
        .collect()
}

/// Small whole numbers (0 to 10) are wording ("2 accounts", "step 1"), not figures to check.
pub fn worth_checking(v: f64) -> bool {
    !(v.fract() == 0.0 && v <= 10.0)
}

/// The figures of `answer` that no tool result (`evidence`) and not the owner's message holds. A whole number in
/// the answer matches a figure that rounds to it (12,480 for 12480.45); a decimal must match to 0.01.
pub fn unchecked(answer: &str, evidence: &[String], message: &str) -> Vec<String> {
    let mut known: Vec<f64> = evidence
        .iter()
        .flat_map(|e| numbers(e))
        .map(|(_, v)| v)
        .collect();
    known.extend(numbers(message).into_iter().map(|(_, v)| v));
    let mut out: Vec<String> = Vec::new();
    for (raw, v) in numbers(answer) {
        if !worth_checking(v) {
            continue;
        }
        let tol = if raw.contains('.') { 0.005 } else { 0.5 };
        if !known.iter().any(|k| (k - v).abs() <= tol) && !out.contains(&raw) {
            out.push(raw);
        }
    }
    out
}

/// The checked figures of `before` (worth checking and not in `missing`) that `after` no longer holds: a rewrite
/// that drops a figure a tool gave is worse than the answer it rewrote.
pub fn lost(before: &str, after: &str, missing: &[String]) -> Vec<String> {
    let kept: Vec<f64> = numbers(after).into_iter().map(|(_, v)| v).collect();
    let mut out: Vec<String> = Vec::new();
    for (raw, v) in numbers(before) {
        if worth_checking(v)
            && !missing.contains(&raw)
            && !kept.iter().any(|k| (k - v).abs() < 0.005)
            && !out.contains(&raw)
        {
            out.push(raw);
        }
    }
    out
}

/// The parts of a breakdown add up to its total (Gross = Cancelled + RTO + Customer Return + In Transit + Net).
pub fn adds_up(parts: &[f64], total: f64) -> bool {
    (parts.iter().sum::<f64>() - total).abs() < 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_must_come_from_tools() {
        let evidence = vec!["sale today: 1,234 orders, GMV 512345.67, returns 87".to_string()];
        assert!(
            unchecked("1,234 orders and 87 returns, GMV ₹9,99,999", &evidence, "")
                .contains(&"9,99,999".into())
        );
        // Indian grouping reads as the same figure
        assert!(unchecked("GMV ₹5,12,346", &evidence, "").is_empty());
        assert!(unchecked("GMV 512346", &evidence, "").is_empty());
        assert!(unchecked("GMV 512345.67 in 2 accounts", &evidence, "").is_empty());
        assert_eq!(unchecked("1,300 orders", &evidence, ""), vec!["1,300"]);
        // the owner's own numbers (dates, order counts they gave) are fine
        assert!(unchecked("for 2026-12-19", &[], "sale of 2026-12-19").is_empty());
        assert!(adds_up(&[10.0, 5.0, 85.0], 100.0));
        // a rewrite that drops a checked figure is refused
        assert_eq!(
            lost("Myntra 245, AJIO 89", "Myntra: not checked, AJIO 89", &[]),
            vec!["245"]
        );
        assert!(lost("Myntra 245, NET 235", "Myntra 245", &["235".into()]).is_empty());
    }
}
