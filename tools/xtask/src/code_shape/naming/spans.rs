//! span 名：生产代码里 `span!` 一类宏与 `trace::instrument(parent, name)` 的名字是点分小写的 `<域>.<动作>`；经
//! `trace::instrument` 交给 facade 的每个名字在 `telemetry/span.rs` 里各有一行 `"<name>" => tracing::info_span!("<name>")`，
//! 因为 tracing 的 span 名必须是字面量，漏写这一行时那个名字不建 span。

use super::{is_comment, is_production, is_test_path};
use std::collections::BTreeMap;

pub(super) const FACADE_SPANS: &str = "crates/kxed/src/telemetry/span.rs";
const INSTRUMENT: &str = "trace::instrument(";
const ARM: &str = "=> tracing::info_span!(";
/// span 宏与经 `kxed_core::trace::instrument(parent, name)` 交给 facade 的远端父 span。
const SPAN_CALLS: &[&str] = &["span!(", INSTRUMENT];
/// 名字前面的 `parent:`、`Level::INFO,` 最多占这么多行。
const SPAN_LINES: usize = 3;

/// `info_span!("task.run")`、`span!(Level::INFO, "http.request")` 与 `trace::instrument(parent, "event.handle")` 的名字；`target:` 后的字面量不是名字。
pub(super) fn name_failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if is_comment(line) {
            continue;
        }
        let Some(rest) = SPAN_CALLS
            .iter()
            .find_map(|call| line.split_once(call).map(|(_, rest)| rest))
        else {
            continue;
        };
        let arguments = arguments(lines, index, rest);
        let Some(span) = span_name(&arguments) else {
            continue;
        };
        if !is_dotted(span) {
            failures.push(format!(
                "{name}:{}: span `{span}` is not a dotted lowercase `<domain>.<action>` name",
                index + 1
            ));
        }
    }
    failures
}

/// 读出生产代码里调用 `trace::instrument(` 的文件与 facade 的 span 表，再交给 [`failures_in`]。
pub(super) fn repository_failures(names: &[String]) -> Vec<String> {
    let root = crate::support::workspace_root();
    let mut sources = Vec::new();
    let mut failures = Vec::new();
    let scanned = names.iter().filter(|name| {
        name.as_str() == FACADE_SPANS
            || (name.ends_with(".rs") && is_production(name) && !is_test_path(name))
    });
    for name in scanned {
        match std::fs::read_to_string(root.join(name)) {
            Ok(source) if name == FACADE_SPANS || source.contains(INSTRUMENT) => {
                sources.push((name.as_str(), source))
            }
            Ok(_) => {}
            Err(error) => failures.push(format!("{name}:1: could not read the file: {error}")),
        }
    }
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(name, source)| (*name, source.as_str()))
        .collect();
    failures.extend(failures_in(&borrowed));
    failures
}

/// `sources` 是（相对路径, 全文）；facade 的 span 表按 [`FACADE_SPANS`] 认出。
pub(super) fn failures_in(sources: &[(&str, &str)]) -> Vec<String> {
    let mut arms = BTreeMap::new();
    let mut calls = BTreeMap::new();
    let mut failures = Vec::new();
    for (name, source) in sources {
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().copied().enumerate() {
            if is_comment(line) {
                continue;
            }
            if *name == FACADE_SPANS {
                let Some((key, literal)) = arm(line) else {
                    continue;
                };
                if key != literal {
                    failures.push(format!("{FACADE_SPANS}:{}: arm `{key}` creates span `{literal}`; the arm and its span literal are the same name", index + 1));
                }
                arms.insert(key, index + 1);
                continue;
            }
            let Some((_, rest)) = line.split_once(INSTRUMENT) else {
                continue;
            };
            if let Some(span) = span_name(&arguments(&lines, index, rest)) {
                calls
                    .entry(span.to_owned())
                    .or_insert_with(|| format!("{name}:{}", index + 1));
            }
        }
    }
    for (span, at) in &calls {
        if !arms.contains_key(span.as_str()) {
            failures.push(format!("{at}: `trace::instrument` names `{span}` but {FACADE_SPANS} has no `\"{span}\" => tracing::info_span!(\"{span}\")` arm, so no span is created"));
        }
    }
    for (key, line) in &arms {
        if !calls.contains_key(*key) {
            failures.push(format!("{FACADE_SPANS}:{line}: arm `{key}` has no `trace::instrument(.., \"{key}\")` caller; remove the arm"));
        }
    }
    failures
}

/// 调用括号之后的文本，接上后面 [`SPAN_LINES`] 行，名字可能换到这几行里。
fn arguments(lines: &[&str], index: usize, rest: &str) -> String {
    let following = lines.iter().skip(index + 1).take(SPAN_LINES).copied();
    std::iter::once(rest).chain(following).collect()
}

fn span_name(arguments: &str) -> Option<&str> {
    let mut rest = arguments;
    loop {
        let (before, after) = rest.split_once('"')?;
        let (literal, tail) = after.split_once('"')?;
        if !before.trim_end().ends_with("target:") {
            return Some(literal);
        }
        rest = tail;
    }
}

fn is_dotted(span: &str) -> bool {
    let mut parts = span.split('.');
    let domain = parts.next().unwrap_or_default();
    let actions: Vec<&str> = parts.collect();
    !domain.is_empty()
        && domain.bytes().all(|byte| byte.is_ascii_lowercase())
        && !actions.is_empty()
        && actions.iter().all(|action| {
            !action.is_empty()
                && action
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        })
}

/// `"event.handle" => tracing::info_span!("event.handle"),` 的键与 span 字面量。
fn arm(line: &str) -> Option<(&str, &str)> {
    let (before, after) = line.split_once(ARM)?;
    let key = before.trim().strip_prefix('"')?.strip_suffix('"')?;
    let literal = after.strip_prefix('"')?.split_once('"')?.0;
    Some((key, literal))
}
