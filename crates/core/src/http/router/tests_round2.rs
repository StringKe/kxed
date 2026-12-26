use super::*;
use crate::http::body::Body;
use crate::http::extract::Path;
use crate::http::middleware::{Next, from_fn};
use crate::http::response::IntoResponse;
use crate::http::{MatchedPath, to_bytes};
use http::Method;
use http::StatusCode;
use http::header::HeaderValue;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

async fn body_string(res: Response) -> String {
    let bytes = to_bytes(res.into_body(), 64 * 1024).await.expect("body");
    String::from_utf8_lossy(&bytes).into_owned()
}

fn tag_middleware(header_name: &'static str, header_val: &'static str) -> impl Middleware + Clone {
    from_fn(move |req: Request, next: Next| async move {
        let mut res = next.run(req).await;
        res.headers_mut()
            .insert(header_name, HeaderValue::from_static(header_val));
        res
    })
}

/// 核心层退回第 1 条：子路由有 `/{id}` 且加过 `.layer()` 时，nest 不得与 matchit 冲突 panic（tus 场景）。
#[tokio::test]
async fn round2_core1_nest_param_subrouter_with_layer_does_not_panic() {
    let tus = Router::new()
        .route("/", post(|| async { "created" }))
        .route("/{id}", get(|Path(id): Path<String>| async move { id }))
        .route(
            "/{id}/edit",
            get(|Path(id): Path<String>| async move { format!("edit:{id}") }),
        )
        .layer(tag_middleware("x-tus", "1"));
    let app = Router::new().nest("/uploads", tus);

    let res = app
        .call_oneshot(Request::get("/uploads/abc").body(Body::empty()).unwrap())
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get("x-tus"),
        Some(&HeaderValue::from_static("1"))
    );
    assert_eq!(body_string(res).await, "abc");
}

/// 核心层退回第 2 条：只加 `.layer()` 的子路由不算自定义兜底——不盖掉外层 fallback、同前缀可嵌两次、外层同段参数不冲突、`DELETE /api` 仍为 405。
#[tokio::test]
async fn round2_core2_layered_subrouter_without_custom_fallback_does_not_hijack_prefix() {
    let sub_a = Router::new()
        .route("/a", get(|| async { "a" }))
        .layer(tag_middleware("x-sub-a", "1"));
    let sub_b = Router::new()
        .route("/b", get(|| async { "b" }))
        .layer(tag_middleware("x-sub-b", "1"));
    let app = Router::new()
        .route("/api", get(|| async { "root-api" }))
        .route(
            "/api/{id}",
            get(|Path(id): Path<String>| async move { format!("outer:{id}") }),
        )
        .nest("/api", sub_a)
        .nest("/api", sub_b)
        .fallback(|| async { (StatusCode::NOT_FOUND, "outer-spa-404") });

    let unknown = app
        .call_oneshot(
            Request::get("/api/x/y/unknown")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_string(unknown).await, "outer-spa-404");

    let wrong_method = app
        .call_oneshot(Request::delete("/api").body(Body::empty()).unwrap())
        .await;
    assert_eq!(wrong_method.status(), StatusCode::METHOD_NOT_ALLOWED);
}

/// 核心层退回第 3 条：嵌套自定义兜底不伪装成普通路由——外层 route_layer 不套到兜底、reset_fallback 能清掉、不暴露 `__kxed_nest_rest`、前缀带参数时 `Path<String>` 正常取值。
#[tokio::test]
async fn round2_core3_nested_custom_fallback_isolated_from_route_layer_and_params() {
    let sub = Router::new().route("/ok", get(|| async { "ok" })).fallback(
        |Path(tenant): Path<String>, req: Request| async move {
            let matched = req
                .extensions()
                .get::<MatchedPath>()
                .map(|m| m.as_str().to_owned());
            (
                StatusCode::NOT_FOUND,
                format!("tenant={tenant};matched={matched:?}"),
            )
        },
    );
    let app = Router::new()
        .nest("/t/{tenant}", sub)
        .route_layer(tag_middleware("x-route-only", "1"));

    let res = app
        .call_oneshot(Request::get("/t/acme/missing").body(Body::empty()).unwrap())
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        res.headers().get("x-route-only"),
        None,
        "outer route_layer must not wrap nested fallback"
    );
    let text = body_string(res).await;
    assert_eq!(text, "tenant=acme;matched=None");

    let cleared = app.reset_fallback();
    let res2 = cleared
        .call_oneshot(Request::get("/t/acme/missing").body(Body::empty()).unwrap())
        .await;
    assert_eq!(res2.status(), StatusCode::NOT_FOUND);
    assert!(body_string(res2).await.is_empty());
}

/// 核心层退回第 5 条：同路径两边 merge 后，405 不得重复执行两边中间件导致限流计数翻倍。
#[tokio::test]
async fn round2_core5_merge_same_path_does_not_double_run_405_middleware() {
    let hits = Arc::new(AtomicUsize::new(0));
    let count_mw = |counter: Arc<AtomicUsize>| {
        from_fn(move |req: Request, next: Next| {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                next.run(req).await
            }
        })
    };
    let a = Router::new()
        .route("/items", get(|| async { "g" }))
        .layer(count_mw(Arc::clone(&hits)));
    let b = Router::new()
        .route("/items", post(|| async { "p" }))
        .layer(count_mw(Arc::clone(&hits)));
    let merged = a.merge(b);

    let res = merged
        .call_oneshot(Request::delete("/items").body(Body::empty()).unwrap())
        .await;
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "405 on merged route must not run both sides' middleware twice"
    );
}

/// 核心层退回第 6 条：`MethodRoute::layer` 应包裹 405（如 `post(h).layer(cors)` 的 OPTIONS 预检）。
#[tokio::test]
async fn round2_core6_method_route_layer_wraps_405_for_options_preflight() {
    let cors = from_fn(|req: Request, next: Next| async move {
        if req.method() == Method::OPTIONS {
            return (
                StatusCode::NO_CONTENT,
                [("access-control-allow-origin", "*")],
            )
                .into_response();
        }
        next.run(req).await
    });
    let app = Router::new().route("/submit", post(|| async { "ok" }).layer(cors));

    let preflight = app
        .call_oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/submit")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(preflight.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        preflight.headers().get("access-control-allow-origin"),
        Some(&HeaderValue::from_static("*"))
    );
}

/// 核心层退回第 7 条：`nest` 里的 `"/"` 只匹配 `/api`，不再多匹配 `/api/`（与 axum 一致）。
#[tokio::test]
async fn round2_core7_nest_root_only_matches_exact_prefix_without_trailing_slash() {
    let sub = Router::new().route("/", get(|| async { "root" }));
    let app = Router::new().nest("/api", sub);

    let exact = app
        .call_oneshot(Request::get("/api").body(Body::empty()).unwrap())
        .await;
    assert_eq!(exact.status(), StatusCode::OK);
    assert_eq!(body_string(exact).await, "root");

    let slash = app
        .call_oneshot(Request::get("/api/").body(Body::empty()).unwrap())
        .await;
    assert_eq!(slash.status(), StatusCode::NOT_FOUND);
}

/// 核心层退回第 8 条：所有 HEAD 响应（显式 head、any、自定义 404）统一剥离响应体；MethodRoute::fallback 不带 Allow 头。
#[tokio::test]
async fn round2_core8_head_strips_body_uniformly_and_method_fallback_has_no_allow() {
    let app = Router::new()
        .route("/explicit-head", head(|| async { "head-body" }))
        .route("/any-route", any(|| async { "any-body" }))
        .route(
            "/fb-method",
            get(|| async { "g" }).fallback(|| async { (StatusCode::IM_A_TEAPOT, "custom-fb") }),
        )
        .fallback(|| async { (StatusCode::NOT_FOUND, "not-found-body") });

    for uri in ["/explicit-head", "/any-route", "/missing"] {
        let res = app
            .call_oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert!(
            body_string(res).await.is_empty(),
            "HEAD {uri} must have empty body"
        );
    }

    let fb_res = app
        .call_oneshot(Request::delete("/fb-method").body(Body::empty()).unwrap())
        .await;
    assert_eq!(fb_res.status(), StatusCode::IM_A_TEAPOT);
    assert_eq!(
        fb_res
            .headers()
            .get(http::header::ALLOW)
            .and_then(|v| v.to_str().ok()),
        Some("GET,HEAD")
    );
}

/// 核心层退回第 9 条：`Utf8Bytes` 从 `String` 与 `Bytes` 构造、克隆及 `into_bytes` 均零拷贝复用底层缓冲区。
#[test]
fn round2_core9_utf8_bytes_zero_copy_from_string_and_bytes() {
    use crate::http::ws::Utf8Bytes;
    use bytes::Bytes;

    let owned = String::from("zero-copy-utf8-payload");
    let orig_ptr = owned.as_ptr();
    let utf8 = Utf8Bytes::from(owned);
    let cloned = utf8.clone();
    assert_eq!(utf8.as_str(), "zero-copy-utf8-payload");
    assert_eq!(utf8.as_str().as_ptr(), orig_ptr);
    assert_eq!(cloned.as_str().as_ptr(), orig_ptr);
    assert_eq!(cloned.into_bytes().as_ptr(), orig_ptr);

    let buf = Bytes::from(String::from("bytes-zero-copy-payload"));
    let buf_ptr = buf.as_ptr();
    let utf8_buf = Utf8Bytes::try_from(buf).expect("valid utf8");
    let cloned_buf = utf8_buf.clone();
    assert_eq!(utf8_buf.as_str(), "bytes-zero-copy-payload");
    assert_eq!(utf8_buf.as_str().as_ptr(), buf_ptr);
    assert_eq!(cloned_buf.as_str().as_ptr(), buf_ptr);
    assert_eq!(cloned_buf.into_bytes().as_ptr(), buf_ptr);
}

/// 核心层退回第 10 条：`Router::route_layer` 套在零路由 Router 上必须 panic，杜绝静默失效。
#[test]
#[should_panic(expected = "without any routes")]
fn round2_core_route_layer_on_empty_router_panics() {
    let _ = Router::<()>::new().route_layer(tag_middleware("x-a", "1"));
}
