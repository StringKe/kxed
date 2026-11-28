use super::super::*;
use super::graceful::{handover_settings, node_config, wait_for, Routes};
use crate::fabric::EchoHandler;
use crate::resident::{ResidentPlugin, ResidentService};
use kxed_core::plugin::{AppState, PluginManager, PluginStopSignal};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_process_that_never_hosted_stops_without_the_handover_wait() {
    let settings = ResidentSettings {
        placement_release_timeout: Duration::from_millis(1_500),
        ..handover_settings()
    };
    let witness = FabricHandle::boot(node_config(Vec::new()), Arc::new(EchoHandler))
        .await
        .expect("boot witness");
    let seeds = vec![witness.gossip_advertise().unwrap().to_string()];
    let host_routes = Arc::new(Routes::default());
    let host_fabric = FabricHandle::boot(node_config(seeds.clone()), host_routes.clone())
        .await
        .expect("boot host fabric");
    host_fabric.set_resident_hosting(true);
    let host = Arc::new(ResidentService::with_fabric(
        settings.clone(),
        AppState::default(),
        host_fabric.clone(),
    ));
    assert!(host_routes.0.set(host.clone()).is_ok());
    let (stop_host, stop) = PluginStopSignal::new();
    let host_watch = tokio::spawn(crate::resident::placement::watch::run(
        host_fabric.clone(),
        host.placement(),
        host.table(),
        settings.clone(),
        stop,
    ));

    let fabric = FabricHandle::boot(node_config(seeds), Arc::new(Routes::default()))
        .await
        .expect("boot fabric");
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    let guest = ResidentSettings {
        hosting_enabled: false,
        ..settings.clone()
    };
    manager.register(ResidentPlugin::new(guest)).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    let joined = || {
        let hosts = fabric.resident_hosts();
        hosts.as_slice().len() == 1
            && !hosts.is_degraded()
            && fabric.resident_peers_adopted() == (1, 1)
    };
    wait_for(
        "the hosting peer in this process's view",
        Duration::from_secs(10),
        joined,
    )
    .await;
    assert!(!service.placement().was_hosted());
    let await_successors =
        |budget| crate::resident::placement::handover::await_successors(&fabric, &settings, budget);
    assert!(
        !await_successors(Duration::from_millis(100)).await,
        "a linger cut short by the budget is not a completed handover"
    );
    assert!(await_successors(departed_hold(&settings)).await);

    let linger = settings.placement_lease_renew_interval * 2 + settings.placement_release_timeout;
    let started = Instant::now();
    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    assert!(
        started.elapsed() < linger,
        "stopping took {:?}",
        started.elapsed()
    );

    stop_host.cancel();
    host_watch.await.expect("host watch loop");
    fabric.shutdown().await;
    host_fabric.shutdown().await;
    witness.shutdown().await;
}
