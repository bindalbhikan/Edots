//! Formula cells without a saved value. A workbook written by a script (openpyxl, xlsxwriter) keeps its formulas
//! but no computed values until Excel opens it, so a NET column or a month's Total row reads as empty. The common
//! formulas of report sheets are worked out here: numbers, cell references (also on another sheet, 'DEC-26'!F35),
//! the four sums, brackets, SUM, AVERAGE, MIN, MAX, ABS, ROUND and IFERROR. Anything else stays empty: a figure
//! is never guessed.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use calamine::{Data, Range, Reader};

/// One sheet's saved values and formulas.
struct Sheet {
    values: Range<Data>,
    formulas: Range<String>,
}

/// The sheets of a workbook, loaded when a formula first needs them, with the cells already worked out.
pub struct Book<'a, R: Reader<RS>, RS: Read + Seek> {
    wb: &'a mut R,
    sheets: HashMap<String, Option<Sheet>>,
    done: HashMap<(String, u32, u32), Option<f64>>,
    busy: HashSet<(String, u32, u32)>,
    _rs: std::marker::PhantomData<RS>,
}

impl<'a, R: Reader<RS>, RS: Read + Seek> Book<'a, R, RS> {
    pub fn new(wb: &'a mut R) -> Self {
        Self {
            wb,
            sheets: HashMap::new(),
            done: HashMap::new(),
            busy: HashSet::new(),
            _rs: std::marker::PhantomData,
        }
    }

    fn load(&mut self, name: &str) -> Option<&Sheet> {
        if !self.sheets.contains_key(name) {
            let real = self
                .wb
                .sheet_names()
                .iter()
                .find(|n| n.eq_ignore_ascii_case(name))
                .cloned();
            let sheet = real.and_then(|n| {
                let values = self.wb.worksheet_range(&n).ok()?;
                let formulas = self.wb.worksheet_formula(&n).ok()?;
                Some(Sheet { values, formulas })
            });
            self.sheets.insert(name.to_string(), sheet);
        }
        self.sheets.get(name).and_then(|s| s.as_ref())
    }

    /// The formula cells of a sheet that have no saved value: (row, column, formula), absolute positions.
    pub fn open_formulas(&mut self, sheet: &str) -> Vec<(u32, u32, String)> {
        let Some(s) = self.load(sheet) else {
            return Vec::new();
        };
        s.formulas
            .used_cells()
            .filter(|(_, _, f)| !f.trim().is_empty())
            .filter_map(|(r, c, f)| {
                let pos = (
                    s.formulas.start()?.0 + r as u32,
                    s.formulas.start()?.1 + c as u32,
                );
                let saved = s.values.get_value(pos);
                matches!(saved, None | Some(Data::Empty)).then(|| (pos.0, pos.1, f.clone()))
            })
            .collect()
    }

    /// A cell's number: its saved value, or its formula worked out. None for an error or a formula not understood.
    pub fn value(&mut self, sheet: &str, row: u32, col: u32) -> Option<f64> {
        let key = (sheet.to_lowercase(), row, col);
        if let Some(v) = self.done.get(&key) {
            return *v;
        }
        let s = self.load(sheet)?;
        let saved = s.values.get_value((row, col)).cloned();
        let formula = s
            .formulas
            .get_value((row, col))
            .filter(|f| !f.trim().is_empty())
            .cloned();
        let v = match (saved, formula) {
            (Some(Data::Float(f)), _) => Some(f),
            (Some(Data::Int(i)), _) => Some(i as f64),
            (Some(Data::Bool(b)), _) => Some(f64::from(u8::from(b))),
            (Some(Data::DateTime(d)), _) => Some(d.as_f64()),
            (Some(Data::Error(_)), _) => None,
            (Some(Data::String(t)), _) => {
                let t = t.trim();
                if t.is_empty() {
                    Some(0.0)
                } else {
                    t.replace(',', "").parse().ok()
                }
            }
            (_, Some(f)) => {
                // a formula that leads back to itself has no value
                if !self.busy.insert(key.clone()) {
                    return None;
                }
                let v = self.eval(sheet, &f);
                self.busy.remove(&key);
                v
            }
            _ => Some(0.0),
        };
        self.done.insert(key, v);
        v
    }

    /// Works out one formula (with or without its leading "=") on `sheet`.
    pub fn eval(&mut self, sheet: &str, formula: &str) -> Option<f64> {
        let tokens = tokens(formula.trim().trim_start_matches('='))?;
        let mut p = Parser {
            t: &tokens,
            i: 0,
            sheet: sheet.to_string(),
        };
        let v = p.expr(self)?;
        (p.i == tokens.len()).then_some(v).and_then(Val::num)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    /// A cell or a range, with its sheet if named: (sheet, from (row, col), to (row, col)).
    Ref(Option<String>, (u32, u32), (u32, u32)),
    Name(String),
    Op(char),
}

/// A column-row address ("$AB$12") as zero-based (row, col).
fn address(a: &str) -> Option<(u32, u32)> {
    let a = a.replace('$', "");
    let split = a.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = a.split_at(split);
    if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let col = letters
        .to_ascii_uppercase()
        .bytes()
        .fold(0u32, |n, b| n * 26 + u32::from(b - b'A' + 1));
    let row: u32 = digits.parse().ok()?;
    Some((row.checked_sub(1)?, col.checked_sub(1)?))
}

fn tokens(f: &str) -> Option<Vec<Tok>> {
    let c: Vec<char> = f.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if "+-*/(),".contains(ch) {
            out.push(Tok::Op(ch));
            i += 1;
        } else if ch.is_ascii_digit() || ch == '.' {
            let s = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            out.push(Tok::Num(c[s..i].iter().collect::<String>().parse().ok()?));
        } else if ch == '\'' || ch.is_alphabetic() || ch == '$' || ch == '_' {
            // a sheet name in quotes, a word (function, sheet or address), or an address
            let mut sheet = None;
            let mut word = String::new();
            if ch == '\'' {
                i += 1;
                while i < c.len() {
                    if c[i] == '\'' && c.get(i + 1) == Some(&'\'') {
                        word.push('\'');
                        i += 2;
                    } else if c[i] == '\'' {
                        i += 1;
                        break;
                    } else {
                        word.push(c[i]);
                        i += 1;
                    }
                }
            } else {
                while i < c.len() && (c[i].is_alphanumeric() || "$_.".contains(c[i])) {
                    word.push(c[i]);
                    i += 1;
                }
            }
            if c.get(i) == Some(&'!') {
                sheet = Some(word);
                i += 1;
                word = String::new();
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '$') {
                    word.push(c[i]);
                    i += 1;
                }
            }
            match address(&word) {
                Some(from) => {
                    let mut to = from;
                    if c.get(i) == Some(&':') {
                        let s = i + 1;
                        let mut j = s;
                        while j < c.len() && (c[j].is_alphanumeric() || c[j] == '$') {
                            j += 1;
                        }
                        to = address(&c[s..j].iter().collect::<String>())?;
                        i = j;
                    }
                    out.push(Tok::Ref(sheet, from, to));
                }
                None if sheet.is_none() => out.push(Tok::Name(word.to_ascii_uppercase())),
                None => return None,
            }
        } else {
            // text, comparisons, % and the rest are not worked out
            return None;
        }
    }
    Some(out)
}

/// A worked-out value: a number, an error (caught by IFERROR) or a range (only inside a function).
#[derive(Debug, Clone)]
enum Val {
    N(f64),
    Err,
    Cells(Vec<Option<f64>>),
}

impl Val {
    fn num(self) -> Option<f64> {
        match self {
            Val::N(n) if n.is_finite() => Some(n),
            _ => None,
        }
    }
}

struct Parser<'t> {
    t: &'t [Tok],
    i: usize,
    sheet: String,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn op(&mut self, o: char) -> bool {
        if self.peek() == Some(&Tok::Op(o)) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expr<R: Reader<RS>, RS: Read + Seek>(&mut self, b: &mut Book<'_, R, RS>) -> Option<Val> {
        let mut v = self.term(b)?;
        loop {
            let o = if self.op('+') {
                '+'
            } else if self.op('-') {
                '-'
            } else {
                return Some(v);
            };
            let r = self.term(b)?;
            v = arith(v, r, o);
        }
    }

    fn term<R: Reader<RS>, RS: Read + Seek>(&mut self, b: &mut Book<'_, R, RS>) -> Option<Val> {
        let mut v = self.factor(b)?;
        loop {
            let o = if self.op('*') {
                '*'
            } else if self.op('/') {
                '/'
            } else {
                return Some(v);
            };
            let r = self.factor(b)?;
            v = arith(v, r, o);
        }
    }

    fn factor<R: Reader<RS>, RS: Read + Seek>(&mut self, b: &mut Book<'_, R, RS>) -> Option<Val> {
        if self.op('-') {
            return Some(arith(Val::N(0.0), self.factor(b)?, '-'));
        }
        if self.op('+') {
            return self.factor(b);
        }
        if self.op('(') {
            let v = self.expr(b)?;
            return self.op(')').then_some(v);
        }
        match self.peek()?.clone() {
            Tok::Num(n) => {
                self.i += 1;
                Some(Val::N(n))
            }
            Tok::Ref(sheet, from, to) => {
                self.i += 1;
                let sheet = sheet.unwrap_or_else(|| self.sheet.clone());
                if from == to {
                    return Some(b.value(&sheet, from.0, from.1).map_or(Val::Err, Val::N));
                }
                let (r0, r1) = (from.0.min(to.0), from.0.max(to.0));
                let (c0, c1) = (from.1.min(to.1), from.1.max(to.1));
                // a range is a handful of report columns or rows, never a whole sheet
                if u64::from(r1 - r0 + 1) * u64::from(c1 - c0 + 1) > 20_000 {
                    return None;
                }
                let mut cells = Vec::new();
                for r in r0..=r1 {
                    for c in c0..=c1 {
                        cells.push(b.value(&sheet, r, c));
                    }
                }
                Some(Val::Cells(cells))
            }
            Tok::Name(name) => {
                self.i += 1;
                if !self.op('(') {
                    return None;
                }
                let mut args = Vec::new();
                if !self.op(')') {
                    loop {
                        args.push(self.expr(b)?);
                        if self.op(')') {
                            break;
                        }
                        if !self.op(',') {
                            return None;
                        }
                    }
                }
                call(&name, args)
            }
            Tok::Op(_) => None,
        }
    }
}

fn arith(a: Val, b: Val, o: char) -> Val {
    let (Val::N(x), Val::N(y)) = (a, b) else {
        return Val::Err;
    };
    match o {
        '+' => Val::N(x + y),
        '-' => Val::N(x - y),
        '*' => Val::N(x * y),
        '/' if y != 0.0 => Val::N(x / y),
        _ => Val::Err,
    }
}

/// The numbers of a function's arguments; an error in any of them is the function's error.
fn flat(args: Vec<Val>) -> Result<Vec<f64>, ()> {
    let mut out = Vec::new();
    for a in args {
        match a {
            Val::N(n) => out.push(n),
            Val::Err => return Err(()),
            Val::Cells(cs) => {
                for c in cs {
                    out.push(c.ok_or(())?);
                }
            }
        }
    }
    Ok(out)
}

fn call(name: &str, mut args: Vec<Val>) -> Option<Val> {
    let name = name.trim_start_matches("_XLFN.");
    if name == "IFERROR" {
        if args.len() != 2 {
            return None;
        }
        let fallback = args.pop()?;
        return Some(match args.pop()? {
            Val::N(n) if n.is_finite() => Val::N(n),
            _ => fallback,
        });
    }
    let n = match flat(args) {
        Ok(n) => n,
        Err(()) => return Some(Val::Err),
    };
    Some(match name {
        "SUM" => Val::N(n.iter().sum()),
        "AVERAGE" if !n.is_empty() => Val::N(n.iter().sum::<f64>() / n.len() as f64),
        "MIN" => Val::N(n.iter().copied().fold(f64::INFINITY, f64::min)),
        "MAX" => Val::N(n.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        "ABS" if n.len() == 1 => Val::N(n[0].abs()),
        "ROUND" if n.len() == 2 => {
            let k = 10f64.powi(n[1] as i32);
            Val::N((n[0] * k).round() / k)
        }
        _ => return None,
    })
}

/// A worked-out number as a cell's text ("235", "50.69").
pub fn shown(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{:.2}", v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_tokens() {
        assert_eq!(address("A1"), Some((0, 0)));
        assert_eq!(address("$AB$12"), Some((11, 27)));
        assert_eq!(
            tokens("'DEC-26'!F35").expect("ok"),
            vec![Tok::Ref(Some("DEC-26".into()), (34, 5), (34, 5))]
        );
        assert_eq!(
            tokens("SUM(B4:B6)").expect("ok")[2],
            Tok::Ref(None, (3, 1), (5, 1))
        );
        assert!(tokens("IF(A1>2,1,0)").is_none());
    }

    #[test]
    fn functions() {
        assert_eq!(
            call(
                "SUM",
                vec![Val::N(1.0), Val::Cells(vec![Some(2.0), Some(3.0)])]
            )
            .expect("ok")
            .num(),
            Some(6.0)
        );
        assert_eq!(
            call("IFERROR", vec![Val::Err, Val::N(0.0)])
                .expect("ok")
                .num(),
            Some(0.0)
        );
        assert_eq!(arith(Val::N(1.0), Val::N(0.0), '/').num(), None);
        assert_eq!(shown(235.0), "235");
        assert_eq!(shown(50.6944), "50.69");
    }
}
