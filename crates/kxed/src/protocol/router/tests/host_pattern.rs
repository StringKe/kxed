//! `Router::host_pattern` 与 `Router::hosts` 单元测试：模板语法校验、优先级匹配、严格隔离与一次闭包构建共享子树。

use super::super::Router;
use super::super::host_pattern::HostPatternMatcher;
use super::host::send;
use kxed_core::http::{Method, StatusCode};
use kxed_web_site::HostCaptures;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn host_pattern_parses_valid_templates_and_normalizes_static_labels() {
    let matcher = HostPatternMatcher::parse("{slug}.{role}.BinEdge.Net").expect("valid pattern");
    assert_eq!(matcher.pattern(), "{slug}.{role}.binedge.net");
    assert_eq!(matcher.literal_count(), 2);
    assert!(matcher.matches_host("acme.admin.binedge.net"));
    assert!(!matcher.matches_host("acme.binedge.net"));
    assert!(!matcher.matches_host("x.acme.admin.binedge.net"));
    assert!(!matcher.matches_host("[::1]"));

    let params = matcher
        .extract("acme.admin.binedge.net")
        .expect("extract params");
    assert_eq!(params.get("slug"), Some("acme"));
    assert_eq!(params.get("role"), Some("admin"));
    assert_eq!(params.len(), 2);

    let single = HostPatternMatcher::parse("{code_1}.JJJ.AC").expect("single param");
    assert_eq!(single.pattern(), "{code_1}.jjj.ac");
    assert_eq!(single.literal_count(), 2);
    let params = single.extract("x9.jjj.ac").expect("single extract");
    assert_eq!(params.get("code_1"), Some("x9"));

    let interleaved = HostPatternMatcher::parse("{a}.mid.{b}.example.com").expect("interleaved");
    assert_eq!(interleaved.literal_count(), 3);
    let params = interleaved
        .extract("left.mid.right.example.com")
        .expect("interleaved extract");
    assert_eq!(params.get("a"), Some("left"));
    assert_eq!(params.get("b"), Some("right"));
}

#[test]
fn host_pattern_rejects_open_wildcards_duplicates_and_invalid_syntax() {
    let too_long_param = format!("{{{}}}.example.com", "a".repeat(33));
    let invalid = [
        "",
        " ",
        "{a}",
        "{a}.{b}",
        "{a}.example.{b}",
        "{a}.{a}.example.com",
        "*.example.com",
        "foo-{a}.example.com",
        "{a}-bar.example.com",
        "{a}{b}.example.com",
        "{A}.example.com",
        "{1a}.example.com",
        "{_a}.example.com",
        "{a-b}.example.com",
        "{}.example.com",
        too_long_param.as_str(),
        "static.example.com",
        "https://{a}.example.com",
        "{a}.example.com:8080",
        "{a}.example.com/path",
        "{a}.example.com?q=1",
        "{a}..example.com",
        ".{a}.example.com",
        "{a}.example.com.",
        "{a}.-bad.com",
        "[{a}]",
    ];
    for pattern in invalid {
        assert!(
            HostPatternMatcher::parse(pattern).is_err(),
            "expected invalid pattern: {pattern:?}"
        );
        let mut router = Router::new();
        router.host_pattern(pattern, |r| {
            r.get("/x", || async { "x" });
        });
        assert_eq!(
            router.startup_errors.len(),
            1,
            "{pattern:?}: {:?}",
            router.startup_errors
        );
    }
}

#[tokio::test]
async fn host_pattern_respects_priority_and_never_falls_back_to_default() {
    let mut router = Router::new();
    router
        .get("/only-default", || async { "default-route" })
        .fallback(|| async { (StatusCode::OK, "default-fallback") })
        .host_pattern("{slug}.{role}.edge.test", |r| {
            r.get("/who", |params: HostCaptures| async move {
                format!(
                    "two:{}:{}",
                    params.get("slug").unwrap_or("-"),
                    params.get("role").unwrap_or("-")
                )
            });
        })
        .host_pattern("{slug}.admin.edge.test", |r| {
            r.get("/who", |params: HostCaptures| async move {
                format!("three-admin:{}", params.get("slug").unwrap_or("-"))
            });
        })
        .host_pattern("alpha.{role}.edge.test", |r| {
            r.get("/tie", |params: HostCaptures| async move {
                format!("first:{}", params.get("role").unwrap_or("-"))
            });
        })
        .host_pattern("{slug}.beta.edge.test", |r| {
            r.get("/tie", |params: HostCaptures| async move {
                format!("second:{}", params.get("slug").unwrap_or("-"))
            });
        })
        .host("api.admin.edge.test", |r| {
            r.get("/who", |params: HostCaptures| async move {
                format!("exact:{}", params.len())
            });
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    let mut service = router.into_http().expect("valid router");

    assert_eq!(
        send(&mut service, Method::GET, "/who", &["api.admin.edge.test"]).await,
        (StatusCode::OK, "exact:0".to_owned())
    );
    assert_eq!(
        send(&mut service, Method::GET, "/who", &["acme.admin.edge.test"]).await,
        (StatusCode::OK, "three-admin:acme".to_owned())
    );
    assert_eq!(
        send(
            &mut service,
            Method::GET,
            "/who",
            &["ACME.STAFF.EDGE.TEST:8443"]
        )
        .await,
        (StatusCode::OK, "two:acme:staff".to_owned())
    );
    assert_eq!(
        send(&mut service, Method::GET, "/tie", &["alpha.beta.edge.test"]).await,
        (StatusCode::OK, "first:beta".to_owned())
    );
    assert_eq!(
        send(&mut service, Method::GET, "/tie", &["gamma.beta.edge.test"]).await,
        (StatusCode::OK, "second:gamma".to_owned())
    );
    assert_eq!(
        send(
            &mut service,
            Method::GET,
            "/only-default",
            &["acme.staff.edge.test"]
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&mut service, Method::GET, "/only-default", &["other.test"]).await,
        (StatusCode::OK, "default-route".to_owned())
    );
}

#[tokio::test]
async fn router_hosts_builds_once_shares_routes_and_validates_inputs() {
    let mut empty = Router::new();
    empty.hosts(&[], |r| {
        r.get("/x", || async { "x" });
    });
    assert_eq!(empty.startup_errors.len(), 1);
    assert!(empty.startup_errors[0].contains("must not be empty"));

    let mut dup = Router::new();
    dup.hosts(&["a.test", "A.TEST"], |r| {
        r.get("/x", || async { "x" });
    });
    assert!(
        dup.startup_errors
            .iter()
            .any(|error| error.contains("duplicate host \"a.test\""))
    );

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    let mut router = Router::new();
    router
        .get("/default", || async { "default" })
        .hosts(&["a.test", "B.TEST"], move |r| {
            calls_ref.fetch_add(1, Ordering::SeqCst);
            r.get("/shared", || async { "shared" });
        })
        .host("a.test", |r| {
            r.get("/only-a", || async { "only-a" });
        });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );

    let mut service = router.into_http().expect("valid hosts router");
    assert_eq!(
        send(&mut service, Method::GET, "/shared", &["a.test"]).await,
        (StatusCode::OK, "shared".to_owned())
    );
    assert_eq!(
        send(&mut service, Method::GET, "/shared", &["b.test"]).await,
        (StatusCode::OK, "shared".to_owned())
    );
    assert_eq!(
        send(&mut service, Method::GET, "/only-a", &["a.test"]).await,
        (StatusCode::OK, "only-a".to_owned())
    );
    assert_eq!(
        send(&mut service, Method::GET, "/only-a", &["b.test"])
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&mut service, Method::GET, "/default", &["a.test"])
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}
