use crate::{MokaStore, SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

async fn try_boot_scope(
    plugin: SessionPlugin,
    topology: ProcessTopology,
    acknowledged: bool,
) -> Result<SessionStoreScope, String> {
    let mut running = PluginHarness::new()
        .config_override("session.allow_process_local_in_cluster", acknowledged)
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
    assert!(single
        .render_metrics()
        .contains("kxed_session_store_degraded 0\n"));

    let error = try_boot_scope(SessionPlugin::new(), ProcessTopology::cluster(), false)
        .await
        .err()
        .expect("must fail closed");
    assert!(
        error.contains("SessionPlugin::redis()")
            && error.contains("allow_process_local_in_cluster"),
        "{error}"
    );

    let acknowledged = boot_scope(SessionPlugin::new(), ProcessTopology::cluster(), true).await;
    assert!(acknowledged.acknowledged());
    assert!(!acknowledged.is_degraded());
}

/// 运行期被远端加入不关掉正在运行的进程：只判降级并置 gauge。
#[tokio::test]
async fn a_member_joining_after_start_degrades_without_failing() {
    let topology = ProcessTopology::single_process();
    let scope = boot_scope(SessionPlugin::new(), topology.clone(), false).await;
    assert!(!scope.is_degraded());
    topology.mark_clustered();
    assert!(scope.clustered());
    assert!(scope.is_degraded());
    assert!(scope
        .render_metrics()
        .contains("kxed_session_store_degraded 1\n"));
    assert!(SessionStoreScope::idle_metrics().contains("kxed_session_store_degraded 0\n"));
}

#[tokio::test]
async fn a_caller_supplied_store_is_never_reported_as_degraded() {
    let scope = boot_scope(
        SessionPlugin::with_backend(MokaStore::new(16, 16)),
        ProcessTopology::cluster(),
        false,
    )
    .await;
    assert_eq!(scope.locality(), SessionStoreLocality::CallerDefined);
    assert!(scope.clustered());
    assert!(!scope.acknowledged());
    assert!(!scope.is_degraded());
}

#[test]
fn the_cluster_acknowledgement_defaults_to_false_and_rejects_unknown_fields() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .section::<SessionConfig>()
        .unwrap();
    assert!(!config.allow_process_local_in_cluster);

    let error = ConfigLoader::testing()
        .with_override("session.allow_process_local_in_clusters", true)
        .unwrap()
        .load()
        .unwrap()
        .section::<SessionConfig>()
        .err()
        .expect("a misspelled session key must fail closed");
    assert!(
        error
            .to_string()
            .contains("allow_process_local_in_clusters"),
        "{error}"
    );
}
