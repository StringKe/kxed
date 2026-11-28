//! 用例名是英文句子，失败报告里只显示它：不加 `test_`、`should_`、`it_` 前缀，统一写 `round_trip`，
//! 两个词以内的名字只留给子进程入口 `<角色>_entry`，共享真实存储的合同用例以 `shared_<存储>_` 开头且必须 `#[ignore]`。

use super::identifier;

const PREFIXES: &[&str] = &["test_", "should_", "it_"];
/// `shared_` 只留给共享真实存储的合同用例，后面跟这几种存储之一。
const SHARED: &str = "shared_";
const STORES: &[&str] = &["database_", "redis_"];
const ENTRY: &str = "_entry";
const SHORT_WORDS: usize = 2;
/// 测试属性与函数签名之间最多隔这么多行（其他属性与文档注释）。
const ATTRIBUTE_SPAN: usize = 12;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if !is_test_attribute(line) {
            continue;
        }
        let mut ignored = false;
        let following = lines
            .iter()
            .enumerate()
            .skip(index + 1)
            .take(ATTRIBUTE_SPAN);
        for (at, next) in following {
            let trimmed = next.trim_start();
            if trimmed.starts_with("#[ignore") {
                ignored = true;
            }
            let Some(case) = function_name(trimmed) else {
                continue;
            };
            let at = format!("{name}:{}", at + 1);
            failures.extend(
                problems(case, ignored).map(|problem| format!("{at}: test `{case}` {problem}")),
            );
            break;
        }
    }
    failures
}

/// `#[test]`、`#[tokio::test(..)]`、`#[kxed::tokio::test]` 这类路径末段是 `test` 的属性。
fn is_test_attribute(line: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix("#[") else {
        return false;
    };
    let path = rest.split(['(', ']']).next().unwrap_or_default().trim();
    path == "test" || path.ends_with("::test")
}

fn function_name(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("pub ").unwrap_or(line);
    let rest = rest.strip_prefix("async ").unwrap_or(rest);
    let name = identifier(rest.strip_prefix("fn ")?);
    (!name.is_empty()).then_some(name)
}

fn problems(case: &str, ignored: bool) -> impl Iterator<Item = String> + '_ {
    let prefix = PREFIXES.iter().find(|prefix| case.starts_with(*prefix));
    let store = case.strip_prefix(SHARED);
    let shared = store.is_some();
    let unknown_store = store.is_some_and(|rest| !STORES.iter().any(|name| rest.starts_with(name)));
    let words = case.split('_').count();
    [
        prefix.map(|prefix| format!("starts with `{prefix}`; name the observed contract as a sentence")),
        case.contains("roundtrip").then(|| "writes `roundtrip`; write `round_trip`".to_owned()),
        (words <= SHORT_WORDS && !case.ends_with(ENTRY)).then(|| format!("has {words} word(s); name it as a sentence, or `<role>{ENTRY}` for a child-process entry")),
        unknown_store.then(|| format!("starts with `{SHARED}` but names no shared store; `{SHARED}` is followed by one of {}", STORES.join(", "))),
        (shared && !ignored).then(|| "runs against a shared real store but has no #[ignore]; the rounds select it by name".to_owned()),
    ]
    .into_iter()
    .flatten()
}
