//! 改名后编译器拦不住留在别处的旧名：同名的内部名字、测试辅助与重新加回的 `pub type`、`pub use .. as` 别名照样编译。
//! 按 `renames::INTERNAL` 与公开改名表里标识符形态的旧名扫 Rust 代码本身，生产代码与测试一起；生产代码的注释与字符串由 `removed_names` 扫，
//! 测试文件与内联测试模块的注释和字符串在这里按 `INTERNAL` 整张名单扫。

use super::removed_names::{is_production_rust, Matcher, Source};
use super::renames::{renames, INTERNAL};
use super::rust_text::RustText;
use super::tracked;
use anyhow::Result;

/// 上游副本不归本仓库改；docs_check 的名单与用例要写出旧名本身。
const SKIPPED: &[&str] = &["third_party/", "tools/xtask/src/docs_check/"];
const MIN_LENGTH: usize = 6;
/// 公开改名表里与现行内部标识符同拼写、含义无关的旧名：旧名是配置键、错误码、span 名或上游 API，现行代码里的同名标识符是局部变量与内部函数。
pub(super) const SAME_SPELLING: &[&str] = &[
    "admission_deadline",
    "commit_unknown",
    "database_error",
    "http_request",
    "identity_for",
    "identity_unavailable",
    "max_send_buf_size",
];

pub(super) fn run(sources: &[Source]) -> Result<Vec<String>> {
    let names = names();
    let matcher = Matcher::new(&names)?;
    let wording = Matcher::new(INTERNAL)?;
    let mut failures = Vec::new();
    for source in sources.iter().filter(|source| is_scanned(&source.path)) {
        let Some(rust) = &source.rust else {
            continue;
        };
        failures.extend(check(&matcher, &source.path, &rust.code));
        failures.extend(test_text(&wording, &source.path, rust));
    }
    Ok(failures)
}

/// `INTERNAL` 与公开改名表里在代码中按标识符匹配的旧名；公开表的 `Type::method` 按整条路径匹配，裸方法名只在 `INTERNAL` 登记。
pub(super) fn names() -> Vec<(&'static str, &'static str)> {
    let public = renames()
        .map(|(name, current, _)| (*name, *current))
        .filter(|(name, _)| is_identifier(name) || is_path(name))
        .filter(|(name, _)| !SAME_SPELLING.contains(name));
    identifiers(INTERNAL).into_iter().chain(public).collect()
}

/// 测试源码与生产源码内联测试模块的注释和字符串里出现的旧名与旧措辞；生产部分由 `removed_names` 查，这里不重复报。
pub(super) fn test_text(matcher: &Matcher, path: &str, rust: &RustText) -> Vec<String> {
    let text = match is_production_rust(path) {
        true => &rust.test_prose,
        false => &rust.all_prose,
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
    let camel = name.starts_with(|first: char| first.is_ascii_uppercase())
        && name.chars().any(|character| character.is_ascii_lowercase())
        && name.chars().filter(char::is_ascii_uppercase).count() >= 2;
    is_segment(name) && name.len() >= MIN_LENGTH && (name.contains('_') || camel)
}

/// `Type::method`、`module::Type` 这类每一段都是标识符的路径。
pub(super) fn is_path(name: &str) -> bool {
    name.contains("::") && name.split("::").all(is_segment)
}

fn is_segment(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// 仓库自己维护的 Rust 文件，测试目录、`tests.rs` 与 `*_tests.rs` 都算。
pub(super) fn is_scanned(path: &str) -> bool {
    path.ends_with(".rs")
        && tracked::is_authored(path)
        && !SKIPPED.iter().any(|prefix| path.starts_with(prefix))
}

/// `code` 是 [`RustText::code`]，行号与源文件一致。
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
