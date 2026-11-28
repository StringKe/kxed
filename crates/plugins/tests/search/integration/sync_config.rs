//! 外部引擎的写入期限必须短于 relay 一轮可以提交的时长（四分之三租约），否则配置加载失败。

use kxed_core::{ConfigError, ConfigLoader};
use kxed_plugins::search::SearchConfig;
use serde_json::Value;
use std::sync::Arc;
#[cfg(feature = "search-meilisearch")]
use std::time::Duration;

fn load(overrides: &[(&str, Value)]) -> Result<Arc<SearchConfig>, ConfigError> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone())?;
    }
    loader.load()?.config::<SearchConfig>()
}

#[cfg(feature = "search-elasticsearch")]
#[test]
fn an_engine_timeout_at_or_above_the_round_budget_fails_closed() {
    let base = [
        ("search.engine", Value::from("elasticsearch")),
        (
            "search.elasticsearch.url",
            Value::from("http://127.0.0.1:9200"),
        ),
        ("search.sync.enabled", Value::from(true)),
        ("search.sync.lease_duration", Value::from("10s")),
    ];
    let with = |timeout: &str| {
        let mut overrides = base.to_vec();
        overrides.push(("search.elasticsearch.timeout", Value::from(timeout)));
        load(&overrides)
    };
    let error = with("7500ms")
        .map(|_| ())
        .expect_err("7500ms is not below 7500ms");
    assert!(error.to_string().contains("sync.lease_duration"), "{error}");
    assert!(with("7499ms").is_ok());

    let disabled = [
        ("search.engine", Value::from("elasticsearch")),
        (
            "search.elasticsearch.url",
            Value::from("http://127.0.0.1:9200"),
        ),
        ("search.sync.lease_duration", Value::from("1s")),
    ];
    assert!(load(&disabled).is_ok(), "sync disabled needs no budget");
}

#[cfg(feature = "search-meilisearch")]
#[test]
fn meilisearch_counts_the_request_and_the_task_wait() {
    let base = [
        ("search.engine", Value::from("meilisearch")),
        (
            "search.meilisearch.url",
            Value::from("http://127.0.0.1:7700"),
        ),
        ("search.sync.enabled", Value::from(true)),
    ];
    let defaults = load(&base).unwrap();
    assert_eq!(defaults.meilisearch.task_timeout, Duration::from_secs(10));

    let mut slow = base.to_vec();
    slow.push(("search.meilisearch.task_timeout", Value::from("15s")));
    let error = load(&slow)
        .map(|_| ())
        .expect_err("10s + 15s exceeds 22.5s");
    assert!(error.to_string().contains("sync.lease_duration"), "{error}");

    slow.push(("search.sync.lease_duration", Value::from("40s")));
    assert_eq!(
        load(&slow).unwrap().meilisearch.task_timeout,
        Duration::from_secs(15)
    );

    let mut invalid = base.to_vec();
    invalid.push(("search.meilisearch.task_timeout", Value::from("0s")));
    assert!(load(&invalid).is_err());
}
