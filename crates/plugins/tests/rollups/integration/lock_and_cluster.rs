//! `RollupWriteLock` 自动续租与 `RollupsPlugin` 集群共享缓存校验集成测试。

use crate::support::{EventRollupSpec, Migrator, open_sqlite_db};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, UNTESTED_LEASE};
use kxed_core::{ProcessLocalSurface, ProcessTopology};
use kxed_plugins::cache::{Cache, CachePlugin};
use kxed_plugins::rollups::{
    DEFAULT_TABLE_PREFIX, RollupError, RollupWriteLock, RollupsPlugin, UtcDay,
};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use std::time::Duration;

/// 绑定 `Cache` 的写锁在短租约期间由后台自动续租保活，不会被其他 worker 抢占；显式释放或丢弃后立刻停止续租并释放锁。
#[tokio::test(flavor = "multi_thread")]
async fn rollup_write_lock_auto_renews_short_lease_until_released() {
    let mut running = PluginHarness::new()
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let cache = running.require_state::<Cache>().unwrap();
    let first = RollupWriteLock::new(DEFAULT_TABLE_PREFIX).with_cache((*cache).clone());
    let second = RollupWriteLock::new(DEFAULT_TABLE_PREFIX).with_cache((*cache).clone());

    let lease = Duration::from_millis(90);
    let guard = first.acquire_for(EVENT_LIMIT, lease).await.unwrap();
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(!guard.is_lost());
    assert!(
        cache
            .try_lock("rollups:kxed_write_lock", UNTESTED_LEASE)
            .await
            .unwrap()
            .is_none()
    );
    let contested = second.acquire_for(Duration::from_millis(30), lease).await;
    assert!(matches!(contested, Err(RollupError::Busy(_))));

    guard.release().await;
    let next = second.acquire_for(EVENT_LIMIT, lease).await.unwrap();
    assert!(!next.is_lost());
    next.release().await;
    running.shutdown().await.unwrap();
}

/// 集群下开启后台调度但缺少共享 Redis 缓存时默认拒绝启动；关闭调度、单机运行或经 `fabric.allow_process_local = ["cache"]` 豁免后放行。
#[tokio::test]
async fn clustered_rollups_scheduler_fails_closed_without_shared_cache_unless_exempt() {
    let db = open_sqlite_db().await;
    let day = UtcDay::from_ymd(2026, 11, 29).unwrap();

    let base_harness = |topology: ProcessTopology, scheduler: bool| {
        PluginHarness::new()
            .topology(topology)
            .config_override("database.url", db.url.as_str())
            .config_override("rollups.scheduler_enabled", scheduler)
            .plugin(
                SeaOrmPlugin::new()
                    .migrate::<Migrator>(MigrationLock::new("test_rollups_cluster_gate")),
            )
            .plugin(RollupsPlugin::new().with_rollup(EventRollupSpec::<1>::new(day)))
    };

    // 集群 + 开启调度 + 未注册 CachePlugin -> 拒绝启动。
    let without_cache = base_harness(ProcessTopology::cluster(), true)
        .boot()
        .await
        .err()
        .expect("clustered rollups scheduler without cache must fail closed");
    assert!(without_cache.is_configuration(), "{without_cache}");
    let message = without_cache.to_string();
    assert!(
        message.contains("cache.backend = \"redis\"")
            && message.contains("fabric.allow_process_local = [\"cache\"]"),
        "{message}"
    );

    // 集群 + 开启调度 + 进程内 memory 缓存 -> 拒绝启动。
    let memory_cache = base_harness(ProcessTopology::cluster(), true)
        .plugin(CachePlugin::new())
        .boot()
        .await
        .err()
        .expect("clustered rollups scheduler with memory cache must fail closed");
    assert!(memory_cache.is_configuration(), "{memory_cache}");

    // 集群 + 开启调度 + 显式豁免 cache -> 放行。
    let acknowledged = ProcessTopology::cluster();
    acknowledged.allow_process_local(ProcessLocalSurface::Cache);
    let mut running = base_harness(acknowledged, true).boot().await.unwrap();
    running.shutdown().await.unwrap();

    // 集群 + 关闭调度 -> 非 worker 节点不启后台调度器，放行。
    let mut api_only = base_harness(ProcessTopology::cluster(), false)
        .boot()
        .await
        .unwrap();
    api_only.shutdown().await.unwrap();

    // 单进程启动 + 运行期动态加入集群 -> 允许启动并触发运行期集群钩子。
    let dynamic = ProcessTopology::single_process();
    let mut single = base_harness(dynamic.clone(), true).boot().await.unwrap();
    dynamic.mark_clustered();
    single.shutdown().await.unwrap();
}
