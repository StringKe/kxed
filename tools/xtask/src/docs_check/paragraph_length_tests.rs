use super::paragraph_length::{applies, check, run, CELL_LIMIT, GLOSSARY_LIMIT, LIMIT};
use super::Tracked;

fn prose(length: usize) -> String {
    "字".repeat(length)
}

fn failure(document: &str, line: usize, length: usize) -> String {
    format!("{document}:{line}: a paragraph of {length} characters, inline code included; keep paragraphs within {LIMIT} by splitting it into list items, a table or shorter paragraphs")
}

fn cell_failure(document: &str, line: usize, length: usize) -> String {
    format!("{document}:{line}: a table cell with {length} characters of prose; keep cells within {CELL_LIMIT} by moving the detail below the table")
}

#[test]
fn a_paragraph_over_the_limit_fails_and_one_at_the_limit_passes() {
    let source = format!("# 规格\n\n{}\n\n{}\n", prose(LIMIT), prose(LIMIT + 1));
    assert_eq!(
        check("docs/reference/SPEC.md", &source),
        [failure("docs/reference/SPEC.md", 5, LIMIT + 1)]
    );
}

#[test]
fn list_items_count_one_by_one_and_splitting_a_paragraph_passes() {
    let item = format!("- {}\n- {}\n", prose(LIMIT + 1), prose(10));
    assert_eq!(
        check("plugins/livecell/fly/docs/FLY.md", &item),
        [failure("plugins/livecell/fly/docs/FLY.md", 1, LIMIT + 1)]
    );
    let split = format!("{}\n\n{}\n", prose(LIMIT), prose(LIMIT));
    assert!(check("plugins/livecell/fly/docs/FLY.md", &split).is_empty());
    let items = format!("- {}\n- {}\n", prose(LIMIT), prose(LIMIT));
    assert!(check("plugins/livecell/fly/docs/FLY.md", &items).is_empty());
}

#[test]
fn inline_code_counts_towards_a_paragraph() {
    let names = "a".repeat(LIMIT - 9);
    let within = format!("{}`{names}`\n", prose(9));
    assert!(check("docs/reference/SPEC.md", &within).is_empty());
    let over = format!("{}`{names}`\n", prose(10));
    assert_eq!(
        check("docs/reference/SPEC.md", &over),
        [failure("docs/reference/SPEC.md", 1, LIMIT + 1)]
    );
}

#[test]
fn link_targets_code_blocks_headings_and_punctuation_do_not_count() {
    let target = prose(LIMIT);
    let source = format!(
        "# {}\n\n{}，[{}](SPEC.md#{target})。\n\n```text\n{}\n```\n",
        prose(LIMIT + 1),
        prose(LIMIT - 10),
        prose(10),
        prose(LIMIT + 1)
    );
    assert!(check("docs/concepts/DESIGN.md", &source).is_empty());
}

#[test]
fn a_table_cell_counts_its_prose_only_against_its_own_limit() {
    let names = "a".repeat(LIMIT * 2);
    let within = format!(
        "| 领域 | 说明 |\n|---|---|\n| `{names}` | {} |\n",
        prose(CELL_LIMIT)
    );
    assert!(check("docs/concepts/DESIGN.md", &within).is_empty());
    let over = format!(
        "| 领域 | 说明 |\n|---|---|\n| `{names}` | {} |\n",
        prose(CELL_LIMIT + 1)
    );
    assert_eq!(
        check("docs/concepts/DESIGN.md", &over),
        [cell_failure("docs/concepts/DESIGN.md", 3, CELL_LIMIT + 1)]
    );
}

#[test]
fn contract_documents_and_directory_readmes_are_checked() {
    for document in [
        "docs/reference/SPEC.md",
        "docs/README.md",
        "SECURITY.md",
        "CONTRIBUTING.md",
        "deploy/README.md",
        "deploy/k8s/README.md",
        "examples/full-backend/README.md",
        "crates/kxed/README.md",
        "crates/runtime/README.md",
        "crates/livecell/README.md",
        "crates/runtime/docs/STORAGE.md",
        "crates/runtime/docs/REDIS.md",
        "crates/plugins/docs/SEARCH-SYNC.md",
        "third_party/README.md",
        "fuzz/README.md",
        "crates/core/docs/PLUGIN.md",
        "benchmark/docs/BENCH.md",
        "tools/xtask/README.md",
        "tests/deploy/README.md",
        "README.md",
    ] {
        assert!(applies(document), "{document}");
    }
    for document in [
        "docs/guide/04-tasks.md",
        "docs/guide/README.md",
        "CHANGELOG.md",
        "examples/search/NOTES.md",
        "third_party/fred/CHANGELOG.md",
        "fuzz/regressions/NOTES.md",
    ] {
        assert!(!applies(document), "{document}");
    }
}

#[test]
fn the_rule_reads_tracked_documents_in_scope_and_the_patch_readme() {
    let directory = tempfile::tempdir().unwrap();
    let long = format!("{}\n", prose(LIMIT + 1));
    let files = [
        "README.md",
        "docs/reference/SPEC.md",
        "docs/guide/01-start.md",
        "CHANGELOG.md",
        "examples/hello/README.md",
        "crates/plugins/docs/SEARCH-SYNC.md",
        "third_party/README.md",
        "third_party/fred/README.md",
    ];
    for path in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &long).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|path| (*path).to_owned()));
    assert_eq!(
        run(directory.path(), &tracked).unwrap(),
        [
            failure("README.md", 1, LIMIT + 1),
            failure("crates/plugins/docs/SEARCH-SYNC.md", 1, LIMIT + 1),
            failure("docs/reference/SPEC.md", 1, LIMIT + 1),
            failure("examples/hello/README.md", 1, LIMIT + 1),
            failure("third_party/README.md", 1, LIMIT + 1),
        ]
    );
}

#[test]
fn the_patch_readme_is_optional() {
    let directory = tempfile::tempdir().unwrap();
    let tracked = Tracked::new(Vec::new());
    assert!(run(directory.path(), &tracked).unwrap().is_empty());
}

fn glossary_row_failure(line: usize, length: usize) -> String {
    format!("docs/reference/GLOSSARY.md:{line}: a glossary row of {length} characters, link targets included; keep rows within {GLOSSARY_LIMIT} by leaving signatures, status codes and flows to the linked document")
}

#[test]
fn a_glossary_row_counts_its_source_characters_and_other_documents_are_exempt() {
    let header = "| 术语 | 定义 | 主文档 |\n| --- | --- | --- |\n";
    let within = format!(
        "{header}| 术语 | 定义`{}` | [SPEC](SPEC.md) |\n",
        "a".repeat(GLOSSARY_LIMIT - 31)
    );
    assert!(check("docs/reference/GLOSSARY.md", &within).is_empty());
    let over = format!(
        "{header}| 术语 | 定义`{}` | [SPEC](SPEC.md) |\n",
        "a".repeat(GLOSSARY_LIMIT - 30)
    );
    assert_eq!(
        check("docs/reference/GLOSSARY.md", &over),
        [glossary_row_failure(3, GLOSSARY_LIMIT + 1)]
    );
    assert!(check("docs/reference/SPEC.md", &over).is_empty());
}

#[test]
fn glossary_rows_are_counted_one_by_one_across_tables() {
    let long = prose(GLOSSARY_LIMIT + 1);
    let source = format!("| 术语 | 定义 |\n| --- | --- |\n| 甲 | {} |\n| 乙 | {long} |\n\n文字\n\n| 名字 | 内容 |\n| --- | --- |\n| 丙 | {} |\n", prose(10), prose(10));
    assert_eq!(
        check("docs/reference/GLOSSARY.md", &source),
        [
            cell_failure("docs/reference/GLOSSARY.md", 4, GLOSSARY_LIMIT + 1),
            glossary_row_failure(4, GLOSSARY_LIMIT + 9)
        ]
    );
}
