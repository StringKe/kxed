use axum::body::to_bytes;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::AppErr;

#[tokio::test]
async fn io_error_response_body_hides_internal_detail() {
    let io = std::io::Error::other("connect 10.0.0.7:5432 via /etc/kxed/secret.toml");
    let err = AppErr::from(io);
    assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!err.to_string().contains("10.0.0.7"), "{err}");

    let response = err.into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(response.into_body(), 1024).await.expect("body");
    let body = String::from_utf8(body.to_vec()).expect("utf8");
    assert_eq!(body, "internal error");
}
