use crate::{AuthorizationPlugin, AuthorizationService};
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderName, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::access::{AccessError, AccessFuture, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::plugin::{
    AppState, HttpStage, Plugin, PluginDependencies, PluginFuture, PluginManager, PluginReady,
    PluginStart, PublicHttpGraphs, SealedHttpPipeline,
};
use kxed_core::{ConfigLoader, ConfigRepository, GuardName, Identity, RequestContext};
use kxed_plugin_auth::AuthCapability;
use serde_json::json;
use std::sync::{Arc, Mutex};

const SUBJECT: HeaderName = HeaderName::from_static("x-test-subject");
const TENANT: HeaderName = HeaderName::from_static("x-test-tenant");
pub(super) const GUARD: HeaderName = HeaderName::from_static("x-test-guard");
type Pipeline = Arc<Mutex<Option<SealedHttpPipeline>>>;

pub(super) struct Harness {
    pub http: Router,
    pub websocket: Router,
    pub manager: PluginManager,
}

pub(super) struct TestAuthentication;

impl Plugin for TestAuthentication {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<AuthCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let mut access = GuardAccessRegistry::new();
            access.register(GuardName::new("admin").unwrap(), Arc::new(AdminAccess));
            ctx.provide(access)?;
            ctx.http_transform(HttpStage::Authentication, |graphs| {
                graphs.layer_all(axum::middleware::from_fn(authenticate))
            })
        })
    }
}

/// admin guard 的角色权限：1 有 ops 角色与 report.view，2 有 report.*，3 的来源故障，ops 有同名角色。
pub(super) struct AdminAccess;

impl GuardAccess for AdminAccess {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
        Box::pin(async move {
            match identity.subject() {
                "1" => Ok(Grants::new(["ops"], ["report.view"]).unwrap()),
                "2" => Ok(Grants::new(Vec::<&str>::new(), ["report.*"]).unwrap()),
                "3" => Err(AccessError::Unavailable),
                "ops" => Ok(Grants::new(["ops"], Vec::<&str>::new()).unwrap()),
                _ => Ok(Grants::default()),
            }
        })
    }
}

struct SealPipeline(Pipeline);

impl Plugin for SealPipeline {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<AuthorizationPlugin>();
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
            Ok(())
        })
    }
}

pub(super) fn repository() -> ConfigRepository {
    ConfigLoader::testing()
        .with_override(
            "authorization",
            json!({
                "cache_capacity": 128,
                "public_paths": ["/public", "/files"],
                "protected_paths": ["/public/private", "/files/private"],
                "policies": [
                    policy("identity", "alice", "tenant-a", "/direct", "exact", "GET", "allow"),
                    policy("identity", "alice", "tenant-a", "/api", "prefix", "GET", "allow"),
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
            }),
        )
        .unwrap()
        .load()
        .unwrap()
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

fn admin(mut policy: serde_json::Value) -> serde_json::Value {
    policy["guard"] = json!("admin");
    policy
}

pub(super) async fn boot(repository: ConfigRepository) -> Harness {
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(AuthorizationPlugin::new()).unwrap();
    manager.register(SealPipeline(pipeline.clone())).unwrap();
    manager.register(TestAuthentication).unwrap();
    manager.boot().await.unwrap();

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
        .route("/docs/{*rest}", get(echo))
        .route("/api/{id}", get(echo))
        .route("/secret/{id}", get(echo));
    let websocket = Router::new().route("/socket", get(ok));
    let sealed = pipeline.lock().unwrap().take().unwrap();
    let (http, websocket) = sealed
        .apply(PublicHttpGraphs::new(main, Some(websocket)))
        .into_parts();
    let state = manager.app_state();
    let layer = axum::middleware::from_fn_with_state(state, request_context);
    Harness {
        http: http.layer(layer.clone()),
        websocket: websocket.unwrap().layer(layer),
        manager,
    }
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

async fn request_context(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    request
        .extensions_mut()
        .insert(RequestContext::new("test", state));
    next.run(request).await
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
