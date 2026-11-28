use std::ffi::OsStr;
use std::path::{Component, Path};

/// 共享测试期限只在一处定义，副本会各自被调大，testing-contract 的统一上限随之失效。
pub(super) const CANONICAL: &str = "crates/core/src/testing/limits.rs";
pub(super) const SHARED: &[(&str, u64)] = &[
    ("EVENT_LIMIT", 55_000),
    ("STORAGE_SETTLE", 30_000),
    ("UNTESTED_LEASE", 3_600_000),
    ("UNTESTED_DEADLINE", 30_000),
];
const EVENT_LIMIT_SECS: u64 = 55;

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs")
        || path == Path::new(CANONICAL)
    {
        return Vec::new();
    }
    let in_tests = path
        .components()
        .any(|component| component == Component::Normal(OsStr::new("tests")));
    let event_literal = format!("Duration::from_secs({EVENT_LIMIT_SECS})");
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let line_number = index + 1;
        for (name, _) in SHARED {
            if defines(line, name) {
                failures.push(format!(
                    "{}:{line_number}: redefines shared test limit {name}; import kxed_core::testing::{name} (or kxed::testing::{name})",
                    path.display()
                ));
            }
        }
        if line.contains(&event_literal) {
            failures.push(format!(
                "{}:{line_number}: copies the EVENT_LIMIT value; import kxed_core::testing::EVENT_LIMIT",
                path.display()
            ));
        }
        if !in_tests {
            continue;
        }
        if literal_settled_wait(line) {
            failures.push(format!(
                "{}:{line_number}: waits for a task outcome under a literal timeout; use kxed_core::testing::EVENT_LIMIT, or geometric_midpoint for an upper bound",
                path.display()
            ));
        }
        let Some((name, millis)) = duration_const(line, lines.get(index + 1).copied()) else {
            continue;
        };
        let copied: Vec<_> = SHARED
            .iter()
            .filter(|(shared, value)| *value == millis && *shared != name)
            .map(|(shared, _)| *shared)
            .collect();
        if !copied.is_empty() {
            failures.push(format!(
                "{}:{line_number}: {name} copies the value of shared test limit {}; import it from kxed_core::testing (or kxed::testing)",
                path.display(),
                copied.join(" or ")
            ));
        }
    }
    failures
}

fn defines(line: &str, name: &str) -> bool {
    let Some(start) = line.find("const ") else {
        return false;
    };
    let rest = line[start + "const ".len()..].trim_start();
    rest.strip_prefix(name)
        .is_some_and(|tail| tail.trim_start().starts_with(':'))
}

fn literal_settled_wait(line: &str) -> bool {
    let Some(start) = line.find("timeout(") else {
        return false;
    };
    let rest = &line[start + "timeout(".len()..];
    let rest = rest.strip_prefix("std::time::").unwrap_or(rest);
    rest.starts_with("Duration::from_") && rest.contains("settled(")
}

/// 识别 `const NAME: Duration = Duration::from_secs(N)` 或 `from_millis(N)`，右值换到下一行时一并读取，返回名字与毫秒数。
pub(super) fn duration_const<'a>(line: &'a str, next: Option<&str>) -> Option<(&'a str, u64)> {
    let start = line.find("const ")?;
    let rest = line[start + "const ".len()..].trim_start();
    let (name, tail) = rest.split_once(':')?;
    let (kind, value) = tail.split_once('=')?;
    let kind = kind.trim();
    if kind != "Duration" && kind != "std::time::Duration" {
        return None;
    }
    let value = match value.trim() {
        "" => next?.trim(),
        value => value,
    };
    let value = value.strip_prefix("std::time::").unwrap_or(value);
    let (scale, digits) = if let Some(digits) = value.strip_prefix("Duration::from_secs(") {
        (1_000, digits)
    } else {
        (1, value.strip_prefix("Duration::from_millis(")?)
    };
    let digits = digits[..digits.find(')')?].replace('_', "");
    let amount: u64 = digits.parse().ok()?;
    Some((name.trim(), amount.checked_mul(scale)?))
}
