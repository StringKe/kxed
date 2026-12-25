//! `docs/reference/CONFIGURATION.md` 的 residents 表是用户读到的默认值，必须与 `ResidentSettings::default()` 一致；
//! 新增或改名的配置项没有同步进表时也在这里失败。

use kxed_runtime::resident::ResidentSettings;
use std::collections::BTreeMap;
use std::time::Duration;

enum Value {
    Flag(bool),
    Count(u64),
    Span(Duration),
}

fn expected() -> BTreeMap<&'static str, Value> {
    let defaults = ResidentSettings::default();
    let count = |value: usize| Value::Count(value as u64);
    BTreeMap::from([
        ("hosting.enabled", Value::Flag(defaults.hosting_enabled)),
        ("capacity.instances", count(defaults.capacity_instances)),
        ("capacity.mailbox", count(defaults.capacity_mailbox)),
        (
            "capacity.mailbox_bytes",
            count(defaults.capacity_mailbox_bytes),
        ),
        ("capacity.id_bytes", count(defaults.capacity_id_bytes)),
        ("call_timeout", Value::Span(defaults.call_timeout)),
        ("activate_timeout", Value::Span(defaults.activate_timeout)),
        (
            "deactivate_timeout",
            Value::Span(defaults.deactivate_timeout),
        ),
        ("idle_timeout", Value::Span(defaults.idle_timeout)),
        (
            "placement.lease_renew_interval",
            Value::Span(defaults.placement_lease_renew_interval),
        ),
        (
            "placement.lease_duration",
            Value::Span(defaults.placement_lease_duration),
        ),
        (
            "placement.claim_grace",
            Value::Span(defaults.placement_claim_grace),
        ),
        (
            "placement.release_timeout",
            Value::Span(defaults.placement_release_timeout),
        ),
        (
            "placement.max_redirects",
            count(defaults.placement_max_redirects),
        ),
        (
            "placement.claim_concurrency",
            count(defaults.placement_claim_concurrency),
        ),
        (
            "call_retry.max_attempts",
            Value::Count(u64::from(defaults.call_retry.max_attempts)),
        ),
        (
            "call_retry.initial_backoff",
            Value::Span(defaults.call_retry.initial_backoff),
        ),
        (
            "call_retry.max_backoff",
            Value::Span(defaults.call_retry.max_backoff),
        ),
    ])
}

/// 只读第二列是 `KXED__` 环境变量的表格行，推导默认值表里的同名键不算；说明里写了「默认 `x`」时取 x，否则取第一个反引号片段。
fn table() -> BTreeMap<String, (String, String)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/reference/CONFIGURATION.md"
    );
    let document =
        std::fs::read_to_string(path).expect("docs/reference/CONFIGURATION.md is readable");
    let mut rows = BTreeMap::new();
    for line in document.lines() {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let Some(key) = cells
            .get(1)
            .and_then(|cell| cell.strip_prefix("`residents."))
            .and_then(|cell| cell.strip_suffix('`'))
        else {
            continue;
        };
        let Some(env) = cells
            .get(2)
            .map(|cell| cell.trim_matches('`'))
            .filter(|cell| cell.starts_with("KXED__"))
        else {
            continue;
        };
        let env = env.to_string();
        let description = cells.get(3).copied().unwrap_or_default();
        let default = match description.split_once("默认 `") {
            Some((_, rest)) => rest.split('`').next(),
            None => description.split('`').nth(1),
        }
        .unwrap_or_default()
        .to_string();
        assert!(
            rows.insert(key.to_string(), (env, default)).is_none(),
            "residents.{key} is listed twice"
        );
    }
    rows
}

fn duration(text: &str) -> Option<Duration> {
    let split = text.find(|character: char| !character.is_ascii_digit())?;
    let (number, unit) = text.split_at(split);
    let number: u64 = number.parse().ok()?;
    match unit {
        "ms" => Some(Duration::from_millis(number)),
        "s" => Some(Duration::from_secs(number)),
        "m" => Some(Duration::from_secs(number * 60)),
        "h" => Some(Duration::from_secs(number * 3600)),
        _ => None,
    }
}

fn matches(value: &Value, text: &str) -> bool {
    match value {
        Value::Flag(flag) => text.parse::<bool>().ok() == Some(*flag),
        Value::Count(count) => text.parse::<u64>().ok() == Some(*count),
        Value::Span(span) => duration(text) == Some(*span),
    }
}

#[test]
fn the_residents_configuration_table_matches_the_code_defaults() {
    let expected = expected();
    let table = table();
    let documented: Vec<&str> = table.keys().map(String::as_str).collect();
    let known: Vec<&str> = expected.keys().copied().collect();
    assert_eq!(
        documented, known,
        "docs/reference/CONFIGURATION.md lists a different set of residents keys"
    );
    for (key, value) in &expected {
        let (env, default) = &table[*key];
        let wanted_env = format!("KXED__RESIDENTS__{}", key.replace('.', "__").to_uppercase());
        assert_eq!(
            env, &wanted_env,
            "residents.{key} documents the wrong environment variable"
        );
        assert!(
            matches(value, default),
            "residents.{key} documents default `{default}`, which differs from ResidentSettings::default()"
        );
    }
}
