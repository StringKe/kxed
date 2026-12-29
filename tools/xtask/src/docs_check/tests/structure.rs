use super::super::{doc_index, table_columns};

#[test]
fn missing_manuals_and_unlisted_chapters_are_reported_separately() {
    let (root, files) = super::repository(&[
        ("docs/README.md", "[操作](how-to/README.md)"),
        ("docs/reference/README.md", "[接口](HTTP.md#路由)"),
        ("docs/reference/HTTP.md", "# 路由"),
        ("docs/reference/AUDIT.md", "# 审计"),
        ("docs/how-to/OPERATIONS.md", "# 运维"),
    ]);
    let failures = doc_index::run(root.path(), &files).unwrap();
    assert_eq!(failures.len(), 3, "{failures:?}");
    assert!(
        failures
            .iter()
            .any(|line| line.contains("docs/reference/AUDIT.md"))
    );
    assert!(
        failures
            .iter()
            .any(|line| line.contains("docs/reference/README.md is not linked"))
    );
    assert!(
        failures
            .iter()
            .any(|line| line == "docs/how-to/README.md is missing")
    );
}

#[test]
fn a_design_document_missing_from_the_design_index_is_reported() {
    let (root, files) = super::repository(&[
        ("docs/README.md", "[设计](design/README.md)"),
        ("docs/design/README.md", "[调试](DEBUG.md)"),
        ("docs/design/DEBUG.md", "# 调试"),
        ("docs/design/CLIENTS.md", "# 客户端"),
        ("docs/design/library.pen", "{}"),
    ]);
    let failures = doc_index::run(root.path(), &files).unwrap();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("docs/design/CLIENTS.md is not linked"));
}

#[test]
fn a_row_merged_into_the_previous_one_is_reported_against_the_header() {
    let source = "# 能力\n\n| 能力 | 现状 | 应用怎么做 |\n| --- | --- | --- |\n| 哈希 | 内置：`a | b` 与 \\| 转义 | 写回 |\n| 哈希 | 内置；| 命名路由 | 不做 | 常量 |\n| 少一格 | 不做 |\n\n```text\n| 代码块 | 不算 |\n| --- | --- |\n| a | b | c |\n```\n\n| 单独 |\n| :-: |\n| 一格 |\n";
    assert_eq!(
        table_columns::check("docs/SPEC.md", source),
        [
            "docs/SPEC.md:6: a table row with 5 cells under a 3-column header; a merged row loses its cells when rendered, split it or escape the `|`",
            "docs/SPEC.md:7: a table row with 2 cells under a 3-column header; a merged row loses its cells when rendered, split it or escape the `|`",
        ]
    );
}

#[test]
fn every_document_directly_under_docs_is_linked_from_the_index() {
    let documents = [
        "README.md",
        "SPEC.md",
        "OPERATIONS.md",
        "BENCH.md",
        "logo.svg",
    ]
    .map(str::to_owned);
    let index = "| 目的 | 文档 |\n| --- | --- |\n| 合同 | [产品规格](SPEC.md#11-能力边界) |\n| 验收 | [验收](./BENCH.md) |\n| 教程 | [教程](guide/OPERATIONS.md) |\n";
    assert_eq!(
        doc_index::check(&documents, index),
        [
            "docs/README.md: docs/OPERATIONS.md is not linked from the index; add a row for it to the table that matches its purpose"
        ]
    );
}
