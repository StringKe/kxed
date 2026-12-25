//! 属性测试：覆盖 WebSocket Origin 精确路径豁免与明文 HTTP HSTS / 反代协议判定（对应 fix 3f64ae204, f2624c6d2）。

use crate::proptest_support::{Rng, run_cases};
use crate::security::SecurityMetrics;
use crate::security::config::{SecurityConfig, TrustedProxyConfig, TrustedProxyPolicy};
use crate::security::guards::Guard;
use crate::security::guards::client_ip::ForwardedClient;
use crate::security::guards::edge::Edge;
use crate::security::guards::origin::WebsocketOrigin;
use kxed_core::http::Body;
use kxed_core::http::Response;
use kxed_core::http::extract::{ConnectInfo, Request};
use kxed_core::http::header::{CONNECTION, HOST, ORIGIN, STRICT_TRANSPORT_SECURITY, UPGRADE};
use kxed_core::http::{HeaderName, HeaderValue, StatusCode};
use kxed_core::{ConfigSection, RequestScheme};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

fn random_canonical_path(rng: &mut Rng) -> String {
    let segs = rng.range(1, 4);
    let mut path = String::new();
    for _ in 0..segs {
        path.push('/');
        path.push_str(&rng.ident(2, 8));
    }
    path
}

fn ws_request(uri: &str, origin: Option<&str>) -> Request {
    let mut builder = Request::builder()
        .uri(uri)
        .header(HOST, "app.example.com")
        .header(CONNECTION, "Upgrade")
        .header(UPGRADE, "websocket");
    if let Some(origin) = origin {
        builder = builder.header(ORIGIN, origin);
    }
    builder.body(Body::empty()).expect("valid ws request")
}

#[test]
fn proptest_websocket_origin_exempt_path_exact_match_resists_bypass() {
    run_cases(128, 0x3f64_ae20_0001, |rng, seed| {
        let exempt = random_canonical_path(rng);
        let mut set = BTreeSet::new();
        set.insert(Box::<str>::from(exempt.as_str()));
        let guard = WebsocketOrigin {
            allowed: Arc::new(vec!["https://trusted.example".to_owned()]),
            exempt_paths: Arc::new(set),
            scheme_resolver: None,
            metrics: SecurityMetrics::default(),
        };

        // 精确命中豁免路径时，即使缺失或携带跨站 Origin 也允许握手。
        let foreign = if rng.bool() {
            None
        } else {
            Some("https://evil.example")
        };
        let mut exact_req = ws_request(&exempt, foreign);
        assert!(
            guard.enter(&mut exact_req).is_ok(),
            "seed={seed}: exact exempt path {exempt} must be allowed"
        );

        // 尾斜杠、前缀混淆、路径穿越与 ASCII 百分号转义均不得绕过校验。
        let first_char = exempt.as_bytes()[1];
        let encoded_first = format!("/%{first_char:02X}{}", &exempt[2..]);
        let encoded_slash = format!("%2f{}", &exempt[1..]);
        let mutations = [
            format!("{exempt}/"),
            format!("{exempt}x"),
            format!("{exempt}/sub"),
            format!("{exempt}/."),
            format!("{exempt}/sub/.."),
            format!("/prefix/..{exempt}"),
            format!("/{exempt}"),
            encoded_first,
            format!("/{encoded_slash}"),
        ];
        for mutated in mutations {
            let mut req = ws_request(&mutated, foreign);
            let res = guard.enter(&mut req);
            assert!(
                res.is_err(),
                "seed={seed}: mutated path `{mutated}` must not match exempt `{exempt}`"
            );
            assert_eq!(res.unwrap_err().status(), StatusCode::FORBIDDEN);
        }
    });
}

#[test]
fn proptest_cors_exempt_paths_validation_rejects_non_canonical_and_duplicates() {
    run_cases(96, 0x3f64_ae20_0002, |rng, seed| {
        let count = rng.range(1, 5);
        let mut paths = Vec::new();
        let mut seen = BTreeSet::new();
        while paths.len() < count {
            let p = random_canonical_path(rng);
            if seen.insert(p.clone()) {
                paths.push(p);
            }
        }
        let mut cfg: SecurityConfig =
            serde_json::from_value(SecurityConfig::defaults()).expect("default security");
        cfg.cors.websocket_origin_exempt_paths = paths.clone();
        assert!(
            cfg.validate().is_ok(),
            "seed={seed}: valid canonical paths {paths:?} must pass validation"
        );

        // 重复项必须报错。
        cfg.cors
            .websocket_origin_exempt_paths
            .push(paths[0].clone());
        assert!(
            cfg.validate().is_err(),
            "seed={seed}: duplicate exempt path must be rejected"
        );

        // 根路径、非规范路径与百分号转义必须报错。
        let base = &paths[0];
        for bad in [
            "/".to_owned(),
            base[1..].to_owned(),
            format!("{base}/"),
            format!("{base}/../x"),
            format!("{base}/%2e"),
        ] {
            cfg.cors.websocket_origin_exempt_paths = vec![bad.clone()];
            assert!(
                cfg.validate().is_err(),
                "seed={seed}: invalid exempt path `{bad}` must be rejected"
            );
        }
    });
}

#[test]
fn proptest_hsts_plain_http_and_trusted_proxy_invariant() {
    const XCTO: HeaderName = HeaderName::from_static("x-content-type-options");
    let hsts_val = HeaderValue::from_static("max-age=31536000; includeSubDomains");

    run_cases(160, 0xf262_4c6d_0001, |rng, seed| {
        let hsts_on_http = rng.bool();
        let direct_tls = rng.bool();
        let use_proxy = rng.bool();

        let net_octets = [10, rng.range(0, 255) as u8, 0, 0];
        let proxy_v4 = Ipv4Addr::from(net_octets);
        let mapped_cidr = rng.bool();
        let cidr_str = if mapped_cidr {
            format!("::ffff:{proxy_v4}/112")
        } else {
            format!("{proxy_v4}/16")
        };

        let scheme_resolver = use_proxy.then(|| {
            let cfg = TrustedProxyConfig {
                policy: TrustedProxyPolicy::ForwardedHeaders,
                cidrs: vec![cidr_str.clone()],
                rate_key_buckets: 1024,
                client_ip_header: None,
                trust_forwarded_host: false,
                origin_secret_header: None,
                origin_secret: None,
                origin_secrets: Vec::new(),
            };
            ForwardedClient::new(&cfg)
        });

        let peer_in_cidr = rng.bool();
        let peer_v4 = if peer_in_cidr {
            Ipv4Addr::new(
                net_octets[0],
                net_octets[1],
                rng.range(0, 255) as u8,
                rng.range(1, 254) as u8,
            )
        } else {
            Ipv4Addr::new(198, 51, 100, rng.range(1, 254) as u8)
        };
        let peer_ip: IpAddr = if rng.bool() {
            IpAddr::V6(peer_v4.to_ipv6_mapped())
        } else {
            IpAddr::V4(peer_v4)
        };

        let proto_choice = *rng.choose(&[
            None,
            Some("https"),
            Some("HTTPS"),
            Some("http"),
            Some("https, http"),
            Some("http, https"),
            Some("ftp"),
        ]);

        let mut req = Request::builder()
            .uri("/public")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(peer_ip, 44321)));
        req.extensions_mut().insert(if direct_tls {
            RequestScheme::Https
        } else {
            RequestScheme::Http
        });
        if let Some(proto) = proto_choice {
            req.headers_mut()
                .insert("x-forwarded-proto", HeaderValue::from_str(proto).unwrap());
        }

        let edge = Edge {
            overriding: vec![(XCTO, HeaderValue::from_static("nosniff"))],
            fallback: Vec::new(),
            hsts: Some(hsts_val.clone()),
            hsts_on_http,
            scheme_resolver,
        };
        let ctx = edge.enter(&mut req).expect("edge enter");
        let mut resp = Response::new(Body::empty());
        edge.leave(ctx, &mut resp);

        assert_eq!(
            resp.headers().get(&XCTO),
            Some(&HeaderValue::from_static("nosniff")),
            "seed={seed}: nosniff must always be emitted"
        );

        let trusted_proto = if use_proxy && peer_in_cidr {
            proto_choice
                .and_then(|raw| raw.split(',').next())
                .map(str::trim)
        } else {
            None
        };
        let effective_https = match trusted_proto {
            Some(p) => p.eq_ignore_ascii_case("https"),
            None => direct_tls,
        };
        let expected_hsts = hsts_on_http || effective_https;
        assert_eq!(
            resp.headers().contains_key(STRICT_TRANSPORT_SECURITY),
            expected_hsts,
            "seed={seed}: hsts mismatch (hsts_on_http={hsts_on_http}, direct_tls={direct_tls}, use_proxy={use_proxy}, peer_in_cidr={peer_in_cidr}, proto={proto_choice:?}, cidr={cidr_str}, peer={peer_ip})"
        );
    });
}
