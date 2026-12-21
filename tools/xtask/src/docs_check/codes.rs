//! `CallFailure::code()`、`AppErr::with_code` 与 Livecell 错误码会出现在 HTTP 响应体里，调用方按它分支；
//! 每个 code 都要在 [`DOCUMENTS`] 之一写明（Fly 的 `fly_` 码由 FLY.md 定义），文档里 [`PREFIXES`] 开头的词也不能是
//! 代码里已不存在的 code 或标识符。来源按内容自动发现，新增的错误类型不需要登记就会被检查。

use super::markdown::outline;
use super::sources::{self, identifier};
use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const DOCUMENTS: &[&str] = &[
    "docs/reference/SPEC.md",
    "crates/runtime/docs/TASK.md",
    "crates/runtime/docs/EVENT.md",
    "crates/runtime/docs/PRESENCE.md",
    "crates/runtime/docs/RESIDENT.md",
    "crates/livecell/docs/LIVECELL.md",
    "crates/livecell/docs/FLY.md",
    "docs/reference/ERRORS.md",
    "crates/plugins/docs/CLOUDFRONT.md",
    "crates/plugins/docs/DNS.md",
    "crates/plugins/docs/HTTP-CLIENT.md",
    "crates/plugins/docs/IDENTITY.md",
    "crates/plugins/docs/OTP.md",
    "crates/plugins/docs/OBJECT-STORE.md",
    "crates/plugins/docs/SITE-MOUNT.md",
    "crates/plugins/docs/SEAORM.md",
    "crates/plugins/docs/SESSION.md",
];
pub const PREFIXES: &[&str] = &["task_", "resident_", "fly_"];
const PRODUCERS: &[&str] = &[
    "fn code(&self) -> &'static str",
    "fn code(self) -> &'static str",
    "with_code(\"",
];

/// 内联测试模块之前、去掉注释行的生产代码；`#[cfg(test)] mod tests;` 这类外置声明不截断。
pub fn production(source: &str) -> String {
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

/// 一份 [`DOCUMENTS`] 都没有的仓库（用例里的临时仓库）不检查。
pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let present: Vec<&str> = DOCUMENTS
        .iter()
        .copied()
        .filter(|document| tracked.is_file(document))
        .collect();
    if present.is_empty() {
        return Ok(Vec::new());
    }
    let mut produced = BTreeSet::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        let source = read(root, path)?;
        if is_source(&source) {
            produced.extend(codes(&source));
        }
    }
    let documents = present
        .iter()
        .map(|document| Ok((*document, read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    let words = sources::words(root, tracked, PREFIXES)?;
    Ok(check(&produced, &documents, &words))
}
