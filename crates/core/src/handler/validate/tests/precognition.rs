use super::super::*;
use axum::body::Body;
use axum::routing::{get, post};
use axum::Router;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

#[derive(Debug, serde::Deserialize, garde::Validate)]
struct Signup {
    #[garde(length(min = 3))]
    username: String,
}

fn router(calls: &Arc<AtomicUsize>) -> Router {
    let signup_calls = calls.clone();
    let search_calls = calls.clone();
    Router::new()
        .route(
            "/signup",
            post(move |Valid(Json(body)): Valid<Json<Signup>>| async move {
                signup_calls.fetch_add(1, Ordering::SeqCst);
                body.username
            }),
        )
        .route(
            "/search",
            get(
                move |Valid(Query(query)): Valid<Query<Signup>>| async move {
                    search_calls.fetch_add(1, Ordering::SeqCst);
                    query.username
                },
            ),
        )
}

async fn send(
    router: &Router,
    uri: &str,
    precognition: Option<&str>,
    body: &'static str,
) -> Response {
    let mut builder =
        Request::builder()
            .uri(uri)
            .method(if body.is_empty() { "GET" } else { "POST" });
    if !body.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    if let Some(value) = precognition {
        builder = builder.header("precognition", value);
    }
    router
        .clone()
        .oneshot(builder.body(Body::from(body)).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn precognition_pass_is_204_and_skips_the_handler() {
    let calls = Arc::new(AtomicUsize::new(0));
    let router = router(&calls);
    let json = send(&router, "/signup", Some("true"), r#"{"username":"alice"}"#).await;
    assert_eq!(json.status(), StatusCode::NO_CONTENT);
    assert_eq!(json.headers()["precognition-success"], "true");
    let query = send(&router, "/search?username=alice", Some("True"), "").await;
    assert_eq!(query.status(), StatusCode::NO_CONTENT);
    assert_eq!(query.headers()["precognition-success"], "true");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn precognition_failure_stays_422_and_parse_errors_keep_their_status() {
    let calls = Arc::new(AtomicUsize::new(0));
    let router = router(&calls);
    let invalid = send(&router, "/signup", Some("true"), r#"{"username":"ab"}"#).await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(invalid.headers().get("precognition-success").is_none());
    let malformed = send(&router, "/signup", Some("true"), "{").await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn requests_without_precognition_run_the_handler() {
    let calls = Arc::new(AtomicUsize::new(0));
    let router = router(&calls);
    for header in [None, Some("false")] {
        let response = send(&router, "/signup", header, r#"{"username":"alice"}"#).await;
        assert_eq!(response.status(), StatusCode::OK);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn precognitive_responses_carry_precognition_and_vary_headers() {
    let calls = Arc::new(AtomicUsize::new(0));
    let router = router(&calls);
    let passed = send(&router, "/signup", Some("true"), r#"{"username":"alice"}"#).await;
    let failed = send(&router, "/signup", Some("true"), r#"{"username":"ab"}"#).await;
    for response in [passed, failed] {
        assert_eq!(response.headers()["precognition"], "true");
        assert_eq!(response.headers()["vary"], "Precognition");
    }
    let plain = send(&router, "/signup", None, r#"{"username":"ab"}"#).await;
    assert!(plain.headers().get("precognition").is_none());
}

#[tokio::test]
async fn every_valid_parameter_is_checked_before_the_204() {
    let calls = Arc::new(AtomicUsize::new(0));
    let both_calls = calls.clone();
    let router = Router::new().route(
        "/both",
        post(
            move |Valid(Query(query)): Valid<Query<Signup>>,
                  Valid(Json(body)): Valid<Json<Signup>>| async move {
                both_calls.fetch_add(1, Ordering::SeqCst);
                format!("{}{}", query.username, body.username)
            },
        ),
    );
    let invalid_body = send(
        &router,
        "/both?username=alice",
        Some("true"),
        r#"{"username":"ab"}"#,
    )
    .await;
    assert_eq!(invalid_body.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let invalid_query = send(
        &router,
        "/both?username=ab",
        Some("true"),
        r#"{"username":"alice"}"#,
    )
    .await;
    assert_eq!(invalid_query.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let passed = send(
        &router,
        "/both?username=alice",
        Some("true"),
        r#"{"username":"alice"}"#,
    )
    .await;
    assert_eq!(passed.status(), StatusCode::NO_CONTENT);
    assert_eq!(passed.headers()["precognition-success"], "true");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_result_parameter_runs_the_handler_and_the_rejection_still_answers_204() {
    let router = Router::new().route(
        "/signup",
        post(
            |valid: Result<Valid<Json<Signup>>, ValidationRejection>| async move {
                match valid {
                    Ok(_) => StatusCode::OK.into_response(),
                    Err(rejection) => rejection.into_response(),
                }
            },
        ),
    );
    let response = send(&router, "/signup", Some("true"), r#"{"username":"alice"}"#).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(response.headers()["precognition-success"], "true");
}
