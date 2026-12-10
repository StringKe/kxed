use super::*;
use crate::mesh::config::MeshConfig;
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

#[tokio::test]
async fn inbound_call_and_notify_restore_request_scope_and_caller_ctx() {
    let (frame_tx, mut frame_rx) = mpsc::channel(16);
    let shared = Arc::new(SessionShared {
        session_id: 1,
        peer_slug: "orders".to_owned(),
        instance_id: "inst-1".to_owned(),
        direction: MeshDirection::Inbound,
        max_frame_bytes: 64 * 1024,
        max_in_flight: 16,
        stream_initial_credits: 16,
        next_stream_id: AtomicU64::new(1),
        peer_draining: AtomicBool::new(false),
        in_flight: AtomicUsize::new(0),
        ewma_rtt_us: AtomicU64::new(0),
        pending_ping: Mutex::new(None),
        frame_tx,
        pending_calls: Mutex::new(HashMap::new()),
        pending_acks: Mutex::new(HashMap::new()),
        streams: Mutex::new(HashMap::new()),
        inbound_tasks: Mutex::new(HashMap::new()),
        closed: CancellationToken::new(),
        global_in_flight: Arc::new(AtomicUsize::new(0)),
        drain_notify: Arc::new(Notify::new()),
    });
    let session = PeerSession { shared };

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

    let ctx = SessionContext {
        local_slug: "billing".to_owned(),
        local_instance_id: "billing-1".to_owned(),
        expected_peer_slug: None,
        config: Arc::new(MeshConfig::default()),
        handlers,
        registry: Arc::new(MeshRegistry::default()),
        app_ctx: AppCtx::new(AppState::default()),
        stop: CancellationToken::new(),
    };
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
