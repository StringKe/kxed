//! `session_client` 保存登录设置的 cookie 并补上同源 `Origin`，带 cookie 的写请求因此通过 SecurityPlugin 的同源检查。

use kxed::App;
use kxed::http::RequestContext;
use kxed::http::router::post;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::{Session, SessionPlugin};
use kxed::serde_json::json;
use kxed::testing::{TestApp, config};

struct Anyone;

impl AuthSessionValidator for Anyone {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

async fn login(context: RequestContext, session: Session) -> String {
    let guards = context.state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").unwrap();
    match sessions
        .login(&session, AuthPrincipal::new("7"), LoginOptions::default())
        .await
    {
        Ok(_) => "ok".to_owned(),
        Err(error) => format!("login failed: {error}"),
    }
}

async fn note(context: RequestContext) -> String {
    context
        .identity()
        .map(|identity| identity.subject().to_owned())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_client_keeps_the_cookie_and_passes_the_same_origin_check() {
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Anyone)
        .with_sessions();
    let routes = kxed::http::CoreRouter::new()
        .route("/login", post(login))
        .route("/notes", post(note));
    let loader = config()
        .with_override("auth.anonymous_paths", json!(["/login"]))
        .unwrap();
    let app = App::new()
        .config(loader)
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(SecurityPlugin::new())
        .http_router(routes);
    let app = TestApp::start(app).await.unwrap();
    let browser = app.session_client();
    let before_login = browser.post_json("/notes", &json!({})).await;
    let logged_in = browser.post("/login").await;
    let noted = browser.post_json("/notes", &json!({})).await;
    let cross_site = browser
        .post_json("/notes", &json!({}))
        .header("origin", "http://evil.example")
        .await;
    let other_browser = app.session_client().post_json("/notes", &json!({})).await;
    app.shutdown().await.unwrap();
    before_login.assert_status(401);
    logged_in.assert_status(200);
    assert_eq!(logged_in.text(), "ok");
    noted.assert_status(200);
    assert_eq!(noted.text(), "7");
    cross_site.assert_status(403);
    other_browser.assert_status(401);
}
