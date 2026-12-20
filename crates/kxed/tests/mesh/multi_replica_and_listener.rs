use crate::support::{
    app_config, mesh_addr_of, mesh_config, mesh_config_with_bind, mesh_url, start_node, start_peer,
    wait_for_draining, wait_for_healthy_instance, wait_for_peers, POLL_STEP, PSK_PRIMARY,
    REJECT_OBSERVE_WINDOW,
};
use kxed::plugins::mesh::{
    AppCtxMesh, MeshDialMode, MeshDirection, MeshPeerConfig, MeshPlugin, MESH_SUBPROTOCOL,
};
use kxed::prelude::*;
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::ProcessRole;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_util::sync::CancellationToken;

/// 可控 TCP 透明代理：用于模拟客户端闪断而服务端 TCP 半开幽灵连接、以及全静默黑洞半开（不回 Pong）。
struct FaultyTcpProxy {
    addr: SocketAddr,
    drop_client_signal: Arc<Notify>,
    blackhole: Arc<AtomicBool>,
    upstream_closed: Arc<Notify>,
    stop: CancellationToken,
}

impl FaultyTcpProxy {
    async fn start(target: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind proxy listener");
        let addr = listener.local_addr().expect("proxy local addr");
        let drop_client_signal = Arc::new(Notify::new());
        let blackhole = Arc::new(AtomicBool::new(false));
        let upstream_closed = Arc::new(Notify::new());
        let stop = CancellationToken::new();

        let accept_stop = stop.clone();
        let drop_sig = Arc::clone(&drop_client_signal);
        let bh = Arc::clone(&blackhole);
        let up_closed = Arc::clone(&upstream_closed);
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    () = accept_stop.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((client_tcp, _)) = accepted else {
                    break;
                };
                let Ok(server_tcp) = TcpStream::connect(target).await else {
                    continue;
                };
                let conn_stop = accept_stop.clone();
                let conn_drop = Arc::clone(&drop_sig);
                let conn_bh = Arc::clone(&bh);
                let conn_up_closed = Arc::clone(&up_closed);
                tokio::spawn(async move {
                    let _ = client_tcp.set_nodelay(true);
                    let _ = server_tcp.set_nodelay(true);
                    let (mut c_rd, mut c_wr) = client_tcp.into_split();
                    let (mut s_rd, mut s_wr) = server_tcp.into_split();

                    let bh_c2s = Arc::clone(&conn_bh);
                    let bh_s2c = Arc::clone(&conn_bh);
                    let drop_wait = conn_drop.notified();
                    tokio::pin!(drop_wait);
                    drop_wait.as_mut().enable();

                    let mut c_buf = vec![0u8; 8192];
                    let mut s_buf = vec![0u8; 8192];
                    let mut hold_server_half_open = false;

                    loop {
                        tokio::select! {
                            biased;
                            () = conn_stop.cancelled() => return,
                            () = &mut drop_wait => {
                                // 切断客户端侧 TCP 让客户端立刻重连，但故意保留服务端侧 socket 半开
                                hold_server_half_open = true;
                                break;
                            }
                            res = c_rd.read(&mut c_buf) => {
                                match res {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => {
                                        if !bh_c2s.load(Ordering::Acquire)
                                            && s_wr.write_all(&c_buf[..n]).await.is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                            res = s_rd.read(&mut s_buf) => {
                                match res {
                                    Ok(0) | Err(_) => {
                                        conn_up_closed.notify_waiters();
                                        return;
                                    }
                                    Ok(n) => {
                                        if !bh_s2c.load(Ordering::Acquire)
                                            && c_wr.write_all(&s_buf[..n]).await.is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    drop(c_rd);
                    drop(c_wr);
                    if hold_server_half_open {
                        // 持续持有服务端 TCP 连接但不写回任何字节，直到服务端主动关闭它或测试结束
                        let mut drain_buf = [0u8; 256];
                        loop {
                            tokio::select! {
                                () = conn_stop.cancelled() => break,
                                res = s_rd.read(&mut drain_buf) => {
                                    match res {
                                        Ok(0) | Err(_) => {
                                            conn_up_closed.notify_waiters();
                                            break;
                                        }
                                        Ok(_) => {}
                                    }
                                }
                            }
                        }
                    }
                    drop(s_rd);
                    drop(s_wr);
                });
            }
        });

        Self {
            addr,
            drop_client_signal,
            blackhole,
            upstream_closed,
            stop,
        }
    }

    fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// 断开客户端侧连接以触发客户端同 dial_slot 重连，同时保留服务端旧连接半开。
    fn drop_client_keep_server_half_open(&self) {
        self.drop_client_signal.notify_waiters();
    }

    /// 将转发进入黑洞模式：双向丢弃全部字节但不关 TCP，模拟崩溃半开且不回 Pong。
    fn enable_blackhole(&self) {
        self.blackhole.store(true, Ordering::Release);
    }

    fn shutdown(&self) {
        self.stop.cancel();
    }
}

async fn raw_http_request(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect tcp");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write raw request");
    let mut resp = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut resp)).await;
    String::from_utf8_lossy(&resp).into_owned()
}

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
                .expect("worker role"),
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

#[kxed::tokio::test(flavor = "multi_thread")]
async fn same_dial_slot_reconnect_evicts_non_draining_ghost_immediately_and_preserves_draining_session(
) {
    // Part A: 同 dial_slot 闪断重连 0ms 淘汰旧非排水幽灵会话
    let mut hub_cfg = mesh_config(PSK_PRIMARY, &[], &[], "ghost-hub-1", vec![]);
    hub_cfg.heartbeat_interval = Duration::from_secs(30);
    let hub = start_peer("ghost_hub", MeshPlugin::new().with_config(hub_cfg)).await;
    let hub_addr = hub.app().mesh().bound_addr().expect("hub bound");

    let proxy = FaultyTcpProxy::start(hub_addr).await;

    let mut cli_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "ghost-cli-1",
        vec![("ghost_hub", vec![mesh_url(proxy.addr())])],
    );
    cli_cfg.heartbeat_interval = Duration::from_secs(30);
    cli_cfg.reconnect_backoff = Duration::from_millis(20);
    let cli = start_peer(
        "ghost_cli",
        MeshPlugin::new()
            .with_config(cli_cfg)
            .with_call_handler("cli.echo", |_caller, v: String| async move { Ok(v) }),
    )
    .await;

    wait_for_peers(hub.app(), "ghost_cli", 1).await;
    let r1: String = hub
        .app()
        .mesh()
        .peer("ghost_cli")
        .call("cli.echo", &"before".to_owned())
        .await
        .expect("rpc before ghost");
    assert_eq!(r1, "before");

    let closed_wait = proxy.upstream_closed.notified();
    tokio::pin!(closed_wait);
    closed_wait.as_mut().enable();

    let started = Instant::now();
    proxy.drop_client_keep_server_half_open();

    // 旧非排水幽灵连接必须在远短于 30s 心跳周期内被服务端同 dial_slot 淘汰关闭
    tokio::time::timeout(Duration::from_secs(2), closed_wait)
        .await
        .expect("server must immediately evict and close old non-draining ghost session");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "slot reconnect eviction took too long: {:?}",
        started.elapsed()
    );

    wait_for_peers(hub.app(), "ghost_cli", 1).await;
    assert_eq!(hub.app().mesh().peers().len(), 1);
    assert_eq!(hub.app().mesh().instances().len(), 1);
    assert_eq!(hub.app().mesh().instances()[0].connections, 1);

    let r2: String = hub
        .app()
        .mesh()
        .peer("ghost_cli")
        .call("cli.echo", &"after".to_owned())
        .await
        .expect("reverse rpc must route over fresh connection");
    assert_eq!(r2, "after");

    cli.shutdown().await;
    proxy.shutdown();
    hub.shutdown().await;

    // Part B: 同 dial_slot 高 conn_epoch 重连绝不强杀正在排水的 is_draining() 旧会话
    let slow_started = Arc::new(Notify::new());
    let slow_release = Arc::new(Notify::new());
    let started_ref = Arc::clone(&slow_started);
    let release_ref = Arc::clone(&slow_release);

    let mut drain_hub_cfg = mesh_config(PSK_PRIMARY, &[], &[], "drain-slot-hub", vec![]);
    drain_hub_cfg.heartbeat_interval = Duration::from_secs(30);
    let drain_hub = start_peer(
        "drain_slot_hub",
        MeshPlugin::new()
            .with_config(drain_hub_cfg)
            .with_call_handler("work.slow", move |_caller, tag: String| {
                let started = Arc::clone(&started_ref);
                let release = Arc::clone(&release_ref);
                async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(format!("completed:{tag}"))
                }
            }),
    )
    .await;
    let drain_hub_addr = drain_hub
        .app()
        .mesh()
        .bound_addr()
        .expect("drain hub bound");

    let fwd_1 = FaultyTcpProxy::start(drain_hub_addr).await;
    let fwd_2 = FaultyTcpProxy::start(drain_hub_addr).await;

    let mut drain_cli_cfg = mesh_config(PSK_PRIMARY, &[], &[], "drain-slot-cli", vec![]);
    drain_cli_cfg.bind = None;
    drain_cli_cfg.heartbeat_interval = Duration::from_secs(30);
    drain_cli_cfg.reconnect_backoff = Duration::from_secs(10);
    drain_cli_cfg.peers.insert(
        "drain_slot_hub".to_owned(),
        MeshPeerConfig::new(vec![mesh_url(fwd_1.addr()), mesh_url(fwd_2.addr())])
            .with_dial_mode(MeshDialMode::Failover),
    );
    let drain_cli = start_peer(
        "drain_slot_cli",
        MeshPlugin::new().with_config(drain_cli_cfg),
    )
    .await;
    wait_for_peers(drain_cli.app(), "drain_slot_hub", 1).await;
    wait_for_peers(drain_hub.app(), "drain_slot_cli", 1).await;

    let slow_client = drain_cli.app().mesh().peer("drain_slot_hub");
    let slow_task = tokio::spawn(async move {
        slow_client
            .call::<String, String>("work.slow", &"keep-alive".to_owned())
            .await
    });
    slow_started.notified().await;

    // 先让客户端发 Drain 使服务端把旧会话标为 is_draining()，再让服务端发 Drain 触发 Failover 同 dial_slot 预切到 fwd_2
    drain_cli.app().mesh().begin_drain();
    wait_for_draining(drain_hub.app(), "drain_slot_cli", "drain-slot-cli").await;
    drain_hub.app().mesh().begin_drain();

    // 同 (slug, instance_id, boot_id, dial_slot) 新连接 conn_epoch=2 建链后，旧排水会话不得被淘汰（两侧均可同时看到 2 条连接）
    let deadline = Instant::now() + EVENT_LIMIT;
    while drain_hub.app().mesh().peers().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "expected draining session and new epoch session to coexist without evicting draining session; peers={:?}",
            drain_hub.app().mesh().peers()
        );
        tokio::time::sleep(POLL_STEP).await;
    }

    slow_release.notify_one();
    let slow_res = slow_task
        .await
        .expect("join slow task")
        .expect("in-flight RPC on draining session must not be killed by same-slot reconnect");
    assert_eq!(slow_res, "completed:keep-alive");

    drain_cli.shutdown().await;
    fwd_1.shutdown();
    fwd_2.shutdown();
    drain_hub.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn fixed_instance_id_restart_with_half_open_ghost_takes_over_within_probe_budget() {
    let mut hub_cfg = mesh_config(PSK_PRIMARY, &[], &[], "probe-hub-1", vec![]);
    hub_cfg.heartbeat_interval = Duration::from_secs(30);
    hub_cfg.handshake_timeout = Duration::from_secs(2); // probe_timeout = min(2s/2, 1.5s) = 1.0s
    let hub = start_peer("probe_hub", MeshPlugin::new().with_config(hub_cfg)).await;
    let hub_addr = hub.app().mesh().bound_addr().expect("hub bound");

    let proxy = FaultyTcpProxy::start(hub_addr).await;

    let mut gen1_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "fixed-spoke-1",
        vec![("probe_hub", vec![mesh_url(proxy.addr())])],
    );
    gen1_cfg.heartbeat_interval = Duration::from_secs(30);
    let gen1 = start_peer(
        "probe_spoke",
        MeshPlugin::new()
            .with_config(gen1_cfg)
            .with_call_handler("who", |_caller, _: ()| async move { Ok("gen1".to_owned()) }),
    )
    .await;

    wait_for_peers(hub.app(), "probe_spoke", 1).await;
    let who1: String = hub
        .app()
        .mesh()
        .peer("probe_spoke")
        .call("who", &())
        .await
        .expect("call gen1");
    assert_eq!(who1, "gen1");

    // 代理进入全黑洞：旧连接在 hub 侧成为半开僵尸（收不到任何 Pong）
    let old_closed = proxy.upstream_closed.notified();
    tokio::pin!(old_closed);
    old_closed.as_mut().enable();
    proxy.enable_blackhole();

    // 相同 instance_id 的新进程（不同 boot_id）直连 hub 接管
    let started = Instant::now();
    let mut gen2_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "fixed-spoke-1",
        vec![("probe_hub", vec![mesh_url(hub_addr)])],
    );
    gen2_cfg.heartbeat_interval = Duration::from_secs(30);
    let gen2 = start_peer(
        "probe_spoke",
        MeshPlugin::new()
            .with_config(gen2_cfg)
            .with_call_handler("who", |_caller, _: ()| async move { Ok("gen2".to_owned()) }),
    )
    .await;

    wait_for_peers(gen2.app(), "probe_hub", 1).await;
    let elapsed = started.elapsed();
    assert!(
        elapsed <= Duration::from_millis(1_500),
        "fixed instance_id restart takeover must complete within <= 1.5s, took {elapsed:?}"
    );

    tokio::time::timeout(Duration::from_secs(1), old_closed)
        .await
        .expect("hub must evict and close half-open old boot_id connection");

    assert_eq!(hub.app().mesh().instances().len(), 1);
    assert_eq!(hub.app().mesh().instances()[0].connections, 1);

    let who2: String = hub
        .app()
        .mesh()
        .peer("probe_spoke")
        .call("who", &())
        .await
        .expect("call gen2 after takeover");
    assert_eq!(who2, "gen2");

    gen2.shutdown().await;
    proxy.shutdown();
    gen1.shutdown().await;
    hub.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn duplicate_live_instance_id_keeps_first_live_and_rejects_second_with_conflict() {
    let hub = start_peer(
        "conflict_hub",
        MeshPlugin::new().with_config(mesh_config(PSK_PRIMARY, &[], &[], "hub-1", vec![])),
    )
    .await;
    let hub_addr = hub.app().mesh().bound_addr().expect("hub bound");

    let spoke_1 = start_peer(
        "dup_worker",
        MeshPlugin::new()
            .with_config(mesh_config(
                PSK_PRIMARY,
                &[],
                &[],
                "dup-id-1",
                vec![("conflict_hub", vec![mesh_url(hub_addr)])],
            ))
            .with_call_handler("who", |_caller, _: ()| async move {
                Ok("first-live".to_owned())
            }),
    )
    .await;

    wait_for_peers(hub.app(), "dup_worker", 1).await;
    wait_for_peers(spoke_1.app(), "conflict_hub", 1).await;

    // 第二台活副本误配相同 instance_id -> First-Live-Wins 拒绝后到连接
    let spoke_2 = start_peer(
        "dup_worker",
        MeshPlugin::new()
            .with_config(mesh_config(
                PSK_PRIMARY,
                &[],
                &[],
                "dup-id-1",
                vec![("conflict_hub", vec![mesh_url(hub_addr)])],
            ))
            .with_call_handler("who", |_caller, _: ()| async move {
                Ok("second-intruder".to_owned())
            }),
    )
    .await;

    tokio::time::sleep(REJECT_OBSERVE_WINDOW * 2).await;

    assert!(
        spoke_2.app().mesh().peers().is_empty(),
        "second live replica with conflicting instance_id must be rejected"
    );
    assert_eq!(hub.app().mesh().peers().len(), 1);
    assert_eq!(hub.app().mesh().instances().len(), 1);

    for _ in 0..4 {
        let who: String = hub
            .app()
            .mesh()
            .peer("dup_worker")
            .call("who", &())
            .await
            .expect("first-live replica must stay uninterrupted");
        assert_eq!(who, "first-live");
    }

    spoke_2.shutdown().await;
    spoke_1.shutdown().await;
    hub.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn mutual_dialing_deterministic_tie_break_keeps_single_bidirectional_connection() {
    // 预选一个空闲端口供 alpha 绑定，让 beta 与 alpha 互拨触发确定性 Tie-Break
    let probe_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve port");
    let alpha_addr = probe_listener.local_addr().expect("alpha addr");
    drop(probe_listener);

    let beta = start_peer(
        "beta",
        MeshPlugin::new()
            .with_config(mesh_config_with_bind(
                PSK_PRIMARY,
                &[],
                &[],
                "beta-1",
                Some("127.0.0.1:0".to_owned()),
                vec![("alpha", vec![mesh_url(alpha_addr)])],
            ))
            .with_call_handler("beta.echo", |caller, msg: String| async move {
                Ok(format!("beta<-{}:{msg}", caller.peer_slug))
            }),
    )
    .await;
    let beta_addr = beta.app().mesh().bound_addr().expect("beta bound");

    let alpha = start_peer(
        "alpha",
        MeshPlugin::new()
            .with_config(mesh_config_with_bind(
                PSK_PRIMARY,
                &[],
                &[],
                "alpha-1",
                Some(alpha_addr.to_string()),
                vec![("beta", vec![mesh_url(beta_addr)])],
            ))
            .with_call_handler("alpha.echo", |caller, msg: String| async move {
                Ok(format!("alpha<-{}:{msg}", caller.peer_slug))
            }),
    )
    .await;

    wait_for_peers(alpha.app(), "beta", 1).await;
    wait_for_peers(beta.app(), "alpha", 1).await;

    // 等待收敛为唯一稳定连接，并跨多个重连周期确认不抖动
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let a_peers = alpha.app().mesh().peers();
        let b_peers = beta.app().mesh().peers();
        if a_peers.len() == 1
            && b_peers.len() == 1
            && a_peers[0].direction == MeshDirection::Outbound
            && b_peers[0].direction == MeshDirection::Inbound
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "mutual dialing did not converge to single deterministic connection: alpha={a_peers:?}, beta={b_peers:?}"
        );
        tokio::time::sleep(POLL_STEP).await;
    }

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(alpha.app().mesh().peers().len(), 1);
    assert_eq!(
        alpha.app().mesh().peers()[0].direction,
        MeshDirection::Outbound
    );
    assert_eq!(beta.app().mesh().peers().len(), 1);
    assert_eq!(
        beta.app().mesh().peers()[0].direction,
        MeshDirection::Inbound
    );

    let ab: String = alpha
        .app()
        .mesh()
        .peer("beta")
        .call("beta.echo", &"hi".to_owned())
        .await
        .expect("alpha -> beta rpc");
    assert_eq!(ab, "beta<-alpha:hi");

    let ba: String = beta
        .app()
        .mesh()
        .peer("alpha")
        .call("alpha.echo", &"hello".to_owned())
        .await
        .expect("beta -> alpha reverse rpc");
    assert_eq!(ba, "alpha<-beta:hello");

    alpha.shutdown().await;
    beta.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn failover_dead_primary_fast_switch_and_drain_preswitch_with_inflight_completion() {
    // Part A: 首地址死端口在单轮内立刻快切备地址，不等待长 reconnect_backoff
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
    fast_cli_cfg.reconnect_backoff = Duration::from_secs(10);
    fast_cli_cfg.peers.insert(
        "failover_hub".to_owned(),
        MeshPeerConfig::new(vec![mesh_url(dead_addr), mesh_url(backup_addr)])
            .with_dial_mode(MeshDialMode::Failover),
    );
    let started = Instant::now();
    let fast_cli = start_peer("fast_cli", MeshPlugin::new().with_config(fast_cli_cfg)).await;
    wait_for_peers(fast_cli.app(), "failover_hub", 1).await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "Failover must fast-switch over dead primary in single round without sleeping 10s backoff; took {:?}",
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
    pre_cli_cfg.reconnect_backoff = Duration::from_secs(10);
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
        switch_elapsed < Duration::from_millis(500),
        "Drain pre-switch to backup slot should happen immediately without backoff; took {switch_elapsed:?}"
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
