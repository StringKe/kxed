use super::super::commands::steps;
use super::super::rounds::ROUNDS;
use crate::support;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::Command;

struct PackageMeta {
    features: BTreeSet<String>,
    tests: BTreeSet<String>,
    bins: BTreeSet<String>,
    has_lib: bool,
}

fn workspace_packages() -> BTreeMap<String, PackageMeta> {
    let root = support::workspace_root();
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut packages = BTreeMap::new();
    for package in metadata["packages"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap().to_owned();
        let features = package["features"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(feature, _)| feature.clone())
            .collect();
        let mut tests = BTreeSet::new();
        let mut bins = BTreeSet::new();
        let mut has_lib = false;
        for target in package["targets"].as_array().into_iter().flatten() {
            let target_name = target["name"].as_str().unwrap().to_owned();
            for kind in target["kind"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                match kind {
                    "test" => {
                        tests.insert(target_name.clone());
                    }
                    "bin" => {
                        bins.insert(target_name.clone());
                    }
                    "lib" | "rlib" | "proc-macro" => has_lib = true,
                    _ => {}
                }
            }
        }
        packages.insert(
            name,
            PackageMeta {
                features,
                tests,
                bins,
                has_lib,
            },
        );
    }
    packages
}

fn binary_clauses(filter: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = filter;
    while let Some(start) = rest.find("binary(") {
        let body = &rest[start + "binary(".len()..];
        let end = body.find(')').unwrap_or(body.len());
        found.push(body[..end].trim());
        rest = &body[end..];
    }
    found
}

/// 校验每条 cargo 测试命令引用的 `-p`、`--features`、`--test`、`--lib` 与 nextest `binary(..)` 都在当前 workspace 中真实存在。
fn invalid_cargo_args(args: &[String], packages: &BTreeMap<String, PackageMeta>) -> Vec<String> {
    let before_dash = args.split(|arg| arg == "--").next().unwrap_or(args);
    let mut pkg = None;
    let mut features = Vec::new();
    let mut tests = Vec::new();
    let mut binaries = Vec::new();
    let mut wants_lib = false;
    let mut index = 0;
    while index < before_dash.len() {
        match before_dash[index].as_str() {
            "-p" | "--package" => {
                pkg = before_dash.get(index + 1).map(String::as_str);
                index += 2;
            }
            "--features" | "-F" => {
                if let Some(list) = before_dash.get(index + 1) {
                    features.extend(list.split([',', ' ']).filter(|feature| !feature.is_empty()));
                }
                index += 2;
            }
            "--test" => {
                if let Some(target) = before_dash.get(index + 1) {
                    tests.push(target.as_str());
                }
                index += 2;
            }
            "--lib" => {
                wants_lib = true;
                index += 1;
            }
            "-E" => {
                if let Some(filter) = before_dash.get(index + 1) {
                    binaries.extend(binary_clauses(filter));
                }
                index += 2;
            }
            _ => index += 1,
        }
    }
    let Some(pkg) = pkg else {
        return vec![format!("missing -p <pkg> in `{}`", args.join(" "))];
    };
    let Some(meta) = packages.get(pkg) else {
        return vec![format!("unknown workspace package `{pkg}`")];
    };
    let mut errors = Vec::new();
    if wants_lib && !meta.has_lib {
        errors.push(format!("package `{pkg}` has no lib target"));
    }
    for feature in features {
        if !meta.features.contains(feature) {
            errors.push(format!("package `{pkg}` has no feature `{feature}`"));
        }
    }
    for target in tests {
        if !meta.tests.contains(target) {
            errors.push(format!("package `{pkg}` has no test target `{target}`"));
        }
    }
    for binary in binaries {
        if !meta.tests.contains(binary) && !meta.bins.contains(binary) {
            errors.push(format!("package `{pkg}` has no binary target `{binary}`"));
        }
    }
    errors
}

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
    assert!(
        unmatched(
            "binary(audit_ui) & test(audit_and_tenant_macro_contract)",
            &names
        )
        .is_empty()
    );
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

#[test]
fn round_cargo_commands_reference_real_workspace_packages_features_and_targets() {
    let packages = workspace_packages();
    let mut errors = Vec::new();
    for spec in ROUNDS {
        for target in spec.targets {
            for step in steps(spec.name, *target) {
                if step.program != "cargo" {
                    continue;
                }
                for error in invalid_cargo_args(&step.args, &packages) {
                    errors.push(format!("{} ({}): {error}", spec.name, target.label()));
                }
            }
        }
    }
    assert!(
        errors.is_empty(),
        "invalid cargo round commands: {errors:#?}"
    );
}

#[test]
fn cargo_command_validation_rejects_retired_packages_features_and_targets() {
    let packages = BTreeMap::from([(
        "kxed-plugins".to_owned(),
        PackageMeta {
            features: BTreeSet::from(["cache-redis".to_owned()]),
            tests: BTreeSet::from(["cache_topology".to_owned()]),
            bins: BTreeSet::new(),
            has_lib: true,
        },
    )]);
    let retired_pkg: Vec<String> = ["test", "-p", "kxed-plugin-cache", "--test", "topology"]
        .map(str::to_owned)
        .into();
    assert_eq!(
        invalid_cargo_args(&retired_pkg, &packages),
        ["unknown workspace package `kxed-plugin-cache`"]
    );
    let retired_parts: Vec<String> = [
        "nextest",
        "run",
        "-p",
        "kxed-plugins",
        "--features",
        "storage-redis",
        "--test",
        "topology",
        "-E",
        "binary(storage_sql)",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(
        invalid_cargo_args(&retired_parts, &packages),
        [
            "package `kxed-plugins` has no feature `storage-redis`",
            "package `kxed-plugins` has no test target `topology`",
            "package `kxed-plugins` has no binary target `storage_sql`",
        ]
    );
}
