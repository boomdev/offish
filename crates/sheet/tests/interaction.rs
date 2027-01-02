use offish_sheet::{
    ClipboardPayload, Draft, PasteMode, SheetOp, is_future_version, parse_document,
};
use serde_json::json;

const BUDGET: &str = include_str!("../../../plans/phases/04-spreadsheets/fixtures/budget.sheet");

#[test]
fn linked_names_resolve_in_the_target_and_survive_local_rewrites() {
    let target = "version: 2\ndata:\n  A1: 7\n  A2: 8\n  B2: 18\nnamedRanges:\n  Rate: \"A1\"\n  Stock: \"A2:B2\"\n";
    let source = "version: 2\nformulas:\n  A1: \"='data.sheet'!rAtE*2\"\n  A2: \"=VLOOKUP(8,'data.sheet'!Stock,2,FALSE)\"\n  A3: \"='data.sheet'!Missing\"\n  A4: \"=SUM('data.sheet'!Rate)\"\nnamedRanges:\n  Rate: \"A1\"\n";
    let links = [offish_sheet::LinkedSheet {
        path: "data.sheet".into(),
        sheet: parse_document(target).unwrap(),
    }];
    let draft = Draft::desktop_linked(source.into(), &links).unwrap();
    for (address, value) in [("A1", "14"), ("A2", "18"), ("A3", "#REF!"), ("A4", "7")] {
        assert_eq!(draft.calculated().display(address).unwrap(), value);
    }
    let renamed = draft
        .apply_op(&SheetOp::NameRename {
            from: "Rate".into(),
            to: "LocalRate".into(),
        })
        .unwrap();
    assert!(renamed.source().contains("'data.sheet'!rAtE*2"));
    assert!(renamed.source().contains("'data.sheet'!Rate)"));
    assert_eq!(
        offish_sheet::file_links("='data.sheet'!Rate+"),
        ["data.sheet"]
    );
}

#[test]
fn styling_a_selection_patches_source_and_resets_only_display_properties() {
    let source = "version: 1\r\ndata:\r\n  A1: 7\r\nlayout:\r\n  merges[1]: \"A1:B1\"\r\n  styles:\r\n    A1:\r\n      bold: false\r\n      customLabel: keep";
    let draft = Draft::desktop(source.into()).unwrap();
    let op = |style| {
        SheetOp::from_value(&json!({"type":"style", "range":"A1:B2", "style":style})).unwrap()
    };
    let styled = draft
        .apply_op(&op(
            json!({"bold":true,"fontSize":14,"align":"center","numberFormat":"#,##0.00"}),
        ))
        .unwrap();
    for address in ["A1", "A2", "B2"] {
        assert_eq!(styled.sheet().styles[address]["bold"], true);
        assert_eq!(styled.sheet().styles[address]["fontSize"], 14);
    }
    assert!(styled.sheet().styles.get("B1").is_none());
    let reset = styled
        .apply_op(&op(
            json!({"bold":null,"fontSize":null,"align":null,"numberFormat":null}),
        ))
        .unwrap();
    assert_eq!(reset.sheet().styles, json!({"A1":{"customLabel":"keep"}}));
    assert!(
        reset
            .source()
            .starts_with("version: 1\r\ndata:\r\n  A1: 7\r\n")
    );
    assert!(reset.source().ends_with("customLabel: keep"));
    assert!(draft.apply_op(&op(json!({"customLabel":null}))).is_err());
}

#[test]
fn spaced_references_keep_exact_spans_in_calculation_and_rewrites() {
    let source = "version: 2\ndata:\n  A1: 2\n  B1: 3\nformulas:\n  C1: \"=A1 + B$1 + Rate \"\nnamedRanges:\n  Rate: \"A1\"\n";
    let draft = Draft::desktop(source.into()).unwrap();
    assert_eq!(draft.calculated().number("C1").unwrap(), 7.);
    let renamed = draft
        .apply_op(&SheetOp::NameRename {
            from: "Rate".into(),
            to: "Cost".into(),
        })
        .unwrap();
    assert!(renamed.source().contains("=A1 + B$1 + Cost "));
    let shifted = renamed.insert_axis("row", 1, 1).unwrap();
    assert!(shifted.source().contains("=A2 + B$2 + Cost "));
    assert_eq!(shifted.calculated().number("C2").unwrap(), 7.);
}

#[test]
fn formula_ranges_do_not_report_their_endpoints_as_separate_references() {
    use offish_sheet::{RefTarget, scan_formula_tolerant};
    for formula in [
        "=SUM(D5:D7)+D5",
        "=VLOOKUP(1,D5:D7,1,FALSE)+D5",
        "=SUM(D5:D7)+D5+",
        "='$data.sheet'!D5:D7+D5",
    ] {
        let scan = scan_formula_tolerant(formula);
        assert!(
            matches!(&scan.refs[..], [RefTarget::Range { start, end, .. }, RefTarget::Cell(cell)]
                if start.a1() == "D5" && end.a1() == "D7" && cell.a1() == "D5"),
            "{formula}: {:?}",
            scan.refs
        );
    }
}

#[test]
fn v1_and_v2_and_future_versions() {
    let v1 = Draft::desktop(BUDGET.into()).unwrap();
    assert_eq!(v1.sheet().version, 1);
    assert_eq!(v1.calculated().number("D9").unwrap(), 1250.);
    let v2 = Draft::desktop(
        "version: 2\nnamedRanges:\n  Qty: \"B5\"\ndata:\n  B5: 2\nformulas:\n  A1: \"=Qty\"\n"
            .into(),
    )
    .unwrap();
    assert_eq!(v2.calculated().number("A1").unwrap(), 2.);
    assert!(Draft::desktop("version: 3\n".into()).is_err());
    assert!(is_future_version("version: 3\n"));
    assert!(parse_document("version: 1\nnamedRanges:\n  Qty: \"B5\"\n").is_err());
}

#[test]
fn upgrade_restore_and_crlf() {
    for sep in ["\n", "\r\n"] {
        let source = BUDGET.replace('\n', sep);
        let draft = Draft::desktop(source.clone()).unwrap();
        let upgraded = draft.apply_op(&SheetOp::Upgrade).unwrap();
        assert!(upgraded.source().contains("version: 2"));
        assert_eq!(upgraded.source().contains("\r\n"), sep == "\r\n");
        assert_eq!(upgraded.calculated().number("D9").unwrap(), 1250.);
        let named = upgraded
            .apply_op(&SheetOp::NameCreate {
                name: "Total".into(),
                range: "D9".into(),
            })
            .unwrap();
        assert!(named.source().contains("Total"));
        let back = Draft::desktop(source).unwrap();
        assert_eq!(back.source(), BUDGET.replace('\n', sep));
    }
}

#[test]
fn vlookup_absolute_and_fill() {
    let source = "version: 1\ndata:\n  A1: 10\n  A2: 20\n  A3: 30\n  B1: \"a\"\n  B2: \"b\"\n  B3: \"c\"\n  C1: 1\n  C2: 2\nformulas:\n  D1: \"=VLOOKUP(20,A1:B3,2,FALSE)\"\n  D2: \"=VLOOKUP(25,$A$1:$B$3,2)\"\n  E1: \"=$C1+C$2\"\n";
    let draft = Draft::desktop(source.into()).unwrap();
    assert_eq!(draft.calculated().display("D1").unwrap(), "b");
    assert_eq!(draft.calculated().display("D2").unwrap(), "b");
    assert_eq!(draft.calculated().number("E1").unwrap(), 3.);
    let filled = draft.filled("C1:C2", "C1:C4").unwrap();
    assert_eq!(filled.calculated().number("C3").unwrap(), 3.);
    assert_eq!(filled.calculated().number("C4").unwrap(), 4.);
}

#[test]
fn structural_insert_rewrites_formulas_and_tables() {
    let draft = Draft::desktop(BUDGET.into()).unwrap();
    let inserted = draft.insert_axis("row", 6, 1).unwrap();
    assert!(inserted.source().contains("=B6*C6") || inserted.source().contains("=B7*C7"));
    assert_eq!(inserted.calculated().number("D10").unwrap(), 1250.);
    let deleted = inserted.delete_axis("row", 6, 1).unwrap();
    assert_eq!(deleted.calculated().number("D9").unwrap(), 1250.);
}

#[test]
fn structural_insert_shifts_absolute_and_mixed_local_references_but_not_links() {
    let draft = Draft::desktop(
        "version: 2\ndata:\n  A2: 1\n  B2: 2\nformulas:\n  C1: \"=$A$2+A$2+$A2\"\n  D1: \"='other.sheet'!$A$2\"\n"
            .into(),
    )
    .unwrap();
    let inserted = draft.insert_axis("row", 2, 1).unwrap();
    assert!(inserted.source().contains("=$A$3+A$3+$A3"));
    assert!(inserted.source().contains("'other.sheet'!$A$2"));
}

#[test]
fn inserting_a_column_preserves_vlookup_return_columns_and_range_spacing() {
    let source = "version: 2\ndata:\n  A2: 10\n  B2: 20\n  C2: 30\nnamedRanges:\n  Prices: \"A2:C2\"\nformulas:\n  D1: \"=VLOOKUP(10, $A$2 : C2, 2, FALSE)\"  \n  E1: \"=VLOOKUP(10, Prices, 3, FALSE)\"\n  F1: \"=SUM(a2 : $C$2)\"\n";
    let draft = Draft::desktop(source.into()).unwrap();
    let inserted = draft.insert_axis("column", 2, 1).unwrap();
    assert!(
        inserted
            .source()
            .contains("E1: \"=VLOOKUP(10, $A$2 : D2, 3, FALSE)\"  ")
    );
    assert!(
        inserted
            .source()
            .contains("F1: \"=VLOOKUP(10, Prices, 4, FALSE)\"")
    );
    assert!(inserted.source().contains("G1: \"=SUM(a2 : $D$2)\""));
    assert_eq!(inserted.calculated().number("E1").unwrap(), 20.);
    assert_eq!(inserted.calculated().number("F1").unwrap(), 30.);
    assert_eq!(inserted.calculated().number("G1").unwrap(), 60.);
    let dynamic = Draft::desktop(source.replace("Prices, 3", "Prices, 1+2")).unwrap();
    assert!(dynamic.insert_axis("column", 2, 1).is_err());
}

#[test]
fn deleting_columns_preserves_vlookup_return_columns_for_local_tables() {
    let source = "version: 2\ndata:\n  B2: 10\n  C2: 20\n  D2: 30\n  E2: 40\n  F2: 50\nnamedRanges:\n  Prices: \"B2:F2\"\nformulas:\n  G1: \"=VLOOKUP(10, $B$2 : F2, 4, FALSE)\"  \n  H1: \"=VLOOKUP(10, Prices, 5, FALSE)\"\n  I1: \"=VLOOKUP(10, Prices, 1, FALSE)\"\n";
    let draft = Draft::desktop(source.into()).unwrap();

    let deleted = draft
        .apply_op(&SheetOp::Delete {
            axis: "column".into(),
            index: 3,
            count: 2,
        })
        .unwrap();
    assert!(
        deleted
            .source()
            .contains("E1: \"=VLOOKUP(10, $B$2 : D2, 2, FALSE)\"  ")
    );
    assert!(
        deleted
            .source()
            .contains("F1: \"=VLOOKUP(10, Prices, 3, FALSE)\"")
    );
    assert!(
        deleted
            .source()
            .contains("G1: \"=VLOOKUP(10, Prices, 1, FALSE)\"")
    );
    assert_eq!(deleted.calculated().number("E1").unwrap(), 40.);
    assert_eq!(deleted.calculated().number("F1").unwrap(), 50.);
    assert_eq!(deleted.calculated().number("G1").unwrap(), 10.);

    let before = draft.delete_axis("column", 1, 1).unwrap();
    assert!(
        before
            .source()
            .contains("F1: \"=VLOOKUP(10, $A$2 : E2, 4, FALSE)\"")
    );
    assert_eq!(before.calculated().number("F1").unwrap(), 40.);

    let removed = draft.delete_axis("column", 5, 1).unwrap();
    assert!(
        removed
            .source()
            .contains("F1: \"=VLOOKUP(10, $B$2 : E2, #REF!, FALSE)\"")
    );
    assert_eq!(removed.calculated().display("F1").unwrap(), "#REF!");
    assert_eq!(removed.calculated().number("G1").unwrap(), 50.);
    let table_removed = draft.delete_axis("column", 2, 5).unwrap();
    assert_eq!(table_removed.calculated().display("B1").unwrap(), "#REF!");
    assert_eq!(table_removed.calculated().display("C1").unwrap(), "#REF!");

    let dynamic = Draft::desktop(source.replace("Prices, 5", "Prices, 3+2")).unwrap();
    assert!(dynamic.delete_axis("column", 3, 1).is_err());
}

#[test]
fn move_range_is_atomic_on_overlap_and_moves_references_without_copy_translation() {
    use offish_sheet::{Address, MergeRange};
    let draft = Draft::desktop(
        "version: 2\ndata:\n  A1: 10\n  B1: 20\n  D1: 30\nformulas:\n  F1: \"=$A$1+B1+D1\"\n  G1: \"=A1+$B$1\"\n"
            .into(),
    )
    .unwrap();
    let moved = draft
        .move_range(
            MergeRange::parse("A1:B1").unwrap(),
            Address::parse("B1").unwrap(),
        )
        .unwrap();
    assert!(moved.source().contains("B1: 10"));
    assert!(moved.source().contains("C1: 20"));
    assert!(!moved.source().contains("A1: 10"));
    assert!(moved.source().contains("=$B$1+C1+D1"));
    assert!(moved.source().contains("=B1+$C$1"));
    assert_eq!(moved.calculated().number("B1").unwrap(), 10.);
    assert_eq!(moved.calculated().number("C1").unwrap(), 20.);
}

#[test]
fn move_range_handles_table_backed_cells_without_losing_values() {
    use offish_sheet::{Address, MergeRange};
    let draft = Draft::desktop(BUDGET.into()).unwrap();
    let moved = draft
        .move_range(
            MergeRange::parse("B5:C6").unwrap(),
            Address::parse("F5").unwrap(),
        )
        .unwrap();
    assert_eq!(moved.calculated().number("F5").unwrap(), 2.);
    assert_eq!(moved.calculated().number("G5").unwrap(), 150.);
    assert_eq!(moved.calculated().number("F6").unwrap(), 4.);
    assert_eq!(moved.calculated().number("G6").unwrap(), 50.);
    assert!(moved.source().contains("D5: \"=F5*G5\""));
    assert!(moved.source().contains("    5,\"Desk\",null,null"));
    assert!(moved.source().contains("    7,\"Monitor\",3,250"));
    assert_eq!(moved.calculated().number("D5").unwrap(), 300.);
}

#[test]
fn moving_a_merge_preserves_its_style_name_and_references() {
    use offish_sheet::{Address, MergeRange};
    let source = "version: 2\r\ndata:\r\n  A2: 10\r\n  E2: 9\r\nnamedRanges:\r\n  Merged: \"A2:B2\"\r\nformulas:\r\n  A1: \"=A2+$B$2+SUM(A2:B2)\"\r\n  B1: \"='other.sheet'!A2\"\r\nlayout:\r\n  merges[1]: \"A2:B2\"\r\n  styles:\r\n    A2:\r\n      color: \"#444444\"\r\n    E2:\r\n      bold: false";
    let draft = Draft::desktop(source.into()).unwrap();
    let next = draft
        .move_range(
            MergeRange::parse("A2:B2").unwrap(),
            Address::parse("D2").unwrap(),
        )
        .unwrap();
    assert!(next.source().contains("merges[1]: \"D2:E2\""));
    assert!(next.source().contains("Merged: \"D2:E2\""));
    assert!(next.source().contains("=D2+$E$2+SUM(D2:E2)"));
    assert!(next.source().contains("'other.sheet'!A2"));
    assert!(
        next.source()
            .ends_with("    D2:\r\n      color: \"#444444\"")
    );
    assert_eq!(next.calculated().number("A1").unwrap(), 20.);
}

#[test]
fn clipboard_round_trip_and_modes() {
    let draft = Draft::desktop(BUDGET.into()).unwrap();
    let payload = offish_sheet::copy_range(&draft, "B5:C6").unwrap();
    assert!(payload.text.contains('\t'));
    let pasted = paste_range_at(&draft, "B5", PasteMode::All, &payload);
    assert_eq!(pasted.calculated().number("D9").unwrap(), 1250.);
    let values = ClipboardPayload {
        text: "9\t8".into(),
        html: None,
        offish: None,
    };
    let next = offish_sheet::paste_range(&draft, "B5", PasteMode::Values, &values).unwrap();
    assert_eq!(next.calculated().number("B5").unwrap(), 9.);
}

fn paste_range_at(
    draft: &Draft,
    origin: &str,
    mode: PasteMode,
    payload: &ClipboardPayload,
) -> Draft {
    offish_sheet::paste_range(draft, origin, mode, payload).unwrap()
}

#[test]
fn linked_files_missing_and_cycles() {
    let rates = Draft::desktop("version: 2\ndata:\n  B2: 4\n".into()).unwrap();
    let sheet = Draft::desktop_linked(
        "version: 2\nformulas:\n  A1: \"='inputs/rates.sheet'!B2\"\n".into(),
        &[offish_sheet::LinkedSheet {
            path: "inputs/rates.sheet".into(),
            sheet: rates.sheet().clone(),
        }],
    )
    .unwrap();
    assert_eq!(sheet.calculated().number("A1").unwrap(), 4.);
    let missing =
        Draft::desktop("version: 2\nformulas:\n  A1: \"='missing.sheet'!B2\"\n".into()).unwrap();
    assert!(matches!(
        missing.calculated().get("A1").unwrap(),
        offish_sheet::Computed::Error(_)
    ));
}

#[test]
fn delete_shrinks_ranges_and_removed_names() {
    let draft = Draft::desktop(
        "version: 2\nnamedRanges:\n  Qty: \"A2\"\ndata:\n  A1: 1\n  A2: 2\nformulas:\n  D1: \"=SUM(A1:A2)\"\n  D2: \"=Qty\"\n"
            .into(),
    )
    .unwrap();
    let deleted = draft.delete_axis("row", 2, 1).unwrap();
    assert!(deleted.source().contains("=SUM(A1:A1)") || deleted.source().contains("#REF!"));
    assert!(!deleted.source().contains("A1:#REF!"));
    assert!(
        deleted.source().contains("#REF!") || deleted.sheet().named_range("Qty").is_none(),
        "{}",
        deleted.source()
    );
}

#[test]
fn linked_edit_keeps_snapshot_and_transitive_values() {
    let c = Draft::desktop("version: 2\ndata:\n  A1: 4\n".into()).unwrap();
    let b = Draft::desktop("version: 2\nformulas:\n  A1: \"='c.sheet'!A1\"\n".into()).unwrap();
    let a = Draft::desktop_linked_at(
        "version: 2\ndata:\n  B1: 1\nformulas:\n  A1: \"='b.sheet'!A1\"\n".into(),
        &[
            offish_sheet::LinkedSheet {
                path: "b.sheet".into(),
                sheet: b.sheet().clone(),
            },
            offish_sheet::LinkedSheet {
                path: "c.sheet".into(),
                sheet: c.sheet().clone(),
            },
        ],
        Some("a.sheet".into()),
    )
    .unwrap();
    assert_eq!(a.calculated().number("A1").unwrap(), 4.);
    let edited = a.edited("B1", offish_sheet::grid_input("2")).unwrap();
    assert_eq!(edited.calculated().number("A1").unwrap(), 4.);
}

#[test]
fn vlookup_excel_corpus() {
    let source = "version: 1\ndata:\n  A1: \"Apple\"\n  A2: \"apple\"\n  A3: \"apricot\"\n  B1: 1\n  B2: 2\n  B3: 3\nformulas:\n  C1: \"=VLOOKUP(\\\"APPLE\\\",A1:B3,2,FALSE)\"\n  C2: \"=VLOOKUP(\\\"ap*\\\",A1:B3,2,FALSE)\"\n  C3: \"=VLOOKUP(\\\"apple\\\",A1:B3,2,FALSE)\"\n  C4: \"=VLOOKUP(\\\"missing\\\",A1:B3,2,FALSE)\"\n  C5: \"=VLOOKUP(\\\"apple\\\",A1:B3,0,FALSE)\"\n  C6: \"=VLOOKUP(\\\"apple\\\",A1:B3,2,TRUE)\"\n";
    let draft = Draft::desktop(source.into()).unwrap();
    assert_eq!(draft.calculated().display("C1").unwrap(), "1");
    assert_eq!(draft.calculated().display("C2").unwrap(), "1");
    assert_eq!(draft.calculated().display("C3").unwrap(), "1");
    assert!(matches!(
        draft.calculated().get("C4").unwrap(),
        offish_sheet::Computed::Error(_)
    ));
    assert!(matches!(
        draft.calculated().get("C5").unwrap(),
        offish_sheet::Computed::Error(_)
    ));
    let _ = draft.calculated().display("C6");
}

#[test]
fn html_formula_and_sparse_clear() {
    let draft = Draft::desktop(BUDGET.into()).unwrap();
    let payload = ClipboardPayload {
        text: "3".into(),
        html: Some(
            "<table><tr><td x:fmla=\"=1+2\" style=\"font-weight:bold\">3</td></tr></table>".into(),
        ),
        offish: None,
    };
    let all = offish_sheet::paste_range(&draft, "E1", PasteMode::All, &payload).unwrap();
    assert_eq!(all.calculated().number("E1").unwrap(), 3.);
    let formulas = offish_sheet::paste_range(&draft, "E2", PasteMode::Formulas, &payload).unwrap();
    assert_eq!(formulas.calculated().number("E2").unwrap(), 3.);
    let cleared = draft.cleared("A1:XFD1").unwrap();
    assert!(
        !cleared
            .sheet()
            .cells
            .contains_key(&offish_sheet::Address::parse("A1").unwrap())
    );
    assert!(offish_sheet::copy_range(&draft, "A1:XFD1048576").is_err());
}

#[test]
fn column_insert_preserves_unrelated_text_and_rejects_merge_overflow() {
    let source = "version: 1\ndata:\n  A1: \"keep {row,A}\"\n";
    let draft = Draft::desktop(source.into()).unwrap();
    let inserted = draft.insert_axis("column", 1, 1).unwrap();
    assert!(inserted.source().contains("B1: \"keep {row,A}\""));
    assert!(!inserted.source().contains("keep {row,B}"));
    let edge = Draft::desktop("version: 1\nlayout:\n  merges[1]: \"XFC1:XFD1\"\n".into()).unwrap();
    assert!(edge.insert_axis("column", 16382, 1).is_err());
}

#[test]
fn row_insert_only_patches_shifted_row_tokens_in_table_records() {
    let source = "version: 1\r\ndata:\r\n  rows[2]{row,A,B}:\r\n    1e0,1,\"keep, this\"  \r\n    3e0,2,\"and this\"  ";
    let draft = Draft::desktop(source.into()).unwrap();
    let inserted = draft.insert_axis("row", 2, 1).unwrap();
    assert_eq!(inserted.source(), source.replace("3e0,2", "4,2"));
    assert_eq!(inserted.calculated().number("A4").unwrap(), 2.);
}

#[test]
fn merge_operations_preserve_content_and_layout() {
    let source = "version: 1\r\ndata:\r\n  A1: \"Title\"\r\n  C1: 2\r\nlayout:\r\n  # keep\r\n  styles:\r\n    B1:\r\n      bold: true";
    let draft = Draft::desktop(source.into()).unwrap();
    let apply = |draft: &Draft, kind, range| {
        let op = SheetOp::from_value(&json!({"type":kind, "range":range})).unwrap();
        draft.apply_op(&op)
    };
    assert!(apply(&draft, "merge", "A1:C1").is_err());
    let merged = apply(&draft, "merge", "A1:B2").unwrap();
    assert_eq!(
        merged.source(),
        source.replace("layout:\r\n", "layout:\r\n  merges[1]: \"A1:B2\"\r\n")
    );
    assert_eq!(merged.calculated().display("A1").unwrap(), "Title");
    assert!(apply(&merged, "merge", "B2:C2").is_err());
    let unmerged = apply(&merged, "unmerge", "A1:B2").unwrap();
    assert!(unmerged.sheet().merges.is_empty());
    assert_eq!(unmerged.sheet().styles, draft.sheet().styles);
    assert_eq!(unmerged.calculated().number("C1").unwrap(), 2.);
    assert_eq!(unmerged.source(), source);
}

#[test]
fn format_paste_keeps_layout_comments_and_reads_css() {
    let source = "version: 1\r\ndata:\r\n  A1: \"keep\"  \r\nlayout:\r\n  # keep comment\r\n  styles:\r\n    A1:\r\n      bold: true\r\n    C1:\r\n      bold: false  \r\n  # between styles\r\n";
    let draft = Draft::desktop(source.into()).unwrap();
    let payload = ClipboardPayload {
        text: "x".into(),
        html: Some(
            "<table><tr><td style=\"font-weight:normal;color:#FF0000\">x</td></tr></table>".into(),
        ),
        offish: None,
    };
    let next = offish_sheet::paste_range(&draft, "B1", PasteMode::Format, &payload).unwrap();
    assert!(next.source().contains("# keep comment"));
    assert!(next.source().contains("# between styles"));
    assert!(next.source().contains("      bold: false  \r\n"));
    assert!(next.source().contains("\"keep\"  "));
    let style = next.sheet().styles.get("B1").unwrap();
    assert_eq!(style.get("bold"), None);
    assert_eq!(style.get("color").and_then(|v| v.as_str()), Some("#FF0000"));
}

#[test]
fn html_paste_keeps_line_breaks_and_blank_cells() {
    let source = "version: 1\ndata:\n  A1: 1\n  B1: 2\n  C1: \"\"\n";
    let draft = Draft::desktop(source.into()).unwrap();
    let payload = ClipboardPayload {
        text: "firstsecond\t".into(),
        html: Some(
            "<table><tr><td style=\"font-weight:bold\">first<br>second</td><td></td></tr></table>"
                .into(),
        ),
        offish: None,
    };
    let next = offish_sheet::paste_range(&draft, "A1", PasteMode::All, &payload).unwrap();
    let a1 = next
        .sheet()
        .cells
        .get(&offish_sheet::Address::parse("A1").unwrap())
        .unwrap();
    assert_eq!(a1.kind.input(), "first\nsecond");
    assert!(next.source().contains("first\\nsecond") || next.source().contains("first\nsecond"));
    assert!(
        !next
            .sheet()
            .cells
            .contains_key(&offish_sheet::Address::parse("B1").unwrap())
    );
    let empty_text = ClipboardPayload {
        text: "".into(),
        html: None,
        offish: Some(
            "{\"offishSheetClipboard\":1,\"origin\":{\"row\":1,\"column\":1},\"rows\":[[{\"kind\":\"text\",\"input\":\"\",\"value\":\"\",\"formula\":null,\"style\":null,\"resetStyle\":false,\"empty\":false}]]}"
                .into(),
        ),
    };
    let typed = offish_sheet::paste_range(&draft, "A1", PasteMode::Values, &empty_text).unwrap();
    let owned = typed
        .sheet()
        .cells
        .get(&offish_sheet::Address::parse("A1").unwrap())
        .unwrap();
    assert!(matches!(
        owned.kind,
        offish_sheet::CellKind::Data(offish_sheet::DataValue::Text(ref text)) if text.is_empty()
    ));
}

#[test]
fn offish_format_paste_resets_default_formatted_cells() {
    let source = "version: 1\ndata:\n  A1: 1\n  B1: 2\nlayout:\n  # keep\n  styles:\n    B1:\n      bold: true\n    C1:\n      color: \"#112233\"\n";
    let draft = Draft::desktop(source.into()).unwrap();
    let payload = offish_sheet::copy_range(&draft, "A1").unwrap();
    let next = offish_sheet::paste_range(&draft, "B1", PasteMode::Format, &payload).unwrap();
    assert!(next.sheet().styles.get("B1").is_none());
    assert_eq!(
        next.sheet()
            .styles
            .get("C1")
            .and_then(|style| style.get("color"))
            .and_then(|value| value.as_str()),
        Some("#112233")
    );
    assert!(next.source().contains("# keep"));
}

#[test]
fn clipboard_modes_patch_first_layout_child_without_discarding_inert_styles() {
    let source = concat!(
        "version: 1\r\n",
        "data:\r\n  A2: 3\r\n  B1: 4\r\n  C1: \"keep\"\r\n",
        "formulas:\r\n  B2: \"=A2+1\"\r\n",
        "layout:\r\n  \"styles\":\r\n",
        "    \"B1\":\r\n      bold: true\r\n      # note\r\n      customLabel: keep  ",
    );
    let draft = Draft::desktop(source.into()).unwrap();
    let payload = offish_sheet::copy_range(&draft, "A2:B2").unwrap();
    let paste = |mode| offish_sheet::paste_range(&draft, "B1", mode, &payload).unwrap();
    let format = paste(PasteMode::Format);
    assert_eq!(format.source(), source.replace("      bold: true\r\n", ""));
    assert_eq!(format.calculated().number("B1").unwrap(), 4.);
    assert_eq!(format.calculated().display("C1").unwrap(), "keep");
    let values = paste(PasteMode::Values);
    assert_eq!(values.calculated().number("B1").unwrap(), 3.);
    assert_eq!(values.calculated().number("C1").unwrap(), 4.);
    assert_eq!(values.sheet().styles, draft.sheet().styles);
    let formulas = paste(PasteMode::Formulas);
    assert_eq!(formulas.calculated().number("B1").unwrap(), 4.);
    assert_eq!(formulas.calculated().number("C1").unwrap(), 5.);
    assert_eq!(formulas.sheet().styles, draft.sheet().styles);
    let all = paste(PasteMode::All);
    assert_eq!(all.calculated().number("B1").unwrap(), 3.);
    assert_eq!(all.calculated().number("C1").unwrap(), 4.);
    assert_eq!(all.sheet().styles, format.sheet().styles);

    let html = ClipboardPayload {
        html: Some(
            concat!(
                "<table><tr><td style='white-space:nowrap;color:#FF0000'>a</td>",
                "<td style='font-weight:bold'>b</td></tr></table>",
            )
            .into(),
        ),
        ..ClipboardPayload::default()
    };
    let formatted = offish_sheet::paste_range(&draft, "B1", PasteMode::Format, &html).unwrap();
    assert_eq!(
        formatted.source(),
        format!("{source}\r\n      color: \"#FF0000\"\r\n    C1:\r\n      bold: true")
    );
    assert!(formatted.sheet().styles["B1"]["bold"].as_bool().unwrap());
    let unsupported = ClipboardPayload {
        html: Some("<table><tr><td style='white-space:nowrap'>a</td></tr></table>".into()),
        ..ClipboardPayload::default()
    };
    assert!(offish_sheet::paste_range(&draft, "B1", PasteMode::Format, &unsupported).is_err());
    let values_then_styles =
        offish_sheet::paste_range(&draft, "B1", PasteMode::All, &unsupported).unwrap();
    assert_eq!(values_then_styles.sheet().styles, draft.sheet().styles);
}

#[test]
fn html_paste_keeps_mixed_header_and_data_cells_in_their_columns() {
    let draft = Draft::desktop("version: 1\ndata:\n  B2: 9\n".into()).unwrap();
    let payload = ClipboardPayload {
        html: Some(
            concat!(
                "<table><thead><tr><th>Title</th>",
                "<td style='font-weight:bold' x:num='12'>12.00</td></tr></thead>",
                "<tbody><tr><TH>First<BR />second &lt;br&gt;</TH><td></td></tr></tbody></table>",
            )
            .into(),
        ),
        ..ClipboardPayload::default()
    };
    let next = offish_sheet::paste_range(&draft, "A1", PasteMode::All, &payload).unwrap();
    assert_eq!(next.calculated().display("A1").unwrap(), "Title");
    assert_eq!(next.calculated().number("B1").unwrap(), 12.);
    assert_eq!(
        next.calculated().display("A2").unwrap(),
        "First\nsecond <br>"
    );
    assert!(next.calculated().get("B2").is_err());
    assert_eq!(next.sheet().styles["B1"]["bold"].as_bool(), Some(true));
}

#[test]
fn paste_upgrade_uses_written_formulas_not_clipboard_substrings() {
    let source = "version: 1\ndata:\n  A1: 1\n";
    let values = SheetOp::from_value(&json!({
        "type": "paste",
        "origin": "A1",
        "mode": "values",
        "payload": {"text": "see rates.sheet'!A1", "html": null, "offish": null}
    }))
    .unwrap();
    assert!(!offish_sheet::operation_needs_upgrade(source, &values).unwrap());
    let formulas = SheetOp::from_value(&json!({
        "type": "paste",
        "origin": "A1",
        "mode": "formulas",
        "payload": {
            "text": "4",
            "html": "<table><tr><td x:fmla=\"='rates.SHEET' !B2\">4</td></tr></table>",
            "offish": null
        }
    }))
    .unwrap();
    assert!(offish_sheet::operation_needs_upgrade(source, &formulas).unwrap());
    let spaced = SheetOp::from_value(&json!({
        "type": "paste",
        "origin": "B1",
        "mode": "all",
        "payload": {
            "text": "4",
            "html": null,
            "offish": "{\"offishSheetClipboard\":1,\"origin\":{\"row\":1,\"column\":1},\"rows\":[[{\"kind\":\"formula\",\"input\":\"='rates.sheet' !B2\",\"value\":\"4\",\"formula\":\"='rates.sheet' !B2\",\"style\":null,\"empty\":false}]]}"
        }
    }))
    .unwrap();
    assert!(offish_sheet::operation_needs_upgrade(source, &spaced).unwrap());
}

#[test]
fn operations_parse_from_json() {
    let op = SheetOp::from_value(&json!({"type":"clear","range":"B5:C5"})).unwrap();
    let draft = Draft::desktop(BUDGET.into()).unwrap();
    let cleared = draft.apply_op(&op).unwrap();
    assert!(
        !cleared
            .sheet()
            .cells
            .contains_key(&offish_sheet::Address::parse("B5").unwrap())
    );
}

#[test]
fn resizing_patches_only_the_axis_entry_and_preserves_a_leading_style_block() {
    let source = "version: 2\r\nlayout:\r\n  styles:\r\n    A1:\r\n      numberFormat: \"#,##0.0\"\r\n  rowHeights:\r\n    \"2\": 33  ";
    let draft = Draft::desktop(source.into()).unwrap();
    let row = draft.resized("row", 2, 45.).unwrap();
    assert_eq!(row.source(), source.replace("33", "45"));
    let column = row.resized("column", 1, 150.).unwrap();
    assert_eq!(column.sheet().styles, draft.sheet().styles);
    assert_eq!(column.sheet().column_widths[&1], 150.);
    assert_eq!(
        column.resized("column", 1, 114.).unwrap().source(),
        row.source()
    );
    assert_eq!(
        draft.resized("row", 2, 28.).unwrap().source(),
        source.split("\r\n  rowHeights:").next().unwrap()
    );
    assert!(!column.source().ends_with('\n'));
}
