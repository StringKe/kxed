//! `acting_as` 签发的是真实 token：认证层照常校验，撤销后同一客户端回到 401。

use kxed::plugins::auth::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::testing::{config, TestApp};

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(session.principal.subject != "13")
    }
}

async fn me(ctx: AppCtx) -> String {
    ctx.identity()
        .map(|identity| format!("{}:{}", identity.guard().as_str(), identity.subject()))
        .unwrap_or_default()
}

async fn started() -> TestApp {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active);
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active)
        .guard(admin);
    let loader = config()
        .with_override(
            "auth.guard_paths",
            json!([{ "prefix": "/admin", "guard": "admin" }]),
        )
        .unwrap();
    let app = App::new().config(loader).plugin(auth).routes(|router| {
        router.get("/me", me);
        router.get("/admin/me", me);
    });
    TestApp::start(app).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acting_as_passes_authentication_until_the_token_is_revoked() {
    let app = started().await;
    let anonymous = app.get_json("/me").await;
    let user = app.acting_as(AuthPrincipal::new("7")).await;
    let signed_in = user.get("/me").await;
    let forged = app.client().with_token("kxt2_user_forged").get("/me").await;
    let sessions = app
        .require_state::<AuthGuards>()
        .unwrap()
        .get("user")
        .unwrap()
        .clone();
    sessions.revoke("7", RevokeScope::All).await.unwrap();
    let revoked = user.get("/me").await;
    let rejected = sessions
        .issue_token(AuthPrincipal::new("13"), LoginOptions::default())
        .await
        .err();
    app.shutdown().await.unwrap();
    anonymous.assert_status(401);
    signed_in.assert_status(200);
    assert_eq!(signed_in.text(), "user:7");
    forged.assert_status(401);
    revoked.assert_status(401);
    assert_eq!(rejected, Some(AuthError::Unauthorized));
}

/// `acting_as_on` 的 token 属于指定 guard：只在归这个 guard 的路径上被认。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acting_as_on_signs_in_on_the_named_guard() {
    let app = started().await;
    let admin = app.acting_as_on("admin", AuthPrincipal::new("8")).await;
    let on_admin = admin.get("/admin/me").await;
    let on_user = admin.get("/me").await;
    app.shutdown().await.unwrap();
    on_admin.assert_status(200);
    assert_eq!(on_admin.text(), "admin:8");
    on_user.assert_status(401);
}
