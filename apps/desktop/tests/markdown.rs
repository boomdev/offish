use offish::markdown::table_cell::{self, TableCellAddress};
use offish::markdown::{PROFILE_VERSION, SourceEdit, SourceEdits, SourceMap, front_matter_range};

const BRIEF: &str = include_str!("../../../plans/research/phase-0/fixtures/pilot/brief.md");
const NESTED: &str = include_str!("../../../plans/research/phase-0/fixtures/pilot/nested.md");

fn table_address(source: &str, table: &str, row: usize, column: usize) -> TableCellAddress {
    let start = source.find(table).unwrap();
    let range = SourceMap::new(source)
        .unwrap()
        .editor_range(start..start + table.len())
        .unwrap();
    TableCellAddress {
        table_from: range.start,
        table_to: range.end,
        row,
        column,
    }
}

#[test]
fn simple_cell_edit_preserves_pilot_bytes_outside_the_cell() {
    for (newline, bom) in [("\n", ""), ("\r\n", "\u{feff}")] {
        let source = format!(
            "{bom}{}",
            BRIEF.replace("\r\n", "\n").replace('\n', newline)
        );
        let start = source.find("| Item").unwrap();
        let end = source.find(&format!("{newline}{newline}!")).unwrap();
        let address = table_address(&source, &source[start..end], 2, 1);
        let cell = table_cell::inspect(&source, &address).unwrap();
        assert_eq!(cell.text, "2,500");
        let changed = table_cell::edit(&source, &address, "日本語 😀").unwrap();
        assert_eq!((changed.from, changed.to), (cell.from, cell.to));
        let span = SourceMap::new(&source)
            .unwrap()
            .byte_range(changed.from..changed.to)
            .unwrap();
        let mut result = source.clone();
        result.replace_range(span, &changed.text);
        assert_eq!(result, source.replacen("2,500", "日本語 😀", 1));
        for invalid in ["extra | cell", "line\rbreak", " padded "] {
            assert!(table_cell::edit(&source, &address, invalid).is_err());
        }
    }
}

#[test]
fn simple_cell_breaks_round_trip_with_crlf_and_preserve_surrounding_source() {
    let first = "| Key | Value |\r\n| --- | --- |\r\n| café |  Before <br> now  |";
    let second = "| Item | Count |\r\n| --- | --- |\r\n| seats | 5 |";
    let original = format!("\u{feff}{first}\r\n\r\n{second}\r\n");
    let address = table_address(&original, first, 1, 1);
    assert_eq!(
        table_cell::inspect(&original, &address).unwrap().text,
        "Before \n now"
    );

    let text = "\n日本語 😀\n\nDone\n";
    let edit = table_cell::edit(&original, &address, text).unwrap();
    let range = SourceMap::new(&original)
        .unwrap()
        .byte_range(edit.from..edit.to)
        .unwrap();
    let encoded = "<br>日本語 😀<br><br>Done<br>";
    assert_eq!(edit.text, encoded);
    let mut updated = original.clone();
    updated.replace_range(range, &edit.text);
    assert_eq!(updated, original.replace("Before <br> now", encoded));

    let first = first.replace("Before <br> now", encoded);
    let address = table_address(&updated, &first, 1, 1);
    assert_eq!(table_cell::inspect(&updated, &address).unwrap().text, text);
    assert_eq!(
        table_cell::edit(&updated, &address, "Single line")
            .unwrap()
            .text,
        "Single line"
    );
    let next = table_address(&updated, second, 1, 1);
    assert_eq!(table_cell::inspect(&updated, &next).unwrap().text, "5");
    assert!(table_cell::edit(&updated, &next, "6\nconfirmed").is_ok());

    let markup = updated.replace("<br>日本語", "<img src=x>日本語");
    let next = table_address(&markup, second, 1, 1);
    assert_eq!(table_cell::inspect(&markup, &next).unwrap().text, "5");
}

#[test]
fn cell_edits_preserve_tables_without_outer_pipes() {
    let source = "Name | Count\n:-- | -:\nSeats | 5\n";
    let table = source.trim_end();
    let address = table_address(source, table, 1, 1);
    assert_eq!(table_cell::inspect(source, &address).unwrap().text, "5");
    let edit = table_cell::edit(source, &address, "6\nconfirmed").unwrap();
    assert_eq!(&source[edit.from..edit.to], "5");
    assert_eq!(edit.text, "6<br>confirmed");
}

#[test]
fn simple_cell_spans_allow_empty_values_and_reject_ambiguous_tables() {
    let table = "| Key | Value |\n| :--- | ---: |\n| a |   |\n| b | **bold** |";
    let address = table_address(table, table, 1, 1);
    assert_eq!(table_cell::inspect(table, &address).unwrap().text, "");
    let insertion = table_cell::edit(table, &address, "filled").unwrap();
    let mut result = table.to_string();
    result.insert_str(insertion.from, &insertion.text);
    assert_eq!(result, table.replace("| a |   |", "| a |   filled|"));
    let address = table_address(&result, &result, 1, 1);
    assert!(table_cell::edit(&result, &address, "").is_ok());
    let bold = table_address(table, table, 2, 1);
    assert_eq!(table_cell::inspect(table, &bold).unwrap().text, "**bold**");
    for (row, column) in [(3, 0), (0, 2)] {
        assert!(table_cell::inspect(table, &table_address(table, table, row, column)).is_err());
    }
    for source in [
        format!("```md\n\n{table}\n```"),
        format!("<pre>\n\n{table}"),
        format!("{table}\ncontinued"),
    ] {
        assert!(table_cell::inspect(&source, &table_address(&source, table, 0, 0)).is_err());
    }
    let invalid = table.replace(":---", "text");
    assert!(table_cell::inspect(&invalid, &table_address(&invalid, &invalid, 0, 0)).is_err());
}

#[test]
fn formatted_cells_after_closed_blocks_keep_inline_markup_and_escaped_pipes() {
    let table = "| Key | Value |\n| --- | --- |\n| `<br>` | **old** \\| text |";
    let source = format!("# Notes\n\n```text\nignored\n```\n\n<!-- note -->\n\n{table}\n\nEnd");
    let code = table_address(&source, table, 1, 0);
    assert_eq!(table_cell::inspect(&source, &code).unwrap().text, "`<br>`");
    let address = table_address(&source, table, 1, 1);
    let original = "**old** \\| text";
    assert_eq!(
        table_cell::inspect(&source, &address).unwrap().text,
        original
    );
    let replacement = "**new** \\| text";
    let edit = table_cell::edit(&source, &address, replacement).unwrap();
    assert_eq!(&source[edit.from..edit.to], original);
    assert_eq!(edit.text, replacement);
}

#[test]
fn filling_missing_cells_preserves_physical_cells_and_row_padding() {
    for (row, expected) in [
        ("| one |  ", "| one |  | **filled** |  "),
        ("one", "one |  | **filled** |"),
    ] {
        let table = format!("| A | B | C |\n| --- | --- | --- |\n{row}");
        let mut source = format!("{table}\n\nTail");
        let address = table_address(&source, &table, 1, 2);
        assert_eq!(table_cell::inspect(&source, &address).unwrap().text, "");
        let edit = table_cell::edit(&source, &address, "**filled**").unwrap();
        assert_eq!(edit.from, edit.to);
        source.insert_str(edit.from, &edit.text);
        assert_eq!(
            source,
            table.strip_suffix(row).unwrap().to_owned() + expected + "\n\nTail"
        );
    }
}

fn batch(edits: Vec<SourceEdit>) -> SourceEdits {
    SourceEdits {
        profile: PROFILE_VERSION,
        edits,
    }
}

fn edit(from: usize, to: usize, expected: &str, replacement: &str) -> SourceEdit {
    SourceEdit {
        from,
        to,
        expected: expected.into(),
        replacement: replacement.into(),
    }
}

#[test]
fn code_mirror_ranges_map_across_bom_surrogate_pairs_and_crlf() {
    let source = "\u{feff}A😀\r\n日本語\r\n";
    let map = SourceMap::new(source).unwrap();
    for (editor, bytes) in [
        (0..0, 3..3),
        (1..3, 4..8),
        (3..4, 8..10),
        (4..7, 10..19),
        (8..8, 21..21),
    ] {
        assert_eq!(map.byte_range(editor.clone()).unwrap(), bytes);
        assert_eq!(map.editor_range(bytes).unwrap(), editor);
    }
    for range in [2..2, 7..9, std::ops::Range { start: 3, end: 1 }] {
        assert!(map.byte_range(range).is_err());
    }
    for range in [0..3, 5..8, 9..10, 21..22] {
        assert!(map.editor_range(range).is_err());
    }
    assert_eq!(SourceMap::new("").unwrap().byte_range(0..0).unwrap(), 0..0);
    assert_eq!(
        SourceMap::new("\u{feff}")
            .unwrap()
            .byte_range(0..0)
            .unwrap(),
        3..3
    );
}

#[test]
fn matching_pilot_spans_replay_exactly_in_lf_crlf_and_with_bom() {
    for newline in ["\n", "\r\n"] {
        for bom in ["", "\u{feff}"] {
            for (fixture, changes) in [
                (
                    BRIEF,
                    [
                        ("Pilot launch brief", "Pilot launch note"),
                        ("日本語", "日本語😀"),
                    ],
                ),
                (NESTED, [("bold", "strong"), ("reference", "briefing")]),
            ] {
                let source = format!(
                    "{bom}{}",
                    fixture.replace("\r\n", "\n").replace('\n', newline)
                );
                let map = SourceMap::new(&source).unwrap();
                let mut edits = Vec::new();
                let mut expected = source.clone();
                for (before, after) in changes {
                    let offset = source.find(before).unwrap();
                    assert_eq!(source.matches(before).count(), 1);
                    let editor_start = source[bom.len()..offset]
                        .replace("\r\n", "\n")
                        .encode_utf16()
                        .count();
                    let editor_end = editor_start + before.encode_utf16().count();
                    let range = map.byte_range(editor_start..editor_end).unwrap();
                    assert_eq!(&source[range.clone()], before);
                    edits.push(edit(range.start, range.end, before, after));
                    expected = expected.replacen(before, after, 1);
                }
                assert_eq!(
                    batch(edits).apply(&source, 4096).unwrap().as_bytes(),
                    expected.as_bytes()
                );
            }
        }
    }
}

#[test]
fn front_matter_range_is_leading_fenced_and_byte_exact() {
    for (source, expected) in [
        (
            "\u{feff}---\r\ntitle: Café\r\n---\r\n# Start",
            Some("---\r\ntitle: Café\r\n---\r\n"),
        ),
        ("---\nlang: ja\n...\n## Start", Some("---\nlang: ja\n...\n")),
        ("---\nlang: ja\n---", Some("---\nlang: ja\n---")),
        ("# Start\n---\ntitle: Café\n---\n", None),
        ("---\n# Unclosed", None),
        ("---\nlang: ja\n---\r", None),
    ] {
        assert_eq!(
            front_matter_range(source).map(|range| &source[range]),
            expected
        );
    }
}

#[test]
fn source_edits_refuse_stale_text_unsafe_boundaries_and_wrong_line_endings() {
    let source = "\u{feff}A😀\r\n";
    for edits in [
        vec![edit(0, 3, "\u{feff}", "")],
        vec![edit(5, 8, "", "x")],
        vec![edit(9, 10, "\n", "")],
        vec![edit(4, 8, "another", "x")],
        vec![edit(4, 8, "😀", "x\n")],
        vec![edit(4, 8, "😀", "x\0")],
        vec![edit(4, 8, "😀", "x"), edit(3, 4, "A", "B")],
        vec![edit(3, 8, "A😀", "x"), edit(4, 8, "😀", "B")],
        vec![edit(4, 4, "", "x"), edit(4, 4, "", "y")],
    ] {
        assert!(batch(edits).apply(source, 4096).is_err());
    }
    assert_eq!(
        batch(vec![edit(4, 8, "😀", "本\r\n")])
            .apply(source, 4096)
            .unwrap(),
        "\u{feff}A本\r\n\r\n"
    );
    assert!(
        batch(vec![edit(0, 0, "", "\u{feff}")])
            .apply("plain", 4096)
            .is_err()
    );
    assert!(batch(vec![edit(0, 1, "a", "long")]).apply("a", 3).is_err());
    assert!(
        SourceEdits {
            profile: PROFILE_VERSION + 1,
            edits: vec![]
        }
        .apply(source, 4096)
        .is_err()
    );
}

#[test]
fn no_op_preserves_mixed_line_endings_and_source_with_opaque_spans() {
    let mixed = "\u{feff}---\r\nstatus: draft\n---\r\n<!-- untouched -->\n<div>opaque</div>\n";
    assert_eq!(batch(vec![]).apply(mixed, 4096).unwrap(), mixed);
    assert!(SourceMap::new(mixed).is_err());
    assert!(SourceMap::new("standalone\rline").is_err());
    assert!(
        batch(vec![edit(3, 3, "", "new")])
            .apply(mixed, 4096)
            .is_err()
    );
    assert!(batch(vec![]).apply("invalid\0", 4096).is_err());
}

#[test]
fn outline_partitions_a_contract_and_tracks_nested_repeated_titles() {
    use offish::markdown::outline::Outline;
    let metadata = "\u{feff}---\r\n# Hidden\r\ntitle: metadata\r\n---\r\n";
    let parts = [
        "Preamble 😀 日本語\r\n\r\n",
        "# 1. **Services**\r\nApplies worldwide.\r\n",
        "### Notice\r\nFirst clause.\r\n",
        "#### Timing\r\nFive days.\r\n",
        "### Notice\r\nSecond clause.\r\n",
        "## Exceptions\r\nNone.\r\n\r\n",
        "Annex [A](local.md) &amp; `B`\r\n=======================\r\n",
        "## Notice\r\nFinal clause.",
    ];
    let source = format!("{metadata}{}", parts.concat());
    let outline = Outline::parse(&source, "r1").unwrap();
    assert_eq!(outline, Outline::parse(&source, "r1").unwrap());
    let sections = outline.sections();
    let map = SourceMap::new(&source).unwrap();
    assert_eq!(sections.len(), parts.len());
    let mut at = metadata.len();
    for (section, expected) in sections.iter().zip(parts) {
        assert_eq!(section.span, at..at + expected.len());
        assert_eq!(&source[section.span.clone()], expected);
        assert_eq!(outline.section("r1", at).unwrap(), section);
        for span in [section.span.clone(), section.subtree()] {
            assert_eq!(
                map.byte_range(map.editor_range(span.clone()).unwrap())
                    .unwrap(),
                span
            );
        }
        at = section.span.end;
    }
    assert_eq!(at, source.len());
    assert_eq!(sections[0].subtree(), sections[0].span);
    assert!(sections[0].heading.is_none());
    let labels: Vec<_> = sections
        .iter()
        .filter_map(|s| s.heading.as_ref())
        .map(|h| (h.level, h.title.as_str()))
        .collect();
    assert_eq!(
        labels,
        [
            (1, "1. Services"),
            (3, "Notice"),
            (4, "Timing"),
            (3, "Notice"),
            (2, "Exceptions"),
            (1, "Annex A & B"),
            (2, "Notice")
        ]
    );
    for (index, parent) in [(2, 1), (3, 2), (4, 1), (5, 1), (7, 6)] {
        assert_eq!(
            sections[index].parent_start,
            Some(sections[parent].span.start)
        );
    }
    assert_eq!(sections[1].subtree().end, sections[6].span.start);
    assert_eq!(sections[2].subtree().end, sections[4].span.start);
    assert_eq!(sections[6].subtree().end, source.len());
    assert!(sections[6].parent_start.is_none());
    let annex = sections[6].heading.as_ref().unwrap();
    assert_eq!(&source[annex.span.clone()], parts[6].trim_end());
    assert!(outline.section("r1", metadata.len() + 1).is_err());
    assert!(outline.section("r2", sections[2].span.start).is_err());
}

#[test]
fn outline_preserves_tables_and_ignores_headings_in_examples() {
    use offish::markdown::outline::Outline;
    let table = "| Item | Days |\r\n| --- | ---: |\r\n| Notice | 30 |";
    let source = format!(
        "{table}\r\n\r\n  # Fees ###\r\n\r\n> ## Quoted\r\n\r\n- ### Listed\r\n\r\n```md\r\n# Sample\r\n{table}\r\n```\r\n\r\n<!--\r\n# Comment\r\n-->\r\n\r\n{table}\r\n\r\n# End"
    );
    let outline = Outline::parse(&source, "r").unwrap();
    let sections = outline.sections();
    assert_eq!(sections.len(), 3);
    let fees = sections[1].heading.as_ref().unwrap();
    assert_eq!(fees.title, "Fees");
    assert_eq!(&source[fees.span.clone()], "  # Fees ###");
    for (section, at) in [
        (&sections[0], 0),
        (&sections[1], source.rfind(table).unwrap()),
    ] {
        assert_eq!(section.tables.len(), 1);
        assert_eq!(section.tables[0], at..at + table.len());
        assert!(section.span.start <= at && section.span.end >= at + table.len());
        let positions = SourceMap::new(&source)
            .unwrap()
            .editor_range(section.tables[0].clone())
            .unwrap();
        let address = TableCellAddress {
            table_from: positions.start,
            table_to: positions.end,
            row: 1,
            column: 1,
        };
        assert_eq!(&source[section.tables[0].clone()], table);
        assert_eq!(table_cell::inspect(&source, &address).unwrap().text, "30");
    }
    assert!(sections[2].tables.is_empty());
}

#[test]
fn outline_keeps_unheaded_bodies_and_excludes_metadata() {
    use offish::markdown::outline::Outline;
    for source in ["", "\u{feff}", "---\n# Hidden\n...\n"] {
        assert!(Outline::parse(source, "r").unwrap().sections().is_empty());
    }
    let body = format!("{}End of agreement.", "No headings here. ".repeat(60000));
    let source = format!("\u{feff}{body}");
    let outline = Outline::parse(&source, "r").unwrap();
    let [only] = outline.sections() else {
        panic!("expected one unheaded section")
    };
    assert!(only.heading.is_none());
    assert_eq!(&source[only.subtree()], body);
    let source = "\n\n#\n\n## Next\n";
    let outline = Outline::parse(source, "r").unwrap();
    assert_eq!(outline.sections().len(), 2);
    assert_eq!(outline.sections()[0].heading.as_ref().unwrap().title, "");
    assert_eq!(&source[outline.sections()[0].subtree()], source);
    for invalid in ["# NUL\0", "# Mixed\r\nbody\n", "# CR\rbody"] {
        assert!(Outline::parse(invalid, "r").is_err());
    }
}
