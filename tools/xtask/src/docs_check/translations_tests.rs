use super::translations::{compare, pairs};
use super::{check, Tracked};
use std::collections::BTreeSet;

const CHINESE: &str = "# kxed\n\n## 1. 快速开始\n\n说明。\n\n```rust\n// 启动应用\nfn main() {}\n```\n\n### 1.1 配置\n\n```toml\n# 依赖\n[dependencies]\nkxed = \"x\"\n```\n\n```bash\n#!/usr/bin/env bash\n# 运行\ncargo run\n```\n";
const ENGLISH: &str = "# kxed\n\n## 1. Quick start\n\nProse.\n\n```rust\n// Start the app\nfn main() {}\n```\n\n### 1.1 Configuration\n\n```toml\n# Dependencies\n[dependencies]\nkxed = \"x\"\n```\n\n```bash\n#!/usr/bin/env bash\n# Run it\ncargo run\n```\n";

fn compared(english: &str) -> Vec<String> {
    compare("README.md", CHINESE, "docs/en/README.md", english)
}

#[test]
fn translated_prose_and_comments_with_the_same_structure_pass() {
    assert_eq!(compared(ENGLISH), Vec::<String>::new());
}

#[test]
fn a_heading_with_another_number_or_level_fails() {
    let renumbered = compared(&ENGLISH.replace("### 1.1 Configuration", "### 1.2 Configuration"));
    assert_eq!(renumbered.len(), 1, "{renumbered:#?}");
    assert!(
        renumbered[0].starts_with("docs/en/README.md:12: heading `1.2 Configuration`"),
        "{renumbered:#?}"
    );
    let level = compared(&ENGLISH.replace("### 1.1 Configuration", "## 1.1 Configuration"));
    assert!(level[0].contains("in level or number"), "{level:#?}");
    let extra = compared(&format!("{ENGLISH}\n## 2. Extra\n"));
    assert_eq!(
        extra,
        vec!["docs/en/README.md has 4 headings but README.md has 3"]
    );
}

#[test]
fn code_that_differs_outside_comment_lines_fails() {
    let changed = compared(&ENGLISH.replace("fn main() {}", "fn main() { run() }"));
    assert_eq!(
        changed,
        vec![
            "docs/en/README.md:7: code block differs from README.md:7 after removing comment lines"
        ]
    );
    let toml = compared(&ENGLISH.replace("kxed = \"x\"", "kxed = \"y\""));
    assert_eq!(toml.len(), 1, "{toml:#?}");
}

#[test]
fn shebang_and_attribute_lines_are_code_not_comments() {
    let shebang = compared(&ENGLISH.replace("#!/usr/bin/env bash\n", ""));
    assert_eq!(shebang.len(), 1, "{shebang:#?}");
    let chinese = CHINESE.replace("fn main() {}", "#[tokio::main]\nfn main() {}");
    let found = compare("README.md", &chinese, "docs/en/README.md", ENGLISH);
    assert_eq!(found.len(), 1, "{found:#?}");
}

#[test]
fn a_different_info_string_or_block_count_fails() {
    let info = compared(&ENGLISH.replace("```bash", "```sh"));
    assert_eq!(
        info,
        vec!["docs/en/README.md:20: code block info `sh` differs from README.md:20 `bash`"]
    );
    let fewer = compared(&ENGLISH.replace(
        "```bash\n#!/usr/bin/env bash\n# Run it\ncargo run\n```\n",
        "",
    ));
    assert_eq!(
        fewer,
        vec!["docs/en/README.md has 2 code blocks but README.md has 3"]
    );
}

#[test]
fn every_original_needs_its_translation_file() {
    let directory = tempfile::tempdir().unwrap();
    let files = [
        ("README.md", CHINESE),
        ("docs/MODEL.md", "# 模型\n"),
        ("docs/en/MODEL.md", "# Model\n"),
    ];
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|(path, _)| (*path).to_owned()));
    let found = check(directory.path(), &tracked, &BTreeSet::new()).unwrap();
    assert_eq!(
        found,
        vec!["docs/en/README.md is missing; it is the English translation of README.md"]
    );
}

#[test]
fn guide_pages_pair_by_file_name_in_both_directions() {
    let tracked = Tracked::new(
        [
            "docs/guide/01-start.md",
            "docs/guide/README.md",
            "docs/en/guide/01-start.md",
            "docs/en/guide/09-gone.md",
            "docs/guide/images/a.png",
        ]
        .map(str::to_owned),
    );
    let found: Vec<(String, String)> = pairs(&tracked).into_iter().skip(2).collect();
    let expected = [
        ("docs/guide/01-start.md", "docs/en/guide/01-start.md"),
        ("docs/guide/09-gone.md", "docs/en/guide/09-gone.md"),
        ("docs/guide/README.md", "docs/en/guide/README.md"),
    ]
    .map(|(original, english)| (original.to_owned(), english.to_owned()));
    assert_eq!(found, expected);
}

#[test]
fn a_missing_page_translation_and_an_orphan_translation_both_fail() {
    let directory = tempfile::tempdir().unwrap();
    let page = "# 起点\n\n```toml\n[package]\nname = \"guide-start\"\n```\n";
    let english = page.replace("# 起点", "# Start");
    let files = [
        ("docs/guide/01-start.md", page),
        ("docs/en/guide/01-start.md", english.as_str()),
        ("docs/guide/02-http.md", "# HTTP\n"),
        ("docs/en/guide/09-gone.md", "# Gone\n"),
    ];
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|(path, _)| (*path).to_owned()));
    let found = super::translations::check(directory.path(), &tracked).unwrap();
    assert_eq!(
        found,
        vec![
            "docs/en/guide/02-http.md is missing; it is the English translation of docs/guide/02-http.md",
            "docs/en/guide/09-gone.md has no original docs/guide/09-gone.md; delete the translation or add the Chinese page",
        ]
    );
}
