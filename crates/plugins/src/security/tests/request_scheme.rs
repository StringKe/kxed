use super::support::{body_text, from_peer, repository, secured};
use axum::body::Body;
use axum::http::uri::Scheme;
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use kxed_core::{ClientIp, PeerAddr, RequestOrigin, RequestScheme};
use serde_json::{json, Value};
use std::net::IpAddr;
use tower::ServiceExt;

fn echo() -> Router {
    Router::new().route(
        "/",
        get(
            |scheme: RequestScheme, PeerAddr(peer): PeerAddr, ClientIp(client): ClientIp| async move {
                format!("{scheme} {peer} {client}")
            },
        ),
    )
}

fn security(policy: &str, cidrs: Value) -> kxed_core::ConfigRepository {
    repository(&[
        ("security.trusted_proxy.policy", json!(policy)),
        ("security.trusted_proxy.cidrs", cidrs),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
    ])
}

fn request(peer: [u8; 4], headers: &[(&str, &str)], tls: bool) -> Request<Body> {
    let mut request = Request::get("/");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = from_peer(request.body(Body::empty()).unwrap(), IpAddr::from(peer));
    if tls {
        request.extensions_mut().insert(Scheme::HTTPS);
    }
    request
}

async fn serve(config: kxed_core::ConfigRepository, cases: &[(Request<Body>, &str)]) {
    let mut app = secured(config, echo(), None).await;
    for (index, (request, expected)) in cases.iter().enumerate() {
        let mut clone = Request::get("/").body(Body::empty()).unwrap();
        *clone.headers_mut() = request.headers().clone();
        *clone.extensions_mut() = request.extensions().clone();
        let response = app.http.clone().oneshot(clone).await.unwrap();
        assert_eq!(
            body_text(response.into_body()).await,
            *expected,
            "case {index}"
        );
    }
    app.manager.shutdown().await.unwrap();
}

/// 两跳部署：终止 TLS 的代理写在最左，内层代理追加的值不改变结论；客户端自称的值只在对端可信时才读。
#[tokio::test]
async fn trusted_proxy_chains_decide_the_scheme_and_untrusted_peers_cannot_forge_it() {
    let proxy = [10, 0, 0, 2];
    let direct = [192, 0, 2, 9];
    let cases = [
        (
            request(
                proxy,
                &[
                    ("x-forwarded-for", "203.0.113.7, 10.0.0.5"),
                    ("x-forwarded-proto", "https, http"),
                ],
                false,
            ),
            "https 10.0.0.2:40000 203.0.113.7",
        ),
        (
            request(
                proxy,
                &[
                    ("x-forwarded-for", "203.0.113.7"),
                    ("x-forwarded-proto", "HTTPS"),
                ],
                false,
            ),
            "https 10.0.0.2:40000 203.0.113.7",
        ),
        (
            request(
                proxy,
                &[
                    ("x-forwarded-for", "203.0.113.7"),
                    ("x-forwarded-proto", "http"),
                ],
                true,
            ),
            "http 10.0.0.2:40000 203.0.113.7",
        ),
        (
            request(proxy, &[("x-forwarded-for", "203.0.113.7")], true),
            "https 10.0.0.2:40000 203.0.113.7",
        ),
        (
            request(proxy, &[("x-forwarded-for", "203.0.113.7")], false),
            "http 10.0.0.2:40000 203.0.113.7",
        ),
        (
            request(
                direct,
                &[
                    ("x-forwarded-for", "203.0.113.9"),
                    ("x-forwarded-proto", "https"),
                ],
                false,
            ),
            "http 192.0.2.9:40000 192.0.2.9",
        ),
        (
            request(direct, &[("x-forwarded-proto", "http")], true),
            "https 192.0.2.9:40000 192.0.2.9",
        ),
    ];
    serve(security("forwarded_headers", json!(["10.0.0.0/8"])), &cases).await;
}

/// `cidrs` 为空时连接对端就是那一层代理，它写的值被采信。
#[tokio::test]
async fn without_cidrs_the_peer_is_the_proxy_whose_scheme_is_trusted() {
    let cases = [(
        request(
            [10, 0, 0, 2],
            &[
                ("x-forwarded-for", "203.0.113.7"),
                ("x-forwarded-proto", "https"),
            ],
            false,
        ),
        "https 10.0.0.2:40000 203.0.113.7",
    )];
    serve(security("forwarded_headers", json!([])), &cases).await;
}

/// 策略不是 `forwarded_headers` 时转发头一概不读，只剩 host 的 TLS listener 能让请求变成 https。
#[tokio::test]
async fn other_policies_ignore_the_forwarded_proto_header() {
    for policy in ["unset", "peer"] {
        let cases = [
            (
                request([10, 0, 0, 2], &[("x-forwarded-proto", "https")], false),
                "http 10.0.0.2:40000 10.0.0.2",
            ),
            (
                request([10, 0, 0, 2], &[("x-forwarded-proto", "http")], true),
                "https 10.0.0.2:40000 10.0.0.2",
            ),
        ];
        serve(security(policy, json!([])), &cases).await;
    }
}

/// `RequestOrigin` 在 `SecurityPlugin` 流水线中优先采信可信代理推导出的权威 `RequestScheme`，绝不盲信未授信对端伪造的 `X-Forwarded-Proto`。
#[tokio::test]
async fn request_origin_trusts_security_plugin_scheme_and_ignores_forged_proto() {
    let router = Router::new().route(
        "/",
        get(|origin: RequestOrigin| async move { origin.resolve_path("/callback") }),
    );
    let mut app = secured(
        security("forwarded_headers", json!(["10.0.0.0/8"])),
        router,
        None,
    )
    .await;

    let trusted = request(
        [10, 0, 0, 2],
        &[
            ("host", "shop.example.com"),
            ("x-forwarded-for", "203.0.113.7"),
            ("x-forwarded-proto", "https"),
        ],
        false,
    );
    let resp = app.http.clone().oneshot(trusted).await.unwrap();
    assert_eq!(
        body_text(resp.into_body()).await,
        "https://shop.example.com/callback"
    );

    let forged = request(
        [192, 0, 2, 9],
        &[("host", "shop.example.com"), ("x-forwarded-proto", "https")],
        false,
    );
    let resp = app.http.clone().oneshot(forged).await.unwrap();
    assert_eq!(
        body_text(resp.into_body()).await,
        "http://shop.example.com/callback"
    );

    app.manager.shutdown().await.unwrap();
}
