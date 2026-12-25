use super::*;
use std::collections::BTreeSet;
use std::fs;

fn write_ftl(root: &std::path::Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, content).expect("write ftl");
}

#[test]
fn integrity_check_passes_for_clean_consistent_catalogs() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_ftl(
        dir.path(),
        "en/app.ftl",
        r#"
-brand = Kxed
welcome = Welcome to { -brand }, { $name }!
price = Total is $100
items = { $count ->
    [one] 1 item for { $user }
   *[other] { $count } items for { $user }
}
"#,
    );
    write_ftl(
        dir.path(),
        "zh-CN/app.ftl",
        r#"
-brand = Kxed
welcome = 欢迎来到 { -brand }，{ $name }！
price = 总价 $100
items = { $count ->
   *[other] { $user } 有 { $count } 项
}
"#,
    );

    let report =
        check_catalog_integrity(dir.path(), &Locale::en(), &[Locale::en(), locale("zh-CN")]);
    assert!(report.is_clean(), "expected clean report, got: {report:#?}");
    assert_eq!(report.checked_files, 2);
    assert_eq!(report.baseline_keys, 3);
    assert_eq!(report.issue_count(), 0);
}

#[test]
fn integrity_check_reports_syntax_missing_extra_empty_and_placeholder_mismatches() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_ftl(
        dir.path(),
        "en/main.ftl",
        r#"
hello = Hello, { $name }!
items = { $count } items for { $user }
only-in-en = Only in English
empty-en = { "" }
"#,
    );
    write_ftl(
        dir.path(),
        "zh-CN/main.ftl",
        r#"
hello = 你好，{ $username }！
items = { $count } 个项目
extra-in-zh = 多余的键
empty-zh = { "   " }
"#,
    );
    write_ftl(
        dir.path(),
        "zh-CN/broken.ftl",
        "broken line without equals\n",
    );

    let zh = locale("zh-CN");
    let report = check_catalog_integrity(dir.path(), &Locale::en(), &[Locale::en(), zh.clone()]);
    assert!(!report.is_clean());

    assert_eq!(report.syntax_errors.len(), 1);
    assert_eq!(report.syntax_errors[0].locale.as_deref(), Some("zh-CN"));

    assert_eq!(
        report.missing_keys,
        vec![
            LocaleKeyIssue {
                locale: zh.clone(),
                key: "empty-en".to_owned(),
            },
            LocaleKeyIssue {
                locale: zh.clone(),
                key: "only-in-en".to_owned(),
            },
        ]
    );

    assert_eq!(
        report.extra_keys,
        vec![
            LocaleKeyIssue {
                locale: zh.clone(),
                key: "empty-zh".to_owned(),
            },
            LocaleKeyIssue {
                locale: zh.clone(),
                key: "extra-in-zh".to_owned(),
            },
        ]
    );

    assert_eq!(
        report.empty_values,
        vec![
            LocaleKeyIssue {
                locale: Locale::en(),
                key: "empty-en".to_owned(),
            },
            LocaleKeyIssue {
                locale: zh.clone(),
                key: "empty-zh".to_owned(),
            },
        ]
    );

    assert_eq!(
        report.placeholder_mismatches,
        vec![
            PlaceholderMismatch {
                locale: zh.clone(),
                key: "hello".to_owned(),
                expected: BTreeSet::from(["name".to_owned()]),
                actual: BTreeSet::from(["username".to_owned()]),
            },
            PlaceholderMismatch {
                locale: zh,
                key: "items".to_owned(),
                expected: BTreeSet::from(["count".to_owned(), "user".to_owned()]),
                actual: BTreeSet::from(["count".to_owned()]),
            },
        ]
    );
}

#[test]
fn integrity_check_reports_missing_dir_and_missing_supported_locale() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing_root = dir.path().join("does-not-exist");
    let report = check_catalog_integrity(&missing_root, &Locale::en(), &[Locale::en()]);
    assert!(!report.is_clean());
    assert_eq!(report.syntax_errors.len(), 1);

    write_ftl(dir.path(), "en/main.ftl", "ok = OK\n");
    let report = check_catalog_integrity(dir.path(), &Locale::en(), &[Locale::en(), locale("ja")]);
    assert!(!report.is_clean());
    assert!(
        report
            .syntax_errors
            .iter()
            .any(|issue| issue.locale.as_deref() == Some("ja"))
    );
}
