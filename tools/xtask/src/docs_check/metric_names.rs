//! 生产代码产生的 `kxed_*` 指标名按 Prometheus 约定书写：在途数是 `_in_flight`，结局计数器用单数的动词原形或名词
//! （`_reject_total`、`_drop_total`），`_in_flight` 与 `_limit` 之前的主语用单数，同一个事件只有一种后缀。

use super::metrics::PREFIX;
use super::{sources, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

/// （结局后缀, 现行写法）。
const OUTCOMES: &[(&str, &str)] = &[
    ("_rejected_total", "_reject_total"),
    ("_dropped_total", "_drop_total"),
    ("_errors_total", "_error_total"),
    ("_failures_total", "_failure_total"),
    ("_failed_total", "_failure_total"),
    ("_timeouts_total", "_timeout_total"),
];
const SINGULAR_BEFORE: &[&str] = &["_in_flight", "_limit"];
/// 单位词本身以 s 结尾，不是复数主语。
const UNITS: &[&str] = &["bytes", "seconds"];

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    Ok(check(&sources::words(root, tracked, &[PREFIX])?))
}

pub fn check(produced: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    for metric in produced {
        let mut problems = Vec::new();
        if metric.contains("inflight") {
            problems.push("writes `inflight`; write `in_flight`".to_owned());
        }
        if let Some((ending, current)) =
            OUTCOMES.iter().find(|(ending, _)| metric.ends_with(ending))
        {
            problems.push(format!("ends with `{ending}`; write `{current}`"));
        }
        for ending in SINGULAR_BEFORE {
            let Some(subject) = metric.strip_suffix(ending) else {
                continue;
            };
            let word = subject.rsplit('_').next().unwrap_or_default();
            if word.ends_with('s') && !UNITS.contains(&word) {
                problems.push(format!(
                    "puts the plural `{word}` before `{ending}`; the subject is singular"
                ));
            }
        }
        failures.extend(
            problems
                .into_iter()
                .map(|problem| format!("metric `{metric}` {problem} (docs/NAMING.md section 7)")),
        );
    }
    failures
}
