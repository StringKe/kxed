//! `docs/maintainers/NAMING.md` 里能按路径或单行源码判定的命名规则。规则写不准时收窄规则，不按文件豁免；
//! 确属例外的名字登记在 `exceptions`，NAMING.md 的例外表由 docs-check 对照同一份常量。

mod browser;
mod builders;
mod cases;
mod counters;
mod durations;
pub(crate) mod exceptions;
mod fields;
mod methods;
mod modules;
mod predicates;
pub(crate) mod setters;
mod spans;
mod stat_totals;
mod switches;
mod types;
mod unchecked;
mod vars;
mod xtask_commands;

use std::path::Path;

const PRODUCTION_ROOTS: &[&str] = &["crates/"];

/// 要对照整份文件清单或跨文件的规则：模块名与测试文件布局，远端父 span 的名字与 facade 的 span 表，`stat --remote` 汇总键与节点快照。
pub fn path_failures(names: &[String]) -> Vec<String> {
    let mut failures = modules::path_failures(names);
    failures.extend(spans::repository_failures(names));
    failures.extend(stat_totals::repository_failures(names));
    failures
}

/// 逐个源文件判定的规则；`path` 是相对仓库根的路径。
pub fn file_failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let Some(name) = path.to_str() else {
        return Vec::new();
    };
    let mut failures = vars::env_failures(name, lines);
    failures.extend(browser::failures(name, lines));
    if !name.ends_with(".rs") {
        return failures;
    }
    failures.extend(cases::failures(name, lines));
    if name == xtask_commands::MAIN {
        failures.extend(xtask_commands::failures(name, lines));
    }
    if is_test_path(name) {
        return failures;
    }
    if is_production(name) {
        let signatures = builders::signatures(lines);
        let generated = (!signatures.is_empty()).then(|| {
            let mut adjusted = lines.to_vec();
            for (index, signature) in &signatures {
                adjusted[*index] = signature.as_str();
            }
            adjusted
        });
        let lines = generated.as_deref().unwrap_or(lines);
        failures.extend(types::failures(name, lines));
        failures.extend(methods::failures(name, lines));
        failures.extend(unchecked::failures(name, lines));
        failures.extend(predicates::failures(name, lines));
        failures.extend(setters::failures(name, lines));
        failures.extend(fields::failures(name, lines));
        failures.extend(counters::failures(name, lines));
        failures.extend(durations::failures(name, lines));
        failures.extend(spans::name_failures(name, lines));
        failures.extend(modules::concatenated(name, lines));
    } else if name.starts_with("examples/") {
        failures.extend(types::config_failures(name, lines));
        failures.extend(fields::failures(name, lines));
    }
    failures
}

/// 集成测试目录、前端的 `__tests__/`、`tests.rs` 与 `*_tests.rs`；`fixtures/` 下的 consumer 工程也只为测试存在。
pub(crate) fn is_test_path(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    path.starts_with("tests/")
        || path.contains("/tests/")
        || path.contains("/__tests__/")
        || path.contains("/benches/")
        || path.contains("/fixtures/")
        || file == "tests.rs"
        || file.ends_with("_tests.rs")
}

fn is_production(path: &str) -> bool {
    PRODUCTION_ROOTS.iter().any(|root| path.starts_with(root))
}

/// 去掉行首空白后以 `//` 开头的行是注释，规则不看。
fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

/// 开头的标识符（ASCII 字母、数字与下划线）。
fn identifier(text: &str) -> &str {
    let end = text
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

#[cfg(test)]
mod browser_tests;
#[cfg(test)]
mod builders_tests;
#[cfg(test)]
mod cases_tests;
#[cfg(test)]
mod counters_tests;
#[cfg(test)]
mod durations_tests;
#[cfg(test)]
mod fields_tests;
#[cfg(test)]
mod methods_tests;
#[cfg(test)]
mod modules_tests;
#[cfg(test)]
mod predicates_tests;
#[cfg(test)]
mod setters_tests;
#[cfg(test)]
mod spans_tests;
#[cfg(test)]
mod stat_totals_tests;
#[cfg(test)]
mod switches_tests;
#[cfg(test)]
mod types_tests;
#[cfg(test)]
mod unchecked_tests;
#[cfg(test)]
mod vars_tests;
#[cfg(test)]
mod xtask_commands_tests;
