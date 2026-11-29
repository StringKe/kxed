//! 域名隔离路由树核心行为单测：严格隔离、中间件互不干扰、大小写/端口/尾点/IPv6 与 `:authority` 规范化、多 Host 头 400。

use crate::protocol::Router;
use axum::body::Body;
use axum::extract::{Path, Request};
use axum::http::header::HOST;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::Response;
use axum::Router as AxumRouter;

pub(super) async fn send(
    service: &mut AxumRouter,
    method: Method,
    uri: &str,
    hosts: &[&str],
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    for host in hosts {
        builder = builder.header(HOST, *host);
    }
    let request = builder.body(Body::empty()).expect("request");
    let response = tower_service::Service::call(service, request)
        .await
        .expect("infallible");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&body).into_owned())
}

async fn tag_layer(name: &'static str, mut request: Request, next: Next) -> Response {
    request
        .headers_mut()
        .append("x-tag", HeaderValue::from_static(name));
    next.run(request).await
}

pub(super) async fn ingest_tag(request: Request, next: Next) -> Response {
    tag_layer("ingest", request, next).await
}

async fn default_tag(request: Request, next: Next) -> Response {
    tag_layer("default", request, next).await
}

pub(super) async fn second_tag(request: Request, next: Next) -> Response {
    tag_layer("second", request, next).await
}

pub(super) async fn tags_handler(headers: HeaderMap) -> String {
    headers
        .get_all("x-tag")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(",")
}

/// 专属 Host 路由绝不暴露到其他 Host，且命中专属 Host 但未匹配路径时返回 404，绝不回退默认路由与 fallback。
#[tokio::test]
async fn host_subtrees_isolate_routes_layers_and_never_fall_back_to_default() {
    let mut router = Router::new();
    router
        .layer(from_fn(default_tag))
        .get("/admin", || async { "admin-default" })
        .get("/health", tags_handler)
        .get("/items/{id}", |Path(id): Path<String>| async move {
            format!("default:{id}")
        })
        .fallback(|| async { (StatusCode::OK, "default-fallback") })
        .host("Ingest.Example.Com", |ingest| {
            ingest
                .layer(from_fn(ingest_tag))
                .post("/sa", || async { "ingest-ok" })
                .get("/health", tags_handler)
                .get("/items/{slug}", |Path(slug): Path<String>| async move {
                    format!("ingest:{slug}")
                });
        })
        .host("::1", |v6| {
            v6.get("/ping", || async { "v6-pong" });
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    let mut service = router.into_axum().expect("valid static host router");

    for (method, path, hosts, expected_status, expected_body) in [
        (
            Method::POST,
            "/sa",
            &["ingest.example.com"][..],
            StatusCode::OK,
            "ingest-ok",
        ),
        (
            Method::POST,
            "/sa",
            &["INGEST.EXAMPLE.COM:8443"][..],
            StatusCode::OK,
            "ingest-ok",
        ),
        (
            Method::POST,
            "/sa",
            &["ingest.example.com."][..],
            StatusCode::OK,
            "ingest-ok",
        ),
        (
            Method::GET,
            "/health",
            &["ingest.example.com"][..],
            StatusCode::OK,
            "ingest",
        ),
        (
            Method::GET,
            "/health",
            &["admin.example.com"][..],
            StatusCode::OK,
            "default",
        ),
        (Method::GET, "/health", &[][..], StatusCode::OK, "default"),
        (
            Method::GET,
            "/items/42",
            &["ingest.example.com"][..],
            StatusCode::OK,
            "ingest:42",
        ),
        (
            Method::GET,
            "/items/42",
            &["admin.example.com"][..],
            StatusCode::OK,
            "default:42",
        ),
        (
            Method::POST,
            "/sa",
            &["admin.example.com"][..],
            StatusCode::OK,
            "default-fallback",
        ),
        (
            Method::GET,
            "/ping",
            &["[::1]:8080"][..],
            StatusCode::OK,
            "v6-pong",
        ),
        (
            Method::GET,
            "/ping",
            &["[0:0::1]"][..],
            StatusCode::OK,
            "v6-pong",
        ),
    ] {
        assert_eq!(
            send(&mut service, method.clone(), path, hosts).await,
            (expected_status, expected_body.to_owned()),
            "{method} {path} hosts={hosts:?}"
        );
    }
    for path in ["/admin", "/missing"] {
        assert_eq!(
            send(&mut service, Method::GET, path, &["ingest.example.com"])
                .await
                .0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
}

/// 支持 HTTP/2 `:authority`；多个 Host 头、畸形 Host 或 Host 与 `:authority` 冲突统一返回 400。
#[tokio::test]
async fn authority_matching_and_malformed_or_duplicate_host_headers_return_400() {
    let mut router = Router::new();
    router.host("ingest.example.com", |ingest| {
        ingest.get("/sa", || async { "ok" });
    });
    let mut service = router.into_axum().expect("router");

    assert_eq!(
        send(
            &mut service,
            Method::GET,
            "https://INGEST.EXAMPLE.COM:443/sa",
            &[]
        )
        .await,
        (StatusCode::OK, "ok".to_owned())
    );
    assert_eq!(
        send(
            &mut service,
            Method::GET,
            "https://ingest.example.com:443/sa",
            &["ingest.example.com:443"]
        )
        .await,
        (StatusCode::OK, "ok".to_owned())
    );
    for (uri, hosts) in [
        ("/sa", &["ingest.example.com", "admin.example.com"][..]),
        (
            "https://ingest.example.com:443/sa",
            &["admin.example.com:443"][..],
        ),
        (
            "https://ingest.example.com:443/sa",
            &["ingest.example.com:8443"][..],
        ),
        ("/sa", &[""][..]),
        ("/sa", &["ingest.example.com/evil"][..]),
        ("/sa", &["ingest.example.com:abc"][..]),
        ("/sa", &["ingest.example.com:99999"][..]),
        ("/sa", &["ingest.example.com:"][..]),
        ("/sa", &["ingest.example.com.."][..]),
        ("/sa", &["[::1]:bad"][..]),
        ("/sa", &["bad host"][..]),
    ] {
        assert_eq!(
            send(&mut service, Method::GET, uri, hosts).await.0,
            StatusCode::BAD_REQUEST,
            "uri={uri:?} hosts={hosts:?}"
        );
    }
}
