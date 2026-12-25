use super::handshake::provider;
use super::redirect::{AcmeChallengeStore, RedirectHostAllowlist, handle_request};
use super::reload::parse_certified_key;
use super::sni::SniReloadingResolver;
use crate::server::{RuntimeConfig, TlsKeyExchangePolicy};
use kxed_core::ConfigLoader;
use kxed_core::http::header::{CONTENT_TYPE, HOST, LOCATION};
use kxed_core::http::{Body, to_bytes};
use kxed_core::http::{Method, Request, StatusCode};
use rustls::sign::CertifiedKey;
use std::sync::Arc;
use std::time::Duration;

fn generate_cert(domains: &[&str]) -> (String, String, Vec<u8>) {
    let names: Vec<String> = domains.iter().map(|s| (*s).to_owned()).collect();
    let cert = rcgen::generate_simple_self_signed(names).expect("self-signed cert");
    let cert_pem = cert.cert.pem();
    let key_pem = cert.signing_key.serialize_pem();
    let der = cert.cert.der().as_ref().to_vec();
    (cert_pem, key_pem, der)
}

fn certified_key(domains: &[&str]) -> (Arc<CertifiedKey>, Vec<u8>) {
    let (cert_pem, key_pem, der) = generate_cert(domains);
    let crypto = provider(TlsKeyExchangePolicy::Classic).expect("provider");
    let (ck, _) = parse_certified_key(
        cert_pem.as_bytes(),
        key_pem.as_bytes(),
        "test.cert",
        "test.key",
        &crypto,
    )
    .expect("parse certified key");
    (Arc::new(ck), der)
}

fn leaf_der(ck: &CertifiedKey) -> &[u8] {
    ck.cert[0].as_ref()
}

#[test]
fn sni_resolver_matches_exact_then_wildcard_then_default_and_hot_reloads() {
    let (default_ck, default_der) = certified_key(&["default.test"]);
    let (exact_ck, exact_der) = certified_key(&["api.example.com"]);
    let (wild_ck, wild_der) = certified_key(&["*.example.com"]);
    let resolver = SniReloadingResolver::new(
        Some(default_ck),
        vec![
            (vec!["api.example.com".into()], exact_ck),
            (vec!["*.example.com".into()], wild_ck),
        ],
    );

    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("api.example.com")).unwrap()),
        exact_der
    );
    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("API.EXAMPLE.COM.")).unwrap()),
        exact_der
    );
    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("app.example.com")).unwrap()),
        wild_der
    );
    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("example.com")).unwrap()),
        default_der
    );
    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("a.b.example.com")).unwrap()),
        default_der
    );
    assert_eq!(leaf_der(&resolver.resolve_name(None).unwrap()), default_der);

    let (acme_ck, acme_der) = certified_key(&["acme.example.org"]);
    resolver.update_acme(vec!["acme.example.org".into()], acme_ck);
    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("acme.example.org")).unwrap()),
        acme_der
    );

    let (new_default_ck, new_default_der) = certified_key(&["reloaded.test"]);
    resolver.update_disk(Some(new_default_ck), Vec::new());
    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("unknown.test")).unwrap()),
        new_default_der
    );
    assert_eq!(
        leaf_der(&resolver.resolve_name(Some("acme.example.org")).unwrap()),
        acme_der,
        "disk reload must preserve ACME certificates"
    );
}

#[tokio::test]
async fn redirect_router_serves_acme_http01_and_redirects_get_head() {
    let challenges = AcmeChallengeStore::default();
    let allowed = RedirectHostAllowlist::from_entries(["example.com", "*.example.com"]);
    challenges.insert("tok-123".into(), "tok-123.thumbprint".into());

    let req = Request::builder()
        .method(Method::GET)
        .uri("/.well-known/acme-challenge/tok-123")
        .body(Body::empty())
        .unwrap();
    let res = handle_request(req, 443, &challenges, &allowed);
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()
            .get(CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    let body = to_bytes(res.into_body(), 1024).await.unwrap();
    assert_eq!(body.as_ref(), b"tok-123.thumbprint");

    let missing_req = Request::builder()
        .method(Method::GET)
        .uri("/.well-known/acme-challenge/unknown")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        handle_request(missing_req, 443, &challenges, &allowed).status(),
        StatusCode::NOT_FOUND
    );

    let redir_req = Request::builder()
        .method(Method::GET)
        .uri("/hello?x=1")
        .header(HOST, "Example.COM.:80")
        .body(Body::empty())
        .unwrap();
    let redir = handle_request(redir_req, 443, &challenges, &allowed);
    assert_eq!(redir.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(
        redir.headers().get(LOCATION).unwrap(),
        "https://example.com/hello?x=1"
    );

    let head_req = Request::builder()
        .method(Method::HEAD)
        .uri("/ping")
        .header(HOST, "api.example.com")
        .body(Body::empty())
        .unwrap();
    let head_redir = handle_request(head_req, 8443, &challenges, &allowed);
    assert_eq!(head_redir.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(
        head_redir.headers().get(LOCATION).unwrap(),
        "https://api.example.com:8443/ping"
    );
}

#[tokio::test]
async fn redirect_router_rejects_bad_host_untrusted_host_and_non_get_methods() {
    let challenges = AcmeChallengeStore::default();
    let allowed = RedirectHostAllowlist::from_entries(["example.com"]);
    let no_host = Request::builder()
        .method(Method::GET)
        .uri("/hello")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        handle_request(no_host, 443, &challenges, &allowed).status(),
        StatusCode::BAD_REQUEST
    );

    let bad_host = Request::builder()
        .method(Method::GET)
        .uri("/hello")
        .header(HOST, "bad host:0")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        handle_request(bad_host, 443, &challenges, &allowed).status(),
        StatusCode::BAD_REQUEST
    );

    let dup_host = Request::builder()
        .method(Method::GET)
        .uri("/hello")
        .header(HOST, "a.example.com")
        .header(HOST, "b.example.com")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        handle_request(dup_host, 443, &challenges, &allowed).status(),
        StatusCode::BAD_REQUEST
    );

    // 未授权 Host 必须返回 400 且绝不拼接 308 Location
    let evil_host = Request::builder()
        .method(Method::GET)
        .uri("/login")
        .header(HOST, "evil.example")
        .body(Body::empty())
        .unwrap();
    let evil_res = handle_request(evil_host, 443, &challenges, &allowed);
    assert_eq!(evil_res.status(), StatusCode::BAD_REQUEST);
    assert!(!evil_res.headers().contains_key(LOCATION));
    let evil_body = to_bytes(evil_res.into_body(), 1024).await.unwrap();
    assert_eq!(evil_body.as_ref(), b"untrusted_host");

    // 空白名单必须 fail-closed 拒绝所有 308 跳转
    let empty_allowed = RedirectHostAllowlist::default();
    let any_host = Request::builder()
        .method(Method::GET)
        .uri("/login")
        .header(HOST, "example.com")
        .body(Body::empty())
        .unwrap();
    let empty_res = handle_request(any_host, 443, &challenges, &empty_allowed);
    assert_eq!(empty_res.status(), StatusCode::BAD_REQUEST);
    assert!(!empty_res.headers().contains_key(LOCATION));

    let post_req = Request::builder()
        .method(Method::POST)
        .uri("/submit")
        .header(HOST, "example.com")
        .body(Body::empty())
        .unwrap();
    let post = handle_request(post_req, 443, &challenges, &allowed);
    assert_eq!(post.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(post.into_body(), 1024).await.unwrap();
    assert_eq!(body.as_ref(), b"http_https_required");
}

fn load_server_toml(toml: &str) -> Result<RuntimeConfig, String> {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(root.path().join("config/server.toml"), toml).unwrap();
    let repo = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .expect("load repo");
    RuntimeConfig::from_repository(repo).map_err(|e| e.to_string())
}

#[test]
fn tls_config_validates_sni_certs_and_acme_requirements() {
    assert!(load_server_toml(
        "[tls]\nenabled = true\nhttp_redirect_bind = \"0.0.0.0:80\"\n[tls.acme]\nenabled = true\n"
    )
    .is_err());

    assert!(
        load_server_toml(
            "[tls]\nenabled = true\n[tls.acme]\nenabled = true\ndomains = [\"example.com\"]\n"
        )
        .is_err()
    );

    assert!(load_server_toml(
        "[tls]\nenabled = true\nhttp_redirect_bind = \"0.0.0.0:80\"\n[tls.acme]\nenabled = true\ndomains = [\"*.example.com\"]\n"
    )
    .is_err());

    assert!(load_server_toml(
        "[tls]\nenabled = true\ncert_path = \"a.pem\"\nkey_path = \"a.key\"\n[[tls.certs]]\ndomains = [\"*.com\"]\ncert_path = \"b.pem\"\nkey_path = \"b.key\"\n"
    )
    .is_err());

    let valid_acme = load_server_toml(
        "[tls]\nenabled = true\nhttp_redirect_bind = \"127.0.0.1:0\"\n[tls.acme]\nenabled = true\ndomains = [\"example.com\", \"api.example.com\"]\nemail = \"ops@example.com\"\ndirectory = \"letsencrypt-staging\"\ncache_dir = \"/tmp/kxed-acme-test\"\nrenew_before = \"14d\"\n",
    );
    if cfg!(feature = "tls-acme") {
        let cfg = valid_acme.expect("valid acme config").into_parts();
        let tls = cfg.server.serve.tls.expect("tls enabled");
        assert!(tls.default_cert_pair().is_none());
        let acme = tls.acme.expect("acme enabled");
        assert_eq!(acme.domains, vec!["example.com", "api.example.com"]);
        assert_eq!(acme.renew_before, Duration::from_secs(14 * 86_400));
    } else {
        let err = valid_acme.err().expect("must fail without tls-acme");
        assert!(err.contains("tls-acme"), "{err}");
    }
}

#[cfg(feature = "tls-acme")]
#[test]
fn acme_directory_resolution_and_cached_cert_loading() {
    use super::TlsAcceptors;
    use super::acme_cache::{atomic_write, load_cached_cert, resolve_directory_url};

    assert!(resolve_directory_url("letsencrypt").contains("acme-v02.api.letsencrypt.org"));
    assert!(
        resolve_directory_url("letsencrypt-staging")
            .contains("acme-staging-v02.api.letsencrypt.org")
    );
    assert!(resolve_directory_url("zerossl").contains("zerossl.com"));
    assert_eq!(
        resolve_directory_url("https://acme.internal/dir"),
        "https://acme.internal/dir"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let crypto = provider(TlsKeyExchangePolicy::Classic).expect("provider");
    let domains = vec!["app.example.com".to_owned()];

    assert!(load_cached_cert(dir.path(), &domains, Duration::from_secs(3600), &crypto).is_none());

    let (cert_pem, key_pem, der) = generate_cert(&["app.example.com"]);
    atomic_write(&dir.path().join("cert.pem"), cert_pem.as_bytes(), false).unwrap();
    atomic_write(&dir.path().join("key.pem"), key_pem.as_bytes(), true).unwrap();

    let fresh = load_cached_cert(dir.path(), &domains, Duration::from_secs(60), &crypto)
        .expect("cached cert loaded");
    assert_eq!(leaf_der(&fresh.key), der);
    assert!(!fresh.needs_renewal);

    let expiring = load_cached_cert(
        dir.path(),
        &domains,
        Duration::from_secs(3000 * 365 * 24 * 60 * 60),
        &crypto,
    )
    .expect("expiring cached cert still loaded");
    assert!(expiring.needs_renewal);

    let domain_mismatch = load_cached_cert(
        dir.path(),
        &["app.example.com".into(), "other.example.com".into()],
        Duration::from_secs(60),
        &crypto,
    )
    .expect("mismatched cached cert loaded for fallback");
    assert!(domain_mismatch.needs_renewal);

    let cfg = load_server_toml(&format!(
        "[tls]\nenabled = true\nhttp_redirect_bind = \"127.0.0.1:0\"\n[tls.acme]\nenabled = true\ndomains = [\"app.example.com\"]\ncache_dir = {:?}\n",
        dir.path().display().to_string()
    ))
    .expect("valid acme config")
    .into_parts();
    let acceptors = TlsAcceptors::load(cfg.server.serve.tls.as_ref(), false).expect("load");
    assert!(acceptors.http.is_some());
}
