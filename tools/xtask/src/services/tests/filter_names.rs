use super::super::commands::steps;
use super::super::rounds::ROUNDS;
use crate::support;
use std::collections::BTreeSet;
use std::fs;
use std::process::Command;

/// 取出 `test(..)` 子句的内容，按括号层数配对，正则里的分组不会截断子句。
fn test_clauses(filter: &str) -> Vec<String> {
    let mut clauses = Vec::new();
    let mut rest = filter;
    while let Some(start) = rest.find("test(") {
        let body = &rest[start + "test(".len()..];
        let mut depth = 1;
        let end = body
            .char_indices()
            .find(|(_, ch)| {
                match ch {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(body.len(), |(index, _)| index);
        clauses.push(body[..end].to_owned());
        rest = &body[end..];
    }
    clauses
}

fn tokens(clause: &str) -> impl Iterator<Item = &str> {
    clause
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|token| token.len() >= 3)
}

/// 用例全名由模块路径与函数名组成，模块名来自 `mod` 声明、文件名或目录名。
fn test_path_names() -> BTreeSet<String> {
    let root = support::workspace_root();
    let output = Command::new("git")
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
            "*.rs",
        ])
        .current_dir(&root)
        .output()
        .unwrap();
    let mut names = BTreeSet::new();
    for file in String::from_utf8(output.stdout)
        .unwrap()
        .split('\0')
        .filter(|file| !file.is_empty())
    {
        for segment in file.trim_end_matches(".rs").split('/') {
            names.insert(segment.to_owned());
        }
        let Ok(text) = fs::read_to_string(root.join(file)) else {
            continue;
        };
        for line in text.lines() {
            for keyword in ["fn ", "mod "] {
                if let Some((_, after)) = line.split_once(keyword) {
                    let name: String = after
                        .chars()
                        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                        .collect();
                    names.insert(name);
                }
            }
        }
    }
    names
}

fn unmatched(filter: &str, names: &BTreeSet<String>) -> Vec<String> {
    let mut missing = Vec::new();
    for clause in test_clauses(filter) {
        for token in tokens(&clause) {
            if !names.iter().any(|name| name.contains(token)) {
                missing.push(format!("`{token}` in test({clause})"));
            }
        }
    }
    missing
}

#[test]
fn filter_clauses_pair_parentheses_inside_a_regex() {
    let clauses = test_clauses("binary(a) & test(/^x::(tests|cancel_tests)::/) | !test(=y::z)");
    assert_eq!(clauses, ["/^x::(tests|cancel_tests)::/", "=y::z"]);
}

#[test]
fn a_renamed_test_is_reported_and_a_current_one_is_not() {
    let names = BTreeSet::from([
        "audit_and_tenant_macro_contract".to_owned(),
        "audit_ui".to_owned(),
    ]);
    assert!(unmatched(
        "binary(audit_ui) & test(audit_and_tenant_macro_contract)",
        &names
    )
    .is_empty());
    assert_eq!(
        unmatched("binary(audit_ui) & test(audit_macro_contract)", &names),
        ["`audit_macro_contract` in test(audit_macro_contract)"]
    );
}

#[test]
fn nextest_profiles_and_round_filters_name_existing_tests() {
    let names = test_path_names();
    let nextest =
        fs::read_to_string(support::workspace_root().join(".config/nextest.toml")).unwrap();
    let mut filters = vec![nextest];
    for spec in ROUNDS {
        for target in spec.targets {
            for step in steps(spec.name, *target) {
                filters.extend(step.args.into_iter().filter(|arg| arg.contains("test(")));
            }
        }
    }
    let missing: Vec<String> = filters
        .iter()
        .flat_map(|filter| unmatched(filter, &names))
        .collect();
    assert!(
        missing.is_empty(),
        "filters name tests that do not exist: {missing:?}"
    );
}
