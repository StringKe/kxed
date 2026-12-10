use super::*;
use kxed_core::auth::PrincipalUid;
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, IdentitySet};
use std::sync::Arc;

fn get_request_with_context(ctx: RequestContext) -> Request<Body> {
    let mut req = Request::builder()
        .method(Method::GET)
        .uri("/api/private")
        .header(HOST, "example.test")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ctx);
    req
}

#[test]
fn bypasses_authenticated_identity_without_authorization_or_cookie_headers() {
    let config = ResponseCacheConfig::default();
    let ctx = RequestContext::new("req-1", AppState::default());
    let guard = GuardName::new("api_key").unwrap();
    let identity = Identity::new(guard, "svc-a", "api_key")
        .unwrap()
        .with_tenant("tenant-a")
        .unwrap();
    ctx.set_identity(Arc::new(identity)).unwrap();

    let req = get_request_with_context(ctx);
    assert!(matches!(
        inspect_request(&req, &config),
        RequestDecision::Bypass
    ));
}

#[test]
fn bypasses_explicit_principal_without_authorization_or_cookie_headers() {
    let config = ResponseCacheConfig::default();
    let ctx = RequestContext::new("req-2", AppState::default());
    ctx.set_principal(PrincipalUid::new("mtls", "client-a").unwrap())
        .unwrap();

    let req = get_request_with_context(ctx);
    assert!(matches!(
        inspect_request(&req, &config),
        RequestDecision::Bypass
    ));
}

#[test]
fn bypasses_when_identity_store_is_unavailable() {
    let config = ResponseCacheConfig::default();
    let ctx = RequestContext::new("req-3", AppState::default());
    let guard = GuardName::new("api_key").unwrap();
    let mut identities = IdentitySet::new(Some(guard.clone()));
    identities.mark_unavailable(guard);
    ctx.set_identities(identities).unwrap();

    let req = get_request_with_context(ctx);
    assert!(matches!(
        inspect_request(&req, &config),
        RequestDecision::Bypass
    ));
}

#[test]
fn allows_anonymous_request_with_blank_request_context() {
    let config = ResponseCacheConfig::default();
    let ctx = RequestContext::new("req-4", AppState::default());

    let req = get_request_with_context(ctx);
    assert!(matches!(
        inspect_request(&req, &config),
        RequestDecision::Cacheable(_)
    ));
}
