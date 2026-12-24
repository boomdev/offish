use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use offish_toon_spike::{
    BUDGET_SHEET, CellEdit, CellKind, Computed, DataValue, Draft, parse_sheet,
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_path(label: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "offish-toon-spike-{}-{}-{}",
        std::process::id(),
        label,
        n
    ))
}

fn write_temp(label: &str, contents: &str) -> PathBuf {
    let path = temp_path(label);
    fs::write(&path, contents).expect("write temp copy");
    path
}

fn open_budget() -> Draft {
    Draft::from_source(BUDGET_SHEET).expect("open budget")
}

fn expect_err(source: &str) -> String {
    parse_sheet(source)
        .expect_err("expected parse failure")
        .to_string()
}

#[test]
fn budget_parses_calculates_and_preserves_styles() {
    let sheet = parse_sheet(BUDGET_SHEET).unwrap();
    assert_eq!(sheet.cells.len(), 16);
    assert_eq!(
        sheet.cell("A1").unwrap().kind,
        CellKind::Data(DataValue::Text("Annual budget".into()))
    );
    assert_eq!(sheet.styles["A1"]["bold"], true);
    assert_eq!(sheet.styles["A1"]["fontSize"], 18);
    assert_eq!(sheet.styles["D9"]["background"], "#E2F0D9");

    let draft = open_budget();
    assert_eq!(draft.calculated().number("D5").unwrap(), 300.0);
    assert_eq!(draft.calculated().number("D6").unwrap(), 200.0);
    assert_eq!(draft.calculated().number("D7").unwrap(), 750.0);
    assert_eq!(draft.calculated().number("D9").unwrap(), 1250.0);
    assert_eq!(draft.source(), BUDGET_SHEET);
}

#[test]
fn typed_literals_empty_text_and_missing_cells() {
    let source = "\
version: 1
data:
  A1: \"002\"
  A2: \"=B5\"
  A3: \"\"
formulas:
  B1: \"=A1\"
  B2: \"=A4\"
  B3: \"=A4+1\"
";
    let draft = Draft::from_source(source).unwrap();
    assert_eq!(
        draft.sheet().cell("A1").unwrap().kind,
        CellKind::Data(DataValue::Text("002".into()))
    );
    assert_eq!(
        draft.sheet().cell("A2").unwrap().kind,
        CellKind::Data(DataValue::Text("=B5".into()))
    );
    assert_eq!(
        draft.sheet().cell("A3").unwrap().kind,
        CellKind::Data(DataValue::Text(String::new()))
    );
    assert!(draft.sheet().cell("A4").is_err());
    assert_eq!(
        draft.calculated().get("A1").unwrap(),
        &Computed::Text("002".into())
    );
    assert_eq!(
        draft.calculated().get("A2").unwrap(),
        &Computed::Text("=B5".into())
    );
    assert_eq!(
        draft.calculated().get("A3").unwrap(),
        &Computed::Text(String::new())
    );
    assert_eq!(
        draft.calculated().value_or_empty("A4").unwrap(),
        Computed::Empty
    );
    assert_eq!(draft.calculated().number("B2").unwrap(), 0.0);
    assert_eq!(draft.calculated().number("B3").unwrap(), 1.0);
}

#[test]
fn arithmetic_parentheses_and_sum() {
    let source = "\
version: 1
data:
  A1: 2
  A2: 3
  A3: 4
formulas:
  B1: \"=A1+A2*A3\"
  B2: \"=(A1+A2)*A3\"
  B3: \"=SUM(A1:A3)\"
";
    let draft = Draft::from_source(source).unwrap();
    assert_eq!(draft.calculated().number("B1").unwrap(), 14.0);
    assert_eq!(draft.calculated().number("B2").unwrap(), 20.0);
    assert_eq!(draft.calculated().number("B3").unwrap(), 9.0);
}

#[test]
fn rejects_invalid_schema_and_syntax() {
    assert!(expect_err("version: 1\nversion: 1\n").contains("Duplicate"));
    assert!(
        expect_err("version: 1\ndata:\n  items[2]{row,A}:\n    1,x\n").contains("tabular rows")
    );
    assert!(
        expect_err("version: 1\ndata:\n  items[1]{row,A,B}:\n    1,x\n").contains("row values")
    );
    assert!(
        expect_err("version: 1\ndata:\n  items[1]{row,A,A}:\n    1,x,y\n")
            .contains("Duplicate field")
    );
    assert!(
        expect_err("version: 1\ndata:\n  A1: 1\nformulas:\n  A1: \"=1\"\n")
            .contains("more than once")
    );
    assert!(
        expect_err("version: 1\ndata:\n  B1: 1\nlayout:\n  merges[1]: \"A1:B1\"\n")
            .contains("non-anchor")
    );
    assert!(
        expect_err("version: 1\nlayout:\n  merges[2]: \"A1:B1\",\"B1:C1\"\n")
            .contains("overlapping")
    );
    assert!(expect_err("version: 2\n").contains("unsupported version"));
    assert!(expect_err("version: 1\ndata:\n  a1: 1\n").contains("A1 address"));
    let unterminated = expect_err("version: 1\ndata:\n  A1: \"unterminated\n");
    assert!(
        unterminated.to_lowercase().contains("unterminated")
            || unterminated.to_lowercase().contains("quoted"),
        "{unterminated}"
    );
    assert!(expect_err("version: 1\nformulas:\n  A1: \"=Sheet1!B1\"\n").contains("formula"));
    assert!(expect_err("version: 1\nformulas:\n  A1: \"=NOW()\"\n").contains("NOW"));
}

#[test]
fn skipped_rows_noncontiguous_columns_and_multiple_blocks() {
    let source = "\
version: 1
data:
  left[2]{row,A,C}:
    2,\"skip-ok\",7
    9,later,8
  right[1]{row,B}:
    2,3
  A1: top
";
    let sheet = parse_sheet(source).unwrap();
    assert_eq!(
        sheet.cell("A2").unwrap().kind,
        CellKind::Data(DataValue::Text("skip-ok".into()))
    );
    assert_eq!(
        sheet.cell("C2").unwrap().kind,
        CellKind::Data(DataValue::Number(7.0))
    );
    assert_eq!(
        sheet.cell("B2").unwrap().kind,
        CellKind::Data(DataValue::Number(3.0))
    );
    assert!(sheet.cell("B9").is_err());
    assert_eq!(sheet.cells.len(), 6);
}

#[test]
fn table_null_is_a_hole_and_empty_text_occupies() {
    let hole = "\
version: 1
data:
  items[1]{row,A,B}:
    1,null,2
formulas:
  A1: \"=B1\"
";
    let draft = Draft::from_source(hole).unwrap();
    assert!(draft.sheet().cell("A1").unwrap().kind == CellKind::Formula("=B1".into()));
    assert_eq!(draft.calculated().number("A1").unwrap(), 2.0);

    let occupied = "\
version: 1
data:
  items[1]{row,A,B}:
    1,\"\",2
formulas:
  A1: \"=B1\"
";
    assert!(expect_err(occupied).contains("more than once"));
}

#[test]
fn merge_anchor_may_be_blank_but_other_cells_may_not_be_occupied() {
    parse_sheet("version: 1\nlayout:\n  merges[1]: \"A1:B1\"\n").unwrap();
    assert!(
        expect_err("version: 1\nformulas:\n  B1: \"=1\"\nlayout:\n  merges[1]: \"A1:B1\"\n")
            .contains("non-anchor")
    );
}

#[test]
fn divide_by_zero_and_cycle_are_recoverable() {
    let source = "\
version: 1
data:
  A1: 1
  A2: 0
formulas:
  B1: \"=A1/A2\"
  C1: \"=C2\"
  C2: \"=C1\"
";
    let mut draft = Draft::from_source(source).unwrap();
    assert_eq!(
        draft.calculated().get("B1").unwrap(),
        &Computed::Error("#DIV/0!".into())
    );
    assert_eq!(
        draft.calculated().get("C1").unwrap(),
        &Computed::Error("#CIRC!".into())
    );
    assert_eq!(
        draft.sheet().cell("B1").unwrap().kind,
        CellKind::Formula("=A1/A2".into())
    );
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "A2", CellEdit::Data(DataValue::Number(1.0)))
        .unwrap();
    assert_eq!(draft.calculated().number("B1").unwrap(), 1.0);
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "C2", CellEdit::Formula("=A1".into()))
        .unwrap();
    assert_eq!(draft.calculated().number("C1").unwrap(), 1.0);
    assert_eq!(
        draft.sheet().cell("B1").unwrap().kind,
        CellKind::Formula("=A1/A2".into())
    );
}

#[test]
fn budget_edit_save_reopen_and_second_edit() {
    let path = write_temp("budget", BUDGET_SHEET);
    let mut draft = Draft::open_path(&path).unwrap();
    let original = draft.source().to_string();
    draft
        .replace(&original, "B5", CellEdit::Data(DataValue::Number(3.0)))
        .unwrap();
    assert_eq!(
        draft.source(),
        original.replacen("    5,\"Desk\",2,150", "    5,\"Desk\",3,150", 1)
    );
    assert_eq!(draft.calculated().number("D5").unwrap(), 450.0);
    assert_eq!(draft.calculated().number("D9").unwrap(), 1400.0);

    draft.save_to(&path).unwrap();
    let reopened = Draft::open_path(&path).unwrap();
    assert_eq!(reopened.source(), draft.source());
    assert_eq!(reopened.calculated().number("D5").unwrap(), 450.0);
    assert_eq!(reopened.calculated().number("D9").unwrap(), 1400.0);

    let mut draft = reopened;
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "C6", CellEdit::Data(DataValue::Number(60.0)))
        .unwrap();
    assert_eq!(draft.calculated().number("D6").unwrap(), 240.0);
    assert_eq!(draft.calculated().number("D9").unwrap(), 1440.0);
    let _ = fs::remove_file(&path);
}

#[test]
fn noop_and_local_byte_edits() {
    let draft = open_budget();
    assert_eq!(draft.source().as_bytes(), BUDGET_SHEET.as_bytes());

    let mut draft = open_budget();
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "B5", CellEdit::Data(DataValue::Number(2.0)))
        .unwrap();
    assert_eq!(draft.source(), BUDGET_SHEET);

    let cases = [
        (
            "lf",
            "version: 1\ndata:\n  A1: 1\n  A2: 1\n",
            "A1",
            CellEdit::Data(DataValue::Number(4.0)),
            "version: 1\ndata:\n  A1: 4\n  A2: 1\n",
        ),
        (
            "crlf",
            "version: 1\r\ndata:\r\n  A1: 1\r\n  A2: 1\r\n",
            "A2",
            CellEdit::Data(DataValue::Number(8.0)),
            "version: 1\r\ndata:\r\n  A1: 1\r\n  A2: 8\r\n",
        ),
        (
            "quoted-comma",
            "version: 1\ndata:\n  A1: \"Desk, large\"\n  A2: keep\n",
            "A1",
            CellEdit::Data(DataValue::Text("Chair, small".into())),
            "version: 1\ndata:\n  A1: \"Chair, small\"\n  A2: keep\n",
        ),
        (
            "escaped-quote",
            "version: 1\ndata:\n  A1: \"He said \\\"hi\\\"\"\n",
            "A1",
            CellEdit::Data(DataValue::Text("He said \"bye\"".into())),
            "version: 1\ndata:\n  A1: \"He said \\\"bye\\\"\"\n",
        ),
        (
            "unicode",
            "version: 1\ndata:\n  A1: \"Éclair\"\n",
            "A1",
            CellEdit::Data(DataValue::Text("Café".into())),
            "version: 1\ndata:\n  A1: Café\n",
        ),
        (
            "repeated",
            "version: 1\ndata:\n  A1: 2\n  A2: 2\n",
            "A2",
            CellEdit::Data(DataValue::Number(9.0)),
            "version: 1\ndata:\n  A1: 2\n  A2: 9\n",
        ),
        (
            "length-change",
            "version: 1\ndata:\n  A1: 2\n",
            "A1",
            CellEdit::Data(DataValue::Number(10.0)),
            "version: 1\ndata:\n  A1: 10\n",
        ),
        (
            "no-final-newline",
            "version: 1\ndata:\n  A1: 2",
            "A1",
            CellEdit::Data(DataValue::Number(5.0)),
            "version: 1\ndata:\n  A1: 5",
        ),
        (
            "formula",
            "version: 1\ndata:\n  A1: 2\nformulas:\n  B1: \"=A1*2\"\n",
            "B1",
            CellEdit::Formula("=A1*3".into()),
            "version: 1\ndata:\n  A1: 2\nformulas:\n  B1: \"=A1*3\"\n",
        ),
        (
            "table-field",
            "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,\"Desk\",2\n",
            "B1",
            CellEdit::Data(DataValue::Number(3.0)),
            "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,\"Desk\",3\n",
        ),
    ];

    for (label, before, address, edit, after) in cases {
        let mut draft = Draft::from_source(before).unwrap_or_else(|e| panic!("{label}: {e}"));
        let snapshot = draft.source().to_string();
        draft
            .replace(&snapshot, address, edit)
            .unwrap_or_else(|e| panic!("{label} edit: {e}"));
        assert_eq!(draft.source(), after, "{label}");
    }
}

#[test]
fn stale_and_invalid_edits_leave_source_untouched() {
    let mut draft = open_budget();
    let original = draft.source().to_string();
    draft
        .replace(&original, "B5", CellEdit::Data(DataValue::Number(3.0)))
        .unwrap();
    let after_first = draft.source().to_string();
    let stale = draft.replace(&original, "C6", CellEdit::Data(DataValue::Number(60.0)));
    assert!(stale.unwrap_err().reason.contains("stale"));
    assert_eq!(draft.source(), after_first);

    let invalid = draft.replace(&after_first, "D5", CellEdit::Formula("=NOW()".into()));
    assert!(invalid.is_err());
    assert_eq!(draft.source(), after_first);

    let unsupported = Draft::from_source("version: 2\ndata:\n  A1: 1\n");
    assert!(
        unsupported
            .unwrap_err()
            .reason
            .contains("unsupported version")
    );
}

#[test]
fn budget_crlf_round_trip_preserves_line_endings() {
    let crlf = BUDGET_SHEET.replace('\n', "\r\n");
    let path = write_temp("budget-crlf", &crlf);
    let mut draft = Draft::open_path(&path).unwrap();
    assert_eq!(draft.source(), crlf);
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "B5", CellEdit::Data(DataValue::Number(3.0)))
        .unwrap();
    assert_eq!(
        draft.source(),
        crlf.replacen("    5,\"Desk\",2,150", "    5,\"Desk\",3,150", 1)
    );
    assert!(draft.source().contains("\r\n"));
    assert!(!draft.source().replace("\r\n", "").contains('\n'));
    draft.save_to(&path).unwrap();
    let reopened = Draft::open_path(&path).unwrap();
    assert_eq!(reopened.source(), draft.source());
    assert_eq!(reopened.calculated().number("D9").unwrap(), 1400.0);
    let _ = fs::remove_file(&path);
}

#[test]
fn far_away_cell_stays_sparse() {
    let source = BUDGET_SHEET.replace("  A9: \"Total\"\n", "  A9: \"Total\"\n  XFD1000000: 42\n");
    let started = Instant::now();
    let mut draft = Draft::from_source(source.clone()).unwrap();
    let parse_elapsed = started.elapsed();
    assert_eq!(draft.sheet().cells.len(), 17);
    assert_eq!(
        draft.sheet().cell("XFD1000000").unwrap().kind,
        CellKind::Data(DataValue::Number(42.0))
    );
    let snapshot = draft.source().to_string();
    draft
        .replace(
            &snapshot,
            "XFD1000000",
            CellEdit::Data(DataValue::Number(43.0)),
        )
        .unwrap();
    assert_eq!(
        draft.source(),
        source.replace("XFD1000000: 42", "XFD1000000: 43")
    );
    eprintln!(
        "far-away parse+open {:?}; cells={}",
        parse_elapsed,
        draft.sheet().cells.len()
    );
}

fn dense_source() -> String {
    let mut source = String::from("version: 1\ndata:\n  items[10000]{row,A,B,C}:\n");
    for i in 0..10_000 {
        source.push_str(&format!("    {},{},item-{},{}\n", i + 1, i, i, i * 11));
    }
    source
}

#[test]
fn dense_table_measurements() {
    let source = dense_source();
    let bytes = source.len();
    let parse_started = Instant::now();
    let sheet = parse_sheet(&source).unwrap();
    let parse_elapsed = Instant::now() - parse_started;
    assert_eq!(sheet.cells.len(), 30_000);

    let mut draft = Draft::from_source(source.clone()).unwrap();
    let snapshot = draft.source().to_string();
    let edit_started = Instant::now();
    draft
        .replace(&snapshot, "C5000", CellEdit::Data(DataValue::Number(12.0)))
        .unwrap();
    let edit_elapsed = Instant::now() - edit_started;
    let (changed_old, changed_new) = changed_spans(&snapshot, draft.source());
    assert_eq!(
        draft.sheet().cell("C5000").unwrap().kind,
        CellKind::Data(DataValue::Number(12.0))
    );
    eprintln!(
        "dense 10000x3: source_bytes={bytes} parse={parse_elapsed:?} edit={edit_elapsed:?} replaced_bytes={changed_old} replacement_bytes={changed_new} before_len={} after_len={}",
        snapshot.len(),
        draft.source().len()
    );
    assert_eq!(changed_old, 5, "C5000 token 54989");
    assert_eq!(changed_new, 2, "C5000 token 12");
}

fn changed_spans(before: &str, after: &str) -> (usize, usize) {
    let prefix = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count()
        .min(before.len() - prefix)
        .min(after.len() - prefix);
    (
        before.len() - prefix - suffix,
        after.len() - prefix - suffix,
    )
}

#[test]
fn trailing_spaces_keep_exact_spans_and_unrelated_cells() {
    let table = "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,12,34   \n";
    let path = write_temp("trail-table", table);
    let mut draft = Draft::open_path(&path).unwrap();
    let a1 = draft.sheet().cell("A1").unwrap();
    assert_eq!(&table[a1.span.start..a1.span.end], "12");
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "A1", CellEdit::Data(DataValue::Number(9.0)))
        .unwrap();
    assert_eq!(
        draft.source(),
        "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,9,34   \n"
    );
    assert_eq!(
        draft.sheet().cell("A1").unwrap().kind,
        CellKind::Data(DataValue::Number(9.0))
    );
    assert_eq!(
        draft.sheet().cell("B1").unwrap().kind,
        CellKind::Data(DataValue::Number(34.0))
    );
    draft.save_to(&path).unwrap();
    let reopened = Draft::open_path(&path).unwrap();
    assert_eq!(reopened.source(), draft.source());
    assert_eq!(reopened.calculated().number("A1").unwrap(), 9.0);
    assert_eq!(reopened.calculated().number("B1").unwrap(), 34.0);
    let _ = fs::remove_file(&path);

    let standalone = "version: 1\ndata:\n  A1: 12 \n";
    let mut draft = Draft::from_source(standalone).unwrap();
    assert_eq!(
        &standalone[draft.sheet().cell("A1").unwrap().span.start
            ..draft.sheet().cell("A1").unwrap().span.end],
        "12"
    );
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "A1", CellEdit::Data(DataValue::Number(9.0)))
        .unwrap();
    assert_eq!(draft.source(), "version: 1\ndata:\n  A1: 9 \n");

    let unicode = "version: 1\ndata:\n  A1: Éclair \n";
    let mut draft = Draft::from_source(unicode).unwrap();
    let snapshot = draft.source().to_string();
    draft
        .replace(
            &snapshot,
            "A1",
            CellEdit::Data(DataValue::Text("Cake".into())),
        )
        .unwrap();
    assert_eq!(draft.source(), "version: 1\ndata:\n  A1: Cake \n");

    let one_space = "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,12,34 \n";
    let mut draft = Draft::from_source(one_space).unwrap();
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "A1", CellEdit::Data(DataValue::Number(9.0)))
        .unwrap();
    assert_eq!(
        draft.source(),
        "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,9,34 \n"
    );

    let formula = "version: 1\nformulas:\n  A1: \"=1+2\" \n";
    let mut draft = Draft::from_source(formula).unwrap();
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "A1", CellEdit::Formula("=2+2".into()))
        .unwrap();
    assert_eq!(draft.source(), "version: 1\nformulas:\n  A1: \"=2+2\" \n");
    assert_eq!(draft.calculated().number("A1").unwrap(), 4.0);

    let crlf = "version: 1\r\ndata:\r\n  items[1]{row,A,B}:\r\n    1,12,34   \r\n";
    let mut draft = Draft::from_source(crlf).unwrap();
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "A1", CellEdit::Data(DataValue::Number(9.0)))
        .unwrap();
    assert_eq!(
        draft.source(),
        "version: 1\r\ndata:\r\n  items[1]{row,A,B}:\r\n    1,9,34   \r\n"
    );
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "B1", CellEdit::Data(DataValue::Number(8.0)))
        .unwrap();
    assert_eq!(
        draft.source(),
        "version: 1\r\ndata:\r\n  items[1]{row,A,B}:\r\n    1,9,8   \r\n"
    );
}

#[test]
fn failed_trailing_space_edit_leaves_draft_untouched() {
    let source = "version: 1\ndata:\n  A1: 12 \n  A2: 7\n";
    let mut draft = Draft::from_source(source).unwrap();
    let before_source = draft.source().to_string();
    let before_a2 = draft.sheet().cell("A2").unwrap().kind.clone();
    let before_calc = draft.calculated().number("A2").unwrap();
    let err = draft
        .replace(
            &before_source,
            "A1",
            CellEdit::Data(DataValue::Number(f64::NAN)),
        )
        .unwrap_err();
    assert!(err.reason.contains("finite"));
    assert_eq!(draft.source(), before_source);
    assert_eq!(draft.sheet().cell("A2").unwrap().kind, before_a2);
    assert_eq!(draft.calculated().number("A2").unwrap(), before_calc);
}

#[test]
fn literal_error_text_is_not_an_engine_error() {
    let source = "version: 1\ndata:\n  A1: \"#N/A\"\n  A2: \"#DIV/0!\"\nformulas:\n  B1: \"=A1\"\n  B2: \"=A2\"\n  C1: \"=1/0\"\n";
    let draft = Draft::from_source(source).unwrap();
    assert_eq!(
        draft.calculated().get("A1").unwrap(),
        &Computed::Text("#N/A".into())
    );
    assert_eq!(
        draft.calculated().get("B1").unwrap(),
        &Computed::Text("#N/A".into())
    );
    assert_eq!(
        draft.calculated().get("A2").unwrap(),
        &Computed::Text("#DIV/0!".into())
    );
    assert_eq!(
        draft.calculated().get("B2").unwrap(),
        &Computed::Text("#DIV/0!".into())
    );
    assert_eq!(
        draft.calculated().get("C1").unwrap(),
        &Computed::Error("#DIV/0!".into())
    );
}

#[test]
fn large_numeric_display_round_trips() {
    let source = "\
version: 1
data:
  A1: 10000000000
  A2: -10000000000
  A3: 300
  A4: 1.5
formulas:
  B1: \"=A1*A1\"
  B2: \"=A2*A1\"
";
    let draft = Draft::from_source(source).unwrap();
    for address in ["A1", "A2", "A3", "A4", "B1", "B2"] {
        let number = draft.calculated().number(address).unwrap();
        let displayed = draft.calculated().display(address).unwrap();
        let parsed: f64 = displayed.parse().expect(&displayed);
        assert_eq!(parsed, number, "{address} displayed {displayed}");
        assert_ne!(displayed, "9223372036854775807");
        assert_ne!(displayed, "-9223372036854775808");
    }
    assert_eq!(draft.calculated().number("B1").unwrap(), 1e20);
    assert_eq!(draft.calculated().display("A3").unwrap(), "300");
    assert_eq!(draft.calculated().display("A4").unwrap(), "1.5");
}

#[test]
fn blank_separator_after_complete_table_is_accepted() {
    let source = "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,12,34\n\n  A2: \"Total\"\n";
    let sheet = parse_sheet(source).unwrap();
    assert_eq!(
        sheet.cell("A2").unwrap().kind,
        CellKind::Data(DataValue::Text("Total".into()))
    );
    let mut draft = Draft::from_source(source).unwrap();
    let snapshot = draft.source().to_string();
    draft
        .replace(&snapshot, "A1", CellEdit::Data(DataValue::Number(9.0)))
        .unwrap();
    assert_eq!(
        draft.source(),
        "version: 1\ndata:\n  items[1]{row,A,B}:\n    1,9,34\n\n  A2: \"Total\"\n"
    );
    assert!(expect_err("version: 1\ndata:\n  items[2]{row,A,B}:\n    1,12,34\n").contains("rows"));
    let extra = expect_err("version: 1\ndata:\n  items[1]{row,A,B}:\n    1,12,34\n    2,1,2\n");
    assert!(
        extra.contains("rows") || extra.contains("depth") || extra.contains("count"),
        "{extra}"
    );
    let malformed = expect_err("version: 1\ndata:\n  items[1]{row,A,B}:\n    1,12\n");
    assert!(
        malformed.contains("width") || malformed.contains("row values"),
        "{malformed}"
    );
}

#[test]
fn quoted_comma_is_not_split() {
    let source = "version: 1\ndata:\n  items[1]{row,A,B,C}:\n    5,\"Desk, standing\",2,150\n";
    let sheet = parse_sheet(source).unwrap();
    assert_eq!(
        sheet.cell("A5").unwrap().kind,
        CellKind::Data(DataValue::Text("Desk, standing".into()))
    );
    assert_eq!(
        sheet.cell("B5").unwrap().kind,
        CellKind::Data(DataValue::Number(2.0))
    );
}
