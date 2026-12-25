//! 域名隔离路由树的校验与合并单测：重复 Host 合并、非法 Host/配置键启动错误与 `into_http` 契约。

use super::host::{ingest_tag, second_tag, send, tags_handler};
use crate::AppErr;
use crate::protocol::{Router, Ws, get};
use kxed_core::http::middleware::from_fn;
use kxed_core::http::{Method, StatusCode};

async fn noop_ws(_socket: Ws) -> Result<(), AppErr> {
    Ok(())
}

/// 重复注册同一规范化 Host 时合并路由且各自中间件互不污染，路径冲突收成启动错误。
#[tokio::test]
async fn repeated_host_registrations_merge_cleanly_and_detect_conflicts() {
    let mut router = Router::new();
    router
        .host("ingest.example.com", |first| {
            first.layer(from_fn(ingest_tag)).group("/v1", |v1| {
                v1.route("/one", get(tags_handler).name("ingest.one"));
            });
        })
        .host("INGEST.EXAMPLE.COM", |second| {
            second.layer(from_fn(second_tag)).get("/two", tags_handler);
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    assert_eq!(router.route_names().path("ingest.one"), Some("/v1/one"));
    let mut service = router.into_http().expect("merged router");
    assert_eq!(
        send(
            &mut service,
            Method::GET,
            "/v1/one",
            &["ingest.example.com"]
        )
        .await,
        (StatusCode::OK, "ingest".to_owned())
    );
    assert_eq!(
        send(&mut service, Method::GET, "/two", &["ingest.example.com"]).await,
        (StatusCode::OK, "second".to_owned())
    );

    let mut conflicting = Router::new();
    conflicting
        .host("ingest.example.com", |first| {
            first.get("/dup", || async { "a" });
        })
        .host("INGEST.EXAMPLE.COM", |second| {
            second.get("/dup", || async { "b" });
        });
    assert_eq!(conflicting.startup_errors.len(), 1);
    assert!(
        conflicting.startup_errors[0]
            .contains("conflicting routes for host \"ingest.example.com\""),
        "{:?}",
        conflicting.startup_errors
    );
}

#[test]
fn a_final_dot_changes_a_valid_static_host_into_a_startup_error() {
    for len in 1..=63 {
        let name = format!("{}.example.com", "A".repeat(len));
        for suffix in ["", "."] {
            let host = format!("{name}{suffix}");
            let mut router = Router::new();
            router.host(&host, |r| {
                r.get("/sa", || async { "ok" });
            });
            assert_eq!(router.into_http().is_ok(), suffix.is_empty(), "{host}");
        }
    }
}

#[test]
fn invalid_host_bindings_and_config_keys_become_startup_errors() {
    for bad_host in [
        "",
        " ",
        "ingest example.com",
        "https://ingest.example.com",
        "ingest.example.com/sa",
        "ingest.example.com:8080",
        "[::1]:8080",
        "*.example.com",
        "-bad.example.com",
        "bad..example.com",
        "ingest.example.com.",
    ] {
        let mut router = Router::new();
        router.host(bad_host, |r| {
            r.get("/sa", || async { "ok" });
        });
        assert_eq!(
            router.startup_errors.len(),
            1,
            "{bad_host:?}: {:?}",
            router.startup_errors
        );
    }

    for bad_key in ["", " ", "a..b", ".a", "a.", "server ingest_host"] {
        let mut router = Router::new();
        router.host_from_config(bad_key, |r| {
            r.get("/sa", || async { "ok" });
        });
        assert_eq!(
            router.startup_errors.len(),
            1,
            "{bad_key:?}: {:?}",
            router.startup_errors
        );
    }
}

#[test]
fn into_http_rejects_config_bound_hosts_websockets_and_reserved_paths() {
    let mut configured = Router::new();
    configured.host_from_config("routing.ingest_host", |r| {
        r.get("/sa", || async { "ok" });
    });
    let error = configured
        .into_http()
        .expect_err("config-bound host cannot resolve in into_http");
    assert!(error.contains("routing.ingest_host"), "{error}");

    let mut with_ws = Router::new();
    with_ws.host("ingest.example.com", |r| {
        r.ws("/live", noop_ws);
    });
    let error = with_ws
        .into_http()
        .expect_err("host websocket routes cannot be discarded");
    assert!(error.contains("WebSocket"), "{error}");

    let mut reserved = Router::new();
    reserved.host("ingest.example.com", |r| {
        r.nest_http(
            "/metrics",
            kxed_core::http::Router::new().route("/", kxed_core::http::get(|| async { "stolen" })),
        );
    });
    let error = reserved
        .into_http()
        .expect_err("host route claiming reserved path must fail");
    assert!(error.contains("reserved by kxed"), "{error}");

    let mut duplicate_name = Router::new();
    duplicate_name
        .route("/a", get(|| async {}).name("shared"))
        .host("ingest.example.com", |r| {
            r.route("/b", get(|| async {}).name("shared"));
        });
    assert!(
        duplicate_name
            .startup_errors
            .iter()
            .any(|error| error.contains("duplicate route name \"shared\"")),
        "{:?}",
        duplicate_name.startup_errors
    );
}
