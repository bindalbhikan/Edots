//! Myntra's Seller_Orders_Report files as `workings/sale/sjit.py` reads them, for a whole Rust run (the morning
//! report): a CSV file, or a ZIP of CSV files, decoded as UTF-8 with its byte-order mark taken off (a bad byte
//! replaced), each row read as `csv.DictReader` reads it with its column names stripped and lower-cased.
//!
//! The rows keep only the columns `sjit.parse` reads, in the shape the sale bot records them
//! (`record_sjit`: `texts`), so the sale shadow's rule (`ultron_sales::sale::sjit`) counts them as Python does.

use std::io::Read;

use anyhow::{Context, Result};
use serde_json::{Map, Value};

use crate::master_files::csv_rows;

/// The columns `sjit.parse` and `data_stamp` read (portals/myntra.py STAMP_COLUMNS, po_type, the order line id, the
/// order status).
pub const COLUMNS: [&str; 13] = [
    "cancelled on",
    "created on",
    "delivered on",
    "fmpu date",
    "inscanned on",
    "lost date",
    "order line id",
    "order status",
    "packed on",
    "po_type",
    "return creation date",
    "rto creation date",
    "shipped on",
];

/// Python `data.decode("utf-8-sig", "replace")`.
fn decode(data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    text.strip_prefix('\u{feff}').unwrap_or(&text).to_string()
}

/// `sjit._csv_texts`: a ZIP's members whose names end in .csv (in the archive's order), else the file itself.
pub fn csv_texts(name: &str, data: &[u8]) -> Result<Vec<String>> {
    if !name.to_lowercase().ends_with(".zip") {
        return Ok(vec![decode(data)]);
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).with_context(|| format!("{name}: not a zip"))?;
    let mut out = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        if !f.name()?.to_lowercase().ends_with(".csv") {
            continue;
        }
        let mut bytes = vec![];
        f.read_to_end(&mut bytes)?;
        out.push(decode(&bytes));
    }
    Ok(out)
}

/// `csv.DictReader` rows with each column name stripped and lower-cased (a later column of the same name wins), only
/// the [`COLUMNS`]: a value a short row does not have is None (null), a blank line is no row.
pub fn rows(text: &str) -> Vec<Map<String, Value>> {
    let mut it = csv_rows(text, ',').into_iter().filter(|r| !r.is_empty());
    let Some(head) = it.next() else {
        return vec![];
    };
    let head: Vec<String> = head.iter().map(|h| h.trim().to_lowercase()).collect();
    it.map(|row| {
        let mut full: Map<String, Value> = Map::new();
        for (i, name) in head.iter().enumerate() {
            full.insert(
                name.clone(),
                row.get(i).map_or(Value::Null, |v| Value::String(v.clone())),
            );
        }
        COLUMNS
            .iter()
            .map(|c| ((*c).to_string(), full.get(*c).cloned().unwrap_or(Value::Null)))
            .collect()
    })
    .collect()
}

/// Every report file's CSV texts as rows, in the order the files came in (Python record_sjit's `texts`).
pub fn texts(files: &[(String, Vec<u8>)]) -> Result<Value> {
    let mut out = vec![];
    for (name, data) in files {
        for t in csv_texts(name, data)? {
            out.push(Value::Array(rows(&t).into_iter().map(Value::Object).collect()));
        }
    }
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn rows_as_dict_reader_reads_them() {
        let text = "\u{feff}Order Line Id,Created On, PO_TYPE ,order status\r\n\r\nL1,2026-12-13 10:00:00,SJIT,C\nL2,\
                    2026-12-12 09:00:00\n";
        let t = csv_texts("a.csv", text.as_bytes()).expect("csv");
        let r = rows(&t[0]);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["order line id"], "L1");
        assert_eq!(r[0]["po_type"], "SJIT");
        assert_eq!(r[0]["shipped on"], Value::Null);
        // a short row: the columns it lacks are None
        assert_eq!(r[1]["created on"], "2026-12-12 09:00:00");
        assert_eq!(r[1]["po_type"], Value::Null);
    }

    #[test]
    fn a_zip_gives_its_csv_members() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("Seller_Orders_Report.CSV", o).expect("start");
            z.write_all(b"order line id\nL9\n").expect("write");
            z.start_file("readme.txt", o).expect("start");
            z.write_all(b"not a report").expect("write");
            z.finish().expect("finish");
        }
        let texts = texts(&[("r.ZIP".into(), buf.into_inner())]).expect("texts");
        assert_eq!(texts.as_array().map(Vec::len), Some(1));
        assert_eq!(texts[0][0]["order line id"], "L9");
        assert!(csv_texts("bad.zip", b"nope").is_err());
    }
}
