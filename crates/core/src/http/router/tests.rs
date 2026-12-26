use super::*;
use crate::http::body::Body;
use crate::http::middleware::{Next, from_fn};
use crate::http::response::IntoResponse;
use crate::http::{MatchedPath, OriginalUri, to_bytes};
use http::StatusCode;
use http::header::HeaderValue;
use http::{Method, Uri};

async fn body_string(res: Response) -> String {
    let bytes = to_bytes(res.into_body(), 64 * 1024).await.expect("body");
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn deny(_req: Request, _next: Next) -> Response {
    StatusCode::FORBIDDEN.into_response()
}

fn tag_middleware(header_name: &'static str, header_val: &'static str) -> impl Middleware + Clone {
    from_fn(move |req: Request, next: Next| async move {
        let mut res = next.run(req).await;
        res.headers_mut()
            .insert(header_name, HeaderValue::from_static(header_val));
        res
    })
}

#[tokio::test]
async fn split_method_routes_do_not_leak_layers_and_405_skips_method_layer() {
    let router = Router::new()
        .route("/split", get(|| async { "get" }).route_layer(from_fn(deny)))
        .route("/split", post(|| async { "post" }))
        .layer(tag_middleware("x-router-layer", "yes"));

    let get_res = router
        .call_oneshot(Request::get("/split").body(Body::empty()).unwrap())
        .await;
    assert_eq!(get_res.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        get_res.headers().get("x-router-layer"),
        Some(&HeaderValue::from_static("yes"))
    );

    let post_res = router
        .call_oneshot(Request::post("/split").body(Body::empty()).unwrap())
        .await;
    assert_eq!(post_res.status(), StatusCode::OK);
    assert_eq!(body_string(post_res).await, "post");

    let del_res = router
        .call_oneshot(Request::delete("/split").body(Body::empty()).unwrap())
        .await;
    assert_eq!(del_res.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        del_res.headers().get("x-router-layer"),
        Some(&HeaderValue::from_static("yes"))
    );
}

#[tokio::test]
async fn router_layer_only_wraps_previously_registered_routes() {
    let router = Router::new()
        .route("/private", get(|| async { "secret" }))
        .layer(from_fn(deny))
        .route("/login", get(|| async { "login" }));

    let priv_res = router
        .call_oneshot(Request::get("/private").body(Body::empty()).unwrap())
        .await;
    assert_eq!(priv_res.status(), StatusCode::FORBIDDEN);

    let login_res = router
        .call_oneshot(Request::get("/login").body(Body::empty()).unwrap())
        .await;
    assert_eq!(login_res.status(), StatusCode::OK);
    assert_eq!(body_string(login_res).await, "login");
}

#[tokio::test]
async fn merge_preserves_404_middleware_without_false_fallback_panic() {
    let a = Router::new()
        .route("/a", get(|| async { "a" }))
        .layer(tag_middleware("x-from-a", "1"));
    let b = Router::new().route("/b", get(|| async { "b" }));
    let merged = a.merge(b);

    let not_found = merged
        .call_oneshot(Request::get("/missing").body(Body::empty()).unwrap())
        .await;
    assert_eq!(not_found.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        not_found.headers().get("x-from-a"),
        Some(&HeaderValue::from_static("1"))
    );

    // 模拟 CoreRouter::new().merge(health).merge(user_router)：两者均无自定义 fallback 不 panic 且保留 user_router 中间件。
    let health = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .layer(tag_middleware("x-ops", "1"));
    let user = Router::new()
        .route("/app", get(|| async { "app" }))
        .layer(tag_middleware("x-user-sec", "1"));
    let combined = Router::new().merge(health).merge(user);
    let missing = combined
        .call_oneshot(Request::get("/unknown").body(Body::empty()).unwrap())
        .await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        missing.headers().get("x-user-sec"),
        Some(&HeaderValue::from_static("1"))
    );
}

#[test]
#[should_panic(expected = "both have a fallback")]
fn merge_two_custom_fallbacks_still_panics() {
    let a = Router::<()>::new().fallback(|| async { "a" });
    let b = Router::<()>::new().fallback(|| async { "b" });
    let _ = a.merge(b);
}

#[tokio::test]
async fn nest_fallback_is_scoped_to_prefix_and_two_nested_fallbacks_do_not_conflict() {
    let api = Router::new()
        .route("/notes", get(|| async { "notes" }))
        .fallback(|| async { (StatusCode::NOT_FOUND, "api-404") });
    let admin = Router::new()
        .route("/users", get(|| async { "users" }))
        .fallback(|| async { (StatusCode::NOT_FOUND, "admin-404") });
    let app = Router::new()
        .nest("/api", api)
        .nest("/admin", admin)
        .fallback(|| async { (StatusCode::NOT_FOUND, "root-404") });

    let api_hit = app
        .call_oneshot(Request::get("/api/notes").body(Body::empty()).unwrap())
        .await;
    assert_eq!(api_hit.status(), StatusCode::OK);
    assert_eq!(body_string(api_hit).await, "notes");

    let api_miss = app
        .call_oneshot(Request::get("/api/nope").body(Body::empty()).unwrap())
        .await;
    assert_eq!(api_miss.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_string(api_miss).await, "api-404");

    let admin_miss = app
        .call_oneshot(Request::get("/admin/").body(Body::empty()).unwrap())
        .await;
    assert_eq!(admin_miss.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_string(admin_miss).await, "admin-404");

    let root_miss = app
        .call_oneshot(Request::get("/foo").body(Body::empty()).unwrap())
        .await;
    assert_eq!(root_miss.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_string(root_miss).await, "root-404");
}

#[tokio::test]
async fn nest_strips_prefix_for_handler_and_middleware_while_preserving_original_uri() {
    let sub = Router::new()
        .route(
            "/",
            get(|uri: Uri, OriginalUri(orig): OriginalUri| async move {
                format!("uri={uri}|orig={orig}")
            }),
        )
        .route(
            "/notes",
            get(|uri: Uri, OriginalUri(orig): OriginalUri| async move {
                format!("uri={uri}|orig={orig}")
            }),
        )
        .layer(from_fn(|req: Request, next: Next| async move {
            let mw_uri = req.uri().to_string();
            let mut res = next.run(req).await;
            res.headers_mut()
                .insert("x-mw-uri", HeaderValue::from_str(&mw_uri).unwrap());
            res
        }));
    let app = Router::new().nest("/api", sub);

    for (req_uri, expected_uri) in [("/api/notes?page=2", "/notes?page=2"), ("/api", "/")] {
        let res = app
            .call_oneshot(Request::get(req_uri).body(Body::empty()).unwrap())
            .await;
        assert_eq!(res.status(), StatusCode::OK, "{req_uri}");
        assert_eq!(
            res.headers().get("x-mw-uri"),
            Some(&HeaderValue::from_str(expected_uri).unwrap()),
            "{req_uri}"
        );
        assert_eq!(
            body_string(res).await,
            format!("uri={expected_uri}|orig={req_uri}")
        );
    }
    let trailing = app
        .call_oneshot(Request::get("/api/").body(Body::empty()).unwrap())
        .await;
    assert_eq!(trailing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn router_layer_sees_matched_path_before_handler() {
    let router = Router::new()
        .route("/users/{id}", get(|| async { "ok" }))
        .layer(from_fn(|req: Request, next: Next| async move {
            let matched = req
                .extensions()
                .get::<MatchedPath>()
                .map(|m| m.as_str().to_owned())
                .unwrap_or_else(|| "unmatched".to_owned());
            let mut res = next.run(req).await;
            res.headers_mut()
                .insert("x-matched", HeaderValue::from_str(&matched).unwrap());
            res
        }));

    let hit = router
        .call_oneshot(Request::get("/users/42").body(Body::empty()).unwrap())
        .await;
    assert_eq!(hit.status(), StatusCode::OK);
    assert_eq!(
        hit.headers().get("x-matched"),
        Some(&HeaderValue::from_static("/users/{id}"))
    );

    let miss = router
        .call_oneshot(Request::get("/nope").body(Body::empty()).unwrap())
        .await;
    assert_eq!(miss.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        miss.headers().get("x-matched"),
        Some(&HeaderValue::from_static("unmatched"))
    );
}

#[tokio::test]
async fn head_strips_body_after_router_layers_can_inspect_body() {
    let router = Router::new()
        .route("/doc", get(|| async { "hello world" }))
        .layer(from_fn(|req: Request, next: Next| async move {
            let res = next.run(req).await;
            let (mut parts, body) = res.into_parts();
            let bytes = to_bytes(body, 1024).await.expect("body");
            parts
                .headers
                .insert("x-seen-body-len", HeaderValue::from(bytes.len()));
            Response::from_parts(parts, Body::from(bytes))
        }));

    let res = router
        .call_oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri("/doc")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get("x-seen-body-len"),
        Some(&HeaderValue::from_static("11"))
    );
    assert_eq!(
        res.headers().get(http::header::CONTENT_LENGTH),
        Some(&HeaderValue::from_static("11"))
    );
    assert!(body_string(res).await.is_empty());
}

#[test]
fn registering_many_routes_incrementally_scales_and_detects_conflicts() {
    let mut router = Router::<()>::new();
    for i in 0..500 {
        router = router.route(&format!("/items/{i}"), get(|| async { "ok" }));
    }
    let conflict = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _ = router
            .route("/u/{a}", get(|| async { "a" }))
            .route("/u/{b}", get(|| async { "b" }));
    }));
    assert!(conflict.is_err());
}
