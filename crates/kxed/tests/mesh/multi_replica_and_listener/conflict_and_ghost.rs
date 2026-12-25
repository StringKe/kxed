use super::FaultyTcpProxy;
use crate::support::{
    POLL_STEP, PSK_PRIMARY, REJECT_OBSERVE_WINDOW, mesh_config, mesh_config_with_bind, mesh_url,
    start_peer, wait_for_draining, wait_for_peers,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshDialMode, MeshDirection, MeshPeerConfig, MeshPlugin};
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_DEADLINE, geometric_midpoint};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::Notify;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn same_dial_slot_reconnect_evicts_non_draining_ghost_immediately_and_preserves_draining_session()
 {
    // Part A: 同 dial_slot 闪断重连 0ms 淘汰旧非排水幽灵会话
    const FAST_RECONNECT: Duration = Duration::from_millis(20);
    let evict_bound = geometric_midpoint(FAST_RECONNECT * 10, UNTESTED_DEADLINE);

    let mut hub_cfg = mesh_config(PSK_PRIMARY, &[], &[], "ghost-hub-1", vec![]);
    hub_cfg.heartbeat_interval = UNTESTED_DEADLINE;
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
    cli_cfg.heartbeat_interval = UNTESTED_DEADLINE;
    cli_cfg.reconnect_backoff = FAST_RECONNECT;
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
    tokio::time::timeout(evict_bound, closed_wait)
        .await
        .expect("server must immediately evict and close old non-draining ghost session");
    assert!(
        started.elapsed() < evict_bound,
        "slot reconnect eviction took too long: {:?} (bound {evict_bound:?})",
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
    drain_hub_cfg.heartbeat_interval = UNTESTED_DEADLINE;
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
    drain_cli_cfg.heartbeat_interval = UNTESTED_DEADLINE;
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
    const TAKEOVER_BUDGET: Duration = Duration::from_millis(1_500);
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
        elapsed <= TAKEOVER_BUDGET,
        "fixed instance_id restart takeover must complete within <= {TAKEOVER_BUDGET:?}, took {elapsed:?}"
    );

    tokio::time::timeout(EVENT_LIMIT, old_closed)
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
