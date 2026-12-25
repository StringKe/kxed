use kxed_core::http::StatusCode;
use kxed_core::http::body::to_bytes;
use kxed_core::http::response::IntoResponse;
use kxed_core::{AppErr, ConfigError};

async fn assert_redacted(err: AppErr, secret: &str) {
    assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!err.to_string().contains(secret), "{err}");

    let response = err.into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(response.into_body(), 1024).await.expect("body");
    let body = String::from_utf8(body.to_vec()).expect("utf8");
    assert!(!body.contains(secret), "{body}");
    let body: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(body["message"], "internal error");
}

#[tokio::test]
async fn io_error_response_body_hides_internal_detail() {
    let io = std::io::Error::other("connect 10.0.0.7:5432 via /etc/kxed/secret.toml");
    assert_redacted(AppErr::from(io), "10.0.0.7").await;
}

/// handler 里 `ctx.config::<T>()?` 的配置诊断带来源文件路径，不能进入响应体。
#[tokio::test]
async fn config_error_response_body_hides_the_source_path() {
    let config = ConfigError::ConfigFile {
        path: "/etc/kxed/environments/production/chat.toml".into(),
        message: "invalid type for `chat.max_text_bytes`".into(),
    };
    assert!(config.to_string().contains("/etc/kxed"), "{config}");
    assert_redacted(AppErr::from(config), "/etc/kxed").await;
}
