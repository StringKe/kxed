use super::super::super::{nav, Library};
use super::urls;

#[test]
fn attribute_macro_syntax_matches_terms_titles_and_sections() {
    let docs = vec![
        (
            "docs/GLOSSARY.md".into(),
            "# 术语表\n\n| 术语 | 一句话 |\n| --- | --- |\n| #[query]、#[mutation]、#[subscription] | 类型化服务端业务函数 |\n".into(),
        ),
        (
            "docs/guide/23-procedures.md".into(),
            "# Procedure：query、mutation 与 subscription\n\n写一份函数同时暴露 REST 与 `/_rpc`。\n".into(),
        ),
        (
            "docs/PROCEDURE.md".into(),
            "# Procedure\n\n## 声明 query、mutation 与 subscription\n\n用 `#[query]` 声明只读契约。\n".into(),
        ),
    ];
    let sections = nav(&[
        (
            "教程",
            &[("组", &[("docs/guide/23-procedures.md", "procedures")])],
        ),
        (
            "概念",
            &[(
                "组",
                &[
                    ("docs/PROCEDURE.md", "procedure"),
                    ("docs/GLOSSARY.md", "glossary"),
                ],
            )],
        ),
    ]);
    let library = Library::build(docs, &sections, "https://github.com/o/r".into());
    for macro_query in ["#[query]", "#[mutation]", "#[subscription]"] {
        let found = urls(&library, macro_query);
        assert!(
            found.iter().any(|u| u.starts_with("/docs/s1/glossary#")),
            "{macro_query}: {found:?}"
        );
        assert!(
            found.contains(&"/docs/s0/procedures".to_owned()),
            "{macro_query}: {found:?}"
        );
        assert!(
            found.iter().any(|u| u.starts_with("/docs/s1/procedure")),
            "{macro_query}: {found:?}"
        );
    }
}
