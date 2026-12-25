use crate::security::{RateLimitBackendKind, SecurityConfig, SecurityMetrics, SecurityPlugin};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};

const PROCESS_LOCAL: &str = "kxed_security_rate_limit_process_local_clustered 1\n";

/// 只有进程内计数会在运行期被加入集群时置 gauge：据此区分选中的是进程内还是共享计数。
fn counts_per_process(running: &RunningPluginHarness, topology: &ProcessTopology) -> bool {
    topology.mark_clustered();
    let metrics = running.require_state::<SecurityMetrics>().unwrap();
    metrics.render_metrics().contains(PROCESS_LOCAL)
}

fn probe(backend: &str) -> ProcessLocalProbe {
    let config = ConfigLoader::testing()
        .with_override("security.rate_limit.backend", backend)
        .unwrap()
        .load()
        .unwrap();
    ProcessLocalProbe::new(config, Vec::new())
}

#[test]
fn backend_defaults_to_memory_overrides_win_and_unknown_values_list_the_choices() {
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.config::<SecurityConfig>().unwrap();
    assert_eq!(config.rate_limit.backend, RateLimitBackendKind::Memory);
    let layered = ConfigLoader::testing()
        .with_default("security.rate_limit.backend", "memory")
        .unwrap()
        .with_override("security.rate_limit.backend", "redis")
        .unwrap()
        .load()
        .unwrap();
    let config = layered.config::<SecurityConfig>().unwrap();
    assert_eq!(config.rate_limit.backend, RateLimitBackendKind::Redis);
    let valkey = ConfigLoader::testing()
        .with_override("security.rate_limit.backend", "valkey")
        .unwrap()
        .load()
        .unwrap()
        .config::<SecurityConfig>()
        .unwrap();
    assert_eq!(valkey.rate_limit.backend, RateLimitBackendKind::Redis);
    for unknown in ["governor", "auto"] {
        let error = ConfigLoader::testing()
            .with_override("security.rate_limit.backend", unknown)
            .unwrap()
            .load()
            .unwrap()
            .config::<SecurityConfig>()
            .err()
            .expect("an unknown backend must fail closed")
            .to_string();
        for choice in ["memory", "redis"] {
            assert!(error.contains(choice), "{error}");
        }
    }
}

/// 预检与 start 同一判据：缺省报 rate_limit 面，`redis` 缺连接池时直接报错。
#[test]
fn the_reported_surface_follows_the_rate_limit_backend() {
    let uses = SecurityPlugin::new()
        .process_local_surfaces(&probe("memory"))
        .unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::RateLimit);
    assert!(
        SecurityPlugin::new()
            .process_local_surfaces(&probe("redis"))
            .is_err()
    );
}

/// 显式 `redis` 缺连接池时，`config check` 预检与启动给出同一条错误。
#[tokio::test]
async fn an_explicit_redis_backend_without_a_pool_fails_the_same_in_check_and_start() {
    let checked = SecurityPlugin::new()
        .check_config(&probe("redis"))
        .expect_err("the check must fail")
        .to_string();
    assert!(
        checked.contains("security.rate_limit.backend = \"redis\" requires"),
        "{checked}"
    );
    let error = PluginHarness::new()
        .config_override("security.rate_limit.backend", "redis")
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .err()
        .expect("must fail closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}\n{checked}");
}

#[tokio::test]
async fn the_default_backend_counts_per_process() {
    let topology = ProcessTopology::single_process();
    let mut running = PluginHarness::new()
        .topology(topology.clone())
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(counts_per_process(&running, &topology));
    running.shutdown().await.unwrap();
}

/// 集群里缺省的进程内计数不静默放大 N 倍，start 失败并给出出路；承认后正常启动。
#[tokio::test]
async fn the_default_memory_backend_fails_closed_in_an_unacknowledged_cluster() {
    let error = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .err()
        .expect("must fail closed")
        .to_string();
    assert!(
        error.contains("security.rate_limit.backend = \"redis\"")
            && error.contains("fabric.allow_process_local = [\"rate_limit\"]"),
        "{error}"
    );
    let topology = ProcessTopology::cluster();
    topology.allow_process_local(ProcessLocalSurface::RateLimit);
    let mut running = PluginHarness::new()
        .topology(topology)
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}

#[cfg(not(feature = "security-redis"))]
#[tokio::test]
async fn redis_without_the_feature_names_the_facade_feature() {
    let error = PluginHarness::new()
        .config_override("security.rate_limit.backend", "redis")
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .err()
        .expect("must fail closed")
        .to_string();
    assert!(error.contains("security-redis"), "{error}");
}

#[cfg(feature = "security-redis")]
mod redis {
    use super::counts_per_process;
    use crate::redis::{RedisPlugin, RedisPool};
    use crate::security::SecurityPlugin;
    use kxed_core::ProcessTopology;
    use kxed_core::testing::PluginHarness;

    /// 注册了 `RedisPlugin` 也不改变缺省后端；`redis.url` 为空时它不提供连接池。
    #[tokio::test]
    async fn the_default_counts_per_process_beside_a_redis_plugin() {
        let topology = ProcessTopology::single_process();
        let mut running = PluginHarness::new()
            .topology(topology.clone())
            .plugin(RedisPlugin::new())
            .plugin(SecurityPlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(running.state::<RedisPool>().is_none());
        assert!(counts_per_process(&running, &topology));
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn redis_without_a_pool_names_the_missing_url() {
        for harness in [
            PluginHarness::new().plugin(RedisPlugin::new()),
            PluginHarness::new(),
        ] {
            let error = harness
                .config_override("security.rate_limit.backend", "redis")
                .plugin(SecurityPlugin::new())
                .boot()
                .await
                .err()
                .expect("must fail closed")
                .to_string();
            assert!(
                error.contains("security.rate_limit.backend = \"redis\" requires redis.url"),
                "{error}"
            );
        }
    }

    /// 有连接池时只有显式 `redis` 共享计数，缺省仍按进程计数。
    #[tokio::test]
    #[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn only_an_explicit_redis_backend_shares_the_counter() {
        let url = std::env::var("KXED_TEST_REDIS_URL")
            .expect("set KXED_TEST_REDIS_URL to a dedicated Redis or Valkey");
        for (backend, per_process) in [("memory", true), ("redis", false)] {
            let topology = ProcessTopology::single_process();
            let mut running = PluginHarness::new()
                .topology(topology.clone())
                .config_override("redis.url", url.clone())
                .config_override("security.rate_limit.backend", backend)
                .plugin(RedisPlugin::new())
                .plugin(SecurityPlugin::new())
                .boot()
                .await
                .unwrap();
            assert_eq!(
                counts_per_process(&running, &topology),
                per_process,
                "{backend}"
            );
            running.shutdown().await.unwrap();
        }
    }
}
