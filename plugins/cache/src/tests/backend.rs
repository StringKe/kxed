use crate::{CacheBackendKind, CacheConfig, CacheLocality, CachePlugin, CacheScope};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

async fn boot(harness: PluginHarness) -> Result<CacheLocality, String> {
    let mut running = harness.boot().await.map_err(|error| error.to_string())?;
    let locality = running.require_state::<CacheScope>().unwrap().locality();
    running.shutdown().await.unwrap();
    Ok(locality)
}

#[test]
fn backend_defaults_to_auto_overrides_win_and_unknown_values_list_the_choices() {
    let defaults = ConfigLoader::testing().load().unwrap();
    assert_eq!(
        defaults.config::<CacheConfig>().unwrap().backend,
        CacheBackendKind::Auto
    );
    let layered = ConfigLoader::testing()
        .with_default("cache.backend", "redis")
        .unwrap()
        .with_override("cache.backend", "memory")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        layered.config::<CacheConfig>().unwrap().backend,
        CacheBackendKind::Memory
    );
    let error = ConfigLoader::testing()
        .with_override("cache.backend", "moka")
        .unwrap()
        .load()
        .unwrap()
        .config::<CacheConfig>()
        .err()
        .expect("an unknown backend must fail closed")
        .to_string();
    for choice in ["auto", "memory", "redis"] {
        assert!(error.contains(choice), "{error}");
    }
}

#[tokio::test]
async fn auto_without_a_redis_plugin_selects_memory() {
    let harness = PluginHarness::new().plugin(CachePlugin::new());
    assert_eq!(boot(harness).await, Ok(CacheLocality::ProcessLocal));
}

/// 集群里 `auto` 找不到共享后端时不静默退化成每进程一份，启动按配置错误失败并给出出路。
#[tokio::test]
async fn auto_falling_back_to_memory_in_an_unacknowledged_cluster_fails_closed() {
    let harness = || {
        PluginHarness::new()
            .topology(ProcessTopology::cluster())
            .plugin(CachePlugin::new())
    };
    let category = harness().boot().await.err().expect("must fail closed");
    assert!(category.is_configuration(), "{category}");
    let error = boot(harness()).await.expect_err("must fail closed");
    assert!(
        error.contains("redis.url") && error.contains("fabric.allow_process_local = [\"cache\"]"),
        "{error}"
    );
}

#[cfg(not(feature = "redis"))]
#[tokio::test]
async fn redis_without_the_feature_names_the_facade_feature() {
    let harness = PluginHarness::new()
        .config_override("cache.backend", "redis")
        .plugin(CachePlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("cache-redis"), "{error}");
}

#[cfg(feature = "redis")]
mod redis {
    use super::boot;
    use crate::{CacheLocality, CachePlugin};
    use kxed_core::testing::PluginHarness;
    use kxed_plugin_redis::{RedisPlugin, RedisPool};

    /// `redis.url` 为空时 `RedisPlugin` 不提供连接池，`auto` 落在 Moka。
    #[tokio::test]
    async fn auto_with_an_empty_redis_url_selects_memory() {
        let mut running = PluginHarness::new()
            .plugin(RedisPlugin::new())
            .plugin(CachePlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(running.state::<RedisPool>().is_none());
        let scope = running.require_state::<crate::CacheScope>().unwrap();
        assert_eq!(scope.locality(), CacheLocality::ProcessLocal);
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn redis_without_a_pool_names_the_missing_url() {
        for harness in [
            PluginHarness::new().plugin(RedisPlugin::new()),
            PluginHarness::new(),
        ] {
            let harness = harness
                .config_override("cache.backend", "redis")
                .plugin(CachePlugin::new());
            let error = harness.boot().await.err().expect("must fail closed");
            // 预检经 `process_local_surfaces` 报同一条，启动时同为配置错误。
            assert!(error.is_configuration(), "{error}");
            let error = error.to_string();
            assert!(
                error.contains("cache.backend = \"redis\" requires redis.url"),
                "{error}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn auto_selects_the_shared_redis_cache_when_a_pool_exists() {
        let url = std::env::var("KXED_TEST_CACHE_REDIS_URL")
            .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey");
        let harness = PluginHarness::new()
            .topology(kxed_core::ProcessTopology::cluster())
            .config_override("redis.url", url)
            .plugin(RedisPlugin::new())
            .plugin(CachePlugin::new());
        assert_eq!(boot(harness).await, Ok(CacheLocality::Shared));
    }
}
