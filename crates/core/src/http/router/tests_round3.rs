//! 三轮终审甲类 1–3 与乙类 9–11 回归测试。

use super::*;
use crate::http::body::Body;
use crate::http::middleware::{BoxHttpService, Middleware};
use futures_util::stream;
use http::header::{ALLOW, CONTENT_LENGTH, HeaderName, HeaderValue};
use http::{Method, Request, StatusCode};
use std::convert::Infallible;

fn tag_middleware(header_name: &'static str, header_val: &'static str) -> impl Middleware + Clone {
    #[derive(Clone)]
    struct Tag {
        name: &'static str,
        val: &'static str,
    }
    impl Middleware for Tag {
        fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
            let name = self.name;
            let val = self.val;
            BoxHttpService::from_fn(move |req| {
                let next = next.clone();
                async move {
                    let mut res = next.call(req).await;
                    res.headers_mut()
                        .insert(HeaderName::from_static(name), HeaderValue::from_static(val));
                    res
                }
            })
        }
    }
    Tag {
        name: header_name,
        val: header_val,
    }
}

/// 甲 1：`MethodRoute::route_layer` 对只有 fallback（无显式方法）的 `MethodRoute` 必须启动报错（panic），不静默放行。
#[test]
#[should_panic(expected = "MethodRoute::route_layer")]
fn round3_a1_method_route_route_layer_without_explicit_methods_panics() {
    let _: MethodRoute = any(|| async { "secret" }).route_layer(tag_middleware("x-auth", "1"));
}

/// 甲 2：流式 GET 的 HEAD 响应不写 `Content-Length: 0`，且经嵌套 `into_service` 二次剥体仍不误补 `Content-Length: 0`。
#[tokio::test]
async fn round3_a2_streaming_head_omits_content_length_even_when_nested() {
    let inner = Router::new().route(
        "/stream",
        get(|| async {
            let s = stream::iter([
                Ok::<_, Infallible>(bytes::Bytes::from_static(b"chunk1-")),
                Ok::<_, Infallible>(bytes::Bytes::from_static(b"chunk2")),
            ]);
            Response::new(Body::from_stream(s))
        }),
    );
    let outer = Router::new().fallback_service(inner.into_service());

    let res = outer
        .call_oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri("/stream")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers().get(CONTENT_LENGTH).is_none(),
        "streaming HEAD must not fabricate Content-Length: {:?}",
        res.headers().get(CONTENT_LENGTH)
    );
    let body = res.into_body().collect_limited(1024).await.unwrap();
    assert!(body.is_empty());
}

/// 甲 3：`get(x).fallback(y)` 自定义方法兜底保留 `Allow: GET,HEAD`，仅 `any(h)` 不带 `Allow`。
#[tokio::test]
async fn round3_a3_method_route_custom_fallback_preserves_allow_header() {
    let app = Router::new()
        .route(
            "/with-get",
            get(|| async { "ok" }).fallback(|| async { "fb" }),
        )
        .route("/only-any", any(|| async { "any" }));

    let res_fb = app
        .call_oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/with-get")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res_fb.status(), StatusCode::OK);
    assert_eq!(
        res_fb.headers().get(ALLOW).and_then(|v| v.to_str().ok()),
        Some("GET,HEAD")
    );

    let res_any = app
        .call_oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/only-any")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res_any.status(), StatusCode::OK);
    assert!(res_any.headers().get(ALLOW).is_none());
}

/// 乙 10：`nest` 的内部去前缀层不占用 405 中间件槽位，合并后登记的 CORS 层时 405 OPTIONS 预检不丢 CORS。
#[tokio::test]
async fn round3_b10_nest_strip_prefix_does_not_drop_merged_405_cors_layer() {
    let nested = Router::new().route("/items", get(|| async { "list" }));
    let app = Router::new().nest("/api", nested).route(
        "/api/items",
        post(|| async { "create" }).layer(tag_middleware("access-control-allow-origin", "*")),
    );

    let res = app
        .call_oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/items")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        res.headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("*"),
        "later merged route's CORS middleware must still wrap 405 preflight"
    );
}

/// 乙 11(a)：同前缀两个自定义嵌套兜底必须启动报错，不能静默忽略后一个。
#[test]
#[should_panic(expected = "conflicting nested fallback")]
fn round3_b11_duplicate_nested_fallback_prefix_panics() {
    let a = Router::new().fallback(|| async { "fb-a" });
    let b = Router::new().fallback(|| async { "fb-b" });
    let _ = Router::<()>::new().nest("/api", a).nest("/api", b);
}

/// 四轮复核补修：`Router::merge` 合并两棵带同前缀嵌套兜底的路由树时同样启动报错，不能静默忽略后一个。
#[test]
#[should_panic(expected = "conflicting nested fallback")]
fn round4_merge_duplicate_nested_fallback_prefix_panics() {
    let left = Router::<()>::new().nest("/api", Router::new().fallback(|| async { "fb-a" }));
    let right = Router::<()>::new().nest("/api", Router::new().fallback(|| async { "fb-b" }));
    let _ = left.merge(right);
}

/// 乙 11(b)：嵌套兜底中静态字面量段 `/t/admin` 恒优先于参数段 `/t/{tenant}`，与登记先后无关。
#[tokio::test]
async fn round3_b11_static_nested_fallback_precedes_param_regardless_of_order() {
    let param_fb = Router::new().fallback(|| async { "param-fb" });
    let admin_fb = Router::new().fallback(|| async { "admin-fb" });
    // 故意先登记参数前缀，再登记静态字面量前缀
    let app = Router::new()
        .nest("/t/{tenant}", param_fb)
        .nest("/t/admin", admin_fb);

    let res_admin = app
        .call_oneshot(
            Request::get("/t/admin/missing")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    let body_admin = String::from_utf8(
        res_admin
            .into_body()
            .collect_limited(1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(body_admin, "admin-fb");

    let res_other = app
        .call_oneshot(Request::get("/t/acme/missing").body(Body::empty()).unwrap())
        .await;
    let body_other = String::from_utf8(
        res_other
            .into_body()
            .collect_limited(1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(body_other, "param-fb");
}

/// 乙 9：SPA + 延迟覆盖路由场景下，在 Authentication 阶段经 `map_main` 挂载的自定义认证层同样覆盖后台路由。
#[tokio::test]
async fn round3_b9_map_main_in_authentication_stage_covers_deferred_overlay() {
    use crate::request::{HttpPipelineRegistry, HttpStage, PublicHttpGraphs};

    let registry = HttpPipelineRegistry::default();
    registry
        .register("overlay-plugin", 1, HttpStage::ApplicationHooks, |graphs| {
            let admin = Router::new().route("/admin/secret", get(|| async { "admin-ok" }));
            graphs.mount_overlay(admin, |overlay, main| overlay.merge(main))
        })
        .unwrap();
    registry
        .register("custom-auth", 0, HttpStage::Authentication, |graphs| {
            graphs.map_main(|router| router.layer(tag_middleware("x-custom-auth", "enforced")))
        })
        .unwrap();

    let sealed = registry.seal().unwrap();
    let main = Router::new().route("/public", get(|| async { "pub-ok" }));
    let (router, _) = sealed
        .apply_with_public_fallback(PublicHttpGraphs::new(main, None))
        .into_parts();

    let res = router
        .call_oneshot(Request::get("/admin/secret").body(Body::empty()).unwrap())
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()
            .get("x-custom-auth")
            .and_then(|v| v.to_str().ok()),
        Some("enforced")
    );
}
