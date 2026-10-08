use std::path::Path;

/// 共享测试期限只在一处定义，副本会各自被调大，testing-contract 的统一上限随之失效。
const CANONICAL: &str = "crates/core/src/testing/limits.rs";
const SHARED: &[&str] = &[
    "EVENT_LIMIT",
    "STORAGE_SETTLE",
    "UNTESTED_LEASE",
    "UNTESTED_DEADLINE",
];
const EVENT_LIMIT_SECS: u64 = 55;

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs")
        || path == Path::new(CANONICAL)
    {
        return Vec::new();
    }
    let event_literal = format!("Duration::from_secs({EVENT_LIMIT_SECS})");
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let line_number = index + 1;
        for name in SHARED {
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
