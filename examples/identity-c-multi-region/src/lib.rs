//! 多市场 C 端统一身份示例：双 Realm 独立 Cookie、`IdentityRoutes`、OTP、OAuth、游客转正、30 秒换票与 3 档注销恢复。

#[cfg(test)]
mod tests;

use kxed::config::SecretString;
use kxed::crypto::{AppKey, AppKeyRing};
use kxed::http::extract::Extension;
use kxed::http::middleware::map_request;
use kxed::http::response::{IntoResponse, Json, Response};
use kxed::http::{Router, StatusCode};
use kxed::plugin::{HttpStage, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun};
use kxed::plugins::auth::{OAuthClient, OAuthProviderConfig};
use kxed::plugins::http_client::{HttpClient, HttpClientConfig};
use kxed::plugins::identity::factors::{OAuthClientVerifier, OtpPurpose, SharedOAuthVerifier};
use kxed::plugins::identity::{
    AuditActorStamp, IdentityConfig, IdentityHandle, IdentityPlugin, IdentityRoutes, IdentityRule,
    IdentityType, ReRegistrationPolicy, RealmConfig, ReopenAccountRequest, RiskCtx, ScopeRule,
};
use kxed::prelude::*;
use kxed::serde_json::json;
use std::sync::Arc;

pub const REALM_GLOBAL: &str = "c_global";
pub const REALM_IN: &str = "c_in";

#[derive(Debug, Deserialize)]
struct DemoOtpIssueReq {
    realm_id: String,
    identity_type: IdentityType,
    identifier: String,
    #[serde(default)]
    purpose: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DemoReopenReq {
    realm_id: String,
    identity_type: IdentityType,
    identifier: String,
}

/// 为两个 C 端市场分别挂载标准身份路由与本机演练辅助接口。
#[derive(Default)]
struct MultiRegionRoutesPlugin;

impl Plugin for MultiRegionRoutesPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<IdentityPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let Some(handle) = ctx.app_state().get::<IdentityHandle>() else {
            return Err(PluginError::config("IdentityHandle missing from AppState"));
        };
        let handle = (*handle).clone();
        let global_router = IdentityRoutes::new(handle.clone())
            .realm(REALM_GLOBAL)
            .prefix("/global/auth")
            .build();
        let india_router = IdentityRoutes::new(handle.clone())
            .realm(REALM_IN)
            .prefix("/in/auth")
            .build();
        let mut demo_router = Router::new();
        demo_router
            .route("/demo/otp/issue", post(demo_issue_otp))
            .route("/demo/reopen", post(demo_reopen_account))
            .layer(map_request(move |mut req| {
                let handle = handle.clone();
                async move {
                    req.extensions_mut().insert(handle);
                    req
                }
            }));
        let demo_router = demo_router.into_http().map_err(PluginError::config)?;

        ctx.http_transform(HttpStage::ApplicationHooks, move |group| {
            group
                .merge_main(global_router)
                .merge_main(india_router)
                .merge_main(demo_router)
        })
    }
}

/// 构造双市场 C 端统一身份策略。
pub fn multi_region_identity_config() -> IdentityConfig {
    let mut cfg = IdentityConfig::default();
    cfg.default_realm = REALM_GLOBAL.to_owned();
    cfg.policy.sessions.guest.enabled = true;
    cfg.policy.sessions.web.cookie.secure = false;
    cfg.policy.credentials.otp.enabled = true;
    cfg.policy.credentials.otp.cooldown_secs = 0;
    cfg.policy.credentials.oauth.enabled = true;
    cfg.policy.erasure.default_re_registration =
        ReRegistrationPolicy::ReopenOriginalAfterCooldown { cooldown_days: 0 };

    // 按市场隔离邮箱与手机号，并演示三档删号策略（username=Forbid，email=Reopen，phone=AllowNewAccount）。
    let mut email_rule = IdentityRule::email_default();
    email_rule.scope = ScopeRule::ByRealm;
    email_rule.re_registration =
        Some(ReRegistrationPolicy::ReopenOriginalAfterCooldown { cooldown_days: 0 });
    cfg.policy
        .identity_rules
        .insert("email".to_owned(), email_rule);

    let mut phone_rule = IdentityRule::phone_default();
    phone_rule.scope = ScopeRule::ByRealm;
    phone_rule.re_registration = Some(ReRegistrationPolicy::AllowNewAccount { cooldown_days: 0 });
    cfg.policy
        .identity_rules
        .insert("phone".to_owned(), phone_rule);

    let mut oauth_rule = IdentityRule::email_default();
    oauth_rule.scope = ScopeRule::ByRealm;
    oauth_rule.re_registration = Some(ReRegistrationPolicy::AllowNewAccount { cooldown_days: 0 });
    cfg.policy
        .identity_rules
        .insert("google".to_owned(), oauth_rule);

    for realm in [REALM_GLOBAL, REALM_IN] {
        cfg.policy
            .realms
            .insert(realm.to_owned(), RealmConfig::new(realm));
    }
    cfg
}

/// 用 Google 登录的默认验证器；客户端 id 与密钥换成在 Google 控制台申请到的。
pub fn google_verifier() -> kxed::Result<SharedOAuthVerifier> {
    let http = HttpClient::new(&HttpClientConfig::default())
        .map_err(|err| AppErr::internal(err.to_string()))?;
    let google = OAuthProviderConfig::google(
        "demo-client-id",
        Some(SecretString::from("demo-client-secret")),
        Some("https://www.example.com/oauth/google/callback".to_owned()),
    );
    Ok(Arc::new(
        OAuthClientVerifier::new(OAuthClient::new(http)).with_email_trusted_provider(google),
    ))
}

/// 组装多市场 C 端示例应用。`oauth` 决定回调里的授权码怎么换成外部身份。
pub fn app(loader: ConfigLoader, oauth: SharedOAuthVerifier) -> kxed::Result<App> {
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(17).wrapping_add(23));
    let key = AppKey::from_bytes(&raw_key).map_err(|err| AppErr::internal(err.to_string()))?;
    let keyring = AppKeyRing::new(key, None);
    let identity_cfg = multi_region_identity_config();

    Ok(App::new()
        .config(loader)
        .plugin(
            IdentityPlugin::with_memory()
                .with_config(identity_cfg)
                .with_keyring(keyring)
                .with_oauth_verifier(oauth)
                .without_routes(),
        )
        .plugin(MultiRegionRoutesPlugin))
}

async fn demo_issue_otp(
    Extension(handle): Extension<IdentityHandle>,
    Json(req): Json<DemoOtpIssueReq>,
) -> Response {
    let purpose = match req.purpose.as_deref() {
        Some("reopen") => OtpPurpose::ReopenAccount,
        Some("reset_password") => OtpPurpose::ResetPassword,
        Some("recent_auth") => OtpPurpose::RecentAuth,
        _ => OtpPurpose::Login,
    };
    let risk = RiskCtx {
        realm_id: req.realm_id.clone(),
        ..RiskCtx::default()
    };
    match handle
        .send_otp(
            purpose,
            &req.realm_id,
            &req.identity_type,
            &req.identifier,
            None,
            false,
            &risk,
        )
        .await
    {
        Ok(issued) => (
            StatusCode::OK,
            Json(json!({
                "code": issued.code,
                "expires_at": issued.expires_at,
            })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn demo_reopen_account(
    Extension(handle): Extension<IdentityHandle>,
    Json(req): Json<DemoReopenReq>,
) -> Response {
    let result = handle
        .reopen_erased_account(ReopenAccountRequest {
            realm_id: req.realm_id,
            identity_type: req.identity_type,
            identifier: req.identifier,
            scope_override: None,
            verified_source: "demo_otp".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await;
    match result {
        Ok(user) => (StatusCode::OK, Json(json!({ "user": user.to_view() }))).into_response(),
        Err(err) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}
