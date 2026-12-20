use super::*;
use crate::mesh::config::{MeshConfig, MeshE2eMode};
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::types::MeshDirection;
use kxed_core::plugin::AppState;
use kxed_core::TenantSource;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

fn make_test_session(
    frame_tx: mpsc::Sender<MeshFrame>,
    peer_drain_notify: Option<Arc<Notify>>,
) -> PeerSession {
    let shared = Arc::new(SessionShared {
        session_id: 1,
        peer_slug: "orders".to_owned(),
        instance_id: "inst-1".to_owned(),
        boot_id: [1u8; 16],
        dial_slot: None,
        conn_epoch: 0,
        direction: MeshDirection::Inbound,
        max_frame_bytes: 64 * 1024,
        max_in_flight: 16,
        stream_initial_credits: 16,
        next_stream_id: AtomicU64::new(1),
        peer_draining: AtomicBool::new(false),
        peer_drain_notify,
        in_flight: AtomicUsize::new(0),
        ewma_rtt_us: AtomicU64::new(0),
        pending_ping: Mutex::new(None),
        probe_waiters: Mutex::new(HashMap::new()),
        frame_tx,
        pending_calls: Mutex::new(HashMap::new()),
        pending_acks: Mutex::new(HashMap::new()),
        streams: Mutex::new(HashMap::new()),
        inbound_tasks: Mutex::new(HashMap::new()),
        closed: CancellationToken::new(),
        global_in_flight: Arc::new(AtomicUsize::new(0)),
        drain_notify: Arc::new(Notify::new()),
    });
    PeerSession { shared }
}

fn make_test_ctx(handlers: Arc<MeshHandlers>) -> SessionContext {
    SessionContext {
        local_slug: "billing".to_owned(),
        local_instance_id: "billing-1".to_owned(),
        local_boot_id: [2u8; 16],
        dial_slot: None,
        conn_epoch: 0,
        expected_peer_slug: None,
        effective_e2e_mode: MeshE2eMode::Preferred,
        peer_drain_notify: None,
        config: Arc::new(MeshConfig::default()),
        handlers,
        registry: Arc::new(MeshRegistry::default()),
        app_ctx: AppCtx::new(AppState::default()),
        stop: CancellationToken::new(),
    }
}

#[tokio::test]
async fn inbound_call_and_notify_restore_request_scope_and_caller_ctx() {
    let (frame_tx, mut frame_rx) = mpsc::channel(16);
    let session = make_test_session(frame_tx, None);

    let handlers = Arc::new(MeshHandlers::default());
    let observed = Arc::new(Mutex::new(Vec::<(Option<String>, Option<String>)>::new()));
    let obs_call = Arc::clone(&observed);
    handlers.insert_call("echo", move |caller, _req: ()| {
        let obs = Arc::clone(&obs_call);
        async move {
            let from_scope = kxed_core::audit::current_request_id();
            let from_ctx = caller
                .ctx()
                .request_context()
                .map(|r| r.request_id().to_owned());
            obs.lock().push((from_scope, from_ctx));
            Ok::<(), kxed_core::AppErr>(())
        }
    });
    let obs_notify = Arc::clone(&observed);
    handlers.insert_notify("events.ping", move |caller, _req: ()| {
        let obs = Arc::clone(&obs_notify);
        async move {
            let from_scope = kxed_core::audit::current_request_id();
            let from_ctx = caller
                .ctx()
                .request_context()
                .map(|r| r.request_id().to_owned());
            obs.lock().push((from_scope, from_ctx));
            Ok::<(), kxed_core::AppErr>(())
        }
    });

    let ctx = make_test_ctx(handlers);
    let tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let payload = crate::mesh::protocol::encode_payload(&()).unwrap();
    dispatch_frame(
        &session,
        &ctx,
        MeshFrame::Call {
            id: 1,
            method: "echo".to_owned(),
            payload: payload.clone(),
            deadline_ms: 5_000,
            meta: vec![
                ("x-request-id".to_owned(), "req-mesh-call-1".to_owned()),
                ("traceparent".to_owned(), tp.to_owned()),
            ],
        },
    );
    let reply = frame_rx.recv().await.expect("call reply");
    assert!(matches!(
        reply,
        MeshFrame::Reply {
            id: 1,
            result: Ok(_)
        }
    ));

    dispatch_frame(
        &session,
        &ctx,
        MeshFrame::Notify {
            id: 2,
            topic: "events.ping".to_owned(),
            payload,
            ack: true,
            meta: vec![
                ("x-request-id".to_owned(), "req-mesh-notify-2".to_owned()),
                ("traceparent".to_owned(), tp.to_owned()),
            ],
        },
    );
    let ack = frame_rx.recv().await.expect("notify ack");
    assert!(matches!(ack, MeshFrame::Ack { id: 2, err: None }));

    assert_eq!(
        observed.lock().as_slice(),
        &[
            (
                Some("req-mesh-call-1".to_owned()),
                Some("req-mesh-call-1".to_owned()),
            ),
            (
                Some("req-mesh-notify-2".to_owned()),
                Some("req-mesh-notify-2".to_owned()),
            ),
        ]
    );
}

#[test]
fn build_inbound_ctx_restores_tenant_request_id_and_deadline() {
    let base = AppCtx::new(AppState::default());
    let meta = vec![
        ("x-request-id".to_owned(), "req-99".to_owned()),
        (META_TENANT_ID.to_owned(), "tenant-x".to_owned()),
    ];
    let ctx = build_inbound_ctx(&base, &meta, Some(Duration::from_secs(5)));
    assert_eq!(ctx.tenant_id().unwrap().as_str(), "tenant-x");
    assert_eq!(
        ctx.request_context().map(RequestContext::request_id),
        Some("req-99")
    );
    assert!(ctx.deadline().is_some());
}

#[tokio::test]
async fn inbound_pong_routes_probe_vs_heartbeat_and_drain_notifies_waiter() {
    let (frame_tx, mut frame_rx) = mpsc::channel(16);
    let drain_notify = Arc::new(Notify::new());
    let session = make_test_session(frame_tx, Some(Arc::clone(&drain_notify)));
    let ctx = make_test_ctx(Arc::new(MeshHandlers::default()));

    // 1. 探活 Ping 带 PROBE_PING_BIT，对应 Pong 唤醒 probe_alive 且不修改 ewma_rtt_us。
    let probe_session = session.clone();
    let probe_task =
        tokio::spawn(async move { probe_session.probe_alive(Duration::from_secs(2)).await });
    let ping = frame_rx.recv().await.expect("probe ping frame");
    let probe_seq = match ping {
        MeshFrame::Ping { seq } => {
            assert_ne!(
                seq & PROBE_PING_BIT,
                0,
                "probe ping must set PROBE_PING_BIT"
            );
            seq
        }
        other => panic!("expected Ping, got {other:?}"),
    };
    dispatch_frame(&session, &ctx, MeshFrame::Pong { seq: probe_seq });
    assert!(probe_task.await.unwrap(), "probe_alive must resolve true");
    assert_eq!(
        session.ewma_rtt_us(),
        0,
        "probe pong must not pollute heartbeat ewma_rtt_us"
    );

    // 2. 常规心跳 Pong 更新 ewma_rtt_us。
    *session.shared.pending_ping.lock() = Some((42, Instant::now()));
    dispatch_frame(&session, &ctx, MeshFrame::Pong { seq: 42 });
    assert!(session.ewma_rtt_us() > 0);

    // 3. 收到 Drain 标记 peer_draining 并触发 peer_drain_notify。
    let notified = drain_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    assert!(!session.is_draining());
    dispatch_frame(&session, &ctx, MeshFrame::Drain);
    assert!(session.is_draining());
    tokio::time::timeout(Duration::from_millis(200), notified)
        .await
        .expect("Drain must wake peer_drain_notify");
}
