use super::support::{basic_auth, build_harness, extract_hidden_input, send_form, send_get};
use crate::auth::provider::crypto::hash_secret;
use crate::auth::provider::{
    AccessTokenFormat, ConsentRenderCtx, CreateClientInput, GRANT_AUTHORIZATION_CODE,
    GRANT_CLIENT_CREDENTIALS, GRANT_REFRESH_TOKEN, LogoutConfirmRenderCtx, OAuthClientType,
    OAuthPageRenderer, OAuthPageResponse, OAuthResourceConfig, OAuthResourceVerifier,
    UpdateClientInput,
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kxed_core::http::header::{LOCATION, SET_COOKIE};
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;

fn pkce_pair(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[tokio::test]
async fn client_lifecycle_secret_rotation_and_revocation() {
    let harness = build_harness(None, |_| {}).await;
    let created = harness
        .service
        .create_client(CreateClientInput {
            client_id: Some("console-app".to_owned()),
            client_name: "Console Demo".to_owned(),
            description: Some("Internal CRM".to_owned()),
            logo_uri: Some("https://cdn.example.com/logo.png".to_owned()),
            client_uri: Some("https://crm.example.com".to_owned()),
            policy_uri: Some("https://crm.example.com/privacy".to_owned()),
            client_type: OAuthClientType::Confidential,
            grant_types: vec![
                GRANT_AUTHORIZATION_CODE.to_owned(),
                GRANT_REFRESH_TOKEN.to_owned(),
                GRANT_CLIENT_CREDENTIALS.to_owned(),
            ],
            redirect_uris: vec!["https://crm.example.com/cb".to_owned()],
            post_logout_redirect_uris: vec!["https://crm.example.com/logout".to_owned()],
            backchannel_logout_uri: Some("https://crm.example.com/bcl".to_owned()),
            allowed_scopes: vec![
                "openid".to_owned(),
                "profile".to_owned(),
                "offline_access".to_owned(),
            ],
            allowed_claims: vec!["name".to_owned(), "preferred_username".to_owned()],
            allowed_app_roles: vec!["crm:admin".to_owned()],
            audiences: vec!["https://api.example.com/mcp".to_owned()],
            skip_consent: false,
            access_token_format: Some(AccessTokenFormat::Opaque),
            initial_secret_override: None,
        })
        .await
        .expect("create client");
    let secret_v1 = created.client_secret.clone().expect("secret returned once");
    let secret_v1_id = created.secret_id.clone().expect("secret id");
    assert_eq!(created.client.secrets.len(), 1);
    assert_eq!(
        created.client.secrets[0].secret_hash,
        hash_secret(&secret_v1)
    );

    // 校验禁止通配符 URI
    let wildcard = harness
        .service
        .create_client(CreateClientInput {
            client_name: "Bad Wildcard".to_owned(),
            client_type: OAuthClientType::Public,
            grant_types: vec![GRANT_AUTHORIZATION_CODE.to_owned()],
            redirect_uris: vec!["https://*.example.com/cb".to_owned()],
            ..Default::default()
        })
        .await;
    assert!(wildcard.is_err());

    // 走一次完整的授权码 + PKCE + 同意页流程，验证展示元数据与 allowed_claims 裁剪
    let verifier = "console-pkce-verifier-012345678901234567890123456789";
    let challenge = pkce_pair(verifier);
    let auth_uri = format!(
        "/oauth2/authorize?response_type=code&client_id=console-app&redirect_uri=https%3A%2F%2Fcrm.example.com%2Fcb&scope=openid%20profile%20offline_access&code_challenge={challenge}&code_challenge_method=S256&state=s1"
    );
    let (status, _, consent_html) = send_get(&harness.router, &auth_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(consent_html.contains("Internal CRM"));
    assert!(consent_html.contains("https://crm.example.com/privacy"));
    let csrf = extract_hidden_input(&consent_html, "csrf_token");
    let (status, headers, _) = send_form(
        &harness.router,
        "/oauth2/consent",
        None,
        &[("csrf_token", &csrf), ("decision", "approve")],
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let loc = headers.get(LOCATION).unwrap().to_str().unwrap();
    let parsed = url::Url::parse(loc).unwrap();
    let code = parsed
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();

    let (status, _, body) = send_form(
        &harness.router,
        "/oauth2/token",
        Some(&basic_auth("console-app", &secret_v1)),
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", "https://crm.example.com/cb"),
            ("code_verifier", verifier),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "token body: {body}");
    let tok_json: Value = serde_json::from_str(&body).unwrap();
    let access_token = tok_json["access_token"].as_str().unwrap().to_owned();
    let refresh_token = tok_json["refresh_token"].as_str().unwrap().to_owned();

    // 验证 last_used_at 已记录
    let refreshed_client = harness
        .service
        .reload_client("console-app")
        .await
        .unwrap()
        .unwrap();
    assert!(refreshed_client.last_used_at.is_some());
    assert!(refreshed_client.secrets[0].last_used_at.is_some());

    // UserInfo 仅返回 allowed_claims（不含 email/employee_no）
    let (status, _, ui_body) =
        send_get(&harness.router, "/oauth2/userinfo", Some(&access_token)).await;
    assert_eq!(status, StatusCode::OK);
    let ui_json: Value = serde_json::from_str(&ui_body).unwrap();
    assert_eq!(ui_json["name"], "Alice Chen");
    assert!(ui_json.get("employee_no").is_none());

    // 轮换密钥（宽限期 3600s）：旧密钥与新密钥均可用于认证
    let rotated = harness
        .service
        .rotate_client_secret("console-app", 3600)
        .await
        .expect("rotate secret");
    let secret_v2 = rotated.client_secret.clone();
    assert_ne!(secret_v1, secret_v2);
    assert!(rotated.previous_expires_at.is_some());
    let (s_old, _, _) = send_form(
        &harness.router,
        "/oauth2/token",
        Some(&basic_auth("console-app", &secret_v1)),
        &[("grant_type", "client_credentials"), ("scope", "profile")],
    )
    .await;
    assert_eq!(s_old, StatusCode::OK);
    let (s_new, _, _) = send_form(
        &harness.router,
        "/oauth2/token",
        Some(&basic_auth("console-app", &secret_v2)),
        &[("grant_type", "client_credentials"), ("scope", "profile")],
    )
    .await;
    assert_eq!(s_new, StatusCode::OK);

    // 提前吊销旧密钥后，旧密钥立刻 401，新密钥仍可用；且禁止吊销最后一把有效密钥
    harness
        .service
        .revoke_client_secret("console-app", &secret_v1_id)
        .await
        .expect("revoke old secret");
    let (s_old_after, _, _) = send_form(
        &harness.router,
        "/oauth2/token",
        Some(&basic_auth("console-app", &secret_v1)),
        &[("grant_type", "client_credentials"), ("scope", "profile")],
    )
    .await;
    assert_eq!(s_old_after, StatusCode::UNAUTHORIZED);
    let revoke_last = harness
        .service
        .revoke_client_secret("console-app", &rotated.secret_id)
        .await;
    assert!(revoke_last.is_err());

    // 单员工授权吊销：吊销令牌、同意并入队 Back-Channel Logout
    let revoke_res = harness
        .service
        .revoke_client_subject_grants("console-app", "emp_1001", Map::new())
        .await
        .expect("revoke subject grant");
    assert!(revoke_res.revoked_tokens >= 2);
    assert_eq!(revoke_res.revoked_consents, 1);
    assert_eq!(revoke_res.logout_enqueued, 1);

    let (ui_after, _, _) = send_get(&harness.router, "/oauth2/userinfo", Some(&access_token)).await;
    assert_eq!(ui_after, StatusCode::UNAUTHORIZED);
    let (rf_after, _, _) = send_form(
        &harness.router,
        "/oauth2/token",
        Some(&basic_auth("console-app", &secret_v2)),
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh_token),
        ],
    )
    .await;
    assert_eq!(rf_after, StatusCode::BAD_REQUEST);

    // 停用客户端：已签发令牌立即在 UserInfo / Introspect / ResourceVerifier 失效
    let (s_cc, _, cc_body) = send_form(
        &harness.router,
        "/oauth2/token",
        Some(&basic_auth("console-app", &secret_v2)),
        &[("grant_type", "client_credentials"), ("scope", "profile")],
    )
    .await;
    assert_eq!(s_cc, StatusCode::OK);
    let cc_token = serde_json::from_str::<Value>(&cc_body).unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let verifier_svc = OAuthResourceVerifier::from_service(
        &harness.service,
        OAuthResourceConfig::new("https://idp.example.com", "https://api.example.com/mcp"),
    );
    assert!(verifier_svc.verify_bearer(&cc_token).await.is_ok());

    let (disabled, revoked_cnt, _) = harness
        .service
        .set_client_active("console-app", false, Map::new())
        .await
        .expect("disable client");
    assert!(!disabled.is_active);
    assert!(revoked_cnt >= 1);
    assert!(verifier_svc.verify_bearer(&cc_token).await.is_err());

    let (intro_s, _, intro_body) = send_form(
        &harness.router,
        "/oauth2/introspect",
        Some(&basic_auth("web-app", "web-secret")),
        &[("token", &cc_token)],
    )
    .await;
    assert_eq!(intro_s, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&intro_body).unwrap()["active"],
        Value::Bool(false)
    );

    // 重新启用并更新客户端名称，热生效
    harness
        .service
        .set_client_active("console-app", true, Map::new())
        .await
        .unwrap();
    let updated = harness
        .service
        .update_client(
            "console-app",
            UpdateClientInput {
                client_name: "Console Renamed".to_owned(),
                client_type: OAuthClientType::Confidential,
                grant_types: vec![GRANT_AUTHORIZATION_CODE.to_owned()],
                redirect_uris: vec!["https://crm.example.com/cb2".to_owned()],
                allowed_scopes: vec!["openid".to_owned()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.client_name, "Console Renamed");
    let origins = harness.service.active_redirect_origins().await.unwrap();
    assert!(origins.iter().any(|o| o == "https://crm.example.com"));
}

struct CustomRenderer;

impl OAuthPageRenderer for CustomRenderer {
    fn render_consent(&self, ctx: &ConsentRenderCtx<'_>) -> OAuthPageResponse {
        OAuthPageResponse::html(format!("CUSTOM-CONSENT:{}", ctx.prompt.client_name)).with_header(
            SET_COOKIE,
            HeaderValue::from_static("gw_hub_locale=en-US; Path=/"),
        )
    }

    fn render_logout_confirm(&self, _ctx: &LogoutConfirmRenderCtx<'_>) -> OAuthPageResponse {
        OAuthPageResponse::html("CUSTOM-LOGOUT-CONFIRM")
    }

    fn render_logged_out(&self, _headers: &HeaderMap, _raw_uri: &str) -> OAuthPageResponse {
        OAuthPageResponse::html("CUSTOM-LOGGED-OUT")
    }

    fn render_error(
        &self,
        _headers: &HeaderMap,
        _raw_uri: &str,
        code: &str,
        _description: &str,
    ) -> OAuthPageResponse {
        OAuthPageResponse::html(format!("CUSTOM-ERR:{code}"))
    }
}

#[tokio::test]
async fn custom_page_renderer_sets_html_and_headers() {
    let harness = build_harness(None, |_| {}).await;
    let service = Arc::new(
        harness
            .service
            .as_ref()
            .clone()
            .with_page_renderer(Arc::new(CustomRenderer)),
    );
    let router = crate::auth::provider::oauth_provider_router(service);
    let challenge = pkce_pair("renderer-pkce-verifier-012345678901234567890123456789");
    let uri = format!(
        "/oauth2/authorize?response_type=code&client_id=consent-app&redirect_uri=https%3A%2F%2Fthird.example.com%2Fcb&scope=openid&code_challenge={challenge}&code_challenge_method=S256"
    );
    let (status, headers, body) = send_get(&router, &uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "CUSTOM-CONSENT:Third Party App");
    assert_eq!(
        headers.get(SET_COOKIE).unwrap().to_str().unwrap(),
        "gw_hub_locale=en-US; Path=/"
    );
}
