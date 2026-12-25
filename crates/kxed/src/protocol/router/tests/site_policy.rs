//! `Router::host_redirect`、`SitePolicy` 路径叠加合并与 `check_host_routes` 单元测试。

use super::super::Router;
use super::super::site_layer::build_redirect_response;
use super::super::site_policy::{HostRedirectRule, SitePolicyScope, SitePolicyTable};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{HOST, LOCATION};
use axum::http::uri::Scheme;
use axum::http::{Method, StatusCode};
use kxed_core::{ConfigLoader, RequestScheme};
use kxed_web_site::{SiteCsrfPolicy, SitePolicy, SiteSessionCookieOverride, SiteSessionPolicy};
use serde_json::json;

#[test]
fn host_redirect_validates_status_hosts_and_conflicts() {
    for bad_status in [
        StatusCode::OK,
        StatusCode::SEE_OTHER,
        StatusCode::BAD_REQUEST,
    ] {
        let mut router = Router::new();
        router.host_redirect("www.site.test", "site.test", bad_status);
        assert_eq!(router.startup_errors.len(), 1, "{bad_status}");
    }

    let mut self_loop = Router::new();
    self_loop.host_redirect(
        "WWW.SITE.TEST",
        "www.site.test",
        StatusCode::MOVED_PERMANENTLY,
    );
    assert!(self_loop.startup_errors[0].contains("must differ"));

    let mut duplicate = Router::new();
    duplicate
        .host_redirect("www.site.test", "site.test", StatusCode::MOVED_PERMANENTLY)
        .host_redirect("WWW.SITE.TEST", "other.test", StatusCode::FOUND);
    assert!(duplicate.startup_errors[0].contains("duplicate redirect"));

    let mut host_then_redirect = Router::new();
    host_then_redirect
        .host("www.site.test", |r| {
            r.get("/x", || async { "x" });
        })
        .host_redirect("www.site.test", "site.test", StatusCode::PERMANENT_REDIRECT);
    assert!(host_then_redirect.startup_errors[0].contains("host_redirect and business routes"));

    let mut redirect_then_hosts = Router::new();
    redirect_then_hosts
        .host_redirect("www.site.test", "site.test", StatusCode::TEMPORARY_REDIRECT)
        .hosts(&["www.site.test", "alt.site.test"], |r| {
            r.get("/x", || async { "x" });
        });
    assert!(redirect_then_hosts.startup_errors[0].contains("host_redirect and business routes"));

    let mut config_conflict = Router::new();
    config_conflict
        .host_redirect("www.site.test", "site.test", StatusCode::MOVED_PERMANENTLY)
        .host_from_config("routing.redirected", |r| {
            r.get("/x", || async { "x" });
        });
    let repo = ConfigLoader::testing()
        .with_override("routing.redirected", json!("WWW.SITE.TEST"))
        .unwrap()
        .load()
        .unwrap();
    let error = config_conflict.check_host_routes(&repo).unwrap_err();
    assert!(
        error.contains("host_redirect and business routes"),
        "{error}"
    );
}

#[tokio::test]
async fn host_redirect_preserves_encoded_path_query_and_scheme() {
    let rule = HostRedirectRule::new("www.site.test", "site.test", StatusCode::MOVED_PERMANENTLY)
        .expect("rule");

    let plain = Request::builder()
        .uri("/docs/a%20b?k=1%2B2&raw=%2F")
        .body(Body::empty())
        .unwrap();
    let response = build_redirect_response(&rule, &plain);
    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        response.headers()[LOCATION],
        "http://site.test/docs/a%20b?k=1%2B2&raw=%2F"
    );

    let mut with_tls = Request::builder()
        .uri("/docs/a%20b?k=1%2B2")
        .body(Body::empty())
        .unwrap();
    with_tls.extensions_mut().insert(Scheme::HTTPS);
    let response = build_redirect_response(&rule, &with_tls);
    assert_eq!(
        response.headers()[LOCATION],
        "https://site.test/docs/a%20b?k=1%2B2"
    );

    let mut with_scheme = Request::builder()
        .uri("/secure")
        .body(Body::empty())
        .unwrap();
    with_scheme.extensions_mut().insert(RequestScheme::Https);
    let response = build_redirect_response(&rule, &with_scheme);
    assert_eq!(response.headers()[LOCATION], "https://site.test/secure");

    let mut router = Router::new();
    router
        .host_redirect("www.edge.test", "edge.test", StatusCode::MOVED_PERMANENTLY)
        .host_pattern("{sub}.edge.test", |r| {
            r.get("/docs/a%20b", || async { "pattern" });
        });
    let mut service = router.into_axum().expect("router");
    let request = Request::builder()
        .method(Method::GET)
        .uri("/docs/a%20b?x=1%2B2")
        .header(HOST, "WWW.EDGE.TEST:8080")
        .body(Body::empty())
        .unwrap();
    let response = tower_service::Service::call(&mut service, request)
        .await
        .expect("infallible");
    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        response.headers()[LOCATION],
        "http://edge.test/docs/a%20b?x=1%2B2"
    );
}

#[tokio::test]
async fn site_policy_overlays_host_and_path_prefixes_with_strict_isolation() {
    assert!(
        SitePolicyTable::build(
            SitePolicyScope::default(),
            vec![("plain.test".to_owned(), SitePolicyScope::default())],
            Vec::new(),
            Vec::new(),
        )
        .is_none()
    );

    let mut router = Router::new();
    router
        .with_site_policy(SitePolicy::new().with_frame_ancestors(["https://default.example"]))
        .get("/home", |policy: SitePolicy| async move {
            format!(
                "stateless={};ancestors={}",
                policy.session.is_stateless(),
                policy.security.extra_frame_ancestors.join(",")
            )
        })
        .group("/seo", |seo| {
            seo.with_site_policy(SitePolicy::new().with_stateless_session())
                .get("/page", |policy: SitePolicy| async move {
                    format!(
                        "stateless={};ancestors={}",
                        policy.session.is_stateless(),
                        policy.security.extra_frame_ancestors.join(",")
                    )
                })
                .group("/embed", |embed| {
                    embed
                        .with_site_policy(
                            SitePolicy::new().with_frame_ancestors(["https://embed.example"]),
                        )
                        .get("/card", |policy: SitePolicy| async move {
                            format!(
                                "stateless={};ancestors={}",
                                policy.session.is_stateless(),
                                policy.security.extra_frame_ancestors.join(",")
                            )
                        });
                });
        })
        .host("mini.app.test", |mini| {
            mini.with_site_policy(
                SitePolicy::new()
                    .with_session_cookie(SiteSessionCookieOverride::partitioned_iframe())
                    .with_csrf(SiteCsrfPolicy::SynchronizerToken),
            )
            .get("/app", |policy: SitePolicy| async move {
                format!(
                    "override={};csrf={:?};ancestors={}",
                    matches!(policy.session, SiteSessionPolicy::Override(_)),
                    policy.security.csrf,
                    policy.security.extra_frame_ancestors.len()
                )
            })
            .group("/public", |public| {
                public
                    .with_site_policy(SitePolicy::new().with_stateless_session())
                    .get("/info", |policy: SitePolicy| async move {
                        format!(
                            "stateless={};csrf={:?}",
                            policy.session.is_stateless(),
                            policy.security.csrf
                        )
                    });
            });
        })
        .host("plain.edge.test", |plain| {
            plain.get("/check", |policy: SitePolicy| async move {
                format!("default={}", policy.is_default())
            });
        })
        .host_pattern("{sub}.edge.test", |pat| {
            pat.with_site_policy(SitePolicy::new().with_stateless_session())
                .get("/check", |policy: SitePolicy| async move {
                    format!("stateless={}", policy.session.is_stateless())
                });
        });

    let mut service = router.into_axum().expect("router");
    for (host, path, expected) in [
        (
            "site.test",
            "/home",
            "stateless=false;ancestors=https://default.example",
        ),
        (
            "site.test",
            "/seo/page",
            "stateless=true;ancestors=https://default.example",
        ),
        (
            "site.test",
            "/seo/embed/card",
            "stateless=true;ancestors=https://default.example,https://embed.example",
        ),
        (
            "mini.app.test",
            "/app",
            "override=true;csrf=SynchronizerToken;ancestors=0",
        ),
        (
            "mini.app.test",
            "/public/info",
            "stateless=true;csrf=SynchronizerToken",
        ),
        ("plain.edge.test", "/check", "default=true"),
        ("tenant.edge.test", "/check", "stateless=true"),
    ] {
        let request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(HOST, host)
            .body(Body::empty())
            .unwrap();
        let response = tower_service::Service::call(&mut service, request)
            .await
            .expect("infallible");
        assert_eq!(response.status(), StatusCode::OK, "{host}{path}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&body), expected, "{host}{path}");
    }

    // 非法穿越路径不放宽匹配路径前缀策略，只回退站点级策略。
    let mut scope = SitePolicyScope::default();
    scope.merge_base(&SitePolicy::new().with_frame_ancestors(["https://default.example"]));
    scope.insert_path(
        "/seo".to_owned(),
        SitePolicy::new().with_stateless_session(),
    );
    let compiled = scope.compile().expect("compiled");
    let traversal = compiled.for_uri_path("/seo/%2e%2e/secret").expect("base");
    assert!(!traversal.session.is_stateless());
    assert_eq!(
        traversal.security.extra_frame_ancestors,
        vec!["https://default.example".to_owned()]
    );
}

#[test]
fn check_host_routes_lists_hosts_patterns_redirects_and_blocks_reserved_paths() {
    let mut router = Router::new();
    router
        .hosts(&["a.test", "b.test"], |r| {
            r.get("/shared", || async { "ok" });
        })
        .host_pattern("{slug}.edge.test", |r| {
            r.get("/item", || async { "ok" });
        })
        .host_redirect("www.site.test", "site.test", StatusCode::MOVED_PERMANENTLY);

    let repo = ConfigLoader::testing().load().unwrap();
    let entries = router.check_host_routes(&repo).expect("host routes");
    assert!(entries.iter().any(|(h, r)| h == "a.test" && r.len() == 1));
    assert!(entries.iter().any(|(h, r)| h == "b.test" && r.len() == 1));
    assert!(
        entries
            .iter()
            .any(|(h, r)| h == "{slug}.edge.test" && r[0].path == "/item")
    );
    assert!(
        entries
            .iter()
            .any(|(h, r)| h == "www.site.test" && r[0].path == "/* -> site.test (301)")
    );

    let mut reserved = Router::new();
    reserved.host_pattern("{slug}.edge.test", |r| {
        r.nest_axum(
            "/metrics",
            axum::Router::new().route("/", axum::routing::get(|| async { "stolen" })),
        );
    });
    let error = reserved.check_host_routes(&repo).unwrap_err();
    assert!(error.contains("reserved by kxed"), "{error}");
}

#[tokio::test]
async fn hosts_site_policy_applies_without_creating_isolated_host_dispatch_subtree() {
    use kxed_web_site::SiteAuthPolicy;

    let mut router = Router::new();
    router
        .with_site_policy(SitePolicy::new().with_auth(SiteAuthPolicy::Anonymous))
        .hosts_site_policy(
            ["admin.site.test", "127.0.0.1"],
            SitePolicy::new().with_auth(SiteAuthPolicy::Required),
        )
        .get("/shared", |policy: SitePolicy| async move {
            format!("{:?}", policy.auth)
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    let mut service = router.into_axum().expect("router");

    for (host, expected) in [
        ("admin.site.test", "Required"),
        ("127.0.0.1:8080", "Required"),
        ("public.site.test", "Anonymous"),
    ] {
        let request = Request::builder()
            .method(Method::GET)
            .uri("/shared")
            .header(HOST, host)
            .body(Body::empty())
            .unwrap();
        let response = tower_service::Service::call(&mut service, request)
            .await
            .expect("infallible");
        assert_eq!(response.status(), StatusCode::OK, "{host}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&body), expected, "{host}");
    }

    let mut invalid = Router::new();
    invalid.host_site_policy(
        "https://bad.test",
        SitePolicy::new().with_auth(SiteAuthPolicy::Required),
    );
    assert_eq!(invalid.startup_errors.len(), 1);
}

#[tokio::test]
async fn host_dispatch_and_site_policy_prefer_trusted_forwarded_host() {
    use kxed_core::TrustedForwardedHost;

    let mut router = Router::new();
    router
        .get("/who", || async { "default" })
        .host("tenant.public.test", |tenant| {
            tenant
                .with_site_policy(SitePolicy::new().with_stateless_session())
                .get("/who", |policy: SitePolicy| async move {
                    format!("tenant:stateless={}", policy.session.is_stateless())
                });
        })
        .host_redirect(
            "www.public.test",
            "public.test",
            StatusCode::MOVED_PERMANENTLY,
        );

    let mut service = router.into_axum().expect("router");
    let mut forwarded_headers = axum::http::HeaderMap::new();
    forwarded_headers.insert(
        "x-forwarded-host",
        "tenant.public.test:443".parse().unwrap(),
    );
    let trusted_tenant = TrustedForwardedHost::from_headers(&forwarded_headers)
        .unwrap()
        .unwrap();

    let mut req = Request::builder()
        .method(Method::GET)
        .uri("/who")
        .header(HOST, "origin.internal:8080")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(trusted_tenant);
    let resp = tower_service::Service::call(&mut service, req)
        .await
        .expect("infallible");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&body), "tenant:stateless=true");

    let mut redir_headers = axum::http::HeaderMap::new();
    redir_headers.insert("x-forwarded-host", "www.public.test".parse().unwrap());
    let trusted_www = TrustedForwardedHost::from_headers(&redir_headers)
        .unwrap()
        .unwrap();
    let mut redir_req = Request::builder()
        .method(Method::GET)
        .uri("/path?a=1")
        .header(HOST, "origin.internal:8080")
        .body(Body::empty())
        .unwrap();
    redir_req.extensions_mut().insert(trusted_www);
    redir_req.extensions_mut().insert(RequestScheme::Https);
    let resp = tower_service::Service::call(&mut service, redir_req)
        .await
        .expect("infallible");
    assert_eq!(resp.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(resp.headers()[LOCATION], "https://public.test/path?a=1");
}
