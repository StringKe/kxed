use crate::support::{
    mesh_addr_of, mesh_config, mesh_config_with_bind, mesh_url, start_node, start_peer,
    wait_for_draining, wait_for_peers, PSK_PRIMARY,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshPlugin};
use std::sync::Arc;
use tokio::sync::Notify;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn rolling_drain_reroutes_new_calls_while_in_flight_call_completes() {
    let in_flight_started = Arc::new(Notify::new());
    let release_in_flight = Arc::new(Notify::new());

    let caller = start_node(
        "caller",
        None,
        MeshPlugin::new().with_config(mesh_config(PSK_PRIMARY, &[], &[], "caller-1", vec![])),
    )
    .await;
    let caller_url = mesh_url(mesh_addr_of(&caller));

    let started_clone = Arc::clone(&in_flight_started);
    let release_clone = Arc::clone(&release_in_flight);
    let backend_1_plugin = MeshPlugin::new()
        .with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "backend-1",
            vec![("caller", vec![caller_url.clone()])],
        ))
        .with_call_handler("work.slow", move |_caller, tag: String| {
            let started = Arc::clone(&started_clone);
            let release = Arc::clone(&release_clone);
            async move {
                started.notify_one();
                release.notified().await;
                Ok(format!("backend-1:{tag}"))
            }
        })
        .with_call_handler("work.fast", |_caller, tag: String| async move {
            Ok(format!("backend-1:{tag}"))
        });
    let backend_1 = start_peer("backend", backend_1_plugin).await;

    let backend_2_plugin = MeshPlugin::new()
        .with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "backend-2",
            vec![("caller", vec![caller_url])],
        ))
        .with_call_handler("work.fast", |_caller, tag: String| async move {
            Ok(format!("backend-2:{tag}"))
        });
    let backend_2 = start_peer("backend", backend_2_plugin).await;

    wait_for_peers(caller.app(), "backend", 2).await;

    // 先向 backend-1 发起一个在途调用
    let in_flight_client = caller.app().mesh().peer("backend").instance("backend-1");
    let in_flight_task = tokio::spawn(async move {
        in_flight_client
            .call::<String, String>("work.slow", &"inflight".to_owned())
            .await
    });
    in_flight_started.notified().await;

    // backend-1 主动触发排水，caller 收到 Drain 帧后自动避开 backend-1
    backend_1.app().mesh().begin_drain();
    wait_for_draining(caller.app(), "backend", "backend-1").await;

    for i in 0..4 {
        let resp: String = caller
            .app()
            .mesh()
            .peer("backend")
            .call::<String, String>("work.fast", &format!("r-{i}"))
            .await
            .expect("new call routed to healthy replica");
        assert_eq!(resp, format!("backend-2:r-{i}"));
    }

    // 放行在途调用，验证它在排水期间正常完成
    release_in_flight.notify_one();
    let slow_resp = in_flight_task
        .await
        .expect("join in-flight")
        .expect("in-flight call must succeed during drain");
    assert_eq!(slow_resp, "backend-1:inflight");

    backend_1.shutdown().await;
    backend_2.shutdown().await;
    let _ = caller.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn dialer_reconnects_automatically_after_peer_restart() {
    let target_plugin = MeshPlugin::new()
        .with_config(mesh_config(PSK_PRIMARY, &[], &[], "target-gen1", vec![]))
        .with_call_handler("echo", |_caller, msg: String| async move {
            Ok(format!("gen1:{msg}"))
        });
    let target_1 = start_node("target", None, target_plugin).await;
    let fixed_addr = mesh_addr_of(&target_1);

    let client = start_peer(
        "client",
        MeshPlugin::new().with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "client-1",
            vec![("target", vec![mesh_url(fixed_addr)])],
        )),
    )
    .await;

    wait_for_peers(client.app(), "target", 1).await;
    let r1: String = client
        .app()
        .mesh()
        .peer("target")
        .call::<String, String>("echo", &"hello".to_owned())
        .await
        .expect("first gen call");
    assert_eq!(r1, "gen1:hello");

    // 关停 target-gen1，再在相同端口拉起 target-gen2，验证拨号方指数退避重连恢复
    let _ = target_1.shutdown().await;

    let target_2_plugin = MeshPlugin::new()
        .with_config(mesh_config_with_bind(
            PSK_PRIMARY,
            &[],
            &[],
            "target-gen2",
            Some(fixed_addr.to_string()),
            vec![],
        ))
        .with_call_handler("echo", |_caller, msg: String| async move {
            Ok(format!("gen2:{msg}"))
        });
    let target_2 = start_node("target", None, target_2_plugin).await;

    wait_for_peers(client.app(), "target", 1).await;
    let r2: String = client
        .app()
        .mesh()
        .peer("target")
        .call::<String, String>("echo", &"back".to_owned())
        .await
        .expect("reconnected gen2 call");
    assert_eq!(r2, "gen2:back");

    client.shutdown().await;
    let _ = target_2.shutdown().await;
}
