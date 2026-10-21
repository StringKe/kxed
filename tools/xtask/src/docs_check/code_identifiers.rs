//! 内部字段、函数与测试辅助改名后，编译器拦不住留在别处的旧名：另一个同名的内部名字照样编译，测试里的辅助函数也一样。
//! 按 `renames::INTERNAL` 里标识符形态的旧名扫 Rust 代码本身，生产代码与测试一起；生产代码的注释与字符串由 `removed_names` 扫，测试文件与内联测试模块的注释和字符串在这里按整张名单扫。

use super::removed_names::{is_production_rust, Matcher};
use super::renames::INTERNAL;
use super::rust_text::{all_comments_and_strings, code_only, inline_test_comments_and_strings};
use super::{read, tracked, Tracked};
use anyhow::Result;
use std::path::Path;

/// 上游副本不归本仓库改；docs_check 的名单与用例要写出旧名本身。
const SKIPPED: &[&str] = &["third_party/", "tools/xtask/src/docs_check/"];
const MIN_LENGTH: usize = 6;

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let names = identifiers(INTERNAL);
    let matcher = Matcher::new(&names)?;
    let wording = Matcher::new(INTERNAL)?;
    let mut failures = Vec::new();
    for path in tracked.files().filter(|path| is_scanned(path)) {
        let source = read(root, path)?;
        failures.extend(check(&matcher, path, &code_only(&source)));
        failures.extend(test_text(&wording, path, &source));
    }
    Ok(failures)
}

/// 测试源码与生产源码内联测试模块的注释和字符串里出现的旧名与旧措辞；生产部分由 `removed_names` 查，这里不重复报。
pub(super) fn test_text(matcher: &Matcher, path: &str, source: &str) -> Vec<String> {
    let text = match is_production_rust(path) {
        true => inline_test_comments_and_strings(source),
        false => all_comments_and_strings(source),
    };
    let mut failures = Vec::new();
    for (index, line) in text.lines().enumerate() {
        for (name, current) in matcher.found(line) {
            failures.push(format!(
                "{path}:{}: a test comment or string mentions the renamed `{name}`; write `{current}`",
                index + 1
            ));
        }
    }
    failures
}

/// 名单里按标识符匹配的旧名；短名与单个单词在代码里有太多无关的同名，只留在文档与注释里查。
pub(super) fn identifiers<'a>(names: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    names
        .iter()
        .copied()
        .filter(|(name, _)| is_identifier(name))
        .collect()
}

/// 长度不少于 6、含下划线的 snake_case，或至少两段的 CamelCase。
pub(super) fn is_identifier(name: &str) -> bool {
    let shaped = name
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    let camel = name.starts_with(|first: char| first.is_ascii_uppercase())
        && name.chars().any(|character| character.is_ascii_lowercase())
        && name.chars().filter(char::is_ascii_uppercase).count() >= 2;
    shaped && name.len() >= MIN_LENGTH && (name.contains('_') || camel)
}

/// 仓库自己维护的 Rust 文件，测试目录、`tests.rs` 与 `*_tests.rs` 都算。
pub(super) fn is_scanned(path: &str) -> bool {
    path.ends_with(".rs")
        && tracked::is_authored(path)
        && !SKIPPED.iter().any(|prefix| path.starts_with(prefix))
}

/// `code` 是 [`code_only`] 的结果，行号与源文件一致。
pub(super) fn check(matcher: &Matcher, path: &str, code: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in code.lines().enumerate() {
        for (name, current) in matcher.found(line) {
            failures.push(format!(
                "{path}:{}: uses the renamed identifier `{name}`; write `{current}`",
                index + 1
            ));
        }
    }
    failures
}
