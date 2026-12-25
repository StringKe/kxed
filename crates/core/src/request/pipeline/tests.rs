use super::*;
use crate::http::middleware::{Next, from_fn};
use crate::http::{Body, HeaderValue, Request, StatusCode, get, to_bytes};

fn append_stage(name: &'static str) -> impl Middleware + Clone {
    from_fn(move |mut req: Request, next: Next| async move {
        let prev = req
            .headers()
            .get("x-order")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let next_val = if prev.is_empty() {
            name.to_owned()
        } else {
            format!("{prev},{name}")
        };
        req.headers_mut()
            .insert("x-order", HeaderValue::from_str(&next_val).unwrap());
        next.run(req).await
    })
}

#[tokio::test]
async fn apply_with_public_fallback_runs_auth_before_application_hooks() {
    let registry = HttpPipelineRegistry::default();
    registry
        .register("security", 0, HttpStage::Security, |g| {
            g.layer_all(append_stage("security"))
        })
        .unwrap();
    registry
        .register("session", 0, HttpStage::Session, |g| {
            g.layer_all(append_stage("session"))
        })
        .unwrap();
    registry
        .register("authn", 0, HttpStage::Authentication, |g| {
            g.layer_all(append_stage("authn"))
        })
        .unwrap();
    registry
        .register("authz", 0, HttpStage::Authorization, |g| {
            g.layer_all(append_stage("authz"))
        })
        .unwrap();
    registry
        .register_request_hook("hook", 0, |g| g.layer_all(append_stage("hook")))
        .unwrap();
    registry
        .register_fallback_route("spa", 0, |g| {
            g.map_main(|r| {
                r.fallback(|req: Request| async move {
                    let order = req
                        .headers()
                        .get("x-order")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_owned();
                    format!("spa:{order}")
                })
            })
        })
        .unwrap();

    let base = Router::new().route(
        "/api/items",
        get(|req: Request| async move {
            let order = req
                .headers()
                .get("x-order")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            format!("api:{order}")
        }),
    );
    let (router, _) = registry
        .seal()
        .unwrap()
        .apply_with_public_fallback(PublicHttpGraphs::new(base, None))
        .into_parts();

    let api_res = router
        .call_oneshot(Request::get("/api/items").body(Body::empty()).unwrap())
        .await;
    assert_eq!(api_res.status(), StatusCode::OK);
    let api_body = to_bytes(api_res.into_body(), 1024).await.unwrap();
    assert_eq!(api_body.as_ref(), b"api:security,session,authn,authz,hook");

    let spa_res = router
        .call_oneshot(Request::get("/dashboard").body(Body::empty()).unwrap())
        .await;
    assert_eq!(spa_res.status(), StatusCode::OK);
    let spa_body = to_bytes(spa_res.into_body(), 1024).await.unwrap();
    assert_eq!(spa_body.as_ref(), b"spa:security,session,hook");
}
