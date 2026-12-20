use super::*;
use crate::mesh::error::MeshError;
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, TenantId};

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
fn mesh_client_exposes_local_slug_and_instance_id_when_installed() {
    let app_ctx = AppCtx::new(AppState::default());
    let detached = MeshClient::new(None, &app_ctx);
    assert_eq!(detached.local_slug(), None);
    assert_eq!(detached.local_instance_id(), None);

    let runtime = Arc::new(MeshRuntime {
        local_slug: "gw_hub".to_owned(),
        local_instance_id: "gw_hub-1".to_owned(),
        default_call_timeout: Duration::from_secs(5),
        registry: Arc::new(MeshRegistry::new()),
    });
    let attached = MeshClient::new(Some(runtime), &app_ctx);
    assert_eq!(attached.local_slug(), Some("gw_hub"));
    assert_eq!(attached.local_instance_id(), Some("gw_hub-1"));
}
