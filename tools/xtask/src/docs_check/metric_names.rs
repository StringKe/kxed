//! 生产代码产生的 `kxed_*` 指标名按 Prometheus 约定书写：在途数是 `_in_flight`，对象数以名词复数结尾，上限是 `_limit`，结局计数器用单数的
//! 动词原形或名词（`_reject_total`、`_miss_total`），不写 `ed` 或 `ing` 分词，状态形容词（`_unavailable_total`）原样写、不改名词形，
//! `_in_flight` 与 `_limit` 之前的主语用单数，同一个事件只有一种后缀。

use super::metrics::PREFIX;
use super::{sources, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

/// `_total` 前最后一个词的（旧写法, 现行写法）；表外以 `ed` 或 `ing` 结尾的词同样是分词。
const OUTCOMES: &[(&str, &str)] = &[
    ("missing", "miss"),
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
    ("unavailability", "unavailable"),
    ("busyness", "busy"),
    ("fullness", "full"),
];
const SINGULAR_BEFORE: &[&str] = &["_in_flight", "_limit"];
/// 单位词本身以 s 结尾，不是复数主语。
const UNITS: &[&str] = &["bytes", "seconds"];
/// 读作 1/0 状态的词，不给对象计数的 gauge 收尾；以 `ed`、`ing` 结尾的词与 `required` 同样按状态词判定。
const STATE_WORDS: &[&str] = &["active", "open", "required"];
/// 以分词或形容词收尾、取值只有 1 与 0 的 gauge；名字只给出集合，判不出类型，新增开关要登记在这里。
const SWITCHES: &[&str] = &[
    "kxed_cache_degraded",
    "kxed_fabric_placement_quorum_undersized",
    "kxed_fabric_psk_accept_configured",
    "kxed_livecell_upload_store_degraded",
    "kxed_placement_degraded",
    "kxed_placement_primed",
    "kxed_placement_takeover_settled",
    "kxed_security_rate_limit_process_local_clustered",
    "kxed_session_store_degraded",
    "kxed_task_storage_degraded",
];
/// 同样以 `kxed_` 开头的表名与索引名，不是指标。
const SCHEMA_NAMES: &[&str] = &[
    "kxed_cron_declared",
    "kxed_notifications_created",
    "kxed_notify_dead_letter_failed",
];
/// `_max_` 之后的单位词表示观测到的最大值，不是上限。
const MAX_UNITS: &[&str] = &["seconds", "bytes"];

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
        if let Some(problem) = state_word(metric) {
            problems.push(problem);
        }
        if let Some(problem) = max_limit(metric) {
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

/// 形容词结尾的 gauge 读作 1/0 开关；当前对象数以名词复数结尾（`kxed_resident_instances`）。
fn state_word(metric: &str) -> Option<String> {
    if metric.ends_with("_total") || SWITCHES.contains(&metric) || SCHEMA_NAMES.contains(&metric) {
        return None;
    }
    let word = metric.rsplit('_').next()?;
    let state = STATE_WORDS.contains(&word) || word.ends_with("ed") || word.ends_with("ing");
    state.then(|| {
        format!("ends with the state word `{word}`; a count of objects ends with a plural noun, and an adjective or participle ending is only for a 1/0 gauge listed in SWITCHES of docs_check/metric_names.rs")
    })
}

/// 上限写 `<主语>_limit`（`kxed_connection_limit`），`_max_seconds` 这类观测最大值除外。
fn max_limit(metric: &str) -> Option<String> {
    if metric.ends_with("_total") {
        return None;
    }
    let (_, noun) = metric.rsplit_once("_max_")?;
    (!MAX_UNITS.contains(&noun))
        .then(|| format!("writes a limit as `_max_{noun}`; write `_<singular subject>_limit`"))
}

fn outcome(metric: &str) -> Option<String> {
    let word = metric.strip_suffix("_total")?.rsplit('_').next()?;
    if let Some((_, current)) = OUTCOMES.iter().find(|(old, _)| *old == word) {
        return Some(format!(
            "ends with `_{word}_total`; write `_{current}_total`"
        ));
    }
    let form = match word {
        _ if word.ends_with("ed") => "past participle",
        _ if word.ends_with("ing") => "participle",
        _ => return None,
    };
    Some(format!(
        "ends with the {form} `{word}`; write the base verb or a noun before `_total`"
    ))
}
