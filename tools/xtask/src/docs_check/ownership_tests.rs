use super::ownership::{entries, run};
use super::Tracked;

const README: &str = "# 文档\n\n## 细节归属\n\n| 细节 | 识别文本 | 主参考 |\n|---|---|---|\n| Task 上限 | `63,001`、`64,504` | `SPEC.md#71-封闭类型和声明` |\n| 单帧上限 | `65024` | `RESIDENT.md` |\n";
const SPEC: &str =
    "# 规格\n\n## 7.1 封闭类型和声明\n\n输入上限 63,001 字节，结果上限 64,504 字节。\n";
const RESIDENT: &str = "# Resident\n\n单帧上限 65024。\n";

fn repository(files: &[(&str, &str)]) -> Vec<String> {
    let directory = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|(path, _)| (*path).to_owned()));
    run(directory.path(), &tracked).unwrap()
}

fn owned(extra: &[(&str, &str)]) -> Vec<String> {
    let mut files = vec![
        ("docs/README.md", README),
        ("docs/SPEC.md", SPEC),
        ("docs/RESIDENT.md", RESIDENT),
    ];
    files.extend_from_slice(extra);
    repository(&files)
}

#[test]
fn the_registry_resolves_owners_relative_to_docs() {
    let (found, failures) = entries(README);
    assert!(failures.is_empty(), "{failures:?}");
    let owners: Vec<(&str, Option<&str>, Vec<&str>)> = found
        .iter()
        .map(|entry| {
            (
                entry.owner.as_str(),
                entry.anchor.as_deref(),
                entry.texts.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        owners,
        [
            (
                "docs/SPEC.md",
                Some("71-封闭类型和声明"),
                vec!["63,001", "64,504"]
            ),
            ("docs/RESIDENT.md", None, vec!["65024"])
        ]
    );
    assert!(owned(&[]).is_empty());
}

#[test]
fn a_registered_text_outside_its_owner_fails_except_inside_code_blocks() {
    let page = "# 任务\n\n上限是 63,001。\n\n```text\n63,001\n```\n\n| 键 | 值 |\n|---|---|\n| 帧 | 65024 |\n";
    assert_eq!(
        owned(&[("docs/guide/01-start.md", page), ("CHANGELOG.md", "63,001\n"), ("docs/en/README.md", "65024\n")]),
        [
            "docs/guide/01-start.md:3: `63,001` is owned by docs/SPEC.md#71-封闭类型和声明; replace the detail with a link to docs/SPEC.md#71-封闭类型和声明",
            "docs/guide/01-start.md:11: `65024` is owned by docs/RESIDENT.md; replace the detail with a link to docs/RESIDENT.md",
        ]
    );
}

#[test]
fn a_stale_registration_fails() {
    let renamed = SPEC
        .replace("7.1 封闭类型和声明", "7.1 声明")
        .replace("64,504", "64,000");
    let found = repository(&[
        ("docs/README.md", README),
        ("docs/SPEC.md", renamed.as_str()),
        ("docs/RESIDENT.md", RESIDENT),
    ]);
    assert_eq!(
        found,
        [
            "docs/README.md:7: docs/SPEC.md has no heading `71-封闭类型和声明`",
            "docs/README.md:7: `64,504` no longer appears in its owner docs/SPEC.md; update or remove the registration",
        ]
    );
    let missing = repository(&[("docs/README.md", README), ("docs/SPEC.md", SPEC)]);
    assert_eq!(
        missing,
        ["docs/README.md:8: owner `RESIDENT.md` does not exist"]
    );
}

#[test]
fn a_missing_or_malformed_registry_fails() {
    let (_, failures) = entries("# 文档\n\n## 细节归属\n\n没有表。\n");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("docs/README.md has no `| 细节 | 识别文本 | 主参考 |` table"),
        "{failures:?}"
    );
    let malformed = "| 细节 | 识别文本 | 主参考 |\n|---|---|---|\n| 无代码 | 63,001 | `SPEC.md` |\n| 无主参考 | `65024` | RESIDENT.md |\n";
    let (found, failures) = entries(malformed);
    assert!(found.is_empty());
    assert_eq!(
        failures,
        [
            "docs/README.md:3: write each 识别文本 as inline code separated by 、",
            "docs/README.md:4: write the 主参考 cell as inline code such as `SPEC.md#锚点`",
        ]
    );
}
