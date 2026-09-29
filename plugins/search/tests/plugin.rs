//! `SearchPlugin` 的依赖、配置 fail-closed、readiness 与 shutdown 合同。

use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_search::{
    AnalyticsQuery, EngineKind, IndexSchema, Metric, Scope, Search, SearchBackend, SearchConfig,
    SearchError, SearchLimits, SearchPlugin,
};

const UNREACHABLE: &str = "postgres://kxed:hunter2@127.0.0.1:1/analytics";

fn harness() -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new())
}

async fn boot_error(harness: PluginHarness) -> String {
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed");
        }
        Err(error) => error.to_string(),
    }
}

#[tokio::test]
async fn search_requires_the_seaorm_plugin() {
    let message = boot_error(PluginHarness::new().plugin(SearchPlugin::new())).await;
    assert!(message.contains("requires missing plugin"), "{message}");
}

#[tokio::test]
async fn defaults_provide_a_database_engine_and_become_ready() {
    let mut running = harness().boot().await.unwrap();
    assert!(running.readiness().is_ready());
    assert!(running.status::<SearchPlugin>().is_some());
    let search = running.require_state::<Search>().unwrap();
    assert!(matches!(search.engine(), SearchBackend::Database(_)));
    assert!(search.caps().raw_sql);
    assert_eq!(search.limits(), SearchLimits::default());
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
}

#[tokio::test]
async fn configured_limits_reach_the_handle() {
    let mut running = harness()
        .config_override("search.default_limit", 5)
        .config_override("search.max_limit", 50)
        .config_override("search.analytics.max_rows", 200)
        .boot()
        .await
        .unwrap();
    let search = running.require_state::<Search>().unwrap();
    let expected = SearchLimits {
        default_limit: 5,
        max_limit: 50,
        max_rows: 200,
    };
    assert_eq!(search.limits(), expected);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn invalid_config_fails_closed_without_echoing_secrets() {
    let cases: [(&str, serde_json::Value); 9] = [
        ("search.max_limit", 0.into()),
        ("search.max_limit", 1_001.into()),
        ("search.default_limit", 2_000.into()),
        ("search.engine", "elastic".into()),
        ("search.unknown", true.into()),
        ("search.postgres_text_search_config", "simple; drop".into()),
        ("search.analytics.max_rows", 100_001.into()),
        ("search.analytics.acquire_timeout_ms", 0.into()),
        (
            "search.analytics.url",
            "redis://kxed:hunter2@127.0.0.1:6379".into(),
        ),
    ];
    for (path, value) in cases {
        let error = ConfigLoader::testing()
            .with_override(path, value)
            .and_then(|loader| loader.load())
            .and_then(|repository| repository.section::<SearchConfig>().map(|_| ()))
            .expect_err(path);
        let message = error.to_string();
        assert!(message.contains("search"), "{path}: {message}");
        assert!(!message.contains("hunter2"), "{path}: {message}");
    }

    let memory_with_url = ConfigLoader::testing()
        .with_override("search.engine", "memory")
        .and_then(|loader| loader.with_override("search.analytics.url", UNREACHABLE))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.section::<SearchConfig>().map(|_| ()));
    assert!(memory_with_url.is_err());

    let message = boot_error(harness().config_override("search.max_limit", 0)).await;
    assert!(message.contains("max_limit"), "{message}");
}

#[tokio::test]
async fn memory_engine_rejects_a_cluster() {
    let mut single = harness()
        .config_override("search.engine", "memory")
        .boot()
        .await
        .unwrap();
    let search = single.require_state::<Search>().unwrap();
    assert!(matches!(search.engine(), SearchBackend::Memory(_)));
    assert!(!search.caps().raw_sql);
    single.shutdown().await.unwrap();

    let message = boot_error(
        harness()
            .config_override("search.engine", "memory")
            .topology(ProcessTopology::cluster()),
    )
    .await;
    assert!(message.contains("search.engine = memory"), "{message}");
}

/// 分析库在启动时不可达不影响 readiness，调用时返回 `Unavailable`，错误里不带连接串。
async fn with_unreachable_analytics() -> RunningPluginHarness {
    harness()
        .config_override("search.analytics.url", UNREACHABLE)
        .config_override("search.analytics.acquire_timeout_ms", 200)
        .boot()
        .await
        .unwrap()
}

#[tokio::test]
async fn unreachable_analytics_keeps_the_process_ready() {
    let mut running = with_unreachable_analytics().await;
    assert!(running.readiness().is_ready());
    let search = running.require_state::<Search>().unwrap();
    let schema = IndexSchema::new("orders", "orders", "id").aggregatable(["tenant_id"]);
    let query = AnalyticsQuery::new(schema, Scope::global()).metric(Metric::Count);
    let error = search.analyze(query).await.unwrap_err();
    assert_eq!(error, SearchError::Unavailable);
    assert!(!error.to_string().contains("hunter2"));
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
}

#[test]
fn engine_kinds_parse_from_lowercase_names() {
    let repository = ConfigLoader::testing()
        .with_override("search.engine", "memory")
        .and_then(|loader| loader.load())
        .unwrap();
    let config = repository.section::<SearchConfig>().unwrap();
    assert_eq!(config.engine, EngineKind::Memory);
    assert_eq!(config.postgres_text_search_config, "simple");
}
