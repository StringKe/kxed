use crate::session::{
    MemorySessionStore, SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};

async fn try_boot_scope(
    plugin: SessionPlugin,
    topology: ProcessTopology,
    acknowledged: bool,
) -> Result<SessionStoreScope, String> {
    if acknowledged {
        topology.allow_process_local(ProcessLocalSurface::Session);
    }
    let mut running = PluginHarness::new()
        .topology(topology)
        .plugin(plugin)
        .boot()
        .await
        .map_err(|error| error.to_string())?;
    let scope = running
        .require_state::<SessionStoreScope>()
        .unwrap()
        .as_ref()
        .clone();
    running.shutdown().await.unwrap();
    Ok(scope)
}

async fn boot_scope(
    plugin: SessionPlugin,
    topology: ProcessTopology,
    acknowledged: bool,
) -> SessionStoreScope {
    try_boot_scope(plugin, topology, acknowledged)
        .await
        .unwrap()
}

/// 启动时已在集群里且未承认：start 失败，错误给出出路；承认后正常启动且不判降级。
#[tokio::test]
async fn an_unacknowledged_process_local_store_refuses_to_start_in_a_cluster() {
    let single = boot_scope(
        SessionPlugin::new(),
        ProcessTopology::single_process(),
        false,
    )
    .await;
    assert_eq!(single.locality(), SessionStoreLocality::ProcessLocal);
    assert!(!single.is_degraded());
    assert!(
        single
            .render_metrics()
            .contains("kxed_session_store_degraded 0\n")
    );

    let error = try_boot_scope(SessionPlugin::new(), ProcessTopology::cluster(), false)
        .await
        .expect_err("must fail closed");
    assert!(
        error.contains("redis.url") && error.contains("fabric.allow_process_local = [\"session\"]"),
        "{error}"
    );

    let acknowledged = boot_scope(SessionPlugin::new(), ProcessTopology::cluster(), true).await;
    assert!(acknowledged.is_acknowledged());
    assert!(!acknowledged.is_degraded());
}

/// 预检与 start 同一判据：缺省 `memory` 报 session 面，注册了提供连接池的 `RedisPlugin` 也一样；自带 store 的不报。
#[test]
fn the_reported_surface_follows_the_session_backend() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let config = |backend: &str| {
        ConfigLoader::testing()
            .with_override("session.backend", backend)
            .unwrap()
            .with_override("redis.url", "redis://127.0.0.1:1")
            .unwrap()
            .load()
            .unwrap()
    };
    let probe = ProcessLocalProbe::new(config("memory"), Vec::new());
    let uses = SessionPlugin::new().process_local_surfaces(&probe).unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::Session);
    let caller = SessionPlugin::backend(MemorySessionStore::new(16, 16));
    assert!(caller.process_local_surfaces(&probe).unwrap().is_empty());
    let missing = ProcessLocalProbe::new(config("redis"), Vec::new());
    assert!(
        SessionPlugin::new()
            .process_local_surfaces(&missing)
            .is_err()
    );
    #[cfg(feature = "session-redis")]
    {
        let registered = vec![kxed_core::plugin::PluginId::of::<crate::redis::RedisPlugin>()];
        let pooled = ProcessLocalProbe::new(config("memory"), registered.clone());
        assert_eq!(
            SessionPlugin::new()
                .process_local_surfaces(&pooled)
                .unwrap()
                .len(),
            1
        );
        let shared = ProcessLocalProbe::new(config("redis"), registered);
        assert!(
            SessionPlugin::new()
                .process_local_surfaces(&shared)
                .unwrap()
                .is_empty()
        );
    }
}

/// 运行期被远端加入不关掉正在运行的进程：只判降级并置 gauge。
#[tokio::test]
async fn a_member_joining_after_start_degrades_without_failing() {
    let topology = ProcessTopology::single_process();
    let scope = boot_scope(SessionPlugin::new(), topology.clone(), false).await;
    assert!(!scope.is_degraded());
    topology.mark_clustered();
    assert!(scope.is_clustered());
    assert!(scope.is_degraded());
    assert!(
        scope
            .render_metrics()
            .contains("kxed_session_store_degraded 1\n")
    );
    assert!(SessionStoreScope::idle_metrics().contains("kxed_session_store_degraded 0\n"));
}

#[tokio::test]
async fn a_caller_supplied_store_is_never_reported_as_degraded() {
    let scope = boot_scope(
        SessionPlugin::backend(MemorySessionStore::new(16, 16)),
        ProcessTopology::cluster(),
        false,
    )
    .await;
    assert_eq!(scope.locality(), SessionStoreLocality::CallerDefined);
    assert!(scope.is_clustered());
    assert!(!scope.is_acknowledged());
    assert!(!scope.is_degraded());
}

/// 进程内存储确认统一在 `fabric.allow_process_local` 表达，`session` 段下的未知字段一律拒绝。
#[test]
fn a_session_level_acknowledgement_key_fails_closed() {
    let error = ConfigLoader::testing()
        .with_override("session.allow_process_local_in_cluster", true)
        .unwrap()
        .load()
        .unwrap()
        .config::<SessionConfig>()
        .err()
        .expect("the session section has no acknowledgement key");
    assert!(
        error.to_string().contains("allow_process_local_in_cluster"),
        "{error}"
    );
}
