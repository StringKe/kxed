use crate::{AuthorizationPlugin, AuthorizationService};
use axum::body::Body;
use axum::extract::{Path, Request};
use axum::http::{HeaderName, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::access::{AccessError, AccessFuture, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::plugin::{HttpStage, Plugin, PluginDependencies, PluginFuture, PluginStart};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{GuardName, Identity, RequestContext};
use kxed_plugin_auth::{AuthCapability, AuthConfig};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const SUBJECT: HeaderName = HeaderName::from_static("x-test-subject");
const TENANT: HeaderName = HeaderName::from_static("x-test-tenant");
pub(super) const GUARD: HeaderName = HeaderName::from_static("x-test-guard");

pub(super) struct TestAuthentication;

impl Plugin for TestAuthentication {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<AuthCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let limit = ctx
                .config::<AuthConfig>()?
                .stateful_for("admin")
                .operation_timeout_seconds;
            let mut access = GuardAccessRegistry::new();
            access.register(
                GuardName::new("admin").unwrap(),
                Arc::new(AdminAccess),
                Duration::from_secs(limit),
            );
            ctx.provide(access)?;
            ctx.http_transform(HttpStage::Authentication, |graphs| {
                graphs.layer_all(axum::middleware::from_fn(authenticate))
            })
        })
    }
}

/// admin guard 的角色权限：1 有 ops 与 report.view，2 有 report.*，3 的来源故障，hang 的来源不返回，ops 有同名角色，5 到 8 供语义表使用。
pub(super) struct AdminAccess;

impl GuardAccess for AdminAccess {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
        Box::pin(async move {
            let none = Vec::<&str>::new();
            match identity.subject() {
                "1" => Ok(Grants::new(["ops"], ["report.view"]).unwrap()),
                "2" => Ok(Grants::new(none, ["report.*"]).unwrap()),
                "3" => Err(AccessError::Unavailable),
                "hang" => std::future::pending().await,
                "ops" => Ok(Grants::new(["ops"], none).unwrap()),
                "5" => Ok(Grants::new(["auditor"], ["docs.*"]).unwrap()),
                "6" => Ok(Grants::new(none, ["*"]).unwrap()),
                "7" => Ok(Grants::new(none, ["docs.read"]).unwrap()),
                "8" => Ok(Grants::new(["8"], ["docs.read.*"]).unwrap()),
                _ => Ok(Grants::default()),
            }
        })
    }
}

pub(super) fn config() -> serde_json::Value {
    json!({
        "public_paths": ["/public", "/files"],
        "protected_paths": ["/public/private", "/files/private"],
        "policies": [
            policy("identity", "alice", "tenant-a", "/direct", "exact", "GET", "allow"),
            policy("identity", "alice", "tenant-a", "/docs", "prefix", "GET", "allow"),
            policy("identity", "alice", "tenant-a", "/docs/secret", "prefix", "GET", "deny"),
            policy("identity", "alice", "tenant-a", "/handler", "exact", "GET", "allow"),
            policy("identity", "alice", "tenant-a", "/business", "exact", "POST", "allow"),
            policy("role", "admin", "tenant-a", "/admin", "prefix", "GET", "allow"),
            policy("identity", "alice", "tenant-a", "/admin/blocked", "exact", "GET", "deny"),
            policy("role", "socket-user", "tenant-a", "/socket", "exact", "GET", "allow"),
            admin(policy("role", "ops", "*", "/ops", "prefix", "GET", "allow")),
            admin(policy("permission", "report.view", "*", "/reports", "exact", "GET", "allow")),
            admin(policy("permission", "report.export", "*", "/reports", "exact", "GET", "deny")),
            admin(policy("identity", "alice", "tenant-a", "/admin", "prefix", "GET", "deny"))
        ],
        "grouping": [
            {"subject": "alice", "role": "admin", "domain": "tenant-a"},
            {"subject": "alice", "role": "socket-user", "domain": "tenant-a"},
            {"subject": "bob", "role": "admin", "domain": "tenant-b"}
        ]
    })
}

pub(super) fn policy(
    kind: &str,
    name: &str,
    domain: &str,
    object: &str,
    object_match: &str,
    action: &str,
    effect: &str,
) -> serde_json::Value {
    json!({
        "principal": {"kind": kind, "name": name},
        "domain": domain,
        "object": object,
        "object_match": object_match,
        "action": action,
        "effect": effect
    })
}

pub(super) fn admin(mut policy: serde_json::Value) -> serde_json::Value {
    policy["guard"] = json!("admin");
    policy
}

pub(super) fn harness(config: serde_json::Value) -> PluginHarness {
    PluginHarness::new()
        .config_override("authorization", config)
        .plugin(AuthorizationPlugin::new())
        .plugin(TestAuthentication)
}

pub(super) async fn boot(config: serde_json::Value) -> RunningPluginHarness {
    let main = Router::new()
        .route("/direct", any(ok))
        .route("/admin", any(ok))
        .route("/admin/users", any(ok))
        .route("/admin/blocked", any(ok))
        .route("/handler", get(handler_authorize))
        .route("/unknown", any(ok))
        .route("/public/info", any(ok))
        .route("/public/private", any(ok))
        .route("/ops/deploy", any(ok))
        .route("/reports", any(ok))
        .route("/files/{*rest}", get(echo))
        .route("/docs/{*rest}", get(echo));
    let websocket = Router::new().route("/socket", get(ok));
    harness(config)
        .boot_http(main, Some(websocket))
        .await
        .unwrap()
}

pub(super) async fn send(router: Option<Router>, request: Request) -> Response {
    tower::ServiceExt::oneshot(router.unwrap(), request)
        .await
        .unwrap()
}

pub(super) fn request(
    method: Method,
    path: &str,
    identity: Option<(&str, Option<&str>)>,
) -> Request {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some((subject, tenant)) = identity {
        builder = builder.header(&SUBJECT, subject);
        if let Some(tenant) = tenant {
            builder = builder.header(&TENANT, tenant);
        }
    }
    builder.body(Body::empty()).unwrap()
}

pub(super) async fn response(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn authenticate(request: Request, next: Next) -> Response {
    let Some(subject) = request.headers().get(&SUBJECT) else {
        return next.run(request).await;
    };
    let Some(context) = request.extensions().get::<RequestContext>() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let subject = subject.to_str().unwrap();
    let guard = request
        .headers()
        .get(&GUARD)
        .map_or("user", |guard| guard.to_str().unwrap());
    let guard = GuardName::new(guard).unwrap();
    let mut identity = Identity::new(guard, subject, "test").unwrap();
    if let Some(tenant) = request.headers().get(&TENANT) {
        identity = identity.with_tenant(tenant.to_str().unwrap()).unwrap();
    }
    context.set_identity(Arc::new(identity)).unwrap();
    next.run(request).await
}

async fn handler_authorize(context: RequestContext) -> Response {
    let Some(identity) = context.identity() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(service) = context.state::<AuthorizationService>() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match service.authorize(&identity, "/business", "POST").await {
        Ok(true) => "handler-allowed".into_response(),
        _ => StatusCode::FORBIDDEN.into_response(),
    }
}

async fn ok() -> &'static str {
    "ok"
}

/// handler 看到的是 axum 解码后的参数，用来对照授权裁决的对象。
async fn echo(Path(value): Path<String>) -> String {
    value
}
