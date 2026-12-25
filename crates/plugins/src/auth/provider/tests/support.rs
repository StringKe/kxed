use crate::auth::provider::crypto::now_unix_secs;
use crate::auth::provider::{
    AccessTokenFormat, AuthenticatedSubject, DynamicRegistrationConfig, GRANT_AUTHORIZATION_CODE,
    GRANT_CLIENT_CREDENTIALS, GRANT_DEVICE_CODE, GRANT_REFRESH_TOKEN, LogoutOutcome,
    MemoryOAuthProviderStore, OAuthAuditEvent, OAuthAuditSink, OAuthProviderConfig,
    OAuthProviderService, OAuthProviderStore, OAuthSubjectSource, ProtectedResourceConfig,
    SigningKey, SigningKeySet, StaticClientConfig, SubjectClaims, SubjectFuture,
    oauth_provider_router,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http_body_util::BodyExt;
use kxed_core::SecretString;
use kxed_core::http::header::{AUTHORIZATION, CONTENT_TYPE, SET_COOKIE};
use kxed_core::http::{
    Body, Extensions, HeaderMap, HeaderValue, Method, Request, Response, Router, StatusCode,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

pub const TEST_RSA_PEM: &str = include_str!("../../tests/keys/rsa-test-private.pem");

pub fn generate_p256_pkcs8_pem() -> String {
    let doc = ring::signature::EcdsaKeyPair::generate_pkcs8(
        &ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &ring::rand::SystemRandom::new(),
    )
    .expect("generate P-256 pkcs8");
    let b64 = STANDARD.encode(doc.as_ref());
    format!("-----BEGIN PRIVATE KEY-----\n{b64}\n-----END PRIVATE KEY-----\n")
}

#[derive(Default)]
pub struct DemoSubjectSource {
    pub active_session: Mutex<Option<AuthenticatedSubject>>,
    pub disabled_subjects: Mutex<Vec<String>>,
    pub claims: Mutex<HashMap<String, SubjectClaims>>,
    pub logout_calls: Mutex<Vec<(String, Option<String>)>>,
}

impl DemoSubjectSource {
    pub fn with_alice() -> Arc<Self> {
        let now = now_unix_secs().unwrap_or(1_700_000_000);
        let source = Arc::new(Self::default());
        *source.active_session.lock() = Some(
            AuthenticatedSubject::new("emp_1001", now)
                .with_sid("sess_alice_1")
                .with_acr("urn:kxed:acr:mfa")
                .with_amr(vec!["pwd".to_owned(), "mfa".to_owned()])
                .with_tenant("tenant_acme"),
        );
        let mut alice = SubjectClaims::new("emp_1001");
        alice.name = Some("Alice Chen".to_owned());
        alice.preferred_username = Some("alice".to_owned());
        alice.email = Some("alice@example.com".to_owned());
        alice.email_verified = Some(true);
        alice
            .extra
            .insert("employee_no".to_owned(), json!("001001"));
        source.claims.lock().insert("emp_1001".to_owned(), alice);
        source
    }
}

impl OAuthSubjectSource for DemoSubjectSource {
    fn resolve_session<'a>(
        &'a self,
        _headers: &'a HeaderMap,
        _extensions: &'a Extensions,
    ) -> SubjectFuture<'a, Option<AuthenticatedSubject>> {
        Box::pin(async move { Ok(self.active_session.lock().clone()) })
    }

    fn login_redirect_url(&self, authorize_return_to: &str, force_login: bool) -> String {
        let encoded: String =
            form_urlencoded::byte_serialize(authorize_return_to.as_bytes()).collect();
        if force_login {
            format!("/account/login?force=1&return_to={encoded}")
        } else {
            format!("/account/login?return_to={encoded}")
        }
    }

    fn load_subject_claims<'a>(
        &'a self,
        subject: &'a str,
        _scopes: &'a [String],
        _client_id: &'a str,
    ) -> SubjectFuture<'a, Option<SubjectClaims>> {
        Box::pin(async move {
            if self.disabled_subjects.lock().iter().any(|s| s == subject) {
                return Ok(None);
            }
            Ok(self.claims.lock().get(subject).cloned())
        })
    }

    fn end_local_session<'a>(
        &'a self,
        _headers: &'a HeaderMap,
        _extensions: &'a Extensions,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> SubjectFuture<'a, LogoutOutcome> {
        Box::pin(async move {
            self.logout_calls
                .lock()
                .push((subject.to_owned(), sid.map(str::to_owned)));
            *self.active_session.lock() = None;
            Ok(LogoutOutcome {
                response_headers: vec![(
                    SET_COOKIE,
                    HeaderValue::from_static("demo_session=; Max-Age=0; Path=/; HttpOnly"),
                )],
            })
        })
    }
}

#[derive(Default)]
pub struct RecordingAuditSink {
    pub events: Mutex<Vec<OAuthAuditEvent>>,
}

impl OAuthAuditSink for RecordingAuditSink {
    fn record(&self, event: OAuthAuditEvent) {
        self.events.lock().push(event);
    }
}

pub struct TestHarness {
    pub service: Arc<OAuthProviderService>,
    pub router: Router,
    pub subjects: Arc<DemoSubjectSource>,
    pub audit: Arc<RecordingAuditSink>,
}

pub async fn build_harness(
    store: Option<Arc<dyn OAuthProviderStore>>,
    configure: impl FnOnce(&mut OAuthProviderConfig),
) -> TestHarness {
    let mut config = OAuthProviderConfig {
        enabled: true,
        issuer: "https://idp.example.com".to_owned(),
        allow_insecure_http: false,
        protected_resource: ProtectedResourceConfig {
            enabled: true,
            resource: "https://api.example.com/mcp".to_owned(),
            scopes_supported: vec![
                "openid".to_owned(),
                "profile".to_owned(),
                "mcp:read".to_owned(),
            ],
            resource_documentation: Some("https://docs.example.com/mcp".to_owned()),
        },
        scopes_supported: vec![
            "openid".to_owned(),
            "profile".to_owned(),
            "email".to_owned(),
            "offline_access".to_owned(),
            "mcp:read".to_owned(),
        ],
        dynamic_registration: DynamicRegistrationConfig {
            enabled: true,
            initial_access_token: Some(SecretString::from("init-dcr-token")),
            allowed_scopes: vec![
                "openid".to_owned(),
                "profile".to_owned(),
                "mcp:read".to_owned(),
            ],
            allowed_grant_types: vec![
                GRANT_AUTHORIZATION_CODE.to_owned(),
                GRANT_REFRESH_TOKEN.to_owned(),
            ],
        },
        clients: vec![
            StaticClientConfig {
                client_id: "web-app".to_owned(),
                client_name: Some("Web App".to_owned()),
                client_secret: Some(SecretString::from("web-secret")),
                client_secret_env: None,
                redirect_uris: vec!["https://app.example.com/callback".to_owned()],
                post_logout_redirect_uris: vec!["https://app.example.com/logged-out".to_owned()],
                backchannel_logout_uri: None,
                grant_types: vec![
                    GRANT_AUTHORIZATION_CODE.to_owned(),
                    GRANT_REFRESH_TOKEN.to_owned(),
                    GRANT_CLIENT_CREDENTIALS.to_owned(),
                    GRANT_DEVICE_CODE.to_owned(),
                ],
                response_types: vec!["code".to_owned()],
                allowed_scopes: vec![
                    "openid".to_owned(),
                    "profile".to_owned(),
                    "email".to_owned(),
                    "offline_access".to_owned(),
                    "mcp:read".to_owned(),
                ],
                skip_consent: true,
                access_token_format: Some(AccessTokenFormat::Jwt),
                audiences: vec!["https://api.example.com/mcp".to_owned()],
            },
            StaticClientConfig {
                client_id: "consent-app".to_owned(),
                client_name: Some("Third Party App".to_owned()),
                client_secret: Some(SecretString::from("consent-secret")),
                client_secret_env: None,
                redirect_uris: vec!["https://third.example.com/cb".to_owned()],
                post_logout_redirect_uris: vec![],
                backchannel_logout_uri: None,
                grant_types: vec![
                    GRANT_AUTHORIZATION_CODE.to_owned(),
                    GRANT_REFRESH_TOKEN.to_owned(),
                ],
                response_types: vec!["code".to_owned()],
                allowed_scopes: vec!["openid".to_owned(), "profile".to_owned()],
                skip_consent: false,
                access_token_format: Some(AccessTokenFormat::Opaque),
                audiences: vec!["https://api.example.com/mcp".to_owned()],
            },
        ],
        ..Default::default()
    };
    configure(&mut config);
    let rsa_key = SigningKey::from_rsa_pem(Some("rsa-v1".to_owned()), TEST_RSA_PEM).unwrap();
    let ec_pem = generate_p256_pkcs8_pem();
    let ec_key = SigningKey::from_ec_p256_pem(Some("ec-v0".to_owned()), &ec_pem).unwrap();
    let keys = SigningKeySet::new(rsa_key, vec![ec_key]).unwrap();
    let store = store.unwrap_or_else(|| Arc::new(MemoryOAuthProviderStore::new()));
    let subjects = DemoSubjectSource::with_alice();
    let audit = Arc::new(RecordingAuditSink::default());
    let service = OAuthProviderService::new(
        config,
        keys,
        store,
        Arc::clone(&subjects) as Arc<dyn OAuthSubjectSource>,
    )
    .unwrap()
    .with_audit_sink(Arc::clone(&audit) as Arc<dyn OAuthAuditSink>);
    service.sync_static_clients().await.unwrap();
    let service = Arc::new(service);
    let router = oauth_provider_router(Arc::clone(&service));
    TestHarness {
        service,
        router,
        subjects,
        audit,
    }
}

pub fn basic_auth(client_id: &str, client_secret: &str) -> String {
    format!(
        "Basic {}",
        STANDARD.encode(format!("{client_id}:{client_secret}"))
    )
}

pub async fn send_get(
    router: &Router,
    uri: &str,
    bearer: Option<&str>,
) -> (StatusCode, HeaderMap, String) {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let resp = router
        .call_oneshot(builder.body(Body::empty()).unwrap())
        .await;
    read_response(resp).await
}

pub async fn send_form(
    router: &Router,
    uri: &str,
    auth_header: Option<&str>,
    pairs: &[(&str, &str)],
) -> (StatusCode, HeaderMap, String) {
    let encoded: String = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs.iter().copied())
        .finish();
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(auth) = auth_header {
        builder = builder.header(AUTHORIZATION, auth);
    }
    let resp = router
        .call_oneshot(builder.body(Body::from(encoded)).unwrap())
        .await;
    read_response(resp).await
}

pub async fn send_json(
    router: &Router,
    uri: &str,
    bearer: Option<&str>,
    payload: &Value,
) -> (StatusCode, HeaderMap, String) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(CONTENT_TYPE, "application/json");
    if let Some(token) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let resp = router
        .call_oneshot(builder.body(Body::from(payload.to_string())).unwrap())
        .await;
    read_response(resp).await
}

async fn read_response(resp: Response) -> (StatusCode, HeaderMap, String) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8_lossy(&bytes).into_owned();
    (status, headers, body)
}

/// 极简 HTTP/1.1 测试服务端，用于 backchannel logout 等需要真实 TCP 端点的用例。
pub async fn serve_test_router(listener: tokio::net::TcpListener, app: Router) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let svc = app.into_service();
    while let Ok((mut stream, _)) = listener.accept().await {
        let svc = svc.clone();
        tokio::spawn(async move {
            let mut buf = Vec::with_capacity(4096);
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                match stream.read(&mut tmp).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    }
                }
            };
            let head_str = String::from_utf8_lossy(&buf[..header_end]);
            let mut lines = head_str.lines();
            let req_line = lines.next().unwrap_or_default();
            let mut parts = req_line.split_whitespace();
            let method = parts
                .next()
                .unwrap_or("GET")
                .parse::<Method>()
                .unwrap_or(Method::GET);
            let uri = parts.next().unwrap_or("/");
            let mut content_len: usize = 0;
            let mut builder = Request::builder().method(method).uri(uri);
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    let v = v.trim();
                    if k.eq_ignore_ascii_case("content-length") {
                        content_len = v.parse().unwrap_or(0);
                    }
                    builder = builder.header(k.trim(), v);
                }
            }
            while buf.len() < header_end + content_len {
                match stream.read(&mut tmp).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                }
            }
            let body_bytes = buf[header_end..buf.len().min(header_end + content_len)].to_vec();
            let Ok(req) = builder.body(Body::from(body_bytes)) else {
                return;
            };
            let resp = svc.call(req).await;
            let status = resp.status();
            let headers = resp.headers().clone();
            let bytes = resp
                .into_body()
                .collect()
                .await
                .map(|c| c.to_bytes())
                .unwrap_or_default();
            let mut out = format!(
                "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                status.as_u16(),
                status.canonical_reason().unwrap_or(""),
                bytes.len()
            );
            for (k, v) in &headers {
                if let Ok(vs) = v.to_str() {
                    out.push_str(&format!("{k}: {vs}\r\n"));
                }
            }
            out.push_str("\r\n");
            let _ = stream.write_all(out.as_bytes()).await;
            let _ = stream.write_all(&bytes).await;
        });
    }
}

pub fn extract_hidden_input(html: &str, name: &str) -> String {
    let needle = format!("name=\"{name}\" value=\"");
    let start = html.find(&needle).expect("hidden input missing") + needle.len();
    let end = html[start..].find('"').expect("closing quote missing") + start;
    html[start..end].to_owned()
}
