//! `search.sync` 配置 fail-closed，以及 plugin 托管 relay 的启动、送达与关闭。

use crate::sync::support::{item, Item, TABLE};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigError, ConfigLoader};
use kxed_plugin_seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection, TransactionTrait,
};
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_search::sync::{SyncRegistry, SyncRelay};
use kxed_plugin_search::{Scope, Search, SearchConfig, SearchPlugin, SearchRequest, Searchable};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn harness(url: &str, plugin: SearchPlugin) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .config_override("search.sync.poll_interval", "10ms")
        .plugin(SeaOrmPlugin::new())
        .plugin(plugin)
}

fn load_config(overrides: &[(&str, serde_json::Value)]) -> Result<Arc<SearchConfig>, ConfigError> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone())?;
    }
    loader.load()?.config::<SearchConfig>()
}

#[test]
fn invalid_sync_config_fails_closed() {
    let cases: [(&str, serde_json::Value); 16] = [
        ("search.sync.batch_size", 0.into()),
        ("search.sync.batch_size", 5_001.into()),
        ("search.sync.lease_duration", "999ms".into()),
        ("search.sync.lease_duration", "3600001ms".into()),
        ("search.sync.lease_duration", 30_000.into()),
        ("search.sync.poll_interval", "5ms".into()),
        ("search.sync.poll_interval", "60001ms".into()),
        ("search.sync.max_backoff", "1ms".into()),
        ("search.sync.lease_ms", 30_000.into()),
        ("search.sync.poll_interval_ms", 500.into()),
        ("search.sync.max_backoff_ms", 60_000.into()),
        ("search.sync.max_attempts", 0.into()),
        ("search.sync.max_attempts", 1_001.into()),
        ("search.sync.import_page_size", 0.into()),
        ("search.sync.import_page_size", 10_001.into()),
        ("search.sync.unknown", true.into()),
    ];
    for (path, value) in cases {
        let error = load_config(&[(path, value)]).err().expect(path);
        assert!(error.to_string().contains("search"), "{path}: {error}");
    }
    let equal = load_config(&[
        ("search.sync.lease_duration", "2s".into()),
        ("search.sync.poll_interval", "2s".into()),
    ])
    .err()
    .expect("poll interval equal to lease");
    assert!(equal.to_string().contains("poll_interval"), "{equal}");

    let upper = load_config(&[
        ("search.sync.batch_size", 5_000.into()),
        ("search.sync.import_page_size", 10_000.into()),
        ("search.sync.max_attempts", 1_000.into()),
    ])
    .unwrap();
    let settings = upper.sync.settings();
    assert_eq!(
        (
            settings.batch_size,
            settings.import_page_size,
            settings.max_attempts
        ),
        (5_000, 10_000, 1_000)
    );
    let longest_lease = load_config(&[("search.sync.lease_duration", "1h".into())]).unwrap();
    assert_eq!(
        longest_lease.sync.settings().lease,
        Duration::from_millis(3_600_000)
    );
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<SearchConfig>()
        .unwrap();
    assert!(!config.sync.enabled);
    assert_eq!(
        config.sync.settings(),
        kxed_plugin_search::sync::SyncSettings::default()
    );
}

/// 同一份「开了 sync 却没有 registry」的配置，`config check` 预检与启动必须给出同一结论、同一类别。
#[tokio::test]
async fn enabled_sync_requires_a_registry() {
    let config = ConfigLoader::testing()
        .with_override("search.sync.enabled", true)
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let checked = SearchPlugin::new()
        .check_config(&probe)
        .expect_err("the config check rejects sync without a registry")
        .to_string();
    assert!(checked.contains("search.sync"), "{checked}");
    SearchPlugin::new()
        .with_sync(SyncRegistry::new().register::<Item>())
        .check_config(&probe)
        .expect("a registered relay passes the config check");

    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("plugin.db").display()
    );
    match harness(&url, SearchPlugin::new()).boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed without a sync registry");
        }
        Err(error) => {
            assert!(error.to_string().contains("search.sync"), "{error}");
            assert!(error.is_configuration(), "{error}");
        }
    }
}

/// 登记过的实体在启动后就能查询，应用不必为建索引另写 Plugin 调 `prepare`；没开同步时同样建好。
#[tokio::test]
async fn registered_indexes_are_ready_after_boot_without_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("plugin.db").display()
    );
    let plugin = SearchPlugin::new().with_sync(SyncRegistry::new().register::<Item>());
    let harness = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("search.engine", "memory")
        .plugin(SeaOrmPlugin::new())
        .plugin(plugin);
    let mut running = harness.boot().await.unwrap();
    let search = running.require_state::<Search>().unwrap();
    let request = SearchRequest::new(Scope::global()).text("anything");
    assert!(search.keys::<Item>(request).await.unwrap().keys.is_empty());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn plugin_relay_delivers_changes_until_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("plugin.db").display()
    );
    let plugin = SearchPlugin::new().with_sync(SyncRegistry::new().register::<Item>());
    let mut running = harness(&url, plugin).boot().await.unwrap();
    assert!(running.readiness().is_ready());
    let relay = running.require_state::<SyncRelay>().unwrap();
    assert!(!relay.owner().is_empty());
    let db = running.require_state::<DatabaseConnection>().unwrap();
    let table = Table::create()
        .table(TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(128).not_null())
        .col(ColumnDef::new("hidden").boolean().not_null())
        .to_owned();
    db.execute(&table).await.unwrap();

    let search = running.require_state::<Search>().unwrap();
    let transaction = db.begin().await.unwrap();
    let model = item::ActiveModel {
        id: Set(7),
        title: Set("delivered".to_owned()),
        hidden: Set(false),
    }
    .insert(&transaction)
    .await
    .unwrap();
    search
        .record::<Item, _>(&transaction, &model)
        .await
        .unwrap();
    transaction.commit().await.unwrap();

    let started = Instant::now();
    loop {
        let status = search.sync_status(Item::INDEX).await.unwrap();
        if status.pending == 0 {
            break;
        }
        assert!(
            started.elapsed() < crate::support::EVENT_LIMIT,
            "relay did not drain: {status:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let request = SearchRequest::new(Scope::global()).text("delivered");
    assert_eq!(search.keys::<Item>(request).await.unwrap().keys, ["7"]);
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
}
