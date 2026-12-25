use super::acme::{AcmeChallengeMode, AcmeConfig, AcmeRunner};
use super::acme_cache::{
    CERT_FILE, KEY_FILE, acquire_cache_lock, atomic_write, try_acquire_cache_lock,
};
use super::acme_dns::{Dns01Config, DnsProvider};
use super::handshake::provider;
use super::redirect::AcmeChallengeStore;
use super::reloader::{DiskSnapshot, Reloader, WatchedAcmeCache};
use super::sni::SniReloadingResolver;
use crate::server::TlsKeyExchangePolicy;
use base64::Engine as _;
use instant_acme::{BodyWrapper, BytesResponse, HttpClient};
use kxed_core::http::Router;
use kxed_core::http::extract::Json;
use kxed_core::http::extract::{Path, State};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode, header};
use kxed_core::http::{get, head, post};
use rcgen::{CertificateParams, KeyPair};
use serde_json::{Value, json};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use x509_parser::prelude::FromDer as _;

fn generate_self_signed(domains: &[&str]) -> (Vec<u8>, Vec<u8>) {
    let key = KeyPair::generate().expect("keypair");
    let params =
        CertificateParams::new(domains.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
            .expect("cert params");
    let cert = params.self_signed(&key).expect("self signed");
    (cert.pem().into_bytes(), key.serialize_pem().into_bytes())
}

#[tokio::test]
async fn acme_cache_lock_blocks_concurrent_waiters_until_released() {
    let dir = tempfile::tempdir().expect("tempdir");
    let first = try_acquire_cache_lock(dir.path())
        .expect("try_lock 1")
        .expect("must acquire first lock");
    assert!(
        try_acquire_cache_lock(dir.path())
            .expect("try_lock 2")
            .is_none(),
        "second non-blocking lock must contend"
    );

    let path = dir.path().to_path_buf();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (acquired_tx, mut acquired_rx) = tokio::sync::oneshot::channel();
    let waiter = tokio::spawn(async move {
        let _ = entered_tx.send(());
        let guard = acquire_cache_lock(&path).await.expect("waiter acquire");
        let _ = acquired_tx.send(());
        drop(guard);
    });

    entered_rx.await.expect("waiter started");
    assert!(acquired_rx.try_recv().is_err(), "waiter must still block");
    drop(first);
    acquired_rx.await.expect("waiter acquires after release");
    waiter.await.expect("waiter join");
}

#[tokio::test]
async fn reloader_hot_reloads_acme_cache_dir_and_keeps_active_cert_on_mismatch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cert_path = dir.path().join(CERT_FILE);
    let key_path = dir.path().join(KEY_FILE);
    let crypto = Arc::new(provider(TlsKeyExchangePolicy::Classic).expect("provider"));
    let resolver = Arc::new(SniReloadingResolver::new(None, Vec::new()));
    let mut reloader = Reloader {
        reload_interval: Duration::from_secs(30),
        default_pair: None,
        watched: Vec::new(),
        acme_cache: Some(WatchedAcmeCache {
            domains: vec!["example.com".into(), "*.example.com".into()],
            cert_path: cert_path.clone(),
            key_path: key_path.clone(),
        }),
        provider: crypto,
        resolver: resolver.clone(),
        last: DiskSnapshot {
            default: None,
            entries: Vec::new(),
            acme: None,
        },
    };

    reloader.poll_once().await;
    assert!(resolver.resolve_name(Some("app.example.com")).is_none());

    let (cert_a, key_a) = generate_self_signed(&["example.com", "*.example.com"]);
    atomic_write(&key_path, &key_a, true).unwrap();
    atomic_write(&cert_path, &cert_a, false).unwrap();
    reloader.poll_once().await;
    let resolved_a = resolver
        .resolve_name(Some("app.example.com"))
        .expect("cert A loaded");
    let leaf_a = resolved_a.cert[0].as_ref().to_vec();

    let (cert_b, key_b) = generate_self_signed(&["example.com", "*.example.com"]);
    atomic_write(&key_path, &key_b, true).unwrap();
    atomic_write(&cert_path, &cert_b, false).unwrap();
    reloader.poll_once().await;
    let resolved_b = resolver
        .resolve_name(Some("app.example.com"))
        .expect("cert B loaded");
    let leaf_b = resolved_b.cert[0].as_ref().to_vec();
    assert_ne!(leaf_a, leaf_b, "must hot-swap to cert B");

    atomic_write(&key_path, &key_a, true).unwrap();
    reloader.poll_once().await;
    let still_b = resolver
        .resolve_name(Some("app.example.com"))
        .expect("cert B stays active");
    assert_eq!(still_b.cert[0].as_ref(), leaf_b.as_slice());
}

struct PlainHttpAcmeClient {
    inner: hyper_util::client::legacy::Client<
        hyper_util::client::legacy::connect::HttpConnector,
        BodyWrapper<bytes::Bytes>,
    >,
}

impl PlainHttpAcmeClient {
    fn new() -> Self {
        let connector = hyper_util::client::legacy::connect::HttpConnector::new();
        let inner =
            hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
                .build(connector);
        Self { inner }
    }
}

impl HttpClient for PlainHttpAcmeClient {
    fn request(
        &self,
        req: kxed_core::http::Request<BodyWrapper<bytes::Bytes>>,
    ) -> Pin<Box<dyn Future<Output = Result<BytesResponse, instant_acme::Error>> + Send>> {
        let fut = self.inner.request(req);
        Box::pin(async move {
            fut.await
                .map(BytesResponse::from)
                .map_err(|e| instant_acme::Error::Other(Box::new(e)))
        })
    }
}

struct MockAcmeState {
    base: String,
    new_orders: AtomicUsize,
    ready_calls: AtomicUsize,
    dns_present_at_ready: Mutex<Vec<usize>>,
    dns_events: Arc<Mutex<Vec<(String, String, String)>>>,
    issued_cert: Mutex<String>,
    order_status: Mutex<&'static str>,
}

fn with_nonce(status: StatusCode, body: Json<Value>) -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    headers.insert("replay-nonce", HeaderValue::from_static("nonce-123"));
    (status, headers, body)
}

async fn acme_directory(State(state): State<Arc<MockAcmeState>>) -> impl IntoResponse {
    with_nonce(
        StatusCode::OK,
        Json(json!({
            "newNonce": format!("{}/new-nonce", state.base),
            "newAccount": format!("{}/new-account", state.base),
            "newOrder": format!("{}/new-order", state.base),
        })),
    )
}

async fn acme_new_nonce() -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    headers.insert("replay-nonce", HeaderValue::from_static("nonce-123"));
    (StatusCode::OK, headers)
}

async fn acme_new_account(State(state): State<Arc<MockAcmeState>>) -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    headers.insert("replay-nonce", HeaderValue::from_static("nonce-123"));
    headers.insert(
        header::LOCATION,
        HeaderValue::from_str(&format!("{}/acct/1", state.base)).unwrap(),
    );
    (
        StatusCode::CREATED,
        headers,
        Json(json!({ "status": "valid" })),
    )
}

async fn acme_new_order(State(state): State<Arc<MockAcmeState>>) -> impl IntoResponse {
    state.new_orders.fetch_add(1, Ordering::SeqCst);
    *state.order_status.lock().unwrap() = "pending";
    let mut headers = HeaderMap::new();
    headers.insert("replay-nonce", HeaderValue::from_static("nonce-123"));
    headers.insert(
        header::LOCATION,
        HeaderValue::from_str(&format!("{}/order/1", state.base)).unwrap(),
    );
    (
        StatusCode::CREATED,
        headers,
        Json(json!({
            "status": "pending",
            "identifiers": [
                { "type": "dns", "value": "example.com" },
                { "type": "dns", "value": "*.example.com" }
            ],
            "authorizations": [
                format!("{}/authz/0", state.base),
                format!("{}/authz/1", state.base)
            ],
            "finalize": format!("{}/finalize/1", state.base)
        })),
    )
}

async fn acme_authz(
    State(state): State<Arc<MockAcmeState>>,
    Path(idx): Path<usize>,
) -> impl IntoResponse {
    let (domain, wildcard, token) = if idx == 0 {
        ("example.com", false, "tok-apex")
    } else {
        ("example.com", true, "tok-wild")
    };
    with_nonce(
        StatusCode::OK,
        Json(json!({
            "identifier": { "type": "dns", "value": domain },
            "status": "pending",
            "wildcard": wildcard,
            "challenges": [{
                "type": "dns-01",
                "url": format!("{}/challenge/{idx}", state.base),
                "status": "pending",
                "token": token
            }]
        })),
    )
}

async fn acme_challenge(
    State(state): State<Arc<MockAcmeState>>,
    Path(idx): Path<usize>,
) -> impl IntoResponse {
    let present_count = state
        .dns_events
        .lock()
        .unwrap()
        .iter()
        .filter(|(act, _, _)| act == "present")
        .count();
    state
        .dns_present_at_ready
        .lock()
        .unwrap()
        .push(present_count);
    let done = state.ready_calls.fetch_add(1, Ordering::SeqCst) + 1;
    if done >= 2 {
        *state.order_status.lock().unwrap() = "ready";
    }
    with_nonce(
        StatusCode::OK,
        Json(json!({
            "type": "dns-01",
            "url": format!("{}/challenge/{idx}", state.base),
            "status": "valid",
            "token": if idx == 0 { "tok-apex" } else { "tok-wild" }
        })),
    )
}

async fn acme_order(State(state): State<Arc<MockAcmeState>>) -> impl IntoResponse {
    let status = *state.order_status.lock().unwrap();
    let mut body = json!({
        "status": status,
        "identifiers": [
            { "type": "dns", "value": "example.com" },
            { "type": "dns", "value": "*.example.com" }
        ],
        "authorizations": [
            format!("{}/authz/0", state.base),
            format!("{}/authz/1", state.base)
        ],
        "finalize": format!("{}/finalize/1", state.base)
    });
    if status == "valid" {
        body["certificate"] = json!(format!("{}/cert/1", state.base));
    }
    with_nonce(StatusCode::OK, Json(body))
}

async fn acme_finalize(
    State(state): State<Arc<MockAcmeState>>,
    Json(jws): Json<Value>,
) -> impl IntoResponse {
    let payload_b64 = jws["payload"].as_str().unwrap();
    let payload_bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload_b64)
        .unwrap();
    let payload: Value = serde_json::from_slice(&payload_bytes).unwrap();
    let csr_der = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload["csr"].as_str().unwrap())
        .unwrap();
    struct CsrPublicKey(Vec<u8>);
    impl rcgen::PublicKeyData for CsrPublicKey {
        fn der_bytes(&self) -> &[u8] {
            &self.0
        }
        fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
            &rcgen::PKCS_ECDSA_P256_SHA256
        }
    }
    let (_, parsed_csr) =
        x509_parser::certification_request::X509CertificationRequest::from_der(&csr_der).unwrap();
    let spki = CsrPublicKey(
        parsed_csr
            .certification_request_info
            .subject_pki
            .subject_public_key
            .as_ref()
            .to_vec(),
    );
    let ca_key = KeyPair::generate().unwrap();
    let ca_params = CertificateParams::new(vec!["mock-ca".into()]).unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let ca_issuer = rcgen::Issuer::new(ca_params, ca_key);
    let leaf_params =
        CertificateParams::new(vec!["example.com".into(), "*.example.com".into()]).unwrap();
    let issued = leaf_params.signed_by(&spki, &ca_issuer).unwrap();
    *state.issued_cert.lock().unwrap() = format!("{}{}", issued.pem(), ca_cert.pem());
    *state.order_status.lock().unwrap() = "valid";
    acme_order(State(state)).await
}

async fn acme_cert(State(state): State<Arc<MockAcmeState>>) -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    headers.insert("replay-nonce", HeaderValue::from_static("nonce-123"));
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pem-certificate-chain"),
    );
    (
        StatusCode::OK,
        headers,
        state.issued_cert.lock().unwrap().clone(),
    )
}

async fn spawn_router(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = crate::protocol::http::serve_router(listener, app).await;
    });
    addr
}

#[tokio::test]
async fn acme_dns01_mock_e2e_aggregates_apex_and_wildcard_and_skips_duplicate_order_under_lock() {
    let dns_events: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let dns_state = dns_events.clone();
    let dns_app = Router::new().route(
        "/dns",
        post(move |Json(body): Json<Value>| {
            let events = dns_state.clone();
            async move {
                events.lock().unwrap().push((
                    body["action"].as_str().unwrap_or_default().to_owned(),
                    body["fqdn"].as_str().unwrap_or_default().to_owned(),
                    body["value"].as_str().unwrap_or_default().to_owned(),
                ));
                StatusCode::OK
            }
        }),
    );
    let dns_addr = spawn_router(dns_app).await;

    let acme_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let acme_addr = acme_listener.local_addr().unwrap();
    let acme_state = Arc::new(MockAcmeState {
        base: format!("http://{acme_addr}"),
        new_orders: AtomicUsize::new(0),
        ready_calls: AtomicUsize::new(0),
        dns_present_at_ready: Mutex::default(),
        dns_events: dns_events.clone(),
        issued_cert: Mutex::default(),
        order_status: Mutex::new("pending"),
    });
    let acme_app = Router::new()
        .route("/directory", get(acme_directory))
        .route("/new-nonce", head(acme_new_nonce))
        .route("/new-account", post(acme_new_account))
        .route("/new-order", post(acme_new_order))
        .route("/authz/{idx}", post(acme_authz))
        .route("/challenge/{idx}", post(acme_challenge))
        .route("/order/1", post(acme_order))
        .route("/finalize/1", post(acme_finalize))
        .route("/cert/1", post(acme_cert))
        .with_state(acme_state.clone());
    tokio::spawn(async move {
        let _ = crate::protocol::http::serve_router(acme_listener, acme_app).await;
    });

    let cache_dir = tempfile::tempdir().expect("cache dir");
    let config = AcmeConfig {
        domains: vec!["example.com".into(), "*.example.com".into()],
        email: Some("ops@example.com".into()),
        directory: format!("http://{acme_addr}/directory"),
        cache_dir: cache_dir.path().to_path_buf(),
        renew_before: Duration::from_secs(60),
        challenge: AcmeChallengeMode::Dns01,
        dns: Some(Dns01Config {
            provider: DnsProvider::Webhook,
            api_token: None,
            zone_id: None,
            api_base_url: None,
            webhook_url: Some(format!("http://{dns_addr}/dns")),
            #[cfg(feature = "tls-acme-route53")]
            aws_access_key_id: None,
            #[cfg(feature = "tls-acme-route53")]
            aws_secret_access_key: None,
            #[cfg(feature = "tls-acme-route53")]
            aws_session_token: None,
            #[cfg(feature = "tls-acme-route53")]
            aws_region: None,
            #[cfg(feature = "tls-acme-route53")]
            change_poll_interval: None,
            propagation_wait: Duration::ZERO,
        }),
    };
    let crypto = Arc::new(provider(TlsKeyExchangePolicy::Classic).expect("provider"));
    let resolver = Arc::new(SniReloadingResolver::new(None, Vec::new()));
    let factory: Arc<dyn Fn() -> Box<dyn HttpClient> + Send + Sync> =
        Arc::new(|| Box::new(PlainHttpAcmeClient::new()));

    let runner1 = AcmeRunner::new(
        config.clone(),
        crypto.clone(),
        resolver.clone(),
        AcmeChallengeStore::default(),
        None,
    )
    .with_test_http(factory.clone());
    runner1.provision().await.expect("first provision");

    assert_eq!(acme_state.new_orders.load(Ordering::SeqCst), 1);
    assert_eq!(
        *acme_state.dns_present_at_ready.lock().unwrap(),
        vec![2, 2],
        "both apex and wildcard TXT must be present before set_ready"
    );
    let events = dns_events.lock().unwrap().clone();
    assert_eq!(events.len(), 4, "2 present + 2 cleanup: {events:?}");
    assert!(
        events[..2]
            .iter()
            .all(|(a, f, _)| a == "present" && f == "_acme-challenge.example.com")
    );
    assert!(
        events[2..]
            .iter()
            .all(|(a, f, _)| a == "cleanup" && f == "_acme-challenge.example.com")
    );

    let runner2 = AcmeRunner::new(
        config,
        crypto,
        resolver,
        AcmeChallengeStore::default(),
        None,
    )
    .with_test_http(factory);
    runner2
        .provision()
        .await
        .expect("second runner reuses cache");
    assert_eq!(
        acme_state.new_orders.load(Ordering::SeqCst),
        1,
        "second runner must reuse fresh cache under lock without ordering again"
    );
}
