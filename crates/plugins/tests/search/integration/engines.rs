//! 外部引擎配置段的来源优先级、fail-closed、脱敏，以及 plugin 按 `search.engine` 装配引擎。

use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::analytics::{LakeEngine, TextMatchSetting};
use kxed_plugins::search::{
    ConfiguredSearchEngine, IndexSchema, RefreshSetting, Scope, Search, SearchConfig, SearchEngine,
    SearchEngineKind, SearchError, SearchPlugin, SearchRequest,
};
use std::fs;
use std::time::Duration;

/// 端口 1 上没有服务：引擎构造不建连，调用时返回 `Unavailable`。
const CLOSED: &str = "http://kxed:hunter2@127.0.0.1:1";

fn harness() -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new())
}

fn load(overrides: &[(&str, serde_json::Value)]) -> Result<(), String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    let repository = loader.load().map_err(|error| error.to_string())?;
    repository
        .config::<SearchConfig>()
        .map(drop)
        .map_err(|error| error.to_string())
}

#[test]
fn engine_sections_follow_source_precedence() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    let file = "engine = \"clickhouse\"\n[clickhouse]\nurl = \"http://file:8123\"\ntimeout = \"1s\"\n\
                [elasticsearch]\nrefresh = \"wait_for\"\ntimeout = \"1s\"\n[lake]\ntext_match = \"substring\"\n";
    fs::write(root.path().join("config/search.toml"), file).unwrap();
    let dotenv = "KXED__SEARCH__CLICKHOUSE__TIMEOUT=2s\nKXED__SEARCH__ELASTICSEARCH__TIMEOUT=2s\n";
    fs::write(root.path().join(".env"), dotenv).unwrap();
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .with_override("search.clickhouse.timeout", "3s")
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<SearchConfig>().unwrap();
    assert_eq!(config.engine, SearchEngineKind::ClickHouse);
    assert_eq!(config.clickhouse.timeout, Duration::from_secs(3));
    assert_eq!(config.elasticsearch.timeout, Duration::from_secs(2));
    assert_eq!(config.elasticsearch.refresh, RefreshSetting::WaitFor);
    assert_eq!(config.opensearch.refresh, RefreshSetting::None);
    assert_eq!(config.lake.text_match, TextMatchSetting::Substring);
}

#[test]
fn engine_sections_fail_closed_without_echoing_secrets() {
    let cases: Vec<Vec<(&str, serde_json::Value)>> = vec![
        vec![("search.engine", "elasticsearch".into())],
        vec![("search.engine", "opensearch".into())],
        vec![("search.engine", "clickhouse".into())],
        vec![(
            "search.elasticsearch.url",
            "ftp://kxed:hunter2@127.0.0.1".into(),
        )],
        vec![("search.opensearch.analyzer", "ik smart".into())],
        vec![("search.elasticsearch.refresh", "sometimes".into())],
        vec![(
            "search.clickhouse.url",
            "tcp://kxed:hunter2@127.0.0.1:9000".into(),
        )],
        vec![("search.clickhouse.table_prefix", "a-b".into())],
        vec![(
            "search.lake.url",
            "mysql://kxed:hunter2@127.0.0.1/db".into(),
        )],
        vec![("search.lake.query_timeout", "300001ms".into())],
        vec![("search.lake.query_timeout_ms", 30_000.into())],
        vec![("search.clickhouse.timeout_ms", 10_000.into())],
        vec![("search.elasticsearch.timeout_ms", 10_000.into())],
        vec![("search.meilisearch.task_timeout_ms", 10_000.into())],
        vec![("search.lake.text_match", "fuzzy".into())],
        vec![("search.engine", "meilisearch".into())],
        vec![("search.engine", "typesense".into())],
        vec![(
            "search.meilisearch.url",
            "tcp://kxed:hunter2@127.0.0.1:7700".into(),
        )],
        vec![("search.typesense.timeout", "0s".into())],
        vec![("search.typesense.timeout_ms", 10_000.into())],
    ];
    for overrides in cases {
        let message = load(&overrides).expect_err(overrides[0].0);
        assert!(message.contains("search"), "{message}");
        assert!(!message.contains("hunter2"), "{message}");
    }
    load(&[]).unwrap();
}

/// 只配 password 不配 user 时引擎不发认证头，配置在启动时就失败，不等调用时表现成引擎不可达。
#[test]
fn a_password_without_a_user_fails_closed() {
    for section in ["clickhouse", "elasticsearch", "opensearch"] {
        let url = format!("search.{section}.url");
        let user = format!("search.{section}.user");
        let password = format!("search.{section}.password");
        let (url, user, password) = (url.as_str(), user.as_str(), password.as_str());
        let message = load(&[
            (url, "http://127.0.0.1:1".into()),
            (password, "hunter2".into()),
        ])
        .expect_err(section);
        assert!(
            message.contains(&format!("{section}.password requires")),
            "{message}"
        );
        assert!(!message.contains("hunter2"), "{message}");
        load(&[(url, CLOSED.into()), (password, "hunter2".into())]).unwrap();
        load(&[
            (url, "http://127.0.0.1:1".into()),
            (user, "kxed".into()),
            (password, "hunter2".into()),
        ])
        .unwrap();
    }
    load(&[
        ("search.elasticsearch.url", "http://127.0.0.1:1".into()),
        ("search.elasticsearch.api_key", "a2V5".into()),
        ("search.elasticsearch.password", "hunter2".into()),
    ])
    .unwrap();
}

#[tokio::test]
async fn plugin_builds_the_selected_engine_without_connecting() {
    for (engine, url) in [
        ("elasticsearch", "search.elasticsearch.url"),
        ("opensearch", "search.opensearch.url"),
        ("clickhouse", "search.clickhouse.url"),
        ("meilisearch", "search.meilisearch.url"),
        ("typesense", "search.typesense.url"),
    ] {
        let mut running = harness()
            .config_override("search.engine", engine)
            .config_override(url, CLOSED)
            .config_override(&format!("search.{engine}.timeout"), "500ms")
            .boot()
            .await
            .unwrap();
        assert!(running.readiness().is_ready(), "{engine}");
        let search = running.require_state::<Search>().unwrap();
        let expected = match search.engine() {
            ConfiguredSearchEngine::Elasticsearch(_) => "elasticsearch",
            ConfiguredSearchEngine::OpenSearch(_) => "opensearch",
            ConfiguredSearchEngine::ClickHouse(_) => "clickhouse",
            ConfiguredSearchEngine::Meilisearch(_) => "meilisearch",
            ConfiguredSearchEngine::Typesense(_) => "typesense",
            _ => "other",
        };
        assert_eq!(expected, engine);
        let schema = IndexSchema::new("orders", "orders", "id").searchable(["title"]);
        let error = search
            .engine()
            .search(&schema, &SearchRequest::new(Scope::global()).text("x"))
            .await
            .unwrap_err();
        assert_eq!(error, SearchError::Unavailable, "{engine}");
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn lake_is_published_beside_the_main_engine() {
    let mut running = harness()
        .config_override(
            "search.lake.url",
            "lake://kxed:hunter2@127.0.0.1:1/sales?sslmode=disable",
        )
        .config_override("search.lake.query_timeout", "1s")
        .boot()
        .await
        .unwrap();
    let main = running.require_state::<Search>().unwrap();
    assert!(matches!(main.engine(), ConfiguredSearchEngine::Database(_)));
    let lake = running.require_state::<Search<LakeEngine>>().unwrap();
    assert!(lake.capabilities().raw_sql);
    running.shutdown().await.unwrap();

    let mut without = harness().boot().await.unwrap();
    assert!(without.require_state::<Search<LakeEngine>>().is_err());
    without.shutdown().await.unwrap();
}
