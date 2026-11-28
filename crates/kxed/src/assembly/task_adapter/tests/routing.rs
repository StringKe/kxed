use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn route_accounts_for_remote_reservations_before_choosing_execution() {
    let local = FabricHandle::boot(config(Vec::new()), Arc::new(EchoHandler))
        .await
        .expect("local");
    let seeds = vec![local.gossip_advertise().expect("address").to_string()];
    let remote = FabricHandle::boot(config(seeds), Arc::new(EchoHandler))
        .await
        .expect("remote");
    local.set_queue_depth(1);
    remote.set_queue_depth(0);
    wait_until(
        || {
            let loads = local.eligible_task_loads();
            loads.contains(&(remote.local_id(), 0)) && loads.contains(&(local.local_id(), 1))
        },
        "both execution loads being published",
    )
    .await;
    let adapter = FabricTaskAdapter::new(local.clone());
    assert!(matches!(adapter.route(None), TaskRoute::Remote));
    let first = adapter.reserved.reserve(remote.local_id());
    let second = adapter.reserved.reserve(remote.local_id());
    assert!(matches!(adapter.route(None), TaskRoute::Local));
    drop((first, second));
    assert!(matches!(adapter.route(None), TaskRoute::Remote));
    remote.shutdown().await;
    local.shutdown().await;
}
