use crate::session::{
    SessionBackendKind, SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope,
};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

pub(super) async fn boot(harness: PluginHarness) -> Result<SessionStoreLocality, String> {
    let mut running = harness.boot().await.map_err(|error| error.to_string())?;
    let locality = running
        .require_state::<SessionStoreScope>()
        .unwrap()
        .locality();
    running.shutdown().await.unwrap();
    Ok(locality)
}

fn probe(backend: &str) -> ProcessLocalProbe {
    let config = ConfigLoader::testing()
        .with_override("session.backend", backend)
        .unwrap()
        .load()
        .unwrap();
    ProcessLocalProbe::new(config, Vec::new())
}

#[test]
fn backend_defaults_to_memory_overrides_win_and_unknown_values_list_the_choices() {
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.config::<SessionConfig>().unwrap();
    assert_eq!(config.backend, SessionBackendKind::Memory);

    let layered = ConfigLoader::testing()
        .with_default("session.backend", "memory")
        .unwrap()
        .with_override("session.backend", "redis")
        .unwrap()
        .load()
        .unwrap();
    let config = layered.config::<SessionConfig>().unwrap();
    assert_eq!(config.backend, SessionBackendKind::Redis);

    for (alias, expected) in [
        ("valkey", SessionBackendKind::Redis),
        ("sql", SessionBackendKind::Database),
    ] {
        let aliased = ConfigLoader::testing()
            .with_override("session.backend", alias)
            .unwrap()
            .load()
            .unwrap()
            .config::<SessionConfig>()
            .unwrap();
        assert_eq!(aliased.backend, expected, "alias={alias}");
    }

    for unknown in ["sqlite", "auto"] {
        let error = ConfigLoader::testing()
            .with_override("session.backend", unknown)
            .unwrap()
            .load()
            .unwrap()
            .config::<SessionConfig>()
            .err()
            .expect("an unknown backend must fail closed")
            .to_string();
        for choice in ["memory", "redis", "database"] {
            assert!(error.contains(choice), "{error}");
        }
    }
}

#[tokio::test]
async fn the_default_backend_is_process_local_memory() {
    let harness = PluginHarness::new().plugin(SessionPlugin::new());
    assert_eq!(boot(harness).await, Ok(SessionStoreLocality::ProcessLocal));
}

/// 集群里缺省的进程内 session 不静默变成每进程一份，启动按配置错误失败并给出出路。
#[tokio::test]
async fn the_default_memory_backend_fails_closed_in_an_unacknowledged_cluster() {
    let harness = || {
        PluginHarness::new()
            .topology(ProcessTopology::cluster())
            .plugin(SessionPlugin::new())
    };
    let category = harness().boot().await.err().expect("must fail closed");
    assert!(category.is_configuration(), "{category}");
    let error = boot(harness()).await.expect_err("must fail closed");
    assert!(
        error.contains("session.backend = \"redis\"")
            && error.contains("session.backend = \"database\"")
            && error.contains("fabric.allow_process_local = [\"session\"]"),
        "{error}"
    );
}

/// 自带 store 的构造器不读 `session.backend`，没写时可用，写了任何值（含 `memory`）都说明配置与代码不一致。
#[tokio::test]
async fn a_backend_value_beside_an_explicit_store_fails_build() {
    let store = || SessionPlugin::backend(crate::session::MemorySessionStore::new(16, 16));
    let default = PluginHarness::new().plugin(store());
    assert_eq!(boot(default).await, Ok(SessionStoreLocality::CallerDefined));
    for backend in ["memory", "redis", "database"] {
        let checked = store()
            .check_config(&probe(backend))
            .expect_err("the check must fail")
            .to_string();
        let harness = PluginHarness::new()
            .config_override("session.backend", backend)
            .plugin(store());
        let error = boot(harness).await.expect_err("must fail closed");
        assert!(error.contains("session.backend only applies"), "{error}");
        assert!(error.contains(&checked), "{error}\n{checked}");
    }
}

/// 显式选的后端缺依赖时，`config check` 预检与启动给出同一条错误。
#[tokio::test]
async fn an_explicit_backend_without_its_dependency_fails_the_same_in_check_and_start() {
    for backend in ["redis", "database"] {
        let checked = SessionPlugin::new()
            .check_config(&probe(backend))
            .expect_err("the check must fail")
            .to_string();
        let harness = PluginHarness::new()
            .config_override("session.backend", backend)
            .plugin(SessionPlugin::new());
        let error = boot(harness).await.expect_err("must fail closed");
        assert!(
            error.contains(&format!("session.backend = \"{backend}\" requires")),
            "{error}"
        );
        assert!(error.contains(&checked), "{error}\n{checked}");
    }
}

#[cfg(not(feature = "session-redis"))]
#[tokio::test]
async fn redis_without_the_feature_names_the_facade_feature() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("session-redis"), "{error}");
}

#[cfg(not(any(feature = "session-sql", all(feature = "session", feature = "seaorm"))))]
#[tokio::test]
async fn database_without_sql_storage_names_the_facade_features() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "database")
        .plugin(SessionPlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("`seaorm-*`"), "{error}");
    assert!(error.contains("`session-sql`"), "{error}");
    assert!(error.contains("SeaOrmPlugin"), "{error}");
}

#[cfg(feature = "session-redis")]
mod redis {
    use super::boot;
    use crate::redis::{RedisPlugin, RedisPool};
    use crate::session::{SessionPlugin, SessionStoreLocality};
    use kxed_core::testing::PluginHarness;

    /// 注册了 `RedisPlugin` 也不改变缺省后端；`redis.url` 为空时它不提供连接池。
    #[tokio::test]
    async fn the_default_stays_in_memory_beside_a_redis_plugin() {
        let mut running = PluginHarness::new()
            .plugin(RedisPlugin::new())
            .plugin(SessionPlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(running.state::<RedisPool>().is_none());
        let scope = running
            .require_state::<crate::session::SessionStoreScope>()
            .unwrap();
        assert_eq!(scope.locality(), SessionStoreLocality::ProcessLocal);
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn redis_without_a_pool_names_the_missing_url() {
        for harness in [
            PluginHarness::new().plugin(RedisPlugin::new()),
            PluginHarness::new(),
        ] {
            let harness = harness
                .config_override("session.backend", "redis")
                .plugin(SessionPlugin::new());
            let error = boot(harness).await.expect_err("must fail closed");
            assert!(
                error.contains("session.backend = \"redis\" requires redis.url"),
                "{error}"
            );
        }
    }

    /// 有连接池时只有显式 `redis` 选中共享 store，缺省仍在进程内。
    #[tokio::test]
    #[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn only_an_explicit_redis_backend_selects_the_shared_store() {
        let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
            .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
        let pooled = |backend: &str| {
            PluginHarness::new()
                .config_override("redis.url", url.clone())
                .config_override("session.backend", backend)
                .plugin(RedisPlugin::new())
                .plugin(SessionPlugin::new())
        };
        assert_eq!(
            boot(pooled("memory")).await,
            Ok(SessionStoreLocality::ProcessLocal)
        );
        let clustered = pooled("redis").topology(kxed_core::ProcessTopology::cluster());
        assert_eq!(boot(clustered).await, Ok(SessionStoreLocality::Shared));
    }
}
