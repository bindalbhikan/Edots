//! A workbook written by openpyxl keeps formulas without saved values (made up numbers, no real data); read_table
//! works them out, also across sheets.

use std::path::Path;

use edots_tools::files::read_table;

#[test]
fn formulas_without_saved_values_are_worked_out() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/script_formulas.xlsx");
    let (_, month) = read_table(&file, Some("DEC-26")).expect("ok");
    assert_eq!(month[4], ["2026-12-20", "245", "0", "10", "235", "245"]);
    assert_eq!(month[5], ["Total", "471", "0", "32", "439", "471"]);
    let (_, summary) = read_table(&file, Some("MONTHLY SUMMARY")).expect("ok");
    assert_eq!(summary[1], ["DEC-26", "471"]);
}
