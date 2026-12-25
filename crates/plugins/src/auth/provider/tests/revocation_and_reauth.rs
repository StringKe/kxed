use super::support::{DemoSubjectSource, TEST_RSA_PEM, basic_auth, build_harness, send_get};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::crypto::now_unix_secs;
use crate::auth::provider::http::router_with_revocation_path;
use crate::auth::provider::{
    AccessTokenFormat, AuthenticatedSubject, BackchannelLogoutFailure, GRANT_AUTHORIZATION_CODE,
    LogoutDeliveryStatus, MemoryOAuthProviderStore, OAuthProviderConfig, OAuthProviderService,
    OAuthProviderStore, OAuthSubjectSource, SigningKey, SigningKeySet, StaticClientConfig,
    SubjectClaims, SubjectFuture, SubjectRevocationStatus,
};
use crate::http_client::{HttpClient, HttpClientConfig};
use axum::Router;
use axum::body::Body;
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, LOCATION};
use axum::http::{Extensions, HeaderMap, Method, Request, StatusCode};
use axum::routing::post;
use http_body_util::BodyExt;
use kxed_core::SecretString;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::net::TcpListener;
use tower::ServiceExt;
use url::Url;

async fn send_json_raw_auth(
    router: &Router,
    uri: &str,
    auth_header: Option<&str>,
    payload: &Value,
) -> (StatusCode, HeaderMap, String) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(CONTENT_TYPE, "application/json");
    if let Some(auth) = auth_header {
        builder = builder.header(AUTHORIZATION, auth);
    }
    let resp = router
        .clone()
        .oneshot(builder.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn base_provider_config() -> OAuthProviderConfig {
    OAuthProviderConfig {
        enabled: true,
        issuer: "https://idp.example.com".to_owned(),
        clients: vec![StaticClientConfig {
            client_id: "web-app".to_owned(),
            client_name: Some("Web App".to_owned()),
            client_secret: Some(SecretString::from("web-secret")),
            client_secret_env: None,
            redirect_uris: vec!["https://app.example.com/callback".to_owned()],
            post_logout_redirect_uris: vec!["https://app.example.com/logged-out".to_owned()],
            backchannel_logout_uri: None,
            grant_types: vec![GRANT_AUTHORIZATION_CODE.to_owned()],
            response_types: vec!["code".to_owned()],
            allowed_scopes: vec!["openid".to_owned(), "profile".to_owned()],
            skip_consent: true,
            access_token_format: Some(AccessTokenFormat::Jwt),
            audiences: Vec::new(),
        }],
        ..Default::default()
    }
}

struct RichRevocationSource {
    inner: Arc<DemoSubjectSource>,
    watermarks: Mutex<BTreeMap<String, i64>>,
    app_roles: Mutex<BTreeMap<String, Vec<String>>>,
}

impl OAuthSubjectSource for RichRevocationSource {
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

    fn load_revocation_statuses<'a>(
        &'a self,
        subjects: &'a [String],
        client_id: &'a str,
        allowed_scopes: &'a [String],
    ) -> SubjectFuture<'a, BTreeMap<String, SubjectRevocationStatus>> {
        Box::pin(async move {
            let disabled = self.inner.disabled_subjects.lock().clone();
            let watermarks = self.watermarks.lock().clone();
            let roles = self.app_roles.lock().clone();
            let include_roles =
                client_id == "old_tg" || allowed_scopes.iter().any(|s| s == "roles");
            let mut out = BTreeMap::new();
            for sub in subjects {
                let exists = self.inner.claims.lock().contains_key(sub);
                let active = exists && !disabled.iter().any(|d| d == sub);
                out.insert(
                    sub.clone(),
                    SubjectRevocationStatus {
                        active,
                        sso_revoked_before: watermarks.get(sub).copied(),
                        app_roles: include_roles
                            .then(|| roles.get(sub).cloned().unwrap_or_default()),
                        extra: BTreeMap::new(),
                    },
                );
            }
            Ok(out)
        })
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

#[tokio::test]
async fn revocation_status_endpoint_authenticates_batches_and_supports_alias_path() {
    let inner = DemoSubjectSource::with_alice();
    let rich = Arc::new(RichRevocationSource {
        inner: Arc::clone(&inner),
        watermarks: Mutex::new(BTreeMap::from([("emp_1001".to_owned(), 1_760_000_000)])),
        app_roles: Mutex::new(BTreeMap::from([(
            "emp_1001".to_owned(),
            vec!["owner".to_owned()],
        )])),
    });

    let mut cfg = base_provider_config();
    cfg.clients.push(StaticClientConfig {
        client_id: "old_tg".to_owned(),
        client_name: Some("Old TG".to_owned()),
        client_secret: Some(SecretString::from("tg-secret")),
        client_secret_env: None,
        redirect_uris: vec!["https://mgt.example.com/oauth/callback".to_owned()],
        post_logout_redirect_uris: Vec::new(),
        backchannel_logout_uri: None,
        grant_types: vec![GRANT_AUTHORIZATION_CODE.to_owned()],
        response_types: vec!["code".to_owned()],
        allowed_scopes: vec![
            "openid".to_owned(),
            "profile".to_owned(),
            "roles".to_owned(),
        ],
        skip_consent: true,
        access_token_format: None,
        audiences: Vec::new(),
    });
    let keys = SigningKeySet::new(
        SigningKey::from_rsa_pem(Some("rsa-v1".to_owned()), TEST_RSA_PEM).unwrap(),
        Vec::new(),
    )
    .unwrap();
    let store = Arc::new(MemoryOAuthProviderStore::new());
    let service = Arc::new(OAuthProviderService::new(cfg, keys, store, rich).unwrap());
    service.sync_static_clients().await.unwrap();
    let router = router_with_revocation_path(
        Arc::clone(&service),
        Some("/api/internal/oidc/revocation-status"),
    );

    let (st, _, _) = send_json_raw_auth(
        &router,
        "/oauth2/revocation-status",
        None,
        &json!({ "subs": ["emp_1001"] }),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, _, _) = send_json_raw_auth(
        &router,
        "/oauth2/revocation-status",
        Some(&basic_auth("web-app", "wrong-secret")),
        &json!({ "subs": ["emp_1001"] }),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, headers, body) = send_json_raw_auth(
        &router,
        "/api/internal/oidc/revocation-status",
        Some(&basic_auth("web-app", "web-secret")),
        &json!({ "subs": ["emp_1001", "missing_999"] }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        headers.get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["statuses"]["emp_1001"]["active"], true);
    assert_eq!(
        parsed["statuses"]["emp_1001"]["sso_revoked_before"],
        1_760_000_000
    );
    assert!(parsed["statuses"]["emp_1001"].get("app_roles").is_none());
    assert_eq!(parsed["statuses"]["missing_999"]["active"], false);

    let (st, _, body) = send_json_raw_auth(
        &router,
        "/oauth2/revocation-status",
        Some(&basic_auth("old_tg", "tg-secret")),
        &json!({ "subs": ["emp_1001"] }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        parsed["statuses"]["emp_1001"]["app_roles"],
        json!(["owner"])
    );

    let too_many: Vec<String> = (0..101).map(|i| format!("emp_{i}")).collect();
    let (st, _, body) = send_json_raw_auth(
        &router,
        "/oauth2/revocation-status",
        Some(&basic_auth("web-app", "web-secret")),
        &json!({ "subs": too_many }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let err: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(err["error"], "invalid_request");
}

#[tokio::test]
async fn prompt_login_and_max_age_enforce_reauth_and_close_loop_once_reauthenticated() {
    let h = build_harness(None, |_| {}).await;
    let now = now_unix_secs().unwrap();
    let verifier = "reauth-verifier-0123456789abcdefghijklmnopqrstuvwxyz";
    let challenge = pkce_s256_challenge(verifier);
    let cb = "https://app.example.com/callback";

    *h.subjects.active_session.lock() = Some(
        AuthenticatedSubject::new("emp_1001", now - 600)
            .with_sid("sess_old")
            .with_amr(vec!["pwd".to_owned(), "otp".to_owned()]),
    );
    let (st, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid&max_age=60&code_challenge={challenge}&code_challenge_method=S256"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    let loc = headers.get(LOCATION).unwrap().to_str().unwrap();
    assert!(
        loc.starts_with("/account/login?force=1&return_to="),
        "{loc}"
    );

    *h.subjects.active_session.lock() = Some(
        AuthenticatedSubject::new("emp_1001", now)
            .with_sid("sess_fresh")
            .with_amr(vec!["pwd".to_owned(), "otp".to_owned()]),
    );
    let (st, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid&prompt=login&code_challenge={challenge}&code_challenge_method=S256"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("/account/login?force=1&return_to=")
    );

    *h.subjects.active_session.lock() = Some(
        AuthenticatedSubject::new("emp_1001", now - 1)
            .with_sid("sess_reauthed")
            .with_amr(vec!["pwd".to_owned(), "otp".to_owned()])
            .with_reauthenticated(true),
    );
    let (st, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid&prompt=login&max_age=0&code_challenge={challenge}&code_challenge_method=S256"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    let redirected = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap()).unwrap();
    assert_eq!(redirected.as_str().split('?').next(), Some(cb));
    assert!(redirected.query_pairs().any(|(k, _)| k == "code"));
}

#[tokio::test]
async fn backchannel_logout_exhaustion_fires_failure_hook_and_targeted_dispatch() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/always-500",
        post(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
    );
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let failures: Arc<Mutex<Vec<BackchannelLogoutFailure>>> = Arc::new(Mutex::new(Vec::new()));
    let hook_sink = Arc::clone(&failures);

    let mut cfg = base_provider_config();
    cfg.allow_insecure_http = true;
    cfg.clients[0].backchannel_logout_uri = Some(format!("http://{addr}/always-500"));

    let keys = SigningKeySet::new(
        SigningKey::from_rsa_pem(Some("rsa-v1".to_owned()), TEST_RSA_PEM).unwrap(),
        Vec::new(),
    )
    .unwrap();
    let store = Arc::new(MemoryOAuthProviderStore::new());
    let subjects = DemoSubjectSource::with_alice();
    let http = HttpClient::new(&HttpClientConfig::default()).unwrap();
    let service = OAuthProviderService::new(cfg, keys, Arc::clone(&store) as _, subjects)
        .unwrap()
        .with_http_client(http)
        .with_backchannel_failure_hook(Arc::new(move |failure: BackchannelLogoutFailure| {
            hook_sink.lock().push(failure);
        }));
    service.sync_static_clients().await.unwrap();

    assert_eq!(
        service
            .dispatch_backchannel_logout_to_client("nonexistent", "emp_1001", None, Map::new())
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        service
            .dispatch_backchannel_logout_to_client("web-app", "emp_1001", Some("sid-1"), Map::new())
            .await
            .unwrap(),
        1
    );

    for attempt in 1..=5 {
        let delivered = service.process_due_logout_deliveries(16).await.unwrap();
        assert_eq!(delivered, 0);
        let due = store.due_logout_deliveries(i64::MAX, 16).await.unwrap();
        if attempt < 5 {
            assert_eq!(due.len(), 1);
            assert_eq!(due[0].attempts, attempt);
            assert_eq!(due[0].status, LogoutDeliveryStatus::Pending);
            let claimed = store
                .claim_due_logout_deliveries("test-requeue", i64::MAX, i64::MAX, 16)
                .await
                .unwrap();
            assert_eq!(claimed.len(), 1);
            assert!(
                store
                    .update_logout_delivery(
                        &due[0].jti,
                        "test-requeue",
                        LogoutDeliveryStatus::Pending,
                        attempt,
                        0,
                        due[0].last_error.as_deref(),
                    )
                    .await
                    .unwrap()
            );
        } else {
            assert!(due.is_empty());
        }
    }

    let recorded = failures.lock().clone();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].client_id, "web-app");
    assert_eq!(recorded[0].subject, "emp_1001");
    assert_eq!(recorded[0].sid.as_deref(), Some("sid-1"));
    assert_eq!(recorded[0].attempts, 5);
    assert!(recorded[0].last_error.contains("HTTP 500"));

    server.abort();
}
