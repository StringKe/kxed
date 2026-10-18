//! capability 经 `kxed_core::trace::instrument(parent, name)` 交给 facade 的每个名字，在 `telemetry/span.rs` 里各有一行
//! `"<name>" => tracing::info_span!("<name>")`：tracing 的 span 名必须是字面量，漏写这一行时那个名字不建 span。

use super::vars::{span_name, SPAN_LINES};
use super::{is_comment, is_production, is_test_path};
use std::collections::BTreeMap;

pub(super) const FACADE_SPANS: &str = "crates/kxed/src/telemetry/span.rs";
const INSTRUMENT: &str = "trace::instrument(";
const ARM: &str = "=> tracing::info_span!(";

/// 读出生产代码里调用 `trace::instrument(` 的文件与 facade 的 span 表，再交给 [`failures`]。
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
            let following = lines.iter().skip(index + 1).take(SPAN_LINES).copied();
            let arguments: String = std::iter::once(rest).chain(following).collect();
            if let Some(span) = span_name(&arguments) {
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

/// `"event.handle" => tracing::info_span!("event.handle"),` 的键与 span 字面量。
fn arm(line: &str) -> Option<(&str, &str)> {
    let (before, after) = line.split_once(ARM)?;
    let key = before.trim().strip_prefix('"')?.strip_suffix('"')?;
    let literal = after.strip_prefix('"')?.split_once('"')?.0;
    Some((key, literal))
}
