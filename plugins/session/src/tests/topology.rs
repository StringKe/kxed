use crate::{MokaStore, SessionConfig, SessionPlugin, SessionStoreLocality, SessionStoreScope};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};

async fn boot_scope(
    plugin: SessionPlugin,
    topology: ProcessTopology,
    acknowledged: bool,
) -> SessionStoreScope {
    let mut running = PluginHarness::new()
        .config_override("session.allow_process_local_in_cluster", acknowledged)
        .topology(topology)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let scope = running
        .require_state::<SessionStoreScope>()
        .unwrap()
        .as_ref()
        .clone();
    running.shutdown().await.unwrap();
    scope
}

#[tokio::test]
async fn a_process_local_store_reports_degraded_only_in_an_unacknowledged_cluster() {
    let single = boot_scope(
        SessionPlugin::new(),
        ProcessTopology::single_process(),
        false,
    )
    .await;
    assert_eq!(single.locality(), SessionStoreLocality::ProcessLocal);
    assert!(!single.is_degraded());

    let clustered = boot_scope(SessionPlugin::new(), ProcessTopology::cluster(), false).await;
    assert_eq!(clustered.locality(), SessionStoreLocality::ProcessLocal);
    assert!(clustered.is_degraded());

    let acknowledged = boot_scope(SessionPlugin::new(), ProcessTopology::cluster(), true).await;
    assert!(acknowledged.acknowledged());
    assert!(!acknowledged.is_degraded());
}

#[tokio::test]
async fn a_member_joining_after_start_turns_a_process_local_store_degraded() {
    let topology = ProcessTopology::single_process();
    let scope = boot_scope(SessionPlugin::new(), topology.clone(), false).await;
    assert!(!scope.is_degraded());
    topology.mark_clustered();
    assert!(scope.clustered());
    assert!(scope.is_degraded());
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
