use super::Tracked;
use super::cli_catalog::{CATALOG, check, run};
use crate::support;

const SOURCE: &str = r#"
pub(super) struct DocEntry {
    pub(super) docs: &'static [&'static str],
}

pub(super) const ENTRIES: &[DocEntry] = &[
    DocEntry {
        keywords: &["guide/MISSING.md"],
        docs: &["docs/reference/HTTP.md", "docs/reference/GONE.md"],
        summary: "docs/reference/PROSE.md",
    },
    DocEntry {
        docs: &[
            "docs/reference/HTTP.md",
            "crates/core/docs/OLD.md",
        ],
    },
];
"#;

#[test]
fn only_missing_paths_inside_docs_lists_are_reported_with_their_line() {
    let tracked = Tracked::new(["docs/reference/HTTP.md".to_owned()]);
    let failures = check(SOURCE, &tracked);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].starts_with(&format!("{CATALOG}:9: `docs/reference/GONE.md`")),
        "{failures:?}"
    );
    assert!(
        failures[1].starts_with(&format!("{CATALOG}:15: `crates/core/docs/OLD.md`")),
        "{failures:?}"
    );
}

#[test]
fn a_catalog_without_any_docs_list_fails() {
    let failures = check("pub const ENTRIES: &[&str] = &[];", &Tracked::new([]));
    assert_eq!(failures.len(), 1, "{failures:?}");
}

#[test]
fn current_workspace_catalog_points_at_existing_documents() {
    let root = support::workspace_root();
    let tracked = Tracked::from_git(&root).unwrap();
    let failures = run(&root, &tracked).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}
