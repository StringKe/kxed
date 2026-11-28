use super::{render::SPLIT_BYTES, Library};
use crate::config::{NavGroup, NavPage, NavSection};

type Pages<'a> = &'a [(&'a str, &'a str)];

/// 测试用目录：`(大区, [(分组, [(路径, 地址短名)])])`，大区的 key 取它的名字，第 n 个大区的地址段是 `s<n>`；页面名字取文档的一级标题。
pub(crate) fn nav(sections: &[(&str, &[(&str, Pages)])]) -> Vec<NavSection> {
    sections
        .iter()
        .enumerate()
        .map(|(index, (title, groups))| NavSection {
            key: (*title).to_owned(),
            title: (*title).to_owned(),
            prefix: Some(format!("s{index}")),
            group: groups
                .iter()
                .map(|(group, pages)| NavGroup {
                    title: (*group).to_owned(),
                    pages: pages
                        .iter()
                        .map(|(path, slug)| NavPage {
                            path: (*path).to_owned(),
                            slug: (*slug).to_owned(),
                            ..NavPage::default()
                        })
                        .collect(),
                })
                .collect(),
            ..NavSection::default()
        })
        .collect()
}

fn library() -> Library {
    Library::build(
        vec![
            (
                "docs/guide/01-start.md".into(),
                "# 第一个应用\n\n见 [HTTP](02-http.md) 与 [审计](../AUDIT.md)。\n".into(),
            ),
            (
                "docs/guide/02-http.md".into(),
                "# HTTP 路由\n\n正文提到 Router。\n".into(),
            ),
            (
                "plugins/auth/README.md".into(),
                "# 认证\n\n## 会话撤销\n\ntoken 立即失效。\n".into(),
            ),
            ("docs/MODEL.md".into(), "# 运行模型\n".into()),
            ("docs/AUDIT.md".into(), "# 审计\n".into()),
            ("examples/hello/README.md".into(), "# hello\n".into()),
        ],
        &nav(&[
            (
                "教程",
                &[
                    ("序言", &[("docs/guide/01-start.md", "start")]),
                    (
                        "HTTP",
                        &[
                            ("docs/guide/02-http.md", "http"),
                            ("plugins/auth/README.md", "auth"),
                        ],
                    ),
                ],
            ),
            ("概念", &[("模型", &[("docs/MODEL.md", "model")])]),
        ]),
        "https://github.com/o/r".into(),
    )
}

#[test]
fn the_tree_follows_sections_groups_and_h1_titles() {
    let library = library();
    let sections: Vec<_> = library
        .sections()
        .iter()
        .map(|section| {
            let groups: Vec<_> = library
                .tree(section)
                .map(|(group, docs)| {
                    (
                        group,
                        docs.iter()
                            .map(|doc| (doc.route.as_str(), doc.title.as_str()))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect();
            (section.title.as_str(), section.landing.as_str(), groups)
        })
        .collect();
    assert_eq!(
        sections,
        [
            (
                "教程",
                "/docs/s0",
                vec![
                    ("序言", vec![("/docs/s0/start", "第一个应用")]),
                    (
                        "HTTP",
                        vec![("/docs/s0/http", "HTTP 路由"), ("/docs/s0/auth", "认证")]
                    )
                ]
            ),
            (
                "概念",
                "/docs/s1",
                vec![("模型", vec![("/docs/s1/model", "运行模型")])]
            )
        ]
    );
    assert_eq!(
        library.doc("/examples/hello").map(|doc| doc.title.as_str()),
        Some("hello")
    );
    assert!(library.doc("/docs/AUDIT").is_none());
}

#[test]
fn links_to_unpublished_documents_point_at_github() {
    let library = library();
    let html = &library.doc("/docs/s0/start").unwrap().html;
    assert!(html.contains("href=\"/docs/s0/http\""), "{html}");
    assert!(
        html.contains("href=\"https://github.com/o/r/blob/main/docs/AUDIT.md\""),
        "{html}"
    );
}

#[test]
fn the_old_addresses_are_listed_with_the_page_they_moved_to() {
    let library = library();
    assert_eq!(
        library.moved(),
        [
            (
                "/docs/guide/01-start".to_owned(),
                "/docs/s0/start".to_owned()
            ),
            ("/docs/guide/02-http".to_owned(), "/docs/s0/http".to_owned()),
            ("/docs/plugins/auth".to_owned(), "/docs/s0/auth".to_owned()),
            ("/docs/MODEL".to_owned(), "/docs/s1/model".to_owned()),
        ]
    );
    assert_eq!(library.route("docs/MODEL.md"), Some("/docs/s1/model"));
    assert_eq!(library.route("docs/AUDIT.md"), None);
}

#[test]
fn neighbors_follow_the_reading_order_but_stop_at_the_section_edge() {
    let library = library();
    let routes = |route: &str| {
        let (previous, next) = library.neighbors(route);
        (
            previous.map(|doc| doc.title.as_str()),
            next.map(|doc| doc.title.as_str()),
        )
    };
    assert_eq!(routes("/docs/s0/start"), (None, Some("HTTP 路由")));
    assert_eq!(routes("/docs/s0/http"), (Some("第一个应用"), Some("认证")));
    assert_eq!(routes("/docs/s0/auth"), (Some("HTTP 路由"), None));
    assert_eq!(routes("/docs/s1/model"), (None, None));
    assert_eq!(routes("/examples/hello"), (None, None));
}

#[test]
fn long_outlines_keep_only_second_level_headings() {
    let levels = |source: String| {
        let library = Library::build(
            vec![("docs/a.md".into(), source)],
            &nav(&[("教程", &[("序言", &[("docs/a.md", "a")])])]),
            "https://github.com/o/r".into(),
        );
        let doc = library.doc("/docs/s0/a").unwrap();
        super::outline(&doc.toc)
            .iter()
            .map(|entry| entry.level)
            .collect::<Vec<_>>()
    };
    assert_eq!(levels("# t\n\n## a\n\n### b\n".into()), [2, 3]);
    let long: String = (0..13)
        .map(|n| format!("## a{n}\n\n### b{n}\n\n"))
        .collect();
    assert_eq!(levels(format!("# t\n\n{long}")), [2; 13]);
}

#[test]
fn edit_links_point_at_the_file() {
    let library = library();
    assert_eq!(
        library.edit_url("docs/guide/02-http.md"),
        "https://github.com/o/r/edit/main/docs/guide/02-http.md"
    );
}

#[test]
fn every_section_has_a_generated_landing_with_reading_paths() {
    let mut sections = nav(&[(
        "教程",
        &[
            ("入门", &[("docs/guide/01-start.md", "start")]),
            ("进阶", &[("docs/guide/02-http.md", "http")]),
        ],
    )]);
    sections[0].prefix = Some("guide".to_owned());
    sections[0].summary = "逐篇可运行".to_owned();
    sections[0].path = vec![crate::config::NavPath {
        title: "先读".to_owned(),
        text: "最短路径".to_owned(),
        steps: vec!["docs/guide/02-http.md".to_owned()],
    }];
    let library = Library::build(
        vec![
            (
                "docs/guide/01-start.md".into(),
                "# 起点\n\n回到 [教程](README.md) 与 [仓库](../../README.md#快速开始)。\n".into(),
            ),
            ("docs/guide/02-http.md".into(), "# HTTP\n".into()),
        ],
        &sections,
        "https://github.com/o/r".into(),
    );
    let section = library.section_with_landing("/docs/guide").unwrap();
    assert_eq!(
        section.lede, "逐篇可运行",
        "the lede falls back to the summary"
    );
    assert_eq!(library.first(section).route, "/docs/guide/start");
    assert_eq!(
        section.paths[0].steps,
        [("/docs/guide/http".to_owned(), "HTTP".to_owned())],
        "a reading path step is named after the document's own heading"
    );
    let html = &library.doc("/docs/guide/start").unwrap().html;
    assert!(
        html.contains("href=\"/docs/guide\""),
        "the guide README is the landing: {html}"
    );
    assert!(
        html.contains("href=\"https://github.com/o/r/blob/main/README.md#%E5%BF%AB%E9%80%9F%E5%BC%80%E5%A7%8B\""),
        "{html}"
    );
}

fn split_library() -> Library {
    let filler = "填充。\n\n".repeat(SPLIT_BYTES / 10);
    let big = format!(
        "# 合同\n\n引言，见 [表格](#表格) 与 [详情](#详情)。\n\n## 表格\n\n### 列\n\n正文，回到 [引言](#合同)。\n\n## 详情\n\n见 [列](#列)。\n\n{filler}"
    );
    Library::build(
        vec![
            ("docs/big.md".into(), big),
            (
                "docs/other.md".into(),
                "# 另一篇\n\n见 [详情](big.md#详情) 与 [整篇](big.md)。\n".into(),
            ),
        ],
        &nav(&[(
            "参考",
            &[("组", &[("docs/big.md", "big"), ("docs/other.md", "other")])],
        )]),
        "https://github.com/o/r".into(),
    )
}

#[test]
fn a_long_document_becomes_a_page_plus_one_page_per_second_level_heading() {
    let library = split_library();
    let big = library.doc("/docs/s0/big").unwrap();
    let parts: Vec<_> = library
        .parts(big)
        .iter()
        .map(|part| {
            (
                part.route.as_str(),
                part.title.as_str(),
                part.doc_title.as_str(),
            )
        })
        .collect();
    assert_eq!(
        parts,
        [
            ("/docs/s0/big/表格", "表格", "合同"),
            ("/docs/s0/big/详情", "详情", "合同")
        ]
    );
    assert!(library
        .parts(library.doc("/docs/s0/other").unwrap())
        .is_empty());
    let section = library.section_by_key("参考").unwrap();
    let titles: Vec<_> = library
        .tree(section)
        .flat_map(|(_, docs)| docs.iter().filter(|doc| !doc.is_part()))
        .map(|doc| doc.title.as_str())
        .collect();
    assert_eq!(
        titles,
        ["合同", "另一篇"],
        "parts are not listed as documents"
    );
}

#[test]
fn links_across_the_pages_of_a_split_document_land_on_the_right_page() {
    let library = split_library();
    let html = |route: &str| library.doc(route).unwrap().html.clone();
    let intro = html("/docs/s0/big");
    assert!(
        intro.contains("href=\"/docs/s0/big/%E8%A1%A8%E6%A0%BC#%E8%A1%A8%E6%A0%BC\""),
        "{intro}"
    );
    let table = html("/docs/s0/big/表格");
    assert!(
        table.contains("href=\"/docs/s0/big#%E5%90%88%E5%90%8C\""),
        "{table}"
    );
    let detail = html("/docs/s0/big/详情");
    assert!(
        detail.contains("href=\"/docs/s0/big/%E8%A1%A8%E6%A0%BC#%E5%88%97\""),
        "{detail}"
    );
    let other = html("/docs/s0/other");
    assert!(
        other.contains("href=\"/docs/s0/big/%E8%AF%A6%E6%83%85#%E8%AF%A6%E6%83%85\""),
        "{other}"
    );
    assert!(other.contains("href=\"/docs/s0/big\""), "{other}");
}

#[test]
fn neighbors_walk_through_the_parts_in_reading_order() {
    let library = split_library();
    let title = |doc: Option<&super::Doc>| doc.map(|doc| doc.title.clone());
    let (previous, next) = library.neighbors("/docs/s0/big");
    assert_eq!(
        (title(previous), title(next)),
        (None, Some("表格".to_owned()))
    );
    let (previous, next) = library.neighbors("/docs/s0/big/详情");
    assert_eq!(
        (title(previous), title(next)),
        (Some("表格".to_owned()), Some("另一篇".to_owned()))
    );
}
