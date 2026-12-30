use super::*;
use crate::mesh::config::DEFAULT_MAX_FRAME_BYTES;
use crate::mesh::error::MeshError;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::session::{PeerSession, SessionShared};
use crate::mesh::types::MeshDirection;
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, TenantId};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn register_fake_session(
    registry: &MeshRegistry,
    id: u64,
    slug: &str,
    instance_id: &str,
    draining: bool,
) -> (PeerSession, mpsc::Receiver<MeshFrame>) {
    let (frame_tx, frame_rx) = mpsc::channel(16);
    let session = PeerSession {
        shared: Arc::new(SessionShared {
            session_id: id,
            peer_slug: slug.to_owned(),
            instance_id: instance_id.to_owned(),
            boot_id: [id as u8; 16],
            dial_slot: Some(id as u32),
            conn_epoch: 1,
            direction: MeshDirection::Outbound,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_in_flight: 64,
            stream_initial_credits: 8,
            next_stream_id: AtomicU64::new(1),
            peer_draining: AtomicBool::new(draining),
            peer_drain_notify: None,
            in_flight: AtomicUsize::new(0),
            ewma_rtt_us: AtomicU64::new(1_000),
            pending_ping: Mutex::new(None),
            probe_waiters: Mutex::new(HashMap::new()),
            frame_tx,
            pending_calls: Mutex::new(HashMap::new()),
            pending_acks: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            inbound_tasks: Mutex::new(HashMap::new()),
            closed: CancellationToken::new(),
            global_in_flight: registry.global_in_flight(),
            drain_notify: registry.drain_notify(),
        }),
    };
    registry.register(session.clone());
    (session, frame_rx)
}

#[test]
fn mesh_client_captures_tenant_request_id_and_deadline_from_ctx() {
    let state = AppState::default();
    let deadline = Instant::now() + Duration::from_millis(80);
    let req_ctx = RequestContext::with_deadline("req-mesh-1", state, deadline);
    let guard = GuardName::new("user").unwrap();
    let identity = Identity::new(guard, "u-1", "session")
        .unwrap()
        .with_tenant("acme")
        .unwrap();
    req_ctx.set_identity(Arc::new(identity)).unwrap();
    let app_ctx = AppCtx::with_request(req_ctx);

    let peer = MeshClient::new(None, &app_ctx).peer("billing");
    let meta: BTreeMap<_, _> = peer.build_meta("orders").into_iter().collect();
    assert_eq!(meta.get("x-caller-app").map(String::as_str), Some("orders"));
    assert_eq!(
        meta.get("x-request-id").map(String::as_str),
        Some("req-mesh-1")
    );
    assert_eq!(meta.get(META_TENANT_ID).map(String::as_str), Some("acme"));

    let delegated_peer = MeshClient::new(None, &app_ctx)
        .peer("analytics")
        .on_behalf_of("  gamestore  ", Some(42));
    let delegated_meta = delegated_peer.build_meta("websites");
    let caller = crate::mesh::types::MeshCaller::new(
        "websites".to_owned(),
        "inst-1".to_owned(),
        delegated_meta,
        app_ctx.clone(),
    );
    let parsed = caller.delegation().expect("meta delegation");
    assert_eq!(parsed.normalized_on_behalf_of(), Some("gamestore"));
    assert_eq!(parsed.actor_id, Some(42));

    let grants = vec![crate::mesh::delegation::MeshDelegationGrant {
        grantee_peer: "websites".to_owned(),
        owner_app: crate::mesh::delegation::WILDCARD_OWNER_APP.to_owned(),
        resource_type: "website".to_owned(),
        actions: vec!["write".to_owned()],
    }];
    let fallback = crate::mesh::delegation::MeshDelegation::new("other_app", Some(99));
    let scope = caller
        .resolve_scope(
            Some(&fallback),
            &grants,
            "website",
            "write",
            |s| matches!(s, "gamestore" | "other_app" | "websites"),
            Some("platform"),
        )
        .expect("transport meta takes precedence over fallback");
    assert!(scope.delegated);
    assert_eq!(scope.owner_app, "gamestore");
    assert_eq!(scope.actor_id, Some(42));
    assert!(scope.ensure_owns(Some("gamestore"), None).is_ok());
    assert!(scope.ensure_owns(Some("other_app"), None).is_err());
    assert!(scope.ensure_owns(None, None).is_err());
    assert!(scope.can_read(Some("platform"), Some("platform")));
    assert!(!scope.can_read(Some("platform"), None));

    // 通配符 `*` 不隐式放行保留公共归属 `platform`
    let plat_caller = crate::mesh::types::MeshCaller::new(
        "websites".to_owned(),
        "inst-1".to_owned(),
        MeshClient::new(None, &app_ctx)
            .peer("analytics")
            .on_behalf_of("platform", None)
            .build_meta("websites"),
        app_ctx.clone(),
    );
    assert!(matches!(
        plat_caller.resolve_scope(
            None,
            &grants,
            "website",
            "write",
            |s| matches!(s, "gamestore" | "other_app" | "websites"),
            Some("platform"),
        ),
        Err(crate::mesh::delegation::MeshScopeError::DelegationNotGranted { .. })
    ));

    let effective = peer
        .effective_timeout("charge", Duration::from_secs(30))
        .unwrap();
    assert!(effective <= Duration::from_millis(80));
}

#[test]
fn mesh_client_prefers_explicit_tenant_and_rejects_expired_deadline() {
    let base = AppCtx::new(AppState::default());
    let req_ctx = RequestContext::new("req-mesh-2", AppState::default());
    let expired = Instant::now()
        .checked_sub(Duration::from_millis(10))
        .unwrap_or_else(Instant::now);
    let app_ctx = base
        .rescoped(req_ctx, Some(TenantId::trusted("explicit-t").unwrap()))
        .with_deadline(expired);

    let peer = MeshClient::new(None, &app_ctx).peer("billing");
    let meta: BTreeMap<_, _> = peer.build_meta("orders").into_iter().collect();
    assert_eq!(
        meta.get(META_TENANT_ID).map(String::as_str),
        Some("explicit-t")
    );
    let err = peer
        .effective_timeout("charge", Duration::from_secs(30))
        .unwrap_err();
    assert!(matches!(err, MeshError::Timeout { .. }));
}

#[test]
fn mesh_client_exposes_local_slug_instance_id_and_bound_addr_when_installed() {
    let app_ctx = AppCtx::new(AppState::default());
    let detached = MeshClient::new(None, &app_ctx);
    assert_eq!(detached.local_slug(), None);
    assert_eq!(detached.local_instance_id(), None);
    assert_eq!(detached.bound_addr(), None);

    let bound_addr = Arc::new(OnceLock::new());
    let runtime = Arc::new(MeshRuntime {
        local_slug: "gw_hub".to_owned(),
        local_instance_id: "gw_hub-1".to_owned(),
        default_call_timeout: Duration::from_secs(5),
        bound_addr: Arc::clone(&bound_addr),
        registry: Arc::new(MeshRegistry::new()),
    });
    let attached = MeshClient::new(Some(runtime), &app_ctx);
    assert_eq!(attached.local_slug(), Some("gw_hub"));
    assert_eq!(attached.local_instance_id(), Some("gw_hub-1"));
    assert_eq!(attached.bound_addr(), None);

    let addr: SocketAddr = "127.0.0.1:19001".parse().unwrap();
    bound_addr.set(addr).unwrap();
    assert_eq!(attached.bound_addr(), Some(addr));
}

#[tokio::test]
async fn broadcast_rejects_instance_selector_with_config_error() {
    let app_ctx = AppCtx::new(AppState::default());
    let runtime = Arc::new(MeshRuntime {
        local_slug: "gw_hub".to_owned(),
        local_instance_id: "gw_hub-1".to_owned(),
        default_call_timeout: Duration::from_secs(5),
        bound_addr: Arc::new(OnceLock::new()),
        registry: Arc::new(MeshRegistry::new()),
    });
    let client = MeshClient::new(Some(runtime), &app_ctx);

    let err_no_ack = client
        .peer("oracle")
        .instance("inst-1")
        .broadcast("sync.topic", &"payload")
        .await
        .expect_err("instance() + broadcast() must fail with Config error");
    assert!(matches!(err_no_ack, MeshError::Config { .. }));

    let err_ack = client
        .peer("oracle")
        .instance("inst-1")
        .broadcast_all("sync.topic", &"payload")
        .await
        .expect_err("instance() + broadcast_all() must fail with Config error");
    assert!(matches!(err_ack, MeshError::Config { .. }));
}

#[tokio::test]
async fn broadcast_all_enforces_bounded_concurrency_and_skips_draining() {
    let registry = Arc::new(MeshRegistry::new());
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut responders = Vec::new();

    for i in 1..=6u64 {
        let (session, mut rx) =
            register_fake_session(&registry, i, "oracle", &format!("inst-{i}"), false);
        let active_cb = Arc::clone(&active);
        let peak_cb = Arc::clone(&peak);
        responders.push(tokio::spawn(async move {
            if let Some(MeshFrame::Notify { id, ack, .. }) = rx.recv().await {
                assert!(ack, "broadcast_all must send ack=true");
                let now_active = active_cb.fetch_add(1, Ordering::SeqCst) + 1;
                peak_cb.fetch_max(now_active, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(35)).await;
                active_cb.fetch_sub(1, Ordering::SeqCst);
                if let Some(tx) = session.shared.pending_acks.lock().remove(&id) {
                    let _ = tx.send(None);
                }
            }
        }));
    }
    let (_draining_session, mut draining_rx) =
        register_fake_session(&registry, 99, "oracle", "inst-draining", true);

    let runtime = Arc::new(MeshRuntime {
        local_slug: "gw_hub".to_owned(),
        local_instance_id: "gw_hub-1".to_owned(),
        default_call_timeout: Duration::from_secs(5),
        bound_addr: Arc::new(OnceLock::new()),
        registry: Arc::clone(&registry),
    });
    let app_ctx = AppCtx::new(AppState::default());
    let client = MeshClient::new(Some(runtime), &app_ctx);

    let report = client
        .peer("oracle")
        .concurrency(2)
        .broadcast_all("events.sync", &"v1")
        .await
        .expect("broadcast_all succeeds");

    for handle in responders {
        handle.await.unwrap();
    }

    assert_eq!(report.total, 6);
    assert_eq!(report.delivered, 6);
    assert_eq!(report.skipped_draining, 1);
    assert!(report.failed.is_empty());
    assert!(report.is_all_delivered());
    assert!(!report.has_failures());
    assert_eq!(
        peak.load(Ordering::SeqCst),
        2,
        "broadcast_all must bound in-flight fan-out concurrency to 2"
    );
    assert!(
        draining_rx.try_recv().is_err(),
        "draining instance must not receive broadcast_all frames"
    );
}

#[tokio::test]
async fn broadcast_all_shares_single_deadline_across_all_instances() {
    let registry = Arc::new(MeshRegistry::new());
    let mut responders = Vec::new();

    for i in 1..=4u64 {
        let (session, mut rx) =
            register_fake_session(&registry, i, "oracle", &format!("inst-{i}"), false);
        responders.push(tokio::spawn(async move {
            if let Some(MeshFrame::Notify { id, ack, .. }) = rx.recv().await {
                assert!(ack);
                tokio::time::sleep(Duration::from_millis(75)).await;
                if let Some(tx) = session.shared.pending_acks.lock().remove(&id) {
                    let _ = tx.send(None);
                }
            }
        }));
    }

    let runtime = Arc::new(MeshRuntime {
        local_slug: "gw_hub".to_owned(),
        local_instance_id: "gw_hub-1".to_owned(),
        default_call_timeout: Duration::from_secs(5),
        bound_addr: Arc::new(OnceLock::new()),
        registry: Arc::clone(&registry),
    });
    let app_ctx = AppCtx::new(AppState::default());
    let client = MeshClient::new(Some(runtime), &app_ctx);

    const SHARED_DEADLINE: Duration = Duration::from_millis(120);
    const SHARED_DEADLINE_BOUND: Duration = Duration::from_millis(260);
    let started = Instant::now();
    let report = client
        .peer("oracle")
        .concurrency(1)
        .timeout(SHARED_DEADLINE)
        .broadcast_all("events.slow", &"v2")
        .await
        .expect("broadcast_all returns report");
    let elapsed = started.elapsed();

    for handle in responders {
        handle.abort();
    }

    assert!(
        elapsed < SHARED_DEADLINE_BOUND,
        "shared deadline must cap total duration near {SHARED_DEADLINE:?}, got {elapsed:?}"
    );
    assert_eq!(report.total, 4);
    assert_eq!(report.delivered, 1);
    assert_eq!(report.skipped_draining, 0);
    assert!(report.is_partial());
    assert!(report.has_failures());
    assert_eq!(report.failed.len(), 3);
    let failed_ids: Vec<&str> = report
        .failed
        .iter()
        .map(|f| f.instance_id.as_str())
        .collect();
    assert_eq!(failed_ids, vec!["inst-2", "inst-3", "inst-4"]);
    for failure in &report.failed {
        assert!(matches!(
            failure.error,
            MeshError::Timeout { ref peer, ref method }
                if peer == "oracle" && method == "events.slow"
        ));
    }
}

#[tokio::test]
async fn broadcast_no_ack_delivers_to_all_healthy_instances_and_skips_draining() {
    let registry = Arc::new(MeshRegistry::new());
    let mut rxs = Vec::new();
    for i in 1..=3u64 {
        let (_session, rx) =
            register_fake_session(&registry, i, "oracle", &format!("inst-{i}"), false);
        rxs.push(rx);
    }
    let (_draining_session, mut draining_rx) =
        register_fake_session(&registry, 9, "oracle", "inst-draining", true);

    let runtime = Arc::new(MeshRuntime {
        local_slug: "gw_hub".to_owned(),
        local_instance_id: "gw_hub-1".to_owned(),
        default_call_timeout: Duration::from_secs(5),
        bound_addr: Arc::new(OnceLock::new()),
        registry,
    });
    let app_ctx = AppCtx::new(AppState::default());
    let client = MeshClient::new(Some(runtime), &app_ctx);

    let report = client
        .peer("oracle")
        .concurrency(2)
        .broadcast("events.revoked", &"tok-1")
        .await
        .expect("broadcast succeeds without waiting for ack");

    assert_eq!(report.total, 3);
    assert_eq!(report.delivered, 3);
    assert_eq!(report.skipped_draining, 1);
    assert!(report.is_all_delivered());

    for mut rx in rxs {
        match rx.try_recv().expect("healthy instance receives notify") {
            MeshFrame::Notify { topic, ack, .. } => {
                assert_eq!(topic, "events.revoked");
                assert!(!ack, "broadcast must send ack=false");
            }
            other => panic!("expected Notify frame, got {other:?}"),
        }
    }
    assert!(draining_rx.try_recv().is_err());
}
