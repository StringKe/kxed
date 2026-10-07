//! `CallFailure::code()` 与 Livecell 错误码会出现在 HTTP 响应体里，调用方按它分支；
//! 每个 code 都要在 SPEC、RESIDENT 或 LIVECELL 写明，文档里 `task_`、`resident_` 开头的词也不能是代码里已不存在的 code。

use super::markdown::outline;
use super::sources::identifier;
use std::collections::BTreeSet;

pub const CODE_SOURCES: &[&str] = &[
    "capabilities/task/src/error/failure.rs",
    "capabilities/task/src/error/class.rs",
    "capabilities/resident/src/error/app_err.rs",
    "crates/kxed/src/mailbox/dispatch_error.rs",
    "crates/core/src/push_error.rs",
    "crates/core/src/handler/error/mod.rs",
    "crates/kxed/src/assembly/durable_event/emit.rs",
    "plugins/livecell/engine/src/live/error.rs",
];
pub const DOCUMENTS: &[&str] = &["docs/SPEC.md", "docs/RESIDENT.md", "docs/LIVECELL.md"];
pub const PREFIXES: &[&str] = &["task_", "resident_"];

/// 测试模块之前 `=> "code"` 与 `: &str = "code"` 里的字面量。
pub fn codes(source: &str) -> BTreeSet<String> {
    let production = source.split("#[cfg(test)]").next().unwrap_or_default();
    let mut codes = BTreeSet::new();
    for marker in ["=> \"", ": &str = \""] {
        for rest in production.split(marker).skip(1) {
            let code = identifier(rest);
            if !code.is_empty()
                && rest[code.len()..].starts_with('"')
                && code.starts_with(|character: char| character.is_ascii_lowercase())
            {
                codes.insert(code.to_owned());
            }
        }
    }
    codes
}

/// `documents` 是（路径, 内容）；`source_words` 是生产代码里以 [`PREFIXES`] 开头的标识符。
pub fn check(
    codes: &BTreeSet<String>,
    documents: &[(&str, String)],
    source_words: &BTreeSet<String>,
) -> Vec<String> {
    let mut documented = BTreeSet::new();
    let mut failures = Vec::new();
    for (document, source) in documents {
        for (line, code) in outline(source).inline_code {
            documented.extend(
                code.split(|character: char| {
                    !(character.is_ascii_alphanumeric() || character == '_')
                })
                .map(str::to_owned),
            );
            let stale = code == identifier(&code)
                && !code.ends_with('_')
                && PREFIXES.iter().any(|prefix| code.starts_with(prefix))
                && !codes.contains(&code)
                && !source_words.contains(&code);
            if stale {
                failures.push(format!("{document}:{line}: `{code}` is not an error code or identifier in the production sources"));
            }
        }
    }
    for code in codes.iter().filter(|code| !documented.contains(*code)) {
        failures.push(format!(
            "error code `{code}` is not documented in {}",
            DOCUMENTS.join(", ")
        ));
    }
    failures
}
