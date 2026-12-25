use super::raw_http_request;
use crate::support::{
    PSK_PRIMARY, app_config, mesh_addr_of, mesh_config, mesh_config_with_bind, mesh_url,
    start_node, start_peer, wait_for_peers,
};
use kxed::plugins::mesh::{AppCtxMesh, MESH_SUBPROTOCOL, MeshPeerConfig, MeshPlugin};
use kxed::prelude::*;
use kxed_core::ProcessRole;
use kxed_core::testing::PluginHarness;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn independent_listener_http_status_codes_and_main_http_isolation() {
    let server = start_node(
        "iso_srv",
        None,
        MeshPlugin::new().with_config(mesh_config(PSK_PRIMARY, &[], &[], "iso-srv-1", vec![])),
    )
    .await;
    let mesh_addr = mesh_addr_of(&server);
    assert_ne!(server.http_addr(), mesh_addr);

    // 1. 独立端口访问非 mesh.path 返回 404
    let wrong_path = raw_http_request(
        mesh_addr,
        "GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        wrong_path.starts_with("HTTP/1.1 404"),
        "expected 404 on wrong mesh path, got: {wrong_path}"
    );

    // 2. 独立端口访问 mesh.path 的普通非 WS GET 返回 426
    let plain_get = raw_http_request(
        mesh_addr,
        "GET /_mesh/v1 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        plain_get.starts_with("HTTP/1.1 426"),
        "expected 426 on non-WS GET to mesh.path, got: {plain_get}"
    );

    // 3. 缺少 Sec-WebSocket-Protocol: kxed-mesh-v1 的 WS 升级请求返回 426
    let ws_url = mesh_url(mesh_addr);
    let no_subproto_req = ws_url.as_str().into_client_request().expect("ws req");
    let err = tokio_tungstenite::connect_async(no_subproto_req)
        .await
        .expect_err("missing subprotocol must be rejected with 426");
    assert!(
        err.to_string().contains("426"),
        "expected 426 for missing subprotocol, got: {err}"
    );

    // 4. 正确子协议的 WS 升级请求成功（101）
    let mut ok_req = ws_url.as_str().into_client_request().expect("ws req");
    ok_req
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", MESH_SUBPROTOCOL.parse().unwrap());
    let (mut ws, resp) = tokio_tungstenite::connect_async(ok_req)
        .await
        .expect("valid mesh ws upgrade");
    assert_eq!(resp.headers()["Sec-WebSocket-Protocol"], MESH_SUBPROTOCOL);
    let _ = ws.close(None).await;

    // 5. 主 HTTP 端口不再挂载 /_mesh/v1（返回 404）
    let main_http = reqwest::get(format!("http://{}/_mesh/v1", server.http_addr()))
        .await
        .expect("http get main port");
    assert_eq!(main_http.status(), reqwest::StatusCode::NOT_FOUND);

    let _ = server.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn worker_role_skips_mesh_bind_while_outbound_dialing_succeeds() {
    let hub_plugin = MeshPlugin::new()
        .with_config(mesh_config(PSK_PRIMARY, &[], &[], "hub-1", vec![]))
        .with_call_handler("hub.echo", |caller, msg: String| async move {
            Ok(format!("hub:{}:{msg}", caller.peer_slug))
        });
    let hub = start_peer("hub", hub_plugin).await;
    let hub_mesh = hub
        .app()
        .mesh()
        .bound_addr()
        .expect("hub mesh listener must bind");

    // ProcessRole::Worker 配置了 mesh.bind（listen_in_worker 默认 false）时自动跳过绑定但出站拨号正常
    let worker_cfg = mesh_config_with_bind(
        PSK_PRIMARY,
        &[],
        &[],
        "worker-1",
        Some("127.0.0.1:0".to_owned()),
        vec![("hub", vec![mesh_url(hub_mesh)])],
    );
    let worker_plugin = MeshPlugin::new()
        .with_config(worker_cfg)
        .with_call_handler("worker.ping", |caller, msg: String| async move {
            Ok(format!("worker:{}:{msg}", caller.peer_slug))
        });
    let worker = App::new()
        .without_logging()
        .config(
            app_config("worker", None)
                .with_override("server.role", "worker")
                .expect("worker role")
                .with_override("fabric.allow_process_local", vec!["task_storage"])
                .expect("allow process-local task storage"),
        )
        .plugin(worker_plugin)
        .start()
        .await
        .expect("start worker app");

    assert!(
        worker.mesh_addr().is_none(),
        "ProcessRole::Worker must skip mesh.bind when listen_in_worker is false"
    );
    assert!(
        worker.app().mesh().bound_addr().is_none(),
        "MeshClient::bound_addr must be None in worker role"
    );

    wait_for_peers(worker.app(), "hub", 1).await;
    wait_for_peers(hub.app(), "worker", 1).await;

    let fwd: String = worker
        .app()
        .mesh()
        .peer("hub")
        .call("hub.echo", &"from-worker".to_owned())
        .await
        .expect("worker outbound rpc");
    assert_eq!(fwd, "hub:worker:from-worker");

    let rev: String = hub
        .app()
        .mesh()
        .peer("worker")
        .call("worker.ping", &"from-hub".to_owned())
        .await
        .expect("hub reverse rpc to worker");
    assert_eq!(rev, "worker:hub:from-hub");

    // 同时验证 PluginHarness 下 ProcessRole::Worker 同样跳过绑定
    let mut harness_worker = PluginHarness::new()
        .state(ProcessRole::Worker)
        .config_override("app.slug", "worker_h")
        .plugin(MeshPlugin::new().with_config(mesh_config_with_bind(
            PSK_PRIMARY,
            &[],
            &[],
            "worker-h-1",
            Some("127.0.0.1:0".to_owned()),
            vec![("hub", vec![mesh_url(hub_mesh)])],
        )))
        .boot()
        .await
        .expect("boot worker harness");
    let harness_ctx = AppCtx::new(harness_worker.app_state());
    assert!(harness_ctx.mesh().bound_addr().is_none());
    wait_for_peers(&harness_ctx, "hub", 1).await;

    harness_worker.shutdown().await.expect("shutdown harness");
    worker.shutdown().await.expect("shutdown worker");
    hub.shutdown().await;
}

#[test]
fn check_config_rejects_http_and_mesh_port_conflict() {
    let conflict_loader = app_config("conflict_app", Some("127.0.0.1:28991".parse().unwrap()))
        .with_override("mesh.enabled", "true")
        .unwrap()
        .with_override("mesh.bind", "127.0.0.1:28991")
        .unwrap()
        .with_override("mesh.psk", PSK_PRIMARY)
        .unwrap();

    let report = App::new()
        .config(conflict_loader)
        .plugin(MeshPlugin::new())
        .check_config();
    assert!(
        !report.is_ok(),
        "http.bind == mesh.bind must fail check_config"
    );
    assert!(
        report
            .errors
            .iter()
            .any(|err| err.contains("server.http.bind") && err.contains("mesh.bind")),
        "expected port conflict error between server.http.bind and mesh.bind, got: {:?}",
        report.errors
    );

    let ok_loader = app_config("conflict_app", Some("127.0.0.1:28991".parse().unwrap()))
        .with_override("mesh.enabled", "true")
        .unwrap()
        .with_override("mesh.bind", "127.0.0.1:28992")
        .unwrap()
        .with_override("mesh.psk", PSK_PRIMARY)
        .unwrap();
    let ok_report = App::new()
        .config(ok_loader)
        .plugin(MeshPlugin::new())
        .check_config();
    assert!(
        ok_report.is_ok(),
        "distinct http.bind and mesh.bind should pass check_config, got: {:?}",
        ok_report.errors
    );
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn same_instance_four_pooled_connections_aggregate_to_one_instance() {
    let hub = start_peer(
        "hub",
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &[], "hub-1", vec![]))
            .with_call_handler("pool.echo", |_caller, idx: usize| async move { Ok(idx) }),
    )
    .await;
    let hub_addr = hub.app().mesh().bound_addr().expect("hub bound");

    let mut spoke_cfg = mesh_config(PSK_PRIMARY, &[], &[], "spoke-pool-1", vec![]);
    spoke_cfg.bind = None;
    spoke_cfg.peers.insert(
        "hub".to_owned(),
        MeshPeerConfig::new(vec![mesh_url(hub_addr)]).with_connections(4),
    );
    let spoke = start_peer("spoke", MeshPlugin::new().with_config(spoke_cfg)).await;

    wait_for_peers(spoke.app(), "hub", 4).await;
    wait_for_peers(hub.app(), "spoke", 4).await;

    assert_eq!(hub.app().mesh().peers().len(), 4);
    let hub_instances = hub.app().mesh().instances();
    assert_eq!(hub_instances.len(), 1);
    assert_eq!(hub_instances[0].slug, "spoke");
    assert_eq!(hub_instances[0].instance_id, "spoke-pool-1");
    assert_eq!(hub_instances[0].connections, 4);
    assert_eq!(hub_instances[0].healthy_connections, 4);
    assert!(!hub_instances[0].draining);

    let spoke_instances = spoke.app().mesh().instances();
    assert_eq!(spoke_instances.len(), 1);
    assert_eq!(spoke_instances[0].connections, 4);
    assert_eq!(spoke_instances[0].healthy_connections, 4);

    let mut handles = Vec::new();
    for i in 0..16 {
        let mesh = spoke.app().mesh();
        handles.push(tokio::spawn(async move {
            let reply: usize = mesh.peer("hub").call("pool.echo", &i).await.expect("rpc");
            assert_eq!(reply, i);
        }));
    }
    for h in handles {
        h.await.expect("join rpc");
    }

    spoke.shutdown().await;
    hub.shutdown().await;
}
