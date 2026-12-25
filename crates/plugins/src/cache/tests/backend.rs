use crate::cache::{CacheBackendKind, CacheConfig, CacheLocality, CachePlugin, CacheScope};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

async fn boot(harness: PluginHarness) -> Result<CacheLocality, String> {
    let mut running = harness.boot().await.map_err(|error| error.to_string())?;
    let locality = running.require_state::<CacheScope>().unwrap().locality();
    running.shutdown().await.unwrap();
    Ok(locality)
}

#[test]
fn backend_defaults_to_memory_overrides_win_and_unknown_values_list_the_choices() {
    let defaults = ConfigLoader::testing().load().unwrap();
    assert_eq!(
        defaults.config::<CacheConfig>().unwrap().backend,
        CacheBackendKind::Memory
    );
    let layered = ConfigLoader::testing()
        .with_default("cache.backend", "memory")
        .unwrap()
        .with_override("cache.backend", "redis")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        layered.config::<CacheConfig>().unwrap().backend,
        CacheBackendKind::Redis
    );
    for (alias, expected) in [
        ("valkey", CacheBackendKind::Redis),
        ("database", CacheBackendKind::Database),
        ("sql", CacheBackendKind::Database),
    ] {
        let aliased = ConfigLoader::testing()
            .with_override("cache.backend", alias)
            .unwrap()
            .load()
            .unwrap()
            .config::<CacheConfig>()
            .unwrap();
        assert_eq!(aliased.backend, expected, "alias={alias}");
    }
    for unknown in ["moka", "auto"] {
        let error = ConfigLoader::testing()
            .with_override("cache.backend", unknown)
            .unwrap()
            .load()
            .unwrap()
            .config::<CacheConfig>()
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
    let harness = PluginHarness::new().plugin(CachePlugin::new());
    assert_eq!(boot(harness).await, Ok(CacheLocality::ProcessLocal));
}

/// 集群里缺省的进程内 cache 不静默变成每进程一份，启动按配置错误失败并给出出路。
#[tokio::test]
async fn the_default_memory_backend_fails_closed_in_an_unacknowledged_cluster() {
    let harness = || {
        PluginHarness::new()
            .topology(ProcessTopology::cluster())
            .plugin(CachePlugin::new())
    };
    let category = harness().boot().await.err().expect("must fail closed");
    assert!(category.is_configuration(), "{category}");
    let error = boot(harness()).await.expect_err("must fail closed");
    assert!(
        error.contains("cache.backend = \"redis\"")
            && error.contains("fabric.allow_process_local = [\"cache\"]"),
        "{error}"
    );
}

/// 显式 `redis` 缺连接池时，按类型声明与注册实例的 `config check` 预检、启动三处给出同一条错误。
#[tokio::test]
async fn an_explicit_redis_backend_without_a_pool_fails_the_same_in_check_and_start() {
    let config = ConfigLoader::testing()
        .with_override("cache.backend", "redis")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let checked = <CachePlugin as Plugin>::check_type_config(&probe)
        .expect_err("the type-declared check must fail")
        .to_string();
    assert!(
        checked.contains("cache.backend = \"redis\" requires"),
        "{checked}"
    );
    let instance = CachePlugin::new()
        .check_config(&probe)
        .expect_err("the instance check must fail");
    assert_eq!(instance.to_string(), checked);
    let harness = PluginHarness::new()
        .config_override("cache.backend", "redis")
        .plugin(CachePlugin::new());
    let error = harness.boot().await.err().expect("must fail closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}\n{checked}");
}

#[cfg(not(feature = "cache-redis"))]
#[tokio::test]
async fn redis_without_the_feature_names_the_facade_feature() {
    let harness = PluginHarness::new()
        .config_override("cache.backend", "redis")
        .plugin(CachePlugin::new());
    let error = boot(harness).await.expect_err("must fail closed");
    assert!(error.contains("cache-redis"), "{error}");
}

#[cfg(feature = "cache-redis")]
mod redis {
    use super::boot;
    use crate::cache::{CacheLocality, CachePlugin};
    use crate::redis::{RedisPlugin, RedisPool};
    use kxed_core::testing::PluginHarness;

    /// 注册了 `RedisPlugin` 也不改变缺省后端；`redis.url` 为空时它不提供连接池。
    #[tokio::test]
    async fn the_default_stays_in_memory_beside_a_redis_plugin() {
        let mut running = PluginHarness::new()
            .plugin(RedisPlugin::new())
            .plugin(CachePlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(running.state::<RedisPool>().is_none());
        let scope = running.require_state::<crate::cache::CacheScope>().unwrap();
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
            assert!(error.is_configuration(), "{error}");
            let error = error.to_string();
            assert!(
                error.contains("cache.backend = \"redis\" requires redis.url"),
                "{error}"
            );
        }
    }

    /// 共享 Redis 上的无界条目在按类型声明的预检里就被拒绝，启动给出同一条错误，不连接 Redis。
    #[tokio::test]
    async fn unbounded_redis_entries_fail_the_same_in_the_type_check_and_start() {
        use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
        let url = "redis://127.0.0.1:1";
        let config = kxed_core::ConfigLoader::testing()
            .with_override("cache.backend", "redis")
            .unwrap()
            .with_override("redis.url", url)
            .unwrap()
            .with_override("cache.time_to_live", serde_json::Value::Null)
            .unwrap()
            .load()
            .unwrap();
        let probe = ProcessLocalProbe::new(config, vec![PluginId::of::<RedisPlugin>()]);
        let checked = <CachePlugin as Plugin>::check_type_config(&probe)
            .expect_err("unbounded entries must be rejected")
            .to_string();
        assert!(checked.contains("cache.time_to_live"), "{checked}");
        let error = PluginHarness::new()
            .config_override("redis.url", url)
            .config_override("cache.backend", "redis")
            .config_override("cache.time_to_live", serde_json::Value::Null)
            .plugin(RedisPlugin::new())
            .plugin(CachePlugin::new())
            .boot()
            .await
            .err()
            .expect("must fail closed");
        assert!(error.is_configuration(), "{error}");
        assert!(error.to_string().contains(&checked), "{error}\n{checked}");
    }

    /// 有连接池时只有显式 `redis` 选中共享 cache，缺省仍在进程内。
    #[tokio::test]
    #[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn only_an_explicit_redis_backend_selects_the_shared_cache() {
        let url = std::env::var("KXED_TEST_CACHE_REDIS_URL")
            .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey");
        let pooled = |backend: &str| {
            PluginHarness::new()
                .config_override("redis.url", url.clone())
                .config_override("cache.backend", backend)
                .plugin(RedisPlugin::new())
                .plugin(CachePlugin::new())
        };
        assert_eq!(
            boot(pooled("memory")).await,
            Ok(CacheLocality::ProcessLocal)
        );
        let clustered = pooled("redis").topology(kxed_core::ProcessTopology::cluster());
        assert_eq!(boot(clustered).await, Ok(CacheLocality::Shared));
    }

    /// Redis 上的比较后删除跳过值头再比较：值已被换掉时不删，相等时才删，webhook 撤销标记依赖这两支。
    #[tokio::test]
    #[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn remove_if_equal_on_redis_leaves_a_value_that_was_replaced() {
        let url = std::env::var("KXED_TEST_CACHE_REDIS_URL")
            .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey");
        let mut running = PluginHarness::new()
            .config_override("redis.url", url)
            .config_override("cache.backend", "redis")
            .config_override(
                "cache.redis.prefix",
                format!("lib-remove-if-equal-{}", std::process::id()),
            )
            .plugin(RedisPlugin::new())
            .plugin(CachePlugin::new())
            .boot()
            .await
            .unwrap();
        let cache = running.require_state::<crate::cache::Cache>().unwrap();
        cache.insert("marker", &b"processing:1"[..]).await.unwrap();
        cache.insert("marker", &b"processing:2"[..]).await.unwrap();
        assert!(
            !cache
                .remove_if_equal("marker", "processing:1")
                .await
                .unwrap()
        );
        let kept = cache.get("marker").await.unwrap();
        assert_eq!(kept.as_deref(), Some(&b"processing:2"[..]));
        assert!(
            cache
                .remove_if_equal("marker", "processing:2")
                .await
                .unwrap()
        );
        assert!(cache.get("marker").await.unwrap().is_none());
        running.shutdown().await.unwrap();
    }

    /// 写死的 SHA-1 与服务端算出的一致；服务端没缓存的 SHA-1 回 `NOSCRIPT` 时走 `EVAL` 回退，脚本照样执行。
    /// 不用 `SCRIPT FLUSH` 制造 `NOSCRIPT`：它清空整个实例的脚本缓存，同实例上的其他用户会收到 `NOSCRIPT`。
    #[tokio::test]
    #[ignore = "requires KXED_TEST_CACHE_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn scripts_run_by_sha1_and_fall_back_on_noscript() {
        use crate::cache::redis::script::{REMOVE_IF_EQUAL, RENEW, Script, UNLOCK};
        use crate::redis::fred::prelude::{ClientLike, KeysInterface, LuaInterface};
        let url = std::env::var("KXED_TEST_CACHE_REDIS_URL")
            .expect("set KXED_TEST_CACHE_REDIS_URL to a dedicated Redis or Valkey");
        let mut running = PluginHarness::new()
            .config_override("redis.url", url)
            .config_override("cache.backend", "redis")
            .config_override(
                "cache.redis.prefix",
                format!("lib-scripts-{}", std::process::id()),
            )
            .plugin(RedisPlugin::new())
            .plugin(CachePlugin::new())
            .boot()
            .await
            .unwrap();
        let pool = running.require_state::<RedisPool>().unwrap();
        for script in [&REMOVE_IF_EQUAL, &UNLOCK, &RENEW] {
            let sha1: String = pool.script_load(script.source()).await.unwrap();
            assert_eq!(sha1, script.sha1());
        }
        let cache = running.require_state::<crate::cache::Cache>().unwrap();
        let lock = cache.try_lock("job", kxed_core::testing::UNTESTED_LEASE);
        assert!(lock.await.unwrap().expect("free").release().await.unwrap());
        let uncached = Script::new(UNLOCK.source(), "0000000000000000000000000000000000000000");
        let exists: Vec<i64> = pool
            .custom(
                crate::redis::fred::cmd!("SCRIPT"),
                vec!["EXISTS", uncached.sha1()],
            )
            .await
            .unwrap();
        assert_eq!(exists, [0]);
        let key = format!("lib-scripts-{}:noscript", std::process::id());
        let _: () = pool.set(&key, "token", None, None, false).await.unwrap();
        let deleted = uncached.delete_if_equal(&*pool, key.clone(), "token").await;
        assert!(
            deleted.unwrap(),
            "NOSCRIPT fell back to EVAL and deleted the key"
        );
        let left: Option<String> = pool.get(&key).await.unwrap();
        assert_eq!(left, None);
        running.shutdown().await.unwrap();
    }
}
