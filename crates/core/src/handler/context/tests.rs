use super::*;
use crate::ConfigLoader;
use axum::http::StatusCode;

#[derive(serde::Deserialize)]
struct ProbeConfig {
    limit: usize,
}

impl ConfigSection for ProbeConfig {
    const NAMESPACE: &'static str = "handler_probe";

    fn defaults() -> serde_json::Value {
        serde_json::json!({"limit": 7})
    }
}

#[test]
fn request_scoped_and_detached_contexts_share_one_app_state() {
    let state = AppState::default();
    state
        .insert("test", ConfigLoader::testing().load().unwrap())
        .unwrap();
    let request = RequestContext::new("request", state.clone());
    let guard = crate::GuardName::new("user").unwrap();
    let identity = Arc::new(Identity::new(guard, "subject", "session").unwrap());
    request.set_identity(identity.clone()).unwrap();

    let scoped = AppCtx::with_request(request);
    assert!(scoped.request_context().is_some());
    assert!(Arc::ptr_eq(&scoped.identity().unwrap(), &identity));
    assert!(Arc::ptr_eq(
        &scoped.identity_for("user").unwrap(),
        &identity
    ));
    assert_eq!(scoped.identities().unwrap().len(), 1);
    assert_eq!(scoped.config::<ProbeConfig>().unwrap().limit, 7);

    let detached = AppCtx::new(state);
    assert!(detached.request_context().is_none());
    assert!(detached.identity().is_none());
    assert_eq!(detached.config::<ProbeConfig>().unwrap().limit, 7);
}

struct Installed(u8);
#[derive(Debug)]
struct Absent;

#[test]
fn require_state_returns_the_shared_value_or_a_fixed_internal_error() {
    let state = AppState::default();
    state.insert("test", Installed(3)).unwrap();
    let ctx = AppCtx::new(state.clone());
    let installed = ctx.require_state::<Installed>().unwrap();
    assert_eq!(installed.0, 3);
    assert!(Arc::ptr_eq(&installed, &state.get::<Installed>().unwrap()));

    let error = ctx.require_state::<Absent>().unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("state_missing"));
    assert_eq!(error.to_string(), "internal error");
}

#[tokio::test]
async fn grants_without_an_identity_answer_coded_rejections() {
    let anonymous = AppCtx::with_request(RequestContext::new("request", AppState::default()));
    let error = anonymous.require_role("admin").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
    assert_eq!(error.status(), StatusCode::UNAUTHORIZED);

    let unavailable = AppCtx::with_request(unavailable_user());
    let error = unavailable.grants().await.unwrap_err();
    assert_eq!(error, AppErr::authentication_unavailable());
    assert_eq!(error.code(), Some("authentication_unavailable"));
}

/// primary guard 的认证存储不可用、身份因此缺席的请求。
fn unavailable_user() -> RequestContext {
    let request = RequestContext::new("request", AppState::default());
    let mut identities = IdentitySet::new(Some(crate::GuardName::new("user").unwrap()));
    identities.mark_unavailable(crate::GuardName::new("user").unwrap());
    request.set_identities(identities).unwrap();
    request
}

#[tokio::test]
async fn require_identity_answers_the_same_rejections_as_grants() {
    let anonymous = AppCtx::with_request(RequestContext::new("request", AppState::default()));
    let error = anonymous.require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
    assert_eq!(error, anonymous.grants().await.unwrap_err());
    let detached = AppCtx::new(AppState::default());
    let error = detached.require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());

    let unavailable = AppCtx::with_request(unavailable_user());
    let error = unavailable.require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::authentication_unavailable());
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error, unavailable.grants().await.unwrap_err());
    let error = unavailable.require_identity_for("user").await.unwrap_err();
    assert_eq!(error, AppErr::authentication_unavailable());
    let error = unavailable.require_identity_for("admin").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());

    let request = RequestContext::new("request", AppState::default());
    let guard = crate::GuardName::new("user").unwrap();
    let identity = Arc::new(Identity::new(guard, "7", "session").unwrap());
    request.set_identity(identity.clone()).unwrap();
    let signed_in = AppCtx::with_request(request);
    let required = signed_in.require_identity().await.unwrap();
    assert!(Arc::ptr_eq(&required, &identity));
    let required = signed_in.require_identity_for("user").await.unwrap();
    assert!(Arc::ptr_eq(&required, &identity));
    let error = signed_in.require_identity_for("admin").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
}

#[test]
fn from_extensions_reads_the_admitted_request_or_answers_503() {
    let mut extensions = axum::http::Extensions::new();
    let error = AppCtx::from_extensions(&extensions).unwrap_err();
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error.code(), Some("request_context_unavailable"));

    extensions.insert(RequestContext::new("r-1", AppState::default()));
    let ctx = AppCtx::from_extensions(&extensions).unwrap();
    assert_eq!(ctx.request_context().unwrap().request_id(), "r-1");
}
