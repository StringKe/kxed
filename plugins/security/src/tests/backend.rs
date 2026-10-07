use crate::{RateLimitBackendKind, SecurityConfig, SecurityMetrics, SecurityPlugin};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};

const PROCESS_LOCAL: &str = "kxed_security_rate_limit_process_local_clustered 1\n";

/// 只有进程内计数会在运行期被加入集群时置 gauge：据此区分选中的是进程内还是共享计数。
fn counts_per_process(running: &RunningPluginHarness, topology: &ProcessTopology) -> bool {
    topology.mark_clustered();
    let metrics = running.require_state::<SecurityMetrics>().unwrap();
    metrics.render_metrics().contains(PROCESS_LOCAL)
}

#[test]
fn backend_defaults_to_auto_overrides_win_and_unknown_values_list_the_choices() {
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.section::<SecurityConfig>().unwrap();
    assert_eq!(config.rate_limit.backend, RateLimitBackendKind::Auto);
    let layered = ConfigLoader::testing()
        .with_default("security.rate_limit.backend", "redis")
        .unwrap()
        .with_override("security.rate_limit.backend", "memory")
        .unwrap()
        .load()
        .unwrap();
    let config = layered.section::<SecurityConfig>().unwrap();
    assert_eq!(config.rate_limit.backend, RateLimitBackendKind::Memory);
    let error = ConfigLoader::testing()
        .with_override("security.rate_limit.backend", "governor")
        .unwrap()
        .load()
        .unwrap()
        .section::<SecurityConfig>()
        .err()
        .expect("an unknown backend must fail closed")
        .to_string();
    for choice in ["auto", "memory", "redis"] {
        assert!(error.contains(choice), "{error}");
    }
}

/// 预检与 start 同一判据：没有共享计数时报 rate_limit 面，`redis` 缺连接池时直接报错。
#[test]
fn the_reported_surface_follows_the_rate_limit_backend() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let probe = |backend: &str| {
        let config = ConfigLoader::testing()
            .with_override("security.rate_limit.backend", backend)
            .unwrap()
            .load()
            .unwrap();
        ProcessLocalProbe::new(config, Vec::new())
    };
    for backend in ["auto", "memory"] {
        let uses = SecurityPlugin::new()
            .process_local_surfaces(&probe(backend))
            .unwrap();
        assert_eq!(uses.len(), 1, "{backend}");
        assert_eq!(uses[0].surface, ProcessLocalSurface::RateLimit);
    }
    assert!(SecurityPlugin::new()
        .process_local_surfaces(&probe("redis"))
        .is_err());
}

#[tokio::test]
async fn auto_without_a_redis_plugin_counts_per_process() {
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

/// 集群里 `auto` 找不到共享计数时不静默放大 N 倍，start 失败并给出出路。
#[tokio::test]
async fn auto_falling_back_to_memory_in_an_unacknowledged_cluster_fails_closed() {
    let error = PluginHarness::new()
        .topology(ProcessTopology::cluster())
        .plugin(SecurityPlugin::new())
        .boot()
        .await
        .err()
        .expect("must fail closed")
        .to_string();
    assert!(
        error.contains("redis.url")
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

#[cfg(not(feature = "redis"))]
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

#[cfg(feature = "redis")]
mod redis {
    use super::counts_per_process;
    use crate::SecurityPlugin;
    use kxed_core::testing::PluginHarness;
    use kxed_core::ProcessTopology;
    use kxed_plugin_redis::{RedisPlugin, RedisPool};

    /// `redis.url` 为空时 `RedisPlugin` 不提供连接池，`auto` 在进程内计数。
    #[tokio::test]
    async fn auto_with_an_empty_redis_url_counts_per_process() {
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

    #[tokio::test]
    #[ignore = "requires KXED_TEST_REDIS_URL pointing to a dedicated Redis or Valkey"]
    async fn auto_selects_the_shared_counter_when_a_pool_exists() {
        let url = std::env::var("KXED_TEST_REDIS_URL")
            .expect("set KXED_TEST_REDIS_URL to a dedicated Redis or Valkey");
        let topology = ProcessTopology::single_process();
        let mut running = PluginHarness::new()
            .topology(topology.clone())
            .config_override("redis.url", url)
            .plugin(RedisPlugin::new())
            .plugin(SecurityPlugin::new())
            .boot()
            .await
            .unwrap();
        assert!(!counts_per_process(&running, &topology));
        running.shutdown().await.unwrap();
    }
}
