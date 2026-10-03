use axum::body::Body;
use axum::http::header::{COOKIE, RETRY_AFTER, SET_COOKIE};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use kxed::plugins::auth::{
    AuthError, AuthFuture, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::authz::AuthorizationPlugin;
use kxed::plugins::session::{Session, SessionPlugin};
use kxed::testing::PluginHarness;
use kxed::RequestContext;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Outage(AtomicBool);

impl AuthSessionValidator for Outage {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            if self.0.load(Ordering::SeqCst) {
                Err(AuthError::Unavailable)
            } else {
                Ok(true)
            }
        })
    }
}

async fn login(context: RequestContext, session: Session) -> &'static str {
    let guards = context.state::<AuthGuards>().unwrap();
    let principal = AuthPrincipal::new("alice");
    let sessions = guards.get("user").unwrap();
    sessions
        .login(&session, principal, LoginOptions::default())
        .await
        .unwrap();
    "ok"
}

async fn send(router: &Router, path: &str, cookie: Option<&str>) -> Response {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let mut router = router.clone();
    let request = request.body(Body::empty()).unwrap();
    let response = tower_service::Service::call(&mut router, request).await;
    response.unwrap()
}

/// 认证存储故障不让已登录用户变成匿名：要求身份的路径回带 `Retry-After` 的 503，
/// 两个 plugin 都声明为公开的路径照常 200，存储恢复后同一 cookie 照常通过。
#[tokio::test]
async fn auth_store_outage_answers_503_on_protected_paths_and_keeps_public_paths() {
    let outage = Arc::new(Outage::default());
    let auth = AuthPlugin::new()
        .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()), outage.clone())
        .with_sessions();
    let policy = json!({"principal": {"kind": "identity", "name": "alice"}, "domain": "*", "object": "/reports", "object_match": "exact", "action": "GET", "effect": "allow"});
    let authorization = json!({"public_paths": ["/login", "/public"], "policies": [policy]});
    let routes = Router::new()
        .route("/login", get(login))
        .route("/public", get(|| async { "public" }))
        .route("/reports", get(|| async { "reports" }));
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.anonymous_paths", ["/login", "/public"])
        .config_override("authorization", authorization)
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(AuthorizationPlugin::new())
        .boot_http(routes, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let login = send(&router, "/login", None).await;
    assert_eq!(login.status(), StatusCode::OK);
    let set_cookie = login.headers()[SET_COOKIE].to_str().unwrap();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let reports = send(&router, "/reports", Some(&cookie)).await;
    assert_eq!(reports.status(), StatusCode::OK);

    outage.0.store(true, Ordering::SeqCst);
    let protected = send(&router, "/reports", Some(&cookie)).await;
    assert_eq!(protected.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(protected.headers()[RETRY_AFTER], "1");
    let public = send(&router, "/public", Some(&cookie)).await;
    assert_eq!(public.status(), StatusCode::OK);
    let anonymous = send(&router, "/reports", None).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    outage.0.store(false, Ordering::SeqCst);
    let recovered = send(&router, "/reports", Some(&cookie)).await;
    assert_eq!(recovered.status(), StatusCode::OK);
    running.shutdown().await.unwrap();
}
