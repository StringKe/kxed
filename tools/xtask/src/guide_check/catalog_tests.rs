use super::catalog::{guides, select, Guide, SINGLE};

fn documents(paths: &[&str]) -> Vec<String> {
    guides(paths.iter().copied())
        .unwrap()
        .into_iter()
        .map(|guide| guide.document)
        .collect()
}

#[test]
fn numbered_pages_come_first_in_order_and_single_guides_follow() {
    let found = guides(
        [
            "docs/guide/02-http.md",
            "docs/guide/README.md",
            "docs/guide/troubleshooting.md",
            "docs/guide/01-start.md",
            "docs/en/guide/01-start.md",
            "docs/guide/assets/03-x.md",
            "docs/guide/notes.md",
            "docs/SPEC.md",
        ]
        .into_iter(),
    )
    .unwrap();
    let mut expected = vec![
        Guide {
            name: "guide-01-start".to_owned(),
            document: "docs/guide/01-start.md".to_owned(),
        },
        Guide {
            name: "guide-02-http".to_owned(),
            document: "docs/guide/02-http.md".to_owned(),
        },
    ];
    expected.extend(SINGLE.iter().map(|(name, document)| Guide {
        name: (*name).to_owned(),
        document: (*document).to_owned(),
    }));
    assert_eq!(found, expected);
}

#[test]
fn without_pages_only_the_single_guides_remain() {
    let single: Vec<&str> = SINGLE.iter().map(|(_, document)| *document).collect();
    assert_eq!(documents(&["docs/guide/README.md"]), single);
    assert_eq!(documents(&[]), single);
}

#[test]
fn a_gap_or_a_repeated_number_fails() {
    let gap = guides(["docs/guide/01-start.md", "docs/guide/03-ws.md"].into_iter()).unwrap_err();
    assert!(
        format!("{gap:#}")
            .contains("docs/guide/03-ws.md is numbered 03 but the next guide page must be 02"),
        "{gap:#}"
    );
    let late = guides(["docs/guide/02-http.md"].into_iter()).unwrap_err();
    assert!(format!("{late:#}").contains("must be 01"), "{late:#}");
    let twice = guides(["docs/guide/01-a.md", "docs/guide/01-b.md"].into_iter()).unwrap_err();
    assert!(
        format!("{twice:#}")
            .contains("docs/guide/01-a.md and docs/guide/01-b.md share the number 01"),
        "{twice:#}"
    );
}

fn arguments(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

#[test]
fn only_selects_the_named_guides_and_rejects_unknown_ones() {
    let all = guides(["docs/guide/01-start.md", "docs/guide/02-http.md"].into_iter()).unwrap();
    assert_eq!(select(all.clone(), &[]).unwrap(), all);
    let one = select(
        all.clone(),
        &arguments(&[
            "--only",
            "./docs/guide/02-http.md",
            "--only",
            "docs/FLY-GUIDE.md",
        ]),
    )
    .unwrap();
    let names: Vec<&str> = one.iter().map(|guide| guide.document.as_str()).collect();
    assert_eq!(names, ["docs/guide/02-http.md", "docs/FLY-GUIDE.md"]);
    let unknown = select(all.clone(), &arguments(&["--only", "docs/guide/09-x.md"])).unwrap_err();
    assert!(
        format!("{unknown:#}").starts_with(
            "docs/guide/09-x.md is not a guide; choose one of: docs/guide/01-start.md"
        ),
        "{unknown:#}"
    );
    assert!(select(all.clone(), &arguments(&["--only"])).is_err());
    assert!(select(all, &arguments(&["--all"])).is_err());
}

const PAGE: &str = "# 页\n\n新建 `Cargo.toml`：\n\n```toml\n[package]\nname = \"NAME\"\n\n[dependencies]\nkxed = \"0.1\"\n```\n\n新建 `src/main.rs`：\n\n```rust\nfn main() {}\n```\n";

#[test]
fn two_guides_with_one_package_name_are_reported_with_both_paths() {
    let planned: Vec<(Guide, Vec<super::Stage>)> =
        [("01-a", "shared"), ("02-b", "shared"), ("03-c", "own")]
            .into_iter()
            .map(|(stem, package)| {
                let document = format!("docs/guide/{stem}.md");
                let stages = super::plan(&document, &PAGE.replace("NAME", package)).unwrap();
                let guide = Guide {
                    name: format!("guide-{stem}"),
                    document,
                };
                (guide, stages)
            })
            .collect();
    assert_eq!(
        super::shared_packages(&planned).unwrap(),
        ["docs/guide/01-a.md and docs/guide/02-b.md both use package name `shared`; give each guide its own `[package] name`"]
    );
}
