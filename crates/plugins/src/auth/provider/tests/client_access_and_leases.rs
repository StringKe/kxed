use super::support::{
    DemoSubjectSource, RecordingAuditSink, TEST_RSA_PEM, basic_auth, build_harness,
    extract_hidden_input, generate_p256_pkcs8_pem, send_form, send_get,
};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::crypto::now_unix_secs;
use crate::auth::provider::{
    AuthenticatedSubject, ClientAccessDecision, GRANT_AUTHORIZATION_CODE, GRANT_DEVICE_CODE,
    LogoutDeliveryJob, LogoutDeliveryStatus, MemoryOAuthProviderStore, OAuthAuditKind,
    OAuthAuditSink, OAuthErrorCode, OAuthProviderConfig, OAuthProviderPlugin, OAuthProviderService,
    OAuthProviderStore, OAuthSubjectSource, PROTECTED_RESOURCE_METADATA_PATH,
    ProtectedResourceMetadata, SigningKey, SigningKeySet, StaticClientConfig, StoredAuthCode,
    SubjectClaims, SubjectFuture, SubjectRevocationStatus, bearer_www_authenticate_header,
    oauth_provider_router, protected_resource_metadata_router,
};
use axum::http::header::LOCATION;
use axum::http::{Extensions, HeaderMap, StatusCode};
use kxed_core::ConfigLoader;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use url::Url;

struct GatedSubjectSource {
    inner: Arc<DemoSubjectSource>,
    decision: Mutex<ClientAccessDecision>,
}

impl OAuthSubjectSource for GatedSubjectSource {
    fn resolve_session<'a>(
        &'a self,
        headers: &'a HeaderMap,
        extensions: &'a Extensions,
    ) -> SubjectFuture<'a, Option<AuthenticatedSubject>> {
        self.inner.resolve_session(headers, extensions)
    }

    fn login_redirect_url(&self, authorize_return_to: &str, force_login: bool) -> String {
        self.inner
            .login_redirect_url(authorize_return_to, force_login)
    }

    fn load_subject_claims<'a>(
        &'a self,
        subject: &'a str,
        scopes: &'a [String],
        client_id: &'a str,
    ) -> SubjectFuture<'a, Option<SubjectClaims>> {
        self.inner.load_subject_claims(subject, scopes, client_id)
    }

    fn check_client_access<'a>(
        &'a self,
        _subject: &'a AuthenticatedSubject,
        _client_id: &'a str,
        _scopes: &'a [String],
    ) -> SubjectFuture<'a, ClientAccessDecision> {
        let decision = self.decision.lock().clone();
        Box::pin(async move { Ok(decision) })
    }

    fn end_local_session<'a>(
        &'a self,
        headers: &'a HeaderMap,
        extensions: &'a Extensions,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> SubjectFuture<'a, crate::auth::provider::LogoutOutcome> {
        self.inner
            .end_local_session(headers, extensions, subject, sid)
    }
}

async fn gated_service(
    decision: ClientAccessDecision,
) -> (
    Arc<GatedSubjectSource>,
    Arc<RecordingAuditSink>,
    axum::Router,
) {
    let subjects = Arc::new(GatedSubjectSource {
        inner: DemoSubjectSource::with_alice(),
        decision: Mutex::new(decision),
    });
    let audit = Arc::new(RecordingAuditSink::default());
    let cfg = OAuthProviderConfig {
        enabled: true,
        issuer: "https://idp.example.com".to_owned(),
        clients: vec![
            StaticClientConfig {
                client_id: "web-app".to_owned(),
                client_name: Some("Web App".to_owned()),
                client_secret: Some(kxed_core::SecretString::from("web-secret")),
                client_secret_env: None,
                redirect_uris: vec!["https://app.example.com/callback".to_owned()],
                post_logout_redirect_uris: Vec::new(),
                backchannel_logout_uri: None,
                grant_types: vec![
                    GRANT_AUTHORIZATION_CODE.to_owned(),
                    GRANT_DEVICE_CODE.to_owned(),
                ],
                response_types: vec!["code".to_owned()],
                allowed_scopes: vec!["openid".to_owned(), "profile".to_owned()],
                skip_consent: true,
                access_token_format: None,
                audiences: Vec::new(),
            },
            StaticClientConfig {
                client_id: "consent-app".to_owned(),
                client_name: Some("Consent App".to_owned()),
                client_secret: Some(kxed_core::SecretString::from("consent-secret")),
                client_secret_env: None,
                redirect_uris: vec!["https://third.example.com/cb".to_owned()],
                post_logout_redirect_uris: Vec::new(),
                backchannel_logout_uri: None,
                grant_types: vec![GRANT_AUTHORIZATION_CODE.to_owned()],
                response_types: vec!["code".to_owned()],
                allowed_scopes: vec!["openid".to_owned(), "profile".to_owned()],
                skip_consent: false,
                access_token_format: None,
                audiences: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let keys = SigningKeySet::new(
        SigningKey::from_rsa_pem(Some("rsa-v1".to_owned()), TEST_RSA_PEM).unwrap(),
        Vec::new(),
    )
    .unwrap();
    let svc = Arc::new(
        OAuthProviderService::new(
            cfg,
            keys,
            Arc::new(MemoryOAuthProviderStore::new()),
            Arc::clone(&subjects) as Arc<dyn OAuthSubjectSource>,
        )
        .unwrap()
        .with_audit_sink(Arc::clone(&audit) as Arc<dyn OAuthAuditSink>),
    );
    svc.sync_static_clients().await.unwrap();
    let router = oauth_provider_router(svc);
    (subjects, audit, router)
}

#[tokio::test]
async fn check_client_access_blocks_authorize_consent_and_device_with_audit() {
    let verifier = "gated-pkce-verifier-0123456789abcdefghijklmnopqrstuv";
    let challenge = pkce_s256_challenge(verifier);

    // 1. authorize 入口：direct_error=false 重定向回客户端，direct_error=true 直接展示错误页
    let (subjects, audit, router) =
        gated_service(ClientAccessDecision::deny_redirect("无权访问此应用")).await;
    let cb = "https://app.example.com/callback";
    let (st, headers, _) = send_get(
        &router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&state=s1&scope=openid&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    let url = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap()).unwrap();
    let query: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(
        query.get("error").map(String::as_str),
        Some("access_denied")
    );
    assert_eq!(
        query.get("error_description").map(String::as_str),
        Some("无权访问此应用")
    );
    assert_eq!(query.get("state").map(String::as_str), Some("s1"));

    *subjects.decision.lock() = ClientAccessDecision::deny_direct("仅限财务组访问");
    let (st, _, html) = send_get(
        &router,
        &format!("/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(html.contains("access_denied"));
    assert!(html.contains("仅限财务组访问"));

    // 2. consent 入口：进入同意页时放行，提交 approve 时被动态拒绝
    *subjects.decision.lock() = ClientAccessDecision::Allow;
    let cb2 = "https://third.example.com/cb";
    let (st, _, html) = send_get(
        &router,
        &format!("/oauth2/authorize?response_type=code&client_id=consent-app&redirect_uri={cb2}&scope=openid&code_challenge={challenge}&code_challenge_method=S256"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let csrf = extract_hidden_input(&html, "csrf_token");
    *subjects.decision.lock() = ClientAccessDecision::deny_direct("权限刚被回收");
    let (st, _, html) = send_form(
        &router,
        "/oauth2/consent",
        None,
        &[("csrf_token", &csrf), ("decision", "approve")],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(html.contains("权限刚被回收"));

    // 3. device 入口：批准设备码时被拒绝，写 DeviceDenied 审计且设备轮询立返 access_denied
    let (st, _, body) = send_form(
        &router,
        "/oauth2/device_authorization",
        Some(&basic_auth("web-app", "web-secret")),
        &[("scope", "openid")],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let dev_resp: Value = serde_json::from_str(&body).unwrap();
    let device_code = dev_resp["device_code"].as_str().unwrap();
    let user_code = dev_resp["user_code"].as_str().unwrap();
    let (st, _, html) = send_get(&router, "/oauth2/device", None).await;
    assert_eq!(st, StatusCode::OK);
    let dev_csrf = extract_hidden_input(&html, "csrf_token");

    *subjects.decision.lock() = ClientAccessDecision::deny_direct("禁止在终端登录该应用");
    let (st, _, body) = send_form(
        &router,
        "/oauth2/device",
        None,
        &[
            ("csrf_token", &dev_csrf),
            ("user_code", user_code),
            ("decision", "approve"),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "access_denied"
    );

    let (st, _, body) = send_form(
        &router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", GRANT_DEVICE_CODE),
            ("device_code", device_code),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "access_denied"
    );

    let events = audit.events.lock().clone();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == OAuthAuditKind::AuthorizeDenied
                && e.metadata.get("reason") == Some(&json!("client_access_denied")))
            .count(),
        3
    );
    assert!(events.iter().any(|e| e.kind == OAuthAuditKind::DeviceDenied
        && e.metadata.get("reason") == Some(&json!("client_access_denied"))));
}

#[tokio::test]
async fn revocation_status_extra_and_rfc9728_helpers_and_app_err_404() {
    let mut status = SubjectRevocationStatus {
        active: true,
        sso_revoked_before: Some(1_700_000_000),
        app_roles: None,
        extra: BTreeMap::new(),
    };
    let plain = serde_json::to_value(&status).unwrap();
    assert!(plain.get("extra").is_none());
    status.extra.insert("dept".to_owned(), json!("finance"));
    let enriched = serde_json::to_value(&status).unwrap();
    assert_eq!(enriched["dept"], "finance");
    let roundtrip: SubjectRevocationStatus = serde_json::from_value(enriched).unwrap();
    assert_eq!(roundtrip.extra.get("dept"), Some(&json!("finance")));

    let meta =
        ProtectedResourceMetadata::new("https://mcp.example.com", ["https://idp.example.com/"])
            .with_scopes_supported(["mcp:read"])
            .with_resource_documentation("https://docs.example.com/mcp");
    assert_eq!(
        ProtectedResourceMetadata::well_known_uri("https://mcp.example.com/"),
        "https://mcp.example.com/.well-known/oauth-protected-resource"
    );
    let r = protected_resource_metadata_router(meta);
    let (st, _, body) = send_get(&r, PROTECTED_RESOURCE_METADATA_PATH, None).await;
    assert_eq!(st, StatusCode::OK);
    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        parsed["authorization_servers"],
        json!(["https://idp.example.com"])
    );

    let www = bearer_www_authenticate_header(
        Some(OAuthErrorCode::InvalidToken),
        Some("expired"),
        Some("https://mcp.example.com/.well-known/oauth-protected-resource"),
        Some("mcp:read"),
    );
    assert!(www.contains("error=\"invalid_token\""));
    assert!(www.contains("scope=\"mcp:read\""));
    assert!(www.contains(
        "resource_metadata=\"https://mcp.example.com/.well-known/oauth-protected-resource\""
    ));

    // 关闭 protected_resource 时返回统一 AppErr 404 JSON，不再返裸空体 404
    let h = build_harness(None, |cfg| cfg.protected_resource.enabled = false).await;
    let (st, _, body) = send_get(&h.router, PROTECTED_RESOURCE_METADATA_PATH, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let _ = body;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sql_logout_lease_prevents_duplicate_delivery_and_batch_purge_limits_rows() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let store = crate::auth::provider::SqlOAuthProviderStore::new(db);
    store.ensure_schema().await.unwrap();

    let now = now_unix_secs().unwrap();
    for idx in 0..2 {
        store
            .enqueue_logout_delivery(LogoutDeliveryJob {
                jti: format!("jti-lease-{idx}"),
                client_id: "web-app".to_owned(),
                backchannel_logout_uri: "https://app.example.com/logout".to_owned(),
                subject: "emp_1".to_owned(),
                sid: None,
                extra_claims: Map::new(),
                status: LogoutDeliveryStatus::Pending,
                attempts: 0,
                next_attempt_at: now - 5,
                last_error: None,
            })
            .await
            .unwrap();
    }

    // 实例 A 认领全部 2 条后，租约有效期内实例 B 认领必为空
    let claimed_a = store
        .claim_due_logout_deliveries("node-a", now, now + 60, 10)
        .await
        .unwrap();
    assert_eq!(claimed_a.len(), 2);
    let claimed_b = store
        .claim_due_logout_deliveries("node-b", now + 10, now + 70, 10)
        .await
        .unwrap();
    assert!(claimed_b.is_empty());

    // 租约到期后实例 B 才可接管未完成的任务；期间过期的 A 尝试回写必须被拒绝且不破坏 B 租约；
    // B 标记 Delivered 后，迟到的 A 再尝试回写 Pending 也必须失效，不会造成重复投递。
    let reclaimed = store
        .claim_due_logout_deliveries("node-b", now + 65, now + 125, 10)
        .await
        .unwrap();
    assert_eq!(reclaimed.len(), 2);
    for job in &reclaimed {
        let jti = job.jti.as_str();
        let (p, d) = (
            LogoutDeliveryStatus::Pending,
            LogoutDeliveryStatus::Delivered,
        );
        assert!(
            !store
                .update_logout_delivery(jti, "node-a", p, 1, now + 70, Some("stale"))
                .await
                .unwrap()
        );
        assert!(
            store
                .update_logout_delivery(jti, "node-b", d, 1, now + 66, None)
                .await
                .unwrap()
        );
        assert!(
            !store
                .update_logout_delivery(jti, "node-a", p, 1, now + 70, Some("late"))
                .await
                .unwrap()
        );
    }
    assert!(
        store
            .claim_due_logout_deliveries("node-c", now + 200, now + 260, 10)
            .await
            .unwrap()
            .is_empty()
    );

    // 分批清理：插入 7 条过期与 1 条未过期 auth_code，按 batch_limit=3 分批删
    for idx in 0..7 {
        store
            .save_auth_code(StoredAuthCode {
                code_hash: format!("expired_hash_{idx}"),
                grant_id: format!("g_{idx}"),
                client_id: "web-app".to_owned(),
                subject: "emp_1".to_owned(),
                sid: None,
                redirect_uri: "https://app.example.com/cb".to_owned(),
                scope: "openid".to_owned(),
                code_challenge: "c".to_owned(),
                code_challenge_method: "S256".to_owned(),
                nonce: None,
                auth_time: now - 1000,
                acr: None,
                amr: Vec::new(),
                tenant: None,
                expires_at: now - 500,
                consumed_at: None,
            })
            .await
            .unwrap();
    }
    store
        .save_auth_code(StoredAuthCode {
            code_hash: "live_hash".to_owned(),
            grant_id: "g_live".to_owned(),
            client_id: "web-app".to_owned(),
            subject: "emp_1".to_owned(),
            sid: None,
            redirect_uri: "https://app.example.com/cb".to_owned(),
            scope: "openid".to_owned(),
            code_challenge: "c".to_owned(),
            code_challenge_method: "S256".to_owned(),
            nonce: None,
            auth_time: now,
            acr: None,
            amr: Vec::new(),
            tenant: None,
            expires_at: now + 600,
            consumed_at: None,
        })
        .await
        .unwrap();

    assert_eq!(store.purge_expired_batch(now, 3).await.unwrap(), 3);
    assert_eq!(store.purge_expired_batch(now, 3).await.unwrap(), 3);
    assert_eq!(store.purge_expired_batch(now, 3).await.unwrap(), 1);
    assert_eq!(store.purge_expired_batch(now, 3).await.unwrap(), 0);
}

#[tokio::test]
async fn plugin_registered_before_auth_still_publishes_anonymous_paths_and_checks_backend() {
    // backend=database 未注册 SeaOrmPlugin 时 check_type_config 必须立即失败
    let db_cfg = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.backend", "sql")
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(db_cfg, Vec::new());
    assert!(OAuthProviderPlugin::check_type_config(&probe).is_err());

    // OAuthProviderPlugin 故意排在 AuthPlugin 之前注册，build() 仍须排在 AuthPlugin 后并登记透传路径
    let pem = generate_p256_pkcs8_pem();
    let key = SigningKey::from_ec_p256_pem(Some("ec-ord".into()), &pem).unwrap();
    let keys = SigningKeySet::new(key, vec![]).unwrap();
    let mut running = PluginHarness::new()
        .config_override("auth.default_policy", "required")
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "https://idp.example.com"
            }),
        )
        .plugin(OAuthProviderPlugin::new(DemoSubjectSource::default()).with_signing_keys(keys))
        .plugin(crate::auth::AuthPlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let (st, _, _) = send_get(&http, "/.well-known/jwks.json", Some("foreign-bearer")).await;
    assert_eq!(st, StatusCode::OK);
    running.shutdown().await.unwrap();
}
