use crate::{
    SessionBackendKind, SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

async fn boot(harness: PluginHarness) -> Result<SessionStoreLocality, String> {
    let mut running = harness.boot().await.map_err(|error| error.to_string())?;
    let locality = running
        .require_state::<SessionStoreScope>()
        .unwrap()
        .locality();
    running.shutdown().await.unwrap();
    Ok(locality)
}

#[test]
fn backend_defaults_to_auto_overrides_win_and_unknown_values_list_the_choices() {
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.section::<SessionConfig>().unwrap();
    assert_eq!(config.backend, SessionBackendKind::Auto);

    let layered = ConfigLoader::testing()
        .with_default("session.backend", "redis")
        .unwrap()
        .with_override("session.backend", "memory")
        .unwrap()
        .load()
        .unwrap();
    let config = layered.section::<SessionConfig>().unwrap();
    assert_eq!(config.backend, SessionBackendKind::Memory);

    let error = ConfigLoader::testing()
        .with_override("session.backend", "sql")
        .unwrap()
        .load()
        .unwrap()
        .section::<SessionConfig>()
        .err()
        .expect("an unknown backend must fail closed")
        .to_string();
    for choice in ["auto", "memory", "redis"] {
        assert!(error.contains(choice), "{error}");
    }
}

/// 没有注册 `RedisPlugin` 时 `auto` 落在进程内 memory。
#[tokio::test]
async fn auto_without_a_redis_plugin_selects_memory() {
    let harness = PluginHarness::new().plugin(SessionPlugin::new());
    assert_eq!(boot(harness).await, Ok(SessionStoreLocality::ProcessLocal));
}

/// 集群里 `auto` 找不到共享后端时不静默退化成每进程一份，start 失败并给出出路。
#[tokio::test]
async fn auto_falling_back_to_memory_in_an_unacknowledged_cluster_fails_closed() {
    let harness = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(SessionPlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(
        error.contains("redis.url") && error.contains("fabric.allow_process_local = [\"session\"]"),
        "{error}"
    );
}

/// 自带 store 的构造器不读 `session.backend`，显式写了别的值说明配置与代码不一致。
#[tokio::test]
async fn a_backend_value_beside_an_explicit_store_fails_build() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "memory")
        .plugin(SessionPlugin::with_backend(crate::MokaStore::new(16, 16)));
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("session.backend only applies"), "{error}");
}

#[cfg(not(feature = "redis"))]
#[tokio::test]
async fn redis_without_the_feature_names_the_facade_feature() {
    let harness = PluginHarness::new()
        .config_override("session.backend", "redis")
        .plugin(SessionPlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("session-redis"), "{error}");
}

#[cfg(feature = "redis")]
mod redis {
    use super::boot;
    use crate::{SessionPlugin, SessionStoreLocality};
    use kxed_core::testing::PluginHarness;
    use kxed_plugin_redis::{RedisPlugin, RedisPool};

    /// `redis.url` 为空时 `RedisPlugin` 不提供连接池，`auto` 落在 memory。
    #[tokio::test]
    async fn auto_with_an_empty_redis_url_selects_memory() {
        let mut running = PluginHarness::new()
            .plugin(RedisPlugin::new())
            .plugin(SessionPlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(running.state::<RedisPool>().is_none());
        let scope = running.require_state::<crate::SessionStoreScope>().unwrap();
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

    #[tokio::test]
    #[ignore = "requires KXED_TEST_SESSION_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn auto_selects_the_shared_redis_store_when_a_pool_exists() {
        let url = std::env::var("KXED_TEST_SESSION_REDIS_URL")
            .expect("set KXED_TEST_SESSION_REDIS_URL to a dedicated Redis or Valkey");
        let harness = PluginHarness::new()
            .topology(kxed_core::ProcessTopology::cluster())
            .config_override("redis.url", url)
            .plugin(RedisPlugin::new())
            .plugin(SessionPlugin::new());
        assert_eq!(boot(harness).await, Ok(SessionStoreLocality::Shared));
    }
}
