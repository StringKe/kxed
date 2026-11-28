//! `docs/` 下的合同与指南、crate 与示例目录里的 Markdown，其 Rust 代码块经 rustdoc doctest 编译：文档要被某个 lib.rs 以
//! `include_str!` 挂进 rustdoc，否则 API 改名后示例不会触发任何门禁。不能单独编译的片段标 `ignore`，
//! 紧挨着 fence 的上一行写 `<!-- 不编译：理由 -->`；info string 只留 rustdoc 认识的属性，写错的属性会让块被照常编译。

use super::{join, markdown, read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

const DOCS: &str = "docs";
/// FLY-GUIDE 由 guide-check 逐节重建成工程编译，`docs/guide/` 分篇不在 `docs/` 直下；
/// LIVECELL-COMPONENT 同时挂进 rustdoc，两道都查。
const EXEMPT: &[&str] = &["plugins/livecell/fly/docs/FLY-GUIDE.md"];
const CRATE_ROOTS: &[&str] = &[
    "crates/",
    "capabilities/",
    "plugins/",
    "examples/",
    "benchmark/",
];
const REASON_OPEN: &str = "<!-- 不编译：";
const REASON_CLOSE: &str = "-->";
const ATTRIBUTES: &[&str] = &[
    "ignore",
    "no_run",
    "should_panic",
    "compile_fail",
    "edition2018",
    "edition2021",
    "edition2024",
];

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut sources = Vec::new();
    for path in tracked
        .files()
        .filter(|path| path.ends_with("src/lib.rs") && under_crates(path))
    {
        sources.push((path.to_owned(), read(root, path)?));
    }
    let wired = included(&sources);
    let mut failures = Vec::new();
    for document in documents(tracked) {
        failures.extend(check(&document, &read(root, &document)?, &wired));
    }
    Ok(failures)
}

/// 官网把 `demo=<主题>/<名字>` 当实时示例标记（`examples/site`），rustdoc 忽略它，不算写错的属性。
fn is_demo(token: &str) -> bool {
    token
        .strip_prefix("demo=")
        .is_some_and(|name| !name.is_empty())
}

/// `compile_fail` 块可以带 rustc 错误码（如 `E0061`），rustdoc 据此核对编译失败的原因。
fn is_error_code(attribute: &str) -> bool {
    attribute.len() == 5
        && attribute.starts_with('E')
        && attribute[1..].bytes().all(|byte| byte.is_ascii_digit())
}

fn under_crates(path: &str) -> bool {
    CRATE_ROOTS.iter().any(|prefix| path.starts_with(prefix))
}

/// `docs/` 的直接子 Markdown（不含 `EXEMPT`）加上每个 crate 目录及其 `docs/`（与 `Cargo.toml` 同级）的 Markdown。
pub(super) fn documents(tracked: &Tracked) -> Vec<String> {
    let crate_documents = tracked
        .files()
        .filter(|path| under_crates(path) && path.ends_with(".md"))
        .filter_map(|path| {
            let (directory, _) = path.rsplit_once('/')?;
            let package = directory.strip_suffix("/docs").unwrap_or(directory);
            tracked
                .is_file(&format!("{package}/Cargo.toml"))
                .then(|| path.to_owned())
        });
    tracked
        .files_in(DOCS)
        .into_iter()
        .filter(|name| name.ends_with(".md"))
        .map(|name| format!("{DOCS}/{name}"))
        .chain(crate_documents)
        .filter(|document| !EXEMPT.contains(&document.as_str()))
        .collect()
}

/// lib.rs 里 `#[doc = include_str!("..")]` 或 `#![doc = include_str!("..")]` 引入的 Markdown，换算成仓库相对路径。
pub(super) fn included(sources: &[(String, String)]) -> BTreeSet<String> {
    let mut wired = BTreeSet::new();
    for (path, source) in sources {
        let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
        for line in source.lines().map(str::trim_start) {
            if line.starts_with("//") || !line.contains("doc") {
                continue;
            }
            let Some(literal) = line
                .split("include_str!(\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
            else {
                continue;
            };
            wired.extend(join(directory, literal));
        }
    }
    wired
}

pub(super) fn check(document: &str, source: &str, wired: &BTreeSet<String>) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut failures = Vec::new();
    let mut compiled = None;
    for fence in markdown::outline(source).fences {
        let opening = lines
            .get(fence.line - 1)
            .map_or("", |line| line.trim_start());
        if !opening.starts_with("```") && !opening.starts_with("~~~") {
            continue;
        }
        let mut tokens = fence
            .info
            .split([',', ' ', '\t'])
            .map(str::trim)
            .filter(|token| !token.is_empty());
        let first = tokens.next().unwrap_or_default();
        let attributes: Vec<&str> = match first {
            "" => {
                failures.push(format!("{document}:{}: code block without a language is compiled as Rust by rustdoc; give it a language", fence.line));
                continue;
            }
            "rust" => tokens.filter(|token| !is_demo(token)).collect(),
            attribute if ATTRIBUTES.contains(&attribute) => std::iter::once(attribute)
                .chain(tokens.filter(|token| !is_demo(token)))
                .collect(),
            _ => continue,
        };
        if let Some(unknown) = attributes
            .iter()
            .find(|attribute| !ATTRIBUTES.contains(attribute) && !is_error_code(attribute))
        {
            failures.push(format!("{document}:{}: unknown rustdoc attribute `{unknown}`; put explanations in a `{REASON_OPEN}理由 {REASON_CLOSE}` line above the fence", fence.line));
        }
        if !attributes.contains(&"ignore") {
            compiled.get_or_insert(fence.line);
            continue;
        }
        let previous = fence
            .line
            .checked_sub(2)
            .and_then(|index| lines.get(index))
            .map_or("", |line| line.trim());
        if !has_reason(previous) {
            failures.push(format!("{document}:{}: an ignored Rust block needs `{REASON_OPEN}理由 {REASON_CLOSE}` on the line right above its fence", fence.line));
        }
    }
    if let Some(line) = compiled.filter(|_| !wired.contains(document)) {
        failures.push(format!("{document}:{line}: Rust blocks are compiled only when a lib.rs includes this file with `#[cfg(doctest)] #[doc = include_str!(..)]`; include it or mark every block `ignore` with a reason"));
    }
    failures
}

fn has_reason(line: &str) -> bool {
    line.strip_prefix(REASON_OPEN)
        .and_then(|rest| rest.strip_suffix(REASON_CLOSE))
        .is_some_and(|reason| !reason.trim().is_empty())
}
