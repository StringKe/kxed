use crate::support::{
    app_config, mesh_config, mesh_config_with_bind, mesh_url, start_peer, wait_for_draining,
    wait_for_healthy_instance, wait_for_peers, PSK_PRIMARY,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshDialMode, MeshPeerConfig, MeshPlugin};
use kxed::prelude::*;
use kxed_core::testing::geometric_midpoint;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::Notify;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn failover_dead_primary_fast_switch_and_drain_preswitch_with_inflight_completion() {
    // Part A: 首地址死端口在单轮内立刻快切备地址，不等待长 reconnect_backoff
    const SLOW_BACKOFF: Duration = Duration::from_secs(10);
    const FAST_SWITCH_EXPECT: Duration = Duration::from_millis(400);
    const DRAIN_PRESWITCH_EXPECT: Duration = Duration::from_millis(25);
    let fast_switch_bound = geometric_midpoint(FAST_SWITCH_EXPECT, SLOW_BACKOFF);
    let preswitch_bound = geometric_midpoint(DRAIN_PRESWITCH_EXPECT, SLOW_BACKOFF);

    let dead_listener = TcpListener::bind("127.0.0.1:0").await.expect("dead port");
    let dead_addr = dead_listener.local_addr().expect("dead addr");
    drop(dead_listener);

    let backup = start_peer(
        "failover_hub",
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &[], "hub-backup", vec![]))
            .with_call_handler("who", |_caller, _: ()| async move {
                Ok("hub-backup".to_owned())
            }),
    )
    .await;
    let backup_addr = backup.app().mesh().bound_addr().expect("backup bound");

    let mut fast_cli_cfg = mesh_config(PSK_PRIMARY, &[], &[], "fast-cli-1", vec![]);
    fast_cli_cfg.bind = None;
    fast_cli_cfg.reconnect_backoff = SLOW_BACKOFF;
    fast_cli_cfg.peers.insert(
        "failover_hub".to_owned(),
        MeshPeerConfig::new(vec![mesh_url(dead_addr), mesh_url(backup_addr)])
            .with_dial_mode(MeshDialMode::Failover),
    );
    let started = Instant::now();
    let fast_cli = start_peer("fast_cli", MeshPlugin::new().with_config(fast_cli_cfg)).await;
    wait_for_peers(fast_cli.app(), "failover_hub", 1).await;
    assert!(
        started.elapsed() < fast_switch_bound,
        "Failover must fast-switch over dead primary in single round without sleeping 10s backoff; took {:?} (bound {fast_switch_bound:?})",
        started.elapsed()
    );
    let who: String = fast_cli
        .app()
        .mesh()
        .peer("failover_hub")
        .call("who", &())
        .await
        .expect("backup rpc");
    assert_eq!(who, "hub-backup");
    fast_cli.shutdown().await;
    backup.shutdown().await;

    // Part B: 收到主槽 Drain 后立刻预切备用槽位，且旧槽位在途 RPC 正常完成
    let inflight_started = Arc::new(Notify::new());
    let inflight_release = Arc::new(Notify::new());
    let started_ref = Arc::clone(&inflight_started);
    let release_ref = Arc::clone(&inflight_release);

    let hub_a = start_peer(
        "slot_hub",
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &[], "hub-a", vec![]))
            .with_call_handler(
                "who",
                |_caller, _: ()| async move { Ok("hub-a".to_owned()) },
            )
            .with_call_handler("work.slow", move |_caller, tag: String| {
                let started = Arc::clone(&started_ref);
                let release = Arc::clone(&release_ref);
                async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(format!("hub-a:{tag}"))
                }
            }),
    )
    .await;
    let hub_b = start_peer(
        "slot_hub",
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &[], "hub-b", vec![]))
            .with_call_handler(
                "who",
                |_caller, _: ()| async move { Ok("hub-b".to_owned()) },
            ),
    )
    .await;
    let hub_a_addr = hub_a.app().mesh().bound_addr().expect("hub_a bound");
    let hub_b_addr = hub_b.app().mesh().bound_addr().expect("hub_b bound");

    let mut pre_cli_cfg = mesh_config(PSK_PRIMARY, &[], &[], "preswitch-cli", vec![]);
    pre_cli_cfg.bind = None;
    pre_cli_cfg.reconnect_backoff = SLOW_BACKOFF;
    pre_cli_cfg.peers.insert(
        "slot_hub".to_owned(),
        MeshPeerConfig::new(vec![mesh_url(hub_a_addr), mesh_url(hub_b_addr)])
            .with_dial_mode(MeshDialMode::Failover),
    );
    let pre_cli = start_peer("preswitch_cli", MeshPlugin::new().with_config(pre_cli_cfg)).await;
    wait_for_healthy_instance(pre_cli.app(), "slot_hub", "hub-a").await;

    let slow_peer = pre_cli.app().mesh().peer("slot_hub");
    let slow_handle = tokio::spawn(async move {
        slow_peer
            .call::<String, String>("work.slow", &"inflight".to_owned())
            .await
    });
    inflight_started.notified().await;

    let drain_t0 = Instant::now();
    hub_a.app().mesh().begin_drain();
    wait_for_healthy_instance(pre_cli.app(), "slot_hub", "hub-b").await;
    let switch_elapsed = drain_t0.elapsed();
    assert!(
        switch_elapsed < preswitch_bound,
        "Drain pre-switch to backup slot should happen immediately without backoff; took {switch_elapsed:?} (bound {preswitch_bound:?})"
    );

    // 在旧槽位在途 RPC 尚未释放前，新请求已无缝切到备用槽 hub-b
    let routed: String = pre_cli
        .app()
        .mesh()
        .peer("slot_hub")
        .call("who", &())
        .await
        .expect("new call routed to backup slot");
    assert_eq!(routed, "hub-b");

    // 放行旧槽位在途 RPC，确认其完整收尾
    inflight_release.notify_one();
    let slow_reply = slow_handle
        .await
        .expect("join slow handle")
        .expect("old slot in-flight RPC must complete cleanly");
    assert_eq!(slow_reply, "hub-a:inflight");

    pre_cli.shutdown().await;
    hub_b.shutdown().await;
    hub_a.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn all_mode_connects_two_urls_and_reconciles_localhost_dns() {
    let hits_1 = Arc::new(AtomicUsize::new(0));
    let hits_2 = Arc::new(AtomicUsize::new(0));
    let h1 = Arc::clone(&hits_1);
    let h2 = Arc::clone(&hits_2);

    let node_1 = start_peer(
        "all_backend",
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &[], "backend-1", vec![]))
            .with_notify_handler("cache.bust", move |_caller, _: String| {
                let c = Arc::clone(&h1);
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
            }),
    )
    .await;
    let node_2 = start_peer(
        "all_backend",
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &[], "backend-2", vec![]))
            .with_notify_handler("cache.bust", move |_caller, _: String| {
                let c = Arc::clone(&h2);
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
            }),
    )
    .await;
    let addr_1 = node_1.app().mesh().bound_addr().expect("node_1 bound");
    let addr_2 = node_2.app().mesh().bound_addr().expect("node_2 bound");

    // 一个静态 IP URL + 一个 localhost 域名 URL，验证 All 模式同时连住两节点及 DNS 对账
    let mut cli_cfg = mesh_config(PSK_PRIMARY, &[], &[], "all-cli-1", vec![]);
    cli_cfg.bind = None;
    cli_cfg.dns_refresh_interval = Duration::from_millis(100);
    cli_cfg.peers.insert(
        "all_backend".to_owned(),
        MeshPeerConfig::new(vec![
            mesh_url(addr_1),
            format!("ws://localhost:{}/_mesh/v1", addr_2.port()),
        ])
        .with_dial_mode(MeshDialMode::All),
    );
    let cli = start_peer("all_cli", MeshPlugin::new().with_config(cli_cfg)).await;

    wait_for_healthy_instance(cli.app(), "all_backend", "backend-1").await;
    wait_for_healthy_instance(cli.app(), "all_backend", "backend-2").await;

    let instances = cli.app().mesh().instances();
    assert_eq!(instances.len(), 2);
    let ids: Vec<&str> = instances.iter().map(|i| i.instance_id.as_str()).collect();
    assert_eq!(ids, vec!["backend-1", "backend-2"]);

    let report = cli
        .app()
        .mesh()
        .peer("all_backend")
        .broadcast_all("cache.bust", &"v1".to_owned())
        .await
        .expect("broadcast_all in All mode");
    assert_eq!(report.total, 2);
    assert_eq!(report.delivered, 2);
    assert!(report.is_all_delivered());
    assert_eq!(hits_1.load(Ordering::SeqCst), 1);
    assert_eq!(hits_2.load(Ordering::SeqCst), 1);

    cli.shutdown().await;
    node_2.shutdown().await;
    node_1.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn two_phase_shutdown_allows_inflight_http_handler_to_finish_outbound_mesh_rpc() {
    let backend = start_peer(
        "rpc_backend",
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &[], "backend-1", vec![]))
            .with_call_handler("backend.finish", |_caller, req: String| async move {
                Ok(format!("finished:{req}"))
            }),
    )
    .await;
    let backend_addr = backend.app().mesh().bound_addr().expect("backend bound");

    let http_entered = Arc::new(Notify::new());
    let proceed_rpc = Arc::new(Notify::new());
    let entered_ref = Arc::clone(&http_entered);
    let proceed_ref = Arc::clone(&proceed_rpc);

    let web_mesh_cfg = mesh_config_with_bind(
        PSK_PRIMARY,
        &[],
        &[],
        "web-1",
        Some("127.0.0.1:0".to_owned()),
        vec![("rpc_backend", vec![mesh_url(backend_addr)])],
    );
    let web = App::new()
        .without_logging()
        .config(app_config("web_gateway", None))
        .plugin(MeshPlugin::new().with_config(web_mesh_cfg))
        .routes(|r| {
            r.get("/slow-rpc", move |ctx: AppCtx| {
                let entered = Arc::clone(&entered_ref);
                let proceed = Arc::clone(&proceed_ref);
                async move {
                    entered.notify_one();
                    proceed.notified().await;
                    let reply: String = ctx
                        .mesh()
                        .peer("rpc_backend")
                        .call("backend.finish", &"during-http-drain".to_owned())
                        .await
                        .map_err(AppErr::from)?;
                    Ok::<String, AppErr>(reply)
                }
            });
        })
        .start()
        .await
        .expect("start web gateway");

    wait_for_peers(web.app(), "rpc_backend", 1).await;
    wait_for_peers(backend.app(), "web_gateway", 1).await;

    let http_url = format!("http://{}/slow-rpc", web.http_addr());
    let http_task = tokio::spawn(async move { reqwest::get(http_url).await });
    http_entered.notified().await;

    // 触发停机：MeshPlugin::begin_drain 先通知对端排水，随后 TransportPlugin::drain 排空在途 HTTP；
    // 此时 MeshPlugin::drain 尚未关闭底层连接，在途 HTTP handler 仍可完成出站 Mesh RPC。
    let shutdown_task = tokio::spawn(async move { web.shutdown().await });
    wait_for_draining(backend.app(), "web_gateway", "web-1").await;

    proceed_rpc.notify_one();

    let resp = http_task
        .await
        .expect("join http task")
        .expect("http request during drain must succeed");
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body = resp.text().await.expect("read body");
    assert_eq!(body, "finished:during-http-drain");

    shutdown_task
        .await
        .expect("join shutdown")
        .expect("graceful shutdown");
    backend.shutdown().await;
}
