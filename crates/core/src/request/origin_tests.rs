use super::*;
use axum::body::{to_bytes, Body};
use axum::http::uri::Scheme;
use axum::http::{HeaderValue, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use tower::ServiceExt;

async fn read_text(resp: axum::response::Response) -> String {
    let bytes = to_bytes(resp.into_body(), 4_096).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn extracts_https_proxy_direct_http_and_ipv6_origins() {
    let router = Router::new().route(
        "/check",
        get(|origin: RequestOrigin| async move {
            format!(
                "{}|{}|{}|{:?}|{}|{}",
                origin.scheme(),
                origin.host(),
                origin.host_without_port(),
                origin.port(),
                origin.origin(),
                origin.resolve_path("/auth/callback")
            )
        }),
    );

    let mut req = Request::builder()
        .uri("/check")
        .header(HOST, "App.Example.COM.:443")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(RequestScheme::Https);
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "https|app.example.com:443|app.example.com|Some(443)|https://app.example.com|https://app.example.com/auth/callback"
    );

    let req = Request::builder()
        .uri("/check")
        .header(HOST, "localhost:8080")
        .body(Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "http|localhost:8080|localhost|Some(8080)|http://localhost:8080|http://localhost:8080/auth/callback"
    );

    let mut req = Request::builder()
        .uri("/check")
        .header(HOST, "[2001:DB8::1]:8443")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(Scheme::HTTPS);
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "https|[2001:db8::1]:8443|[2001:db8::1]|Some(8443)|https://[2001:db8::1]:8443|https://[2001:db8::1]:8443/auth/callback"
    );
}

#[tokio::test]
async fn ignores_untrusted_forwarded_proto_and_builds_url() {
    let router = Router::new().route(
        "/url",
        get(|origin: RequestOrigin| async move {
            origin
                .url_builder()
                .join_path("/oauth/cb")
                .query("next", "/home")
                .build()
        }),
    );
    let req = Request::builder()
        .uri("/url")
        .header(HOST, "api.example.com:3000")
        .header("x-forwarded-proto", "https")
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "http://api.example.com:3000/oauth/cb?next=%2Fhome"
    );
}

#[tokio::test]
async fn rejects_invalid_missing_and_duplicate_host_headers_with_400() {
    let router = Router::new().route(
        "/",
        get(|origin: RequestOrigin| async move { origin.to_string() }),
    );
    let bad_hosts = [
        "",
        "bad host.com",
        "evil.com/path",
        "user@evil.com",
        "-bad.com",
        "bad-.com",
        "example..com",
        "::1",
        "[::1",
        "example.com:99999",
        "example.com:abc",
    ];
    for bad in bad_hosts {
        let mut req = Request::builder().uri("/").body(Body::empty()).unwrap();
        if let Ok(value) = HeaderValue::from_str(bad) {
            req.headers_mut().insert(HOST, value);
        }
        let resp = router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "host={bad:?}");
    }

    assert!(parse_authority("example.com\r\nX-Injected: 1").is_err());

    let mut dup = Request::builder().uri("/").body(Body::empty()).unwrap();
    dup.headers_mut()
        .append(HOST, HeaderValue::from_static("a.example.com"));
    dup.headers_mut()
        .append(HOST, HeaderValue::from_static("b.example.com"));
    let resp = router.clone().oneshot(dup).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let missing = Request::builder().uri("/").body(Body::empty()).unwrap();
    let resp = router.oneshot(missing).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn normalizes_default_port_when_comparing_host_header_and_uri_authority() {
    let mut https_req = Request::builder()
        .uri("https://example.com/callback")
        .header(HOST, "EXAMPLE.COM:443")
        .body(())
        .unwrap();
    https_req.extensions_mut().insert(RequestScheme::Https);
    let origin = RequestOrigin::from_parts(&https_req.into_parts().0).unwrap();
    assert_eq!(origin.origin(), "https://example.com");

    let mut https_implicit_header = Request::builder()
        .uri("https://example.com:443/callback")
        .header(HOST, "example.com")
        .body(())
        .unwrap();
    https_implicit_header
        .extensions_mut()
        .insert(RequestScheme::Https);
    let origin = RequestOrigin::from_parts(&https_implicit_header.into_parts().0).unwrap();
    assert_eq!(origin.origin(), "https://example.com");

    let mut https_mismatch = Request::builder()
        .uri("https://example.com/callback")
        .header(HOST, "example.com:80")
        .body(())
        .unwrap();
    https_mismatch.extensions_mut().insert(RequestScheme::Https);
    assert!(RequestOrigin::from_parts(&https_mismatch.into_parts().0).is_err());

    assert!(parse_authority("example.com:0").is_err());
    assert!(parse_authority("[::1]:0").is_err());
}

mod property {
    use super::*;
    use proptest::prelude::*;
    use std::net::Ipv6Addr;

    fn valid_hostname() -> impl Strategy<Value = String> {
        prop::collection::vec("[a-zA-Z0-9]([a-zA-Z0-9_-]{0,8}[a-zA-Z0-9])?", 1..=3)
            .prop_map(|labels| labels.join("."))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn parse_authority_never_panics_rejects_port_zero_and_is_idempotent(raw in ".{0,96}") {
            if let Ok((host, port)) = parse_authority(&raw) {
                prop_assert!(!host.is_empty());
                prop_assert_ne!(port, Some(0));
                prop_assert!(!host.bytes().any(|b| b <= 0x20 || b == 0x7f));
                let canonical = match port {
                    Some(p) => format!("{host}:{p}"),
                    None => host.clone(),
                };
                prop_assert_eq!(parse_authority(&canonical).unwrap(), (host, port));
            }
        }

        #[test]
        fn valid_hosts_reject_port_zero_and_normalize_default_port(
            host in valid_hostname(),
            is_https in any::<bool>(),
            explicit_on_header in any::<bool>(),
            non_default_port in 1025u16..65535u16,
        ) {
            let port_zero = format!("{host}:0");
            prop_assert!(parse_authority(&port_zero).is_err());
            let (scheme, default_port) = if is_https {
                (RequestScheme::Https, 443u16)
            } else {
                (RequestScheme::Http, 80u16)
            };
            let (header_val, uri_auth) = if explicit_on_header {
                (format!("{host}:{default_port}"), host.clone())
            } else {
                (host.clone(), format!("{host}:{default_port}"))
            };
            let mut req = Request::builder()
                .uri(format!("{}://{uri_auth}/path", scheme.as_str()))
                .header(HOST, header_val)
                .body(())
                .unwrap();
            req.extensions_mut().insert(scheme);
            let origin = RequestOrigin::from_parts(&req.into_parts().0).unwrap();
            prop_assert_eq!(origin.scheme(), scheme);
            prop_assert_eq!(
                origin.origin(),
                format!("{}://{}", scheme.as_str(), host.to_ascii_lowercase())
            );

            let mut mismatch = Request::builder()
                .uri(format!("{}://{host}/path", scheme.as_str()))
                .header(HOST, format!("{host}:{non_default_port}"))
                .body(())
                .unwrap();
            mismatch.extensions_mut().insert(scheme);
            prop_assert!(RequestOrigin::from_parts(&mismatch.into_parts().0).is_err());
        }

        #[test]
        fn duplicate_host_headers_are_always_rejected(
            h1 in valid_hostname(),
            h2 in valid_hostname(),
        ) {
            let mut req = Request::builder().uri("/").body(()).unwrap();
            req.headers_mut().append(HOST, HeaderValue::from_str(&h1).unwrap());
            req.headers_mut().append(HOST, HeaderValue::from_str(&h2).unwrap());
            prop_assert!(RequestOrigin::from_parts(&req.into_parts().0).is_err());
        }

        #[test]
        fn ipv6_requires_brackets_and_honors_proxy_trust(
            segments in any::<[u16; 8]>(),
            port in prop::option::of(1u16..=65535u16),
            trusted_https in any::<bool>(),
            spoofed_proto in prop_oneof![Just("https"), Just("http"), Just("wss")],
        ) {
            let addr = Ipv6Addr::from(segments);
            prop_assert!(parse_authority(&addr.to_string()).is_err());
            let v6_port_zero = format!("[{addr}]:0");
            prop_assert!(parse_authority(&v6_port_zero).is_err());

            let header = match port {
                Some(p) => format!("[{addr}]:{p}"),
                None => format!("[{addr}]"),
            };
            let mut req = Request::builder()
                .uri("/v6")
                .header(HOST, &header)
                .header("x-forwarded-proto", spoofed_proto)
                .body(())
                .unwrap();
            if trusted_https {
                req.extensions_mut().insert(RequestScheme::Https);
            }
            let origin = RequestOrigin::from_parts(&req.into_parts().0).unwrap();
            prop_assert_eq!(origin.host_without_port(), format!("[{addr}]"));
            prop_assert_eq!(origin.port(), port);
            prop_assert_eq!(
                origin.scheme(),
                if trusted_https { RequestScheme::Https } else { RequestScheme::Http }
            );
        }
    }
}

#[test]
fn trusted_forwarded_host_parses_single_valid_value_and_rejects_duplicate_or_malformed() {
    use super::TrustedForwardedHost;
    use axum::http::{HeaderMap, HeaderValue};

    let empty = HeaderMap::new();
    assert_eq!(TrustedForwardedHost::from_headers(&empty).unwrap(), None);

    let mut valid = HeaderMap::new();
    valid.insert(
        "x-forwarded-host",
        HeaderValue::from_static("App.Example.COM.:8443"),
    );
    let parsed = TrustedForwardedHost::from_headers(&valid)
        .unwrap()
        .expect("single valid x-forwarded-host");
    assert_eq!(parsed.host(), "app.example.com:8443");
    assert_eq!(parsed.host_without_port(), "app.example.com");
    assert_eq!(parsed.port(), Some(8443));

    let mut dup = HeaderMap::new();
    dup.append("x-forwarded-host", HeaderValue::from_static("a.example"));
    dup.append("x-forwarded-host", HeaderValue::from_static("b.example"));
    let err = TrustedForwardedHost::from_headers(&dup).unwrap_err();
    assert_eq!(err.code(), Some("http_invalid_host"));

    for bad in [
        "",
        " a.example",
        "a.example ",
        "a.example, b.example",
        "evil@a.example",
        "a.example/path",
        "a.example:0",
        "bad host.example",
    ] {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-host", HeaderValue::from_str(bad).unwrap());
        let err = TrustedForwardedHost::from_headers(&headers)
            .expect_err(&format!("must reject malformed x-forwarded-host: {bad:?}"));
        assert_eq!(err.code(), Some("http_invalid_host"), "{bad:?}");
    }
}

#[test]
fn request_origin_ignores_raw_forwarded_host_without_trusted_extension() {
    use super::TrustedForwardedHost;
    use axum::http::{HeaderMap, HeaderValue};

    let req = Request::builder()
        .uri("/cb")
        .header(HOST, "internal.local:8080")
        .header("x-forwarded-host", "public.example.com")
        .body(())
        .unwrap();
    let origin = RequestOrigin::from_parts(&req.into_parts().0).unwrap();
    assert_eq!(origin.origin(), "http://internal.local:8080");

    let mut trusted_req = Request::builder()
        .uri("/cb")
        .header(HOST, "internal.local:8080")
        .header("x-forwarded-host", "public.example.com")
        .body(())
        .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-host",
        HeaderValue::from_static("public.example.com"),
    );
    let trusted = TrustedForwardedHost::from_headers(&headers)
        .unwrap()
        .unwrap();
    trusted_req.extensions_mut().insert(RequestScheme::Https);
    trusted_req.extensions_mut().insert(trusted);
    let origin = RequestOrigin::from_parts(&trusted_req.into_parts().0).unwrap();
    assert_eq!(origin.origin(), "https://public.example.com");
    assert_eq!(
        origin.resolve_path("/done"),
        "https://public.example.com/done"
    );
}
