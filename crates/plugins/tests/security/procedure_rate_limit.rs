//! 验证 procedure 属性 `rate_limit = QUOTA` 在 `SecurityPlugin` 与 `/_rpc` 下的 429 响应、匿名客户端 IP 分键、未授权调用免扣额度与流式查询前置拦截。

use http_body_util::BodyExt;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture as AuthzBoxFuture, DenyReason,
    FilterPlan, FilterRequest,
};
use kxed_core::http::Router;
use kxed_core::http::extract::{ConnectInfo, Request};
use kxed_core::http::middleware::Next;
use kxed_core::http::{Body, Bytes};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_core::plugin::AppState;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext, utoipa};
use kxed_plugins::security::{RateQuota, SecurityPlugin};
use kxed_runtime::procedure::{ProcedurePlugin, Streamed, query};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;

const EXPORT: RateQuota = RateQuota::per_hour("rpc.test.export", 1, 2);
const HELLO: RateQuota = RateQuota::per_hour("rpc.test.hello", 1, 2);
const GUARDED: RateQuota = RateQuota::per_hour("rpc.test.guarded", 1, 1);
const FEED: RateQuota = RateQuota::per_hour("rpc.test.feed", 1, 2);
/// 登录用户也从同一个客户端地址来：额度按用户分开，与 IP 无关。
const SHARED_CLIENT: Option<&str> = Some("203.0.113.20");

#[query(name = "limited.export", rate_limit = EXPORT)]
async fn export(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("exported".to_owned())
}

#[query(name = "limited.hello", public, rate_limit = HELLO)]
async fn hello(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("hello".to_owned())
}

#[query(name = "limited.guarded", permission = "audit.read", rate_limit = GUARDED)]
async fn guarded(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("guarded".to_owned())
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Row {
    pub n: u64,
}

#[query(name = "limited.feed", rate_limit = FEED)]
async fn feed(_ctx: &AppCtx) -> Result<Streamed<Row>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter(
        (0..3).map(|n| Ok(Row { n })),
    )))
}

/// SSE 响应正文里的帧名，按出现顺序。
fn frame_kinds(body: &serde_json::Value) -> Vec<&str> {
    body.as_str()
        .expect("an event stream is not JSON")
        .lines()
        .filter_map(|line| line.strip_prefix("event: "))
        .collect()
}

struct DenyAllAuthorizer;

impl Authorizer for DenyAllAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> AuthzBoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async {
            Ok(AuthzDecision::deny(
                Vec::new(),
                DenyReason::NoMatchingPermit,
                0,
            ))
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> AuthzBoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

/// 前置代理在 10.0.0.0/8：`X-Forwarded-For` 里第一个不可信地址才是客户端。
async fn boot() -> RunningPluginHarness {
    let authorizer: Arc<dyn Authorizer> = Arc::new(DenyAllAuthorizer);
    PluginHarness::new()
        .state(authorizer)
        .config_override("security.trusted_proxy.policy", "forwarded_headers")
        .config_override(
            "security.trusted_proxy.cidrs",
            serde_json::json!(["10.0.0.0/8"]),
        )
        .config_override("security.trusted_proxy.rate_key_buckets", 65_536)
        .plugin(SecurityPlugin::new())
        .plugin(ProcedurePlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap()
}

/// 认证层写进请求上下文的 Bearer 身份，`/_rpc` 不对它做 CSRF 判定。
fn as_bearer(http: Router, app: AppState, subject: &str) -> Router {
    let identity =
        Arc::new(Identity::new(GuardName::new("user").unwrap(), subject, "bearer").unwrap());
    http.layer(kxed_core::http::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let identity = identity.clone();
            let app = app.clone();
            async move {
                if request.extensions().get::<RequestContext>().is_none() {
                    let context = RequestContext::new("rate-limit", app);
                    context.set_identity(identity).unwrap();
                    request.extensions_mut().insert(context);
                }
                next.run(request).await
            }
        },
    ))
}

/// `forwarded` 是代理写的 `X-Forwarded-For`；连接对端固定是可信代理 10.0.0.2。
async fn call(
    http: &Router,
    name: &str,
    forwarded: Option<&str>,
) -> (StatusCode, HeaderMap, serde_json::Value) {
    let mut request = kxed_core::http::Request::post(format!("/_rpc/{name}"))
        .header("content-type", "application/json");
    if let Some(forwarded) = forwarded {
        request = request.header("x-forwarded-for", forwarded);
    }
    let mut request = request.body(Body::from("null")).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 2], 40_000))));
    let response = http.call_oneshot(request).await;
    let (status, headers) = (response.status(), response.headers().clone());
    let body: Bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&body)
        .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&body).into_owned()));
    (status, headers, json)
}

#[tokio::test]
async fn the_call_over_the_quota_is_429_with_retry_after_and_each_user_counts_alone() {
    let mut running = boot().await;
    let ann = as_bearer(running.http().unwrap(), running.app_state(), "ann");
    let bob = as_bearer(running.http().unwrap(), running.app_state(), "bob");
    for _ in 0..2 {
        let (status, _, body) = call(&ann, "limited.export", SHARED_CLIENT).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, headers, body) = call(&ann, "limited.export", SHARED_CLIENT).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"], "rate_limited");
    let wait: u64 = headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!(wait > 0, "{headers:?}");

    let (status, _, body) = call(&bob, "limited.export", SHARED_CLIENT).await;
    assert_eq!(status, StatusCode::OK, "bob has his own quota: {body}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_anonymous_call_is_counted_per_client_ip_behind_the_proxy() {
    let mut running = boot().await;
    let http = running.http().unwrap();
    let first = Some("203.0.113.7, 10.0.0.9");
    for _ in 0..2 {
        let (status, _, body) = call(&http, "limited.hello", first).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, headers, body) = call(&http, "limited.hello", first).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"], "rate_limited");
    assert!(headers.contains_key("retry-after"), "{headers:?}");

    let (status, _, body) = call(&http, "limited.hello", Some("203.0.113.8, 10.0.0.9")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "another client behind the same proxy has its own quota: {body}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejected_callers_do_not_spend_the_quota() {
    let mut running = boot().await;
    let anonymous = running.http().unwrap();
    for _ in 0..4 {
        let (status, _, body) = call(&anonymous, "limited.export", Some("203.0.113.7")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    }
    let ann = as_bearer(running.http().unwrap(), running.app_state(), "ann");
    for _ in 0..3 {
        let (status, _, body) = call(&ann, "limited.guarded", SHARED_CLIENT).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "a refused call stays 403 and never turns into 429: {body}"
        );
    }
    for _ in 0..2 {
        let (status, _, body) = call(&ann, "limited.export", SHARED_CLIENT).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_streamed_query_is_counted_per_call_and_refused_before_the_stream_opens() {
    let mut running = boot().await;
    let ann = as_bearer(running.http().unwrap(), running.app_state(), "ann");
    let bob = as_bearer(running.http().unwrap(), running.app_state(), "bob");
    for _ in 0..2 {
        let (status, headers, body) = call(&ann, "limited.feed", SHARED_CLIENT).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(headers["content-type"], "text/event-stream");
        assert_eq!(
            frame_kinds(&body),
            ["item", "item", "item", "done"],
            "the three frames of one call cost one unit of the quota"
        );
    }
    let (status, headers, body) = call(&ann, "limited.feed", SHARED_CLIENT).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"], "rate_limited");
    assert!(
        headers
            .get("content-type")
            .is_none_or(|kind| kind != "text/event-stream"),
        "a refused call never opens a stream: {headers:?}"
    );
    let wait: u64 = headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!(wait > 0, "{headers:?}");

    let (status, _, body) = call(&bob, "limited.feed", SHARED_CLIENT).await;
    assert_eq!(status, StatusCode::OK, "bob has his own quota: {body}");
    assert_eq!(frame_kinds(&body), ["item", "item", "item", "done"]);
    running.shutdown().await.unwrap();
}
