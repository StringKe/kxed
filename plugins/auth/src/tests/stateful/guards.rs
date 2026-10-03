use crate::{AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions, MemoryAuthStore};
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    routing::get,
    Router,
};
use kxed_core::{Authenticated, ExposeSecret, Guard, GuardName, RequestContext};
use kxed_plugin_session::{Session, SessionPlugin};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

struct Admin;

impl Guard for Admin {
    const NAME: &'static str = "admin";
}

fn guards(context: &RequestContext) -> Arc<AuthGuards> {
    context.state::<AuthGuards>().unwrap()
}

async fn login(context: RequestContext, session: Session, guard: &str, subject: &str) -> String {
    let sessions = guards(&context).get(guard).unwrap().clone();
    let principal = AuthPrincipal::new(subject);
    sessions
        .login(&session, principal, LoginOptions::default())
        .await
        .unwrap();
    "ok".into()
}

async fn who(context: RequestContext) -> String {
    let primary = context.identity().map_or_else(String::new, |identity| {
        format!("{}:{}", identity.guard(), identity.subject())
    });
    let all = context.identities().map_or_else(Vec::new, |set| {
        set.iter()
            .map(|identity| identity.guard().to_string())
            .collect()
    });
    format!("{primary}|{}", all.join(","))
}

fn routes() -> Router {
    Router::new()
        .route(
            "/login/user",
            get(|c: RequestContext, s: Session| login(c, s, "user", "alice")),
        )
        .route(
            "/login/admin",
            get(|c: RequestContext, s: Session| login(c, s, "admin", "root")),
        )
        .route(
            "/logout/admin",
            get(|context: RequestContext, session: Session| async move {
                let sessions = guards(&context).get("admin").unwrap().clone();
                sessions.logout(&session).await.unwrap();
                "ok"
            }),
        )
        .route(
            "/cycle/admin",
            get(|context: RequestContext, session: Session| async move {
                let sessions = guards(&context).get("admin").unwrap().clone();
                sessions.cycle_session(&session).await.unwrap();
                "ok"
            }),
        )
        .route(
            "/login/admin/then-fail",
            get(|c: RequestContext, s: Session| async move {
                login(c, s, "admin", "root").await;
                StatusCode::SERVICE_UNAVAILABLE
            }),
        )
        .route("/who", get(who))
        .route("/admin/who", get(who))
        .route(
            "/admin/only",
            get(|admin: Authenticated<Admin>| async move { admin.subject().to_owned() }),
        )
}

fn plugin() -> AuthPlugin {
    let store = || Arc::new(MemoryAuthStore::new(16).unwrap());
    let admin = AuthGuard::new("admin").unwrap();
    let admin = admin
        .with_store(store(), super::accepting())
        .with_sessions();
    let user = AuthPlugin::new().with_store(store(), super::accepting());
    user.with_sessions().guard(admin)
}

struct Reply {
    status: StatusCode,
    body: String,
    cookie: Option<String>,
}

async fn send(router: &Router, path: &str, cookie: Option<&str>, token: Option<&str>) -> Reply {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let cookie = response.headers().get(header::SET_COOKIE).map(|value| {
        let value = value.to_str().unwrap();
        value.split(';').next().unwrap().to_owned()
    });
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(body.to_vec()).unwrap(),
        cookie,
    }
}

#[tokio::test]
async fn two_guards_share_one_cookie_and_the_path_selects_the_primary_identity() {
    let mut running = super::harness()
        .config_override(
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}]),
        )
        .plugin(SessionPlugin::new())
        .plugin(plugin())
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let first = send(&router, "/login/user", None, None)
        .await
        .cookie
        .unwrap();
    assert_eq!(
        send(&router, "/who", Some(&first), None).await.body,
        "user:alice|user"
    );
    // 第二个 guard 登录会轮换会话 id，已登录的 guard 必须随新 id 一起迁移。
    let second = send(&router, "/login/admin", Some(&first), None)
        .await
        .cookie
        .unwrap();
    assert_ne!(first, second);
    let both = Some(second.as_str());
    assert_eq!(
        send(&router, "/who", both, None).await.body,
        "user:alice|admin,user"
    );
    assert_eq!(
        send(&router, "/admin/who", both, None).await.body,
        "admin:root|admin,user"
    );
    assert_eq!(send(&router, "/admin/only", both, None).await.body, "root");
    assert_eq!(send(&router, "/who", Some(&first), None).await.body, "|");
    let stale = send(&router, "/admin/only", Some(&first), None).await;
    assert_eq!(stale.status, StatusCode::UNAUTHORIZED);

    let all = running.state::<AuthGuards>().unwrap();
    let admin = all.get("admin").unwrap();
    let token = admin
        .issue_token(AuthPrincipal::new("root"), LoginOptions::default())
        .await
        .unwrap();
    let raw = token.token.expose_secret();
    assert!(raw.starts_with("kxt2_admin_"));
    assert_eq!(send(&router, "/who", None, Some(raw)).await.body, "|admin");
    assert_eq!(
        send(&router, "/admin/who", None, Some(raw)).await.body,
        "admin:root|admin"
    );
    let twice = send(&router, "/who", both, Some(raw)).await;
    assert_eq!(twice.status, StatusCode::BAD_REQUEST);
    let forged = raw.replacen("kxt2_admin_", "kxt2_user_", 1);
    let forged = send(&router, "/who", None, Some(&forged)).await;
    assert_eq!(forged.status, StatusCode::UNAUTHORIZED);

    assert_eq!(send(&router, "/logout/admin", both, None).await.body, "ok");
    assert_eq!(
        send(&router, "/who", both, None).await.body,
        "user:alice|user"
    );
    let gone = send(&router, "/admin/only", both, None).await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        send(&router, "/who", both, Some(raw)).await.body,
        "user:alice|user,admin"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cycling_the_cookie_id_keeps_every_guard_signed_in_on_the_new_id_only() {
    let mut running = super::harness()
        .plugin(SessionPlugin::new())
        .plugin(plugin())
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let anonymous = send(&router, "/cycle/admin", None, None).await;
    assert_eq!(anonymous.status, StatusCode::OK);
    assert_eq!(
        send(&router, "/who", anonymous.cookie.as_deref(), None)
            .await
            .body,
        "|"
    );

    let user = send(&router, "/login/user", None, None)
        .await
        .cookie
        .unwrap();
    let cycled = send(&router, "/cycle/admin", Some(&user), None)
        .await
        .cookie
        .unwrap();
    assert_ne!(cycled, user);
    assert_eq!(
        send(&router, "/who", Some(&cycled), None).await.body,
        "user:alice|user"
    );
    assert_eq!(send(&router, "/who", Some(&user), None).await.body, "|");

    let both = send(&router, "/login/admin", Some(&cycled), None)
        .await
        .cookie
        .unwrap();
    let rotated = send(&router, "/cycle/admin", Some(&both), None)
        .await
        .cookie
        .unwrap();
    assert_ne!(rotated, both);
    assert_eq!(
        send(&router, "/who", Some(&rotated), None).await.body,
        "user:alice|admin,user"
    );
    assert_eq!(
        send(&router, "/admin/only", Some(&rotated), None)
            .await
            .body,
        "root"
    );
    assert_eq!(send(&router, "/who", Some(&both), None).await.body, "|");
    let stale = send(&router, "/admin/only", Some(&both), None).await;
    assert_eq!(stale.status, StatusCode::UNAUTHORIZED);
    running.shutdown().await.unwrap();
}

/// 登录轮换后旧 cookie ID 已删除；请求随后以 5xx 结束时新 ID 仍要送达，否则已登录的其他 guard 被连带登出。
#[tokio::test]
async fn a_failed_response_after_a_login_keeps_the_other_guard_signed_in() {
    let mut running = super::harness()
        .plugin(SessionPlugin::new())
        .plugin(plugin())
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let user = send(&router, "/login/user", None, None)
        .await
        .cookie
        .unwrap();
    let failed = send(&router, "/login/admin/then-fail", Some(&user), None).await;
    assert_eq!(failed.status, StatusCode::SERVICE_UNAVAILABLE);
    let rotated = failed.cookie.expect("rotated id delivered");
    assert_ne!(rotated, user);
    assert_eq!(
        send(&router, "/who", Some(&rotated), None).await.body,
        "user:alice|admin,user"
    );
    assert_eq!(send(&router, "/who", Some(&user), None).await.body, "|");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_longest_guard_path_prefix_selects_the_primary_guard() {
    let mut running = super::harness()
        .config_override(
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}, {"prefix": "/admin/public", "guard": "user"}]),
        )
        .plugin(SessionPlugin::new())
        .plugin(plugin())
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    for (path, guard) in [
        ("/admin", "admin"),
        ("/admin/", "admin"),
        ("/admin/users/7", "admin"),
        ("/admin/public", "user"),
        ("/admin/public/login", "user"),
        ("/admin/publicity", "admin"),
        ("/administrator", "user"),
        ("/", "user"),
        ("/%61dmin/users", "admin"),
        ("/admin/%70ublic", "user"),
    ] {
        let resolved = guards.guard_for_path(path).map(GuardName::as_str);
        assert_eq!(resolved, Some(guard), "{path}");
    }
    for ambiguous in ["", "/%2e%2e/admin", "/admin%2fusers", "/admin/%zz"] {
        assert_eq!(guards.guard_for_path(ambiguous), None, "{ambiguous}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn configuration_that_names_an_undeclared_guard_fails_closed() {
    for (path, value) in [
        (
            "auth.guard_paths",
            json!([{"prefix": "/ops", "guard": "ops"}]),
        ),
        (
            "auth.guards",
            json!({"ops": {"stateful": {"max_sessions_per_subject": 2}}}),
        ),
        ("auth.jwt.guard", json!("ops")),
        ("auth.default_guard", json!("system")),
    ] {
        let booted = super::harness()
            .config_override(path, value)
            .plugin(SessionPlugin::new())
            .plugin(plugin())
            .boot()
            .await;
        if let Ok(mut running) = booted {
            running.shutdown().await.unwrap();
            panic!("{path} must fail closed");
        }
    }
}
