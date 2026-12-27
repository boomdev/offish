use offish_sheet::{Computed, Draft, grid_input, is_future_version};
const BUDGET: &str = include_str!("../../../plans/phases/04-spreadsheets/fixtures/budget.sheet");

fn edit(draft: &Draft, address: &str, input: &str) -> Draft {
    draft.edited(address, grid_input(input)).unwrap()
}

#[test]
fn budget_grid_source_and_reopen() {
    for sep in ["\n", "\r\n"] {
        let source = BUDGET.replace('\n', sep);
        let draft = Draft::desktop(source.clone()).unwrap();
        assert_eq!(draft.calculated().number("D9").unwrap(), 1250.);
        let draft = edit(&draft, "B5", "3");
        assert_eq!(draft.source(), source.replace(",2,150", ",3,150"));
        assert_eq!(draft.calculated().number("D9").unwrap(), 1400.);
        let reopened = Draft::desktop(draft.source().replace(",4,50", ",4,60")).unwrap();
        assert_eq!(reopened.calculated().number("D9").unwrap(), 1440.);
        assert!(draft.edited("B1", grid_input("covered")).is_err());
        let cleared = edit(&draft, "B5", "");
        assert!(cleared.source().contains(",null,150"));
        assert_eq!(edit(&cleared, "B5", "3").source(), draft.source());
        let formula = edit(&draft, "B5", "=1+2");
        assert_eq!(formula.calculated().number("D9").unwrap(), 1400.);
        let text = edit(&formula, "B5", "'=1+2");
        assert_eq!(text.calculated().display("B5").unwrap(), "=1+2");
    }
}

#[test]
fn insert_convert_clear_and_preserve_endings() {
    for source in ["version: 1", "version: 1\r\n", "# 😀\nversion: 1\n"] {
        let draft = Draft::desktop(source.into()).unwrap();
        let data = edit(&draft, "XFD1000000", "'002");
        assert_eq!(data.calculated().display("XFD1000000").unwrap(), "002");
        let formula = edit(&data, "XFD1000000", "=2*4");
        assert_eq!(formula.calculated().number("XFD1000000").unwrap(), 8.);
        let empty = edit(&formula, "XFD1000000", "");
        assert_eq!(empty.source(), source);
        let value = edit(&draft, "A1", "'");
        assert_eq!(value.sheet().cell("A1").unwrap().kind.input(), "'");
    }
}

#[test]
fn unsupported_stays_inert_and_can_be_repaired() {
    let draft =
        Draft::desktop("version: 1\nformulas:\n  A1: \"=NOW()\"\n  A2: \"=A1+1\"".into()).unwrap();
    for a in ["A1", "A2"] {
        assert!(matches!(
            draft.calculated().get(a).unwrap(),
            Computed::Error(_)
        ));
    }
    assert_eq!(
        edit(&draft, "A1", "=5").calculated().number("A2").unwrap(),
        6.
    );
    assert!(is_future_version("unknown: true\nversion: 3\n"));
    assert!(!is_future_version(BUDGET));
    assert!(!is_future_version("version: 2\n"));
}

#[test]
fn mixed_batch_uses_original_coordinates_and_preserves_surrounding_source() {
    use offish_sheet::Address;
    use std::collections::BTreeMap;
    for newline in ["\n", "\r\n"] {
        let source="version: 1\n# original\ndata:\n  items[2]{row,A,B}:\n    2,\"😀\",null  \n    3,99,5\nformulas:\n  B2: \"=1+1\"".replace('\n',newline);
        let draft = Draft::desktop(source).unwrap();
        let batch = BTreeMap::from_iter(
            [
                ("B2", "123"),
                ("B3", "=B2*2"),
                ("A3", ""),
                ("D8", "=B3-1"),
                ("C1", "'007"),
            ]
            .map(|(a, v)| (Address::parse(a).unwrap(), grid_input(v))),
        );
        let next = draft.edited_batch(&batch).unwrap();
        assert_eq!(next.calculated().number("D8").unwrap(), 245.);
        assert!(next.source().contains("2,\"😀\",123  "));
        assert!(next.source().contains("3,null,null"));
        assert!(next.source().contains("# original"));
        assert!(!next.source().ends_with('\n'));
        assert!(!next.source().replace(newline, "").contains('\n'));
    }
}
