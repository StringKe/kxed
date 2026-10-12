use super::paragraph_length::{applies, check, run, LIMIT};
use super::Tracked;

fn prose(length: usize) -> String {
    "字".repeat(length)
}

fn failure(document: &str, line: usize, length: usize) -> String {
    format!("{document}:{line}: a prose paragraph of {length} characters; keep contract paragraphs within {LIMIT} by splitting it into list items, a table or shorter paragraphs")
}

#[test]
fn a_paragraph_over_the_limit_fails_and_one_at_the_limit_passes() {
    let source = format!("# 规格\n\n{}\n\n{}\n", prose(LIMIT), prose(LIMIT + 1));
    assert_eq!(
        check("docs/SPEC.md", &source),
        [failure("docs/SPEC.md", 5, LIMIT + 1)]
    );
}

#[test]
fn list_items_count_one_by_one_and_splitting_a_paragraph_passes() {
    let item = format!("- {}\n- {}\n", prose(LIMIT + 1), prose(10));
    assert_eq!(
        check("docs/FLY.md", &item),
        [failure("docs/FLY.md", 1, LIMIT + 1)]
    );
    let split = format!("{}\n\n{}\n", prose(LIMIT), prose(LIMIT));
    assert!(check("docs/FLY.md", &split).is_empty());
    let items = format!("- {}\n- {}\n", prose(LIMIT), prose(LIMIT));
    assert!(check("docs/FLY.md", &items).is_empty());
}

#[test]
fn inline_code_link_targets_tables_and_code_blocks_do_not_count() {
    let names = prose(LIMIT);
    let source = format!(
        "{}`{names}`[{}](SPEC.md#{names})\n\n| a |\n|---|\n| {} |\n\n```text\n{}\n```\n",
        prose(LIMIT - 10),
        prose(10),
        prose(LIMIT + 1),
        prose(LIMIT + 1)
    );
    assert!(check("docs/DESIGN.md", &source).is_empty());
}

#[test]
fn only_contract_documents_are_checked() {
    for document in [
        "docs/SPEC.md",
        "docs/README.md",
        "SECURITY.md",
        "CONTRIBUTING.md",
    ] {
        assert!(applies(document), "{document}");
    }
    for document in [
        "docs/UPGRADING.md",
        "docs/guide/04-tasks.md",
        "docs/en/MODEL.md",
        "docs/verification/2026.md",
        "CHANGELOG.md",
        "README.md",
        "capabilities/task/STORAGE.md",
    ] {
        assert!(!applies(document), "{document}");
    }
}

#[test]
fn the_rule_reads_tracked_contract_documents_only() {
    let directory = tempfile::tempdir().unwrap();
    let long = format!("{}\n", prose(LIMIT + 1));
    let files = ["docs/SPEC.md", "docs/guide/01-start.md", "CHANGELOG.md"];
    for path in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &long).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|path| (*path).to_owned()));
    assert_eq!(
        run(directory.path(), &tracked).unwrap(),
        [failure("docs/SPEC.md", 1, LIMIT + 1)]
    );
}
