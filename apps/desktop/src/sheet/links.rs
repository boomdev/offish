//! Resolve saved worksheet dependencies for the grid, review and publication.
use offish_sheet::{Address, Draft, LinkedSheet, collect_link_paths, parse_document};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LinkStamp {
    pub path: String,
    pub revision: Option<String>,
}

pub fn workspace_links(
    root: &crate::workspace::Workspace,
    sources: &[&str],
) -> io::Result<(Vec<LinkedSheet>, Vec<LinkStamp>)> {
    load_graph(sources, |path, remaining| {
        root.read_revision_bytes(path, remaining).map(Some)
    })
}

pub fn load_link_graph(
    source: &str,
    read: impl FnMut(&str) -> io::Result<Option<(String, String)>>,
) -> io::Result<(Vec<LinkedSheet>, Vec<LinkStamp>)> {
    load_link_graph_snapshot(&[source], read)
}

pub fn load_link_graph_snapshot(
    sources: &[&str],
    mut read: impl FnMut(&str) -> io::Result<Option<(String, String)>>,
) -> io::Result<(Vec<LinkedSheet>, Vec<LinkStamp>)> {
    load_graph(sources, |path, _| {
        Ok(read(path)?.map(|(text, revision)| (text.into_bytes(), revision)))
    })
}

fn size_limit() -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        "Linked worksheets exceed the size limit.",
    )
}

/// The two versions in a review share one breadth-first traversal. Count the
/// larger root once and each attempted dependency once, even when unreadable.
fn load_graph(
    sources: &[&str],
    mut read: impl FnMut(&str, usize) -> io::Result<Option<(Vec<u8>, String)>>,
) -> io::Result<(Vec<LinkedSheet>, Vec<LinkStamp>)> {
    let largest = sources.iter().map(|text| text.len()).max().unwrap_or(0);
    let mut remaining = offish_sheet::MAX_LINK_BYTES
        .checked_sub(largest)
        .ok_or_else(size_limit)?;
    let mut pending = BTreeSet::new();
    for source in sources {
        let sheet = parse_document(source).map_err(io::Error::other)?;
        pending.extend(collect_link_paths(&sheet));
    }
    let mut seen = BTreeSet::new();
    let mut links = Vec::new();
    let mut stamps = Vec::new();
    let mut depth = 0;
    while !pending.is_empty() {
        depth += 1;
        for path in std::mem::take(&mut pending) {
            if !seen.insert(path.clone()) {
                continue;
            }
            if depth > offish_sheet::MAX_LINK_DEPTH {
                return Err(io::Error::other(
                    "Linked worksheets exceed the depth limit.",
                ));
            }
            if seen.len() > offish_sheet::MAX_LINK_FILES {
                return Err(io::Error::other("Too many linked worksheets."));
            }
            // Inaccessible links produce a formula error, and acquiring a
            // previously missing dependency also makes the preview stale.
            let (contents, revision) = match read(&path, remaining) {
                Ok(Some(snapshot)) => snapshot,
                Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                    return Err(size_limit());
                }
                Ok(None) | Err(_) => {
                    stamps.push(LinkStamp {
                        path,
                        revision: None,
                    });
                    continue;
                }
            };
            remaining = remaining
                .checked_sub(contents.len())
                .ok_or_else(size_limit)?;
            if let Ok(text) = std::str::from_utf8(&contents)
                && !text.contains('\0')
                && let Ok(sheet) = parse_document(text)
            {
                pending.extend(collect_link_paths(&sheet));
                links.push(LinkedSheet {
                    path: path.clone(),
                    sheet,
                });
            }
            stamps.push(LinkStamp {
                path,
                revision: Some(revision),
            });
        }
    }
    Ok((links, stamps))
}

#[derive(Serialize)]
pub struct LinkNameOffer {
    pub file: String,
    pub address: String,
    pub name: Option<String>,
    pub revision: String,
    pub upgrade: bool,
}

fn addressed_links(formula: &str) -> impl Iterator<Item = (String, offish_sheet::CellRef)> {
    offish_sheet::scan_formula(formula, offish_sheet::Features::v2())
        .into_iter()
        .flat_map(|scan| scan.refs)
        .filter_map(|reference| {
            let offish_sheet::RefTarget::Cell(cell) = reference else {
                return None;
            };
            let file = cell.file.clone()?;
            offish_sheet::validate_link_path(&file).ok()?;
            Some((file, cell))
        })
}

pub fn link_name_offers(
    root: &crate::workspace::Workspace,
    origin: &str,
    formula: &str,
) -> Vec<LinkNameOffer> {
    let mut files = BTreeMap::new();
    let mut offered = BTreeSet::new();
    let mut remaining = offish_sheet::MAX_LINK_BYTES;
    let mut results = Vec::new();
    for (file, cell) in addressed_links(formula) {
        let address = cell.address();
        if file == origin || !offered.insert((file.clone(), address)) {
            continue;
        }
        if !files.contains_key(&file) && files.len() == offish_sheet::MAX_LINK_FILES {
            break;
        }
        let snapshot = files.entry(file.clone()).or_insert_with(|| {
            let (contents, revision) = root.read_revision_bytes(&file, remaining).ok()?;
            remaining -= contents.len();
            let source = std::str::from_utf8(&contents)
                .ok()
                .filter(|s| !s.contains('\0'))?;
            Some((parse_document(source).ok()?, revision))
        });
        if let Some((sheet, revision)) = snapshot {
            let name = sheet
                .named_ranges
                .iter()
                .find(|item| item.range.start == address && item.range.end == address)
                .map(|item| item.name.clone());
            results.push(LinkNameOffer {
                file,
                address: address.to_a1(),
                name,
                revision: revision.clone(),
                upgrade: sheet.version == 1,
            });
        }
    }
    results
}

#[derive(Deserialize)]
pub struct LinkNameChoice {
    pub file: String,
    pub address: String,
    pub revision: String,
    pub name: String,
}

pub fn name_linked_cell(
    root: &crate::workspace::Workspace,
    origin: &str,
    formula: &str,
    choice: LinkNameChoice,
) -> io::Result<String> {
    use crate::workspace::Save;
    let address = Address::parse(&choice.address).map_err(io::Error::other)?;
    let file = &choice.file;
    let mut matches: Vec<_> = addressed_links(formula)
        .filter_map(|(path, cell)| {
            (&path == file && cell.address() == address).then_some((cell.start, cell.end))
        })
        .collect();
    if matches.is_empty() || file == origin {
        return Err(io::Error::other(
            "Choose an addressed cell in a different linked worksheet.",
        ));
    }
    let name = choice.name.trim();
    if !offish_sheet::valid_range_name(name) {
        return Err(io::Error::other(
            "Use a name that starts with a letter or underscore and is distinct from a cell address.",
        ));
    }
    let mut rewritten = formula.to_owned();
    matches.sort_unstable();
    for (from, to) in matches.into_iter().rev() {
        rewritten.replace_range(from..to, name);
    }
    offish_sheet::scan_formula(&rewritten, offish_sheet::Features::v2())
        .map_err(io::Error::other)?;
    let document = root.read(file)?;
    let stale = || {
        io::Error::other("The linked worksheet changed. Reopen the naming prompt and try again.")
    };
    if choice.revision != document.revision {
        return Err(stale());
    }
    let source = document
        .text
        .ok_or_else(|| io::Error::other("The linked worksheet cannot be edited."))?;
    let draft = Draft::desktop(source).map_err(io::Error::other)?;
    let named = draft
        .name_cell_alias(address, name)
        .map_err(io::Error::other)?;
    if named.source() != draft.source() {
        let saved = if draft.sheet().version == 1 {
            root.publish_sheet_upgrade(file, &choice.revision, named.source())?
        } else {
            root.save(file, &choice.revision, named.source())?
        };
        if matches!(saved, Save::Conflict { .. }) {
            return Err(stale());
        }
    }
    Ok(rewritten)
}

pub fn stamps_match(expected: &[LinkStamp], actual: &[LinkStamp]) -> bool {
    let mut left = expected.to_vec();
    let mut right = actual.to_vec();
    left.sort_by(|a, b| a.path.cmp(&b.path));
    right.sort_by(|a, b| a.path.cmp(&b.path));
    left == right
}

#[cfg(test)]
mod tests {
    use super::*;
    use offish_sheet::{MAX_LINK_BYTES, MAX_LINK_DEPTH, MAX_LINK_FILES};
    use std::fmt::Write;

    fn references(files: impl IntoIterator<Item = usize>) -> String {
        let mut source = String::from("version: 2\nformulas:\n");
        for (row, index) in files.into_iter().enumerate() {
            writeln!(source, r#"  A{}: "='input{index}.sheet'!A1""#, row + 1).unwrap();
        }
        source
    }

    #[test]
    fn review_counts_missing_and_invalid_files_across_both_revisions() {
        let before = references(0..MAX_LINK_FILES / 2);
        let after = references(MAX_LINK_FILES / 2..=MAX_LINK_FILES);
        for missing in [true, false] {
            let mut reads = 0;
            let result = load_link_graph_snapshot(&[&before, &after], |_| {
                reads += 1;
                Ok((!missing).then(|| ("invalid".into(), "rev".into())))
            });
            assert!(result.is_err());
            assert_eq!(reads, MAX_LINK_FILES);
        }
    }

    #[test]
    fn review_charges_dependency_bytes_once_across_both_revisions() {
        let before = references([1]);
        let after = references([2]);
        let mut budgets = Vec::new();
        let result = load_graph(&[&before, &after], |_, remaining| {
            budgets.push(remaining);
            Ok(Some((vec![0xff; MAX_LINK_BYTES / 2], "rev".into())))
        });
        assert!(result.err().unwrap().to_string().contains("size limit"));
        assert_eq!(
            budgets,
            [
                MAX_LINK_BYTES - before.len(),
                MAX_LINK_BYTES / 2 - before.len()
            ]
        );
    }

    #[test]
    fn oversized_root_and_dependency_fail_before_calculation() {
        let oversized = " ".repeat(MAX_LINK_BYTES + 1);
        let result = load_link_graph(&oversized, |_| panic!("root already exceeds the budget"));
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::FileTooLarge);
        let result = load_link_graph(
            &references([1]),
            |_| Err(io::ErrorKind::FileTooLarge.into()),
        );
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::FileTooLarge);
    }

    #[test]
    fn a_back_edge_at_the_depth_limit_does_not_count_as_another_level() {
        for cycle in [false, true] {
            let mut reads = 0;
            let result = load_link_graph(&references([1]), |_| {
                reads += 1;
                let next = if cycle && reads == MAX_LINK_DEPTH {
                    1
                } else {
                    reads + 1
                };
                Ok(Some((references([next]), "rev".into())))
            });
            assert_eq!(reads, MAX_LINK_DEPTH);
            assert_eq!(result.is_ok(), cycle);
        }
    }
}
