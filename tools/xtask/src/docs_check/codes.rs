//! `CallFailure::code()`、`AppErr::with_code` 与 Livecell 错误码会出现在 HTTP 响应体里，调用方按它分支；
//! 每个 code 都要在 [`DOCUMENTS`] 之一写明，文档里 `task_`、`resident_` 开头的词也不能是代码里已不存在的 code。
//! 来源按内容自动发现，新增的错误类型不需要登记就会被检查。

use super::markdown::outline;
use super::sources::identifier;
use std::collections::BTreeSet;

pub const DOCUMENTS: &[&str] = &[
    "docs/SPEC.md",
    "docs/RESIDENT.md",
    "docs/LIVECELL.md",
    "plugins/session/README.md",
];
pub const PREFIXES: &[&str] = &["task_", "resident_"];
const PRODUCERS: &[&str] = &[
    "fn code(&self) -> &'static str",
    "fn code(self) -> &'static str",
    "with_code(\"",
];

/// 内联测试模块之前、去掉注释行的生产代码；`#[cfg(test)] mod tests;` 这类外置声明不截断。
fn production(source: &str) -> String {
    let mut kept = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        let inline_tests = lines
            .peek()
            .is_some_and(|next| next.trim().starts_with("mod ") && next.trim().ends_with('{'));
        if trimmed == "#[cfg(test)]" && inline_tests {
            break;
        }
        if !trimmed.starts_with("//") {
            kept.push(line);
        }
    }
    kept.join("\n")
}

/// 生产代码里实现了返回 `&'static str` 的 `code()`，或用字面量调用 `with_code`。
pub fn is_source(source: &str) -> bool {
    let production = production(source);
    PRODUCERS.iter().any(|marker| production.contains(marker))
}

/// 生产代码里 `=> "code"`、`: &str = "code"` 与 `with_code("code")` 的字面量。
pub fn codes(source: &str) -> BTreeSet<String> {
    let production = production(source);
    let mut codes = BTreeSet::new();
    for marker in ["=> \"", ": &str = \"", "with_code(\""] {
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
