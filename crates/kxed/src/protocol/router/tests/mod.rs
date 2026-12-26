//! 顶层 `layer` 与组的 `layer` 同一条规则：包住整个范围，与书写位置无关，多个按书写顺序执行。

mod deprecation;
mod host;
mod host_pattern;
mod host_validation;
mod localized;
mod names;
mod resource;
mod site_policy;

use super::Router;
use crate::protocol::get;
use kxed_core::http::Body;
use kxed_core::http::Request;
use kxed_core::http::Response;
use kxed_core::http::middleware::{Next, from_fn};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode};

async fn deny(_request: Request, _next: Next) -> Response {
    StatusCode::IM_A_TEAPOT.into_response()
}

async fn mark(name: &'static str, mut request: Request, next: Next) -> Response {
    request
        .headers_mut()
        .append("x-seen", HeaderValue::from_static(name));
    next.run(request).await
}

async fn outer(request: Request, next: Next) -> Response {
    mark("outer", request, next).await
}

async fn later(request: Request, next: Next) -> Response {
    mark("later", request, next).await
}

async fn grouped(request: Request, next: Next) -> Response {
    mark("grouped", request, next).await
}

async fn routed(request: Request, next: Next) -> Response {
    mark("routed", request, next).await
}

async fn seen(headers: HeaderMap) -> String {
    let marks: Vec<&str> = headers
        .get_all("x-seen")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect();
    marks.join(",")
}

async fn send(router: Router, path: &str) -> (StatusCode, String) {
    let service = router.into_http().expect("router has no startup errors");
    let request = kxed_core::http::Request::get(path)
        .body(Body::empty())
        .unwrap();
    let response = service.call_oneshot(request).await;
    let status = response.status();
    let body = kxed_core::http::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&body).into_owned())
}

/// 写在全部登记之前的顶层 layer 也包住之后的路由、组与 `merge_http` 合入的路由；未匹配的路径不经过它。
fn guarded() -> Router {
    let mut router = Router::new();
    router
        .layer(from_fn(deny))
        .get("/plain", || async { "plain" })
        .group("/admin", |admin| {
            admin.get("/users", || async { "users" });
        })
        .merge_http(
            kxed_core::http::Router::new()
                .route("/merged", kxed_core::http::get(|| async { "merged" })),
        );
    router
}

#[tokio::test]
async fn a_top_level_layer_wraps_routes_registered_after_it() {
    for path in ["/plain", "/admin/users", "/merged"] {
        assert_eq!(
            send(guarded(), path).await.0,
            StatusCode::IM_A_TEAPOT,
            "{path}"
        );
    }
    assert_eq!(send(guarded(), "/missing").await.0, StatusCode::NOT_FOUND);
}

/// 顶层先于组、组先于单条路由；同一范围内的多个 layer 按书写顺序执行。
#[tokio::test]
async fn layers_run_from_the_widest_scope_in_written_order() {
    let mut router = Router::new();
    router
        .layer(from_fn(outer))
        .group("", |group| {
            group
                .route("/order", get(seen).layer(from_fn(routed)))
                .layer(from_fn(grouped));
        })
        .layer(from_fn(later));
    assert_eq!(
        send(router, "/order").await,
        (StatusCode::OK, "outer,later,grouped,routed".to_owned())
    );
}

/// 核心层退回第 4 条：`nest_http` 挂在带参数前缀 `/t/{tenant}` 时，内层能同时读到外层 `tenant` 参数，且未命中走外层 fallback。
#[tokio::test]
async fn round2_core4_nest_http_preserves_outer_params_and_falls_through_to_outer_fallback() {
    use kxed_core::http::extract::Path;
    use std::collections::HashMap;

    let nested = kxed_core::http::Router::new().route(
        "/items/{item}",
        kxed_core::http::router::get(|Path(params): Path<HashMap<String, String>>| async move {
            format!(
                "{}:{}",
                params.get("tenant").cloned().unwrap_or_default(),
                params.get("item").cloned().unwrap_or_default()
            )
        }),
    );
    let mut router = Router::new();
    router.nest_http("/t/{tenant}", nested);
    let core = router
        .into_http()
        .expect("router")
        .fallback(|| async { (StatusCode::NOT_FOUND, "outer-app-404") });

    let hit = core
        .call_oneshot(
            Request::get("/t/acme/items/42")
                .body(kxed_core::http::Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(hit.status(), StatusCode::OK);
    let body = kxed_core::http::to_bytes(hit.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(body.as_ref(), b"acme:42");

    let miss = core
        .call_oneshot(
            Request::get("/t/acme/unknown")
                .body(kxed_core::http::Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(miss.status(), StatusCode::NOT_FOUND);
    let miss_body = kxed_core::http::to_bytes(miss.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(miss_body.as_ref(), b"outer-app-404");
}

/// 核心层退回第 10 条：向应用 `Router` 批量登记 200 条路由不得触发 `CoreRouter::clone`（避免 O(N^2) 克隆）。
#[test]
fn round2_core10_registering_many_routes_does_not_clone_router() {
    let before = kxed_core::http::router::router_clone_count();
    let mut router = Router::new();
    for i in 0..200 {
        router.get(&format!("/bulk/{i}"), || async { "ok" });
    }
    let after = kxed_core::http::router::router_clone_count();
    assert_eq!(
        after - before,
        0,
        "registering 200 routes must not clone CoreRouter"
    );
}

/// 与组同一条规则：顶层 layer 到不了 WebSocket 路由，也不能写在没有 HTTP 路由的表上，写在哪一行都报错。
#[test]
fn a_top_level_layer_refuses_websocket_routes_and_an_empty_table() {
    let mut router = Router::new();
    router.layer(from_fn(deny));
    let error = router.top_level_layer_error().expect("no HTTP routes");
    assert!(error.contains("no HTTP routes"), "{error}");
    assert!(router.into_http().is_err());

    let mut router = Router::new();
    router
        .ws("/admin/ws", |_ws| async { Ok(()) })
        .get("/plain", || async { "plain" })
        .layer(from_fn(deny));
    let error = router.top_level_layer_error().expect("WebSocket route");
    assert!(error.contains("App::ws or Router::ws"), "{error}");

    let mut grouped = Router::new();
    grouped
        .ws("/admin/ws", |_ws| async { Ok(()) })
        .group("", |group| {
            group
                .layer(from_fn(deny))
                .get("/plain", || async { "plain" });
        });
    assert_eq!(grouped.top_level_layer_error(), None);
    assert!(
        grouped.startup_errors.is_empty(),
        "{:?}",
        grouped.startup_errors
    );
}

/// 顶层只有 `fallback`（零显式 HTTP 路由）又写了 `router.layer` 时，返回启动错误而不是在 `CoreRouter::route_layer` 中 panic。
#[test]
fn a_top_level_layer_with_only_fallback_returns_startup_error_without_panicking() {
    let mut router = Router::new();
    router
        .fallback(|| async { "fallback" })
        .layer(from_fn(deny));
    let error = router
        .top_level_layer_error()
        .expect("fallback-only table has no HTTP routes");
    assert!(error.contains("no HTTP routes"), "{error}");
    let into_err = router
        .into_http()
        .expect_err("fallback-only table with layer must return startup error");
    assert!(into_err.contains("no HTTP routes"), "{into_err}");

    let mut reversed = Router::new();
    reversed
        .layer(from_fn(deny))
        .fallback(|| async { "fallback" });
    let reversed_err = reversed
        .into_http()
        .expect_err("layer before fallback must also return startup error");
    assert!(reversed_err.contains("no HTTP routes"), "{reversed_err}");
}

#[test]
fn route_auth_decl_strict_validation_rejects_undeclared_and_empty_routes() {
    let mut strict_router = Router::new();
    strict_router
        .require_route_auth_decls()
        .get("/records", || async { "list" })
        .action_id("Record::Action::List")
        .get("/status", || async { "ok" })
        .public("health_probe")
        .delete("/records/{id}", || async { "deleted" });

    let errors = strict_router
        .validate_route_auth_decls()
        .expect_err("undeclared DELETE route must fail strict validation");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("/records/{id}"), "{errors:?}");
    assert!(strict_router.into_http().is_err());

    let mut valid_router = Router::new();
    valid_router
        .require_route_auth_decls()
        .get("/records", || async { "list" })
        .action_id("Record::Action::List")
        .route("/status", get(|| async { "ok" }).public("health_probe"));
    assert!(valid_router.validate_route_auth_decls().is_ok());
    assert!(valid_router.into_http().is_ok());
}

#[tokio::test]
async fn nest_http_matches_trailing_slash_root_and_parameterized_prefixes() {
    let mail = kxed_core::http::Router::new()
        .route(
            "/",
            kxed_core::http::get(
                |uri: kxed_core::http::Uri,
                 kxed_core::http::OriginalUri(orig): kxed_core::http::OriginalUri| async move {
                    format!("root:{uri}:{orig}")
                },
            ),
        )
        .route(
            "/sub",
            kxed_core::http::get(
                |uri: kxed_core::http::Uri,
                 kxed_core::http::OriginalUri(orig): kxed_core::http::OriginalUri| async move {
                    format!("sub:{uri}:{orig}")
                },
            ),
        );

    let mut router = Router::new();
    router
        .nest_http("/mail", mail.clone())
        .nest_http("/t/{tenant}", mail.clone());

    assert_eq!(
        send(router, "/mail").await,
        (StatusCode::OK, "root:/:/mail".to_owned())
    );

    let mut trailing_router = Router::new();
    trailing_router.nest_http("/mail", mail);
    assert_eq!(
        send(trailing_router, "/mail/").await.0,
        StatusCode::NOT_FOUND
    );

    let mut param_router = Router::new();
    param_router.nest_http(
        "/t/{tenant}",
        kxed_core::http::Router::new().route(
            "/sub",
            kxed_core::http::get(
                |uri: kxed_core::http::Uri,
                 kxed_core::http::OriginalUri(orig): kxed_core::http::OriginalUri| async move {
                    format!("sub:{uri}:{orig}")
                },
            ),
        ),
    );
    assert_eq!(
        send(param_router, "/t/acme/sub").await,
        (StatusCode::OK, "sub:/sub:/t/acme/sub".to_owned())
    );
}
