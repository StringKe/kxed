//! 键表登记的配置键按 `docs/NAMING.md` 第 5 节的固定词书写：时长用 humantime 文本、键名不带单位，一个时间概念一个词，
//! `in_flight` 拆开写，旧值键以 `previous_` 开头，开关不写否定式，同一层不同时有 `<x>_id` 与子表 `<x>`。

use super::config_keys::{documented, is_reference, normalized};
use super::{read, Tracked};
use crate::code_shape::naming::exceptions::CONFIG_KEYS;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

/// （末段后缀, 现行写法）。
const SUFFIXES: &[(&str, &str)] = &[
    ("_secs", "a humantime value without a unit suffix"),
    ("_ms", "a humantime value without a unit suffix"),
    ("_millis", "a humantime value without a unit suffix"),
    ("_seconds", "a humantime value without a unit suffix"),
    ("_deadline", "`*_timeout`; deadline is an instant"),
    ("_tick", "`*_interval`"),
    ("_rps", "`*_requests_per_second`"),
    (
        "_base64",
        "the key without its encoding; values decode like app.key",
    ),
    (
        "_hex",
        "the key without its encoding; values decode like app.key",
    ),
    ("_idle", "`*_idle_timeout`"),
    (
        "_ttl",
        "bare `ttl` for a stored record's expiry, `*_lifetime` for a credential or `*_idle_timeout` for idleness",
    ),
    ("_min_delay", "`initial_backoff`"),
    ("_max_delay", "`max_backoff`"),
];
/// （整个末段, 现行写法）。
const LAST_SEGMENTS: &[(&str, &str)] = &[
    ("lease", "`lease_duration`"),
    ("lease_ttl", "`lease_duration`"),
    ("connection_timeout", "`connect_timeout`"),
    (
        "health_failure_threshold",
        "`health_check_failure_threshold`",
    ),
];
const NEGATIVE: &[&str] = &["no_", "disable", "skip_"];

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut keys = BTreeSet::new();
    for document in tracked.markdown().filter(|document| is_reference(document)) {
        keys.extend(
            documented(&read(root, document)?)
                .iter()
                .map(|key| normalized(key)),
        );
    }
    Ok(check(&keys))
}

pub fn check(keys: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    for key in keys
        .iter()
        .map(String::as_str)
        .filter(|key| is_config_key(key))
    {
        if CONFIG_KEYS.contains(&key) {
            continue;
        }
        let (parent, last) = key.rsplit_once('.').unwrap_or(("", key));
        let mut problems: Vec<String> = Vec::new();
        if let Some((suffix, current)) = SUFFIXES.iter().find(|(suffix, _)| last.ends_with(suffix))
        {
            problems.push(format!("ends with `{suffix}`; write {current}"));
        }
        if let Some((_, current)) = LAST_SEGMENTS.iter().find(|(segment, _)| *segment == last) {
            problems.push(format!("ends with `{last}`; write {current}"));
        }
        if key.contains("inflight") {
            problems.push("writes `inflight`; write `in_flight`".to_owned());
        }
        if last == "attempts" && parent.contains("retry") {
            problems.push("counts retries as `attempts`; write `max_attempts`".to_owned());
        }
        if last.contains("previous") && !last.starts_with("previous_") {
            problems.push(
                "puts `previous` inside the name; rotated values are `previous_<plural>`"
                    .to_owned(),
            );
        }
        if NEGATIVE.iter().any(|negative| last.starts_with(negative)) {
            problems
                .push("is a negative switch; use `enabled`, `allow_*` or `require_*`".to_owned());
        }
        if let Some(object) = last.strip_suffix("_id") {
            let table = format!(
                "{}{object}.",
                if parent.is_empty() {
                    String::new()
                } else {
                    format!("{parent}.")
                }
            );
            if keys.iter().any(|other| other.starts_with(&table)) {
                problems.push(format!(
                    "sits beside the table `{}`; move it to `{table}id`",
                    table.trim_end_matches('.')
                ));
            }
        }
        failures.extend(
            problems
                .into_iter()
                .map(|problem| format!("config key `{key}` {problem} (docs/NAMING.md section 5)")),
        );
    }
    failures
}

/// 带点号、只含小写字母、数字、下划线与 `<name>`、`*` 占位的才是配置键；同一张表里的指标名与环境变量不算。
fn is_config_key(key: &str) -> bool {
    key.contains('.')
        && key.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._<>*".contains(&byte)
        })
}
