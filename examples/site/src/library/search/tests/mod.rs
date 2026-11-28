mod macros;

use super::super::{nav, Library};

fn library() -> Library {
    Library::build(
        vec![
            (
                "docs/guide/04-tasks.md".into(),
                "# Task 后台任务\n\n## 死信\n\nTask 用尽重试后进死信。\n\n### 重放死信\n\n## 重试\n".into(),
            ),
            (
                "plugins/auth/README.md".into(),
                "# Auth\n\n撤销后 Task 不再执行。详见 crates/kxed/src/task/runner.rs 的实现。\n\n```rust\nlet 魔法词 = 1;\n```\n".into(),
            ),
            ("docs/AUDIT.md".into(), "# 审计\n\nTask 审计。\n".into()),
        ],
        &nav(&[
            (
                "教程",
                &[("后台工作", &[("docs/guide/04-tasks.md", "tasks")])],
            ),
            (
                "参考",
                &[("官方 plugin", &[("plugins/auth/README.md", "auth")])],
            ),
        ]),
        "https://github.com/o/r".into(),
    )
}

pub(super) fn urls(library: &Library, term: &str) -> Vec<String> {
    library
        .search(term, 20)
        .iter()
        .map(|result| result.url().to_owned())
        .collect()
}

#[test]
fn results_are_labelled_with_section_and_group_and_title_hits_come_first() {
    let results = library().search("task", 10);
    let rows: Vec<_> = results
        .iter()
        .map(|result| (result.group_name(), result.url()))
        .collect();
    assert_eq!(
        rows,
        [
            (Some("教程 · 后台工作"), "/docs/s0/tasks"),
            (Some("参考 · 官方 plugin"), "/docs/s1/auth")
        ]
    );
}

#[test]
fn heading_hits_link_to_the_section_and_name_the_document_they_are_in() {
    let section = library().search("死信", 10);
    let paths: Vec<_> = section
        .iter()
        .map(|result| (result.url(), result.title(), result.description_text()))
        .collect();
    assert_eq!(
        paths,
        [
            ("/docs/s0/tasks#死信", "死信", Some("Task 后台任务")),
            (
                "/docs/s0/tasks#重放死信",
                "重放死信",
                Some("Task 后台任务 > 死信")
            )
        ]
    );
}

#[test]
fn ranking_puts_titles_before_headings_before_body_text() {
    let library = Library::build(
        vec![
            ("docs/a.md".into(), "# 甲\n\n正文里提到缓存淘汰。\n".into()),
            ("docs/b.md".into(), "# 乙\n\n## 缓存淘汰\n".into()),
            ("docs/c.md".into(), "# 缓存淘汰策略\n".into()),
        ],
        &nav(&[(
            "参考",
            &[(
                "组",
                &[("docs/a.md", "a"), ("docs/b.md", "b"), ("docs/c.md", "c")],
            )],
        )]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(
        urls(&library, "缓存淘汰"),
        ["/docs/s0/c", "/docs/s0/b#缓存淘汰", "/docs/s0/a"]
    );
}

#[test]
fn an_exact_title_beats_a_title_that_merely_contains_the_word() {
    let library = Library::build(
        vec![
            ("docs/a.md".into(), "# Redis 存储\n".into()),
            ("docs/b.md".into(), "# Redis\n".into()),
        ],
        &nav(&[("参考", &[("组", &[("docs/a.md", "a"), ("docs/b.md", "b")])])]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(urls(&library, "redis"), ["/docs/s0/b", "/docs/s0/a"]);
}

#[test]
fn a_heading_that_only_contains_the_word_ranks_after_the_pages_that_talk_about_it() {
    let library = Library::build(
        vec![
            (
                "docs/r.md".into(),
                "# 合同\n\n## 有界 ownership\n\n无关。\n".into(),
            ),
            (
                "docs/t.md".into(),
                "# 有状态房间\n\n房间在 owner 进程里串行执行。\n".into(),
            ),
        ],
        &nav(&[
            ("参考", &[("组", &[("docs/r.md", "r")])]),
            ("教程", &[("组", &[("docs/t.md", "t")])]),
        ]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(
        urls(&library, "owner"),
        ["/docs/s1/t", "/docs/s0/r#有界-ownership"]
    );
}

#[test]
fn a_page_title_that_only_contains_the_word_is_not_a_title_hit() {
    let library = Library::build(
        vec![
            (
                "docs/r.md".into(),
                "# 有界 ownership\n\n按 ownership 计费。\n".into(),
            ),
            (
                "docs/t.md".into(),
                "# 有状态房间\n\n房间在 owner 进程里执行。\n".into(),
            ),
        ],
        &nav(&[
            ("教程", &[("组", &[("docs/t.md", "t")])]),
            ("参考", &[("组", &[("docs/r.md", "r")])]),
        ]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(urls(&library, "owner"), ["/docs/s0/t", "/docs/s1/r"]);
}

#[test]
fn earlier_sections_come_first_among_pages_with_the_same_kind_of_hit() {
    let library = Library::build(
        vec![
            (
                "docs/a.md".into(),
                "# 第一篇\n\n配置在 Cargo.toml 里，写好依赖。\n".into(),
            ),
            (
                "docs/b.md".into(),
                "# 合同\n\n新建 Cargo.toml 然后写依赖，Cargo.toml 要提交。\n".into(),
            ),
        ],
        &nav(&[
            ("教程", &[("组", &[("docs/a.md", "a")])]),
            ("参考", &[("组", &[("docs/b.md", "b")])]),
        ]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(urls(&library, "cargo.toml"), ["/docs/s0/a", "/docs/s1/b"]);
}

#[test]
fn many_pages_with_the_same_sentence_list_only_the_first() {
    let page = "# 页\n\n新建 Cargo.toml：写依赖。\n";
    let library = Library::build(
        vec![
            ("docs/a.md".into(), page.into()),
            ("docs/b.md".into(), page.into()),
        ],
        &nav(&[("教程", &[("组", &[("docs/a.md", "a"), ("docs/b.md", "b")])])]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(urls(&library, "cargo.toml"), ["/docs/s0/a"]);
}

#[test]
fn the_pages_of_a_split_document_do_not_flood_a_search_for_its_name() {
    let sections: String = (1..=6)
        .map(|n| format!("## 第{n}节\n\n资源池在第{n}节里出现。\n\n"))
        .collect();
    let big = format!(
        "# 资源池\n\n引言。\n\n{sections}{}",
        "填充。\n\n".repeat(8_000)
    );
    let library = Library::build(
        vec![("docs/big.md".into(), big)],
        &nav(&[("参考", &[("组", &[("docs/big.md", "big")])])]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(
        urls(&library, "资源池"),
        [
            "/docs/s0/big",
            "/docs/s0/big/第1节",
            "/docs/s0/big/第2节",
            "/docs/s0/big/第3节"
        ]
    );
}

#[test]
fn every_word_must_match_and_body_hits_carry_the_whole_sentence() {
    let library = library();
    assert!(library.search("auth 死信", 10).is_empty());
    assert!(
        library.search("审计", 10).is_empty(),
        "unpublished documents are not searchable"
    );
    let body = library.search("不再执行", 10);
    assert_eq!(body.len(), 1);
    assert_eq!(body[0].description_text(), Some("撤销后 Task 不再执行。"));
}

#[test]
fn code_blocks_and_code_paths_are_not_body_hits() {
    let library = library();
    assert!(library.search("魔法词", 10).is_empty());
    assert!(library.search("runner", 10).is_empty());
}

#[test]
fn a_glossary_entry_comes_before_contract_headings_and_tutorial_body_text() {
    let mut sections = nav(&[
        ("教程", &[("组", &[("docs/t.md", "t")])]),
        ("概念", &[("组", &[("docs/GLOSSARY.md", "glossary")])]),
        ("架构", &[("组", &[("docs/d.md", "d")])]),
    ]);
    sections[2].contract = true;
    let library = Library::build(
        vec![
            ("docs/t.md".into(), "# 有状态房间\n\n房间在 owner 进程里执行。\n".into()),
            (
                "docs/GLOSSARY.md".into(),
                "# 术语表\n\n## 常用术语\n\n| 术语 | 一句话 |\n| --- | --- |\n| owner | 当前负责某个房间的进程 |\n| 接管 | 另一个进程成为新 owner |\n".into(),
            ),
            ("docs/d.md".into(), "# 设计\n\n## 9.2 Single-owner LWW\n\n无关。\n".into()),
        ],
        &sections,
        "https://github.com/o/r".into(),
    );
    let results = library.search("owner", 10);
    let rows: Vec<_> = results
        .iter()
        .map(|result| (result.url(), result.title()))
        .collect();
    assert_eq!(
        rows,
        [
            ("/docs/s1/glossary#term-owner", "owner"),
            ("/docs/s0/t", "有状态房间"),
            ("/docs/s2/d#92-single-owner-lww", "9.2 Single-owner LWW"),
        ]
    );
    assert_eq!(
        results[0].description_text(),
        Some("当前负责某个房间的进程")
    );
}

#[test]
fn a_page_titled_exactly_like_the_query_comes_before_glossary_entries_with_that_name() {
    let library = Library::build(
        vec![
            (
                "docs/g.md".into(),
                "# 术语表\n\n| 术语 | 一句话 |\n| --- | --- |\n| WebSocket | 事件式长连接 |\n"
                    .into(),
            ),
            ("docs/w.md".into(), "# WebSocket\n\n聊天室。\n".into()),
        ],
        &nav(&[
            ("概念", &[("组", &[("docs/g.md", "glossary")])]),
            ("教程", &[("组", &[("docs/w.md", "websocket")])]),
        ]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(
        urls(&library, "websocket"),
        ["/docs/s1/websocket", "/docs/s0/glossary#term-websocket"]
    );
}

#[test]
fn the_same_opening_clause_with_different_tails_is_listed_once() {
    let library = Library::build(
        vec![
            (
                "docs/a.md".into(),
                "# 甲\n\n新建 Cargo.toml，打开 SQLite 驱动：\n".into(),
            ),
            (
                "docs/b.md".into(),
                "# 乙\n\n新建 Cargo.toml，features 打开 openapi：\n".into(),
            ),
            (
                "docs/c.md".into(),
                "# 丙\n\n配置在 Cargo.toml 里。\n".into(),
            ),
        ],
        &nav(&[(
            "教程",
            &[(
                "组",
                &[("docs/a.md", "a"), ("docs/b.md", "b"), ("docs/c.md", "c")],
            )],
        )]),
        "https://github.com/o/r".into(),
    );
    assert_eq!(urls(&library, "cargo.toml"), ["/docs/s0/a", "/docs/s0/c"]);
}
