//! `AccountApiPlugin` 经真实 HTTP pipeline 的账户流程：注册、登录、两步登录、登出、确认密码与 TOTP 绑定，生命周期见 `lifecycle`。

mod lifecycle;
mod totp;

use crate::auth::{AccountApiPlugin, AuthPlugin};
use crate::seaorm::SeaOrmPlugin;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

fn unique(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{label}-{}-{nanos}", std::process::id())
}

fn harness(file: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", format!("sqlite://{file}?mode=rwc"))
        .config_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                7u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .config_override("auth.password.hash_memory_kib", 8)
        .config_override("auth.password.hash_iterations", 1)
        .config_override("auth.password.hash_parallelism", 1)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
}

struct Api {
    running: RunningPluginHarness,
    router: Router,
    file: PathBuf,
}

impl Api {
    async fn boot(plugin: AccountApiPlugin) -> Self {
        let file = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("account-api")));
        let running = harness(&file.display().to_string())
            .plugin(plugin)
            .boot_http(Router::new(), None)
            .await
            .unwrap();
        let router = running.http().unwrap();
        Self {
            running,
            router,
            file,
        }
    }

    async fn post(&self, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
        self.post_with(path, token, &[], body).await
    }

    async fn post_with(
        &self,
        path: &str,
        token: Option<&str>,
        headers: &[(&str, &str)],
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = Request::post(path).header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    /// 注册并返回 token；注册路由要 `with_registration()`。
    async fn register(&self, name: &str) -> String {
        let (status, body) = self
            .post(
                "/api/auth/register",
                None,
                json!({ "username": name, "password": PASSWORD }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["token"].as_str().unwrap().to_owned()
    }

    async fn finish(mut self) {
        self.running.shutdown().await.unwrap();
        let _ = std::fs::remove_file(self.file);
    }
}

fn plugin() -> AccountApiPlugin {
    AccountApiPlugin::new("/api/auth").with_registration()
}

#[tokio::test]
async fn registration_is_closed_until_enabled() {
    let api = Api::boot(AccountApiPlugin::new("/api/auth")).await;
    let (status, _) = api
        .post(
            "/api/auth/register",
            None,
            json!({ "username": unique("closed"), "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    api.finish().await;

    let api = Api::boot(plugin()).await;
    let name = unique("open");
    let token = api.register(&name).await;
    assert!(!token.is_empty());
    let (status, body) = api
        .post(
            "/api/auth/register",
            None,
            json!({ "username": name.to_uppercase(), "password": PASSWORD }),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::CONFLICT, Some("username_taken"))
    );
    let (status, body) = api
        .post(
            "/api/auth/register",
            None,
            json!({ "username": unique("short"), "password": "short" }),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("password_too_short"))
    );
    api.finish().await;
}

#[tokio::test]
async fn login_and_logout_follow_the_token_lifecycle() {
    let api = Api::boot(plugin()).await;
    let name = unique("login");
    api.register(&name).await;
    let (status, body) = api
        .post(
            "/api/auth/login",
            None,
            json!({ "username": name, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let token = body["token"].as_str().unwrap().to_owned();

    assert_eq!(
        api.post("/api/auth/logout", None, json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        api.post("/api/auth/logout", Some(&token), json!({}))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        api.post("/api/auth/logout", Some(&token), json!({}))
            .await
            .0,
        StatusCode::UNAUTHORIZED,
        "a logged-out token is revoked"
    );
    api.finish().await;
}

/// 用户名存在与否、密码对错都得到同一个 401 body，连续失败后两条路径同样在第 6 次 429。
#[tokio::test]
async fn failures_do_not_reveal_whether_the_username_exists() {
    let api = Api::boot(plugin()).await;
    let known = unique("known");
    api.register(&known).await;
    let ghost = unique("ghost");
    let mut known_trail = Vec::new();
    let mut ghost_trail = Vec::new();
    for _ in 0..6 {
        for (name, trail) in [(&known, &mut known_trail), (&ghost, &mut ghost_trail)] {
            let (status, body) = api
                .post(
                    "/api/auth/login",
                    None,
                    json!({ "username": name, "password": "wrong horse battery" }),
                )
                .await;
            trail.push((status, body["error"].as_str().map(str::to_owned)));
        }
    }
    assert_eq!(known_trail, ghost_trail);
    assert_eq!(
        known_trail[0],
        (
            StatusCode::UNAUTHORIZED,
            Some("invalid_credentials".to_owned())
        )
    );
    assert_eq!(known_trail[5].0, StatusCode::TOO_MANY_REQUESTS);
    api.finish().await;
}

#[tokio::test]
async fn a_changed_password_revokes_issued_tokens() {
    let api = Api::boot(plugin()).await;
    let name = unique("rotate");
    let token = api.register(&name).await;
    let accounts = {
        use crate::auth::AppCtxAuth;
        api.running.app().accounts().unwrap()
    };
    let id = accounts.find_by_username(&name).await.unwrap().unwrap().id;
    accounts
        .set_password(id, "battery staple horse".into())
        .await
        .unwrap();
    assert_eq!(
        api.post("/api/auth/logout", Some(&token), json!({}))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    api.finish().await;
}

#[tokio::test]
async fn a_custom_prefix_and_issuer_move_the_routes_and_the_provisioning_uri() {
    let api = Api::boot(
        AccountApiPlugin::new("/v1/account")
            .with_registration()
            .with_issuer("Books API"),
    )
    .await;
    let (status, body) = api
        .post(
            "/v1/account/register",
            None,
            json!({ "username": unique("moved"), "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["token"].as_str().unwrap().to_owned();
    assert_eq!(
        api.post("/api/auth/login", None, json!({})).await.0,
        StatusCode::UNAUTHORIZED,
        "the default prefix is not mounted and falls under the required policy"
    );
    let (_, body) = api
        .post(
            "/v1/account/confirm-password",
            Some(&token),
            json!({ "password": PASSWORD }),
        )
        .await;
    let confirmation = body["confirmation"].as_str().unwrap();
    let (status, body) = api
        .post_with(
            "/v1/account/totp",
            Some(&token),
            &[("x-password-confirmation", confirmation)],
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["uri"].as_str().unwrap().contains("issuer=Books%20API"));
    api.finish().await;
}
