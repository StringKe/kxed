use super::*;
use crate::plugin::AppState;
use crate::{AppErrCode, GuardName, IdentitySet};
use axum::body::Body;
use axum::http::Request;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use tower::ServiceExt;

fn anonymous() -> RequestContext {
    RequestContext::new("request", AppState::default())
}

fn signed_in(tenant: Option<&str>) -> RequestContext {
    let identity = Identity::new(GuardName::new("user").unwrap(), "7", "test").unwrap();
    let identity = match tenant {
        Some(tenant) => identity.with_tenant(tenant).unwrap(),
        None => identity,
    };
    let context = anonymous();
    context.set_identity(Arc::new(identity)).unwrap();
    context
}

fn unavailable() -> RequestContext {
    let guard = GuardName::new("user").unwrap();
    let mut identities = IdentitySet::new(Some(guard.clone()));
    identities.mark_unavailable(guard);
    let context = anonymous();
    context.set_identities(identities).unwrap();
    context
}

fn outcome(error: &AppErr) -> (StatusCode, Option<&str>) {
    (error.status(), error.code())
}

async fn extract(context: Option<RequestContext>) -> Result<CurrentTenant, AppErr> {
    let mut request = Request::new(());
    if let Some(context) = context {
        request.extensions_mut().insert(context);
    }
    let (mut parts, ()) = request.into_parts();
    CurrentTenant::from_request_parts(&mut parts, &()).await
}

#[test]
fn trusted_tenants_follow_the_identity_length_rule() {
    assert_eq!(TenantId::trusted("acme").unwrap().as_str(), "acme");
    assert_eq!(
        TenantId::trusted("x".repeat(256)).unwrap().as_str().len(),
        256
    );
    assert_eq!(
        TenantId::trusted(""),
        Err(IdentityError::Empty("tenant")),
        "an empty tenant would match rows written without one"
    );
    assert!(matches!(
        TenantId::trusted("x".repeat(257)),
        Err(IdentityError::TooLong {
            field: "tenant",
            limit: 256
        })
    ));
    assert_eq!(format!("{}", TenantId::trusted("acme").unwrap()), "acme");
}

/// handler、命令的 `run` 与 Task 的 `run` 都返回 `AppErr`：`?` 直接可用，不合规则的租户是 400 `invalid_identity`。
fn tenant_of(value: &str) -> Result<TenantId, crate::AppErr> {
    Ok(TenantId::trusted(value)?)
}

#[test]
fn an_invalid_trusted_tenant_is_a_settled_bad_request() {
    use crate::{CallFailure, FailureClass, StatusCode};
    assert_eq!(tenant_of("acme").unwrap().as_str(), "acme");
    for value in [String::new(), "x".repeat(257)] {
        let error = tenant_of(&value).unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error.code(), Some("invalid_identity"));
        assert_eq!(
            error.to_string(),
            TenantId::trusted(value).unwrap_err().to_string()
        );
    }
    let failure = IdentityError::TooManyMetadataEntries;
    assert_eq!(failure.class(), FailureClass::Settled);
    assert!(!failure.may_have_executed());
}

/// 库里读出的坏租户是服务端的错：500 且 `Settled`，`at_least_once` 的 Task 与 durable 订阅不会把它重试到死信。
#[test]
fn a_stored_tenant_that_breaks_the_rule_is_a_settled_server_error() {
    use crate::{CallFailure, FailureClass, StatusCode};
    let error = TenantId::trusted("")
        .map_err(AppErr::invariant)
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.to_string(), "internal error");
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.class().can_retry(true));
}

#[tokio::test]
async fn the_extractor_reads_the_tenant_of_the_primary_identity() {
    let tenant = extract(Some(signed_in(Some("acme")))).await.unwrap();
    assert_eq!(tenant.as_str(), "acme");
    assert_eq!(tenant.tenant_id().unwrap(), tenant.clone().into_inner());

    let error = extract(Some(anonymous())).await.unwrap_err();
    assert_eq!(
        outcome(&error),
        (StatusCode::UNAUTHORIZED, Some("unauthorized"))
    );
    let error = extract(Some(signed_in(None))).await.unwrap_err();
    assert_eq!(
        outcome(&error),
        (StatusCode::FORBIDDEN, Some(TENANT_REQUIRED))
    );
    let error = extract(Some(unavailable())).await.unwrap_err();
    assert_eq!(
        outcome(&error),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("authentication_unavailable")
        )
    );
    let error = extract(None).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
}

/// handler 之外的上下文与请求内的 `AppCtx` 给出同一个结论。
#[test]
fn every_tenant_source_agrees_with_the_extractor() {
    let ctx = AppCtx::with_request(signed_in(Some("acme")));
    assert_eq!(ctx.tenant_id().unwrap().as_str(), "acme");
    assert_eq!(
        signed_in(Some("acme")).tenant_id().unwrap(),
        TenantId::trusted("acme").unwrap()
    );
    let error = AppCtx::with_request(signed_in(None))
        .tenant_id()
        .unwrap_err();
    assert_eq!(
        outcome(&error),
        (StatusCode::FORBIDDEN, Some(TENANT_REQUIRED))
    );
    let error = AppCtx::new(AppState::default()).tenant_id().unwrap_err();
    assert_eq!(
        outcome(&error),
        (StatusCode::UNAUTHORIZED, Some("unauthorized")),
        "a context without a request has no identity to trust"
    );
    let trusted = TenantId::trusted("batch").unwrap();
    assert_eq!(trusted.tenant_id().unwrap(), trusted);
    let channel = ChannelCtx::new(AppCtx::with_request(signed_in(Some("acme"))), "orders.1");
    assert_eq!(channel.tenant_id().unwrap().as_str(), "acme");
    let user = Identity::new(GuardName::new("user").unwrap(), "7", "test").unwrap();
    let who = user.clone().with_tenant("acme").unwrap().for_task();
    assert_eq!(who.tenant_id().unwrap().as_str(), "acme");
    let error = user.for_task().tenant_id().unwrap_err();
    assert_eq!(
        outcome(&error),
        (StatusCode::FORBIDDEN, Some(TENANT_REQUIRED))
    );
}

fn app() -> Router {
    let echo = |tenant: CurrentTenant| async move { tenant.as_str().to_owned() };
    Router::new()
        .route("/tenants/{tenant}/orders", get(echo))
        .route_layer(tenant_route("tenant"))
        .route(
            "/plain",
            get(|| async { "plain" }).route_layer(tenant_route("tenant")),
        )
        .route(
            "/shops/{shop}",
            get(|| async { "shop" }).route_layer(tenant_route("tenant")),
        )
}

async fn call(path: &str, context: Option<RequestContext>) -> Response {
    let mut request = Request::builder().uri(path).body(Body::empty()).unwrap();
    if let Some(context) = context {
        request.extensions_mut().insert(context);
    }
    app().oneshot(request).await.unwrap()
}

fn code(response: &Response) -> Option<&str> {
    response
        .extensions()
        .get::<AppErrCode>()
        .map(AppErrCode::as_str)
}

#[tokio::test]
async fn a_tenant_route_admits_only_the_tenant_of_the_identity() {
    let response = call("/tenants/acme/orders", Some(signed_in(Some("acme")))).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 64)
        .await
        .unwrap();
    assert_eq!(&body[..], b"acme");

    let response = call("/tenants/a%20b/orders", Some(signed_in(Some("a b")))).await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "the decoded value is compared"
    );

    for path in [
        "/tenants/other/orders",
        "/tenants/ACME/orders",
        "/tenants/acme%00/orders",
        "/tenants/%ff/orders",
    ] {
        let response = call(path, Some(signed_in(Some("acme")))).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        assert_eq!(code(&response), Some(TENANT_MISMATCH), "{path}");
    }
}

#[tokio::test]
async fn a_tenant_route_answers_missing_identities_before_comparing() {
    let response = call("/tenants/acme/orders", Some(anonymous())).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(code(&response), Some("unauthorized"));

    let response = call("/tenants/acme/orders", Some(signed_in(None))).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(code(&response), Some(TENANT_REQUIRED));

    let response = call("/tenants/acme/orders", Some(unavailable())).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code(&response), Some("authentication_unavailable"));

    let response = call("/tenants/acme/orders", None).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

/// 模板里没有这个参数时不能放行：整组路由会在没有比对的情况下对任何租户开放。
#[tokio::test]
async fn a_tenant_route_without_its_parameter_fails_closed() {
    for path in ["/plain", "/shops/acme"] {
        let response = call(path, Some(signed_in(Some("acme")))).await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{path}"
        );
        assert_eq!(code(&response), Some("tenant_invalid_route"), "{path}");
    }
    let misconfigured = route::misconfigured("tenant");
    assert_eq!(
        crate::CallFailure::class(&misconfigured),
        crate::FailureClass::Settled
    );
    assert!(!crate::CallFailure::may_have_executed(&misconfigured));
}
