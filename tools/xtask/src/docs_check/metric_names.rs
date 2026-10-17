//! 生产代码产生的 `kxed_*` 指标名按 Prometheus 约定书写：在途数是 `_in_flight`，结局计数器用单数的动词原形或名词
//! （`_reject_total`、`_evict_total`），`_in_flight` 与 `_limit` 之前的主语用单数，同一个事件只有一种后缀。

use super::metrics::PREFIX;
use super::{sources, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

/// `_total` 前最后一个词的（旧写法, 现行写法）；表外以 `ed` 结尾的词同样是过去分词。
const OUTCOMES: &[(&str, &str)] = &[
    ("rejected", "reject"),
    ("dropped", "drop"),
    ("errors", "error"),
    ("failures", "failure"),
    ("failed", "failure"),
    ("timeouts", "timeout"),
    ("panicked", "panic"),
    ("cancelled", "cancel"),
    ("evicted", "evict"),
    ("eviction", "evict"),
    ("retried", "retry"),
    ("abandoned", "abandon"),
    ("started", "start"),
    ("ignored", "ignore"),
    ("skipped", "skip"),
    ("accepted", "accept"),
    ("closed", "close"),
    ("reaped", "reap"),
    ("lagged", "lag"),
    ("expired", "expire"),
    ("forwarded", "forward"),
    ("superseded", "supersede"),
    ("retired", "retire"),
    ("forced", "force"),
    ("received", "receive"),
    ("sent", "send"),
    ("exhausted", "exhaustion"),
    ("saturated", "saturation"),
    ("suppressed", "suppression"),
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
        if let Some(problem) = outcome(metric) {
            problems.push(problem);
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
        if let Some(problem) = paired(metric, produced) {
            problems.push(problem);
        }
        failures.extend(
            problems
                .into_iter()
                .map(|problem| format!("metric `{metric}` {problem} (docs/NAMING.md section 7)")),
        );
    }
    failures
}

/// 有 `<主语>_limit` 时，同一主语的 gauge 也写单数主语：`kxed_connection_limit` 配 `kxed_connection_in_flight`；
/// `_total` 计数器按对象计数时本来就用复数（`_requests_total`），不在此列。
fn paired(metric: &str, produced: &BTreeSet<String>) -> Option<String> {
    if metric.ends_with("_total") {
        return None;
    }
    produced.iter().find_map(|limit| {
        let subject = limit.strip_suffix("_limit")?;
        let plural = format!("{subject}s");
        let counts = metric == plural || metric.starts_with(&format!("{plural}_"));
        counts.then(|| format!("puts the plural subject of `{limit}` first; write `{subject}_in_flight` or another `{subject}_*` name"))
    })
}

fn outcome(metric: &str) -> Option<String> {
    let word = metric.strip_suffix("_total")?.rsplit('_').next()?;
    if let Some((_, current)) = OUTCOMES.iter().find(|(old, _)| *old == word) {
        return Some(format!(
            "ends with `_{word}_total`; write `_{current}_total`"
        ));
    }
    word.ends_with("ed").then(|| {
        format!(
            "ends with the past participle `{word}`; write the base verb or a noun before `_total`"
        )
    })
}
